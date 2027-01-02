//! A model in 3D: the glTF the backend writes for a model entry (/api/glb), drawn with wgpu. As the old window's
//! model view: drag to turn, wheel to zoom, framed to fit on open, each part lit by its faces and drawn with its
//! base-colour texture where the glb has one (else its plain colour), and Export glTF.
//!
//! The glb is fetched and read on a worker thread. The GPU draws it into a texture of its own with a depth
//! buffer (egui's pass has none) and copies that into the window, as the map does.

use crate::backend::{enc, Backend};
use crate::Texts;
use eframe::egui;
use eframe::egui_wgpu::{self, wgpu, wgpu::util::DeviceExt};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

/// A model read from its glb: every triangle of every mesh in one list, the nodes' transforms applied.
struct Mesh {
    /// tells one model from the next, so the GPU buffers are made again only for a new one
    id: usize,
    /// a vertex: x, y, z, u, v, and the part's base colour r, g, b, a
    verts: Vec<f32>,
    idx: Vec<u32>,
    /// a run of `idx` (start, count) and its base-colour image (an index into `images`), if any
    parts: Vec<(u32, u32, Option<usize>)>,
    /// the glb's images as RGBA (None: not a PNG that could be read)
    images: Vec<Option<(u32, u32, Vec<u8>)>>,
    lo: [f32; 3],
    hi: [f32; 3],
    /// the file itself, for Export glTF
    glb: Vec<u8>,
}

#[derive(Default)]
pub struct ModelView {
    /// the entry shown (or being read)
    path: String,
    rx: Option<Receiver<Result<Mesh, String>>>,
    model: Option<Result<Arc<Mesh>, String>>,
    yaw: f32,
    pitch: f32,
    /// 0: framed to fit at the next frame
    dist: f32,
    /// why Export glTF failed
    note: Option<String>,
}

impl ModelView {
    /// The model of entry `path` (a .zdr, .zdd or .zft), shown in the space `ui` gives.
    pub fn ui(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts, path: &str) {
        if path != self.path {
            *self = ModelView { path: path.to_string(), ..Default::default() };
            match b.api() {
                Ok(api) => {
                    let (tx, rx) = channel();
                    let (ctx, q) = (ui.ctx().clone(), format!("/api/glb?p={}", enc(path)));
                    std::thread::spawn(move || {
                        let _ = tx.send(api.get(&q).and_then(read));
                        ctx.request_repaint();
                    });
                    self.rx = Some(rx);
                }
                Err(e) => self.model = Some(Err(e)),
            }
        }
        if let Some(r) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.model = Some(r.map(Arc::new));
            self.rx = None;
        }
        let m = match &self.model {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t.t("Reading the model…"));
                });
                return;
            }
            Some(Err(e)) => {
                ui.colored_label(egui::Color32::LIGHT_RED, e.as_str());
                if ui.button(t.t("Try again")).clicked() {
                    self.path.clear();
                }
                return;
            }
            Some(Ok(m)) => m.clone(),
        };
        ui.horizontal(|ui| {
            ui.label(t.t("Drag to turn, wheel to zoom."));
            if ui.button(t.t("Export glTF")).clicked() {
                let name = format!("{}.glb", path.rsplit('/').next().unwrap_or("model"));
                if let Some(to) = rfd::FileDialog::new().set_file_name(name).add_filter("glTF", &["glb"]).save_file() {
                    self.note = crate::put(&to, &m.glb).err().map(|e| format!("{} {e}", t.t("Could not save it:")));
                }
            }
            if let Some(n) = &self.note {
                ui.colored_label(egui::Color32::LIGHT_RED, n.as_str());
            }
        });

        let (centre, radius) = frame(m.lo, m.hi);
        if self.dist == 0.0 {
            (self.yaw, self.pitch, self.dist) = (0.7, 0.35, radius * 2.6);
        }
        let (rect, resp) = ui.allocate_exact_size(ui.available_size().max(egui::vec2(1.0, 1.0)), egui::Sense::drag());
        let d = resp.drag_delta();
        self.yaw -= d.x * 0.01;
        self.pitch = (self.pitch + d.y * 0.01).clamp(-1.5, 1.5);
        if resp.hovered() {
            let wheel = ui.input(|i| i.smooth_scroll_delta.y);
            self.dist = (self.dist * (-wheel * 0.002).exp()).clamp(radius * 0.2, radius * 20.0);
        }
        let ppp = ui.ctx().pixels_per_point();
        let px = [(rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32];
        let vp = view(centre, radius, self.yaw, self.pitch, self.dist, rect.width() / rect.height().max(1.0));
        let bg = ui.visuals().extreme_bg_color.to_array().map(|c| c as f64 / 255.0);
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, Draw { mesh: m, vp, px, bg: [bg[0], bg[1], bg[2]] }));
    }
}

/// The glb's meshes, as `Mesh`: the default scene's nodes (else every node) and their children.
fn read(glb: Vec<u8>) -> Result<Mesh, String> {
    static IDS: AtomicUsize = AtomicUsize::new(1);
    let g = gltf::Gltf::from_slice(&glb).map_err(|e| format!("not a glTF binary: {e}"))?;
    let blob = g.blob.as_deref().unwrap_or(&[]);
    let images = g
        .images()
        .map(|im| match im.source() {
            gltf::image::Source::View { view, .. } => blob.get(view.offset()..view.offset() + view.length()).and_then(png_rgba),
            gltf::image::Source::Uri { .. } => None,
        })
        .collect();
    let mut m = Mesh { id: IDS.fetch_add(1, Ordering::Relaxed), verts: Vec::new(), idx: Vec::new(), parts: Vec::new(), images, lo: [f32::MAX; 3], hi: [f32::MIN; 3], glb: Vec::new() };
    let one = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    match g.default_scene().or_else(|| g.scenes().next()) {
        Some(s) => s.nodes().for_each(|n| visit(n, &one, blob, &mut m)),
        None => g.nodes().for_each(|n| visit(n, &one, blob, &mut m)),
    }
    if m.idx.is_empty() {
        return Err("nothing to draw in this model".into());
    }
    m.glb = glb;
    Ok(m)
}

fn visit(node: gltf::Node, parent: &[f32; 16], blob: &[u8], m: &mut Mesh) {
    let at = mul(parent, node.transform().matrix().as_flattened().try_into().unwrap());
    for p in node.mesh().iter().flat_map(|me| me.primitives()).filter(|p| p.mode() == gltf::mesh::Mode::Triangles) {
        let r = p.reader(|b| matches!(b.source(), gltf::buffer::Source::Bin).then_some(blob));
        let Some(pos) = r.read_positions() else { continue };
        let pbr = p.material().pbr_metallic_roughness();
        let col = pbr.base_color_factor();
        let mut uv = r.read_tex_coords(0).map(|t| t.into_f32());
        let base = (m.verts.len() / 9) as u32;
        for q in pos {
            let w: [f32; 3] = std::array::from_fn(|i| at[i] * q[0] + at[4 + i] * q[1] + at[8 + i] * q[2] + at[12 + i]);
            for c in 0..3 {
                (m.lo[c], m.hi[c]) = (m.lo[c].min(w[c]), m.hi[c].max(w[c]));
            }
            m.verts.extend(w);
            m.verts.extend(uv.as_mut().and_then(Iterator::next).unwrap_or([0.0; 2]));
            m.verts.extend(col);
        }
        let (start, n) = (m.idx.len(), m.verts.len() as u32 / 9 - base);
        match r.read_indices() {
            // an index past the primitive's vertices would draw another part's: left out
            Some(i) => m.idx.extend(i.into_u32().filter(|&i| i < n).map(|i| base + i)),
            None => m.idx.extend(base..base + n),
        }
        // a triangle cut short by a dropped index is dropped whole
        m.idx.truncate(start + (m.idx.len() - start) / 3 * 3);
        m.parts.push((start as u32, (m.idx.len() - start) as u32, pbr.base_color_texture().map(|t| t.texture().source().index())));
    }
    for c in node.children() {
        visit(c, &at, blob, m);
    }
}

/// A PNG as RGBA: width, height, pixels.
fn png_rgba(b: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut d = png::Decoder::new(std::io::Cursor::new(b));
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = d.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type.samples() {
        4 => buf,
        2 => buf.chunks(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        _ => return None,
    };
    Some((info.width, info.height, rgba))
}

/// The bounds' centre and the radius of the sphere around them (at least 0.01).
fn frame(lo: [f32; 3], hi: [f32; 3]) -> ([f32; 3], f32) {
    let c = std::array::from_fn(|i| (lo[i] + hi[i]) / 2.0);
    (c, ((0..3).map(|i| (hi[i] - lo[i]).powi(2)).sum::<f32>().sqrt() / 2.0).max(0.01))
}

/// The camera at `dist` from the centre, turned by `yaw` and `pitch`, glTF's y up.
fn view(centre: [f32; 3], radius: f32, yaw: f32, pitch: f32, dist: f32, aspect: f32) -> [f32; 16] {
    let ((sy, cy), (sp, cp)) = (yaw.sin_cos(), pitch.sin_cos());
    let eye = [centre[0] + dist * cp * sy, centre[1] + dist * sp, centre[2] + dist * cp * cy];
    mul(&persp(0.8, aspect, radius / 100.0, radius * 50.0), &look(eye, centre))
}

/// Column-major 4x4: a times b.
fn mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    std::array::from_fn(|i| (0..4).map(|k| a[k * 4 + i % 4] * b[i / 4 * 4 + k]).sum())
}

/// Perspective, right-handed, depth 0..1.
fn persp(fovy: f32, aspect: f32, near: f32, far: f32) -> [f32; 16] {
    let f = 1.0 / (fovy / 2.0).tan();
    let mut m = [0.0; 16];
    (m[0], m[5], m[10], m[11], m[14]) = (f / aspect, f, far / (near - far), -1.0, near * far / (near - far));
    m
}

/// The view from `eye` to `at`, y up.
fn look(eye: [f32; 3], at: [f32; 3]) -> [f32; 16] {
    let norm = |v: [f32; 3]| {
        let l = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        v.map(|x| x / l)
    };
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let f = norm([at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]]);
    let s = norm(cross(f, [0.0, 1.0, 0.0]));
    let u = cross(s, f);
    [s[0], u[0], -f[0], 0.0, s[1], u[1], -f[1], 0.0, s[2], u[2], -f[2], 0.0, -dot(s, eye), -dot(u, eye), dot(f, eye), 1.0]
}

const SHADER: &str = r#"
@group(0) @binding(0) var<uniform> vp: mat4x4<f32>;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var smp: sampler;
struct P { @builtin(position) p: vec4<f32>, @location(0) w: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32> }

@vertex fn vs(@location(0) pos: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>) -> P {
    var o: P;
    o.p = vp * vec4(pos, 1.0);
    o.w = pos;
    o.uv = uv;
    o.c = c;
    return o;
}
// lit by the face (its normal from the slopes of the position), as the old window did
@fragment fn fs(i: P) -> @location(0) vec4<f32> {
    let c = i.c * textureSample(tex, smp, i.uv);
    if (c.a < 0.3) { discard; }
    let n = normalize(cross(dpdx(i.w), dpdy(i.w)));
    let l = 0.35 + 0.65 * abs(dot(n, normalize(vec3(0.4, 0.8, 0.5))));
    return vec4(c.rgb * l, 1.0);
}
"#;

// the model's texture into the window: one triangle over the callback's viewport
const BLIT: &str = r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
struct B { @builtin(position) p: vec4<f32>, @location(0) uv: vec2<f32> }
@vertex fn bv(@builtin(vertex_index) v: u32) -> B {
    let uv = vec2(f32((v << 1u) & 2u), f32(v & 2u));
    var o: B;
    o.p = vec4(uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
    o.uv = uv;
    return o;
}
@fragment fn bf(i: B) -> @location(0) vec4<f32> {
    let s = vec2<f32>(textureDimensions(tex));
    return textureLoad(tex, vec2<i32>(min(i.uv * s, s - 1.0)), 0);
}
"#;

/// One frame of the model: the mesh (uploaded once for each id), the view, the size in pixels, the background.
struct Draw {
    mesh: Arc<Mesh>,
    vp: [f32; 16],
    px: [u32; 2],
    bg: [f64; 3],
}

/// What stays on the GPU between frames.
struct Gpu {
    draw: wgpu::RenderPipeline,
    blit: wgpu::RenderPipeline,
    blit_layout: wgpu::BindGroupLayout,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uni: wgpu::Buffer,
    uni_bind: wgpu::BindGroup,
    /// the model: its id, vertices, indices, parts (start, count, texture), and the textures (0 is plain white)
    model: Option<(usize, wgpu::Buffer, wgpu::Buffer, Vec<(u32, u32, usize)>, Vec<wgpu::BindGroup>)>,
    /// the model's texture: size, colour, depth, and the colour's bind group for the copy
    target: Option<([u32; 2], wgpu::TextureView, wgpu::TextureView, wgpu::BindGroup)>,
}

const COLOUR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

impl Gpu {
    fn new(device: &wgpu::Device) -> Gpu {
        // the window's format, as the map finds it
        let window = crate::map::WINDOW_FORMAT.get().copied().unwrap_or(if device.adapter_info().backend == wgpu::Backend::Gl { wgpu::TextureFormat::Rgba8Unorm } else { wgpu::TextureFormat::Bgra8Unorm });
        let entry = |binding, ty, vis| wgpu::BindGroupLayoutEntry { binding, visibility: vis, ty, count: None };
        let texture = |filterable| wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false };
        let layout = |entries: &[wgpu::BindGroupLayoutEntry]| device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries });
        let uni_layout = layout(&[entry(0, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, wgpu::ShaderStages::VERTEX)]);
        let tex_layout = layout(&[entry(0, texture(true), wgpu::ShaderStages::FRAGMENT), entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), wgpu::ShaderStages::FRAGMENT)]);
        let blit_layout = layout(&[entry(0, texture(false), wgpu::ShaderStages::FRAGMENT)]);
        let pipeline = |src: &str, groups: &[Option<&wgpu::BindGroupLayout>], vs, fs, buffers: &[Option<wgpu::VertexBufferLayout>], depth, format: wgpu::TextureFormat| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("model"), source: wgpu::ShaderSource::Wgsl(src.into()) });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: groups, ..Default::default() });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("model"),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some(vs), compilation_options: Default::default(), buffers },
                primitive: Default::default(),
                depth_stencil: depth,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(), targets: &[Some(format.into())] }),
                multiview_mask: None,
                cache: None,
            })
        };
        let attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4];
        let verts = wgpu::VertexBufferLayout { array_stride: 36, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attrs };
        let depth = wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::LessEqual), stencil: Default::default(), bias: Default::default() };
        let draw = pipeline(SHADER, &[Some(&uni_layout), Some(&tex_layout)], "vs", "fs", &[Some(verts)], Some(depth), COLOUR);
        let blit = pipeline(BLIT, &[Some(&blit_layout)], "bv", "bf", &[], None, window);
        let uni = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let uni_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &uni_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: uni.as_entire_binding() }] });
        // shortcut: no mipmaps, so a far-off texture shimmers; make them if that shows
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { address_mode_u: wgpu::AddressMode::Repeat, address_mode_v: wgpu::AddressMode::Repeat, mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        Gpu { draw, blit, blit_layout, tex_layout, sampler, uni, uni_bind, model: None, target: None }
    }

    /// The mesh's buffers and textures (an image the GPU cannot hold is drawn white).
    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, m: &Mesh) {
        let max = device.limits().max_texture_dimension_2d;
        let white = (1, 1, vec![255; 4]);
        let binds = std::iter::once(Some(&white))
            .chain(m.images.iter().map(Option::as_ref))
            .map(|im| {
                let (w, h, px) = im.filter(|i| i.0 <= max && i.1 <= max).unwrap_or(&white);
                let size = wgpu::Extent3d { width: *w, height: *h, depth_or_array_layers: 1 };
                let desc = wgpu::TextureDescriptor { label: Some("model"), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: COLOUR, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] };
                let view = device.create_texture_with_data(queue, &desc, wgpu::util::TextureDataOrder::LayerMajor, px).create_view(&Default::default());
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &self.tex_layout,
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) }],
                })
            })
            .collect();
        let buf = |contents: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("model"), contents, usage });
        let verts: Vec<u8> = m.verts.iter().flat_map(|f| f.to_le_bytes()).collect();
        let idx: Vec<u8> = m.idx.iter().flat_map(|i| i.to_le_bytes()).collect();
        let parts = m.parts.iter().map(|&(s, n, t)| (s, n, t.filter(|&t| t < m.images.len()).map_or(0, |t| t + 1))).collect();
        self.model = Some((m.id, buf(&verts, wgpu::BufferUsages::VERTEX), buf(&idx, wgpu::BufferUsages::INDEX), parts, binds));
    }
}

impl egui_wgpu::CallbackTrait for Draw {
    fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, _s: &egui_wgpu::ScreenDescriptor, encoder: &mut wgpu::CommandEncoder, res: &mut egui_wgpu::CallbackResources) -> Vec<wgpu::CommandBuffer> {
        if !res.contains::<Gpu>() {
            res.insert(Gpu::new(device));
        }
        let g: &mut Gpu = res.get_mut().unwrap();
        if g.model.as_ref().is_none_or(|m| m.0 != self.mesh.id) {
            // the last model's buffers go first
            g.model = None;
            g.upload(device, queue, &self.mesh);
        }
        if g.target.as_ref().is_none_or(|t| t.0 != self.px) {
            let tex = |format, usage| {
                let size = wgpu::Extent3d { width: self.px[0], height: self.px[1], depth_or_array_layers: 1 };
                device.create_texture(&wgpu::TextureDescriptor { label: Some("model"), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[] }).create_view(&Default::default())
            };
            let colour = tex(COLOUR, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING);
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &g.blit_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&colour) }] });
            g.target = Some((self.px, colour, tex(DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT), bind));
        }
        let bytes: Vec<u8> = self.vp.iter().flat_map(|f| f.to_le_bytes()).collect();
        queue.write_buffer(&g.uni, 0, &bytes);
        let (_, colour, depth, _) = g.target.as_ref().unwrap();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("model"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: colour,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: self.bg[0], g: self.bg[1], b: self.bg[2], a: 1.0 }), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }), stencil_ops: None }),
            ..Default::default()
        });
        if let Some((_, verts, idx, parts, binds)) = &g.model {
            pass.set_pipeline(&g.draw);
            pass.set_bind_group(0, &g.uni_bind, &[]);
            pass.set_vertex_buffer(0, verts.slice(..));
            pass.set_index_buffer(idx.slice(..), wgpu::IndexFormat::Uint32);
            for &(start, n, t) in parts.iter().filter(|p| p.1 > 0) {
                pass.set_bind_group(1, &binds[t], &[]);
                pass.draw_indexed(start..start + n, 0, 0..1);
            }
        }
        Vec::new()
    }

    fn paint(&self, _info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, res: &egui_wgpu::CallbackResources) {
        if let Some(Gpu { blit, target: Some((_, _, _, bind)), .. }) = res.get::<Gpu>() {
            pass.set_pipeline(blit);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small glb: one triangle textured by a 2x1 PNG, and the same triangle again, unindexed, moved by its node
    /// and plain red.
    fn glb() -> Vec<u8> {
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 2, 1);
            e.set_color(png::ColorType::Rgb);
            e.write_header().unwrap().write_image_data(&[255, 0, 0, 0, 255, 0]).unwrap();
        }
        let mut bin: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 1.].iter().flat_map(|f| f.to_le_bytes()).collect();
        bin.extend([0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()));
        let png_at = bin.len();
        bin.extend(&png);
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let json = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0, "scenes": [{ "nodes": [0, 1] }],
            "nodes": [{ "name": "a", "mesh": 0 }, { "mesh": 1, "translation": [10.0, 0.0, 0.0] }],
            "meshes": [
                { "primitives": [{ "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "indices": 2, "material": 0 }] },
                { "primitives": [{ "attributes": { "POSITION": 0 }, "material": 1 }] }
            ],
            "materials": [
                { "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } },
                { "pbrMetallicRoughness": { "baseColorFactor": [1.0, 0.0, 0.0, 1.0] } }
            ],
            "textures": [{ "source": 0, "sampler": 0 }], "samplers": [{}],
            "images": [{ "bufferView": 3, "mimeType": "image/png" }],
            "buffers": [{ "byteLength": bin.len() }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": 36, "byteLength": 24 },
                { "buffer": 0, "byteOffset": 60, "byteLength": 12 },
                { "buffer": 0, "byteOffset": png_at, "byteLength": png.len() }
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0] },
                { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" },
                { "bufferView": 2, "componentType": 5125, "count": 3, "type": "SCALAR" }
            ]
        });
        let mut j = json.to_string().into_bytes();
        while j.len() % 4 != 0 {
            j.push(b' ');
        }
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(((12 + 8 + j.len() + 8 + bin.len()) as u32).to_le_bytes());
        for (chunk, kind) in [(&j, 0x4E4F534Au32), (&bin, 0x004E4942)] {
            out.extend((chunk.len() as u32).to_le_bytes());
            out.extend(kind.to_le_bytes());
            out.extend(chunk);
        }
        out
    }

    #[test]
    fn a_glb_is_read_with_its_transforms_colours_and_texture() {
        let m = read(glb()).unwrap();
        assert_eq!((m.verts.len() / 9, m.idx.as_slice()), (6, &[0, 1, 2, 3, 4, 5][..]));
        assert_eq!(m.parts, [(0, 3, Some(0)), (3, 3, None)]);
        assert_eq!((m.lo, m.hi), ([0.0; 3], [11.0, 1.0, 0.0]));
        // the first triangle's second vertex: its uv, the white of no colour factor
        assert_eq!(m.verts[9..18], [1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        // the second triangle's first: moved by its node, no uv, red
        assert_eq!(m.verts[27..36], [10.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
        assert_eq!(m.images, [Some((2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]))]);
        assert_eq!(m.glb, glb());
        assert!(read(b"glTF nope".to_vec()).is_err());
    }

    #[test]
    fn the_whole_model_is_in_view_when_it_opens() {
        let (lo, hi) = ([-1.2, -0.3, -2.5], [1.2, 1.6, 2.5]);
        let (c, r) = frame(lo, hi);
        assert_eq!(c, [0.0, 0.65, 0.0]);
        let vp = view(c, r, 0.7, 0.35, r * 2.6, 16.0 / 9.0);
        for k in 0..8 {
            let q: [f32; 3] = std::array::from_fn(|i| if k >> i & 1 == 1 { hi[i] } else { lo[i] });
            let clip: Vec<f32> = (0..4).map(|row| vp[row] * q[0] + vp[4 + row] * q[1] + vp[8 + row] * q[2] + vp[12 + row]).collect();
            let w = clip[3];
            assert!(w > 0.0 && clip[0].abs() < w && clip[1].abs() < w && (0.0..1.0).contains(&(clip[2] / w)), "corner {q:?}: {clip:?}");
        }
        // a model with no size still gets one to frame
        assert_eq!(frame([1.0; 3], [1.0; 3]).1, 0.01);
    }

    /// The time from asking for a model to its first frame: VICERPF_GAME_DIR and VICERPF_BIN set, the entry in
    /// VICERPF_APP_MODEL (else the picador), `cargo test --release -- --ignored a_model_opens --nocapture`. Opens a
    /// window; VICERPF_APP_MODELHOLD=<s> keeps it turning that long after (for a picture).
    #[test]
    #[ignore = "opens a window on a model of the game"]
    fn a_model_opens() {
        use std::time::{Duration, Instant};
        struct T(Backend, ModelView, Texts, String, Option<Instant>, Option<Instant>, Duration);
        impl eframe::App for T {
            fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
                egui::CentralPanel::default().show(ui, |ui| match self.0.state() {
                    crate::backend::State::Ready => {
                        let asked = *self.4.get_or_insert_with(Instant::now);
                        // the model came in a frame ago, so that frame drew it
                        if let (Some(Ok(m)), None) = (&self.1.model, self.5) {
                            self.5 = Some(Instant::now());
                            eprintln!("first frame {:.2} s after asking: {} triangles, {} parts, {} images, glb {} KB", asked.elapsed().as_secs_f32(), m.idx.len() / 3, m.parts.len(), m.images.iter().flatten().count(), m.glb.len() >> 10);
                            let t = Instant::now();
                            let g = self.0.get(&format!("/api/glb?p={}", enc(&self.3))).unwrap();
                            let t2 = Instant::now();
                            read(g).unwrap();
                            eprintln!("again: fetch {:.2} s, read {:.2} s", (t2 - t).as_secs_f32(), t2.elapsed().as_secs_f32());
                        }
                        if let Some(Err(e)) = &self.1.model {
                            panic!("{e}");
                        }
                        if let Some(d) = self.5 {
                            self.1.yaw += 0.01;
                            if d.elapsed() > self.6 {
                                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }
                        let p = self.3.clone();
                        self.1.ui(ui, &self.0, &self.2, &p);
                        ui.ctx().request_repaint();
                    }
                    crate::backend::State::Failed(w) | crate::backend::State::Unfit(w) => panic!("{w}"),
                    crate::backend::State::Starting(_) => ui.ctx().request_repaint_after(Duration::from_millis(100)),
                });
            }
        }
        let game = std::path::PathBuf::from(std::env::var_os("VICERPF_GAME_DIR").expect("VICERPF_GAME_DIR"));
        let entry = std::env::var("VICERPF_APP_MODEL").unwrap_or("/levels.rpf/levels/americas/vehicles/vehicles_cars_pickup.rpf/picador_hi.zft".into());
        let hold = Duration::from_secs_f32(std::env::var("VICERPF_APP_MODELHOLD").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0));
        let mut opts = eframe::NativeOptions::default();
        opts.wgpu_options.surface.present_mode = wgpu::PresentMode::AutoNoVsync;
        opts.viewport = egui::ViewportBuilder::default().with_inner_size([1280.0, 720.0]).with_title("vicerpf model test");
        #[cfg(windows)]
        {
            // the test runs off the main thread
            opts.event_loop_builder = Some(Box::new(|b| {
                use winit::platform::windows::EventLoopBuilderExtWindows;
                b.with_any_thread(true);
            }));
        }
        eframe::run_native("vicerpf-model-test", opts, Box::new(move |_| Ok(Box::new(T(Backend::start(&game), ModelView::default(), Texts::default(), entry, None, None, hold))))).unwrap();
    }
}
