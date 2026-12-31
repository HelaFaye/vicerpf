//! Writes one geometry of a vehicle or prop model anew, with its own numbers of vertices, triangles and meshlets, which
//! `modeledit` does not do. The geometry follows one bone as a whole, or each of its vertices follows one
//! bone, also where the geometry has room for weights. A new vertex takes what the mesh does not say (colours, a
//! texture coordinate set left out) from the closest vertex of the entry's own. The
//! new buffers go to the end of the physical block and the old ones stay where they are, unused, so every other
//! part of the entry keeps its bytes. The result has another physical length: `to_sized` stores it with both
//! lengths (docs/FORMAT.md, "Writing a geometry with other counts").

use crate::model::{skeleton, R};
use crate::modeledit::{encode_normal, encode_tangent, field_axes, fields, pack, FIELD_MAX};
use anyhow::{bail, ensure, Context, Result};
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The most vertices and the most triangles of a meshlet.
const MESHLET: usize = 128;
/// The texture coordinate sets' slots in the declaration.
const UV: [usize; 4] = [28, 29, 30, 31];
/// The size and format of a texture coordinate set as two floats, and its code in the vertex data's header.
const FLOATS: (u8, u8) = (8, 0x10);
const FLOATS_CODE: u32 = 0x42;
/// The physical block is stored in blocks of this size and a rest; no buffer may lie across the two.
pub(crate) const BLOCK: usize = 0x10000;
/// The bone table's entry of a meshlet whose vertices follow different bones.
const MIXED: u16 = 0xFFFF;
/// The meshlet flags of a geometry without bones, and the bit that says a bone table follows the references.
const NO_BONES: u16 = 0x8000;
const TABLE: u16 = 0x4000;
/// A geometry's row of bone bits, in bytes.
const ROW: usize = 144;
/// With this many triangles next to a group no more are added to choose from. Without a limit, tens of thousands of
/// triangles around one point would take minutes.
const NEXT: usize = 512;
/// How many triangles are looked at in all for the closest one with none next to the group. After that only the first
/// `FEW` left are looked at each time.
const LOOKS: usize = 400_000_000;
const FEW: usize = 1024;

#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub level: usize,
    pub model: usize,
    pub geometry: usize,
}

#[derive(Clone, Debug)]
pub struct Vertex {
    pub position: [f64; 3],
    pub normal: [f64; 3],
    /// The way the second texture set (slot 29) runs along U, then 1, or -1 where that set is mirrored (as in glTF). In a
    /// geometry without a tangent stream (slot 9), such as a prop's, it is the first set's (slot 28).
    pub tangent: [f64; 4],
    /// Texture coordinate sets 0 to 3; one left out is the closest vertex's, and one the geometry does not have is not
    /// written.
    pub uv: [Option<[f64; 2]>; 4],
    /// What it gets in the two colour streams (slots 24 and 25); one left out is the closest vertex's.
    pub colours: [Option<[u8; 4]>; 2],
    /// The vertex of the geometry's own that it takes the rest from, by its number, instead of the closest one.
    pub like: Option<usize>,
    /// The name of the bone it follows. In a geometry that follows one bone as a whole it may be left out.
    pub bone: Option<String>,
}

/// A triangle's corners run so that `cross(b - a, c - a)` points out of the body.
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub triangles: Vec<[u32; 3]>,
}

pub(crate) struct Meshlet {
    pub(crate) triangles: Vec<[u32; 3]>,
    /// Vertex numbers, in the order the triangles first name them.
    pub(crate) references: Vec<u32>,
    /// Its entry in the bone table.
    bone: u16,
}

/// The entry of `virt` virtual bytes with `mesh` in the geometry at `at`; `keep` leaves the geometry's own
/// triangles in it and adds the mesh to them, else the mesh replaces them.
pub fn write(data: &[u8], virt: usize, at: Place, mesh: &Mesh, keep: bool) -> Result<Vec<u8>> {
    ensure!(virt <= data.len(), "virtual block past the end");
    check(mesh)?;
    let r = R { d: data, virt };
    // a .zdr is its drawable, a .zft names it
    let drawable = match r.v(0x50).and_then(|l| r.models(l)) {
        Some(_) => 0,
        None => r.v(0x18).context("the entry has no drawable")?,
    };
    let models = model_list(&r, drawable, at.level)?.with_context(|| format!("the entry has no level {}", at.level))?;
    let model = *models.get(at.model).with_context(|| format!("level {} has no model {}", at.level, at.model))?;
    let count = r.u16(model + 0x36)? as usize;
    ensure!(at.geometry < count, "the model has {count} geometries, no geometry {}", at.geometry);
    let g = r.v(r.v(model + 8).context("model without geometries")? + 8 * at.geometry).context("geometry pointer")?;
    let vb = r.v(g + 8).context("no vertex buffer")?;
    let decl = r.v(vb + 0x40).context("no vertex declaration")?;
    let vd = r.p(vb + 0x18).context("vertex data not in the physical block")?;
    let mo = r.v(g + 0x40).context("no meshlets")?;
    let mb = r.v(mo).context("no meshlet buffer")?;
    let md = r.p(mb + 0x18).context("meshlets not in the physical block")?;
    ensure!(r.u16(vb + 0xC)? & 0xFFF == 4 && r.u16(mb + 0xC)? & 0xFFF == 4, "the geometry's buffers are not counted in units of 4 bytes");
    not_shared(&r, drawable, g, [vb, decl, mo, mb])?;

    // the entry's own meshlets
    let flags = r.u16(md + 2)?;
    let whole = whole(flags);
    ensure!(whole.is_some() || matches!(flags, 0xC000 | 0xC002), "meshlet flags 0x{flags:04x} are not handled");

    // the streams
    let word = r.u32(decl + 0x138)?;
    let n = (word >> 10) as usize;
    ensure!(n > 0, "the geometry has no vertices of its own to take the rest from");
    let streams: BTreeMap<usize, (usize, usize)> =
        (0..52).filter(|&s| data[decl + 0xD0 + s] != 0).map(|s| Ok((s, (r.u32(decl + 4 * s)? as usize, data[decl + 0xD0 + s] as usize)))).collect::<Result<_>>()?;
    let number = (data[decl + 0xD0 + 20], data[decl + 0x104 + 20]);
    let weights = (data[decl + 0xD0 + 16], data[decl + 0x104 + 16]);
    // the bytes of one bone number; with weights a vertex has four numbers, and the flags do not say their size
    let width = match (weights, number, flags) {
        ((0, _), (0, _), _) if whole.is_some() => 0,
        ((0, _), (1, 0x3E), 0xC000) | ((4, 0x1C), (4, 0x1E), 0xC000) => 1,
        ((0, _), (2, 0x39), 0xC002) | ((4, 0x1C), (8, 0x0C), 0xC000) => 2,
        _ => bail!("bone numbers of {} bytes, format 0x{:x}, and weights of {} bytes, format 0x{:x}, do not go with meshlet flags 0x{flags:04x}", number.0, number.1, weights.0, weights.1),
    };
    for (s, size, format) in [(0, 8, 0x10), (4, 4, 0x29), (9, 4, 0x18), (28, 4, 0x26), (29, 4, 0x26), (30, 4, 0x26), (31, 4, 0x26)] {
        let (z, f) = (data[decl + 0xD0 + s], data[decl + 0x104 + s]);
        ensure!((z, f) == (size, format) || z == 0 && s > 4 || UV.contains(&s) && (z, f) == FLOATS, "vertex stream {s} of {z} bytes, format 0x{f:x}, is not handled");
    }
    for s in [24, 25] {
        let (z, f) = (data[decl + 0xD0 + s], data[decl + 0x104 + s]);
        ensure!((z, f) == (4, 0x1C) || mesh.vertices.iter().all(|v| v.colours[s - 24].is_none()), "vertex stream {s} of {z} bytes, format 0x{f:x}, can't take the mesh's colours");
    }
    for (s, (o, z)) in &streams {
        // 17 and 21 would be bones 5 to 8 of a vertex, 11 a second tangent: copied, they would be wrong for a new vertex
        ensure!(matches!(s, 0 | 4 | 9 | 16 | 20 | 24..=26 | 28..=31 | 33), "vertex stream {s} is not handled");
        ensure!(vd + o + n * z <= data.len(), "vertex stream {s} runs past the end");
    }
    ensure!(vd + 128 <= data.len(), "the vertex data's header runs past the end");
    let raw = |s: usize, i: usize| -> &[u8] {
        let (o, z) = streams[&s];
        &data[vd + o + i * z..vd + o + (i + 1) * z]
    };
    let own = if keep || whole.is_none() { read_meshlets(&r, md, n)? } else { Vec::new() };

    // the bones: of each new vertex, and what the bone table says for a meshlet on one bone (some shaders'
    // geometries have no bone there even then)
    let bones = vertex_bones(&r, drawable, mesh, whole)?;
    ensure!(width != 1 || bones.iter().all(|&b| b < 256), "the geometry has 1 byte a bone number, a bone of the mesh has a number over 255");
    let unnamed = whole.is_none() && own.iter().all(|m| m.bone == MIXED);
    let row = if whole.is_none() { Some(bone_row(&r, model, at.geometry)?) } else { None };
    let own = if keep { own } else { Vec::new() };

    // positions: the entry's grid, and on an axis where a vertex leaves it a grid of the new extent
    let axes = field_axes(r.u32(vd + 0x6C)?)?;
    let mut grid = Grid { offset: [r.f32(vd + 0x60)?, r.f32(vd + 0x64)?, r.f32(vd + 0x68)?], scale: [r.f32(vd + 0x70)?, r.f32(vd + 0x74)?, r.f32(vd + 0x78)?], axes };
    ensure!(grid.offset.iter().chain(&grid.scale).all(|c| c.is_finite()), "the geometry's position grid is not a number");
    let stored: Vec<u64> = (0..n).map(|i| r.u64(vd + streams[&0].0 + 8 * i)).collect::<Result<_>>()?;
    let old: Vec<[f64; 3]> = stored.iter().map(|&q| grid.unpack(q)).collect();
    let first = if keep { n } else { 0 };
    let total = first + mesh.vertices.len();
    ensure!(total <= 65_536, "{total} vertices are more than the 65,536 a geometry can hold");
    let wanted: Vec<[f64; 3]> = old[..first].iter().copied().chain(mesh.vertices.iter().map(|v| v.position)).collect();
    let refitted = grid.refit(&wanted);
    let packed: Vec<u64> = (0..total).map(|i| if i < first && !refitted { stored[i] } else { grid.pack(wanted[i]) }).collect();
    let positions: Vec<[f64; 3]> = packed.iter().map(|&q| grid.unpack(q)).collect();

    // the triangles
    limits(own.iter().map(|m| m.triangles.len()).sum::<usize>() + mesh.triangles.len(), 0)?;
    let mut meshlets = own;
    let mut by_bone: BTreeMap<u16, Vec<[u32; 3]>> = BTreeMap::new();
    for t in &mesh.triangles {
        let [a, b, c] = t.map(|v| bones[v as usize]);
        by_bone.entry(if a == b && b == c { a } else { MIXED }).or_default().push(*t);
    }
    for (bone, ts) in by_bone {
        let entry = if unnamed { MIXED } else { bone };
        meshlets.extend(group(&ts, &positions[first..]).into_iter().map(|g| meshlet(g.iter().map(|&t| ts[t].map(|v| v + first as u32)).collect(), entry)));
    }
    let triangles: usize = meshlets.iter().map(|m| m.triangles.len()).sum();
    let references: usize = meshlets.iter().map(|m| m.references.len()).sum();
    limits(triangles, references)?;

    // the vertex data
    let near = Nearest::new(&old);
    let donors: Vec<usize> = mesh.vertices.par_iter().map(|v| v.like.unwrap_or_else(|| near.find(v.position))).collect();
    ensure!(donors.iter().all(|&d| d < n), "a vertex is to be like one the geometry does not have, it has {n}");
    let mut vertex_data = data[vd..vd + 128].to_vec();
    for k in 0..3 {
        put(&mut vertex_data, 0x60 + 4 * k, &grid.offset[k].to_le_bytes());
        put(&mut vertex_data, 0x70 + 4 * k, &grid.scale[k].to_le_bytes());
    }
    // a texture coordinate set with a value outside -4 to 4 becomes floats, as in the game's own cars
    let widened: Vec<usize> = (0..4).filter(|&u| streams.get(&UV[u]).is_some_and(|&(_, z)| z == 4) && mesh.vertices.iter().any(|v| v.uv[u].is_some_and(|uv| short(uv).is_none()))).map(|u| UV[u]).collect();
    let mut offsets = BTreeMap::new();
    for &s in streams.keys() {
        let wide = widened.contains(&s);
        let own_bytes = |i: usize| if wide { floats(raw(s, i)) } else { raw(s, i).to_vec() };
        vertex_data.resize(vertex_data.len().next_multiple_of(4), 0);
        offsets.insert(s, vertex_data.len());
        for i in 0..first {
            if s == 0 {
                vertex_data.extend(packed[i].to_le_bytes());
            } else {
                vertex_data.extend(own_bytes(i));
            }
        }
        for (i, v) in mesh.vertices.iter().enumerate() {
            let donor = raw(s, donors[i]);
            match (s, UV.iter().position(|&u| u == s).and_then(|u| v.uv[u])) {
                (0, _) => vertex_data.extend(packed[first + i].to_le_bytes()),
                (4, _) => {
                    let w = encode_normal(0x29, 1 << 31, unit(v.normal).map(|c| c as f32)).unwrap();
                    // without a stream of its own the tangent is in the normal's word
                    let w = if streams.contains_key(&9) { w } else { encode_tangent(w, v.tangent) };
                    vertex_data.extend(w.to_le_bytes());
                }
                (16, _) => vertex_data.extend([255, 0, 0, 0]),
                (20, _) => {
                    vertex_data.extend(&bones[i].to_le_bytes()[..width]);
                    vertex_data.resize(vertex_data.len() + number.0 as usize - width, 0);
                }
                (9, _) => {
                    let [x, y, z, side] = v.tangent;
                    let f = unit([x, y, z]).map(|c| ((c * 0.5 + 0.5) * 1023.0).round_ties_even() as u32);
                    let side = if side > 0.0 { 3 << 30 } else { 0 };
                    vertex_data.extend((side | f[0] | f[1] << 10 | f[2] << 20).to_le_bytes());
                }
                (24 | 25, _) if v.colours[s - 24].is_some() => vertex_data.extend(v.colours[s - 24].unwrap()),
                (_, Some(uv)) if wide || donor.len() == 8 => vertex_data.extend(uv.iter().flat_map(|&c| (c as f32).to_le_bytes())),
                (_, Some(uv)) => vertex_data.extend(short(uv).unwrap().iter().flat_map(|q| q.to_le_bytes())),
                _ => vertex_data.extend(own_bytes(donors[i])),
            }
        }
    }
    // the header names each stream again, by half its offset
    for k in 0..23 {
        let w = r.u32(vd + 4 * k)?;
        if w != 0 {
            let s = streams.iter().find(|(_, (o, _))| *o == 2 * (w >> 8) as usize).with_context(|| format!("word {k} of the vertex data names no stream"))?.0;
            let code = if widened.contains(s) { FLOATS_CODE } else { w & 0xFF };
            put(&mut vertex_data, 4 * k, &((offsets[s] as u32 / 2) << 8 | code).to_le_bytes());
        }
    }
    let meshlet_data = meshlet_block(&meshlets, &positions, flags)?;

    // both buffers, after everything the physical block holds
    let (places, length) = lay_out(data.len() - virt, [vertex_data.len(), meshlet_data.len()]);
    let mut out = data.to_vec();
    out.resize(virt + length, 0);
    for (buffer, (bytes, start)) in [(vb, (&vertex_data, places[0])), (mb, (&meshlet_data, places[1]))] {
        put(&mut out, virt + start, bytes);
        put(&mut out, buffer + 0x18, &(0x6000_0000 + start as u64).to_le_bytes());
        put(&mut out, buffer + 8, &(bytes.len().div_ceil(4) as u32).to_le_bytes());
    }
    // the row names every bone the geometry's vertices follow, and bone 0
    if let Some(row) = row {
        if !keep {
            out[row..row + ROW].fill(0);
            out[row] = 1;
        }
        for &b in &bones {
            out[row + b as usize / 8] |= 1 << (b % 8);
        }
    }
    for (s, o) in &offsets {
        put(&mut out, decl + 4 * s, &(*o as u32).to_le_bytes());
    }
    for &s in &widened {
        (out[decl + 0xD0 + s], out[decl + 0x104 + s]) = FLOATS;
    }
    // the low bits are 4 times the bytes a vertex, and 1
    put(&mut out, decl + 0x138, &((total as u32) << 10 | (word & 0x3FF) + 16 * widened.len() as u32).to_le_bytes());
    put(&mut out, mo + 8, &(meshlets.len() as u16).to_le_bytes());
    put(&mut out, mo + 0xA, &(triangles as u16).to_le_bytes());
    put(&mut out, mo + 0xC, &((references as u32) << 8 | r.u32(mo + 0xC)? & 0x8000_00FF).to_le_bytes());

    // the bounds; the box is that of the vertices the triangles use
    let used: BTreeSet<u32> = meshlets.iter().flat_map(|m| m.references.iter().copied()).collect();
    let (lo, hi) = bounds(used.iter().map(|&v| positions[v as usize]));
    let (lo, hi) = (lo.map(|c| c as f32), hi.map(|c| c as f32));
    put_bounds(&mut out, &r, drawable, model, count, at.geometry, lo, hi)?;
    for b in tilted_boxes(&r, drawable, at)? {
        let rows = [[lo[0], lo[1], lo[2], 0.0], [hi[0], hi[1], hi[2], 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        put(&mut out, b, &rows.iter().flatten().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
    }
    Ok(out)
}

/// The blocks as a sized resource file, which may have another physical length than the package's entry
/// (`modpack::sized` reads it).
pub fn to_sized(blocks: &[u8], virt: usize) -> Vec<u8> {
    let mut out = b"VRES".to_vec();
    for w in [1, virt as u32, (blocks.len() - virt) as u32] {
        out.extend(w.to_le_bytes());
    }
    out.extend(blocks);
    out
}

/// The triangles are a u16 of the meshlet object, a meshlet's first reference has 17 bits.
pub(crate) fn limits(triangles: usize, references: usize) -> Result<()> {
    ensure!(triangles <= 65_535, TooLarge(format!("{triangles} triangles are more than the 65,535 a geometry can hold")));
    ensure!(references <= 131_071, TooLarge(format!("{references} vertex references are more than the 131,071 a geometry can hold")));
    Ok(())
}

/// The error of a mesh that is too large for any geometry.
#[derive(Debug)]
pub struct TooLarge(String);

impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TooLarge {}

/// A texture coordinate as two signed 16-bit integers, 8192 a tile, when it fits.
pub(crate) fn short(uv: [f64; 2]) -> Option<[i16; 2]> {
    let q = uv.map(|c| (c * 8192.0).round_ties_even());
    q.iter().all(|q| (-32768.0..=32767.0).contains(q)).then(|| q.map(|q| q as i16))
}

/// The same coordinate as two floats.
fn floats(short: &[u8]) -> Vec<u8> {
    short.chunks_exact(2).flat_map(|b| (i16::from_le_bytes([b[0], b[1]]) as f32 / 8192.0).to_le_bytes()).collect()
}

pub(crate) fn check(mesh: &Mesh) -> Result<()> {
    ensure!(!mesh.triangles.is_empty(), "the mesh has no triangles");
    limits(mesh.triangles.len(), 0)?;
    for (i, v) in mesh.vertices.iter().enumerate() {
        let numbers = v.position.iter().chain(&v.normal).chain(&v.tangent).chain(v.uv.iter().flatten().flatten());
        ensure!(numbers.clone().all(|c| c.is_finite()), "vertex {i} has a value that is not a number");
        ensure!(v.uv.iter().flatten().flatten().all(|c| (*c as f32).is_finite()), "vertex {i} has a texture coordinate too large for a float");
        ensure!(v.position.iter().all(|c| c.abs() < 127.0), "vertex {i} is more than 127 m from the model's origin");
        let [x, y, z, side] = v.tangent;
        ensure!(side.abs() == 1.0, "vertex {i} has a tangent that says neither 1 nor -1 for its side");
        ensure!([v.normal, [x, y, z]].iter().all(|n| dot(*n, *n) > 1e-12), "vertex {i} has a normal or tangent without length");
    }
    for (i, t) in mesh.triangles.iter().enumerate() {
        ensure!(t.iter().all(|&v| (v as usize) < mesh.vertices.len()), "triangle {i} names a vertex the mesh does not have");
        ensure!(t[0] != t[1] && t[1] != t[2] && t[2] != t[0], "triangle {i} names a vertex twice");
    }
    Ok(())
}

/// The bone a geometry with these meshlet flags follows as a whole. One without bones is written like one that follows bone
/// 0, but has no bone table.
fn whole(flags: u16) -> Option<u16> {
    (flags >> 13 == 7).then_some(flags >> 1 & 0xFFF).or((flags == NO_BONES).then_some(0))
}

/// The bone the geometry at `g` follows as a whole. `write` puts nothing on another bone there.
pub(crate) fn whole_bone(r: &R, g: usize) -> Option<u16> {
    let meshlets = r.v(g + 0x40).and_then(|o| r.v(o)).and_then(|o| r.p(o + 0x18))?;
    r.u16(meshlets + 2).ok().and_then(whole)
}

/// The number of the bone each vertex of the mesh follows. `whole` is the bone of a geometry that follows one bone
/// as a whole.
fn vertex_bones(r: &R, drawable: usize, mesh: &Mesh, whole: Option<u16>) -> Result<Vec<u16>> {
    let bones = match r.v(drawable + 0x18) {
        Some(s) if mesh.vertices.iter().any(|v| v.bone.is_some()) => skeleton(r, s).context("the entry's skeleton does not read")?,
        _ => Vec::new(),
    };
    // a doubled name is the first bone's
    let numbers: HashMap<&str, usize> = bones.iter().enumerate().rev().map(|(i, b)| (b.name.as_str(), i)).collect();
    mesh.vertices.iter().enumerate().map(|(i, v)| {
        let Some(name) = v.bone.as_deref() else {
            return whole.with_context(|| format!("vertex {i} names no bone, and the geometry's vertices follow bones of their own"));
        };
        let bone = *numbers.get(name).with_context(|| format!("the entry has no bone named {name:?}"))?;
        ensure!(bone < 8 * ROW, "bone {name:?} is number {bone}, a geometry can name bones up to {}", 8 * ROW - 1);
        ensure!(whole.is_none_or(|w| w as usize == bone), "vertex {i} is on bone {name:?}, the geometry follows bone {} as a whole", whole.unwrap_or_default());
        Ok(bone as u16)
    }).collect()
}

/// Where the row of bone bits of a geometry of the model at `model` is.
fn bone_row(r: &R, model: usize, geometry: usize) -> Result<usize> {
    ensure!(r.u16(model + 0x30)? >> 8 & 0x34 != 4, "the model names its bones by hash, which is not handled");
    let row = r.v(model + 0x28).context("the model has no rows of bones")? + ROW * geometry;
    ensure!(row + ROW <= r.virt, "the geometry's row of bones runs past the end");
    Ok(row)
}

/// The models of a level of the drawable at `d`; none when it has no such level.
pub(crate) fn model_list(r: &R, d: usize, level: usize) -> Result<Option<Vec<usize>>> {
    ensure!(level < 4, "a drawable has levels 0 to 3, no level {level}");
    match r.v(d + 0x50 + 8 * level) {
        Some(l) => Ok(Some(r.models(l).with_context(|| format!("the model list of level {level} does not read"))?)),
        None => Ok(None),
    }
}

/// Refuses a geometry that shares one of `parts` with another geometry: writing it would break the other.
fn not_shared(r: &R, drawable: usize, own: usize, parts: [usize; 4]) -> Result<()> {
    let mut seen = 0;
    for level in 0..4 {
        for m in model_list(r, drawable, level)?.unwrap_or_default() {
            let ga = r.v(m + 8).context("model without geometries")?;
            for i in 0..r.u16(m + 0x36)? as usize {
                let g = r.v(ga + 8 * i).context("geometry pointer")?;
                seen += (g == own) as usize;
                let vb = r.v(g + 8).context("no vertex buffer")?;
                let mo = r.v(g + 0x40).context("no meshlets")?;
                let theirs = [Some(vb), r.v(vb + 0x40), Some(mo), r.v(mo)];
                ensure!(g == own || !theirs.iter().zip(parts).any(|(a, b)| *a == Some(b)), "the geometry shares its buffers with another one");
            }
        }
    }
    ensure!(seen == 1, "the geometry is in {seen} places of the entry");
    Ok(())
}

/// The meshlets of the block at `md` (on bone 0 when it has no bone table), a triangle's corners as numbers of the geometry's `n` vertices.
fn read_meshlets(r: &R, md: usize, n: usize) -> Result<Vec<Meshlet>> {
    let (count, triangles, references) = (r.u16(md)? as usize, r.u32(md + 4)? as usize, r.u32(md + 8)? as usize);
    let (tris, refs) = (md + 12 + 16 * count, md + 12 + 16 * count + 4 * triangles);
    // before any memory is asked for by these counts
    let table = refs + 2 * references;
    let bones = r.u16(md + 2)? & TABLE != 0;
    ensure!(table + if bones { 2 * count } else { 0 } <= r.d.len(), "the meshlets run past the end");
    let mut starts = Vec::with_capacity(count + 1);
    // a meshlet's first triangle has 16 bits, so past 65,535 it starts at 0 again
    let (mut low, mut rounds) = (0, 0);
    for k in 0..count {
        let (w, f) = (r.u16(md + 12 + 16 * k)? as usize, r.u16(md + 16 + 16 * k)? as usize);
        let t = r.u16(md + 18 + 16 * k)? as usize;
        rounds += (t < low) as usize;
        low = t;
        starts.push((f | (w >> 14 & 1) << 16, rounds << 16 | t));
    }
    starts.push((references, triangles));
    let mut out = Vec::with_capacity(count);
    for (k, w) in starts.windows(2).enumerate() {
        let ((r0, t0), (r1, t1)) = (w[0], w[1]);
        ensure!(r0 <= r1 && t0 <= t1 && r1 <= references && t1 <= triangles, "meshlet {k} is out of range");
        // a start that went back by mistake was taken for one more round
        ensure!(t1 - t0 <= MESHLET, "meshlet {k} has {} triangles, the most is {MESHLET}", t1 - t0);
        let mut ts = Vec::with_capacity(t1 - t0);
        for t in t0..t1 {
            let w = r.u32(tris + 4 * t)? as usize;
            let mut corners = [0; 3];
            for (c, l) in corners.iter_mut().zip([w & 127, w >> 7 & 127, w >> 14 & 127]) {
                ensure!(l < r1 - r0, "meshlet {k}: index {l} past its {} vertices", r1 - r0);
                let v = r.u16(refs + 2 * (r0 + l))?;
                ensure!((v as usize) < n, "meshlet {k} names vertex {v}, the geometry has {n}");
                *c = v as u32;
            }
            ts.push(corners);
        }
        if !ts.is_empty() {
            out.push(meshlet(ts, if bones { r.u16(table + 2 * k)? } else { 0 }));
        }
    }
    Ok(out)
}

pub(crate) fn meshlet(triangles: Vec<[u32; 3]>, bone: u16) -> Meshlet {
    let mut seen = BTreeSet::new();
    let references = triangles.iter().flatten().copied().filter(|&v| seen.insert(v)).collect();
    Meshlet { triangles, references, bone }
}

/// The triangles in groups of up to 128 triangles and 128 vertices. A group starts at the first triangle
/// left and grows by the triangle next to it that adds the fewest vertices, then the closest one; with none next
/// to it, by the closest one left. Vertices at one position count as neighbours (a hard edge has two of each).
/// The triangles of a group stay in their order. `NEXT` and `LOOKS` limit the search in a mesh made to be slow.
pub(crate) fn group(triangles: &[[u32; 3]], positions: &[[f64; 3]]) -> Vec<Vec<usize>> {
    group_within(triangles, positions, LOOKS)
}

/// `group` with another limit than `LOOKS`.
fn group_within(triangles: &[[u32; 3]], positions: &[[f64; 3]], limit: usize) -> Vec<Vec<usize>> {
    // a number for each position, as the vertices at one count as neighbours
    let mut ids = HashMap::new();
    let mut id = |v: u32| {
        let next = ids.len();
        *ids.entry(positions[v as usize].map(f64::to_bits)).or_insert(next)
    };
    let at: Vec<[usize; 3]> = triangles.iter().map(|t| t.map(&mut id)).collect();
    let mut around = vec![Vec::new(); ids.len()];
    for (t, c) in at.iter().enumerate() {
        c.iter().for_each(|&p| around[p].push(t));
    }
    let centre: Vec<[f64; 3]> = triangles.iter().map(|t| [0, 1, 2].map(|k| t.iter().map(|&v| positions[v as usize][k]).sum::<f64>() / 3.0)).collect();
    let mut left: BTreeSet<usize> = (0..triangles.len()).collect();
    let mut free = vec![true; triangles.len()];
    // the last group, from 1, that has a vertex, that has the triangles at a position next to it, and that has a triangle next to it
    let (mut has, mut seen, mut beside) = (vec![0; positions.len()], vec![0; around.len()], vec![0; triangles.len()]);
    let mut looks = 0;
    let mut out: Vec<Vec<usize>> = Vec::new();
    while let Some(&start) = left.iter().next() {
        let group = out.len() + 1;
        let (mut ts, mut vertices, mut next, mut sum) = (Vec::new(), 0, Vec::new(), [0.0; 3]);
        let mut take = Some(start);
        while let Some(t) = take {
            left.remove(&t);
            free[t] = false;
            next.retain(|&n| n != t);
            ts.push(t);
            for k in 0..3 {
                sum[k] += centre[t][k];
            }
            for (&v, &p) in triangles[t].iter().zip(&at[t]) {
                if std::mem::replace(&mut has[v as usize], group) == group {
                    continue;
                }
                vertices += 1;
                if next.len() < NEXT && std::mem::replace(&mut seen[p], group) != group {
                    next.extend(around[p].iter().copied().filter(|&t| free[t]).take(NEXT).filter(|&t| std::mem::replace(&mut beside[t], group) != group));
                }
            }
            if ts.len() == MESHLET {
                break;
            }
            let middle = sum.map(|s| s / ts.len() as f64);
            let added = |t: usize| triangles[t].iter().filter(|&&v| has[v as usize] != group).count();
            let mut best = (usize::MAX, f64::MAX, usize::MAX);
            for &t in &next {
                let more = added(t);
                if more <= best.0 {
                    let far = distance(centre[t], middle);
                    if more < best.0 || far.total_cmp(&best.1).then(t.cmp(&best.2)).is_lt() {
                        best = (more, far, t);
                    }
                }
            }
            take = (!next.is_empty()).then_some(best.2);
            if take.is_none() {
                let most = if looks < limit { left.len() } else { FEW };
                looks += left.len().min(most);
                let near = left.iter().take(most).map(|&t| (distance(centre[t], middle), t));
                take = near.min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))).map(|n| n.1);
            }
            take = take.filter(|&t| vertices + added(t) <= MESHLET);
        }
        ts.sort_unstable();
        out.push(ts);
    }
    out
}

/// The meshlet buffer of a geometry: the header, a record a meshlet, the
/// triangles, the references and, with bit 14 of the flags set (a ped part's have it clear), the bone table.
pub(crate) fn meshlet_block(meshlets: &[Meshlet], positions: &[[f64; 3]], flags: u16) -> Result<Vec<u8>> {
    ensure!(meshlets.len() <= 65_535, "{} meshlets are more than the 65,535 a geometry can hold", meshlets.len());
    let triangles: usize = meshlets.iter().map(|m| m.triangles.len()).sum();
    let references: usize = meshlets.iter().map(|m| m.references.len()).sum();
    let mut out = Vec::new();
    out.extend((meshlets.len() as u16).to_le_bytes());
    out.extend(flags.to_le_bytes());
    out.extend((triangles as u32).to_le_bytes());
    out.extend((references as u32).to_le_bytes());
    let (mut r0, mut t0) = (0usize, 0usize);
    for (k, m) in meshlets.iter().enumerate() {
        ensure!(m.references.len() <= MESHLET && m.triangles.len() <= MESHLET, "meshlet {k} is too large");
        let points = m.references.iter().map(|&v| positions[v as usize]);
        let (lo, hi) = bounds(points.clone());
        // the centre is a cell of a sixteenth of a metre
        let cell = [0, 1, 2].map(|a| ((lo[a] + hi[a]) / 2.0 * 16.0).floor());
        ensure!(cell.iter().all(|c| (-2048.0..2048.0).contains(c)), "meshlet {k} is more than 128 m from the model's origin");
        let centre = cell.map(|c| (c + 0.5) / 16.0);
        let radius = points.map(|p| distance(centre, p)).fold(0.0, f64::max).sqrt();
        let cell = cell.map(|c| (c + 2048.0) as u32);
        out.extend(((m.triangles.len() as u16 - 1) << 7 | (m.references.len() as u16 - 1) | ((r0 >> 16) as u16) << 14).to_le_bytes());
        out.extend(half_up(radius).to_le_bytes());
        out.extend((r0 as u16).to_le_bytes());
        out.extend((t0 as u16).to_le_bytes());
        out.extend((cell[0] | cell[1] << 12).to_le_bytes());
        out.extend((cell[2] as u16).to_le_bytes());
        // no cone of normals: the meshlet draws from every side
        out.extend(0u16.to_le_bytes());
        r0 += m.references.len();
        t0 += m.triangles.len();
    }
    for (k, m) in meshlets.iter().enumerate() {
        let local: HashMap<u32, u32> = m.references.iter().enumerate().map(|(i, &v)| (v, i as u32)).collect();
        for t in &m.triangles {
            let [a, b, c] = t.map(|v| local[&v]);
            out.extend((a | b << 7 | c << 14 | (k as u32 & 0x7FF) << 21).to_le_bytes());
        }
    }
    for m in meshlets {
        out.extend(m.references.iter().flat_map(|&v| (v as u16).to_le_bytes()));
    }
    // the table follows the references at once; the buffer's length counts it from a multiple of 4
    let table = if flags & TABLE != 0 { meshlets } else { &[] };
    let length = (out.len().next_multiple_of(4) + 2 * table.len()).next_multiple_of(16);
    out.extend(table.iter().flat_map(|m| m.bone.to_le_bytes()));
    out.resize(length, 0);
    Ok(out)
}

/// `x` as a half-float, rounded up.
pub(crate) fn half_up(x: f64) -> u16 {
    let e = if x > 0.0 { (x.log2().floor() as i32).max(-14) } else { return 0 };
    let f = ((x / 2f64.powi(e) - 1.0) * 1024.0).ceil() as i32;
    (((e + 15) << 10) + f) as u16
}

/// Where buffers of `sizes` bytes go after `old` bytes, on multiples of 16, and the block's new length. None lies
/// across the last multiple of 64 KiB, where the stored blocks end and the rest begins; the shortest such block.
/// The entry's page map has a slot for each memory block of the old length, one for its whole 64 KiB blocks and one
/// for the rest, so the new length has as many: whole blocks alone stay whole blocks alone.
pub(crate) fn lay_out(old: usize, sizes: [usize; 2]) -> ([usize; 2], usize) {
    let mut best: Option<([usize; 2], usize)> = None;
    for choice in 0..8 {
        let step = |bit: usize| if choice >> bit & 1 == 1 { BLOCK } else { 16 };
        let a = old.next_multiple_of(step(0));
        let b = (a + sizes[0]).next_multiple_of(step(1));
        let end = (b + sizes[1]).next_multiple_of(step(2));
        let rest = end / BLOCK * BLOCK;
        let whole = |start: usize, size: usize| start >= rest || start + size <= rest;
        if whole(a, sizes[0]) && whole(b, sizes[1]) && best.is_none_or(|(_, l)| end < l) {
            best = Some(([a, b], end));
        }
    }
    let (starts, mut end) = best.expect("a block without a rest has no buffer across it");
    let blocks = |v: usize| (v & 0xFFFF_0000 != 0) as usize + (v & 0xFFF0 != 0) as usize;
    if blocks(end) > blocks(old) {
        end = end.next_multiple_of(BLOCK);
    } else if blocks(end) < blocks(old) {
        end += 16;
    }
    (starts, end)
}

/// Writes the geometry's own box; the model's box, the drawable's box and its sphere only grow. The entry's root
/// has a copy of the sphere at +0x80, which stays one.
#[allow(clippy::too_many_arguments)]
pub(crate) fn put_bounds(out: &mut [u8], r: &R, drawable: usize, model: usize, count: usize, geometry: usize, lo: [f32; 3], hi: [f32; 3]) -> Result<()> {
    let boxes = r.v(model + 0x18).context("the model has no box")?;
    let read = |at: usize| -> Result<([f32; 3], [f32; 3])> { Ok(([r.f32(at)?, r.f32(at + 4)?, r.f32(at + 8)?], [r.f32(at + 16)?, r.f32(at + 20)?, r.f32(at + 24)?])) };
    let copy = drawable != 0 && r.d.get(0x80..0x90) == r.d.get(drawable + 0x20..drawable + 0x30);
    let mut write = |at: usize, lo: [f32; 3], hi: [f32; 3], own: bool| {
        for k in 0..3 {
            put(out, at + 4 * k, &lo[k].to_le_bytes());
            put(out, at + 16 + 4 * k, &hi[k].to_le_bytes());
        }
        if own {
            put(out, at + 12, &lo[0].to_le_bytes());
            put(out, at + 28, &hi[0].to_le_bytes());
        }
    };
    let grown = |(a, b): ([f32; 3], [f32; 3])| {
        let new = ([0, 1, 2].map(|k| a[k].min(lo[k])), [0, 1, 2].map(|k| b[k].max(hi[k])));
        (new != (a, b)).then_some(new)
    };
    if count == 1 {
        read(boxes)?;
        write(boxes, lo, hi, true);
    } else {
        read(boxes + 32 * (geometry + 1))?;
        write(boxes + 32 * (geometry + 1), lo, hi, true);
        if let Some((a, b)) = grown(read(boxes)?) {
            write(boxes, a, b, true);
        }
    }
    if let Some((a, b)) = grown(read(drawable + 0x30)?) {
        write(drawable + 0x30, a, b, false);
        let half = [0, 1, 2].map(|k| (b[k] as f64 - a[k] as f64) / 2.0);
        for k in 0..3 {
            put(out, drawable + 0x20 + 4 * k, &((a[k] as f64 + half[k]) as f32).to_le_bytes());
        }
        put(out, drawable + 0x2C, &(dot(half, half).sqrt() as f32).to_le_bytes());
        if copy {
            out.copy_within(drawable + 0x20..drawable + 0x30, 0x80);
        }
    }
    Ok(())
}

/// Where the tilted boxes of the geometry lie: the drawable's extension (+0xB0) numbers its models over all
/// levels, their geometries, and each geometry's boxes. None without an extension.
pub(crate) fn tilted_boxes(r: &R, drawable: usize, at: Place) -> Result<Vec<usize>> {
    let Some(e) = r.v(drawable + 0xB0) else { return Ok(Vec::new()) };
    let first = |list: usize, i: usize, inner: usize| -> Result<usize> {
        let a = r.v(e + list).context("the drawable's numbers of models and geometries do not read")?;
        let (start, end) = (r.u16(a + 4 * i)? as usize, r.u16(a + 4 * i + 2)? as usize);
        ensure!(start + inner < end, "the drawable's numbers of models and geometries do not fit its models");
        Ok(start + inner)
    };
    let geometry = first(0x20, first(0x10, at.level, at.model)?, at.geometry)?;
    let (Some(ranges), Some(boxes)) = (r.v(e + 0x30), r.v(e + 0x40)) else { return Ok(Vec::new()) };
    let (start, end) = (r.u16(ranges + 4 * geometry)? as usize, r.u16(ranges + 4 * geometry + 2)? as usize);
    ensure!(start <= end && boxes + 0x50 * end <= r.virt, "the geometry's tilted boxes are out of range");
    Ok((start..end).map(|i| boxes + 0x50 * i).collect())
}

/// The grid the packed positions lie on; `axes` is the axis each of the three fields holds.
pub(crate) struct Grid {
    pub(crate) offset: [f32; 3],
    pub(crate) scale: [f32; 3],
    pub(crate) axes: [usize; 3],
}

impl Grid {
    pub(crate) fn unpack(&self, q: u64) -> [f64; 3] {
        let (f, mut p) = (fields(q), [0.0; 3]);
        for k in 0..3 {
            p[self.axes[k]] = f[k] as f64 * self.scale[k] as f64 + self.offset[k] as f64;
        }
        p
    }

    pub(crate) fn cell(&self, k: usize, p: [f64; 3]) -> f64 {
        ((p[self.axes[k]] - self.offset[k] as f64) / self.scale[k] as f64).round_ties_even()
    }

    pub(crate) fn pack(&self, p: [f64; 3]) -> u64 {
        pack([0, 1, 2].map(|k| self.cell(k, p).clamp(0.0, FIELD_MAX[k]) as u64))
    }

    /// Fits the fields that do not hold every one of `points` to them; whether any changed.
    pub(crate) fn refit(&mut self, points: &[[f64; 3]]) -> bool {
        let mut any = false;
        for k in 0..3 {
            if points.iter().all(|&p| (0.0..=FIELD_MAX[k]).contains(&self.cell(k, p))) {
                continue;
            }
            let (lo, hi) = points.iter().map(|p| p[self.axes[k]]).fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
            self.offset[k] = lo as f32;
            self.scale[k] = (((hi - lo) / FIELD_MAX[k]) as f32).max(1e-9);
            any = true;
        }
        any
    }
}

/// Finds the closest of some points; of several as close, the first.
pub(crate) struct Nearest<'a> {
    points: &'a [[f64; 3]],
    /// The one the points are spread the most along: the more they differ, the fewer are looked at.
    axis: usize,
    /// By their place on `axis`, then number.
    sorted: Vec<usize>,
}

impl<'a> Nearest<'a> {
    pub(crate) fn new(points: &'a [[f64; 3]]) -> Self {
        let (lo, hi) = bounds(points.iter().copied());
        let axis = (1..3).fold(0, |m, k| if hi[k] - lo[k] > hi[m] - lo[m] { k } else { m });
        let mut sorted: Vec<usize> = (0..points.len()).collect();
        sorted.sort_by(|&a, &b| points[a][axis].total_cmp(&points[b][axis]).then(a.cmp(&b)));
        Nearest { points, axis, sorted }
    }

    pub(crate) fn find(&self, p: [f64; 3]) -> usize {
        let middle = self.sorted.partition_point(|&i| self.points[i][self.axis] < p[self.axis]);
        let mut best = (f64::MAX, usize::MAX);
        let mut look = |i: usize| {
            if (self.points[i][self.axis] - p[self.axis]).powi(2) > best.0 {
                return false;
            }
            let d = distance(self.points[i], p);
            if (d, i) < best {
                best = (d, i);
            }
            true
        };
        let _ = self.sorted[middle..].iter().all(|&i| look(i));
        let _ = self.sorted[..middle].iter().rev().all(|&i| look(i));
        best.1
    }
}

pub(crate) fn put(d: &mut [u8], at: usize, bytes: &[u8]) {
    d[at..at + bytes.len()].copy_from_slice(bytes);
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The square of the distance.
pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    dot(d, d)
}

pub(crate) fn unit(v: [f64; 3]) -> [f64; 3] {
    let l = dot(v, v).sqrt();
    v.map(|c| c / l)
}

pub(crate) fn bounds(points: impl Iterator<Item = [f64; 3]>) -> ([f64; 3], [f64; 3]) {
    points.fold(([f64::MAX; 3], [f64::MIN; 3]), |(lo, hi), p| ([0, 1, 2].map(|k| lo[k].min(p[k])), [0, 1, 2].map(|k| hi[k].max(p[k]))))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model;

    pub(crate) const VIRT: usize = 0x1000;
    pub(crate) const DRAWABLE: usize = 0x320;
    const SECOND: Place = Place { level: 0, model: 0, geometry: 1 };
    /// slot, bytes, format, header word, header code
    const STREAMS: [(usize, usize, u8, usize, u32); 6] = [(0, 8, 0x10, 0, 0x42), (4, 4, 0x29, 2, 0x21), (9, 4, 0x18, 11, 0x27), (24, 4, 0x1C, 1, 0x26), (28, 4, 0x26, 3, 0x28), (33, 2, 0x0E, 17, 0x42)];

    const SQUARE: [[f64; 3]; 4] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];

    /// A box of six sides with hard edges, as a mesh.
    pub(crate) fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Mesh {
        let mut mesh = Mesh::default();
        for axis in 0..3 {
            for side in [-1.0, 1.0] {
                let (mut n, mut u) = ([0.0; 3], [0.0; 3]);
                (n[axis], u[(axis + 1) % 3]) = (side, 1.0);
                let w = [n[1] * u[2] - n[2] * u[1], n[2] * u[0] - n[0] * u[2], n[0] * u[1] - n[1] * u[0]];
                let first = mesh.vertices.len() as u32;
                for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    let position = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0 + (hi[k] - lo[k]) / 2.0 * (n[k] + a * u[k] + b * w[k]));
                    let uv = [1.0, 1.0 / 7.0, 1.0 / 5.5, 1.0 / 6.0].map(|c| Some([a * 0.15 * c, b * 0.15 * c]));
                    mesh.vertices.push(Vertex { position, normal: n, tangent: [u[0], u[1], u[2], -1.0], uv, colours: [None; 2], like: None, bone: None });
                }
                mesh.triangles.extend([[first, first + 1, first + 2], [first, first + 2, first + 3]]);
            }
        }
        mesh
    }

    /// A ball of `rings` by `around` squares, its vertices shared.
    fn ball(rings: u32, around: u32, middle: [f64; 3], radius: f64) -> Mesh {
        let mut mesh = Mesh::default();
        for i in 0..=rings {
            for j in 0..around {
                let (p, t) = ((i as f64 + 0.5) / (rings + 1) as f64 * std::f64::consts::PI, j as f64 / around as f64 * std::f64::consts::TAU);
                let normal = [p.sin() * t.cos(), p.sin() * t.sin(), p.cos()];
                mesh.vertices.push(Vertex { position: [0, 1, 2].map(|k| middle[k] + radius * normal[k]), normal, tangent: [-t.sin(), t.cos(), 0.0, 1.0], uv: [None; 4], colours: [None; 2], like: None, bone: None });
            }
        }
        for (i, j) in (0..rings).flat_map(|i| (0..around).map(move |j| (i, j))) {
            let [a, b, c, d] = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)].map(|(i, j)| i * around + j % around);
            mesh.triangles.extend([[a, b, c], [a, c, d]]);
        }
        mesh
    }

    /// An entry of one drawable: one model of two geometries, each a square of four vertices on bone 5, with
    /// boxes, the numbers of the extension and a tilted box for each geometry.
    pub(crate) fn fixture() -> Vec<u8> {
        let v = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        let p = |o: usize| (0x6000_0000 + o as u64).to_le_bytes();
        let f = |a: &[f32]| a.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>();
        let mut d = vec![0u8; VIRT + 0x400];
        // the page map says one virtual block and one physical one
        put(&mut d, 0x08, &v(0x40));
        put(&mut d, 0x48, &[1, 1]);
        put(&mut d, 0x18, &v(DRAWABLE));
        put(&mut d, 0x80, &f(&[0.5, 0.5, 0.0, 1.5]));
        put(&mut d, DRAWABLE + 0x20, &f(&[0.5, 0.5, 0.0, 1.5]));
        put(&mut d, DRAWABLE + 0x30, &f(&[-1.0, -1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 0.0]));
        put(&mut d, DRAWABLE + 0x50, &v(0x100));
        put(&mut d, DRAWABLE + 0xB0, &v(0x200));
        put(&mut d, 0x100, &v(0x110));
        put(&mut d, 0x108, &1u16.to_le_bytes());
        put(&mut d, 0x110, &v(0x120));
        put(&mut d, 0x128, &v(0x160));
        put(&mut d, 0x138, &v(0x180));
        put(&mut d, 0x156, &2u16.to_le_bytes());
        put(&mut d, 0x180, &f(&[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0].repeat(3)));
        for (list, at, pairs) in [(0x10, 0x250, vec![0u16, 1]), (0x20, 0x258, vec![0, 2]), (0x30, 0x260, vec![0, 1, 1, 2])] {
            put(&mut d, 0x200 + list, &v(at));
            put(&mut d, at, &pairs.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>());
        }
        put(&mut d, 0x240, &v(0x280));
        for i in 0..2 {
            let g = 0x400 + 0x400 * i;
            let (vb, decl, mo, mb) = (g + 0x80, g + 0x100, g + 0x280, g + 0x2C0);
            put(&mut d, 0x160 + 8 * i, &v(g));
            put(&mut d, g + 8, &v(vb));
            put(&mut d, g + 0x40, &v(mo));
            put(&mut d, vb + 8, &0x40u32.to_le_bytes());
            put(&mut d, vb + 0xC, &4u16.to_le_bytes());
            put(&mut d, vb + 0x18, &p(0x200 * i));
            put(&mut d, vb + 0x40, &v(decl));
            put(&mut d, mo, &v(mb));
            put(&mut d, mo + 8, &1u16.to_le_bytes());
            put(&mut d, mo + 0xA, &2u16.to_le_bytes());
            put(&mut d, mo + 0xC, &(4u32 << 8 | 0x8000_0080).to_le_bytes());
            put(&mut d, mb + 8, &0x10u32.to_le_bytes());
            put(&mut d, mb + 0xC, &4u16.to_le_bytes());
            put(&mut d, mb + 0x18, &p(0x200 * i + 0x180));
            let vd = VIRT + 0x200 * i;
            for s in 0..52 {
                put(&mut d, decl + 4 * s, &0x80u32.to_le_bytes());
            }
            put(&mut d, decl + 0x138, &(4u32 << 10 | 26 << 2 | 1).to_le_bytes());
            let mut at = 0x80;
            for (s, size, format, word, code) in STREAMS {
                put(&mut d, decl + 4 * s, &(at as u32).to_le_bytes());
                (d[decl + 0xD0 + s], d[decl + 0x104 + s]) = (size as u8, format);
                put(&mut d, vd + 4 * word, &((at as u32 / 2) << 8 | code).to_le_bytes());
                at += 4 * size;
            }
            put(&mut d, vd + 23 * 4, &0x200u32.to_le_bytes());
            put(&mut d, vd + 0x60, &f(&[-1.0, -1.0, -1.0]));
            put(&mut d, vd + 0x6C, &2u32.to_le_bytes());
            put(&mut d, vd + 0x70, &f(&[2.0 / 16_777_215.0, 2.0 / 16_777_215.0, 2.0 / 65_535.0, 4.0]));
            let grid = Grid { offset: [-1.0; 3], scale: [2.0 / 16_777_215.0, 2.0 / 16_777_215.0, 2.0 / 65_535.0], axes: [0, 1, 2] };
            for (k, q) in SQUARE.into_iter().enumerate() {
                put(&mut d, vd + 0x80 + 8 * k, &grid.pack(q).to_le_bytes());
                put(&mut d, vd + 0xA0 + 4 * k, &(1u32 << 31 | 511 | 511 << 10).to_le_bytes());
                put(&mut d, vd + 0xB0 + 4 * k, &((k as u32) << 30 | 1023 | 511 << 10 | 511 << 20).to_le_bytes());
                put(&mut d, vd + 0xC0 + 4 * k, &(0x1111_1111 * (k as u32 + 1)).to_le_bytes());
                put(&mut d, vd + 0xD0 + 4 * k, &(k as u32 * 0x0400_0200).to_le_bytes());
                put(&mut d, vd + 0xE0 + 2 * k, &(k as u16 + 7).to_le_bytes());
            }
            let block = meshlet_block(&[meshlet(vec![[0, 1, 2], [0, 2, 3]], 5)], &SQUARE, 0xE00A).unwrap();
            put(&mut d, vd + 0x180, &block);
        }
        for i in 0..2 {
            put(&mut d, 0x280 + 0x50 * i, &f(&[9.0; 20]));
        }
        d
    }

    /// The length of the virtual block of `jointed`.
    pub(crate) const JOINTED: usize = 0x7000;

    /// `fixture` with a skeleton of `bones` bones, where the vertices of the second geometry follow the bones 1, 1, 1
    /// and 2, by numbers of `bytes` bytes. Its two triangles are a meshlet each, the first on bone 1, the second on
    /// both.
    pub(crate) fn jointed(bytes: usize, bones: usize) -> Vec<u8> {
        let v = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        let mut d = fixture();
        put(&mut d, DRAWABLE + 0x18, &v(0xB00));
        put(&mut d, 0xB28, &v(VIRT));
        put(&mut d, 0xB30, &v(VIRT));
        put(&mut d, 0xB6C, &(bones as u16).to_le_bytes());
        for (i, name) in ["root", "door_a", "door_b", "last"].iter().enumerate() {
            put(&mut d, 0xB80 + 0x10 * i, name.as_bytes());
        }
        // the rows of bone bits: words nobody uses in the first, the bones 0, 1 and 2 in the second
        put(&mut d, 0x148, &v(0xC00));
        d[0x151] = 0x31;
        put(&mut d, 0xC00, &[0xEE; ROW]);
        d[0xC00 + ROW] = 0b111;
        let vd = VIRT + 0x200;
        let (format, flags) = if bytes == 1 { (0x3E, 0xC000) } else { (0x39, 0xC002) };
        put(&mut d, 0x900 + 4 * 20, &0xE8u32.to_le_bytes());
        (d[0x900 + 0xD0 + 20], d[0x900 + 0x104 + 20]) = (bytes as u8, format);
        put(&mut d, vd + 4 * 8, &(0x74u32 << 8).to_le_bytes());
        for (k, b) in [1u16, 1, 1, 2].iter().enumerate() {
            put(&mut d, vd + 0xE8 + bytes * k, &b.to_le_bytes()[..bytes]);
        }
        let block = meshlet_block(&[meshlet(vec![[0, 1, 2]], 1), meshlet(vec![[0, 2, 3]], MIXED)], &SQUARE, flags).unwrap();
        put(&mut d, vd + 0x180, &block);
        put(&mut d, 0xA88, &2u16.to_le_bytes());
        put(&mut d, 0xA8C, &(6u32 << 8 | 0x8000_0080).to_le_bytes());
        let physical = d.split_off(VIRT);
        d.resize(JOINTED, 0);
        for i in 0..bones {
            let b = VIRT + 0x50 * i;
            put(&mut d, b + 0x46, &(if i == 0 { -1i16 } else { 0 }).to_le_bytes());
            if i < 3 || i + 1 == bones {
                put(&mut d, b + 0x30, &v(0xB80 + 0x10 * i.min(3)));
            }
        }
        d.extend(physical);
        d
    }

    /// The number of a meshlet's first triangle has 16 bits: the ones after 65,535 are read where they are.
    #[test]
    fn more_triangles_than_16_bits_count_are_read() {
        let all: Vec<Meshlet> = (0..1030u32).map(|k| meshlet(vec![[k % 2, 2, 3]; MESHLET], k as u16)).collect();
        let mut block = vec![0; 16];
        block.extend(meshlet_block(&all, &SQUARE, 0xC002).unwrap());
        assert_eq!(R { d: &block, virt: 16 }.u32(16 + 4).unwrap(), 131_840);
        let read = read_meshlets(&R { d: &block, virt: 16 }, 16, 4).unwrap();
        assert!(read.len() == all.len() && read.iter().zip(&all).all(|(a, b)| (&a.triangles, a.bone) == (&b.triangles, b.bone)));
        // a start that goes back in a small one is still refused, and so is one that leaves a meshlet too many
        let mut small = vec![0; 16];
        small.extend(meshlet_block(&all[..3], &SQUARE, 0xC002).unwrap());
        let mut many = small.clone();
        many[16 + 18 + 16..][..2].copy_from_slice(&200u16.to_le_bytes());
        let e = read_meshlets(&R { d: &many, virt: 16 }, 16, 4).err().expect("refused");
        assert_eq!(format!("{e:#}"), "meshlet 0 has 200 triangles, the most is 128");
        small[16 + 18 + 16 * 2..][..2].copy_from_slice(&5u16.to_le_bytes());
        let e = read_meshlets(&R { d: &small, virt: 16 }, 16, 4).err().expect("refused");
        assert!(format!("{e:#}").contains("meshlet 1 is out of range"), "{e:#}");
    }

    #[test]
    fn many_triangles_around_one_point_are_grouped() {
        let rim = |i: usize| [(i as f64 * 1e-4).cos(), (i as f64 * 1e-4).sin(), 0.0];
        // one corner for all of them
        let shared: Vec<[f64; 3]> = std::iter::once([0.0; 3]).chain((0..65_001).map(rim)).collect();
        let fan: Vec<[u32; 3]> = (0..65_000).map(|i| [0, i + 1, i + 2]).collect();
        // three corners for each, one of them always in the same place
        let own: Vec<[f64; 3]> = (0..21_000).flat_map(|i| [[0.0; 3], rim(2 * i), rim(2 * i + 1)]).collect();
        let stack: Vec<[u32; 3]> = (0..21_000).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect();
        // none next to another
        let apart: Vec<[f64; 3]> = (0..63_000).map(rim).collect();
        for (triangles, positions) in [(&fan, &shared), (&stack, &own), (&stack, &apart)] {
            let groups = group(triangles, positions);
            let mut all: Vec<usize> = groups.iter().flatten().copied().collect();
            all.sort_unstable();
            assert!(all.into_iter().eq(0..triangles.len()));
            for g in groups {
                let vertices: BTreeSet<u32> = g.iter().flat_map(|&t| triangles[t]).collect();
                assert!(g.len() <= MESHLET && vertices.len() <= MESHLET);
            }
        }
    }

    /// The rule of `group` in its plainest form: everything is worked out again for every triangle that is taken.
    fn plain_groups(triangles: &[[u32; 3]], positions: &[[f64; 3]], limit: usize) -> Vec<Vec<usize>> {
        let key = |v: u32| positions[v as usize].map(f64::to_bits);
        let centre = |t: usize| [0, 1, 2].map(|k| triangles[t].iter().map(|&v| positions[v as usize][k]).sum::<f64>() / 3.0);
        let (mut left, mut looks, mut out) = ((0..triangles.len()).collect::<Vec<_>>(), 0, Vec::new());
        while !left.is_empty() {
            let (mut ts, mut next, mut seen, mut take) = (Vec::<usize>::new(), BTreeSet::new(), BTreeSet::new(), Some(left[0]));
            let vertices = |ts: &[usize]| ts.iter().flat_map(|&t| triangles[t]).collect::<BTreeSet<u32>>();
            while let Some(t) = take {
                let mut had = vertices(&ts);
                left.retain(|&l| l != t);
                next.remove(&t);
                ts.push(t);
                for v in triangles[t] {
                    if had.insert(v) && next.len() < NEXT && seen.insert(key(v)) {
                        let there = triangles.iter().enumerate().flat_map(|(t, c)| c.iter().filter(|&&c| key(c) == key(v)).map(move |_| t));
                        next.extend(there.filter(|t| left.contains(t)).take(NEXT));
                    }
                }
                if ts.len() == MESHLET {
                    break;
                }
                let middle = [0, 1, 2].map(|k| ts.iter().map(|&t| centre(t)[k]).fold(0.0, |a, b| a + b) / ts.len() as f64);
                let far = |t: usize| distance(centre(t), middle);
                let added = |t: usize| triangles[t].iter().filter(|v| !had.contains(v)).count();
                take = next.iter().copied().min_by(|&a, &b| added(a).cmp(&added(b)).then(far(a).total_cmp(&far(b))).then(a.cmp(&b)));
                if take.is_none() {
                    let most = if looks < limit { left.len() } else { FEW };
                    looks += left.len().min(most);
                    take = left.iter().copied().take(most).min_by(|&a, &b| far(a).total_cmp(&far(b)).then(a.cmp(&b)));
                }
                take = take.filter(|&t| had.len() + added(t) <= MESHLET);
            }
            ts.sort_unstable();
            out.push(ts);
        }
        out
    }

    /// The groups are the ones the plain rule gives, also with vertices twice at a position, triangles that are there twice or
    /// have a vertex twice, more triangles around a point than are looked at, and no neighbours at all.
    #[test]
    fn the_groups_are_those_of_the_plain_rule() {
        let mut seed = 7u32;
        let mut any = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 8) as usize % n
        };
        for (vertices, spread, count) in [(60, 30, 400), (900, 6, 700), (2000, 400, 500), (1200, 1, 300)] {
            let positions: Vec<[f64; 3]> = (0..vertices).map(|_| [any(spread), any(3), any(spread)].map(|c| c as f64 * 0.1)).collect();
            let triangles: Vec<[u32; 3]> = (0..count).map(|i| if i % 3 == 0 { [0; 3].map(|_| any(vertices) as u32) } else { let v = any(vertices - 3) as u32; [v, v + 1, v + any(3) as u32] }).collect();
            for limit in [LOOKS, 0] {
                assert!(group_within(&triangles, &positions, limit) == plain_groups(&triangles, &positions, limit), "{vertices} vertices");
            }
        }
        // a fan of more triangles than `NEXT`
        let rim = 2 * NEXT as u32;
        let positions: Vec<[f64; 3]> = std::iter::once([0.0; 3]).chain((0..=rim).map(|i| (i as f64 / 90.0).sin_cos()).map(|(x, y)| [x, y, 0.0])).collect();
        let triangles: Vec<[u32; 3]> = (1..=rim).map(|i| [0, i, i + 1]).collect();
        assert!(group_within(&triangles, &positions, LOOKS) == plain_groups(&triangles, &positions, LOOKS));
    }

    /// Past the limit a group only looks at the first triangles left, and still every triangle is in one group.
    #[test]
    fn a_long_search_is_cut_short() {
        // triangles that touch nothing, a metre apart, and the last one close to the first
        let places = (0..2 * FEW).map(|i| if i + 1 == 2 * FEW { 0.1 } else { i as f64 });
        let positions: Vec<[f64; 3]> = places.flat_map(|x| [[x, 0.0, 0.0], [x + 0.01, 0.0, 0.0], [x, 0.01, 0.0]]).collect();
        let triangles: Vec<[u32; 3]> = (0..2 * FEW as u32).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect();
        let last = triangles.len() - 1;
        for (limit, close) in [(LOOKS, true), (0, false)] {
            let groups = group_within(&triangles, &positions, limit);
            assert_eq!(groups[0].contains(&last), close);
            let mut all: Vec<usize> = groups.iter().flatten().copied().collect();
            all.sort_unstable();
            assert!(all.into_iter().eq(0..triangles.len()));
            assert!(groups.iter().all(|g| 3 * g.len() <= MESHLET));
        }
    }

    /// The same point as when all are looked at, whichever way the points are spread.
    #[test]
    fn the_closest_point_is_found_on_every_axis() {
        for axis in 0..3 {
            let points: Vec<[f64; 3]> = (0..200).map(|i| {
                let mut p = [0, 1, 2].map(|k| ((i * (7 + 6 * k)) % 11) as f64 / 10.0);
                p[axis] = ((i * 37) % 100) as f64 / 10.0;
                p
            }).collect();
            let near = Nearest::new(&points);
            assert_eq!(near.axis, axis);
            for i in 0..100 {
                let p = [0, 1, 2].map(|k| ((i * (5 + 8 * k)) % 23) as f64 / 2.0 - 1.0);
                let all = (0..points.len()).min_by(|&a, &b| distance(points[a], p).total_cmp(&distance(points[b], p))).unwrap();
                assert_eq!(near.find(p), all);
            }
        }
    }

    fn on(mut mesh: Mesh, bone: &str) -> Mesh {
        mesh.vertices.iter_mut().for_each(|v| v.bone = Some(bone.to_string()));
        mesh
    }

    fn join(meshes: &[Mesh]) -> Mesh {
        let mut out = Mesh::default();
        for m in meshes {
            let first = out.vertices.len() as u32;
            out.vertices.extend(m.vertices.iter().cloned());
            out.triangles.extend(m.triangles.iter().map(|t| t.map(|v| v + first)));
        }
        out
    }

    /// Two boxes on two bones and a triangle between them.
    fn two_boxes() -> Mesh {
        let mut mesh = join(&[on(cuboid([-0.25, -0.5, 0.25], [0.0, 0.25, 0.75]), "door_b"), on(cuboid([0.25, -0.5, 0.25], [0.5, 0.25, 0.75]), "last")]);
        mesh.triangles.push([0, 1, 24]);
        mesh
    }

    /// The bone of each vertex, the meshlets with their entries in the bone table, and the row of bone bits, of the
    /// second geometry of `jointed`.
    #[allow(clippy::type_complexity)]
    fn bones_of(d: &[u8]) -> (Vec<u16>, Vec<(u16, Vec<u16>)>, Vec<usize>) {
        let physical = |at: usize| JOINTED + word32(d, at) as usize - 0x6000_0000;
        let (vd, md) = (physical(0x880 + 0x18), physical(0xAC0 + 0x18));
        let at = vd + word32(d, 0x900 + 4 * 20) as usize;
        assert_eq!(word32(d, vd + 4 * 8), ((at - vd) as u32 / 2) << 8);
        let bones: Vec<u16> = (0..word32(d, 0x900 + 0x138) as usize >> 10).map(|i| if d[0x900 + 0xD0 + 20] == 1 { d[at + i] as u16 } else { word16(d, at + 2 * i) }).collect();
        let (count, triangles, references) = (word16(d, md) as usize, word32(d, md + 4) as usize, word32(d, md + 8) as usize);
        let refs = md + 12 + 16 * count + 4 * triangles;
        let start = |k: usize| if k < count { word16(d, md + 16 + 16 * k) as usize } else { references };
        let meshlets = (0..count).map(|k| (word16(d, refs + 2 * references + 2 * k), (start(k)..start(k + 1)).map(|i| bones[word16(d, refs + 2 * i) as usize]).collect())).collect();
        (bones, meshlets, (0..8 * ROW).filter(|b| d[0xC00 + ROW + b / 8] >> (b % 8) & 1 == 1).collect())
    }

    // read here and not through the writer's own readers
    fn word16(d: &[u8], at: usize) -> u16 {
        u16::from_le_bytes(d[at..at + 2].try_into().unwrap())
    }

    fn word32(d: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(d[at..at + 4].try_into().unwrap())
    }

    fn float(d: &[u8], at: usize) -> f64 {
        f32::from_bits(word32(d, at)) as f64
    }

    fn error(d: &[u8], at: Place, mesh: &Mesh) -> String {
        format!("{:#}", write(d, VIRT, at, mesh, true).unwrap_err())
    }

    /// Every vertex is in its meshlet's sphere, its geometry's box and its tilted box, and the bones are the block's.
    fn check_bounds(d: &[u8], meshlets: usize) {
        let r = R { d, virt: VIRT };
        let geometry = &model::drawables(d, VIRT).unwrap()[0].geometries[1];
        let (vb, mb) = (0x880, 0xAC0);
        let md = r.p(mb + 0x18).unwrap();
        assert_eq!(r.u16(md).unwrap() as usize, meshlets);
        let read = read_meshlets(&r, md, geometry.positions.len()).unwrap();
        for (k, m) in read.iter().enumerate() {
            let at = md + 12 + 16 * k;
            let xy = r.u32(at + 8).unwrap();
            let centre = [xy & 0xFFF, xy >> 12, r.u16(at + 12).unwrap() as u32].map(|c| (c as f64 - 2047.5) / 16.0);
            let radius = half::f16::from_bits(r.u16(at + 2).unwrap()).to_f64();
            for &v in &m.references {
                let p = geometry.positions[v as usize].map(|c| c as f64);
                assert!(distance(centre, p).sqrt() <= radius + 1e-6);
                for (lo, hi) in [(0x180 + 64, 0x180 + 80), (0x280 + 0x50, 0x280 + 0x60), (DRAWABLE + 0x30, DRAWABLE + 0x40)] {
                    for c in 0..3 {
                        assert!(p[c] >= r.f32(lo + 4 * c).unwrap() as f64 - 1e-6 && p[c] <= r.f32(hi + 4 * c).unwrap() as f64 + 1e-6);
                    }
                }
            }
            let table = md + 12 + 16 * read.len() + 4 * r.u32(md + 4).unwrap() as usize + 2 * r.u32(md + 8).unwrap() as usize;
            assert_eq!(r.u16(table + 2 * k).unwrap(), 5);
        }
        for b in [vb, mb] {
            let (start, size) = (r.p(b + 0x18).unwrap() - VIRT, 4 * r.u32(b + 8).unwrap() as usize);
            let rest = (d.len() - VIRT) / BLOCK * BLOCK;
            assert!(start >= rest || start + size <= rest);
        }
    }

    #[test]
    fn a_box_joins_a_geometry() {
        let d = fixture();
        let mesh = cuboid([-0.25, -0.5, 0.25], [0.5, 0.25, 0.75]);
        let out = write(&d, VIRT, SECOND, &mesh, true).unwrap();
        assert_eq!(out, write(&d, VIRT, SECOND, &mesh, true).unwrap());
        let gs = &model::drawables(&out, VIRT).unwrap()[0].geometries;
        assert_eq!((gs[0].positions.len(), gs[0].indices.len()), (4, 6));
        assert_eq!((gs[1].positions.len(), gs[1].indices.len()), (28, 42));
        for (i, v) in mesh.vertices.iter().enumerate() {
            for k in 0..3 {
                assert!((gs[1].positions[4 + i][k] as f64 - v.position[k]).abs() < 2e-5);
                assert!((gs[1].normals[4 + i][k] as f64 - v.normal[k]).abs() < 3e-3);
            }
            assert!((gs[1].uvs.as_ref().unwrap()[4 + i][0] as f64 - v.uv[0].unwrap()[0]).abs() < 1e-4);
        }
        check_bounds(&out, 2);
        // the streams the header names are the declaration's, a vertex takes the rest of the closest one
        let r = R { d: &out, virt: VIRT };
        let vd = r.p(0x880 + 0x18).unwrap();
        for (s, size, _, word, code) in STREAMS {
            let o = r.u32(0x900 + 4 * s).unwrap();
            assert_eq!((r.u32(vd + 4 * word).unwrap(), o % 4), ((o / 2) << 8 | code, 0));
            assert_eq!(&out[vd + o as usize..][..4 * size], &d[VIRT + 0x200 + R { d: &d, virt: VIRT }.u32(0x900 + 4 * s).unwrap() as usize..][..4 * size]);
        }
        let near = (0..4).min_by(|a, b| distance(gs[1].positions[*a].map(f64::from), mesh.vertices[1].position).total_cmp(&distance(gs[1].positions[*b].map(f64::from), mesh.vertices[1].position))).unwrap();
        let colour = vd + r.u32(0x900 + 4 * 24).unwrap() as usize;
        assert_eq!(r.u32(colour + 4 * 5).unwrap(), 0x1111_1111 * (near as u32 + 1));
        // the counts: two triangles and twelve, four references and 24, in the meshlet object and in the block
        assert_eq!((word16(&out, 0xA80 + 8), word16(&out, 0xA80 + 0xA)), (2, 14));
        assert_eq!(word32(&out, 0xA80 + 0xC), 28 << 8 | 0x8000_0080);
        let md = VIRT + word32(&out, 0xAC0 + 0x18) as usize - 0x6000_0000;
        assert_eq!((word16(&out, md), word32(&out, md + 4), word32(&out, md + 8)), (2, 14, 28));
        // the tilted box: the square and the box in it, not tilted, the fourth floats 0
        let tilted = [[-0.25, -0.5, 0.0, 0.0], [1.0, 1.0, 0.75, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        for (i, want) in tilted.into_iter().flatten().enumerate() {
            let near = if i < 8 { 2e-5 } else { 0.0 };
            assert!((float(&out, 0x2D0 + 4 * i) - want).abs() <= near, "float {i} of the tilted box");
        }
        // everything else keeps its bytes: the old physical block, the first geometry, the drawable's bounds
        assert_eq!(out[VIRT..d.len()], d[VIRT..]);
        let own = |o: usize| (0x180..0x1A0).contains(&o) || (0x1C0..0x1E0).contains(&o) || (0x2D0..0x320).contains(&o) || (0x880..0xAE0).contains(&o);
        assert!((0..VIRT).all(|o| own(o) || out[o] == d[o]));
    }

    #[test]
    fn a_mesh_on_several_bones_joins_a_geometry() {
        for (bytes, count) in [(1, 40), (2, 40), (2, 300)] {
            let (d, mesh, last) = (jointed(bytes, count), two_boxes(), count - 1);
            let out = write(&d, JOINTED, SECOND, &mesh, true).unwrap();
            let (bones, meshlets, row) = bones_of(&out);
            let want: Vec<u16> = [[1, 1, 1, 2].as_slice(), &[2; 24], &vec![last as u16; 24]].concat();
            assert_eq!(bones, want);
            assert_eq!(row, [0, 1, 2, last]);
            assert_eq!(meshlets.iter().map(|m| m.0).collect::<Vec<_>>(), [1, MIXED, 2, last as u16, MIXED]);
            for (entry, bones) in &meshlets {
                let one = bones.iter().all(|b| b == &bones[0]);
                assert_eq!(*entry, if one { bones[0] } else { MIXED });
            }
            // the program's reader names the same bones
            let drawable = &model::drawables(&out, JOINTED).unwrap()[0];
            let g = &drawable.geometries[1];
            for (i, v) in mesh.vertices.iter().enumerate() {
                assert_eq!(drawable.bones[g.joints[4 + i][0] as usize].name, *v.bone.as_ref().unwrap());
            }
            assert_eq!((g.positions.len(), g.indices.len()), (52, 6 + 75));
            // the first geometry's row keeps its bytes
            assert_eq!(out[0xC00..0xC00 + ROW], d[0xC00..0xC00 + ROW]);
            assert_eq!(word32(&out, VIRT), word32(&d, VIRT));
            assert_eq!(out[JOINTED..d.len()], d[JOINTED..]);
            // in place of the geometry's own triangles, its own bones go from the row
            let out = write(&d, JOINTED, SECOND, &mesh, false).unwrap();
            let (bones, meshlets, row) = bones_of(&out);
            assert_eq!((bones, row), (want[4..].to_vec(), vec![0, 2, last]));
            assert_eq!(meshlets.iter().map(|m| m.0).collect::<Vec<_>>(), [2, last as u16, MIXED]);
        }
    }

    #[test]
    fn a_new_vertex_has_all_its_weight_on_its_bone() {
        for (bytes, format) in [(4, 0x1E), (8, 0x0C)] {
            // the weights are the 4 bytes a vertex after the texture coordinates, the numbers follow them
            let (mut d, vd) = (jointed(1, 40), JOINTED + 0x200);
            put(&mut d, 0x900 + 4 * 16, &0xE8u32.to_le_bytes());
            put(&mut d, 0x900 + 4 * 20, &0xF8u32.to_le_bytes());
            for (s, size, f) in [(16, 4, 0x1C), (20, bytes, format)] {
                (d[0x900 + 0xD0 + s], d[0x900 + 0x104 + s]) = (size as u8, f);
            }
            put(&mut d, vd + 4 * 6, &(0x74u32 << 8 | 0x26).to_le_bytes());
            put(&mut d, vd + 4 * 8, &(0x7Cu32 << 8).to_le_bytes());
            put(&mut d, vd + 0xE8, &[128, 127, 0, 0].repeat(4));
            let own: Vec<u8> = (1..=4 * bytes as u8).collect();
            put(&mut d, vd + 0xF8, &own);
            let out = write(&d, JOINTED, SECOND, &two_boxes(), true).unwrap();
            let at = JOINTED + word32(&out, 0x880 + 0x18) as usize - 0x6000_0000;
            let stream = |s: usize, size: usize| &out[at + word32(&out, 0x900 + 4 * s) as usize..][..52 * size];
            assert_eq!(stream(16, 4), [[128, 127, 0, 0].repeat(4), [255, 0, 0, 0].repeat(48)].concat());
            let number = |b: u8| [vec![b], vec![0; bytes - 1]].concat();
            assert_eq!(stream(20, bytes), [own, number(2).repeat(24), number(39).repeat(24)].concat());
            assert_eq!((word32(&out, at + 24) >> 8, word32(&out, at + 32) >> 8), (word32(&out, 0x940) / 2, word32(&out, 0x950) / 2));
        }
    }

    #[test]
    fn a_stream_with_an_unknown_meaning_is_refused() {
        for s in [11, 17, 21] {
            let mut d = jointed(1, 40);
            d[0x900 + 0xD0 + s] = 4;
            assert_eq!(write(&d, JOINTED, SECOND, &two_boxes(), true).unwrap_err().to_string(), format!("vertex stream {s} is not handled"));
        }
    }

    #[test]
    fn a_table_without_bones_stays_without() {
        // the geometry's own meshlet on one bone has no bone in the table
        let mut d = jointed(2, 40);
        let table = JOINTED + 0x380 + 12 + 2 * 16 + 2 * 4 + 2 * 6;
        assert_eq!((word16(&d, table), word16(&d, table + 2)), (1, MIXED));
        put(&mut d, table, &MIXED.to_le_bytes());
        for keep in [true, false] {
            let (_, meshlets, _) = bones_of(&write(&d, JOINTED, SECOND, &two_boxes(), keep).unwrap());
            assert!(meshlets.len() >= 3 && meshlets.iter().all(|m| m.0 == MIXED));
        }
        // also when each of its own meshlets is on several bones
        let bones = JOINTED + 0x2E8;
        for k in 0..4 {
            put(&mut d, bones + 2 * k, &(k as u16 % 2).to_le_bytes());
        }
        let (_, meshlets, _) = bones_of(&write(&d, JOINTED, SECOND, &two_boxes(), true).unwrap());
        assert!(meshlets.len() >= 4 && meshlets.iter().all(|m| m.0 == MIXED));
        // one meshlet with a name is enough for names
        put(&mut d, table + 2, &1u16.to_le_bytes());
        let (_, meshlets, _) = bones_of(&write(&d, JOINTED, SECOND, &two_boxes(), true).unwrap());
        assert!(meshlets[2..].iter().any(|m| m.0 != MIXED));
    }

    #[test]
    fn a_bone_the_geometry_cannot_take_is_refused() {
        let error = |d: &[u8], mesh: &Mesh| format!("{:#}", write(d, JOINTED, SECOND, mesh, true).unwrap_err());
        let (d, box_) = (jointed(2, 40), cuboid([0.0; 3], [0.5; 3]));
        assert_eq!(error(&d, &on(box_.clone(), "wing_z")), "the entry has no bone named \"wing_z\"");
        assert_eq!(error(&d, &box_), "vertex 0 names no bone, and the geometry's vertices follow bones of their own");
        assert_eq!(error(&jointed(1, 300), &on(box_.clone(), "last")), "the geometry has 1 byte a bone number, a bone of the mesh has a number over 255");
        let mut other = d.clone();
        other[0x151] = 0x05;
        assert_eq!(error(&other, &on(box_.clone(), "last")), "the model names its bones by hash, which is not handled");
        let mut other = d.clone();
        put(&mut other, 0x148, &(0x5000_0000 + JOINTED as u64 - 2 * ROW as u64 + 1).to_le_bytes());
        assert_eq!(error(&other, &on(box_.clone(), "last")), "the geometry's row of bones runs past the end");
        let mut other = d.clone();
        (other[0x900 + 0xD0 + 16], other[0x900 + 0x104 + 16]) = (4, 0x1C);
        assert_eq!(error(&other, &on(box_.clone(), "last")), "bone numbers of 2 bytes, format 0x39, and weights of 4 bytes, format 0x1c, do not go with meshlet flags 0xc002");
        // meshlet flags of the other size of number
        let mut other = d.clone();
        put(&mut other, JOINTED + 0x382, &0xC000u16.to_le_bytes());
        assert_eq!(error(&other, &on(box_.clone(), "last")), "bone numbers of 2 bytes, format 0x39, and weights of 0 bytes, format 0x0, do not go with meshlet flags 0xc000");
        // a geometry on one bone as a whole takes that bone's name and no other
        let mut one = d.clone();
        put(&mut one, 0x160 + 8, &0x5000_0400u64.to_le_bytes());
        put(&mut one, 0x156, &1u16.to_le_bytes());
        put(&mut one, JOINTED + 0x182, &0xE002u16.to_le_bytes());
        let first = Place { geometry: 0, ..SECOND };
        assert!(write(&one, JOINTED, first, &on(box_.clone(), "door_a"), true).is_ok());
        let e = write(&one, JOINTED, first, &on(box_, "door_b"), true).unwrap_err();
        assert_eq!(e.to_string(), "vertex 0 is on bone \"door_b\", the geometry follows bone 1 as a whole");
    }

    /// A vertex with a colour of its own gets it, and the ones next to it keep the closest vertex's. A geometry without
    /// that stream, or with another kind of it, can't take one.
    #[test]
    fn a_vertex_has_its_own_colour() {
        let d = fixture();
        let plain = cuboid([-0.25, -0.5, 0.25], [0.5, 0.25, 0.75]);
        let colours = |out: &[u8]| -> Vec<u32> {
            let r = R { d: out, virt: VIRT };
            let at = r.p(0x880 + 0x18).unwrap() + r.u32(0x900 + 4 * 24).unwrap() as usize;
            (0..28).map(|i| r.u32(at + 4 * i).unwrap()).collect()
        };
        let mut want = colours(&write(&d, VIRT, SECOND, &plain, true).unwrap());
        let mut mesh = plain.clone();
        for i in (0..24).step_by(3) {
            mesh.vertices[i].colours[0] = Some([i as u8, 2, 3, 4]);
            want[4 + i] = u32::from_le_bytes([i as u8, 2, 3, 4]);
        }
        assert_eq!(colours(&write(&d, VIRT, SECOND, &mesh, true).unwrap()), want);
        let mut second = plain.clone();
        second.vertices[5].colours[1] = Some([1; 4]);
        assert_eq!(error(&d, SECOND, &second), "vertex stream 25 of 0 bytes, format 0x0, can't take the mesh's colours");
        let mut other = d.clone();
        other[0x900 + 0x104 + 24] = 0x1E;
        assert!(write(&other, VIRT, SECOND, &plain, true).is_ok());
        assert_eq!(error(&other, SECOND, &mesh), "vertex stream 24 of 4 bytes, format 0x1e, can't take the mesh's colours");
    }

    #[test]
    fn the_axis_with_sixteen_bits_stays_the_donors() {
        // the word at +0x6C: 0 stores (z, y, x), 1 stores (z, x, y), the last one with 16 bits
        for (mode, axes) in [(0u32, [2usize, 1, 0]), (1, [2, 0, 1])] {
            let (mut d, vd) = (fixture(), VIRT + 0x200);
            put(&mut d, vd + 0x6C, &mode.to_le_bytes());
            let old = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
            for (k, p) in old.into_iter().enumerate() {
                let cells = [0, 1, 2].map(|f| ((p[axes[f]] + 1.0) / 2.0 * FIELD_MAX[f]).round() as u64);
                put(&mut d, vd + 0x80 + 8 * k, &pack(cells).to_le_bytes());
            }
            // the first box fits the donor's grid, the second leaves it on every axis
            for mesh in [cuboid([-0.25, -0.5, 0.25], [0.5, 0.25, 0.75]), cuboid([-1.25, -2.5, 0.25], [0.5, 0.25, 3.75])] {
                let out = write(&d, VIRT, SECOND, &mesh, true).unwrap();
                let r = R { d: &out, virt: VIRT };
                assert_eq!(r.u32(r.p(0x880 + 0x18).unwrap() + 0x6C).unwrap(), mode);
                let g = &model::drawables(&out, VIRT).unwrap()[0].geometries[1];
                for (got, want) in g.positions.iter().zip(old.into_iter().chain(mesh.vertices.iter().map(|v| v.position))) {
                    assert!((0..3).all(|k| (got[k] as f64 - want[k]).abs() < 4e-5), "{mode}: {got:?} for {want:?}");
                }
                check_bounds(&out, 2);
            }
        }
        let mut d = fixture();
        put(&mut d, VIRT + 0x200 + 0x6C, &3u32.to_le_bytes());
        assert_eq!(error(&d, SECOND, &cuboid([0.0; 3], [0.5; 3])), "position axis order 3 is not known");
    }

    /// `fixture` as a .zdr: the root is the drawable, and its geometries have no bones and no bone table.
    pub(crate) fn prop() -> Vec<u8> {
        let mut d = fixture();
        d.copy_within(DRAWABLE + 0x10..DRAWABLE + 0x60, 0x10);
        let extension = d[DRAWABLE + 0xB0..DRAWABLE + 0xB8].to_vec();
        put(&mut d, 0xB0, &extension);
        for i in 0..2 {
            let block = meshlet_block(&[meshlet(vec![[0, 1, 2], [0, 2, 3]], 0)], &SQUARE, NO_BONES).unwrap();
            d[VIRT + 0x200 * i + 0x180..][..0x40].fill(0);
            put(&mut d, VIRT + 0x200 * i + 0x180, &block);
        }
        d
    }

    #[test]
    fn a_prop_takes_a_mesh_without_bones() {
        let d = prop();
        let mesh = ball(9, 16, [0.0, -2.0, 0.5], 1.5);
        for keep in [true, false] {
            let out = write(&d, VIRT, SECOND, &mesh, keep).unwrap();
            let r = R { d: &out, virt: VIRT };
            let md = r.p(0xAC0 + 0x18).unwrap();
            let (count, triangles, references) = (word16(&out, md) as usize, word32(&out, md + 4) as usize, word32(&out, md + 8) as usize);
            assert_eq!((word16(&out, md + 2), triangles), (NO_BONES, mesh.triangles.len() + if keep { 2 } else { 0 }));
            // nothing after the references but what fills the last 16 bytes
            let end = 12 + 16 * count + 4 * triangles + 2 * references;
            assert_eq!(4 * word32(&out, 0xAC0 + 8) as usize, end.next_multiple_of(16));
            assert!(out[md + end..md + end.next_multiple_of(16)].iter().all(|&b| b == 0));
            let read: usize = read_meshlets(&r, md, 4 + mesh.vertices.len()).unwrap().iter().map(|m| m.triangles.len()).sum();
            assert_eq!(read, triangles);
            // the root's box grows, and its bytes at 0x80, no copy of the sphere here, stay
            let low = mesh.vertices.iter().map(|v| v.position[1]).fold(-1.0, f64::min);
            assert!(low < -3.0 && (float(&out, 0x34) - low).abs() < 0.01);
            assert_eq!(out[0x80..0x90], d[0x80..0x90]);
        }
        assert!(error(&d, SECOND, &on(mesh, "chassis")).contains("no bone named"));
    }

    #[test]
    fn a_ball_replaces_a_geometry_and_widens_the_bounds() {
        let d = fixture();
        let mesh = ball(39, 64, [0.0, -2.0, 0.5], 1.5);
        let out = write(&d, VIRT, SECOND, &mesh, false).unwrap();
        let g = &model::drawables(&out, VIRT).unwrap()[0].geometries[1];
        assert_eq!((g.positions.len(), g.indices.len()), (2560, 3 * 4992));
        // the same triangles, in another order
        let turn = |t: [u32; 3]| { let k = (0..3).min_by_key(|&k| t[k]).unwrap(); [t[k], t[(k + 1) % 3], t[(k + 2) % 3]] };
        let mut a: Vec<_> = mesh.triangles.iter().map(|&t| turn(t)).collect();
        let mut b: Vec<_> = g.indices.chunks(3).map(|t| turn([t[0], t[1], t[2]])).collect();
        (a.sort_unstable(), b.sort_unstable());
        assert_eq!(a, b);
        let r = R { d: &out, virt: VIRT };
        let count = r.u16(0xA80 + 8).unwrap() as usize;
        assert!((39..80).contains(&count), "{count} meshlets");
        check_bounds(&out, count);
        for at in [0x180, DRAWABLE + 0x30] {
            assert!((r.f32(at + 4).unwrap() + 3.5).abs() < 0.01 && r.f32(at + 0x14).unwrap() == 1.0);
        }
        // the counts, from the first word of each meshlet
        let md = VIRT + word32(&out, 0xAC0 + 0x18) as usize - 0x6000_0000;
        let words: Vec<u32> = (0..count).map(|k| word16(&out, md + 12 + 16 * k) as u32).collect();
        assert_eq!(words.iter().map(|w| (w >> 7 & 127) + 1).sum::<u32>(), 4992);
        assert_eq!((word16(&out, 0xA80 + 0xA), word32(&out, md + 4)), (4992, 4992));
        let references: u32 = words.iter().map(|w| (w & 127) + 1).sum();
        assert_eq!((word32(&out, 0xA80 + 0xC), word32(&out, md + 8)), (references << 8 | 0x8000_0080, references));
        // the drawable's box was -1 to 1 on each axis; the sphere is the middle and half the diagonal of the new one
        let mut square = 0.0;
        for k in 0..3 {
            let lo = mesh.vertices.iter().map(|v| v.position[k]).fold(-1.0, f64::min);
            let hi = mesh.vertices.iter().map(|v| v.position[k]).fold(1.0, f64::max);
            assert!((float(&out, DRAWABLE + 0x20 + 4 * k) - (lo + hi) / 2.0).abs() < 1e-4);
            square += (hi - lo) * (hi - lo) / 4.0;
        }
        assert!(square > 9.0 && (float(&out, DRAWABLE + 0x2C) - square.sqrt()).abs() < 1e-4);
        // the root's copy of it follows, but not one that was something else
        assert_eq!(out[0x80..0x90], out[DRAWABLE + 0x20..DRAWABLE + 0x30]);
        let mut other = d.clone();
        other[0x84] ^= 1;
        let out = write(&other, VIRT, SECOND, &mesh, false).unwrap();
        assert_eq!(out[0x80..0x90], other[0x80..0x90]);
        assert_ne!(out[DRAWABLE + 0x20..DRAWABLE + 0x30], d[DRAWABLE + 0x20..DRAWABLE + 0x30]);
    }

    /// The memory blocks the game makes of a physical block of `length` bytes.
    fn memory_blocks(length: usize) -> usize {
        [length / 0x1_0000, length % 0x1_0000 / 16].iter().filter(|&&n| n > 0).count()
    }

    #[test]
    fn the_page_map_has_a_slot_for_every_block() {
        let mesh = cuboid([-0.25, -0.5, 0.25], [0.5, 0.25, 0.75]);
        // whole blocks, a rest alone that grows past 64 KiB, and both
        for (old, new) in [(0x3_0000, 0x4_0000), (0xFF00, 0x2_0000), (0x400, 0x900), (0x3_0400, 0x3_0900)] {
            let mut d = fixture();
            d.resize(VIRT + old, 0);
            let out = write(&d, VIRT, SECOND, &mesh, true).unwrap();
            assert_eq!(memory_blocks(out.len() - VIRT), memory_blocks(old), "0x{old:x}");
            assert!((new - 0x200..=new).contains(&(out.len() - VIRT)), "0x{old:x} grew to 0x{:x}", out.len() - VIRT);
            check_bounds(&out, 2);
        }
    }

    #[test]
    fn a_count_past_the_file_is_refused() {
        let mesh = cuboid([0.0; 3], [0.5; 3]);
        for at in [4, 8] {
            let mut d = fixture();
            d[VIRT + 0x380 + at + 3] = 0xFF;
            assert_eq!(error(&d, SECOND, &mesh), "the meshlets run past the end");
        }
    }

    #[test]
    fn a_vertex_header_past_the_end_is_refused() {
        // the streams fit in the last 64 bytes, the 128 bytes of the header do not
        let mut d = fixture();
        let last = d.len() - VIRT - 64;
        put(&mut d, 0x880 + 0x18, &(0x6000_0000 + last as u64).to_le_bytes());
        for (s, ..) in STREAMS {
            put(&mut d, 0x900 + 4 * s, &0u32.to_le_bytes());
        }
        assert_eq!(error(&d, SECOND, &cuboid([0.0; 3], [0.5; 3])), "the vertex data's header runs past the end");
        // 128 bytes from the end the header fits, one byte later it does not; the last number read is at 0x78
        let length = d.len() + 128;
        d.resize(length, 0);
        for (left, fits) in [(128, true), (127, false)] {
            let last = d.len() - VIRT - left;
            put(&mut d, 0x880 + 0x18, &(0x6000_0000 + last as u64).to_le_bytes());
            let header = [1.0f32 / 4096.0; 3].map(f32::to_le_bytes).concat();
            d[VIRT + last..].fill(0);
            put(&mut d, VIRT + last + 0x6C, &2u32.to_le_bytes());
            put(&mut d, VIRT + last + 0x70, &header);
            let result = write(&d, VIRT, SECOND, &cuboid([0.0; 3], [0.5; 3]), false).map(|_| ()).map_err(|e| e.to_string());
            assert_eq!(result, if fits { Ok(()) } else { Err("the vertex data's header runs past the end".to_string()) });
        }
    }

    #[test]
    fn a_box_past_the_end_is_refused() {
        // no file `write` takes gets here, its vertex data lies behind the box
        let mut d = fixture()[..VIRT].to_vec();
        put(&mut d, 0x138, &(0x5000_0000 + VIRT as u64 - 16).to_le_bytes());
        let mut out = d.clone();
        let result = put_bounds(&mut out, &R { d: &d, virt: VIRT }, DRAWABLE, 0x120, 1, 0, [0.0; 3], [1.0; 3]);
        assert_eq!(result.unwrap_err().to_string(), "model: read past the end");
        assert!(out == d);
        // two geometries: the model's box, then one each. The second one's ends 16 bytes past the block, then with it
        for (at, fits) in [(VIRT - 80, false), (VIRT - 96, true)] {
            put(&mut d, 0x138, &(0x5000_0000 + at as u64).to_le_bytes());
            let mut out = d.clone();
            let result = put_bounds(&mut out, &R { d: &d, virt: VIRT }, DRAWABLE, 0x120, 2, 1, [0.0; 3], [1.0; 3]);
            assert_eq!(result.is_ok(), fits);
            assert_eq!(out == d, !fits);
        }
    }

    #[test]
    fn the_boxes_of_a_model_of_two_geometries() {
        // the model's box and the drawable's grow, the geometry's is the new one, the other geometry's stays
        for (geometry, count) in [(0, 2), (1, 2), (1, 3)] {
            let d = fixture();
            let mut out = d.clone();
            put_bounds(&mut out, &R { d: &d, virt: VIRT }, DRAWABLE, 0x120, count, geometry, [0.25, -3.0, 0.5], [0.5, 0.5, 2.0]).unwrap();
            let floats = |at: usize| (0..8).map(|k| float(&out, at + 4 * k)).collect::<Vec<_>>();
            assert_eq!(floats(0x180), [0.0, -3.0, 0.0, 0.0, 1.0, 1.0, 2.0, 1.0]);
            assert_eq!(floats(0x1A0 + 32 * geometry), [0.25, -3.0, 0.5, 0.25, 0.5, 0.5, 2.0, 0.5]);
            assert_eq!(floats(0x1A0 + 32 * (1 - geometry)), [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0]);
            assert_eq!(floats(DRAWABLE + 0x30), [-1.0, -3.0, -1.0, 0.0, 1.0, 1.0, 2.0, 0.0]);
            assert_eq!(out[0x80..0x90], out[DRAWABLE + 0x20..DRAWABLE + 0x30]);
        }
    }

    #[test]
    fn a_grid_that_is_not_a_number_is_refused() {
        for at in [0x60, 0x74] {
            let mut d = fixture();
            put(&mut d, VIRT + 0x200 + at, &f32::NAN.to_le_bytes());
            assert_eq!(error(&d, SECOND, &cuboid([0.0; 3], [0.5; 3])), "the geometry's position grid is not a number");
        }
    }

    #[test]
    fn a_reference_past_the_vertices_is_refused() {
        let mut d = fixture();
        // the header, one meshlet, two triangles, then the third reference
        put(&mut d, VIRT + 0x380 + 12 + 16 + 8 + 4, &4u16.to_le_bytes());
        assert_eq!(error(&d, SECOND, &cuboid([0.0; 3], [0.5; 3])), "meshlet 0 names vertex 4, the geometry has 4");
    }

    #[test]
    fn a_changed_byte_does_not_stop_the_program() {
        let mesh = cuboid([-1.25, -0.5, 0.25], [0.5, 0.25, 0.75]);
        let d = fixture();
        let all = 0..d.len();
        change_every_byte(&d, VIRT, &mesh, all);
    }

    #[test]
    fn a_changed_byte_of_a_jointed_geometry_does_not_stop_the_program() {
        // the first bones are enough of the skeleton
        let d = jointed(2, 40);
        change_every_byte(&d, JOINTED, &two_boxes(), (0..VIRT + 0x150).chain(JOINTED..d.len()));
    }

    fn change_every_byte(d: &[u8], virt: usize, mesh: &Mesh, places: impl Iterator<Item = usize>) {
        let (mut written, mut refused) = (0, 0);
        for at in places {
            for value in [0, 1, 0x7F, 0xFF, d[at] ^ 0x80, d[at].wrapping_add(1), d[at].wrapping_sub(1)] {
                let mut other = d.to_vec();
                other[at] = value;
                for keep in [true, false] {
                    match std::panic::catch_unwind(|| write(&other, virt, SECOND, mesh, keep)) {
                        Ok(Ok(_)) => written += 1,
                        Ok(Err(_)) => refused += 1,
                        Err(_) => panic!("byte 0x{at:x} as 0x{value:02x}, keep {keep}"),
                    }
                }
            }
        }
        assert!(written > 1000 && refused > 1000, "{written} written, {refused} refused");
    }

    #[test]
    fn the_first_reference_has_seventeen_bits() {
        // 1,300 loose sheets of 24 used vertices and 16 triangles
        let mut mesh = Mesh::default();
        for s in 0..1300u32 {
            let first = mesh.vertices.len() as u32;
            for k in 0..25 {
                let position = [(k % 5) as f64 * 0.01 + (s % 40) as f64 * 0.05 - 1.0, (k / 5) as f64 * 0.01 + (s / 40) as f64 * 0.05 - 1.0, 0.5];
                mesh.vertices.push(Vertex { position, normal: [0.0, 0.0, 1.0], tangent: [1.0, 0.0, 0.0, 1.0], uv: [None; 4], colours: [None; 2], like: None, bone: None });
            }
            for q in (0..20).filter(|q| q % 5 != 4) {
                mesh.triangles.push([q, q + 1, q + 6].map(|k| first + k));
            }
        }
        // each sheet three times over: 62,400 triangles, 93,600 references
        let sets: Vec<Vec<[u32; 3]>> = (0..3).flat_map(|_| mesh.triangles.chunks(16)).map(|c| c.to_vec()).collect();
        let meshlets: Vec<Meshlet> = sets.iter().cloned().map(|ts| meshlet(ts, 5)).collect();
        let positions: Vec<[f64; 3]> = mesh.vertices.iter().map(|v| v.position).collect();
        let mut block = meshlet_block(&meshlets, &positions, 0xE00A).unwrap();
        assert!(meshlets.iter().map(|m| m.references.len()).sum::<usize>() == 93_600);
        block.splice(..0, vec![0; 16]);
        let read = read_meshlets(&R { d: &block, virt: 16 }, 16, positions.len()).unwrap();
        assert_eq!(read.iter().map(|m| m.triangles.clone()).collect::<Vec<_>>(), sets);
    }

    #[test]
    fn what_a_geometry_cannot_hold_is_refused() {
        let d = fixture();
        let mesh = cuboid([0.0; 3], [0.5; 3]);
        let mut many = mesh.clone();
        many.triangles = mesh.triangles.iter().copied().cycle().take(65_536).collect();
        assert_eq!(error(&d, SECOND, &many), "65536 triangles are more than the 65,535 a geometry can hold");
        many.triangles.truncate(65_534);
        assert_eq!(error(&d, SECOND, &many), "65536 triangles are more than the 65,535 a geometry can hold");
        many = mesh.clone();
        many.vertices.resize(65_533, mesh.vertices[0].clone());
        assert_eq!(error(&d, SECOND, &many), "65537 vertices are more than the 65,536 a geometry can hold");
        assert!(limits(65_535, 131_071).is_ok());
        assert_eq!(limits(3, 131_072).unwrap_err().to_string(), "131072 vertex references are more than the 131,071 a geometry can hold");
        many = mesh.clone();
        many.triangles[3][1] = 24;
        assert_eq!(error(&d, SECOND, &many), "triangle 3 names a vertex the mesh does not have");
        many = mesh.clone();
        many.vertices[2].uv[0] = Some([1e39, 0.0]);
        assert_eq!(error(&d, SECOND, &many), "vertex 2 has a texture coordinate too large for a float");
        many = mesh.clone();
        many.vertices[2].position[1] = f64::NAN;
        assert_eq!(error(&d, SECOND, &many), "vertex 2 has a value that is not a number");
        assert_eq!(error(&d, Place { geometry: 2, ..SECOND }, &mesh), "the model has 2 geometries, no geometry 2");
        assert_eq!(error(&d, Place { level: 1, ..SECOND }, &mesh), "the entry has no level 1");
        // meshlet flags of several bones without a stream of them, others, and a declaration another geometry uses
        let mut other = d.clone();
        put(&mut other, VIRT + 0x380 + 2, &0xC002u16.to_le_bytes());
        assert_eq!(error(&other, SECOND, &mesh), "bone numbers of 0 bytes, format 0x0, and weights of 0 bytes, format 0x0, do not go with meshlet flags 0xc002");
        put(&mut other, VIRT + 0x380 + 2, &0x8002u16.to_le_bytes());
        assert_eq!(error(&other, SECOND, &mesh), "meshlet flags 0x8002 are not handled");
        let mut other = d.clone();
        put(&mut other, 0x880 + 0x40, &0x5000_0500u64.to_le_bytes());
        assert_eq!(error(&other, SECOND, &mesh), "the geometry shares its buffers with another one");
    }

    #[test]
    fn no_buffer_lies_across_the_rest() {
        assert_eq!(lay_out(0x1000, [0x100, 0x101]), ([0x1000, 0x1100], 0x1210));
        assert_eq!(lay_out(0x1001, [0x100, 0x100]).0, [0x1010, 0x1110]);
        for old in (0..0x2_0000).step_by(0x7F0) {
            for a in (1..0x3_0000).step_by(0x4_FF1 / 3) {
                for b in (1..0x2_8000).step_by(0x6_FF3 / 5) {
                    let ([x, y], end) = lay_out(old, [a, b]);
                    let rest = end / BLOCK * BLOCK;
                    assert!(x >= old && y >= x + a && end >= y + b && x % 16 == 0 && y % 16 == 0 && end % 16 == 0);
                    assert!((x >= rest || x + a <= rest) && (y >= rest || y + b <= rest));
                    assert!(old == 0 || memory_blocks(end) == memory_blocks(old.next_multiple_of(16)), "0x{old:x} to 0x{end:x}");
                }
            }
        }
    }

    #[test]
    fn a_radius_rounds_up() {
        for x in [1e-6, 0.054, 0.5, 0.99999, 1.0, 1.0001, 3.7, 127.99] {
            let h = half::f16::from_bits(half_up(x)).to_f64();
            assert!(h >= x && h <= x * 1.001 + 6e-8, "{x} -> {h}");
        }
        assert_eq!(half_up(0.0), 0);
    }

    #[test]
    fn a_tangent_says_if_the_set_is_mirrored() {
        let mut mesh = cuboid([-0.25, -0.5, 0.25], [0.5, 0.25, 0.75]);
        mesh.vertices[3].tangent[3] = 1.0;
        let out = write(&fixture(), VIRT, SECOND, &mesh, true).unwrap();
        let r = R { d: &out, virt: VIRT };
        let decl = 0x900;
        let first = (word32(&out, decl + 0x138) >> 10) as usize - mesh.vertices.len();
        let at = r.p(0x880 + 0x18).unwrap() + word32(&out, decl + 4 * 9) as usize;
        for (i, v) in mesh.vertices.iter().enumerate() {
            let w = word32(&out, at + 4 * (first + i));
            assert_eq!(w >> 30, if i == 3 { 3 } else { 0 }, "vertex {i}");
            for k in 0..3 {
                assert!(((w >> (10 * k) & 1023) as f64 / 1023.0 * 2.0 - 1.0 - v.tangent[k]).abs() < 0.002);
            }
        }
        mesh.vertices[3].tangent[3] = 0.0;
        assert!(write(&fixture(), VIRT, SECOND, &mesh, true).is_err());
    }

    /// The entry with a second set of texture coordinates in the declaration at `decl`, the second part's: after the
    /// other streams, all zero.
    pub(crate) fn with_second_set(d: &[u8], decl: usize) -> Vec<u8> {
        let mut d = d.to_vec();
        put(&mut d, decl + 4 * 29, &0xF0u32.to_le_bytes());
        (d[decl + 0xD0 + 29], d[decl + 0x104 + 29]) = (4, 0x26);
        put(&mut d, decl + 0x138, &(4u32 << 10 | 30 << 2 | 1).to_le_bytes());
        put(&mut d, VIRT + 0x200 + 4 * 4, &((0xF0u32 / 2) << 8 | 0x28).to_le_bytes());
        put(&mut d, VIRT + 0x200 + 0xF0, &[0; 16]);
        d
    }

    /// The entry without slot 9 in the declaration at `decl`: no size, no format, and no word for it in the header of
    /// the vertex data, which starts at VIRT + 0x200 for the second part.
    pub(crate) fn without_tangents(d: &[u8], decl: usize) -> Vec<u8> {
        let mut d = d.to_vec();
        (d[decl + 0xD0 + 9], d[decl + 0x104 + 9]) = (0, 0);
        put(&mut d, VIRT + 0x200 + 4 * 11, &[0; 4]);
        d
    }

    #[test]
    fn a_tangent_without_a_stream_goes_into_the_normals_word() {
        let mut mesh = cuboid([-0.25, -0.5, 0.25], [0.5, 0.25, 0.75]);
        mesh.vertices[3].tangent[3] = 1.0;
        let words = |d: &[u8]| {
            let out = write(d, VIRT, SECOND, &mesh, false).unwrap();
            let at = R { d: &out, virt: VIRT }.p(0x880 + 0x18).unwrap() + word32(&out, 0x900 + 4 * 4) as usize;
            (0..mesh.vertices.len()).map(|i| word32(&out, at + 4 * i)).collect::<Vec<_>>()
        };
        let with = words(&fixture());
        assert!(with.iter().all(|w| w >> 20 == 1 << 11));
        let d = without_tangents(&fixture(), 0x900);
        for (i, (w, own)) in words(&d).into_iter().zip(with).enumerate() {
            assert_eq!(w, encode_tangent(own, mesh.vertices[i].tangent), "vertex {i}");
            assert_eq!(w >> 30 & 1, (mesh.vertices[i].tangent[3] < 0.0) as u32, "vertex {i}");
        }
    }

    #[test]
    fn a_large_texture_coordinate_makes_the_set_floats() {
        let d = fixture();
        let mut mesh = cuboid([-0.25, -0.5, 0.25], [0.5, 0.25, 0.75]);
        let narrow = write(&d, VIRT, SECOND, &mesh, true).unwrap();
        mesh.vertices[2].uv[0] = Some([-1077.5, 4.5]);
        mesh.vertices[3].uv[0] = None;
        let wide = write(&d, VIRT, SECOND, &mesh, true).unwrap();
        let of = |d: &[u8]| model::drawables(d, VIRT).unwrap()[0].geometries.swap_remove(1);
        let (a, b) = (of(&narrow), of(&wide));
        assert_eq!((&a.positions, &a.normals, &a.indices), (&b.positions, &b.normals, &b.indices));
        // the old vertices and the one with no coordinate of its own keep a value, as floats
        let (p, q) = (a.uvs.unwrap(), b.uvs.unwrap());
        let own = p.len() - mesh.vertices.len();
        for i in 0..p.len() {
            match i.checked_sub(own).map(|k| mesh.vertices[k].uv[0]) {
                Some(Some(uv)) => assert_eq!(q[i], uv.map(|c| c as f32), "vertex {i}"),
                Some(None) => assert!(q[..own].contains(&q[i])),
                None => assert_eq!(p[i], q[i], "vertex {i}"),
            }
        }
        // the declaration, its bytes a vertex and the header say so
        let decl = 0x900;
        assert_eq!((wide[decl + 0xD0 + 28], wide[decl + 0x104 + 28]), (8, 0x10));
        assert_eq!(word32(&wide, decl + 0x138), word32(&narrow, decl + 0x138) + 16);
        let r = R { d: &wide, virt: VIRT };
        assert_eq!(r.u32(r.p(0x880 + 0x18).unwrap() + 4 * 3).unwrap(), word32(&wide, decl + 4 * 28) / 2 << 8 | 0x42);
        // a geometry that has floats keeps them for small coordinates
        mesh.vertices[2].uv[0] = Some([0.5, 0.25]);
        let again = of(&write(&wide, VIRT, SECOND, &mesh, true).unwrap()).uvs.unwrap();
        assert_eq!((&again[..q.len()], again[q.len() + 2]), (&q[..], [0.5, 0.25]));
    }

    #[test]
    fn a_sized_file_says_both_lengths() {
        let d = fixture();
        assert_eq!(crate::modpack::sized(&to_sized(&d, VIRT)), Some((VIRT as u64, &d[..])));
    }

    /// Puts a mesh in the place of a real entry's geometry. `VICERPF_MESH` is `<decoded .zft>;<virtual bytes>;<level
    /// model geometry>;<mesh>;<out>`. A line of the mesh is `v <bone> <position> <normal> <tangent, 4 numbers> <8
    /// numbers: 4 texture coordinates, - for one left out>` or `t <three vertices>`.
    #[test]
    #[ignore]
    fn a_mesh_replaces_a_real_geometry() {
        let Ok(args) = std::env::var("VICERPF_MESH") else {
            eprintln!("skipped: VICERPF_MESH is not set");
            return;
        };
        let a: Vec<&str> = args.split(';').collect();
        let (d, virt) = (std::fs::read(a[0]).unwrap(), a[1].parse::<usize>().unwrap());
        let place: Vec<usize> = a[2].split(' ').map(|n| n.parse().unwrap()).collect();
        let mut mesh = Mesh::default();
        for line in std::fs::read_to_string(a[3]).unwrap().lines() {
            let w: Vec<&str> = line.split(' ').collect();
            if w[0] == "t" {
                mesh.triangles.push([1, 2, 3].map(|i| w[i].parse().unwrap()));
                continue;
            }
            let n: Vec<Option<f64>> = w[2..].iter().map(|n| n.parse().ok()).collect();
            let three = |i: usize| [0, 1, 2].map(|k| n[i + k].unwrap());
            let uv = [10, 12, 14, 16].map(|i| Some([n[i]?, n[i + 1]?]));
            mesh.vertices.push(Vertex { position: three(0), normal: three(3), tangent: [6, 7, 8, 9].map(|i| n[i].unwrap()), uv, colours: [None; 2], like: None, bone: Some(w[1].to_string()) });
        }
        let out = write(&d, virt, Place { level: place[0], model: place[1], geometry: place[2] }, &mesh, false).unwrap();
        std::fs::write(a[4], &out).unwrap();
        std::fs::write(format!("{}.vres", a[4]), to_sized(&out, virt)).unwrap();
    }

    /// Adds shapes to a real entry. `VICERPF_CAR` is `<decoded .zft>;<virtual bytes>;<list of shapes>;<out>`, and
    /// the program writes `<out>` and, as a sized file, `<out>.vres`. A line of the list is a shape: `<level> <model>
    /// <geometry> <box, -x or +x> <bone> <six numbers: the smallest corner and the largest>`. `-x` and `+x` are one
    /// flat side that faces there.
    #[test]
    #[ignore]
    fn shapes_join_a_real_car() {
        let Ok(args) = std::env::var("VICERPF_CAR") else {
            eprintln!("skipped: VICERPF_CAR is not set");
            return;
        };
        let a: Vec<&str> = args.split(';').collect();
        let (d, virt) = (std::fs::read(a[0]).unwrap(), a[1].parse::<usize>().unwrap());
        let mut lists: BTreeMap<[usize; 3], Vec<Mesh>> = BTreeMap::new();
        for line in std::fs::read_to_string(a[2]).unwrap().lines().filter(|l| !l.trim().is_empty()) {
            let w: Vec<&str> = line.split_whitespace().collect();
            let c = [5, 6, 7, 8, 9, 10].map(|i| w[i].parse::<f64>().unwrap());
            let mut mesh = on(cuboid([c[0], c[1], c[2]], [c[3], c[4], c[5]]), w[4]);
            if w[3] != "box" {
                // the first two sides of a box are the ones to -x and +x
                let first = ["-x", "+x"].iter().position(|s| *s == w[3]).unwrap() * 4;
                assert!(c[0] == c[3]);
                mesh.vertices = mesh.vertices[first..first + 4].to_vec();
                mesh.triangles.truncate(2);
            }
            lists.entry([0, 1, 2].map(|i| w[i].parse().unwrap())).or_default().push(mesh);
        }
        let pointer = |d: &[u8], at: usize| word32(d, at) as usize & 0xFFF_FFFF;
        let drawable = pointer(&d, 0x18);
        let mut out = d.clone();
        for ([level, model, geometry], meshes) in &lists {
            let (mesh, before) = (join(meshes), out.clone());
            out = write(&before, virt, Place { level: *level, model: *model, geometry: *geometry }, &mesh, true).unwrap();
            let model = pointer(&d, pointer(&d, pointer(&d, drawable + 0x50 + 8 * level)) + 8 * model);
            let g = pointer(&d, pointer(&d, model + 8) + 8 * geometry);
            let (decl, mo) = (pointer(&d, pointer(&d, g + 8) + 0x40), pointer(&d, g + 0x40));
            let counts = |d: &[u8]| (word32(d, decl + 0x138) as usize >> 10, word16(d, mo + 0xA) as usize);
            let ((v0, t0), (v1, t1)) = (counts(&before), counts(&out));
            assert_eq!((v1, t1), (v0 + mesh.vertices.len(), t0 + mesh.triangles.len()));
            // the drawable's box holds the new shapes
            for k in 0..3 {
                let (lo, hi) = (float(&out, drawable + 0x30 + 4 * k), float(&out, drawable + 0x40 + 4 * k));
                assert!(mesh.vertices.iter().all(|v| (lo - 1e-3..=hi + 1e-3).contains(&v.position[k])));
            }
            // the reader has the first level's geometries; each new vertex is on its bone there
            if *level == 0 {
                let (old, new) = (&model::drawables(&before, virt).unwrap()[0], &model::drawables(&out, virt).unwrap()[0]);
                assert_eq!(old.geometries.len(), new.geometries.len());
                let other: Vec<_> = old.geometries.iter().zip(&new.geometries).filter(|(a, b)| a.positions != b.positions || a.indices != b.indices || a.joints != b.joints).collect();
                assert_eq!(other.len(), 1);
                let g = other[0].1;
                assert_eq!((g.positions.len(), g.indices.len()), (v1, 3 * t1));
                for (i, v) in mesh.vertices.iter().enumerate() {
                    assert_eq!(new.bones[g.joints[v0 + i][0] as usize].name, *v.bone.as_ref().unwrap());
                    assert!((0..3).all(|k| (g.positions[v0 + i][k] as f64 - v.position[k]).abs() < 1e-3));
                    assert!((0..3).all(|k| (g.normals[v0 + i][k] as f64 - v.normal[k]).abs() < 3e-3));
                }
            }
        }
        std::fs::write(a[3], &out).unwrap();
        std::fs::write(format!("{}.vres", a[3]), to_sized(&out, virt)).unwrap();
        // the old physical block stays, the page map has a slot for every memory block, the root has the sphere twice
        assert_eq!(out[virt..d.len()], d[virt..]);
        let map = pointer(&out, 8);
        assert_eq!((memory_blocks(virt), memory_blocks(out.len() - virt)), (out[map + 8] as usize, out[map + 9] as usize));
        assert_eq!(out[0x80..0x90], out[drawable + 0x20..drawable + 0x30]);
    }
}
