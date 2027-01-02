//! Writes every geometry of a ped's part (a `.zdd` entry of one drawable) anew. A part has no skeleton: each model
//! lists the bones its vertices follow by the hash of their names, and each vertex has four or eight of them with
//! weights. The new buffers take the place of the old ones, so the whole physical block is new. What the mesh does
//! not say (colours and the like) becomes the value most of the geometry's own vertices have, but for slots 24 and 25,
//! which get fixed ones (docs/FORMAT.md, "Writing a ped's part").

use crate::carwrite::{self, bounds, check, group, lay_out, limits, meshlet, meshlet_block, model_list, put, short, unit, Grid, Place, BLOCK};
use crate::model::{locate, R};
use crate::modeledit::{encode_normal, encode_tangent, field_axes, FIELD_MAX};
use anyhow::{bail, ensure, Context, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The flags of a part's meshlets: no bone table, no bone of the whole geometry.
const FLAGS: u16 = 0x8000;
/// A meshlet's number has 11 bits in the words of its triangles.
const MESHLETS: usize = 2047;
/// The vertex data's header, before the first stream.
const HEADER: usize = 128;

/// The streams a part can have: slot, bytes a vertex, format.
const STREAMS: [(usize, u8, u8); 23] = [
    (0, 8, 0x10),
    (4, 4, 0x29),
    (4, 4, 0x18),
    (9, 4, 0x18),
    (10, 4, 0x18),
    (11, 4, 0x18),
    (16, 4, 0x1C),
    (17, 4, 0x1C),
    (20, 16, 0x03),
    (20, 4, 0x1E),
    (21, 16, 0x03),
    (21, 4, 0x1E),
    (24, 4, 0x1C),
    (25, 4, 0x1C),
    (26, 4, 0x1C),
    (28, 4, 0x26),
    (28, 8, 0x10),
    (29, 4, 0x26),
    (29, 8, 0x10),
    (30, 4, 0x26),
    (30, 8, 0x10),
    (31, 4, 0x26),
    (31, 8, 0x10),
];
/// Slot 33 goes with the number of weights: 16 bytes with two sets of four, 8 with one.
const SLOT_33: [(u8, u8); 2] = [(8, 0x0A), (16, 0x02)];

/// A mesh with the bones of each of its vertices: the joaat of the bone's name and its weight, in any order and to
/// any sum. The `bone` of the shape's vertices stays unset.
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub shape: carwrite::Mesh,
    pub bones: Vec<Vec<(u32, f64)>>,
}

/// A mesh that draws nothing, for a geometry that is to be empty: one triangle without area at `position`.
pub fn blank(bone: u32, position: [f64; 3]) -> Mesh {
    let vertex = carwrite::Vertex { position, normal: [0.0, 0.0, 1.0], tangent: [1.0, 0.0, 0.0, 1.0], uv: [None; 4], colours: [None; 2], like: None, bone: None };
    Mesh { shape: carwrite::Mesh { vertices: vec![vertex; 3], triangles: vec![[0, 1, 2]] }, bones: vec![vec![(bone, 1.0)]; 3] }
}

/// Whether a geometry has room for the mesh, with a little to spare: the positions are rounded when they are written.
pub fn fits(mesh: &carwrite::Mesh) -> bool {
    let triangles = mesh.triangles.len();
    if triangles > 65_535 || mesh.vertices.len() > 65_536 {
        return false;
    }
    let positions: Vec<[f64; 3]> = mesh.vertices.iter().map(|v| v.position).collect();
    // so few that each could have a meshlet of its own
    triangles <= 2000 || {
        let meshlets: Vec<_> = group(&mesh.triangles, &positions).into_iter().map(|ts| meshlet(ts.iter().map(|&t| mesh.triangles[t]).collect(), 0)).collect();
        meshlets.len() <= 2000 && limits(triangles, meshlets.iter().map(|m| m.references.len()).sum::<usize>() + 1000).is_ok()
    }
}

/// A geometry of the entry: its place and where its parts are.
struct Geometry {
    place: Place,
    at: usize,
    vb: usize,
    decl: usize,
    mo: usize,
    mb: usize,
    /// The entry offsets of the vertex data and the meshlets.
    vd: usize,
    md: usize,
}

/// A model of the entry with the range of its geometries in the list of all.
struct Model {
    at: usize,
    geometries: std::ops::Range<usize>,
}

/// The buffers of a geometry as they are to be, and what its records say about them.
struct Written {
    vertex_data: Vec<u8>,
    meshlet_data: Vec<u8>,
    offsets: Vec<(usize, usize)>,
    vertices: usize,
    triangles: usize,
    references: usize,
    meshlets: usize,
    lo: [f32; 3],
    hi: [f32; 3],
}

/// The places of the part's geometries, in the order of its levels, models and geometries.
pub fn places(data: &[u8], virt: usize) -> Result<Vec<Place>> {
    ensure!(virt <= data.len(), "virtual block past the end");
    let r = R { d: data, virt };
    Ok(walk(&r, drawable(&r)?)?.1.into_iter().map(|g| g.place).collect())
}

/// The entry of `virt` virtual bytes with the meshes of `parts` in its geometries, one for each, and the length of
/// its virtual block, which grows when a model's list of bones does not fit where the old one was.
pub fn write(data: &[u8], virt: usize, parts: &[(Place, Mesh)]) -> Result<(Vec<u8>, usize)> {
    ensure!(virt <= data.len(), "virtual block past the end");
    let r = R { d: data, virt };
    let drawable = drawable(&r)?;
    let (models, geometries) = walk(&r, drawable)?;
    let key = |p: &Place| (p.level, p.model, p.geometry);
    let mut meshes = BTreeMap::new();
    for (place, mesh) in parts {
        ensure!(geometries.iter().any(|g| key(&g.place) == key(place)), "the part has no geometry {} in model {} of level {}", place.geometry, place.model, place.level);
        ensure!(meshes.insert(key(place), mesh).is_none(), "two meshes for geometry {} in model {} of level {}", place.geometry, place.model, place.level);
        check(&mesh.shape)?;
        ensure!(mesh.bones.len() == mesh.shape.vertices.len(), "{} vertices with bones, the mesh has {}", mesh.bones.len(), mesh.shape.vertices.len());
        ensure!(mesh.shape.vertices.iter().all(|v| v.bone.is_none()), "a vertex of a part follows its bones by hash, not by name");
    }
    let meshes: Vec<&Mesh> = geometries
        .iter()
        .map(|g| meshes.get(&key(&g.place)).copied().with_context(|| format!("no mesh for geometry {} in model {} of level {}", g.place.geometry, g.place.model, g.place.level)))
        .collect::<Result<_>>()?;
    own_buffers(&r, &geometries)?;

    let mut out = data[..virt].to_vec();
    // the lists of bones
    let (mut longer, mut moved): (Vec<u8>, Vec<(usize, usize)>) = Default::default();
    let mut lists = BTreeSet::new();
    let mut written = Vec::with_capacity(geometries.len());
    for m in &models {
        ensure!(data[m.at + 0x31] & 0x34 == 4, "a model of the part does not name its bones by hash");
        let list = r.v(m.at + 0x28).context("a model of the part has no list of bones")?;
        ensure!(lists.insert(list), "two models of the part share a list of bones");
        let old = r.u16(m.at + 0x14)? as usize;
        ensure!(list + 4 * old <= virt, "a model's list of bones runs past the end");
        let weights: Vec<Vec<Vec<(u32, u8)>>> = m
            .geometries
            .clone()
            .map(|i| {
                let slots = if data[geometries[i].decl + 0xD0 + 17] != 0 { 8 } else { 4 };
                meshes[i].bones.iter().enumerate().map(|(v, b)| in_bytes(b, slots).with_context(|| format!("vertex {v}"))).collect()
            })
            .collect::<Result<_>>()?;
        let hashes: BTreeSet<u32> = weights.iter().flatten().flatten().map(|&(b, _)| b).collect();
        let count = u16::try_from(hashes.len()).ok().context("a model of the part follows more than 65,535 bones")?;
        let number: HashMap<u32, u32> = hashes.iter().zip(0..).map(|(&h, i)| (h, i)).collect();
        for (i, w) in m.geometries.clone().zip(&weights) {
            let g = &geometries[i];
            written.push(encode(&r, g, &meshes[i].shape, w, &number).with_context(|| format!("geometry {} in model {} of level {}", g.place.geometry, g.place.model, g.place.level))?);
            put(&mut out, g.at + 0x2C, &(count as u32).to_le_bytes());
        }
        let bytes: Vec<u8> = hashes.iter().flat_map(|h| h.to_le_bytes()).collect();
        if hashes.len() <= old {
            out[list..list + 4 * old].fill(0);
            put(&mut out, list, &bytes);
        } else {
            longer.resize(longer.len().next_multiple_of(16), 0);
            moved.push((m.at + 0x28, longer.len()));
            longer.extend(bytes);
        }
        put(&mut out, m.at + 0x14, &count.to_le_bytes());
        out[m.at + 0x30] = count as u8;
    }
    // lists that did not fit go behind the virtual block
    let virt = if longer.is_empty() {
        virt
    } else {
        let ([start, _], end) = lay_out(virt, [longer.len(), 0]);
        out.resize(end, 0);
        put(&mut out, start, &longer);
        for (pointer, offset) in moved {
            put(&mut out, pointer, &(0x5000_0000 + (start + offset) as u64).to_le_bytes());
        }
        end
    };

    // the physical block: every buffer in the order the old ones had
    let mut buffers: Vec<(usize, usize, &[u8])> = Vec::new();
    for (g, w) in geometries.iter().zip(&written) {
        buffers.push((g.vd, g.vb, &w.vertex_data));
        buffers.push((g.md, g.mb, &w.meshlet_data));
    }
    buffers.sort_unstable_by_key(|b| b.0);
    let mut physical = Vec::new();
    for (_, record, bytes) in buffers {
        physical.resize(physical.len().next_multiple_of(16), 0);
        put(&mut out, record + 0x18, &(0x6000_0000 + physical.len() as u64).to_le_bytes());
        put(&mut out, record + 8, &((bytes.len() / 4) as u32).to_le_bytes());
        physical.extend(bytes);
    }
    let length = physical_length(data.len() - r.virt, physical.len());
    physical.resize(length, 0);

    // the records of the geometries
    for (g, w) in geometries.iter().zip(&written) {
        // most geometries repeat the vertex buffer's length and unit
        if data[g.at + 0x58..g.at + 0x60] == data[g.vb + 8..g.vb + 0x10] {
            out.copy_within(g.vb + 8..g.vb + 0x10, g.at + 0x58);
        }
        for &(s, o) in &w.offsets {
            put(&mut out, g.decl + 4 * s, &(o as u32).to_le_bytes());
        }
        put(&mut out, g.decl + 0x138, &((w.vertices as u32) << 10 | r.u32(g.decl + 0x138)? & 0x3FF).to_le_bytes());
        put(&mut out, g.mo + 8, &(w.meshlets as u16).to_le_bytes());
        put(&mut out, g.mo + 0xA, &(w.triangles as u16).to_le_bytes());
        put(&mut out, g.mo + 0xC, &((w.references as u32) << 8 | r.u32(g.mo + 0xC)? & 0x8000_00FF).to_le_bytes());
    }
    put_bounds(&mut out, &r, drawable, &models, &written)?;
    out.extend(physical);
    Ok((out, virt))
}

/// The virtual offset of the part's only drawable.
fn drawable(r: &R) -> Result<usize> {
    match locate(r.d, r.virt)?.as_slice() {
        [(d, _)] => Ok(*d),
        found => bail!("a ped's part has one drawable, the entry has {}", found.len()),
    }
}

/// The models and geometries of every level.
fn walk(r: &R, drawable: usize) -> Result<(Vec<Model>, Vec<Geometry>)> {
    let (mut models, mut out) = (Vec::new(), Vec::new());
    for level in 0..4 {
        for (model, m) in model_list(r, drawable, level)?.unwrap_or_default().into_iter().enumerate() {
            let list = r.v(m + 8).context("model without geometries")?;
            // written without another look, as the geometries' records are
            ensure!(m + 0x38 <= r.virt, "a record of the part runs past the end");
            let first = out.len();
            for geometry in 0..r.u16(m + 0x36)? as usize {
                let at = r.v(list + 8 * geometry).context("geometry pointer")?;
                let vb = r.v(at + 8).context("no vertex buffer")?;
                let mo = r.v(at + 0x40).context("no meshlets")?;
                let mb = r.v(mo).context("no meshlet buffer")?;
                let g = Geometry {
                    place: Place { level, model, geometry },
                    at,
                    vb,
                    decl: r.v(vb + 0x40).context("no vertex declaration")?,
                    mo,
                    mb,
                    vd: r.p(vb + 0x18).context("vertex data not in the physical block")?,
                    md: r.p(mb + 0x18).context("meshlets not in the physical block")?,
                };
                // these are written without another look, so they have to lie in the virtual block
                for (start, size) in [(g.at, 0x60), (g.vb, 0x48), (g.decl, 0x13C), (g.mo, 0x10), (g.mb, 0x20)] {
                    ensure!(start + size <= r.virt, "a record of the part runs past the end");
                }
                ensure!(r.u16(vb + 0xC)? == 4 && r.u16(mb + 0xC)? == 4, "the part's buffers are not counted in units of 4 bytes");
                let flags = r.u16(g.md + 2)?;
                ensure!(flags == FLAGS, "meshlet flags 0x{flags:04x} are not a ped's part's");
                out.push(g);
            }
            models.push(Model { at: m, geometries: first..out.len() });
        }
    }
    Ok((models, out))
}

/// Refuses a part where two geometries share a record or a buffer, and one with something else than the buffers in
/// the physical block: that block is written anew.
fn own_buffers(r: &R, geometries: &[Geometry]) -> Result<()> {
    let mut seen = BTreeSet::new();
    for g in geometries {
        ensure!([g.at, g.vb, g.decl, g.mo, g.mb, g.vd, g.md].into_iter().all(|o| seen.insert(o)), "two geometries of the part share a buffer");
    }
    let pointers: BTreeSet<usize> = geometries.iter().flat_map(|g| [g.vb + 0x18, g.mb + 0x18]).collect();
    if let Some(o) = (0..r.virt.saturating_sub(7)).step_by(8).find(|&o| r.p(o).is_some() && !pointers.contains(&o)) {
        bail!("the pointer at 0x{o:x} leads to a part of the physical block that is neither vertices nor meshlets");
    }
    Ok(())
}

/// The weights of a vertex as bytes that add up to 255, the largest first, `slots` of them at most.
fn in_bytes(bones: &[(u32, f64)], slots: usize) -> Result<Vec<(u32, u8)>> {
    let mut sums: BTreeMap<u32, f64> = BTreeMap::new();
    for &(b, w) in bones {
        ensure!(w.is_finite() && w >= 0.0, "a weight of {w}");
        *sums.entry(b).or_default() += w;
    }
    let mut all: Vec<(u32, f64)> = sums.into_iter().filter(|w| w.1 > 0.0).collect();
    // a stable sort: of two as heavy, the lower hash first
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    all.truncate(slots);
    // by the largest first, so the sum of large weights stays a number
    let largest = all.first().context("no bone has a weight")?.1;
    let total: f64 = all.iter().map(|w| w.1 / largest).sum();
    let exact: Vec<f64> = all.iter().map(|w| w.1 / largest / total * 255.0).collect();
    let mut out: Vec<(u32, u8)> = all.iter().zip(&exact).map(|(w, e)| (w.0, *e as u8)).collect();
    let left = 255 - out.iter().map(|w| w.1 as usize).sum::<usize>();
    let mut order: Vec<usize> = (0..out.len()).collect();
    order.sort_by(|&a, &b| exact[b].fract().total_cmp(&exact[a].fract()));
    for &i in order.iter().cycle().take(left) {
        out[i].1 += 1;
    }
    out.retain(|w| w.1 > 0);
    out.sort_by_key(|w| std::cmp::Reverse(w.1));
    Ok(out)
}

/// The buffers of the geometry `g` with the mesh; `number` is each bone's place in the model's list.
fn encode(r: &R, g: &Geometry, mesh: &carwrite::Mesh, weights: &[Vec<(u32, u8)>], number: &HashMap<u32, u32>) -> Result<Written> {
    let total = mesh.vertices.len();
    ensure!(total <= 65_536, "{total} vertices are more than the 65,536 a geometry can hold");
    let (sizes, formats) = (g.decl + 0xD0, g.decl + 0x104);
    let n = (r.u32(g.decl + 0x138)? >> 10) as usize;
    ensure!(n > 0, "the geometry has no vertices of its own to take the rest from");
    let sets = 1 + (r.d[sizes + 17] != 0) as usize;
    ensure!(r.d[sizes + 16] != 0 && r.d[sizes + 20] != 0 && (r.d[sizes + 21] != 0) == (sets == 2), "the geometry's weights and bone numbers do not go together");
    // slot, offset and bytes of each stream, in the order of the offsets
    let mut streams = Vec::new();
    for s in (0..52).filter(|&s| r.d[sizes + s] != 0) {
        let (size, format) = (r.d[sizes + s], r.d[formats + s]);
        ensure!(STREAMS.contains(&(s, size, format)) || s == 33 && SLOT_33[sets - 1] == (size, format), "vertex stream {s} of {size} bytes, format 0x{format:x}, is not handled");
        let o = r.u32(g.decl + 4 * s)? as usize;
        ensure!(o >= HEADER && g.vd + o + n * size as usize <= r.d.len(), "vertex stream {s} runs past the end");
        streams.push((o, s, size as usize));
    }
    ensure!([0, 4].iter().all(|k| streams.iter().any(|s| s.1 == *k)), "the geometry has no positions or no normals");
    streams.sort_unstable();

    // positions, on a grid of their own
    let (lo, hi) = bounds(mesh.vertices.iter().map(|v| v.position));
    let axes = field_axes(r.u32(g.vd + 0x6C)?)?;
    let grid = Grid { offset: axes.map(|a| lo[a] as f32), scale: [0, 1, 2].map(|k| (((hi[axes[k]] - lo[axes[k]]) / FIELD_MAX[k]) as f32).max(1e-9)), axes };
    let packed: Vec<u64> = mesh.vertices.iter().map(|v| grid.pack(v.position)).collect();
    let positions: Vec<[f64; 3]> = packed.iter().map(|&q| grid.unpack(q)).collect();

    // the triangles
    let meshlets: Vec<_> = group(&mesh.triangles, &positions).into_iter().map(|ts| meshlet(ts.iter().map(|&t| mesh.triangles[t]).collect(), 0)).collect();
    ensure!(meshlets.len() <= MESHLETS, "the mesh makes {} meshlets, more than the {MESHLETS} a geometry can hold", meshlets.len());
    let references: usize = meshlets.iter().map(|m| m.references.len()).sum();
    limits(mesh.triangles.len(), references)?;

    // the vertex data
    let mut vertex_data = r.d[g.vd..g.vd + HEADER].to_vec();
    for k in 0..3 {
        put(&mut vertex_data, 0x60 + 4 * k, &grid.offset[k].to_le_bytes());
        put(&mut vertex_data, 0x70 + 4 * k, &grid.scale[k].to_le_bytes());
    }
    let mut offsets = Vec::with_capacity(streams.len());
    for &(o, s, size) in &streams {
        offsets.push((s, vertex_data.len()));
        let own = |i: usize| &r.d[g.vd + o + i * size..g.vd + o + (i + 1) * size];
        let format = r.d[formats + s];
        // the four weights of the set this stream belongs to
        let set = |i: usize, set: usize| (0..4).map(move |k| weights[i].get(4 * set + k));
        match s {
            0 => vertex_data.extend(packed.iter().flat_map(|q| q.to_le_bytes())),
            4 => {
                let kept = if format == 0x29 { 1 << 31 } else { 0 };
                // without a stream of its own the tangent is in the normal's word
                let both = format == 0x29 && !streams.iter().any(|s| (9..=11).contains(&s.1));
                for v in &mesh.vertices {
                    let w = encode_normal(format, kept, unit(v.normal).map(|c| c as f32)).context("the normals' format")?;
                    let w = if both { encode_tangent(w, v.tangent) } else { w };
                    vertex_data.extend(w.to_le_bytes());
                }
            }
            9..=11 => {
                for v in &mesh.vertices {
                    let [x, y, z, side] = v.tangent;
                    let f = unit([x, y, z]).map(|c| ((c * 0.5 + 0.5) * 1023.0).round_ties_even() as u32);
                    let side = if side > 0.0 { 3 << 30 } else { 0 };
                    vertex_data.extend((side | f[0] | f[1] << 10 | f[2] << 20).to_le_bytes());
                }
            }
            16 | 17 => vertex_data.extend((0..total).flat_map(|i| set(i, s - 16).map(|w| w.map_or(0, |w| w.1)))),
            20 | 21 => {
                for i in 0..total {
                    for w in set(i, s - 20) {
                        // a number without a weight is the first bone's
                        let b = number[&w.unwrap_or(&weights[i][0]).0];
                        if size == 16 {
                            vertex_data.extend(b.to_le_bytes());
                        } else {
                            vertex_data.push(u8::try_from(b).ok().context("the geometry has 1 byte a bone number, its model follows more than 256 bones")?);
                        }
                    }
                }
            }
            // a set the mesh does not have: the stock bodies hold one value in the sets they don't use
            29..=31 if mesh.vertices.iter().all(|v| v.uv[s - 28].is_none()) => vertex_data.extend(commonest((0..n).map(own)).repeat(total)),
            28..=31 => {
                for (i, v) in mesh.vertices.iter().enumerate() {
                    let uv = v.uv[s - 28].or(v.uv[0]).unwrap_or_default();
                    if size == 8 {
                        vertex_data.extend(uv.iter().flat_map(|&c| (c as f32).to_le_bytes()));
                    } else {
                        let q = short(uv).with_context(|| format!("the texture coordinate of vertex {i} is not between -4 and 4"))?;
                        vertex_data.extend(q.iter().flat_map(|c| c.to_le_bytes()));
                    }
                }
            }
            26 => {
                // the first two bytes name a region that clothes over it can hide; none
                let rest = commonest((0..n).map(|i| &own(i)[2..]));
                vertex_data.extend([0, 0, rest[0], rest[1]].repeat(total));
            }
            24 if size == 4 => vertex_data.extend(CLEAN.repeat(total)),
            25 if size == 4 => vertex_data.extend([0u8; 4].repeat(total)),
            _ => vertex_data.extend(commonest((0..n).map(own)).repeat(total)),
        }
    }
    // the words 1 to 22 of the header name streams, or a place `k` bytes a vertex into one, from the header's half on
    for k in 1..23 {
        let w = r.u32(g.vd + 4 * k)?;
        if w != 0 {
            let p = (w >> 8) as usize + 64;
            let i = streams.iter().position(|&(o, _, size)| (o..o + n * size).contains(&p) && (p - o) % n == 0).with_context(|| format!("word {k} of the vertex data names no stream"))?;
            let new = offsets[i].1 + (p - streams[i].0) / n * total;
            put(&mut vertex_data, 4 * k, &(((new - 64) as u32) << 8 | w & 0xFF).to_le_bytes());
        }
    }
    let meshlet_data = meshlet_block(&meshlets, &positions, FLAGS)?;
    let used: BTreeSet<u32> = mesh.triangles.iter().flatten().copied().collect();
    let (lo, hi) = bounds(used.iter().map(|&v| positions[v as usize]));
    Ok(Written { vertex_data, meshlet_data, offsets, vertices: total, triangles: mesh.triangles.len(), references, meshlets: meshlets.len(), lo: lo.map(|c| c as f32), hi: hi.map(|c| c as f32) })
}

/// Slot 24, a value some of the game's clothes have and half of them are close to. With the 0xFFFFFFFF some bodies hold
/// there, dark clothes get light patches.
const CLEAN: [u8; 4] = [0x1A, 0x02, 0x18, 0xFF];

/// The value most of `values` have; of several as common, the lowest.
fn commonest<'a>(values: impl Iterator<Item = &'a [u8]>) -> &'a [u8] {
    let mut counts: BTreeMap<&[u8], usize> = BTreeMap::new();
    for v in values {
        *counts.entry(v).or_default() += 1;
    }
    counts.iter().rev().max_by_key(|(_, n)| **n).map_or(&[], |(v, _)| v)
}

/// The length of a physical block that holds `need` bytes and has the memory blocks of one of `old` bytes: the page
/// map has a slot for its whole 64 KiB blocks and one for the rest.
fn physical_length(old: usize, need: usize) -> usize {
    match (old & 0xFFFF_0000 != 0, old & 0xFFF0 != 0) {
        (true, true) => need.next_multiple_of(BLOCK) + 16,
        (false, true) if need <= 0xFFF0 => need.next_multiple_of(16).max(16),
        _ => need.next_multiple_of(BLOCK),
    }
}

/// Writes the boxes of the geometries and models, the tilted boxes with plain axes, and the drawable's box and sphere.
/// The drawable's box lies 1 m above the one of the vertices, which count from a point 1 m over the ground.
fn put_bounds(out: &mut [u8], r: &R, drawable: usize, models: &[Model], written: &[Written]) -> Result<()> {
    let union = |all: &[Written]| {
        all.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), w| ([0, 1, 2].map(|k| lo[k].min(w.lo[k])), [0, 1, 2].map(|k| hi[k].max(w.hi[k]))))
    };
    let floats = |f: &[f32]| f.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>();
    for m in models {
        let own = &written[m.geometries.clone()];
        let boxes = r.v(m.at + 0x18).context("a model of the part has no box")?;
        // one geometry has one box, more have the box of them all first
        let all = (own.len() > 1).then(|| union(own));
        let each = all.into_iter().chain(own.iter().map(|w| (w.lo, w.hi)));
        let bytes: Vec<u8> = each.flat_map(|(lo, hi)| floats(&[lo[0], lo[1], lo[2], lo[0], hi[0], hi[1], hi[2], hi[0]])).collect();
        ensure!(boxes + bytes.len() <= r.virt, "a model's boxes run past the end");
        put(out, boxes, &bytes);
    }
    if let Some(e) = r.v(drawable + 0xB0) {
        let count = r.u16(e + 0x48)? as usize;
        ensure!(count == written.len(), "the part has {count} tilted boxes for {} geometries", written.len());
        let boxes = r.v(e + 0x40).context("the part's tilted boxes are not in the virtual block")?;
        ensure!(boxes + 0x50 * count <= r.virt, "the part's tilted boxes run past the end");
        for (i, w) in written.iter().enumerate() {
            let axes = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
            put(out, boxes + 0x50 * i, &floats(&[&[w.lo[0], w.lo[1], w.lo[2], 0.0, w.hi[0], w.hi[1], w.hi[2], 0.0][..], &axes[..]].concat()));
        }
    }
    let (mut lo, mut hi) = union(written);
    (lo[2], hi[2]) = (lo[2] + 1.0, hi[2] + 1.0);
    let half = [0, 1, 2].map(|k| (hi[k] as f64 - lo[k] as f64) / 2.0);
    ensure!(drawable + 0x50 <= r.virt, "the drawable runs past the end");
    for k in 0..3 {
        put(out, drawable + 0x20 + 4 * k, &((lo[k] as f64 + half[k]) as f32).to_le_bytes());
        put(out, drawable + 0x30 + 4 * k, &lo[k].to_le_bytes());
        put(out, drawable + 0x40 + 4 * k, &hi[k].to_le_bytes());
    }
    put(out, drawable + 0x2C, &(half.iter().map(|h| h * h).sum::<f64>().sqrt() as f32).to_le_bytes());
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model;

    pub(crate) const VIRT: usize = 0x2000;
    const DRAWABLE: usize = 0x320;
    /// Where the lists of bones of the two models are, and how many bones they name.
    const LISTS: [(usize, usize); 2] = [(0x260, 3), (0x270, 1)];
    const MODELS: [usize; 2] = [0x140, 0x180];
    const PLACES: [Place; 3] = [Place { level: 0, model: 0, geometry: 0 }, Place { level: 0, model: 0, geometry: 1 }, Place { level: 1, model: 0, geometry: 0 }];
    /// The room of a geometry in the physical block, and its meshlets' place there.
    const ROOM: usize = 0x400;
    const MESHLET_AT: usize = 0x300;

    /// Slot, bytes, format, word of the header and its code. The first geometry of the first model has two sets of
    /// weights with four bytes a bone number, the others have one set with one byte.
    fn streams(two_sets: bool) -> Vec<(usize, usize, u8, usize, u32)> {
        let mut all = vec![(0, 8, 0x10, 0, 0x42), (4, 4, 0x29, 2, 0x21), (9, 4, 0x18, 11, 0x27), (16, 4, 0x1C, 6, 0x26)];
        if two_sets {
            all.extend([(17, 4, 0x1C, 7, 0x26), (20, 16, 0x03, 8, 0x13), (21, 16, 0x03, 9, 0x13), (24, 4, 0x1C, 1, 0x26), (25, 4, 0x1C, 12, 0x26), (26, 4, 0x1C, 13, 0x26), (28, 4, 0x26, 3, 0x28), (33, 16, 0x02, 17, 0x12)]);
        } else {
            all.extend([(20, 4, 0x1E, 8, 0x29), (24, 4, 0x1C, 1, 0x26), (26, 4, 0x1C, 13, 0x26), (28, 8, 0x10, 3, 0x42), (29, 4, 0x26, 4, 0x28), (33, 8, 0x0A, 17, 0x32)]);
        }
        all
    }

    fn virtual_pointer(o: usize) -> [u8; 8] {
        (0x5000_0000 + o as u64).to_le_bytes()
    }

    fn records(i: usize) -> (usize, usize, usize, usize, usize) {
        let g = 0x400 + 0x400 * i;
        (g, g + 0x80, g + 0x100, g + 0x280, g + 0x2C0)
    }

    /// How many triangles the records of a part's geometries say, in the order of its places.
    pub(crate) fn triangles(d: &[u8], virt: usize) -> Vec<usize> {
        let r = R { d, virt };
        walk(&r, drawable(&r).unwrap()).unwrap().1.iter().map(|g| r.u16(g.mo + 0xA).unwrap() as usize).collect()
    }

    /// A part made here: level 0 has a model of two geometries, level 1 a model of one. Each geometry has four vertices.
    pub(crate) fn part() -> Vec<u8> {
        let v = virtual_pointer;
        let mut d = vec![0u8; VIRT + 3 * ROOM];
        put(&mut d, 0x08, &v(0x40));
        put(&mut d, 0x48, &[1, 1]);
        put(&mut d, 0x18, &v(DRAWABLE));
        put(&mut d, 0x80, &[7; 16]);
        put(&mut d, DRAWABLE + 0x50, &v(0x100));
        put(&mut d, DRAWABLE + 0x58, &v(0x110));
        put(&mut d, DRAWABLE + 0xB0, &v(0x280));
        put(&mut d, 0x280 + 0x40, &v(0x1000));
        put(&mut d, 0x280 + 0x48, &3u16.to_le_bytes());
        for (m, (geometries, boxes, count)) in [(0x1C0, 0x1E0, 2u16), (0x1D0, 0x240, 1)].into_iter().enumerate() {
            let (at, (list, bones)) = (MODELS[m], LISTS[m]);
            put(&mut d, 0x100 + 0x10 * m, &v(0x120 + 8 * m));
            put(&mut d, 0x108 + 0x10 * m, &1u16.to_le_bytes());
            put(&mut d, 0x120 + 8 * m, &v(at));
            put(&mut d, at + 8, &v(geometries));
            put(&mut d, at + 0x14, &(bones as u16).to_le_bytes());
            put(&mut d, at + 0x18, &v(boxes));
            put(&mut d, at + 0x28, &v(list));
            (d[at + 0x30], d[at + 0x31]) = (bones as u8, 5);
            put(&mut d, at + 0x36, &count.to_le_bytes());
            for b in 0..bones {
                put(&mut d, list + 4 * b, &(100 * (b as u32 + 1)).to_le_bytes());
            }
        }
        for i in 0..3 {
            let (g, vb, decl, mo, mb) = records(i);
            put(&mut d, [0x1C0, 0x1C8, 0x1D0][i], &v(g));
            put(&mut d, g + 8, &v(vb));
            put(&mut d, g + 0x2C, &(if i < 2 { 3u32 } else { 1 }).to_le_bytes());
            put(&mut d, g + 0x40, &v(mo));
            put(&mut d, vb + 0xC, &4u16.to_le_bytes());
            put(&mut d, vb + 0x18, &(0x6000_0000 + (ROOM * i) as u64).to_le_bytes());
            put(&mut d, vb + 0x40, &v(decl));
            put(&mut d, mo, &v(mb));
            put(&mut d, mo + 0xC, &0x8000_0000u32.to_le_bytes());
            put(&mut d, mb + 0xC, &4u16.to_le_bytes());
            put(&mut d, mb + 0x18, &(0x6000_0000 + (ROOM * i + MESHLET_AT) as u64).to_le_bytes());
            let vd = VIRT + ROOM * i;
            put(&mut d, vd + 0x6C, &2u32.to_le_bytes());
            put(&mut d, vd + 23 * 4, &0x55u32.to_le_bytes());
            let mut at = HEADER;
            for (s, size, format, word, code) in streams(i == 0) {
                put(&mut d, decl + 4 * s, &(at as u32).to_le_bytes());
                (d[decl + 0xD0 + s], d[decl + 0x104 + s]) = (size as u8, format);
                put(&mut d, vd + 4 * word, &((at as u32 - 64) << 8 | code).to_le_bytes());
                if s == 0 {
                    // the second half of the positions has a word of its own
                    put(&mut d, vd + 4 * 20, &((at as u32 + 4 * 4 - 64) << 8 | 0x99).to_le_bytes());
                }
                // three vertices agree on the values the mesh does not have
                for k in 0..4 {
                    let value = [if k == 1 { 0x11 } else { 0x40 + s as u8 }; 16];
                    put(&mut d, vd + at + k * size, &value[..size]);
                }
                at += 4 * size;
            }
            assert!(at <= MESHLET_AT);
            put(&mut d, vb + 8, &(at as u32 / 4).to_le_bytes());
            let bytes: usize = streams(i == 0).iter().map(|s| s.1).sum();
            put(&mut d, decl + 0x138, &(4u32 << 10 | 4 * bytes as u32 + 1).to_le_bytes());
            d.copy_within(vb + 8..vb + 0x10, g + 0x58);
            let block = meshlet_block(&[meshlet(vec![[0, 1, 2], [0, 2, 3]], 0)], &[[0.0; 3]; 4], FLAGS).unwrap();
            put(&mut d, vd + MESHLET_AT, &block);
            put(&mut d, mb + 8, &(block.len() as u32 / 4).to_le_bytes());
        }
        // the last geometry does not repeat its vertex buffer's length
        put(&mut d, records(2).0 + 0x58, &[3; 8]);
        d
    }

    /// A sheet of `n` by `n` squares, `z` high, its vertices on the bones of `bones` in turn.
    fn sheet(n: u32, z: f64, bones: &[Vec<(u32, f64)>]) -> Mesh {
        let mut mesh = Mesh::default();
        for i in 0..=n {
            for j in 0..=n {
                let (x, y) = (i as f64 / n as f64, j as f64 / n as f64 * 0.5);
                mesh.shape.vertices.push(carwrite::Vertex { position: [x, y, z + 0.1 * x], normal: [0.0, 0.6, 0.8], tangent: [1.0, 0.0, 0.0, if j % 2 == 0 { 1.0 } else { -1.0 }], uv: [Some([x, y]), None, None, None], colours: [None; 2], like: None, bone: None });
                mesh.bones.push(bones[mesh.bones.len() % bones.len()].clone());
            }
        }
        for (i, j) in (0..n).flat_map(|i| (0..n).map(move |j| (i, j))) {
            let [a, b, c, d] = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)].map(|(i, j)| i * (n + 1) + j);
            mesh.shape.triangles.extend([[a, b, c], [a, c, d]]);
        }
        mesh
    }

    fn meshes() -> Vec<(Place, Mesh)> {
        let six = (0..6).map(|b| (100 + b, 6.0 - b as f64)).collect();
        PLACES.into_iter().zip([sheet(20, 0.0, &[six, vec![(500, 1.0)]]), sheet(3, 1.0, &[vec![(100, 0.5), (700, 0.5)]]), sheet(2, -1.0, &[vec![(9, 2.0)]])]).collect()
    }

    fn word32(d: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(d[at..at + 4].try_into().unwrap())
    }

    fn word16(d: &[u8], at: usize) -> u16 {
        u16::from_le_bytes(d[at..at + 2].try_into().unwrap())
    }

    fn floats<const N: usize>(d: &[u8], at: usize) -> [f32; N] {
        std::array::from_fn(|k| f32::from_bits(word32(d, at + 4 * k)))
    }

    /// The part reads back as the meshes: the triangles, the places, and the bones by their hashes.
    fn compare(out: &[u8], virt: usize, meshes: &[(Place, Mesh)]) {
        let drawables = model::drawables(out, virt).unwrap();
        // the reader shows the levels below the first as drawables of their own, or not at all
        let level: Vec<_> = meshes.iter().filter(|m| m.0.level == 0).collect();
        assert_eq!(drawables[0].geometries.len(), level.len());
        for (g, (place, mesh)) in drawables[0].geometries.iter().zip(level) {
            let slots = if place.geometry == 0 { 8 } else { 4 };
            assert_eq!(g.indices.len(), 3 * mesh.shape.triangles.len());
            let sorted = |t: &[u32]| {
                let first = (0..3).min_by_key(|&k| t[k]).unwrap();
                [0, 1, 2].map(|k| t[(first + k) % 3])
            };
            let mut got: Vec<_> = g.indices.chunks(3).map(sorted).collect();
            let mut want: Vec<_> = mesh.shape.triangles.iter().map(|t| sorted(t)).collect();
            got.sort_unstable();
            want.sort_unstable();
            assert_eq!(got, want);
            for (i, v) in mesh.shape.vertices.iter().enumerate() {
                for k in 0..3 {
                    assert!((g.positions[i][k] as f64 - v.position[k]).abs() < 2e-5);
                    assert!((g.normals[i][k] as f64 - v.normal[k]).abs() < 3e-3);
                }
                assert!((0..2).all(|k| (g.uvs.as_ref().unwrap()[i][k] as f64 - v.uv[0].unwrap()[k]).abs() < 1e-4));
                let read: Vec<(u32, u8)> = g.joints[i].iter().zip(g.weights[i]).filter(|w| w.1 != 0).map(|(&j, w)| (drawables[0].bones[j as usize].hash, w)).collect();
                assert_eq!(read, in_bytes(&mesh.bones[i], slots).unwrap());
            }
        }
    }

    #[test]
    fn every_geometry_gets_its_mesh() {
        let (d, meshes) = (part(), meshes());
        let (out, virt) = write(&d, VIRT, &meshes).unwrap();
        compare(&out, virt, &meshes);
        // the first model now has 8 bones where 3 fit, the second still has one
        let list = word32(&out, MODELS[0] + 0x28) as usize - 0x5000_0000;
        assert_eq!((list, virt), (VIRT, VIRT + 32));
        assert_eq!((0..8).map(|k| word32(&out, list + 4 * k)).collect::<Vec<_>>(), [100, 101, 102, 103, 104, 105, 500, 700]);
        assert_eq!((word16(&out, MODELS[0] + 0x14), out[MODELS[0] + 0x30], word32(&out, records(1).0 + 0x2C)), (8, 8, 8));
        assert_eq!((word32(&out, MODELS[1] + 0x28), word32(&out, LISTS[1].0), word16(&out, MODELS[1] + 0x14)), (0x5000_0000 + LISTS[1].0 as u32, 9, 1));
        // nothing outside the records changed at the root
        assert_eq!(out[..0x100], d[..0x100]);
    }

    #[test]
    fn a_shorter_list_of_bones_stays_in_its_place() {
        let mut meshes = meshes();
        for m in &mut meshes {
            m.1.bones.fill(vec![(42, 1.0)]);
        }
        let (out, virt) = write(&part(), VIRT, &meshes).unwrap();
        compare(&out, virt, &meshes);
        assert_eq!(virt, VIRT);
        assert_eq!([0, 4, 8].map(|k| word32(&out, LISTS[0].0 + k)), [42, 0, 0]);
        assert_eq!((word32(&out, MODELS[0] + 0x28), word16(&out, MODELS[0] + 0x14)), (0x5000_0000 + LISTS[0].0 as u32, 1));
    }

    #[test]
    fn the_buffers_and_their_records() {
        let (d, meshes) = (part(), meshes());
        let (out, virt) = write(&d, VIRT, &meshes).unwrap();
        let mut end = virt;
        for (i, (_, mesh)) in meshes.iter().enumerate() {
            let (g, vb, decl, mo, mb) = records(i);
            let n = mesh.shape.vertices.len();
            let vd = virt + word32(&out, vb + 0x18) as usize - 0x6000_0000;
            let md = virt + word32(&out, mb + 0x18) as usize - 0x6000_0000;
            assert_eq!(vd, end.next_multiple_of(16));
            let mut at = HEADER;
            for (s, size, _, word, code) in streams(i == 0) {
                assert_eq!(word32(&out, decl + 4 * s) as usize, at);
                assert_eq!(word32(&out, vd + 4 * word), (at as u32 - 64) << 8 | code);
                let value = |k: usize| &out[vd + at + k * size..vd + at + (k + 1) * size];
                match s {
                    0 => assert_eq!(word32(&out, vd + 4 * 20), (at as u32 + 4 * n as u32 - 64) << 8 | 0x99),
                    // the tangent has a stream of its own
                    4 => assert!((0..n).all(|k| word32(value(k), 0) >> 20 == 1 << 11)),
                    9 => assert!((0..n).all(|k| word32(value(k), 0) >> 30 == if mesh.shape.vertices[k].tangent[3] > 0.0 { 3 } else { 0 })),
                    // the value most of the old vertices had; the meshes have no second set of texture coordinates
                    29 | 33 => assert!((0..n).all(|k| value(k).iter().all(|&b| b == 0x40 + s as u8))),
                    // clothes without wear, whatever the old body had
                    24 => assert!((0..n).all(|k| value(k) == [0x1A, 0x02, 0x18, 0xFF])),
                    25 => assert!((0..n).all(|k| value(k) == [0; 4])),
                    26 => assert!((0..n).all(|k| value(k) == [0, 0, 0x5A, 0x5A])),
                    _ => {}
                }
                at += n * size;
            }
            assert_eq!(word32(&out, vd + 4 * 23), 0x55);
            assert_eq!(word32(&out, vb + 8) as usize * 4, at);
            assert_eq!(word32(&out, decl + 0x138), (n as u32) << 10 | word32(&d, decl + 0x138) & 0x3FF);
            assert_eq!(out[g + 0x58..g + 0x60] == out[vb + 8..vb + 0x10], i < 2);
            assert_eq!(md, (vd + at).next_multiple_of(16));
            let (count, triangles, references) = (word16(&out, md), word32(&out, md + 4), word32(&out, md + 8));
            assert_eq!((word16(&out, mo + 8), word16(&out, mo + 0xA) as u32, word32(&out, mo + 0xC)), (count, triangles, references << 8 | 0x8000_0000));
            assert_eq!((triangles as usize, word16(&out, md + 2)), (mesh.shape.triangles.len(), FLAGS));
            // no bone table: the references are the last thing in the buffer
            let length = 12 + 16 * count as usize + 4 * triangles as usize + 2 * references as usize;
            assert_eq!(word32(&out, mb + 8) as usize * 4, length.next_multiple_of(16));
            end = md + length;
        }
        assert_eq!(out.len(), end.next_multiple_of(16));
    }

    #[test]
    fn a_tangent_without_a_stream_goes_into_the_normals_word() {
        let meshes = meshes();
        let words = |d: &[u8]| {
            let (out, virt) = write(d, VIRT, &meshes).unwrap();
            let (_, vb, decl, _, _) = records(0);
            let at = virt + word32(&out, vb + 0x18) as usize - 0x6000_0000 + word32(&out, decl + 4 * 4) as usize;
            (0..meshes[0].1.shape.vertices.len()).map(|k| word32(&out, at + 4 * k)).collect::<Vec<_>>()
        };
        let mut d = part();
        let with = words(&d);
        let (_, _, decl, _, _) = records(0);
        (d[decl + 0xD0 + 9], d[decl + 0x104 + 9]) = (0, 0);
        put(&mut d, VIRT + 4 * 11, &[0; 4]);
        let own = words(&d);
        for ((w, own), v) in own.iter().zip(&with).zip(&meshes[0].1.shape.vertices) {
            assert_eq!(*w, encode_tangent(*own, v.tangent));
            assert_eq!(w >> 30 & 1, (v.tangent[3] < 0.0) as u32);
        }
        assert_ne!(own[0] >> 30, own[1] >> 30);
    }

    #[test]
    fn the_boxes_follow_the_meshes() {
        let (out, _) = write(&part(), VIRT, &meshes()).unwrap();
        let near = |a: &[f32], b: &[f32]| assert!(a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4), "{a:?} {b:?}");
        let each = [[0.0, 0.0, 0.0, 0.0, 1.0, 0.5, 0.1, 1.0], [0.0, 0.0, 1.0, 0.0, 1.0, 0.5, 1.1, 1.0], [0.0, 0.0, -1.0, 0.0, 1.0, 0.5, -0.9, 1.0]];
        near(&floats::<8>(&out, 0x1E0), &[0.0, 0.0, 0.0, 0.0, 1.0, 0.5, 1.1, 1.0]);
        for (at, want) in [0x200, 0x220, 0x240].into_iter().zip(each) {
            near(&floats::<8>(&out, at), &want);
        }
        for (i, mut want) in each.into_iter().enumerate() {
            (want[3], want[7]) = (0.0, 0.0);
            near(&floats::<8>(&out, 0x1000 + 0x50 * i), &want);
            near(&floats::<12>(&out, 0x1020 + 0x50 * i), &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        }
        // 1 m higher
        near(&floats::<8>(&out, DRAWABLE + 0x30), &[0.0, 0.0, 0.0, 0.0, 1.0, 0.5, 2.1, 0.0]);
        near(&floats::<4>(&out, DRAWABLE + 0x20), &[0.5, 0.25, 1.05, (0.25f32 + 0.0625 + 1.1025).sqrt()]);
    }

    #[test]
    fn a_blank_geometry_draws_nothing() {
        let mut meshes = meshes();
        meshes[1].1 = blank(100, [0.5, 0.25, 0.0]);
        let (out, virt) = write(&part(), VIRT, &meshes).unwrap();
        let g = &model::drawables(&out, virt).unwrap()[0].geometries[1];
        assert_eq!(g.indices.len(), 3);
        assert!(g.positions.iter().all(|p| *p == g.positions[0]));
        // no number that is not one, in the boxes or in the grid
        assert!(floats::<4>(&out, DRAWABLE + 0x20).iter().all(|f| f.is_finite()));
    }

    #[test]
    fn weights_add_up_to_255() {
        assert_eq!(in_bytes(&[(5, 1.0)], 4).unwrap(), [(5, 255)]);
        assert_eq!(in_bytes(&[(5, 1.0), (3, 1.0)], 4).unwrap(), [(3, 128), (5, 127)]);
        // one bone named twice, and one without a weight
        assert_eq!(in_bytes(&[(5, 1.0), (3, 0.0), (5, 2.0), (4, 1.0)], 4).unwrap(), [(5, 191), (4, 64)]);
        assert_eq!(in_bytes(&(0..9).map(|b| (b, 1.0 + b as f64)).collect::<Vec<_>>(), 4).unwrap().iter().map(|w| w.0).collect::<Vec<_>>(), [8, 7, 6, 5]);
        assert_eq!(in_bytes(&[(1, 1e300), (2, 1e300)], 4).unwrap(), [(1, 128), (2, 127)]);
        for bones in 1..=8 {
            let all: Vec<(u32, f64)> = (0..bones).map(|b| (b, 1.0 / (b as f64 + 1.7))).collect();
            assert_eq!(in_bytes(&all, 8).unwrap().iter().map(|w| w.1 as u32).sum::<u32>(), 255);
        }
        for bad in [vec![], vec![(1, 0.0)], vec![(1, -1.0), (2, 2.0)], vec![(1, f64::NAN)], vec![(1, f64::INFINITY)]] {
            assert!(in_bytes(&bad, 4).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_physical_block_keeps_its_memory_blocks() {
        let blocks = |v: usize| (v / BLOCK > 0, v % BLOCK / 16 > 0);
        for need in [1, 16, 0xFFF0, 0xFFF1, 0x1_0000, 0x1_0001, 0x2_3450] {
            for old in [0x400, 0xFFF0, 0x1_0000, 0x3_0000, 0x3_0400] {
                let new = physical_length(old, need);
                assert!(new >= need, "{old:x} {need:x}");
                let count = |b: (bool, bool)| b.0 as usize + b.1 as usize;
                assert_eq!(count(blocks(new)), count(blocks(old)), "{old:x} {need:x}");
            }
        }
    }

    fn error(d: &[u8], meshes: &[(Place, Mesh)]) -> String {
        format!("{:#}", write(d, VIRT, meshes).unwrap_err())
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        let (d, all) = (part(), meshes());
        assert_eq!(error(&d, &all[..2]), "no mesh for geometry 0 in model 0 of level 1");
        assert_eq!(error(&d, &[all.clone(), all[..1].to_vec()].concat()), "two meshes for geometry 0 in model 0 of level 0");
        let mut other = all.clone();
        other[2].0.geometry = 1;
        assert_eq!(error(&d, &other), "the part has no geometry 1 in model 0 of level 1");
        let mut other = all.clone();
        other[0].1.bones.pop();
        assert_eq!(error(&d, &other), "440 vertices with bones, the mesh has 441");
        let mut other = all.clone();
        other[0].1.bones[7].clear();
        assert_eq!(error(&d, &other), "vertex 7: no bone has a weight");
        // the second geometry has a byte a bone number
        let mut other = all.clone();
        other[0].1 = sheet(20, 0.0, &(0..300).map(|b| vec![(b, 1.0)]).collect::<Vec<_>>());
        assert!(error(&d, &other).ends_with("the geometry has 1 byte a bone number, its model follows more than 256 bones"));
        // the first keeps the texture coordinates as integers
        let mut other = all.clone();
        other[0].1.shape.vertices[2].uv[0] = Some([4.5, 0.0]);
        assert!(error(&d, &other).ends_with("the texture coordinate of vertex 2 is not between -4 and 4"));
    }

    #[test]
    fn a_part_of_another_make_is_refused() {
        let all = meshes();
        let (_, vb, decl, _, mb) = records(1);
        let broken = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut d = part();
            change(&mut d);
            error(&d, &all)
        };
        assert_eq!(broken(&|d| d.copy_within(records(0).1 + 0x18..records(0).1 + 0x20, vb + 0x18)), "two geometries of the part share a buffer");
        assert_eq!(broken(&|d| put(d, 0x1F00, &0x6000_0010u64.to_le_bytes())), "the pointer at 0x1f00 leads to a part of the physical block that is neither vertices nor meshlets");
        assert_eq!(broken(&|d| d[MODELS[0] + 0x31] = 0x31), "a model of the part does not name its bones by hash");
        assert_eq!(broken(&|d| put(d, 0x2C8, &4u16.to_le_bytes())), "the part has 4 tilted boxes for 3 geometries");
        assert_eq!(broken(&|d| put(d, MODELS[1] + 0x28, &virtual_pointer(LISTS[0].0))), "two models of the part share a list of bones");
        assert_eq!(broken(&|d| put(d, VIRT + ROOM + MESHLET_AT + 2, &0xC000u16.to_le_bytes())), "meshlet flags 0xc000 are not a ped's part's");
        let past = |d: &mut Vec<u8>| {
            let at = (0..VIRT - 8).step_by(8).find(|&o| d[o..o + 8] == virtual_pointer(MODELS[0])).unwrap();
            d.copy_within(MODELS[0]..MODELS[0] + 0x38, VIRT - 0x30);
            put(d, at, &virtual_pointer(VIRT - 0x30));
        };
        assert_eq!(broken(&past), "a record of the part runs past the end");
        assert_eq!(broken(&|d| d[mb + 0xC] = 2), "the part's buffers are not counted in units of 4 bytes");
        assert!(broken(&|d| d[decl + 0x104 + 24] = 0x10).ends_with("vertex stream 24 of 4 bytes, format 0x10, is not handled"));
        assert!(broken(&|d| put(d, VIRT + ROOM + 4 * 11, &0xFF_FF00u32.to_le_bytes())).ends_with("word 11 of the vertex data names no stream"));
    }

    #[test]
    fn a_changed_byte_does_not_stop_the_program() {
        let d = part();
        let small: Vec<(Place, Mesh)> = PLACES.into_iter().map(|p| (p, sheet(1, 0.0, &[vec![(100, 1.0), (300, 1.0)]]))).collect();
        let (mut written, mut refused) = (0, 0);
        for at in 0..d.len() {
            for value in [0, 0x7F, 0xFF, d[at] ^ 0x80, d[at].wrapping_add(1), d[at].wrapping_sub(1)] {
                let mut other = d.clone();
                other[at] = value;
                match std::panic::catch_unwind(|| write(&other, VIRT, &small)) {
                    Ok(Ok(_)) => written += 1,
                    Ok(Err(_)) => refused += 1,
                    Err(_) => panic!("byte 0x{at:x} as 0x{value:02x}"),
                }
            }
        }
        assert!(written > 1000 && refused > 1000, "{written} written, {refused} refused");
    }

    /// Writes stock parts back with their own meshes and compares. `VICERPF_PED_PARTS` is a file with a line a part:
    /// `<virtual bytes> <decoded .zdd>`.
    #[test]
    #[ignore]
    fn stock_parts_keep_their_meshes() {
        let Ok(list) = std::env::var("VICERPF_PED_PARTS") else {
            eprintln!("skipped: VICERPF_PED_PARTS is not set");
            return;
        };
        let (mut same, mut refused) = (0, BTreeMap::<String, usize>::new());
        for line in std::fs::read_to_string(list).unwrap().lines() {
            let (virt, path) = line.split_once(' ').unwrap();
            let (d, virt) = (std::fs::read(path).unwrap(), virt.parse::<usize>().unwrap());
            let result = (|| {
                let meshes = own_meshes(&d, virt)?;
                let (out, new) = write(&d, virt, &meshes)?;
                let again = own_meshes(&out, new).context("read back")?;
                for (a, b) in meshes.iter().zip(&again) {
                    let step = 1e-4;
                    ensure!(a.1.shape.vertices.len() == b.1.shape.vertices.len() && a.1.shape.triangles.len() == b.1.shape.triangles.len(), "the counts differ");
                    let corners = |m: &Mesh| {
                        let mut all: Vec<[u32; 3]> = m.shape.triangles.clone();
                        all.iter_mut().for_each(|t| t.sort_unstable());
                        all.sort_unstable();
                        all
                    };
                    ensure!(corners(&a.1) == corners(&b.1), "the triangles differ");
                    for (i, (v, w)) in a.1.shape.vertices.iter().zip(&b.1.shape.vertices).enumerate() {
                        ensure!((0..3).all(|k| (v.position[k] - w.position[k]).abs() < step), "vertex {i} moved from {:?} to {:?}", v.position, w.position);
                        ensure!((0..3).all(|k| (v.normal[k] - w.normal[k]).abs() < 0.02), "the normal of vertex {i} turned from {:?} to {:?}", v.normal, w.normal);
                        // a stock vertex can name a bone twice, and the ones of a far part can add up to 170 of 255: the shares count
                        let shares = |b: &[(u32, f64)]| {
                            let total: f64 = b.iter().map(|w| w.1).sum();
                            b.iter().fold(BTreeMap::<u32, f64>::new(), |mut all, w| {
                                *all.entry(w.0).or_default() += w.1 / total;
                                all
                            })
                        };
                        let (old, new) = (shares(&a.1.bones[i]), shares(&b.1.bones[i]));
                        ensure!(old.keys().chain(new.keys()).all(|k| (old.get(k).unwrap_or(&0.0) - new.get(k).unwrap_or(&0.0)).abs() < 0.005), "the weights of vertex {i} changed from {old:?} to {new:?}");
                    }
                }
                Ok(())
            })();
            match result {
                Ok(()) => same += 1,
                Err(e) => {
                    let e = format!("{e:#}");
                    println!("{path}: {e}");
                    *refused.entry(e).or_default() += 1;
                }
            }
        }
        println!("{same} parts kept their meshes, {} did not", refused.values().sum::<usize>());
        assert!(same > 0);
    }

    /// The meshes a part has, read geometry by geometry on every level. The tangents are not read.
    fn own_meshes(d: &[u8], virt: usize) -> Result<Vec<(Place, Mesh)>> {
        let r = R { d, virt };
        let (models, geometries) = walk(&r, drawable(&r)?)?;
        let mut out = Vec::new();
        for m in &models {
            let list = r.v(m.at + 0x28).context("no list of bones")?;
            for i in m.geometries.clone() {
                let read = model::geometry(&r, geometries[i].at, 0)?;
                let mut mesh = Mesh::default();
                for v in 0..read.positions.len() {
                    let uv = read.uvs.as_ref().map(|u| u[v].map(|c| c as f64));
                    mesh.shape.vertices.push(carwrite::Vertex { position: read.positions[v].map(|c| c as f64), normal: read.normals[v].map(|c| c as f64), tangent: [1.0, 0.0, 0.0, 1.0], uv: [uv, None, None, None], colours: [None; 2], like: None, bone: None });
                    let bones = read.joints[v].iter().zip(read.weights[v]).filter(|w| w.1 != 0).map(|(&j, w)| Ok((r.u32(list + 4 * j as usize)?, w as f64))).collect::<Result<_>>()?;
                    mesh.bones.push(bones);
                }
                mesh.shape.triangles = read.indices.chunks(3).map(|t| [t[0], t[1], t[2]]).collect();
                out.push((geometries[i].place, mesh));
            }
        }
        Ok(out)
    }
}
