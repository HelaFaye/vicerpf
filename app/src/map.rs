//! The world map: the index `vicerpf map build` writes (map.bin), read through /api/map, in 2D and 3D.
//!
//! The entities go to the GPU once, as map.bin's records are (an egui_wgpu paint callback). Each frame draws
//! them into a texture of the map's own, with a depth buffer for 3D (egui's pass has none), and copies that
//! into the window.
//!
//! VICERPF_APP_MAPTIME=<file>: when the map opens, the time it took and the frame times of 100 frames of 2D
//! panning and 100 of 3D turning go to <file>, then the window closes.

use crate::backend::{enc, Backend};
use crate::Texts;
use eframe::egui;
use eframe::egui_wgpu::{self, wgpu, wgpu::util::DeviceExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

const LAYERS: [&str; 4] = ["hd", "lod", "slod", "other"];
const COORDINATE_2D_SCALE: f32 = 2.0;
const COORDINATE_3D_DISTANCE: f32 = 500.0;

/// The 3D bounds and entity count for one map file in the spatial index.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    lo: [f32; 3],
    hi: [f32; 3],
    count: usize,
}

impl Bounds {
    fn empty() -> Self {
        Self { lo: [f32::INFINITY; 3], hi: [f32::NEG_INFINITY; 3], count: 0 }
    }

    fn include(&mut self, p: [f32; 3]) {
        for (i, value) in p.into_iter().enumerate() {
            self.lo[i] = self.lo[i].min(value);
            self.hi[i] = self.hi[i].max(value);
        }
        self.count += 1;
    }

    fn center(self) -> [f32; 3] {
        std::array::from_fn(|i| (self.lo[i] + self.hi[i]) / 2.0)
    }

    fn extent(self) -> [f32; 3] {
        std::array::from_fn(|i| self.hi[i] - self.lo[i])
    }
}

impl Default for Bounds {
    fn default() -> Self {
        Self::empty()
    }
}

/// Parse game-world coordinates as X, Y or X, Y, Z. Commas or whitespace may separate the values.
fn parse_coordinates(input: &str) -> Result<[f32; 3], &'static str> {
    let parts: Vec<&str> = if input.contains(',') {
        input.split(',').map(str::trim).collect()
    } else {
        input.split_whitespace().collect()
    };
    if parts.len() != 2 && parts.len() != 3 {
        return Err("Enter X, Y or X, Y, Z");
    }
    let mut point = [0.0; 3];
    for (i, part) in parts.iter().enumerate() {
        let value = part
            .parse::<f32>()
            .map_err(|_| "Coordinates must be finite numbers")?;
        if !value.is_finite() {
            return Err("Coordinates must be finite numbers");
        }
        point[i] = value;
    }
    Ok(point)
}

/// map.bin, read: its map files, and its entities' 20-byte records as they are (f32 x, y, z, u32 archetype,
/// u32 file | layer << 24), which is also the GPU's vertex buffer.
pub struct Index {
    /// tells one load from the next, so the GPU buffer is made again only for a new index
    id: usize,
    files: Vec<String>,
    recs: Arc<Vec<u8>>,
    lo: [f32; 3],
    hi: [f32; 3],
    /// Bounds are accumulated while parsing, so jumping to a file does not rescan all entities.
    file_bounds: Vec<Bounds>,
    /// The layer encoded in each file's entity records.
    file_layers: Vec<usize>,
}

impl Index {
    fn n(&self) -> usize {
        self.recs.len() / 20
    }
    fn word(&self, i: usize, k: usize) -> u32 {
        u32::from_le_bytes(self.recs[i * 20 + k * 4..i * 20 + k * 4 + 4].try_into().unwrap())
    }
    fn pos(&self, i: usize) -> [f32; 3] {
        [0, 1, 2].map(|k| f32::from_bits(self.word(i, k)))
    }
    fn layer(&self, i: usize) -> usize {
        ((self.word(i, 4) >> 24) as usize).min(3)
    }
    fn file(&self, i: usize) -> &str {
        self.files.get((self.word(i, 4) & 0xFF_FFFF) as usize).map_or("?", String::as_str)
    }

    /// Find map files by full path or a case-insensitive path/filename fragment.
    /// Exact paths take precedence over substring matches. The returned list is capped, but the
    /// total count is retained so the UI can ask for a narrower query when it is ambiguous.
    fn find_files(&self, query: &str, limit: usize) -> (Vec<usize>, usize) {
        let query = query.trim();
        if query.is_empty() {
            return (Vec::new(), 0);
        }
        if let Some(i) = self.files.iter().position(|path| path.eq_ignore_ascii_case(query)) {
            return (vec![i], 1);
        }
        let needle = query.to_ascii_lowercase();
        let mut found = Vec::with_capacity(limit);
        let mut count = 0;
        for (i, path) in self.files.iter().enumerate() {
            if path.to_ascii_lowercase().contains(&needle) {
                count += 1;
                if found.len() < limit {
                    found.push(i);
                }
            }
        }
        (found, count)
    }

    /// The nearest entity to `g` (game x, y) of the layers on, within `r`.
    fn pick(&self, on: [bool; 4], g: [f32; 2], r: f32, file_filter: Option<usize>) -> Option<usize> {
        let mut best = (r * r, None);
        for i in 0..self.n() {
            if !on[self.layer(i)] {
                continue;
            }
            if file_filter.is_some_and(|file| (self.word(i, 4) & 0xFF_FFFF) as usize != file) {
                continue;
            }
            let p = self.pos(i);
            let d = (p[0] - g[0]).powi(2) + (p[1] - g[1]).powi(2);
            if d < best.0 {
                best = (d, Some(i));
            }
        }
        best.1
    }
}

/// map.bin's bytes, read (the layout is in src/map.rs).
fn parse(b: &[u8]) -> Result<Index, String> {
    static LOADS: AtomicUsize = AtomicUsize::new(1);
    if !b.starts_with(b"VRMAP1\0\0") {
        return Err("not a map index".into());
    }
    let short = || "map.bin ends early".to_string();
    let int = |at: usize, len: usize| b.get(at..at + len).map(|x| x.iter().rev().fold(0usize, |v, &c| v << 8 | c as usize)).ok_or_else(short);
    let mut at = 8;
    let nf = int(at, 4)?;
    at += 4;
    let mut files = Vec::with_capacity(nf.min(1 << 20));
    for _ in 0..nf {
        let l = int(at, 2)?;
        files.push(String::from_utf8_lossy(b.get(at + 2..at + 2 + l).ok_or_else(short)?).into_owned());
        at += 2 + l;
    }
    let n = int(at, 4)?;
    let recs = b.get(at + 4..at + 4 + 20 * n).ok_or_else(short)?.to_vec();
    let file_count = files.len();
    let mut m = Index {
        id: LOADS.fetch_add(1, Ordering::Relaxed),
        files,
        recs: Arc::new(recs),
        lo: [f32::INFINITY; 3],
        hi: [f32::NEG_INFINITY; 3],
        file_bounds: vec![Bounds::default(); file_count],
        file_layers: vec![3; file_count],
    };
    for i in 0..n {
        let p = m.pos(i);
        for (c, v) in p.into_iter().enumerate() {
            m.lo[c] = m.lo[c].min(v);
            m.hi[c] = m.hi[c].max(v);
        }
        let packed = m.word(i, 4);
        let file = (packed & 0xFF_FFFF) as usize;
        if let Some(bounds) = m.file_bounds.get_mut(file) {
            bounds.include(p);
            m.file_layers[file] = ((packed >> 24) as usize).min(3);
        }
    }
    if n == 0 {
        (m.lo, m.hi) = ([0.0; 3], [1.0; 3]);
    }
    Ok(m)
}

/// The entity clicked: its archetype's name (or hash) and joaat, layer, position and map file; the place
/// a move or a copy takes it to, and what the last edit said.
struct Picked {
    name: String,
    arch: u32,
    /// Record index in map.bin, used to highlight the selected point in the GPU renderer.
    record: usize,
    layer: usize,
    pos: [f32; 3],
    file: String,
    to: [f32; 3],
    said: Option<String>,
}

struct Timing {
    out: PathBuf,
    start: Option<Instant>,
    last: Instant,
    /// frames drawn since the map was read
    seen: usize,
    open: f32,
    d2: Vec<f32>,
    d3: Vec<f32>,
}

pub struct MapView {
    /// None: not read yet
    map: Option<Result<Index, String>>,
    /// one frame says "Loading" before the read, which holds the window
    loading: bool,
    three: bool,
    on: [bool; 4],
    /// Search text, capped matches and currently focused map file.
    file_query: String,
    coordinate_query: String,
    file_matches: Vec<usize>,
    file_match_count: usize,
    file_search_message: Option<String>,
    focus_file: Option<usize>,
    /// 2D: the centre (game x, y) and points per game unit (0: fit the map)
    c: [f32; 2],
    scale: f32,
    /// 3D: the camera turns around `tgt`
    yaw: f32,
    pitch: f32,
    dist: f32,
    tgt: [f32; 3],
    pick: Option<Picked>,
    /// the map file shown: its path and XML lines (or why not)
    xml: Option<(String, Result<Vec<String>, String>)>,
    timing: Option<Timing>,
}

impl Default for MapView {
    fn default() -> Self {
        let timing = std::env::var_os("VICERPF_APP_MAPTIME").map(|p| Timing { out: p.into(), start: None, last: Instant::now(), seen: 0, open: 0.0, d2: Vec::new(), d3: Vec::new() });
        MapView { map: None, loading: false, three: false, on: [true, true, false, false], file_query: String::new(), coordinate_query: String::new(), file_matches: Vec::new(), file_match_count: 0, file_search_message: None, focus_file: None, c: [0.0; 2], scale: 0.0, yaw: 0.6, pitch: 0.6, dist: 0.0, tgt: [0.0; 3], pick: None, xml: None, timing }
    }
}

impl MapView {
    pub fn ui(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts) {
        if let Some(tm) = &mut self.timing {
            tm.start.get_or_insert_with(Instant::now);
        }
        if self.map.is_none() {
            if !self.loading {
                self.loading = true;
                ui.spinner();
                ui.label(t.t("Loading the map…"));
                ui.ctx().request_repaint();
                return;
            }
            self.map = Some(b.get("/api/map").and_then(|d| parse(&d)));
            self.loading = false;
        }
        let m = match &self.map {
            Some(Ok(m)) => m,
            Some(Err(e)) => {
                ui.colored_label(egui::Color32::LIGHT_RED, e.as_str());
                ui.horizontal(|ui| {
                    if ui.button(t.t("Try again")).clicked() {
                        self.map = None;
                    }
                    // the backend's map-build job (vicerpf map build): a few minutes, then Try again
                    if ui.button(t.t("Build the map index")).on_hover_text(t.t("Every entity of the game's map files (a few minutes)")).clicked() {
                        if let Err(e) = b.post("/api/job?kind=map-build") {
                            self.map = Some(Err(e));
                        }
                    }
                });
                return;
            }
            None => return,
        };

        let mut find = false;
        let mut show_all = false;
        let mut jump_coordinates = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(t.t("Jump to map file"));
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.file_query)
                    .desired_width(360.0)
                    .hint_text(t.t("Full path or filename fragment")),
            );
            if response.changed() {
                self.file_matches.clear();
                self.file_match_count = 0;
                self.file_search_message = None;
            }
            find = ui.button(t.t("Find")).clicked()
                || (response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if let Some(path) = self.focus_file.and_then(|i| m.files.get(i)) {
                ui.label(format!("{} {}", t.t("Focused:"), path));
                show_all = ui.button(t.t("Show all")).clicked();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(t.t("Jump to coordinates"));
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.coordinate_query)
                    .desired_width(280.0)
                    .hint_text(t.t("Game X, Y or X, Y, Z")),
            );
            jump_coordinates = ui.button(t.t("Go")).clicked()
                || (response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
        });

        if show_all {
            self.focus_file = None;
            self.scale = 0.0;
            self.dist = 0.0;
            self.pick = None;
            self.xml = None;
            self.file_matches.clear();
            self.file_match_count = 0;
            self.file_search_message = Some(t.t("Showing the whole map").to_string());
        }

        let mut focus_request = None;
        if find {
            let (matches, count) = m.find_files(&self.file_query, 8);
            self.file_matches = matches;
            self.file_match_count = count;
            self.file_search_message = if count == 0 {
                Some(t.t("No map files matched").to_string())
            } else if count == 1 {
                None
            } else if count > self.file_matches.len() {
                Some(format!(
                    "{} {} ({}; {})",
                    count,
                    t.t("matches"),
                    format!("{} {}", t.t("showing the first"), self.file_matches.len()),
                    t.t("refine the search to see other matches"),
                ))
            } else {
                Some(format!("{} {}", count, t.t("matches; choose a file below")))
            };
            if count == 1 {
                focus_request = self.file_matches.first().copied();
            }
        }

        let mut chosen_result = None;
        if self.file_match_count > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.label(t.t("Matching map files"));
                for index in self.file_matches.iter().copied() {
                    if ui.small_button(m.files[index].as_str()).clicked() {
                        chosen_result = Some(index);
                    }
                }
            });
        }
        if chosen_result.is_some() {
            focus_request = chosen_result;
        }

        if let Some(index) = focus_request {
            if let Some(bounds) = m.file_bounds.get(index).copied().filter(|b| b.count > 0) {
                let layer = m.file_layers.get(index).copied().unwrap_or(3).min(3);
                let center = bounds.center();
                let size = bounds.extent().map(|e| e.max(1.0));
                self.focus_file = Some(index);
                self.on[layer] = true;
                self.c = [center[0], center[1]];
                self.scale = 0.0;
                self.dist = size[0].max(size[1]).max(size[2]);
                self.tgt = center;
                self.pick = None;
                self.xml = None;
                self.file_matches.clear();
                self.file_match_count = 0;
                self.file_search_message = Some(format!("{} ({} entities; {})", t.t("Focused map file"), bounds.count, t.t("only this file is shown")));
            } else {
                self.file_search_message = Some(t.t("Map file has no indexed entities").to_string());
            }
        }
        if jump_coordinates {
            match parse_coordinates(&self.coordinate_query) {
                Ok(point) => {
                    self.focus_file = None;
                    self.c = [point[0], point[1]];
                    self.scale = COORDINATE_2D_SCALE;
                    self.tgt = point;
                    self.dist = COORDINATE_3D_DISTANCE;
                    self.on = [true; 4];
                    self.pick = None;
                    self.xml = None;
                    self.file_matches.clear();
                    self.file_match_count = 0;
                    self.file_search_message = Some(format!(
                        "{} ({:.3}, {:.3}, {:.3})",
                        t.t("Centered on"), point[0], point[1], point[2],
                    ));
                }
                Err(message) => {
                    self.file_search_message = Some(t.t(message).to_string());
                }
            }
        }

        if let Some(message) = &self.file_search_message {
            ui.label(message);
        }

        let focused_bounds = self.focus_file
            .and_then(|i| m.file_bounds.get(i).copied())
            .filter(|bounds| bounds.count > 0);
        let (view_lo, view_hi) = focused_bounds.map_or((m.lo, m.hi), |bounds| (bounds.lo, bounds.hi));
        let ext = [view_hi[0] - view_lo[0], view_hi[1] - view_lo[1]].map(|e| e.max(1.0));
        if self.dist == 0.0 {
            self.c = [(view_lo[0] + view_hi[0]) / 2.0, (view_lo[1] + view_hi[1]) / 2.0];
            self.dist = ext[0].max(ext[1]).max((view_hi[2] - view_lo[2]).max(1.0));
            self.tgt = [self.c[0], self.c[1], if focused_bounds.is_some() { (view_lo[2] + view_hi[2]) / 2.0 } else { 0.0 }];
        }

        // the measure (VICERPF_APP_MAPTIME): the open time at the first frame after the map was drawn, then
        // 100 frames of panning and 100 of turning
        if let Some(tm) = &mut self.timing {
            let now = Instant::now();
            tm.seen += 1;
            if tm.seen == 2 {
                tm.open = tm.start.map_or(0.0, |s| s.elapsed().as_secs_f32());
            } else if tm.seen > 2 && tm.d2.len() < 100 {
                tm.d2.push((now - tm.last).as_secs_f32() * 1000.0);
                self.c[0] += ext[0] / 300.0;
            } else if tm.seen > 2 && tm.d3.len() < 100 {
                self.three = true;
                tm.d3.push((now - tm.last).as_secs_f32() * 1000.0);
                self.yaw += 0.02;
            } else if tm.seen > 2 {
                let _ = std::fs::write(&tm.out, timing_report(m.n(), tm.open, &tm.d2, &tm.d3));
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            tm.last = now;
            ui.ctx().request_repaint();
        }

        let mut open = false;
        let mut center_entity = false;
        let mut edit = None;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.three, false, t.t("2D"));
            ui.selectable_value(&mut self.three, true, t.t("3D"));
            for (on, l) in self.on.iter_mut().zip(LAYERS) {
                ui.checkbox(on, t.t(l));
            }
            ui.label(t.t("{n} entities in {files} map files").replace("{n}", &m.n().to_string()).replace("{files}", &m.files.len().to_string()));
        });
        ui.label(t.t(if self.three { "Drag to turn, right-drag to move, wheel to zoom." } else { "Drag to move, wheel to zoom, click an entity to see it." }));
        if let Some(p) = &self.pick {
            ui.label(format!("{} · {} · {:.1}, {:.1}, {:.1}", p.name, t.t(LAYERS[p.layer]), p.pos[0], p.pos[1], p.pos[2]));
            ui.horizontal(|ui| {
                ui.label(&p.file);
                open = ui.button(t.t("Open its map file")).clicked();
                center_entity = ui.button(t.t("Center on entity")).clicked();
            });
        }
        if let Some(p) = &mut self.pick {
            // an edit goes into the map file's staged XML, which Changes builds into a mod
            ui.horizontal(|ui| {
                ui.label(t.t("New place"));
                for v in &mut p.to {
                    ui.add(egui::DragValue::new(v).speed(0.1).max_decimals(3));
                }
                for (l, w) in [("Move here", "move"), ("Copy here", "copy"), ("Delete", "delete")] {
                    if ui.button(t.t(l)).clicked() {
                        edit = Some(w);
                    }
                }
                if let Some(s) = &p.said {
                    ui.label(s);
                }
            });
        }

        let (rect, resp) = ui.allocate_exact_size(ui.available_size().max(egui::vec2(1.0, 1.0)), egui::Sense::click_and_drag());
        let (w, h) = (rect.width(), rect.height());
        if center_entity {
            if let Some(p) = &self.pick {
                self.c = [p.pos[0], p.pos[1]];
                self.tgt = p.pos;
                if !self.three && self.scale == 0.0 {
                    self.scale = (w / ext[0]).min(h / ext[1]) * 0.95;
                }
            }
        }
        let wheel = if resp.hovered() { ui.input(|i| i.smooth_scroll_delta.y) } else { 0.0 };
        let mut clicked = None;
        let u = if self.three {
            let d = resp.drag_delta();
            let (sy, cy) = self.yaw.sin_cos();
            if resp.dragged_by(egui::PointerButton::Secondary) || (resp.dragged_by(egui::PointerButton::Primary) && ui.input(|i| i.modifiers.shift)) {
                // grab the ground: right is (cos, sin), ahead (from the camera) is (-sin, cos)
                let k = self.dist / 800.0;
                self.tgt[0] += (-cy * d.x - sy * d.y) * k;
                self.tgt[1] += (-sy * d.x + cy * d.y) * k;
            } else if resp.dragged_by(egui::PointerButton::Primary) {
                self.yaw -= d.x * 0.005;
                self.pitch = (self.pitch + d.y * 0.005).clamp(0.05, 1.55);
            }
            self.dist *= (-wheel * 0.002).exp();
            let (sp, cp) = self.pitch.sin_cos();
            let (sy, cy) = self.yaw.sin_cos();
            let eye = [self.tgt[0] + self.dist * cp * sy, self.tgt[1] - self.dist * cp * cy, self.tgt[2] + self.dist * sp];
            mul(&persp(0.9, w / h, self.dist / 1000.0, self.dist * 10.0), &look(eye, self.tgt))
        } else {
            if self.scale == 0.0 {
                self.scale = (w / ext[0]).min(h / ext[1]) * 0.95;
            }
            let d = resp.drag_delta();
            self.c[0] -= d.x / self.scale;
            self.c[1] += d.y / self.scale;
            if let (true, Some(p)) = (wheel != 0.0, resp.hover_pos()) {
                let (mx, my, k) = (p.x - rect.center().x, p.y - rect.center().y, (wheel * 0.002).exp());
                self.c[0] += mx / self.scale - mx / (self.scale * k);
                self.c[1] -= my / self.scale - my / (self.scale * k);
                self.scale *= k;
            }
            if resp.clicked() {
                clicked = resp.interact_pointer_pos().map(|p| [(p.x - rect.center().x) / self.scale + self.c[0], self.c[1] - (p.y - rect.center().y) / self.scale]);
            }
            let (sx, sy) = (2.0 * self.scale / w, 2.0 * self.scale / h);
            let mut v = [0.0; 16];
            (v[0], v[5], v[12], v[13], v[14], v[15]) = (sx, sy, -self.c[0] * sx, -self.c[1] * sy, 0.5, 1.0);
            v
        };
        let ppp = ui.ctx().pixels_per_point();
        let px = [(w * ppp).round().max(1.0) as u32, (h * ppp).round().max(1.0) as u32];
        let mut uni = [0f32; 28];
        uni[..16].copy_from_slice(&u);
        for (k, on) in self.on.iter().enumerate() {
            uni[16 + k] = *on as u8 as f32;
        }
        // a point is a 2-pixel square: its half, in clip units
        (uni[20], uni[21]) = (2.0 / px[0] as f32, 2.0 / px[1] as f32);
        // half.z enables a single-file view; half.w is the file index (24-bit, exactly representable as f32).
        if let Some(file) = self.focus_file {
            uni[22] = 1.0;
            uni[23] = file as f32;
        }
        if let Some(p) = &self.pick {
            // map.bin has fewer than 2^24 records, so the index is exact in an f32 uniform.
            uni[24] = 1.0;
            uni[25] = p.record as f32;
        }
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, Draw { id: m.id, recs: m.recs.clone(), uni, px }));

        if let Some(g) = clicked {
            self.pick = m.pick(self.on, g, 8.0 / self.scale, self.focus_file).map(|i| {
                let arch = m.word(i, 3);
                let name = match b.json(&format!("/api/joaat?h={arch:08X}")) {
                    Ok(serde_json::Value::String(s)) => s,
                    _ => format!("0x{arch:08X}"),
                };
                Picked { name, arch, record: i, layer: m.layer(i), pos: m.pos(i), file: m.file(i).to_string(), to: m.pos(i), said: None }
            });
        }
        if let (Some(w), Some(p)) = (edit, &mut self.pick) {
            let q = format!("/api/entity?p={}&do={w}&x={}&y={}&z={}&a={:08X}&tx={}&ty={}&tz={}", enc(&format!("/{}", p.file)), p.pos[0], p.pos[1], p.pos[2], p.arch, p.to[0], p.to[1], p.to[2]);
            let r = b.post(&q);
            // the entity is now where it was moved, so a second edit finds it there
            if r.is_ok() && w == "move" {
                p.pos = p.to;
            }
            p.said = Some(r.map_or_else(|e| e, |_| format!("{} {}.xml", t.t("Staged:"), p.file)));
        }
        if let (true, Some(p)) = (open, &self.pick) {
            let xml = b.get(&format!("/api/text?p={}", enc(&format!("/{}", p.file)))).map(|x| String::from_utf8_lossy(&x).lines().map(str::to_string).collect());
            self.xml = Some((p.file.clone(), xml));
        }
        if let Some((file, xml)) = &self.xml {
            let mut shown = true;
            egui::Window::new(file.as_str()).open(&mut shown).default_size([800.0, 600.0]).show(ui.ctx(), |ui| match xml {
                Ok(lines) => {
                    let row = ui.text_style_height(&egui::TextStyle::Monospace);
                    egui::ScrollArea::both().auto_shrink(false).show_rows(ui, row, lines.len(), |ui, r| {
                        for l in &lines[r] {
                            ui.add(egui::Label::new(egui::RichText::new(l).monospace()).extend());
                        }
                    });
                }
                Err(e) => {
                    ui.colored_label(egui::Color32::LIGHT_RED, e.as_str());
                }
            });
            if !shown {
                self.xml = None;
            }
        }
    }
}

fn timing_report(n: usize, open: f32, d2: &[f32], d3: &[f32]) -> String {
    let sum = |d: &[f32]| {
        let mut s = d.to_vec();
        s.sort_by(f32::total_cmp);
        let at = |q: f32| s.get(((s.len() as f32 * q) as usize).min(s.len().saturating_sub(1))).copied().unwrap_or(0.0);
        format!("mean {:.2} ms, median {:.2}, p95 {:.2}, max {:.2}", s.iter().sum::<f32>() / s.len().max(1) as f32, at(0.5), at(0.95), at(1.0))
    };
    let list = |d: &[f32]| d.iter().map(|x| format!("{x:.2}")).collect::<Vec<_>>().join(" ");
    format!("entities {n}\nopen {open:.3} s\n2d panning, {} frames: {}\n3d turning, {} frames: {}\n2d {}\n3d {}\n", d2.len(), sum(d2), d3.len(), sum(d3), list(d2), list(d3))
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

/// The view from `eye` to `at`, game z up.
fn look(eye: [f32; 3], at: [f32; 3]) -> [f32; 16] {
    let norm = |v: [f32; 3]| {
        let l = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        v.map(|x| x / l)
    };
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let f = norm([at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]]);
    let s = norm(cross(f, [0.0, 0.0, 1.0]));
    let u = cross(s, f);
    [s[0], u[0], -f[0], 0.0, s[1], u[1], -f[1], 0.0, s[2], u[2], -f[2], 0.0, -dot(s, eye), -dot(u, eye), dot(f, eye), 1.0]
}

const SHADER: &str = r#"
struct U { vp: mat4x4<f32>, on: vec4<f32>, half: vec4<f32>, selected: vec4<f32> }
@group(0) @binding(0) var<uniform> u: U;
struct P { @builtin(position) p: vec4<f32>, @location(0) c: vec3<f32> }

// one entity a quad (6 corners), its layer switched off by putting it outside the view
@vertex fn vs(@builtin(vertex_index) v: u32, @builtin(instance_index) instance: u32, @location(0) pos: vec3<f32>, @location(1) w: u32) -> P {
    var corner = array<vec2<f32>, 6>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0), vec2(-1.0, 1.0), vec2(1.0, -1.0), vec2(1.0, 1.0));
    var colour = array<vec3<f32>, 4>(vec3(1.0, 0.82, 0.35), vec3(0.35, 0.78, 1.0), vec3(0.75, 0.5, 1.0), vec3(0.6, 0.6, 0.6));
    let l = min(w >> 24u, 3u);
    var o: P;
    o.c = colour[l];
    if (u.on[l] < 0.5 || (u.half.z > 0.5 && (w & 0x00FFFFFFu) != u32(u.half.w))) {
        o.p = vec4(2.0, 2.0, 2.0, 1.0);
        return o;
    }
    var point_half = u.half.xy;
    if (u.selected.x > 0.5 && instance == u32(u.selected.y)) {
        // Make the selected point conspicuous without adding another draw call or vertex buffer.
        point_half *= 3.0;
        o.c = vec3(1.0, 0.9, 0.2);
    }
    let q = u.vp * vec4(pos, 1.0);
    o.p = vec4(q.xy + corner[v] * point_half * q.w, q.zw);
    return o;
}
@fragment fn fs(i: P) -> @location(0) vec4<f32> { return vec4(i.c, 1.0); }

// the map's texture into the window: one triangle over the callback's viewport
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

/// One frame of the map: the records (uploaded once for each `id`), the uniforms (view, layers on, point
/// size), and the size in pixels.
struct Draw {
    id: usize,
    recs: Arc<Vec<u8>>,
    uni: [f32; 28],
    px: [u32; 2],
}

/// What stays on the GPU between frames.
struct Gpu {
    id: usize,
    n: u32,
    points: Option<wgpu::Buffer>,
    uni: wgpu::Buffer,
    uni_bind: wgpu::BindGroup,
    draw: wgpu::RenderPipeline,
    blit: wgpu::RenderPipeline,
    blit_layout: wgpu::BindGroupLayout,
    /// the map's texture: size, colour, depth, and the colour's bind group for the copy
    target: Option<([u32; 2], wgpu::TextureView, wgpu::TextureView, wgpu::BindGroup)>,
}

/// The window's colour format, which the copy into the window must match.
pub static WINDOW_FORMAT: std::sync::OnceLock<wgpu::TextureFormat> = std::sync::OnceLock::new();

const COLOUR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

impl Gpu {
    fn new(device: &wgpu::Device) -> Gpu {
        // the window's format, as eframe made it (main.rs sets it at start); without one, egui_wgpu's own pick:
        // the first of Rgba8Unorm or Bgra8Unorm the surface offers (Bgra8Unorm on DX12, Vulkan and Metal)
        let window = WINDOW_FORMAT.get().copied().unwrap_or(if device.adapter_info().backend == wgpu::Backend::Gl { wgpu::TextureFormat::Rgba8Unorm } else { wgpu::TextureFormat::Bgra8Unorm });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("map"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let entry = |ty, vis| wgpu::BindGroupLayoutEntry { binding: 0, visibility: vis, ty, count: None };
        let uni_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[entry(wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, wgpu::ShaderStages::VERTEX)],
        });
        let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[entry(wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, wgpu::ShaderStages::FRAGMENT)],
        });
        let pipeline = |layout: &wgpu::BindGroupLayout, vs, fs, buffers: &[Option<wgpu::VertexBufferLayout>], depth, format: wgpu::TextureFormat| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(layout)], ..Default::default() });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("map"),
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
        let attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32];
        let records = wgpu::VertexBufferLayout { array_stride: 20, step_mode: wgpu::VertexStepMode::Instance, attributes: &[attrs[0], wgpu::VertexAttribute { offset: 16, ..attrs[1] }] };
        let depth = wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::LessEqual), stencil: Default::default(), bias: Default::default() };
        let draw = pipeline(&uni_layout, "vs", "fs", &[Some(records)], Some(depth), COLOUR);
        let blit = pipeline(&blit_layout, "bv", "bf", &[], None, window);
        let uni = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 112, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let uni_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &uni_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: uni.as_entire_binding() }] });
        Gpu { id: 0, n: 0, points: None, uni, uni_bind, draw, blit, blit_layout, target: None }
    }
}

impl egui_wgpu::CallbackTrait for Draw {
    fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, _s: &egui_wgpu::ScreenDescriptor, encoder: &mut wgpu::CommandEncoder, res: &mut egui_wgpu::CallbackResources) -> Vec<wgpu::CommandBuffer> {
        if !res.contains::<Gpu>() {
            res.insert(Gpu::new(device));
        }
        let g: &mut Gpu = res.get_mut().unwrap();
        if g.id != self.id {
            g.points = (!self.recs.is_empty()).then(|| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("map points"), contents: &self.recs, usage: wgpu::BufferUsages::VERTEX }));
            (g.id, g.n) = (self.id, (self.recs.len() / 20) as u32);
        }
        if g.target.as_ref().is_none_or(|t| t.0 != self.px) {
            let tex = |format, usage| {
                let size = wgpu::Extent3d { width: self.px[0], height: self.px[1], depth_or_array_layers: 1 };
                device.create_texture(&wgpu::TextureDescriptor { label: Some("map"), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[] }).create_view(&Default::default())
            };
            let colour = tex(COLOUR, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING);
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &g.blit_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&colour) }] });
            g.target = Some((self.px, colour, tex(DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT), bind));
        }
        let bytes: Vec<u8> = self.uni.iter().flat_map(|f| f.to_le_bytes()).collect();
        queue.write_buffer(&g.uni, 0, &bytes);
        let (_, colour, depth, _) = g.target.as_ref().unwrap();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("map"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: colour,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.07, g: 0.07, b: 0.07, a: 1.0 }), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }), stencil_ops: None }),
            ..Default::default()
        });
        if let Some(points) = &g.points {
            pass.set_pipeline(&g.draw);
            pass.set_bind_group(0, &g.uni_bind, &[]);
            pass.set_vertex_buffer(0, points.slice(..));
            pass.draw(0..6, 0..g.n);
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

    /// map.bin as src/map.rs writes it: two files, three entities.
    fn index() -> Vec<u8> {
        let mut b = b"VRMAP1\0\0".to_vec();
        b.extend(2u32.to_le_bytes());
        for f in ["a.rpf/m_hd.zmap", "b.rpf/m_slod1.zmap"] {
            b.extend((f.len() as u16).to_le_bytes());
            b.extend(f.as_bytes());
        }
        b.extend(3u32.to_le_bytes());
        for (p, arch, word) in [([-1485.451f32, 101.75, 1.33], 0xEA2C0718u32, 0u32), ([1.0, 2.0, 3.0], 0, 0), ([10.0, -20.0, 30.0], 7, 1 | 2 << 24)] {
            for v in p {
                b.extend(v.to_le_bytes());
            }
            b.extend(arch.to_le_bytes());
            b.extend(word.to_le_bytes());
        }
        b
    }

    #[test]
    fn map_bin_is_read_and_an_entity_is_picked_by_its_layer() {
        let b = index();
        let m = parse(&b).unwrap();
        assert_eq!(m.files, ["a.rpf/m_hd.zmap", "b.rpf/m_slod1.zmap"]);
        assert_eq!((m.n(), m.pos(0), m.word(0, 3), m.layer(0), m.file(0)), (3, [-1485.451, 101.75, 1.33], 0xEA2C0718, 0, "a.rpf/m_hd.zmap"));
        assert_eq!((m.layer(2), m.file(2), m.pos(2)), (2, "b.rpf/m_slod1.zmap", [10.0, -20.0, 30.0]));
        assert_eq!((m.lo, m.hi), ([-1485.451, -20.0, 1.33], [10.0, 101.75, 30.0]));
        assert_eq!(m.file_layers, [0, 2]);
        assert_eq!(m.file_bounds[0], Bounds { lo: [-1485.451, 2.0, 1.33], hi: [1.0, 101.75, 3.0], count: 2 });
        assert_eq!(m.file_bounds[1], Bounds { lo: [10.0, -20.0, 30.0], hi: [10.0, -20.0, 30.0], count: 1 });
        assert_eq!(m.find_files("A.RPF/M_HD.ZMAP", 8), (vec![0], 1));
        assert_eq!(m.find_files("m_", 1), (vec![0], 2));
        assert_eq!(m.find_files("not-a-map-file", 8), (Vec::new(), 0));
        // the slod entity is the nearest, but only found with slod on
        assert_eq!(m.pick([true, true, false, false], [9.0, -19.0], 5.0, None), None);
        assert_eq!(m.pick([true, true, true, false], [9.0, -19.0], 5.0, None), Some(2));
        assert_eq!(m.pick([true; 4], [1.5, 2.0], 5.0, None), Some(1));
        assert_eq!(m.pick([true; 4], [1.5, 2.0], 5.0, Some(1)), None);
        assert_eq!(m.pick([true; 4], [9.0, -19.0], 5.0, Some(1)), Some(2));
        assert!(parse(&b[..b.len() - 1]).is_err());
        assert!(parse(b"nope").is_err());
        assert_ne!(parse(&b).unwrap().id, m.id);
    }

    #[test]
    fn coordinates_accept_xy_and_xyz_and_reject_invalid_values() {
        assert_eq!(
            parse_coordinates("-1485.451, 101.75, 1.33"),
            Ok([-1485.451, 101.75, 1.33])
        );
        assert_eq!(parse_coordinates("10 20"), Ok([10.0, 20.0, 0.0]));
        assert_eq!(parse_coordinates("10, -20"), Ok([10.0, -20.0, 0.0]));
        assert!(parse_coordinates("1, 2, 3, 4").is_err());
        assert!(parse_coordinates("NaN, 2").is_err());
        assert!(parse_coordinates("inf 2").is_err());
    }

    #[test]
    fn the_view_puts_the_target_in_the_middle() {
        let vp = mul(&persp(0.9, 1.5, 1.0, 1000.0), &look([100.0, -50.0, 80.0], [10.0, 20.0, 5.0]));
        let clip: Vec<f32> = (0..4).map(|r| vp[r] * 10.0 + vp[4 + r] * 20.0 + vp[8 + r] * 5.0 + vp[12 + r]).collect();
        assert!(clip[0].abs() < 1e-3 && clip[1].abs() < 1e-3 && clip[3] > 0.0 && (0.0..1.0).contains(&(clip[2] / clip[3])), "{clip:?}");
    }

    /// The done test of the map: VICERPF_GAME_DIR, VICERPF_BIN and VICERPF_APP_MAPTIME=<file> set,
    /// `cargo test --release -- --ignored the_whole_map`. Opens a window (no vsync) on the Map view.
    #[test]
    #[ignore = "opens a window on the game's whole map"]
    fn the_whole_map_opens_fast() {
        struct T(Backend, MapView, Texts, Instant, bool);
        impl eframe::App for T {
            fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
                egui::CentralPanel::default().show(ui, |ui| match self.0.state() {
                    crate::backend::State::Ready => {
                        if !self.4 {
                            self.4 = true;
                            eprintln!("backend ready in {:.1} s", self.3.elapsed().as_secs_f32());
                        }
                        self.1.ui(ui, &self.0, &self.2)
                    }
                    crate::backend::State::Failed(w) => panic!("{w}"),
                    crate::backend::State::Starting(_) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)),
                });
            }
        }
        let game = PathBuf::from(std::env::var_os("VICERPF_GAME_DIR").expect("VICERPF_GAME_DIR"));
        let out = PathBuf::from(std::env::var_os("VICERPF_APP_MAPTIME").expect("VICERPF_APP_MAPTIME"));
        let _ = std::fs::remove_file(&out);
        let mut opts = eframe::NativeOptions::default();
        opts.wgpu_options.surface.present_mode = wgpu::PresentMode::AutoNoVsync;
        opts.viewport = egui::ViewportBuilder::default().with_inner_size([1400.0, 900.0]).with_title("vicerpf map test");
        #[cfg(windows)]
        {
            // the test runs off the main thread
            opts.event_loop_builder = Some(Box::new(|b| {
                use winit::platform::windows::EventLoopBuilderExtWindows;
                b.with_any_thread(true);
            }));
        }
        eframe::run_native("vicerpf-map-test", opts, Box::new(move |_| Ok(Box::new(T(Backend::start(&game), MapView::default(), Texts::default(), Instant::now(), false))))).unwrap();
        let report = std::fs::read_to_string(&out).expect("no timing written");
        eprintln!("{report}");
        let open: f32 = report.lines().find_map(|l| l.strip_prefix("open ")?.strip_suffix(" s")?.parse().ok()).unwrap();
        assert!(open < 30.0, "{report}");
    }

    /// The map's navigation on the game's whole map, by clicks and typing into the Map view with no window:
    /// VICERPF_GAME_DIR and VICERPF_BIN set, `cargo test --release -- --ignored navigation`.
    #[test]
    #[ignore = "reads the game's whole map"]
    fn navigation_works_on_the_games_map() {
        use egui::{Event, Modifiers, PointerButton, Shape};
        let game = PathBuf::from(std::env::var_os("VICERPF_GAME_DIR").expect("VICERPF_GAME_DIR"));
        let (backend, texts, mut view, ctx) = (Backend::start(&game), Texts::default(), MapView::default(), egui::Context::default());
        // one frame with these events; gives the text drawn and where its middle is
        let frame = |view: &mut MapView, events: Vec<Event>| -> Vec<(String, egui::Pos2)> {
            fn texts_of(s: &Shape, out: &mut Vec<(String, egui::Pos2)>) {
                match s {
                    Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect().center())),
                    Shape::Vec(v) => v.iter().for_each(|s| texts_of(s, out)),
                    _ => {}
                }
            }
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), events, ..Default::default() };
            let o = ctx.run_ui(raw, |ui| view.ui(ui, &backend, &texts));
            let mut out = Vec::new();
            o.shapes.iter().for_each(|s| texts_of(&s.shape, &mut out));
            out
        };
        let click = |view: &mut MapView, at: egui::Pos2| {
            let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            for e in [Event::PointerMoved(at), press(true), press(false)] {
                frame(view, vec![e]);
            }
            frame(view, vec![])
        };
        let at = |drawn: &[(String, egui::Pos2)], what: &str| drawn.iter().find(|d| d.0 == what).unwrap_or_else(|| panic!("no {what:?} in {drawn:?}")).1;
        let start = Instant::now();
        while !matches!(backend.state(), crate::backend::State::Ready) || view.map.is_none() {
            assert!(start.elapsed().as_secs() < 120, "the map did not open");
            if matches!(backend.state(), crate::backend::State::Ready) {
                frame(&mut view, vec![]);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        // a file by a part of its name: only its entities, all in its bounds
        let drawn = frame(&mut view, vec![]);
        click(&mut view, at(&drawn, "Full path or filename fragment"));
        frame(&mut view, vec![Event::Text("ap_08_hd_8_60_76".into())]);
        let drawn = frame(&mut view, vec![]);
        let drawn = click(&mut view, at(&drawn, "Find"));
        let file = view.focus_file.expect("a file is focused");
        let m = view.map.as_ref().unwrap().as_ref().unwrap();
        let b = m.file_bounds[file];
        eprintln!("{} {b:?}", m.files[file]);
        assert!(m.files[file].contains("ap_08_hd_8_60_76") && b.count > 0);
        assert_eq!(view.tgt, b.center());
        assert!(drawn.iter().any(|d| d.0.starts_with("Focused map file")));

        // Show all, then a place: the camera is on it and the four layers are on
        click(&mut view, at(&drawn, "Show all"));
        assert_eq!(view.focus_file, None);
        let drawn = frame(&mut view, vec![]);
        click(&mut view, at(&drawn, "Game X, Y or X, Y, Z"));
        frame(&mut view, vec![Event::Text("-2517.03, -718.626, 4.192".into())]);
        let drawn = frame(&mut view, vec![]);
        click(&mut view, at(&drawn, "Go"));
        assert_eq!((view.c, view.tgt, view.on), ([-2517.03, -718.626], [-2517.03, -718.626, 4.192], [true; 4]));

        // the entity a click there picks (a road cone of that file), then Center on entity after a drag away
        view.pick = None;
        let m = view.map.as_ref().unwrap().as_ref().unwrap();
        let near = m.pick(view.on, view.c, 8.0 / view.scale, None).expect("an entity at that place");
        let pos = m.pos(near);
        let drag = |p: [f32; 2], view: &mut MapView| {
            let (a, b) = (egui::pos2(700.0, 600.0), egui::pos2(700.0 + p[0], 600.0 + p[1]));
            let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            for e in [Event::PointerMoved(a), press(a, true), Event::PointerMoved(b), press(b, false)] {
                frame(view, vec![e]);
            }
        };
        // the map's rect starts below the controls: its middle is where view.c is drawn, so click along the middle
        // column until the entity is picked
        for y in 0..900 {
            click(&mut view, egui::pos2(700.0, y as f32));
            if view.pick.is_some() {
                break;
            }
        }
        let p = view.pick.as_ref().expect("a click picks an entity");
        let (name, picked) = (p.name.clone(), p.pos);
        eprintln!("picked {name} at {picked:?}; nearest to the place {pos:?}");
        drag([150.0, 90.0], &mut view);
        assert_ne!(view.c, [picked[0], picked[1]]);
        assert!(view.pick.is_some(), "a drag keeps the pick");
        let drawn = frame(&mut view, vec![]);
        click(&mut view, at(&drawn, "Center on entity"));
        assert_eq!((view.c, view.tgt), ([picked[0], picked[1]], picked));
    }
}
