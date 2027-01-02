//! The other direction of `convert` for models: the `.glb` it wrote (`<entry>.glb`), edited, back into the
//! drawable resource it came from (`.zdr`, `.zdd`, `.zft`). The original entry is the template: only the
//! vertex values the file changes are written, and an unedited file gives the entry's own bytes.
//!
//! What goes back, for geometries whose triangles are the ones `convert` wrote (the same vertices and
//! the same triangles, the vertices in the same order or in another one that the triangles show):
//! - positions, quantized again; where a new position leaves the range of the buffer's offsets and scales
//!   (`positions`: +0x60 and +0x70 of the vertex data) those are fitted again, per axis;
//! - normals, in the slot's own format (the octahedral 32-bit form, the three 10-bit fields, floats);
//! - the first set of texture coordinates (16-bit integers, 8192 a texture, or floats);
//! - the bounds: the model's boxes, the drawable's box and sphere, and each meshlet's radius (widened by
//!   what its vertices moved);
//! - the lower levels of detail, which the file doesn't have: they go along with the nearest one (`levels`), and one
//!   that the edit doesn't fit stays as the entry has it.
//!
//! What is refused, with what to do: a changed number of vertices or triangles (the topology), a missing
//! or an added mesh, another material, another skeleton. Bone numbers and weights, tangents and
//! colours are left as the entry has them. Only a tangent in the normal's own word turns
//! with the normal.
//!
//! shortcut: a meshlet's other culling values (its centre and its cone) are not known (docs/FORMAT.md,
//! "Meshlets"), so they stay; a vertex moved far from its meshlet's old sphere may be culled early.

use crate::model::{self, Drawable, R};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// A glTF binary read: its JSON and its first binary chunk.
struct Gltf {
    doc: Value,
    bin: Vec<u8>,
}

/// A primitive of the file, in the game's axes with its node's transform applied.
struct Prim {
    /// What the file says it is: the extras `convert` wrote, else the material's name.
    drawable: Option<usize>,
    geometry: Option<usize>,
    material: Option<String>,
    mesh: String,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    /// `TEXCOORD_1` and on, each empty where the file has none.
    more_uvs: Vec<Vec<[f32; 2]>>,
    indices: Vec<u32>,
}

impl Gltf {
    fn parse(b: &[u8]) -> Result<Gltf> {
        ensure!(b.len() >= 20 && &b[..4] == b"glTF", "not a glTF binary: in Blender, export as glTF Binary (.glb)");
        let (mut doc, mut bin, mut at) = (None, None, 12);
        while at + 8 <= b.len() {
            let n = u32::from_le_bytes(b[at..at + 4].try_into()?) as usize;
            let body = b.get(at + 8..at + 8 + n).context("the glTF file is cut short")?;
            match &b[at + 4..at + 8] {
                b"JSON" if doc.is_none() => doc = Some(serde_json::from_slice(body).context("the glTF JSON does not read")?),
                b"BIN\0" if bin.is_none() => bin = Some(body.to_vec()),
                _ => {}
            }
            at += 8 + n.next_multiple_of(4);
        }
        Ok(Gltf { doc: doc.context("no JSON chunk")?, bin: bin.unwrap_or_default() })
    }

    /// An accessor's values, flat: `components` of each element, ints and normalized ints as numbers.
    fn accessor(&self, i: usize) -> Result<(Vec<f64>, usize)> {
        let a = self.doc["accessors"].get(i).with_context(|| format!("accessor {i} is missing"))?;
        ensure!(a["sparse"].is_null(), "accessor {i} is sparse: export without sparse accessors");
        let comps = match a["type"].as_str().unwrap_or_default() {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            t => bail!("accessor {i} has the type {t}"),
        };
        let (n, ty) = (a["count"].as_u64().unwrap_or(0) as usize, a["componentType"].as_u64().unwrap_or(0));
        let size = match ty {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            t => bail!("accessor {i} has the component type {t}"),
        };
        let norm = a["normalized"].as_bool().unwrap_or(false);
        let v = self.doc["bufferViews"].get(a["bufferView"].as_u64().context("an accessor without a buffer view")? as usize).context("buffer view is missing")?;
        let stride = v["byteStride"].as_u64().map_or(comps * size, |s| s as usize);
        let base = v["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let mut out = Vec::with_capacity(n * comps);
        for e in 0..n {
            for c in 0..comps {
                let at = base + e * stride + c * size;
                let b = self.bin.get(at..at + size).context("accessor past the end of the binary chunk")?;
                out.push(match (ty, norm) {
                    (5126, _) => f32::from_le_bytes(b.try_into()?) as f64,
                    (5125, _) => u32::from_le_bytes(b.try_into()?) as f64,
                    (5123, false) => u16::from_le_bytes(b.try_into()?) as f64,
                    (5123, true) => u16::from_le_bytes(b.try_into()?) as f64 / 65535.0,
                    (5121, false) => b[0] as f64,
                    (5121, true) => b[0] as f64 / 255.0,
                    (5122, false) => i16::from_le_bytes(b.try_into()?) as f64,
                    (5122, true) => (i16::from_le_bytes(b.try_into()?) as f64 / 32767.0).max(-1.0),
                    (_, false) => b[0] as i8 as f64,
                    (_, true) => (b[0] as i8 as f64 / 127.0).max(-1.0),
                });
            }
        }
        Ok((out, comps))
    }

    /// The world matrix of each node that has a mesh, with whether it has a skin (a skinned mesh stays
    /// where its bones put it: its node's matrix does not count).
    fn mesh_nodes(&self) -> Result<Vec<(usize, [f64; 16], bool)>> {
        let nodes = self.doc["nodes"].as_array().context("no nodes")?;
        let scene = self.doc["scene"].as_u64().unwrap_or(0) as usize;
        let roots: Vec<usize> = match self.doc["scenes"].get(scene) {
            Some(s) => s["nodes"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|n| n as usize).collect(),
            None => (0..nodes.len()).collect(),
        };
        let (mut out, mut stack) = (Vec::new(), roots.into_iter().map(|n| (n, IDENTITY, 0)).collect::<Vec<_>>());
        while let Some((n, parent, depth)) = stack.pop() {
            ensure!(depth < 256, "nodes nested more than 256 deep");
            let node = nodes.get(n).with_context(|| format!("node {n} is missing"))?;
            let world = mul(&parent, &local(node));
            if let Some(m) = node["mesh"].as_u64() {
                out.push((m as usize, world, !node["skin"].is_null()));
            }
            stack.extend(node["children"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|c| (c as usize, world, depth + 1)));
        }
        Ok(out)
    }

    /// Every triangle primitive of the scene's meshes.
    fn primitives(&self) -> Result<Vec<Prim>> {
        let meshes = self.doc["meshes"].as_array().context("no meshes")?;
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for (m, world, skinned) in self.mesh_nodes()? {
            let mesh = meshes.get(m).with_context(|| format!("mesh {m} is missing"))?;
            let mname = mesh["name"].as_str().map_or(format!("mesh {m}"), str::to_string);
            ensure!(seen.insert(m), "the mesh {mname} is used by more than one node (a linked duplicate): make each mesh its own, or delete the copy");
            for (pi, p) in mesh["primitives"].as_array().into_iter().flatten().enumerate() {
                let what = format!("{mname}, primitive {pi}");
                ensure!(p["mode"].as_u64().unwrap_or(4) == 4, "{what}: only triangles are taken (its mode is {})", p["mode"]);
                let at = |name: &str| p["attributes"][name].as_u64().map(|a| a as usize);
                let (pos, _) = self.accessor(at("POSITION").with_context(|| format!("{what}: no positions"))?)?;
                let (indices, _) = self.accessor(p["indices"].as_u64().with_context(|| format!("{what}: no triangle indices"))? as usize)?;
                let n = pos.len() / 3;
                ensure!(indices.len() % 3 == 0 && indices.iter().all(|&i| (i as usize) < n), "{what}: its triangles do not fit its vertices");
                let normals = match at("NORMAL") {
                    Some(a) => self.accessor(a)?.0.chunks_exact(3).map(|c| [c[0] as f32, c[1] as f32, c[2] as f32]).collect(),
                    None => Vec::new(),
                };
                let uv_set = |set: usize| -> Result<Vec<[f32; 2]>> {
                    Ok(match at(&format!("TEXCOORD_{set}")) {
                        Some(a) => self.accessor(a)?.0.chunks_exact(2).map(|c| [c[0] as f32, c[1] as f32]).collect(),
                        None => Vec::new(),
                    })
                };
                let uvs = uv_set(0)?;
                let more_uvs = (1..model::UV_SETS).map(uv_set).collect::<Result<_>>()?;
                // the node's matrix on the positions, its inverse transpose on the normals; then glTF's axes
                // (Y up) back to the game's (Z up): the inverse of what `convert` wrote
                let normal_m = inverse_transpose3(&world);
                let ident = skinned || world == IDENTITY;
                let to_game = |v: [f32; 3]| [v[0], -v[2], v[1]];
                let positions = pos
                    .chunks_exact(3)
                    .map(|c| {
                        let v = if ident { [c[0], c[1], c[2]] } else { (0..3).map(|r| world[r] * c[0] + world[4 + r] * c[1] + world[8 + r] * c[2] + world[12 + r]).collect::<Vec<_>>().try_into().unwrap() };
                        to_game([v[0] as f32, v[1] as f32, v[2] as f32])
                    })
                    .collect();
                let normals = normals
                    .into_iter()
                    .map(|v: [f32; 3]| {
                        let v = if ident { v.map(f64::from) } else { (0..3).map(|r| normal_m[r] * v[0] as f64 + normal_m[3 + r] * v[1] as f64 + normal_m[6 + r] * v[2] as f64).collect::<Vec<_>>().try_into().unwrap() };
                        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                        to_game(if l > 0.0 { [(v[0] / l) as f32, (v[1] / l) as f32, (v[2] / l) as f32] } else { [0.0; 3] })
                    })
                    .collect();
                let x = &p["extras"]["vicerpf"];
                let material = p["material"].as_u64().and_then(|m| self.doc["materials"].get(m as usize)).and_then(|m| m["name"].as_str()).map(str::to_string);
                out.push(Prim {
                    drawable: x["drawable"].as_u64().map(|d| d as usize),
                    geometry: x["geometry"].as_u64().map(|d| d as usize),
                    material,
                    mesh: what,
                    positions,
                    normals,
                    uvs,
                    more_uvs,
                    indices: indices.into_iter().map(|i| i as u32).collect(),
                });
            }
        }
        Ok(out)
    }
}

const IDENTITY: [f64; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// `a` after `b`, 4x4 matrices by columns.
fn mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut c = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            c[col * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum();
        }
    }
    c
}

/// A node's own matrix: `matrix`, or translation, rotation (quaternion) and scale.
fn local(n: &Value) -> [f64; 16] {
    let f = |k: &str, d: &[f64]| -> Vec<f64> { n[k].as_array().map_or(d.to_vec(), |a| a.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect()) };
    let m = f("matrix", &[]);
    if let Ok(m) = <[f64; 16]>::try_from(m) {
        return m;
    }
    let (t, q, s) = (f("translation", &[0.0; 3]), f("rotation", &[0.0, 0.0, 0.0, 1.0]), f("scale", &[1.0; 3]));
    if t.len() != 3 || q.len() != 4 || s.len() != 3 {
        return IDENTITY;
    }
    let l = q.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-12);
    let (x, y, z, w) = (q[0] / l, q[1] / l, q[2] / l, q[3] / l);
    [
        (1.0 - 2.0 * (y * y + z * z)) * s[0], (2.0 * (x * y + z * w)) * s[0], (2.0 * (x * z - y * w)) * s[0], 0.0,
        (2.0 * (x * y - z * w)) * s[1], (1.0 - 2.0 * (x * x + z * z)) * s[1], (2.0 * (y * z + x * w)) * s[1], 0.0,
        (2.0 * (x * z + y * w)) * s[2], (2.0 * (y * z - x * w)) * s[2], (1.0 - 2.0 * (x * x + y * y)) * s[2], 0.0,
        t[0], t[1], t[2], 1.0,
    ]
}

/// The inverse transpose of the upper 3x3 of `m`, by columns; the matrix itself when it has no inverse.
fn inverse_transpose3(m: &[f64; 16]) -> [f64; 9] {
    let a = |r: usize, c: usize| m[c * 4 + r];
    let cof = |r: usize, c: usize| {
        let (r1, r2, c1, c2) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
        a(r1, c1) * a(r2, c2) - a(r1, c2) * a(r2, c1)
    };
    let det = a(0, 0) * cof(0, 0) + a(0, 1) * cof(0, 1) + a(0, 2) * cof(0, 2);
    if det.abs() < 1e-18 {
        return [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    }
    // the cofactor matrix over the determinant is the inverse transpose; by columns: [c * 3 + r]
    let mut out = [0.0; 9];
    for c in 0..3 {
        for r in 0..3 {
            out[c * 3 + r] = cof(r, c) / det;
        }
    }
    out
}

/// Which geometry (drawable, geometry) a primitive stands for: the numbers `convert` wrote into it, else
/// the ones its material's name has (Blender keeps those; the numbers it drops), the triangle count telling
/// apart geometries of one shader.
fn identify(p: &Prim, ds: &[Drawable], taken: &BTreeSet<(usize, usize)>) -> Result<(usize, usize)> {
    if let (Some(d), Some(g)) = (p.drawable, p.geometry) {
        return Ok((d, g));
    }
    let name = p.material.as_deref().with_context(|| format!("{}: it has no material, so what it is cannot be told. Export from the file `convert` wrote and keep its materials", p.mesh))?;
    let rest = name.strip_prefix("drawable").and_then(|r| r.split_once("_shader"));
    let (di, shader) = match rest.and_then(|(d, s)| Some((d.parse::<usize>().ok()?, s))) {
        Some(x) => x,
        None => bail!("{}: its material {name} is not one `convert` wrote (drawable<N>_shader<M>), so this is not a mesh of the entry. A material change is not handled: change a texture with its .png in <entry>.ztd, or give the mesh its old material back", p.mesh),
    };
    let (shader, geometry) = match shader.split_once('_') {
        Some((s, g)) => (s.parse::<usize>().ok(), g.parse::<usize>().ok()),
        None => (shader.parse::<usize>().ok(), None),
    };
    // past the entry's own drawables: the wheels of a vehicle, which are other entries
    let Some(d) = ds.get(di) else { return Ok((di, usize::MAX)) };
    if let Some(g) = geometry {
        return Ok((di, g));
    }
    let shader = shader.with_context(|| format!("{}: material {name} is not one `convert` wrote", p.mesh))?;
    let of: Vec<usize> = (0..d.geometries.len()).filter(|&g| d.geometries[g].shader == shader && !d.geometries[g].positions.is_empty() && !taken.contains(&(di, g))).collect();
    match &of[..] {
        [g] => Ok((di, *g)),
        [] => bail!("{}: drawable {di} has no geometry of shader {shader} that is not another mesh's: it is a new mesh, and new geometry is not handled", p.mesh),
        _ => {
            let by_count: Vec<usize> = of.iter().copied().filter(|&g| d.geometries[g].indices.len() == p.indices.len()).collect();
            match &by_count[..] {
                [g] => Ok((di, *g)),
                _ => bail!("{}: drawable {di}'s geometries {of:?} use shader {shader}, and the file does not say which this is: export again, keeping the primitives' extras, or give each geometry its own material", p.mesh),
            }
        }
    }
}

/// For each vertex of the entry, the vertex of the primitive that stands for it: the triangles are the same
/// list in the same order, so what a corner is in one is what it is in the other. The primitive may hold the
/// vertices in another order, and more of them (Blender writes a vertex again where its normal or texture
/// coordinates differ between faces); the copies of one vertex must be at one place. None for a vertex no
/// triangle uses.
fn order(p: &Prim, old: &model::Geometry, what: &str) -> Result<Vec<Option<usize>>> {
    ensure!(
        p.indices.len() == old.indices.len(),
        "{what}: it has {} triangles, and the entry's has {}. Changing the number of triangles is not handled yet: move, sculpt and paint vertices, but do not add or delete faces (in Blender: no loop cuts, no extrude, no deleting faces, no remove doubles)",
        p.indices.len() / 3,
        old.indices.len() / 3
    );
    let (lo, hi) = bounds(&old.positions);
    let tol = 1e-4 * (0..3).map(|k| hi[k] - lo[k]).fold(0.0f32, f32::max) + 1e-6;
    let mut from_old: Vec<Option<usize>> = vec![None; old.positions.len()];
    for (&new, &was) in p.indices.iter().zip(&old.indices) {
        let (new, was) = (new as usize, was as usize);
        match from_old[was] {
            None => from_old[was] = Some(new),
            Some(first) => ensure!(
                p.positions[first].iter().zip(p.positions[new]).all(|(a, b)| (a - b).abs() <= tol),
                "{what}: its triangles are not the entry's (the faces were changed or came out in another order): edit the vertices of the mesh as it was exported, without changing its faces"
            ),
        }
    }
    Ok(from_old)
}

/// The skeleton of the file is the entry's: as many skins, the same bones by name, none moved.
fn check_skeleton(g: &Gltf, ds: &[Drawable]) -> Result<()> {
    let want: Vec<&Drawable> = ds.iter().filter(|d| !d.bones.is_empty()).collect();
    let skins = g.doc["skins"].as_array().map_or(&[][..], |s| &s[..]);
    ensure!(skins.len() >= want.len(), "the file has {} skins and the entry {} skeletons: a different skeleton is not handled; keep the armature `convert` wrote", skins.len(), want.len());
    let nodes = g.doc["nodes"].as_array().context("no nodes")?;
    for (d, skin) in want.iter().zip(skins) {
        let joints: Vec<usize> = skin["joints"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|j| j as usize).collect();
        ensure!(joints.len() == d.bones.len(), "the skeleton has {} bones in the file and {} in the entry: new or deleted bones are not handled; keep the armature `convert` wrote", joints.len(), d.bones.len());
        let by_name: BTreeMap<&str, &Value> = joints.iter().filter_map(|&j| nodes.get(j)).filter_map(|n| Some((n["name"].as_str()?, n))).collect();
        for b in &d.bones {
            let name = if b.name.is_empty() { format!("{:08x}", b.hash) } else { b.name.clone() };
            let n = by_name.get(name.as_str()).with_context(|| format!("the bone {name} is not in the file: renamed or deleted bones are not handled; keep the armature `convert` wrote"))?;
            let get = |k: &str, len: usize| n[k].as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect::<Vec<_>>()).filter(|a| a.len() == len);
            let (t, s) = (get("translation", 3).unwrap_or(vec![0.0; 3]), get("scale", 3).unwrap_or(vec![1.0; 3]));
            let want_t = [b.translation[0], b.translation[2], -b.translation[1]];
            let want_s = [b.scale[0], b.scale[2], b.scale[1]];
            let far = |a: &[f64], b: [f32; 3]| a.iter().zip(b).any(|(a, b)| (a - b as f64).abs() > 1e-3 + 1e-3 * b.abs() as f64);
            ensure!(!far(&t, want_t) && !far(&s, want_s), "the bone {name} was moved or scaled: a different skeleton is not handled; edit the mesh, not the armature");
        }
    }
    Ok(())
}

// ---- values in the vertex data -----------------------------------------------------------------

/// The octahedral map of a unit vector: x and y in -1..1 (the form `model::normals` unfolds).
pub fn oct(n: [f32; 3]) -> [f32; 2] {
    let l = n[0].abs() + n[1].abs() + n[2].abs();
    if l == 0.0 {
        return [0.0, 0.0];
    }
    let (x, y) = (n[0] / l, n[1] / l);
    if n[2] >= 0.0 {
        [x, y]
    } else {
        let s = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
        [(1.0 - y.abs()) * s(x), (1.0 - x.abs()) * s(y)]
    }
}

/// A unit vector from its octahedral map: what `model::normals` does with the fields.
pub fn unoct(p: [f32; 2]) -> [f32; 3] {
    let (x, y) = (p[0], p[1]);
    let z = 1.0 - x.abs() - y.abs();
    let fold = (-z).max(0.0);
    let v = [x - fold.copysign(x), y - fold.copysign(y), z];
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 0.0, 1.0] }
}

/// A field of `bits` bits for a value of -1 to 1 (`v / max * 2 - 1` is the way back).
fn field(v: f32, bits: u32) -> u32 {
    let max = ((1u32 << bits) - 1) as f32;
    ((v.clamp(-1.0, 1.0) + 1.0) / 2.0 * max).round() as u32
}

/// The vertex normal word `w` of the slot's format with the normal `n` in it, the bits that are not the
/// fields kept; None for a format that is not known. Format 0x29, bit 31 set: 10-bit fields at bits 0 and
/// 10; clear: 8-bit fields at bits 0 and 8. Format 0x18: three 10-bit fields.
pub fn encode_normal(ty: u8, w: u32, n: [f32; 3]) -> Option<u32> {
    match ty {
        0x29 => {
            let (bits, keep) = if w >> 31 == 1 { (10, !0xF_FFFFu32) } else { (8, !0xFFFFu32) };
            let p = oct(n);
            Some(w & keep | field(p[0], bits) | field(p[1], bits) << bits)
        }
        0x18 => Some(w & !0x3FFF_FFFF | field(n[0], 10) | field(n[1], 10) << 10 | field(n[2], 10) << 20),
        _ => None,
    }
}

/// The word `w` of format 0x29 (bit 31 set, the normal in it) with the way U runs along the surface in bits 20 to 29, and
/// in bit 30 whether V runs along normal x tangent. The angle goes around the normal the word holds, 1024 steps a turn.
/// `tangent` is a direction, then a side below 0 where V runs along normal x tangent.
pub fn encode_tangent(w: u32, tangent: [f64; 4]) -> u32 {
    let [_, zero, quarter] = frame(w);
    let turn = dot(quarter, tangent).atan2(dot(zero, tangent)) / std::f64::consts::TAU;
    w & !(0x7FF << 20) | ((-turn * 1024.0).round() as i32 as u32 & 0x3FF) << 20 | ((tangent[3] < 0.0) as u32) << 30
}

/// The normal the word `w` of format 0x29 holds (bit 31 set), and the ways of the angle 0 and of a quarter turn around it.
fn frame(w: u32) -> [[f64; 3]; 3] {
    let part = |k: u32| (w >> (10 * k) & 0x3FF) as f32 / 1023.0 * 2.0 - 1.0;
    let [x, y, z] = unoct([part(0), part(1)]).map(f64::from);
    // two ways at right angles to the normal, without a square root (Duff and others, 2017)
    let s = if z >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (s + z);
    let b = x * y * a;
    [[x, y, z], [1.0 + s * x * x * a, s * b, -s * x], [b, s + y * y * a, -y]]
}

/// The first three numbers of `a` and `b`.
fn dot<const N: usize>(a: [f64; 3], b: [f64; N]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The word `w`, which holds a new normal, with the tangent of the word `was` turned the same way as the normal. The
/// angle alone would not do: it counts from a way that itself depends on the normal. A normal that now points to the
/// other side is a surface turned over: U and V keep their ways along it, so V changes its side of normal x tangent.
fn carry_tangent(was: u32, w: u32) -> u32 {
    let [n, zero, quarter] = frame(was);
    let (sin, cos) = ((was >> 20 & 0x3FF) as f64 / -1024.0 * std::f64::consts::TAU).sin_cos();
    let t: [f64; 3] = std::array::from_fn(|k| zero[k] * cos + quarter[k] * sin);
    let new = frame(w)[0];
    let over = dot(n, new) < 0.0;
    let to = if over { new.map(|v| -v) } else { new };
    // the shortest turn from n to `to`, of a way at right angles to n
    let f = dot(t, to) / (1.0 + dot(n, to));
    let [x, y, z] = std::array::from_fn(|k| t[k] - f * (n[k] + to[k]));
    encode_tangent(w, [x, y, z, if (was >> 30 & 1 == 1) != over { -1.0 } else { 1.0 }])
}

/// How the position fields are laid out: the axis (0 x, 1 y, 2 z) each of the three fields holds, from the
/// axis order word at +0x6C of the vertex data.
pub(crate) fn field_axes(mode: u32) -> Result<[usize; 3]> {
    Ok(match mode {
        0 => [2, 1, 0],
        1 => [2, 0, 1],
        2 => [0, 1, 2],
        m => bail!("position axis order {m} is not known"),
    })
}

pub(crate) const FIELD_MAX: [f64; 3] = [16_777_215.0, 16_777_215.0, 65_535.0];

pub(crate) fn fields(q: u64) -> [u64; 3] {
    [(q >> 8) & 0xFF_FFFF, ((q >> 32) & 0xFFFF) << 8 | (q & 0xFF), q >> 48]
}

pub(crate) fn pack(f: [u64; 3]) -> u64 {
    f[0] << 8 | (f[1] >> 8) << 32 | (f[1] & 0xFF) | f[2] << 48
}

/// The field a value takes with offset `o` and scale `s`, and whether it fell outside the field's range.
fn quantize(v: f32, k: usize, o: f32, s: f32) -> (u64, bool) {
    let q = ((v as f64 - o as f64) / s as f64).round();
    (q.clamp(0.0, FIELD_MAX[k]) as u64, q < -0.5 || q > FIELD_MAX[k] + 0.5)
}

fn unquantize(q: u64, o: f32, s: f32) -> f32 {
    q as f32 * s + o
}

/// A position value is the entry's own when it differs by less than the field's half step, or by what another
/// program's float arithmetic adds (3e-6 of the geometry's size: 0.01 mm in a model of 4 m).
fn same(a: f32, b: f32, s: f32, size: f32) -> bool {
    (a - b).abs() <= 0.5 * s.abs() + 3e-6 * size
}

/// Writes `pos` (the entry's `n` first vertices, in the entry's order) into the position stream of the vertex
/// data at `vd`, declaration `decl`, vertex buffer `vb`. Only a vertex that moved is written; offsets and scales
/// are fitted again, per axis, where a new position does not fit. Returns whether anything was written.
fn write_positions(out: &mut [u8], r: &R, vb: usize, vd: usize, decl: usize, old: &[[f32; 3]], pos: &[[f32; 3]]) -> Result<bool> {
    let (size, ty) = (r.d[decl + 0xD0], r.d[decl + 0x104]);
    let (start, n) = (r.u32(decl)? as usize, pos.len());
    let at = vd + start;
    let size3 = {
        let (lo, hi) = bounds(old);
        (0..3).map(|k| hi[k] - lo[k]).fold(0.0f32, f32::max)
    };
    match (size, ty) {
        (12, 6) => {
            let mut any = false;
            for i in (0..n).filter(|&i| pos[i].iter().zip(old[i]).any(|(a, b)| !same(*a, b, 0.0, size3))) {
                for k in 0..3 {
                    out[at + 12 * i + 4 * k..at + 12 * i + 4 * k + 4].copy_from_slice(&pos[i][k].to_le_bytes());
                }
                any = true;
            }
            Ok(any)
        }
        (8, 0x10) => {
            let bytes = r.u32(vb + 8)? as usize * (r.u16(vb + 0xC)? & 0xFFF) as usize;
            let end = (1..52).filter(|&s| r.d[decl + 0xD0 + s] != 0).filter_map(|s| r.u32(decl + 4 * s).ok()).map(|o| o as usize).filter(|&o| o > start).min().unwrap_or(bytes);
            let total = (end.saturating_sub(start)) / 8;
            ensure!(total >= n, "the vertex data holds {total} positions, fewer than the {n} the triangles use");
            let mut o = [r.f32(vd + 0x60)?, r.f32(vd + 0x64)?, r.f32(vd + 0x68)?];
            let mut s = [r.f32(vd + 0x70)?, r.f32(vd + 0x74)?, r.f32(vd + 0x78)?];
            let axes = field_axes(r.u32(vd + 0x6C)?)?;
            let raw: Vec<u64> = (0..total).map(|i| r.u64(at + 8 * i)).collect::<Result<_>>()?;
            // what each stored vertex is, as the reader decodes it (the ones past `n` no triangle uses too)
            let decoded = |i: usize, o: &[f32; 3], s: &[f32; 3]| -> [f32; 3] {
                let f = fields(raw[i]);
                let mut v = [0.0; 3];
                for k in 0..3 {
                    v[axes[k]] = unquantize(f[k], o[k], s[k]);
                }
                v
            };
            let (o0, s0) = (o, s);
            let value = |i: usize, k: usize| if i < n { pos[i][axes[k]] } else { decoded(i, &o0, &s0)[axes[k]] };
            // a field is fitted again when a vertex leaves its range
            let mut refit = [false; 3];
            for k in 0..3 {
                refit[k] = (0..n).any(|i| !same(pos[i][axes[k]], old[i][axes[k]], s[k], size3) && quantize(pos[i][axes[k]], k, o[k], s[k]).1);
            }
            let old_params = (o0, s0);
            for k in (0..3).filter(|&k| refit[k]) {
                let (lo, hi) = (0..total).map(|i| value(i, k)).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
                o[k] = lo;
                s[k] = if hi > lo { ((hi as f64 - lo as f64) / FIELD_MAX[k]) as f32 } else { s[k].max(1e-6) };
            }
            let mut any = refit.iter().any(|&b| b);
            for i in 0..total {
                let mut f = fields(raw[i]);
                let was = f;
                let old_value = if i < n { old[i] } else { decoded(i, &old_params.0, &old_params.1) };
                for k in 0..3 {
                    let a = axes[k];
                    if refit[k] {
                        // from the new value, or for a vertex that did not move from the old decode
                        let v = if i < n && !same(pos[i][a], old_value[a], old_params.1[k], size3) { pos[i][a] } else { old_value[a] };
                        f[k] = quantize(v, k, o[k], s[k]).0;
                    } else if i < n && !same(pos[i][a], old_value[a], s[k], size3) {
                        f[k] = quantize(pos[i][a], k, o[k], s[k]).0;
                    }
                }
                if f != was {
                    out[at + 8 * i..at + 8 * i + 8].copy_from_slice(&pack(f).to_le_bytes());
                    any = true;
                }
            }
            for k in 0..3 {
                out[vd + 0x60 + 4 * k..vd + 0x64 + 4 * k].copy_from_slice(&o[k].to_le_bytes());
                out[vd + 0x70 + 4 * k..vd + 0x74 + 4 * k].copy_from_slice(&s[k].to_le_bytes());
            }
            Ok(any)
        }
        (s, t) => bail!("positions of {s} bytes, format 0x{t:x}, are not handled"),
    }
}

/// Writes the normals `nor` (unit vectors, or zeros for none) of the first vertices into slot 4. A normal within a degree of
/// the entry's is left as it is. Where the normal's word holds the tangent too (no slot 9), that turns with the normal.
fn write_normals(out: &mut [u8], r: &R, vd: usize, decl: usize, old: &[[f32; 3]], nor: &[[f32; 3]]) -> Result<bool> {
    let (size, ty) = (r.d[decl + 0xD0 + 4], r.d[decl + 0x104 + 4]);
    if size == 0 || old.len() != nor.len() {
        return Ok(false);
    }
    let at = vd + r.u32(decl + 16)? as usize;
    let mut any = false;
    for (i, (n, was)) in nor.iter().zip(old).enumerate() {
        // a normal within a degree of the entry's is the entry's (another program's own rounding goes that far)
        let dot: f32 = n.iter().zip(was).map(|(a, b)| a * b).sum();
        if dot > 0.99985 || n.iter().all(|v| *v == 0.0) {
            continue;
        }
        match (size, ty) {
            (4, 0x29 | 0x18) => {
                let was = r.u32(at + 4 * i)?;
                let mut w = encode_normal(ty, was, *n).unwrap();
                if ty == 0x29 && was >> 31 == 1 && r.d[decl + 0xD0 + 9] == 0 {
                    w = carry_tangent(was, w);
                }
                out[at + 4 * i..at + 4 * i + 4].copy_from_slice(&w.to_le_bytes());
            }
            (12, 6) => (0..3).for_each(|k| out[at + 12 * i + 4 * k..at + 12 * i + 4 * k + 4].copy_from_slice(&n[k].to_le_bytes())),
            (s, t) => bail!("normals of {s} bytes, format 0x{t:x}, are not handled"),
        }
        any = true;
    }
    Ok(any)
}

/// True for a float no texture coordinate has: packed bits read as one. Every geometry of the two cars checked has
/// some in set 5 (65 geometries), and none in another set.
fn packed(v: f32) -> bool {
    v != 0.0 && !(1e-20..=1e6).contains(&v.abs())
}

/// Writes the texture coordinates `uv` of the first vertices into UV set `set`, slot 28 and on (16-bit integers at
/// 8192 a texture, or floats). A set of packed bits stays the entry's own: Blender hands a pair with a NaN back as
/// (0, 1), so what comes back is not an edit.
fn write_uvs(out: &mut [u8], r: &R, vd: usize, decl: usize, set: usize, old: &[[f32; 2]], uv: &[[f32; 2]]) -> Result<bool> {
    let s = 28 + set;
    let (size, ty) = (r.d[decl + 0xD0 + s], r.d[decl + 0x104 + s]);
    if old.len() != uv.len() {
        return Ok(false);
    }
    if size == 8 && old.iter().flatten().any(|&v| packed(v)) {
        return Ok(false);
    }
    let at = vd + r.u32(decl + 4 * s)? as usize;
    let mut any = false;
    for (i, (t, was)) in uv.iter().zip(old).enumerate() {
        // a float is let off by its own size, since Blender turns v over (1 - v) on the way in and out
        let tol = |b: f32| if size == 4 { 0.5 / 8192.0 + 1e-6 } else { 1e-6 * b.abs().max(1.0) };
        if t.iter().zip(was).all(|(a, b)| (a - b).abs() <= tol(*b)) {
            continue;
        }
        match (size, ty) {
            (4, 0x26) => {
                for k in 0..2 {
                    let q = (t[k] * 8192.0).round();
                    ensure!((-32768.0..=32767.0).contains(&q), "a texture coordinate of {} is out of range: this form holds -4 to 4", t[k]);
                    out[at + 4 * i + 2 * k..at + 4 * i + 2 * k + 2].copy_from_slice(&(q as i16).to_le_bytes());
                }
            }
            (8, 0x10) => {
                ensure!(t.iter().all(|v| v.is_finite()), "a texture coordinate is not a number");
                (0..2).for_each(|k| out[at + 8 * i + 4 * k..at + 8 * i + 4 * k + 4].copy_from_slice(&t[k].to_le_bytes()));
            }
            (s, t) => bail!("texture coordinates of {s} bytes, format 0x{t:x}, are not handled"),
        }
        any = true;
    }
    Ok(any)
}

/// The meshlets of the geometry at `g`: for each, the offset of its 16-byte record and its vertex references.
fn meshlets(r: &R, g: usize) -> Result<Vec<(usize, Vec<usize>)>> {
    let ml = r.v(r.v(g + 0x40).context("no meshlets")?).context("no meshlet buffer")?;
    let md = r.p(ml + 0x18).context("meshlets not in the physical block")?;
    let md_len = r.u32(ml + 8)? as usize * (r.u16(ml + 0xC)? & 0xFFF) as usize;
    let (cnt, ntri, nref) = (r.u16(md)? as usize, r.u32(md + 4)? as usize, r.u32(md + 8)? as usize);
    let refs = md + 12 + 16 * cnt + 4 * ntri;
    let wide = 12 + 16 * cnt + 4 * ntri + 2 * nref > md_len.max(1) && md_len > 0;
    let (mut starts, mut last) = (Vec::with_capacity(cnt), 0usize);
    for k in 0..cnt {
        let mut v = r.u16(md + 12 + 16 * k + 4)? as usize;
        while v < last {
            v += 1 << 16;
        }
        starts.push(v);
        last = v;
    }
    (0..cnt)
        .map(|k| {
            let end = starts.get(k + 1).copied().unwrap_or(nref);
            ensure!(starts[k] <= end && end <= nref, "meshlet {k} out of range");
            let list = (starts[k]..end).map(|i| Ok(if wide { r.u32(refs + 4 * i)? as usize } else { r.u16(refs + 2 * i)? as usize })).collect::<Result<_>>()?;
            Ok((md + 12 + 16 * k, list))
        })
        .collect()
}

/// The last 8 bytes of a meshlet record that has no culling values (docs/FORMAT.md, "Meshlets").
const UNSET: [u8; 8] = [0xFF, 0xF7, 0x7F, 0x00, 0xFF, 0x07, 0x00, 0x00];

/// A meshlet's radius is the half-float at +2 of its record (checked against the vertices of 4 archives'
/// meshlets: docs/FORMAT.md). Where its vertices moved, it grows by the most any moved, rounded up, so the
/// sphere around the old centre still holds them.
fn widen(out: &mut [u8], r: &R, g: usize, old: &[[f32; 3]], new: &[[f32; 3]]) -> Result<()> {
    for (rec, list) in meshlets(r, g)? {
        // 8 bytes the same in every meshlet of the entries that hold them (with the radius 0.0541): no bounds were made
        if r.d[rec + 8..rec + 16] == UNSET {
            continue;
        }
        let moved = list.iter().filter(|&&i| i < old.len()).map(|&i| (0..3).map(|k| (new[i][k] - old[i][k]).powi(2)).sum::<f32>().sqrt()).fold(0.0f32, f32::max);
        if moved > 1e-6 {
            let radius = half::f16::from_bits(r.u16(rec + 2)?).to_f32();
            let mut h = half::f16::from_f32(radius + moved * 1.001);
            if h.to_f32() < radius + moved {
                h = half::f16::from_bits(h.to_bits() + 1);
            }
            ensure!(h.is_finite(), "a meshlet's radius would pass the half-float range");
            out[rec + 2..rec + 4].copy_from_slice(&h.to_bits().to_le_bytes());
        }
    }
    Ok(())
}

/// The box (minimum and maximum) of positions.
fn bounds(p: &[[f32; 3]]) -> Box3 {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for v in p {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k]);
            hi[k] = hi[k].max(v[k]);
        }
    }
    (lo, hi)
}

fn put_box(out: &mut [u8], at: usize, lo: [f32; 3], hi: [f32; 3], w: [f32; 2]) {
    for (k, v) in lo.iter().chain(&[w[0]]).chain(&hi).chain(&[w[1]]).enumerate() {
        out[at + 4 * k..at + 4 * k + 4].copy_from_slice(&v.to_le_bytes());
    }
}

#[cfg(test)]
pub fn apply(data: &[u8], virt: usize, glb: &[u8]) -> Result<Vec<u8>> {
    apply_noted(data, virt, glb).map(|x| x.0)
}

/// The glb `glb` written into the drawable resource `data` (virtual block `virt` bytes), and a line for each lower level
/// of detail that does not show the edit.
pub fn apply_noted(data: &[u8], virt: usize, glb: &[u8]) -> Result<(Vec<u8>, Vec<String>)> {
    let ds = model::drawables(data, virt)?;
    ensure!(!ds.is_empty(), "the entry has no drawable");
    let places = model::locate(data, virt)?;
    let g = Gltf::parse(glb)?;
    check_skeleton(&g, &ds)?;
    let prims = g.primitives()?;
    let mut claimed: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (k, p) in prims.iter().enumerate() {
        let (di, gi) = identify(p, &ds, &claimed.keys().copied().collect())?;
        if di >= ds.len() {
            continue; // a wheel of a vehicle: another entry's
        }
        let geo = ds[di].geometries.get(gi).with_context(|| format!("{}: drawable {di} has {} geometries, so there is no geometry {gi}: more geometries than the model has is not handled", p.mesh, ds[di].geometries.len()))?;
        ensure!(!geo.positions.is_empty(), "{}: the entry's geometry {gi} of drawable {di} has no vertices", p.mesh);
        if let Some(prev) = claimed.insert((di, gi), k) {
            bail!("{} and {}: two meshes for geometry {gi} of drawable {di}", prims[prev].mesh, p.mesh);
        }
        let want = model::material_name(&ds[di], di, gi);
        ensure!(p.material == want, "{}: its material is {:?} and the entry's is {:?}: a material change is not handled. Change a texture with its .png in <entry>.ztd (convert writes it), or give the mesh its old material back", p.mesh, p.material, want);
    }
    for (di, d) in ds.iter().enumerate() {
        for gi in (0..d.geometries.len()).filter(|&g| !d.geometries[g].positions.is_empty()) {
            ensure!(claimed.contains_key(&(di, gi)), "the file has no mesh for geometry {gi} of drawable {di} (a mesh was deleted?): removing geometry is not handled; put it back, or move its vertices out of sight");
        }
    }
    let r = R { d: data, virt };
    let mut out = data.to_vec();
    let (mut written, mut edited): (BTreeSet<usize>, BTreeMap<usize, BTreeMap<usize, Box3>>) = (BTreeSet::new(), BTreeMap::new());
    for (&(di, gi), &k) in &claimed {
        let (p, geo) = (&prims[k], &ds[di].geometries[gi]);
        let (model_at, g) = places[di].1[gi];
        let vb = r.v(g + 8).context("no vertex buffer")?;
        let (vd, decl) = (r.p(vb + 0x18).context("vertex data not in the physical block")?, r.v(vb + 0x40).context("no vertex declaration")?);
        let from_old = order(p, geo, &p.mesh)?;
        let n = geo.positions.len();
        // the entry's own value stays for a vertex no triangle uses
        let pick = |new: &[[f32; 3]], keep: &[[f32; 3]]| -> Vec<[f32; 3]> { (0..n).map(|i| from_old[i].map_or(keep[i], |j| new[j])).collect() };
        let pos = pick(&p.positions, &geo.positions);
        let nor = if p.normals.len() == p.positions.len() && geo.normals.len() == n { pick(&p.normals, &geo.normals) } else { Vec::new() };
        // one vertex buffer under two geometries would be written twice
        ensure!(written.insert(vd), "{}: its vertex data is shared with another geometry: not handled", p.mesh);
        let moved = write_positions(&mut out, &r, vb, vd, decl, &geo.positions, &pos).with_context(|| p.mesh.clone())?;
        if !nor.is_empty() {
            write_normals(&mut out, &r, vd, decl, &geo.normals, &nor).with_context(|| p.mesh.clone())?;
        }
        // a program numbers the sets it has from 0, so with one gone nothing says which the others are
        let (has, had) = (1 + p.more_uvs.iter().filter(|s| !s.is_empty()).count(), 1 + geo.more_uvs.len());
        ensure!(has == 1 || has >= had, "{}: it has {has} UV sets and the entry has {had}, and the file does not say which is gone: put it back in its place, or keep only the first", p.mesh);
        for (set, new) in std::iter::once(&p.uvs).chain(&p.more_uvs).enumerate().filter(|(_, new)| new.len() == p.positions.len()) {
            let old = if set == 0 { geo.uvs.as_ref() } else { geo.more_uvs.get(set - 1).and_then(Option::as_ref) };
            let Some(old) = old else {
                // `convert` writes a set the entry skips as zeros: only one that was filled in is worth a line
                if new.iter().flatten().any(|&c| c != 0.0) {
                    eprintln!("{}: the entry has no UV set {set} here, so the file's TEXCOORD_{set} is not written", p.mesh);
                }
                continue;
            };
            let uvs: Vec<[f32; 2]> = (0..n).map(|i| from_old[i].map_or(old[i], |j| new[j])).collect();
            write_uvs(&mut out, &r, vd, decl, set, old, &uvs).with_context(|| format!("{}, TEXCOORD_{set}", p.mesh))?;
        }
        if moved {
            // what the entry now holds: the box and the meshlets' radii follow it
            let now = model::positions(&R { d: &out, virt }, vd, decl, n)?;
            widen(&mut out, &r, g, &geo.positions, &now)?;
            let local = places[di].1[..gi].iter().filter(|x| x.0 == model_at).count();
            edited.entry(model_at).or_default().insert(local, bounds(&now));
        }
    }
    let notes = carry_down(&mut out, data, virt, &ds, &places, &mut edited)?;
    update_bounds(&mut out, data, virt, &places, &edited)?;
    Ok((out, notes))
}

/// Takes the lower levels of detail along with the nearest one, so that the edit shows from far away too. A level the
/// file edits itself stays as it says, and so does one that the edit doesn't fit: a line for each of those.
fn carry_down(out: &mut Vec<u8>, data: &[u8], virt: usize, ds: &[Drawable], places: &[(usize, Vec<(usize, usize)>)], edited: &mut BTreeMap<usize, BTreeMap<usize, Box3>>) -> Result<Vec<String>> {
    let (r, mut notes) = (R { d: data, virt }, Vec::new());
    let geometry = |d: &[u8], shader: usize, g: usize| model::geometry(&R { d, virt }, g, shader);
    let users = vertex_users(&r, places)?;
    for (d, (at, geos)) in ds.iter().zip(places) {
        // the third level of the drawable before it, not one of its own
        if places.iter().any(|(p, _)| p + 0x10 == *at) || (1..4).all(|l| r.v(at + 0x50 + 8 * l).is_none()) {
            continue;
        }
        let mut now = Vec::with_capacity(geos.len());
        for (old, &(_, g)) in d.geometries.iter().zip(geos) {
            now.push(model::Geometry { joints: Vec::new(), weights: Vec::new(), ..geometry(out, old.shader, g)? });
        }
        if !d.geometries.iter().zip(&now).any(|(a, b)| differ(a, b)) {
            continue;
        }
        let Some(edit) = crate::levels::Edit::new(&d.geometries, &now) else { continue };
        let near = geos.iter().map(|g| g.1).collect();
        // a file that `fit` made has no bones
        let placed = if d.geometries.iter().all(|g| g.joints.is_empty()) { crate::fitlevels::Placed::find(&d.geometries, &now) } else { None };
        for level in 1..4 {
            let mut some = false;
            if let Err(why) = carry_level(out, data, virt, d, *at, level, &edit, placed.as_ref(), &near, &users, edited, &mut some) {
                notes.push(if some {
                    format!("level of detail {} of the model shows this edit only in the parts it has in common with the nearest level, so it looks wrong from farther away: {why:#}", level + 1)
                } else {
                    format!("level of detail {} of the model stays as the game has it, so it doesn't show this edit from farther away: {why:#}", level + 1)
                });
            }
        }
    }
    Ok(notes)
}

/// The geometries that use each vertex buffer's data, by where that is.
fn vertex_users(r: &R, places: &[(usize, Vec<(usize, usize)>)]) -> Result<BTreeMap<usize, BTreeSet<usize>>> {
    let mut users = BTreeMap::<usize, BTreeSet<usize>>::new();
    for ((at, _), level) in places.iter().flat_map(|p| (0..4).map(move |l| (p, l))) {
        for m in crate::carwrite::model_list(r, *at, level).ok().flatten().unwrap_or_default() {
            for i in 0..r.u16(m + 0x36)? as usize {
                let g = r.v(m + 8).and_then(|ga| r.v(ga + 8 * i));
                if let Some((g, vd)) = g.and_then(|g| Some((g, r.p(r.v(g + 8)? + 0x18)?))) {
                    users.entry(vd).or_default().insert(g);
                }
            }
        }
    }
    Ok(users)
}

/// Whether what a glb can change is different.
fn differ(a: &model::Geometry, b: &model::Geometry) -> bool {
    use crate::levels::same;
    let uvs = |a: &Option<Vec<[f32; 2]>>, b: &Option<Vec<[f32; 2]>>| a.is_some() == b.is_some() && a.iter().zip(b).all(|(a, b)| same(a, b));
    !(same(&a.positions, &b.positions) && same(&a.normals, &b.normals) && uvs(&a.uvs, &b.uvs) && a.more_uvs.len() == b.more_uvs.len() && a.more_uvs.iter().zip(&b.more_uvs).all(|(a, b)| uvs(a, b)))
}

/// A lower level of the drawable at `at`: for each geometry its model, its number in it and where it is, and the geometry
/// with the bones it follows (none where they can't be read).
type Level = (Vec<(usize, usize, usize)>, Vec<model::Geometry>);

fn read_level(r: &R, d: &Drawable, at: usize, level: usize) -> Result<Level> {
    let (mut own, mut geos, mut bones) = (Vec::new(), Vec::new(), d.bones.clone());
    for m in crate::carwrite::model_list(r, at, level)?.into_iter().flatten() {
        let (ga, map) = (r.v(m + 8).context("model without geometries")?, r.v(m + 0x20));
        for i in 0..r.u16(m + 0x36)? as usize {
            let g = r.v(ga + 8 * i).context("geometry pointer")?;
            let mut geo = model::geometry(r, g, map.map_or(Ok(0), |s| r.u16(s + 2 * i))? as usize)?;
            if model::bind(r, m, &mut bones, &mut geo).is_err() {
                (geo.joints, geo.weights) = (Vec::new(), Vec::new());
            }
            own.push((m, i, g));
            geos.push(geo);
        }
    }
    Ok((own, geos))
}

/// Whether the geometry `g` of a lower level has the vertices of one of the nearest level's, `near`.
fn shares(users: &BTreeMap<usize, BTreeSet<usize>>, near: &BTreeSet<usize>, g: usize) -> bool {
    users.values().any(|u| u.contains(&g) && u.iter().any(|g| near.contains(g)))
}

/// Takes one lower level along. Its parts that have the vertices of the nearest level, `near`, show the edit already: they
/// only get their bounds. `some`: whether one of those was changed.
#[allow(clippy::too_many_arguments)]
fn carry_level(out: &mut Vec<u8>, data: &[u8], virt: usize, d: &Drawable, at: usize, level: usize, edit: &crate::levels::Edit, placed: Option<&crate::fitlevels::Placed>, near: &BTreeSet<usize>, users: &BTreeMap<usize, BTreeSet<usize>>, edited: &mut BTreeMap<usize, BTreeMap<usize, Box3>>, some: &mut bool) -> Result<()> {
    let r = R { d: data, virt };
    let (own, old) = read_level(&r, d, at, level)?;
    let (mut given, mut others) = (Vec::with_capacity(own.len()), false);
    for (&(m, i, g), b) in own.iter().zip(&old) {
        let a = model::Geometry { joints: b.joints.clone(), weights: b.weights.clone(), ..model::geometry(&R { d: out, virt }, g, b.shader)? };
        let shared = shares(users, near, g);
        if differ(&a, b) {
            // the third level can be in the file as a drawable of its own: it stays as the file says
            if !shared {
                return Ok(());
            }
            *some = true;
            others |= !near.contains(&g);
            if a.positions != b.positions {
                if !near.contains(&g) {
                    widen(out, &r, g, &b.positions, &a.positions)?;
                }
                edited.entry(m).or_default().insert(i, bounds(&a.positions));
            }
        }
        given.push(shared.then_some(a));
    }
    // a model that `fit` placed is in some of the triangles: others of the same vertices are not the model's
    let placed = placed.filter(|p| p.sure || !others);
    ensure!(placed.is_none() || !others, "it draws the nearest level's vertices as other triangles, and those are not your model's");
    if given.iter().all(Option::is_some) {
        return Ok(());
    }
    let new = crate::fitlevels::carried(edit, &old, &given, placed)?;
    let mut trial = out.clone();
    let mut boxes = Vec::new();
    for (((&(m, i, g), was), now), _) in own.iter().zip(&old).zip(&new).zip(&given).filter(|x| x.1.is_none()) {
        let vb = r.v(g + 8).context("no vertex buffer")?;
        let (vd, decl) = (r.p(vb + 0x18).context("vertex data not in the physical block")?, r.v(vb + 0x40).context("no vertex declaration")?);
        ensure!(users.get(&vd).is_some_and(|u| u.len() == 1), "it shares its vertices with another part");
        let moved = write_positions(&mut trial, &r, vb, vd, decl, &was.positions, &now.positions)?;
        write_normals(&mut trial, &r, vd, decl, &was.normals, &now.normals)?;
        for (set, (a, b)) in std::iter::once((&was.uvs, &now.uvs)).chain(was.more_uvs.iter().zip(&now.more_uvs)).enumerate() {
            if let (Some(a), Some(b)) = (a, b) {
                write_uvs(&mut trial, &r, vd, decl, set, a, b)?;
            }
        }
        if moved {
            let got = model::positions(&R { d: &trial, virt }, vd, decl, was.positions.len())?;
            widen(&mut trial, &r, g, &was.positions, &got)?;
            boxes.push((m, i, bounds(&got)));
        }
    }
    *out = trial;
    for (m, i, b) in boxes {
        edited.entry(m).or_default().insert(i, b);
    }
    Ok(())
}

/// The boxes of the models that were edited (`edited`: per model, the new box of each edited geometry by its place
/// in the model), then the drawables': a model's bounds (+0x18) point to a box for the model and one for each
/// geometry (32 bytes: the minimum and the maximum, each with a fourth float that is the x of its own in the
/// entries seen), a drawable has a sphere at +0x20 (the box's centre and half its diagonal) and its box at +0x30
/// and +0x40.
fn update_bounds(out: &mut [u8], data: &[u8], virt: usize, places: &[(usize, Vec<(usize, usize)>)], edited: &BTreeMap<usize, BTreeMap<usize, Box3>>) -> Result<()> {
    if edited.is_empty() {
        return Ok(());
    }
    let old = R { d: data, virt };
    let mut writes: Vec<(usize, Box3, [f32; 2])> = Vec::new();
    let mut touched: BTreeSet<usize> = BTreeSet::new();
    for (&m, geos) in edited {
        let Some(b) = old.v(m + 0x18) else { continue };
        let count = old.u16(m + 0x36)? as usize;
        // a model of one geometry has the model's box alone; a model of several has one for each geometry after it
        let boxes = if count == 1 { 1 } else { count + 1 };
        ensure!(b + 32 * boxes <= virt, "model bounds past the virtual block");
        let read = |e: usize| -> Result<(Box3, [f32; 2])> {
            let f = |k: usize| old.f32(b + 32 * e + 4 * k);
            Ok((([f(0)?, f(1)?, f(2)?], [f(4)?, f(5)?, f(6)?]), [f(3)?, f(7)?]))
        };
        // the w floats follow the x of their own, as they do in the entries seen
        let with_w = |was: (Box3, [f32; 2]), now: Box3| [if was.1[0] == was.0 .0[0] { now.0[0] } else { was.1[0] }, if was.1[1] == was.0 .1[0] { now.1[0] } else { was.1[1] }];
        let (mut union, mut old_union): (Option<Box3>, Option<Box3>) = (None, None);
        if count == 1 {
            // the model's box is the geometry's
            let bx = *geos.get(&0).context("an edited geometry")?;
            let was = read(0)?;
            writes.push((b, bx, with_w(was, bx)));
            touched.insert(m);
            continue;
        }
        for gi in 0..count {
            let was = read(gi + 1)?;
            old_union = Some(old_union.map_or(was.0, |u| (min3(u.0, was.0 .0), max3(u.1, was.0 .1))));
            let now = match geos.get(&gi) {
                Some(&bx) => {
                    writes.push((b + 32 * (gi + 1), bx, with_w(was, bx)));
                    bx
                }
                None => was.0,
            };
            union = Some(union.map_or(now, |u| (min3(u.0, now.0), max3(u.1, now.1))));
        }
        let was = read(0)?;
        let union = union.context("a model without geometries")?;
        // the model's own box is the union of its geometries' where it was in the entry; else it only grows
        let bx = if old_union == Some(was.0) { union } else { (min3(was.0 .0, union.0), max3(was.0 .1, union.1)) };
        writes.push((b, bx, with_w(was, bx)));
        touched.insert(m);
    }
    for (at, bx, w) in writes {
        put_box(out, at, bx.0, bx.1, w);
    }
    // the drawables with an edited model: the box of all their models (every level of detail), the sphere round it.
    // A drawable's third model list is also taken for the first of a drawable 0x10 bytes on (its +0x50): that one is
    // not a drawable, and its +0x20 to +0x50 are the real one's fields.
    let new = R { d: &*out, virt };
    let all_boxes = |r: &R, o: usize| -> Result<(Option<Box3>, bool)> {
        let (mut all, mut hit): (Option<Box3>, bool) = (None, false);
        for level in 0..4 {
            for m in crate::carwrite::model_list(r, o, level)?.into_iter().flatten() {
                hit |= touched.contains(&m);
                let Some(b) = r.v(m + 0x18) else { continue };
                let bx = ([r.f32(b)?, r.f32(b + 4)?, r.f32(b + 8)?], [r.f32(b + 16)?, r.f32(b + 20)?, r.f32(b + 24)?]);
                all = Some(all.map_or(bx, |u| (min3(u.0, bx.0), max3(u.1, bx.1))));
            }
        }
        Ok((all, hit))
    };
    let mut drawables = Vec::new();
    for (o, _) in places.iter().filter(|(o, _)| !places.iter().any(|(p, _)| p + 0x10 == *o)) {
        let ((all, hit), (was, _)) = (all_boxes(&new, *o)?, all_boxes(&old, *o)?);
        // only a drawable whose box is in its models' space (it holds their boxes: 8,347 of the 10,072 seen; the others, map
        // tiles, give it in the world's) and has one (1 of 10,072 has none, all zeros: that is left so)
        let hold = |bx: Option<Box3>| {
            let r = |k: usize| data[o + 0x30 + 4 * k..o + 0x34 + 4 * k].try_into().map(f32::from_le_bytes).unwrap_or(0.0);
            bx.is_some_and(|(lo, hi)| (0..3).all(|k| r(k) <= lo[k] + 1e-3 && r(4 + k) >= hi[k] - 1e-3))
        };
        if let (true, Some((lo, hi)), true) = (hit, all, hold(was)) {
            drawables.push((*o, lo, hi));
        }
    }
    for (o, lo, hi) in drawables {
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        let radius = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt() / 2.0;
        for (k, v) in [c[0], c[1], c[2], radius].iter().enumerate() {
            out[o + 0x20 + 4 * k..o + 0x24 + 4 * k].copy_from_slice(&v.to_le_bytes());
        }
        for (at, v) in [(0x30, lo), (0x40, hi)] {
            for (k, f) in v.iter().enumerate() {
                out[o + at + 4 * k..o + at + 4 * k + 4].copy_from_slice(&f.to_le_bytes());
            }
        }
    }
    Ok(())
}

/// A box: its minimum and its maximum.
type Box3 = ([f32; 3], [f32; 3]);

fn min3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])]
}

fn max3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])]
}

/// A corner of a triangle of the model `fit` places: position and normal in the game's axes, texture coordinate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

/// The triangles of a model to place with `fit`: a glTF binary (every mesh, its node's transform applied) or a
/// Wavefront OBJ (faces of more than three corners cut into fans; its texture v turned to glTF's). A corner without a
/// normal (an OBJ with no `vn`, a glb with no NORMAL) gets its triangle's face normal.
pub fn model_triangles(b: &[u8]) -> Result<Vec<[Corner; 3]>> {
    let mut tris = read_model(b)?;
    face_normals(&mut tris);
    Ok(tris)
}

/// Gives each corner without a normal the one of its triangle's face.
pub(crate) fn face_normals(tris: &mut [[Corner; 3]]) {
    for t in tris {
        let (a, b, c) = (t[0].pos, t[1].pos, t[2].pos);
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        // a triangle with no area has no face normal: up
        let face = if l > 0.0 { [n[0] / l, n[1] / l, n[2] / l] } else { [0.0, 0.0, 1.0] };
        for corner in t.iter_mut() {
            let m = &corner.normal;
            if m[0] * m[0] + m[1] * m[1] + m[2] * m[2] < 1e-12 {
                corner.normal = face;
            }
        }
    }
}

fn read_model(b: &[u8]) -> Result<Vec<[Corner; 3]>> {
    if b.starts_with(b"glTF") {
        let mut out = Vec::new();
        for p in Gltf::parse(b)?.primitives()? {
            for t in p.indices.chunks_exact(3) {
                let c = |i: u32| {
                    let i = i as usize;
                    Corner { pos: p.positions[i], normal: p.normals.get(i).copied().unwrap_or([0.0; 3]), uv: p.uvs.get(i).copied().unwrap_or([0.0; 2]) }
                };
                out.push([c(t[0]), c(t[1]), c(t[2])]);
            }
        }
        return Ok(out);
    }
    let text = std::str::from_utf8(b).context("neither a glTF binary nor an OBJ text file")?;
    let text = text.trim_start_matches('\u{feff}'); // some Windows programs write this mark first, and the line after it would not be read
    let (mut v, mut vt, mut vn, mut out) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let nums = |w: &mut std::str::SplitWhitespace, n: usize, line: usize| -> Result<Vec<f32>> {
        let x: Vec<f32> = w.take(n).map(str::parse).collect::<std::result::Result<_, _>>().with_context(|| format!("OBJ line {line}: a number does not read"))?;
        ensure!(x.len() == n, "OBJ line {line}: {n} numbers wanted");
        Ok(x)
    };
    for (k, l) in text.lines().enumerate() {
        let mut w = l.split_whitespace();
        match w.next() {
            // OBJ is Y up like glTF: the same turn to the game's Z up as glTF's
            Some("v") => { let x = nums(&mut w, 3, k + 1)?; v.push([x[0], -x[2], x[1]]) }
            Some("vn") => { let x = nums(&mut w, 3, k + 1)?; vn.push([x[0], -x[2], x[1]]) }
            Some("vt") => { let x = nums(&mut w, 2, k + 1)?; vt.push([x[0], 1.0 - x[1]]) }
            Some("f") => {
                let corners = w
                    .map(|c| {
                        let mut f = c.split('/');
                        let mut idx = |len: usize| -> Result<Option<usize>> {
                            match f.next().filter(|s| !s.is_empty()) {
                                None => Ok(None),
                                Some(s) => {
                                    let i: i64 = s.parse().with_context(|| format!("OBJ line {}: {s} is not an index", k + 1))?;
                                    let at = if i < 0 { len as i64 + i } else { i - 1 };
                                    ensure!(at >= 0 && (at as usize) < len, "OBJ line {}: index {i} is out of range", k + 1);
                                    Ok(Some(at as usize))
                                }
                            }
                        };
                        let p = idx(v.len())?.with_context(|| format!("OBJ line {}: a corner without a position", k + 1))?;
                        let (t, n) = (idx(vt.len())?, idx(vn.len())?);
                        Ok(Corner { pos: v[p], normal: n.map_or([0.0; 3], |n| vn[n]), uv: t.map_or([0.0; 2], |t| vt[t]) })
                    })
                    .collect::<Result<Vec<Corner>>>()?;
                ensure!(corners.len() >= 3, "OBJ line {}: a face of fewer than 3 corners", k + 1);
                for i in 1..corners.len() - 1 {
                    out.push([corners[0], corners[i], corners[i + 1]]);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// `convert`'s `.glb` of a donor prop (`donor`) with its vertices moved so that it draws `model` instead, for
/// `apply` to write back: the vertex and triangle counts stay the donor's. Each triangle of the model takes a
/// triangle of the donor's largest mesh that shares no corner with another taken one (its three corners get the
/// model's positions, normals and texture coordinates, in order, so the facing stays); every other vertex of every
/// mesh goes to the centre of the model's box, so the triangles left over are folded away. Returns the file and how
/// many of the donor's triangles were taken, of how many it could give.
///
/// shortcut: a left-over triangle that reaches two placed corners lies between them and the centre, inside a convex
/// model but possibly showing through a hollow in one that is not. The donor's lower levels of detail are not in
/// the file: `apply` puts the model into them (`fitlevels`). A mesh of its own (another vertex count) is the later step.
pub fn fit(donor: &[u8], model: &[[Corner; 3]]) -> Result<(Vec<u8>, usize, usize)> {
    ensure!(!model.is_empty(), "the model has no triangles");
    let mut g = Gltf::parse(donor)?;
    for (_, world, skinned) in g.mesh_nodes()? {
        ensure!(world == IDENTITY && !skinned, "the donor's meshes must be as `convert` wrote them: no node moved or skinned (a prop, not a ped)");
    }
    // the box of the model, its centre where the rest of the donor goes
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for c in model.iter().flatten() {
        (lo, hi) = (min3(lo, c.pos), max3(hi, c.pos));
    }
    let centre = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    // every primitive's accessors: positions, normals, texture coordinates, indices
    let mut prims = Vec::new();
    for mesh in g.doc["meshes"].as_array().context("no meshes")? {
        for p in mesh["primitives"].as_array().into_iter().flatten() {
            let at = |n: &str| p["attributes"][n].as_u64().map(|a| a as usize);
            prims.push((at("POSITION").context("a primitive without positions")?, at("NORMAL"), at("TEXCOORD_0"), p["indices"].as_u64().context("a primitive without indices")? as usize));
        }
    }
    // a vertex accessor shared by two primitives would be written twice, the second pass undoing the first
    let mut seen = BTreeSet::new();
    for &(pos, nor, uv, _) in &prims {
        for a in [Some(pos), nor, uv].into_iter().flatten() {
            ensure!(seen.insert(a), "accessor {a} is used by two primitives: give the donor's .glb from `convert` (each primitive has its own vertices)");
        }
    }
    // in each primitive, the triangles that share no corner, first come first taken
    let mut best: Option<(usize, Vec<[usize; 3]>)> = None;
    for (k, &(_, _, _, ind)) in prims.iter().enumerate() {
        let free = crate::fitlevels::free(g.accessor(ind)?.0.into_iter().map(|i| i as usize));
        if best.as_ref().is_none_or(|b| free.len() > b.1.len()) {
            best = Some((k, free));
        }
    }
    let (chosen, free) = best.context("the donor has no meshes")?;
    ensure!(free.len() >= model.len(), "the model has {} triangles and the donor's largest mesh can give {}: take a donor with more triangles, or a simpler model", model.len(), free.len());
    let to_gltf = |v: [f32; 3]| [v[0], v[2], -v[1]];
    for (k, &(pos, nor, uv, _)) in prims.iter().enumerate() {
        let n = g.accessor(pos)?.0.len() / 3;
        let mut p = vec![to_gltf(centre); n];
        let mut nm = vec![[0.0, 1.0, 0.0]; n];
        let mut t: Vec<[f32; 2]> = match uv {
            Some(a) => g.accessor(a)?.0.chunks_exact(2).map(|c| [c[0] as f32, c[1] as f32]).collect(),
            None => Vec::new(),
        };
        if k == chosen {
            for (tri, slots) in model.iter().zip(&free) {
                for (c, &i) in tri.iter().zip(slots) {
                    p[i] = to_gltf(c.pos);
                    nm[i] = to_gltf(c.normal);
                    if let Some(x) = t.get_mut(i) {
                        *x = c.uv;
                    }
                }
            }
        }
        g.write_f32(pos, p.as_flattened())?;
        if let Some(a) = nor {
            g.write_f32(a, nm.as_flattened())?;
        }
        if let Some(a) = uv {
            g.write_f32(a, t.as_flattened())?;
        }
    }
    Ok((g.to_glb()?, model.len(), free.len()))
}

impl Gltf {
    /// Float values written over an accessor's own (5126, the same count and components).
    fn write_f32(&mut self, i: usize, values: &[f32]) -> Result<()> {
        let (old, comps) = self.accessor(i)?;
        ensure!(old.len() == values.len(), "accessor {i}: {} values for {}", values.len(), old.len());
        let a = &self.doc["accessors"][i];
        ensure!(a["componentType"].as_u64() == Some(5126), "accessor {i} is not floats: export the donor again with `convert`");
        let v = &self.doc["bufferViews"][a["bufferView"].as_u64().context("an accessor without a buffer view")? as usize];
        let stride = v["byteStride"].as_u64().map_or(comps * 4, |s| s as usize);
        let base = v["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        for (e, chunk) in values.chunks_exact(comps).enumerate() {
            for (c, f) in chunk.iter().enumerate() {
                let at = base + e * stride + c * 4;
                self.bin[at..at + 4].copy_from_slice(&f.to_le_bytes());
            }
        }
        // the bounds glTF asks of a position accessor
        if self.doc["accessors"][i]["min"].is_array() && comps == 3 {
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for c in values.chunks_exact(3) {
                (lo, hi) = (min3(lo, [c[0], c[1], c[2]]), max3(hi, [c[0], c[1], c[2]]));
            }
            self.doc["accessors"][i]["min"] = serde_json::json!(lo);
            self.doc["accessors"][i]["max"] = serde_json::json!(hi);
        }
        Ok(())
    }

    /// The file again: its JSON and binary chunks.
    fn to_glb(&self) -> Result<Vec<u8>> {
        let mut js = serde_json::to_vec(&self.doc)?;
        while js.len() % 4 != 0 {
            js.push(b' ');
        }
        let mut bin = self.bin.clone();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let total = 12 + 8 + js.len() + 8 + bin.len();
        Ok([b"glTF".to_vec(), 2u32.to_le_bytes().to_vec(), (total as u32).to_le_bytes().to_vec(), (js.len() as u32).to_le_bytes().to_vec(), b"JSON".to_vec(), js, (bin.len() as u32).to_le_bytes().to_vec(), b"BIN\0".to_vec(), bin].concat())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A float set can hold packed bits, and Blender does not hand all of them back: such a set stays the entry's
    /// own, and one of plain numbers is written.
    #[test]
    fn a_float_uv_set_of_packed_bits_stays() {
        let (set, vd) = (5, 0x140);
        // the bits of a NaN, a tiny number, a huge one and a plain 0.5
        for (word, stays) in [(0x7F87_8040u32, true), (0x0C87_000A, true), (0xE62F_0004, true), (0x3F00_0000, false)] {
            let mut d = vec![0u8; vd];
            (d[0xD0 + 28 + set], d[0x104 + 28 + set]) = (8, 0x10);
            let words = [0x3E80_0000u32, word, 0, 0x3F80_0000];
            words.iter().for_each(|w| d.extend(w.to_le_bytes()));
            let r = R { d: &d, virt: d.len() };
            let old = [[f32::from_bits(words[0]), f32::from_bits(words[1])], [f32::from_bits(words[2]), f32::from_bits(words[3])]];
            let blender = old.map(|[u, v]| [u, 1.0 - (1.0 - v)]);
            let mut out = d.clone();
            assert!(!write_uvs(&mut out, &r, vd, 0, set, &old, &blender).unwrap());
            assert_eq!(out, d);
            let mut uv = blender;
            uv[1][1] = 0.25;
            assert_eq!(write_uvs(&mut out, &r, vd, 0, set, &old, &uv).unwrap(), !stays, "{word:x}");
            assert_eq!(out[..vd + 12], d[..vd + 12]);
            assert_eq!(out[vd + 12..], if stays { 1.0f32 } else { 0.25 }.to_le_bytes());
            uv[1][1] = f32::NAN;
            assert_eq!(write_uvs(&mut out, &r, vd, 0, set, &old, &uv).is_err(), !stays, "{word:x}");
        }
    }

    /// A unit vector goes through the octahedral map and its fields and back to within the step of the
    /// field: 10 bits (bit 31 set) and 8 bits, on the axes, the diagonals and the lower hemisphere.
    #[test]
    fn octahedral_normals_round_trip() {
        let mut seen = 0;
        for (bits, w) in [(10u32, 1u32 << 31), (8, 0)] {
            for a in 0..24 {
                for b in 0..12 {
                    let (t, p) = (a as f32 / 24.0 * std::f32::consts::TAU, (b as f32 + 0.5) / 12.0 * std::f32::consts::PI);
                    let n = [p.sin() * t.cos(), p.sin() * t.sin(), p.cos()];
                    let word = encode_normal(0x29, w | 0x1234_0000 & 0x7FF0_0000 * (bits == 10) as u32, n).unwrap();
                    // the bits above the fields stay, bit 31 stays
                    assert_eq!(word >> 31, w >> 31);
                    let max = ((1u32 << bits) - 1) as f32;
                    let f = |k: u32| (word >> (bits * k) & ((1 << bits) - 1)) as f32 / max * 2.0 - 1.0;
                    let back = unoct([f(0), f(1)]);
                    let err = (0..3).map(|k| (back[k] - n[k]).powi(2)).sum::<f32>().sqrt();
                    assert!(err < 4.0 / max, "{n:?} -> {back:?} ({bits} bits), off by {err}");
                    seen += 1;
                }
            }
        }
        assert_eq!(seen, 576);
        // straight up, straight down and the corner of the fold
        assert_eq!(oct([0.0, 0.0, 1.0]), [0.0, 0.0]);
        assert_eq!(oct([0.0, 0.0, -1.0]), [1.0, 1.0]);
        let t = 1.0f32 / 3.0f32.sqrt();
        assert!(unoct(oct([t, -t, -t])).iter().zip([t, -t, -t]).all(|(a, b)| (a - b).abs() < 1e-6));
        // the three 10-bit form, and the bits above its fields (30 and 31) kept
        let w = encode_normal(0x18, 0xC000_0000, [1.0, 0.0, -1.0]).unwrap();
        assert_eq!((w >> 30, w & 1023, w >> 20 & 1023), (3, 1023, 0));
        assert_eq!(encode_normal(0x1C, 0, [0.0, 0.0, 1.0]), None);
    }

    /// The way back from the angle, by turning around the normal the word holds.
    #[test]
    fn a_tangent_goes_around_the_normal_of_its_word() {
        let word = |n, t: [f64; 4]| encode_tangent(encode_normal(0x29, 0xFFF0_0000, n).unwrap(), t);
        // seen from the tip of the normal the steps run clockwise from x, above and below
        for (n, t, want) in [
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0], 0),
            ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], 768),
            ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0, 1.0], 256),
            ([0.0, 0.0, -1.0], [-3.0, 0.0, 0.0, -1.0], 512 | 1 << 10),
        ] {
            let w = word(n, t);
            assert_eq!((w >> 20, w & 0xF_FFFF), (want | 1 << 11, encode_normal(0x29, 1 << 31, n).unwrap() & 0xF_FFFF), "{n:?} {t:?}");
        }
        // angle 0 on tilted normals, worked out by hand; the second is where the frame's sign has just turned
        for (n, t) in [
            ([0.6, 0.0, 0.8], [0.8, 0.0, -0.6, 1.0]),
            ([0.96, 0.0, -0.28], [0.28, 0.0, 0.96, 1.0]),
            ([0.48, 0.64, 0.6], [0.856, -0.192, -0.48, 1.0]),
            ([0.48, 0.64, -0.6], [0.856, -0.192, 0.48, 1.0]),
        ] {
            let off = (word(n, t) >> 20 & 0x3FF) as i32;
            assert!(!(3..1022).contains(&off), "{n:?}: {off}");
        }
        for (a, b, turn) in (0..12).flat_map(|a| (1..12).flat_map(move |b| (0..8).map(move |t| (a, b, t)))) {
            let (a, b) = (a as f32 / 12.0 * std::f32::consts::TAU, b as f32 / 12.0 * std::f32::consts::PI);
            let n = [b.sin() * a.cos(), b.sin() * a.sin(), b.cos()];
            let step = |t: [f64; 4]| (word(n, t) >> 20 & 0x3FF) as i32;
            // east and north on the ball, both at right angles to n
            let (e, u) = ([-a.sin(), a.cos(), 0.0].map(f64::from), [-b.cos() * a.cos(), -b.cos() * a.sin(), b.sin()].map(f64::from));
            let at = |k: i32| { let (s, c) = (k as f64 / 8.0 * std::f64::consts::TAU).sin_cos(); [e[0] * c + u[0] * s, e[1] * c + u[1] * s, e[2] * c + u[2] * s, 1.0] };
            let off = (step(at(turn + 1)) - step(at(turn)) + 128).rem_euclid(1024);
            assert!(off <= 2 || off >= 1022, "normal {n:?}, turn {turn}: {off}");
        }
    }

    /// A position goes to its field and back to within half a step; fields pack and unpack as the reader's
    /// layout has them (24 bits, 24 bits split around bits 32 to 47, 16 bits).
    #[test]
    fn quantized_positions_round_trip() {
        let (o, s) = (-1.5f32, 3.0 / FIELD_MAX[2] as f32);
        for v in [-1.5f32, -0.123456, 0.0, 0.7, 1.5] {
            let (q, out) = quantize(v, 2, o, s);
            assert!(!out && (unquantize(q, o, s) - v).abs() <= 0.5 * s + 1e-7, "{v} -> {q}");
        }
        assert!(quantize(1.6, 2, o, s).1 && quantize(-1.6, 2, o, s).1);
        assert_eq!(quantize(9.0, 2, o, s).0, 65_535);
        for f in [[0u64, 0, 0], [0xFF_FFFF, 0xFF_FFFF, 0xFFFF], [0x12_3456, 0xAB_CDEF, 0x7654]] {
            assert_eq!(fields(pack(f)), f);
        }
        assert!(same(1.0, 1.0 + 1e-7, 0.0, 1.0) && !same(1.0, 1.001, 0.0, 1.0) && same(1.0, 1.0004, 0.001, 1.0));
    }

    #[test]
    fn matrices_apply_and_a_glb_reads() {
        // a node scaled by 2 and moved 1 along x: rotation about y by a quarter turn after it
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let n = serde_json::json!({ "translation": [1.0, 0.0, 0.0], "scale": [2.0, 2.0, 2.0], "rotation": [0.0, half, 0.0, half] });
        let m = local(&n);
        let p = |v: [f64; 3]| (0..3).map(|r| m[r] * v[0] + m[4 + r] * v[1] + m[8 + r] * v[2] + m[12 + r]).collect::<Vec<_>>();
        let got = p([1.0, 0.0, 0.0]);
        assert!((got[0] - 1.0).abs() < 1e-9 && got[1].abs() < 1e-9 && (got[2] + 2.0).abs() < 1e-9, "{got:?}");
        let im = inverse_transpose3(&local(&serde_json::json!({ "scale": [2.0, 4.0, 1.0] })));
        assert_eq!((im[0], im[4], im[8]), (0.5, 0.25, 1.0));
    }

    fn put(d: &mut [u8], o: usize, b: &[u8]) {
        d[o..o + b.len()].copy_from_slice(b);
    }

    /// A drawable built by hand: one model, one geometry of four vertices and two triangles (one meshlet), positions
    /// of the fields x, y, z (offset -1, scales 0.001, 0.001, 0.0001), 10-bit octahedral normals, 16-bit texture
    /// coordinates, the model's box and the drawable's sphere and box.
    pub(crate) fn fixture() -> (Vec<u8>, usize) {
        const VIRT: usize = 0x440;
        let v = |o: u64| (0x5000_0000 + o).to_le_bytes();
        let p = |o: u64| (0x6000_0000 + o).to_le_bytes();
        let mut d = vec![0u8; VIRT + 0x180];
        put(&mut d, 0x10, &v(0x380)); // drawable: shader group (a shader, no textures), model list
        put(&mut d, 0x390, &v(0x3A0));
        put(&mut d, 0x398, &1u16.to_le_bytes());
        put(&mut d, 0x3A0, &v(0x3B0));
        put(&mut d, 0x50, &v(0x100));
        put(&mut d, 0x100, &v(0x110));
        put(&mut d, 0x108, &1u16.to_le_bytes());
        put(&mut d, 0x110, &v(0x120)); // the model: geometry pointers, their count, its bounds
        put(&mut d, 0x138, &v(0x400));
        put(&mut d, 0x128, &v(0x158));
        put(&mut d, 0x130, &1u16.to_le_bytes());
        put(&mut d, 0x156, &1u16.to_le_bytes());
        put(&mut d, 0x158, &v(0x160)); // the geometry
        put(&mut d, 0x168, &v(0x1C0));
        put(&mut d, 0x1A0, &v(0x210));
        put(&mut d, 0x1D8, &p(0)); // vertex buffer: data, declaration
        put(&mut d, 0x200, &v(0x240));
        put(&mut d, 0x210, &v(0x220)); // meshlets: their buffer
        put(&mut d, 0x228, &12u32.to_le_bytes());
        put(&mut d, 0x22C, &4u16.to_le_bytes());
        put(&mut d, 0x238, &p(0x100));
        put(&mut d, 0x240, &0x80u32.to_le_bytes()); // declaration: positions, normals, UV set 0
        put(&mut d, 0x240 + 4 * 4, &0xA0u32.to_le_bytes());
        put(&mut d, 0x240 + 4 * 28, &0xB0u32.to_le_bytes());
        (d[0x240 + 0xD0], d[0x240 + 0x104]) = (8, 0x10);
        (d[0x240 + 0xD0 + 4], d[0x240 + 0x104 + 4]) = (4, 0x29);
        (d[0x240 + 0xD0 + 28], d[0x240 + 0x104 + 28]) = (4, 0x26);
        let vd = VIRT;
        for k in 0..3 {
            put(&mut d, vd + 0x60 + 4 * k, &(-1.0f32).to_le_bytes());
            put(&mut d, vd + 0x70 + 4 * k, &[0.001f32, 0.001, 0.0001][k].to_le_bytes());
        }
        put(&mut d, vd + 0x6C, &2u32.to_le_bytes());
        let pts = [[0u64, 0, 0], [1000, 0, 0], [1000, 1000, 5000], [0, 1000, 10000]];
        for (i, f) in pts.iter().enumerate() {
            put(&mut d, vd + 0x80 + 8 * i, &pack(*f).to_le_bytes());
            put(&mut d, vd + 0xA0 + 4 * i, &(1u32 << 31 | 511 | 511 << 10 | 0x155 << 20).to_le_bytes());
            put(&mut d, vd + 0xB0 + 4 * i, &(1000i16 * i as i16).to_le_bytes());
            put(&mut d, vd + 0xB2 + 4 * i, &(-2000i16 * i as i16).to_le_bytes());
        }
        let md = VIRT + 0x100;
        put(&mut d, md, &1u16.to_le_bytes());
        put(&mut d, md + 4, &2u32.to_le_bytes());
        put(&mut d, md + 8, &4u32.to_le_bytes());
        put(&mut d, md + 12 + 2, &0x3C00u16.to_le_bytes()); // the meshlet's radius: 1
        put(&mut d, md + 28, &(1u32 << 7 | 2 << 14).to_le_bytes());
        put(&mut d, md + 32, &(2u32 << 7 | 3 << 14).to_le_bytes());
        for i in 0..4u16 {
            put(&mut d, md + 36 + 2 * i as usize, &i.to_le_bytes());
        }
        // the model's box (the minimum and maximum, a fourth float that is the x of its own): one geometry has no box of its own
        put_box(&mut d, 0x400, [-1.0, -1.0, -1.0], [0.0, 0.0, -0.5], [-1.0, 0.0]);
        // the drawable's sphere and box (its own: they differ, as the game's differ a little from its models')
        put(&mut d, 0x20, &[-0.5f32, -0.5, -0.75, 0.9].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
        put_box(&mut d, 0x30, [-1.01, -1.0, -1.0], [0.0, 0.0, -0.5], [0.0, 0.0]);
        (d, VIRT)
    }

    fn glb_of(d: &[u8], virt: usize, edit: impl FnOnce(&mut Vec<Drawable>)) -> Vec<u8> {
        let mut ds = model::drawables(d, virt).unwrap();
        edit(&mut ds);
        model::glb("t", &ds, &mut |_| None).unwrap()
    }

    /// The JSON of a glb changed by `f` and packed again with the same binary chunk.
    fn rewrite(glb: &[u8], f: impl FnOnce(&mut Value)) -> Vec<u8> {
        let n = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let mut doc: Value = serde_json::from_slice(&glb[20..20 + n]).unwrap();
        f(&mut doc);
        let mut js = serde_json::to_vec(&doc).unwrap();
        while js.len() % 4 != 0 {
            js.push(b' ');
        }
        let bin = &glb[20 + n..];
        let mut out = [b"glTF".to_vec(), 2u32.to_le_bytes().to_vec(), ((12 + 8 + js.len() + bin.len()) as u32).to_le_bytes().to_vec(), (js.len() as u32).to_le_bytes().to_vec(), b"JSON".to_vec(), js].concat();
        out.extend_from_slice(bin);
        out
    }

    /// A cube, as an OBJ: 8 corners, 6 four-cornered faces (12 triangles).
    const CUBE_OBJ: &str = "v -1 -1 -1\nv 1 -1 -1\nv 1 1 -1\nv -1 1 -1\nv -1 -1 1\nv 1 -1 1\nv 1 1 1\nv -1 1 1\n\
        vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
        f 1/1 4/2 3/3 2/4\nf 5/1 6/2 7/3 8/4\nf 1/1 2/2 6/3 5/4\nf 2/1 3/2 7/3 6/4\nf 3/1 4/2 8/3 7/4\nf 4/1 1/2 5/3 8/4\n";

    /// A donor whose mesh is `n` separate triangles (no shared corners), as the reader gives it back.
    fn donor_glb(n: usize) -> Vec<u8> {
        let mut pos = Vec::new();
        for k in 0..n {
            let x = k as f32;
            pos.extend_from_slice(&[[x, 0.0, 0.0], [x + 0.5, 0.0, 0.0], [x, 0.5, 0.0]]);
        }
        let idx: Vec<u32> = (0..pos.len() as u32).collect();
        let nor = vec![[0.0f32, 1.0, 0.0]; pos.len()];
        let uv = vec![[0.5f32, 0.5]; pos.len()];
        let mut bin: Vec<u8> = pos.as_flattened().iter().flat_map(|f| f.to_le_bytes()).collect();
        let (pn, nn, un) = (pos.len() * 12, nor.len() * 12, uv.len() * 8);
        bin.extend(nor.as_flattened().iter().flat_map(|f| f.to_le_bytes()));
        bin.extend(uv.as_flattened().iter().flat_map(|f| f.to_le_bytes()));
        bin.extend(idx.iter().flat_map(|i| i.to_le_bytes()));
        let n = pos.len();
        let doc = serde_json::json!({
            "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
            "meshes": [{"name": "d", "primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}, "indices": 3}]}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": pn}, {"buffer": 0, "byteOffset": pn, "byteLength": nn},
                            {"buffer": 0, "byteOffset": pn + nn, "byteLength": un}, {"buffer": 0, "byteOffset": pn + nn + un, "byteLength": n * 4}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": n, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 1]},
                          {"bufferView": 1, "componentType": 5126, "count": n, "type": "VEC3"},
                          {"bufferView": 2, "componentType": 5126, "count": n, "type": "VEC2"},
                          {"bufferView": 3, "componentType": 5125, "count": n, "type": "SCALAR"}]
        });
        Gltf { doc, bin }.to_glb().unwrap()
    }

    #[test]
    fn an_obj_with_a_byte_order_mark_keeps_its_first_corner() {
        let at = |b: &[u8]| -> Vec<[[f32; 3]; 3]> { model_triangles(b).unwrap().iter().map(|t| t.map(|c| c.pos)).collect() };
        let plain = at(CUBE_OBJ.as_bytes());
        assert_eq!(plain.len(), 12);
        assert_eq!(at(format!("\u{feff}{CUBE_OBJ}").as_bytes()), plain);
    }

    /// The cube's 12 triangles land on the donor's first 12, corner for corner; every other vertex sits at the
    /// cube's centre, so every triangle stays inside the cube's box.
    #[test]
    fn a_cube_takes_the_donors_triangles() {
        let cube = model_triangles(CUBE_OBJ.as_bytes()).unwrap();
        assert_eq!(cube.len(), 12);
        let (glb, used, could) = fit(&donor_glb(40), &cube).unwrap();
        assert_eq!((used, could), (12, 40));
        let p = &Gltf::parse(&glb).unwrap().primitives().unwrap()[0];
        assert_eq!(p.positions.len(), 120);
        for (k, tri) in cube.iter().enumerate() {
            for (c, corner) in tri.iter().enumerate() {
                let i = p.indices[k * 3 + c] as usize;
                assert_eq!(p.positions[i], corner.pos, "triangle {k} corner {c}");
                assert_eq!(p.uvs[i], corner.uv);
            }
        }
        for v in &p.positions[36..] {
            assert_eq!(*v, [0.0, 0.0, 0.0]);
        }
        assert!(p.positions.iter().flatten().all(|c| c.abs() <= 1.0));
        // the OBJ has no vn: each placed corner has its face's unit normal, pointing out of the cube
        for (k, tri) in cube.iter().enumerate() {
            for c in 0..3 {
                let n = p.normals[p.indices[k * 3 + c] as usize];
                assert!(((n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() - 1.0).abs() < 1e-5, "triangle {k}: normal {n:?}");
                let out = tri[c].pos;
                assert!(n[0] * out[0] + n[1] * out[1] + n[2] * out[2] > 0.0, "triangle {k}: normal {n:?} points into the cube");
            }
        }
    }

    /// A donor whose primitives share one position accessor is refused.
    #[test]
    fn a_shared_accessor_is_refused() {
        let cube = model_triangles(CUBE_OBJ.as_bytes()).unwrap();
        let mut g = Gltf::parse(&donor_glb(40)).unwrap();
        let p = g.doc["meshes"][0]["primitives"][0].clone();
        g.doc["meshes"][0]["primitives"].as_array_mut().unwrap().push(p);
        let e = fit(&g.to_glb().unwrap(), &cube).unwrap_err().to_string();
        assert!(e.contains("used by two primitives"), "{e}");
    }

    /// A donor with fewer free triangles than the model is refused, with both counts.
    #[test]
    fn a_donor_too_small_is_refused() {
        let cube = model_triangles(CUBE_OBJ.as_bytes()).unwrap();
        let e = fit(&donor_glb(5), &cube).unwrap_err().to_string();
        assert!(e.contains("12 triangles") && e.contains("can give 5"), "{e}");
    }

    #[test]
    fn an_unedited_glb_gives_the_entrys_bytes() {
        let (d, virt) = fixture();
        assert_eq!(apply(&d, virt, &glb_of(&d, virt, |_| {})).unwrap(), d);
    }

    /// Moved vertices, normals and texture coordinates are written and read back by the reader; the box of the model,
    /// of the geometry and of the drawable, and the meshlet's radius follow; what did not change stays as it was.
    #[test]
    fn edited_values_read_back() {
        let (d, virt) = fixture();
        let old = model::drawables(&d, virt).unwrap();
        // x2 about the origin: the offsets and scales are fitted again; vertex 3's normal and vertex 1's UV change
        let glb = glb_of(&d, virt, |ds| {
            let g = &mut ds[0].geometries[0];
            g.positions.iter_mut().for_each(|p| p.iter_mut().for_each(|c| *c *= 2.0));
            g.normals[3] = [1.0, 0.0, 0.0];
            g.uvs.as_mut().unwrap()[1] = [0.25, 0.75];
        });
        let out = apply(&d, virt, &glb).unwrap();
        assert_eq!(out.len(), d.len());
        let new = model::drawables(&out, virt).unwrap();
        let (g, was) = (&new[0].geometries[0], &old[0].geometries[0]);
        for (a, b) in g.positions.iter().zip(&was.positions) {
            // the step of the 16-bit field is what is left of the range: 3 * 2 / 65535 at most
            assert!((0..3).all(|k| (a[k] - 2.0 * b[k]).abs() < 1e-4), "{a:?} is not twice {b:?}");
        }
        assert_eq!(g.indices, was.indices);
        assert!((g.normals[3][0] - 1.0).abs() < 0.01 && g.normals[3][1].abs() < 0.01);
        assert_eq!(g.normals[..3], was.normals[..3]); // unchanged ones are written back as they were
        assert_eq!(g.uvs.as_ref().unwrap()[1], [0.25, 0.75]);
        assert_eq!(g.uvs.as_ref().unwrap()[0], was.uvs.as_ref().unwrap()[0]);
        // the boxes: the geometry's, the model's, the drawable's
        let r = R { d: &out, virt };
        let f = |o: usize| (0..3).map(|k| r.f32(o + 4 * k).unwrap()).collect::<Vec<_>>();
        let b = bounds(&g.positions);
        assert!((0..3).all(|k| (f(0x400)[k] - b.0[k]).abs() < 1e-6 && (f(0x410)[k] - b.1[k]).abs() < 1e-6), "box: {:?}", f(0x400));
        assert_eq!(r.f32(0x40C).unwrap(), b.0[0]); // its w follows the x
        assert_eq!(f(0x30), f(0x400)); // the drawable's box is the model's
        assert_eq!(f(0x40), f(0x410));
        let c = (0..3).map(|k| (b.0[k] + b.1[k]) / 2.0).collect::<Vec<_>>();
        assert!(f(0x20).iter().zip(&c).all(|(a, b)| (a - b).abs() < 1e-6));
        let radius = r.f32(0x2C).unwrap();
        assert!((radius - ((0..3).map(|k| (b.1[k] - b.0[k]).powi(2)).sum::<f32>()).sqrt() / 2.0).abs() < 1e-5);
        // a meshlet's radius grew by what its vertices moved (the farthest moved by |p|), and no more than a step above
        let md = virt + 0x100 + 12 + 2;
        let moved = was.positions.iter().map(|p| p.iter().map(|c| c * c).sum::<f32>().sqrt()).fold(0.0, f32::max);
        let got = half::f16::from_bits(u16::from_le_bytes(out[md..md + 2].try_into().unwrap())).to_f32();
        assert!(got >= 1.0 + moved - 1e-3 && got < 1.0 + moved + 0.01, "{got} for {moved}");
        // nothing else changed: the bytes outside the vertex data, the meshlet radius and the bounds
        let diff: Vec<usize> = (0..d.len()).filter(|&i| d[i] != out[i]).collect();
        assert!(diff.iter().all(|&i| (0x20..0x50).contains(&i) || (0x400..0x440).contains(&i) || (virt..virt + 0x100).contains(&i) || (md..md + 2).contains(&i)), "{diff:x?}");
    }

    /// `fixture` with a second level of detail: the same mesh again, with vertices and boxes of its own.
    fn two_levels() -> (Vec<u8>, usize) {
        const MORE: usize = 0x1C0;
        let (one, virt) = fixture();
        let mut d = one[..virt].to_vec();
        d.extend_from_slice(&[0; MORE]);
        d.extend_from_slice(&one[virt..]);
        d.extend_from_slice(&one[virt..]);
        // the model list to the end of the meshlets' buffer: 0x100 to 0x240, now at 0x440 too; the box at 0x5A0
        let (by, phys) = (virt - 0x100, (one.len() - virt) as u64);
        let part = one[0x100..0x240].to_vec();
        put(&mut d, virt, &part);
        let box_ = one[0x400..0x440].to_vec();
        put(&mut d, 0x5A0, &box_);
        let v = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        for o in [0x100, 0x110, 0x128, 0x158, 0x168, 0x1A0, 0x210] {
            let to = u64::from_le_bytes(one[o..o + 8].try_into().unwrap()) as usize - 0x5000_0000;
            put(&mut d, o + by, &v(to + by));
        }
        put(&mut d, 0x138 + by, &v(0x5A0));
        put(&mut d, 0x1D8 + by, &(0x6000_0000 + phys).to_le_bytes());
        put(&mut d, 0x238 + by, &(0x6000_0000 + phys + 0x100).to_le_bytes());
        put(&mut d, 0x58, &v(virt));
        (d, virt + MORE)
    }

    /// An edit of the nearest level goes into the second one too, with its box; an unedited file changes neither.
    #[test]
    fn a_lower_level_goes_along() {
        let (d, virt) = two_levels();
        assert_eq!(apply(&d, virt, &glb_of(&d, virt, |_| {})).unwrap(), d);
        let glb = glb_of(&d, virt, |ds| {
            let g = &mut ds[0].geometries[0];
            g.positions.iter_mut().for_each(|p| p[2] = p[2] * 3.0 + 1.0);
            g.uvs.as_mut().unwrap().iter_mut().for_each(|uv| uv[0] += 0.25);
        });
        let out = apply(&d, virt, &glb).unwrap();
        let level = |l: usize| {
            let r = R { d: &out, virt };
            let m = crate::carwrite::model_list(&r, 0, l).unwrap().unwrap()[0];
            (model::geometry(&r, r.v(r.v(m + 8).unwrap()).unwrap(), 0).unwrap(), (0..8).map(|k| r.f32(r.v(m + 0x18).unwrap() + 4 * k).unwrap()).collect::<Vec<_>>())
        };
        let (near, far) = (level(0), level(1));
        assert_ne!(near.0.positions, model::drawables(&d, virt).unwrap()[0].geometries[0].positions);
        for (a, b) in near.0.positions.iter().zip(&far.0.positions) {
            assert!((0..3).all(|k| (a[k] - b[k]).abs() < 1e-3), "{a:?} {b:?}");
        }
        for (a, b) in near.0.uvs.unwrap().iter().zip(&far.0.uvs.unwrap()) {
            assert!((0..2).all(|k| (a[k] - b[k]).abs() < 1e-3), "{a:?} {b:?}");
        }
        assert!(near.1.iter().zip(&far.1).all(|(a, b)| (a - b).abs() < 1e-3), "{:?} {:?}", near.1, far.1);
    }

    /// `two_levels` with two parts in the second level: one draws the nearest level's vertices, with meshlets of its own,
    /// and one has vertices of its own. A third one that draws the second one's vertices is there, and the model leaves it out.
    fn shared_level() -> (Vec<u8>, usize) {
        const MORE: usize = 0x260;
        let (two, virt) = two_levels();
        let mut d = two[..virt].to_vec();
        d.extend_from_slice(&[0; MORE]);
        d.extend_from_slice(&two[virt..]);
        d.extend_from_slice(&two[virt + 0x180..]);
        let v = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        let p = |o: u64| (0x6000_0000 + o).to_le_bytes();
        // the second level's geometry to its meshlets' buffer, 0x4A0 to 0x580, now at 0x600 and 0x780 too
        for by in [0x160, 0x2E0] {
            put(&mut d, 0x4A0 + by, &two[0x4A0..0x580]);
            for o in [0x4A8, 0x4E0, 0x550] {
                let to = u64::from_le_bytes(two[o..o + 8].try_into().unwrap()) as usize - 0x5000_0000;
                put(&mut d, o + by, &v(to + by));
            }
            put(&mut d, 0x518 + by, &p(0x300));
            put(&mut d, 0x578 + by, &p(0x400));
        }
        put(&mut d, 0x518, &p(0)); // the first part's vertices are the nearest level's
        // the model: its two geometries (and the third) and the boxes, its own and one for each
        put(&mut d, 0x6E0, &v(0x4A0));
        put(&mut d, 0x6E8, &v(0x600));
        put(&mut d, 0x6F0, &v(0x780));
        put(&mut d, 0x468, &v(0x6E0));
        put(&mut d, 0x470, &2u16.to_le_bytes());
        put(&mut d, 0x496, &2u16.to_le_bytes());
        put(&mut d, 0x478, &v(0x700));
        for k in 0..4 {
            put(&mut d, 0x700 + 0x20 * k, &two[0x5A0..0x5C0]);
        }
        (d, virt + MORE)
    }

    /// A part of a lower level that draws the nearest level's vertices shows the edit with them: it gets its boxes, and the
    /// part beside it its vertices. Where that part can't follow, a line says that the level shows half of the edit.
    #[test]
    fn a_lower_level_that_shares_vertices_goes_along() {
        let (d, virt) = shared_level();
        let low = |d: &[u8]| read_level(&R { d, virt }, &model::drawables(d, virt).unwrap()[0], 0, 1).unwrap().1;
        let boxes = |d: &[u8]| (0..3).map(|k| (0..8).map(|i| R { d, virt }.f32(0x700 + 0x20 * k + 4 * i).unwrap()).collect::<Vec<_>>()).collect::<Vec<_>>();
        let radius = |d: &[u8], part: usize| half::f16::from_bits(u16::from_le_bytes(d[virt + 0x180 * part + 0x10E..][..2].try_into().unwrap())).to_f32();
        assert_eq!(low(&d).len(), 2);
        assert_eq!(apply(&d, virt, &glb_of(&d, virt, |_| {})).unwrap(), d);
        let is = |b: &[f32], g: &model::Geometry| {
            let (lo, hi) = bounds(&g.positions);
            (0..3).all(|k| (b[k] - lo[k]).abs() < 1e-3 && (b[4 + k] - hi[k]).abs() < 1e-3)
        };

        let glb = glb_of(&d, virt, |ds| ds[0].geometries[0].positions.iter_mut().for_each(|p| p[2] = p[2] * 3.0 + 1.0));
        let (out, notes) = apply_noted(&d, virt, &glb).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        for (was, now) in low(&d).iter().zip(&low(&out)) {
            for (a, b) in was.positions.iter().zip(&now.positions) {
                assert!((a[2] * 3.0 + 1.0 - b[2]).abs() < 1e-3, "{a:?} {b:?}");
            }
            assert!(boxes(&out).iter().all(|b| is(b, now)), "{:?}", boxes(&out));
        }
        // the nearest level's meshlets, the sharing part's and the other's grew once each, by the same
        assert!(radius(&out, 0) > radius(&d, 0));
        assert_eq!([radius(&out, 1), radius(&out, 2)], [radius(&out, 0); 2]);

        // with the third part, the second one's vertices aren't its own any more
        let mut d = d;
        put(&mut d, 0x470, &3u16.to_le_bytes());
        put(&mut d, 0x496, &3u16.to_le_bytes());
        let (out, notes) = apply_noted(&d, virt, &glb).unwrap();
        assert!(notes.len() == 1 && notes[0].contains("only in the parts it has in common") && notes[0].ends_with("it shares its vertices with another part"), "{notes:?}");
        assert_eq!(out[virt + 0x300..], d[virt + 0x300..]);
        let (was, now) = (boxes(&d), boxes(&out));
        assert!(is(&now[1], &low(&out)[0]) && !is(&was[1], &low(&out)[0]) && now[2] == was[2], "{now:?}");
    }

    /// A UV set of packed bits that read as NaN, as the game's buses have it, doesn't hold a lower level back, and its own
    /// bits stay.
    #[test]
    fn a_lower_level_with_packed_bits_goes_along() {
        let (mut d, virt) = two_levels();
        put(&mut d, 0x240 + 4 * 33, &0xD0u32.to_le_bytes());
        (d[0x240 + 0xD0 + 33], d[0x240 + 0x104 + 33]) = (8, 0x10);
        let far = virt + (d.len() - virt) / 2;
        for i in 0..8 {
            for block in [virt, far] {
                put(&mut d, block + 0xD0 + 4 * i, &(0xFFC0_0000u32 + i as u32).to_le_bytes());
            }
        }
        let low = |d: &[u8]| read_level(&R { d, virt }, &model::drawables(d, virt).unwrap()[0], 0, 1).unwrap().1.remove(0);
        assert!(low(&d).more_uvs[4].as_ref().unwrap()[3][1].is_nan());
        let glb = glb_of(&d, virt, |ds| ds[0].geometries[0].positions.iter_mut().for_each(|p| p[2] = p[2] * 3.0 + 1.0));
        let (out, notes) = apply_noted(&d, virt, &glb).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        for (a, b) in low(&d).positions.iter().zip(&low(&out).positions) {
            assert!((a[2] * 3.0 + 1.0 - b[2]).abs() < 1e-3, "{a:?} {b:?}");
        }
        assert_eq!(out[far + 0xD0..far + 0xF0], d[far + 0xD0..far + 0xF0]);
    }

    /// The other UV sets go back into their own streams: one changed point changes its own bytes and no others, a set
    /// the entry skips stays out, and a file without the sets keeps the entry's.
    #[test]
    fn the_other_uv_sets_are_written_back() {
        let (mut d, virt) = fixture();
        // set 1 as 16-bit integers and set 5 as floats, sets 2 to 4 skipped, as in a car's body
        for (slot, at, form) in [(29, 0xC0u32, (4, 0x26)), (33, 0xD0, (8, 0x10))] {
            put(&mut d, 0x240 + 4 * slot, &at.to_le_bytes());
            (d[0x240 + 0xD0 + slot], d[0x240 + 0x104 + slot]) = form;
        }
        for i in 0..4 {
            put(&mut d, virt + 0xC0 + 4 * i, &(4096i16 * i as i16).to_le_bytes());
            put(&mut d, virt + 0xD0 + 8 * i, &(i as f32 * 7.5).to_le_bytes());
        }
        let changed = |glb: &[u8]| {
            let out = apply(&d, virt, glb).unwrap();
            assert_eq!(out.len(), d.len());
            ((0..d.len()).filter(|&i| d[i] != out[i]).collect::<Vec<_>>(), out)
        };
        assert!(changed(&glb_of(&d, virt, |_| {})).0.is_empty());
        // one point of set 1
        let (diff, out) = changed(&glb_of(&d, virt, |ds| ds[0].geometries[0].more_uvs[0].as_mut().unwrap()[2] = [0.25, -0.75]));
        assert!(!diff.is_empty() && diff.iter().all(|i| (virt + 0xC8..virt + 0xCC).contains(i)), "{diff:x?}");
        let g = &model::drawables(&out, virt).unwrap()[0].geometries[0];
        assert_eq!(g.more_uvs[0].as_ref().unwrap()[..], [[0.0, 0.0], [0.5, 0.0], [0.25, -0.75], [1.5, 0.0]]);
        // one point of set 5
        let (diff, out) = changed(&glb_of(&d, virt, |ds| ds[0].geometries[0].more_uvs[4].as_mut().unwrap()[1] = [100.5, 2.0]));
        assert!(!diff.is_empty() && diff.iter().all(|i| (virt + 0xD8..virt + 0xE0).contains(i)), "{diff:x?}");
        assert_eq!(model::drawables(&out, virt).unwrap()[0].geometries[0].more_uvs[4].as_ref().unwrap()[1], [100.5, 2.0]);
        // a set the entry skips, filled in: not written
        assert!(changed(&glb_of(&d, virt, |ds| ds[0].geometries[0].more_uvs[1] = Some(vec![[0.5, 0.5]; 4]))).0.is_empty());
        // the sets gone from the file
        let bare = rewrite(&glb_of(&d, virt, |_| {}), |doc| {
            let a = doc["meshes"][0]["primitives"][0]["attributes"].as_object_mut().unwrap();
            assert!((1..6).all(|s| a.remove(&format!("TEXCOORD_{s}")).is_some()) && a.contains_key("TEXCOORD_0"));
        });
        assert!(changed(&bare).0.is_empty());
        // one set gone and the ones after it moved up, as Blender writes it: refused
        let short = rewrite(&glb_of(&d, virt, |_| {}), |doc| {
            let a = doc["meshes"][0]["primitives"][0]["attributes"].as_object_mut().unwrap();
            for s in 1..5 {
                let next = a[&format!("TEXCOORD_{}", s + 1)].clone();
                a.insert(format!("TEXCOORD_{s}"), next);
            }
            a.remove("TEXCOORD_5");
        });
        let e = format!("{:#}", apply(&d, virt, &short).unwrap_err());
        assert!(e.contains("it has 5 UV sets and the entry has 6"), "{e}");
        // out of the 16-bit form's range: refused, with the set's name
        let e = format!("{:#}", apply(&d, virt, &glb_of(&d, virt, |ds| ds[0].geometries[0].more_uvs[0].as_mut().unwrap()[0] = [5.0, 0.0])).unwrap_err());
        assert!(e.contains("TEXCOORD_1") && e.contains("-4 to 4"), "{e}");
    }

    /// Where a declaration has no tangent stream, the tangent in the normal's word turns with an edited normal.
    #[test]
    fn a_tangent_turns_with_its_normal() {
        let up = encode_normal(0x29, 1 << 31, [0.0, 0.0, 1.0]).unwrap();
        let near = |w: u32, t: [f64; 4]| {
            let [_, zero, quarter] = frame(w);
            let (sin, cos) = ((w >> 20 & 0x3FF) as f64 / -1024.0 * std::f64::consts::TAU).sin_cos();
            let got = std::array::from_fn(|k| zero[k] * cos + quarter[k] * sin);
            assert!(dot(got, t) > 0.9999 && (w >> 30 & 1 == 1) == (t[3] < 0.0), "{w:08x}: {got:?} for {t:?}");
        };
        let s = 0.5f64.sqrt();
        // U along x and along y on a surface that looks up, and the same after it is tipped over x or turned over
        for (t, n, want) in [
            ([1.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 1.0]),
            ([1.0, 0.0, 0.0, -1.0], [s, 0.0, s], [s, 0.0, -s, -1.0]),
            ([0.0, 1.0, 0.0, -1.0], [s, 0.0, s], [0.0, 1.0, 0.0, -1.0]),
            ([0.0, 1.0, 0.0, 1.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0, -1.0]),
            ([1.0, 0.0, 0.0, -1.0], [s, 0.0, -s], [s, 0.0, s, 1.0]),
        ] {
            let (d, virt) = fixture();
            let mut d = d;
            let was = encode_tangent(up, t);
            near(was, t);
            put(&mut d, virt + 0xA0 + 4 * 2, &was.to_le_bytes());
            let glb = glb_of(&d, virt, |ds| ds[0].geometries[0].normals[2] = n.map(|v| v as f32));
            let word = |d: &[u8]| R { d, virt }.u32(virt + 0xA0 + 4 * 2).unwrap();
            near(word(&apply(&d, virt, &glb).unwrap()), want);
            // with a tangent stream the bits are not the tangent, and stay
            d[0x240 + 0xD0 + 9] = 4;
            assert_eq!(word(&apply(&d, virt, &glb).unwrap()) >> 20, was >> 20);
        }
        // tipped a little at a time, all the way round: one step moves the tangent by one step
        let mut w = encode_tangent(up, [0.0, 1.0, 0.0, 1.0]);
        for k in 1..=64 {
            let (sin, cos) = (k as f32 / 64.0 * std::f32::consts::TAU).sin_cos();
            w = carry_tangent(w, encode_normal(0x29, w, [sin, 0.0, cos]).unwrap());
            let [_, zero, quarter] = frame(w);
            let (sin, cos) = ((w >> 20 & 0x3FF) as f64 / -1024.0 * std::f64::consts::TAU).sin_cos();
            assert!(zero[1] * cos + quarter[1] * sin > 0.99 && w >> 30 & 1 == 0, "step {k}: {w:08x}");
        }
    }

    /// A file as another program writes it: the node scaled (not the vertices), the extras gone, the material
    /// name as the only mark. Vertices that are the entry's own within a step are not written again.
    #[test]
    fn a_node_scale_and_missing_extras_are_taken() {
        let (d, virt) = fixture();
        let glb = rewrite(&glb_of(&d, virt, |_| {}), |doc| {
            doc["nodes"][0]["scale"] = serde_json::json!([2.0, 2.0, 2.0]);
            doc["meshes"][0]["primitives"][0].as_object_mut().unwrap().remove("extras");
        });
        let out = apply(&d, virt, &glb).unwrap();
        let (new, old) = (model::drawables(&out, virt).unwrap(), model::drawables(&d, virt).unwrap());
        for (a, b) in new[0].geometries[0].positions.iter().zip(&old[0].geometries[0].positions) {
            assert!((0..3).all(|k| (a[k] - 2.0 * b[k]).abs() < 1e-4), "{a:?} {b:?}");
        }
        // a vertex moved by less than the field's step is left as it was
        let glb = glb_of(&d, virt, |ds| ds[0].geometries[0].positions[0][0] += 1e-5);
        assert_eq!(apply(&d, virt, &glb).unwrap(), d);
    }

    #[test]
    fn what_is_not_handled_is_refused_with_what_to_do() {
        let (d, virt) = fixture();
        let err = |glb: Vec<u8>| apply(&d, virt, &glb).err().map_or("it was taken".to_string(), |e| format!("{e:#}"));
        // a vertex and a triangle added
        let e = err(glb_of(&d, virt, |ds| {
            let g = &mut ds[0].geometries[0];
            g.positions.push([0.0; 3]);
            g.normals.push([0.0, 0.0, 1.0]);
            g.uvs.as_mut().unwrap().push([0.0; 2]);
            g.indices.extend([0, 1, 4]);
        }));
        assert!(e.contains("3 triangles, and the entry's has 2") && e.contains("do not add or delete faces"), "{e}");
        // the faces changed
        let e = err(glb_of(&d, virt, |ds| ds[0].geometries[0].indices = vec![0, 1, 2, 0, 1, 3]));
        assert!(e.contains("its faces"), "{e}");
        // another material
        let e = err(rewrite(&glb_of(&d, virt, |_| {}), |doc| doc["materials"][0]["name"] = "paint".into()));
        assert!(e.contains("a material change is not handled"), "{e}");
        // a mesh deleted, a mesh added
        let e = err(rewrite(&glb_of(&d, virt, |_| {}), |doc| doc["meshes"][0]["primitives"] = serde_json::json!([])));
        assert!(e.contains("no mesh for geometry 0 of drawable 0") && e.contains("removing geometry is not handled"), "{e}");
        let e = err(rewrite(&glb_of(&d, virt, |_| {}), |doc| {
            let p = doc["meshes"][0]["primitives"][0].clone();
            doc["meshes"][0]["primitives"].as_array_mut().unwrap().push(p);
        }));
        assert!(e.contains("two meshes for geometry 0 of drawable 0"), "{e}");
        let e = err(rewrite(&glb_of(&d, virt, |_| {}), |doc| doc["meshes"][0]["primitives"][0]["extras"]["vicerpf"]["geometry"] = 3.into()));
        assert!(e.contains("more geometries than the model has"), "{e}");
        assert!(err(b"not a glb at all, 20 bytes".to_vec()).contains("export as glTF Binary"));
    }

    /// Blender writes the vertices in another order, and some of them twice (where a normal or a texture coordinate
    /// differs between faces): the triangles say which is which.
    #[test]
    fn a_vertex_order_is_found_from_the_triangles() {
        let (d, virt) = fixture();
        let old = &model::drawables(&d, virt).unwrap()[0].geometries[0];
        // new vertex k is old vertex perm[k]
        let perm = [2usize, 0, 3, 1];
        let inv = |o: u32| perm.iter().position(|&p| p == o as usize).unwrap() as u32;
        let p = Prim {
            drawable: Some(0),
            geometry: Some(0),
            material: None,
            mesh: "t".into(),
            positions: perm.iter().map(|&o| old.positions[o]).collect(),
            normals: Vec::new(),
            uvs: Vec::new(),
            more_uvs: Vec::new(),
            indices: old.indices.iter().map(|&i| inv(i)).collect(),
        };
        assert_eq!(order(&p, old, "t").unwrap(), [Some(1), Some(3), Some(0), Some(2)]);
        // vertex 0 written twice, at one place: the second triangle uses the copy
        let mut two = Prim { positions: old.positions.clone(), indices: old.indices.clone(), ..p };
        two.positions.push(old.positions[0]);
        two.indices[3] = 4;
        assert_eq!(order(&two, old, "t").unwrap()[0], Some(0));
        // the copies apart (a face that joins other vertices), another number of triangles: refused
        two.positions[4][0] += 1.0;
        assert!(order(&two, old, "t").unwrap_err().to_string().contains("its triangles are not the entry's"));
        two.positions[4][0] -= 1.0;
        two.indices.extend([0, 1, 2]);
        assert!(order(&two, old, "t").unwrap_err().to_string().contains("3 triangles, and the entry's has 2"));
    }

    /// Every `VICERPF_STEP`th model entry of the package under 8 MB (VICERPF_GAME_DIR, default 40), and the entries
    /// named in VICERPF_MODELS (a comma-separated list of names, always taken): its glb as `convert` writes it, unedited,
    /// goes back to the entry's own bytes. Prints how many came back and why the others did not.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn an_unedited_glb_gives_every_entrys_own_bytes() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        // the name list, for VICERPF_MODELS
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let step: usize = std::env::var("VICERPF_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
        let named = std::env::var("VICERPF_MODELS").unwrap_or_default();
        let (mut seen, mut same, mut refused, mut empty) = (0, 0, BTreeMap::<String, usize>::new(), 0);
        let mut by_ext = BTreeMap::<String, [usize; 2]>::new();
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.ty.is_some_and(|t| [2, 3, 4].contains(&t)) && e.virt > 0 && e.size < 8 << 20 && e.cipher.is_none()) {
                let name = ctx.name(e);
                let pick = named.split(',').any(|n| !n.is_empty() && name.contains(n));
                seen += 1;
                if !pick && seen % step != 0 {
                    continue;
                }
                let d = a.read(&ctx.exe, e).unwrap();
                let Ok(ds) = model::drawables(&d, e.virt as usize) else { continue };
                let Ok(glb) = model::glb("t", &ds, &mut |_| None) else {
                    empty += 1;
                    continue;
                };
                let ext = name.rsplit('.').next().unwrap_or("").to_string();
                let c = by_ext.entry(ext).or_default();
                c[0] += 1;
                match apply(&d, e.virt as usize, &glb) {
                    Ok(out) => {
                        assert!(out == d, "{}/{name}: unedited, it changed", a.label);
                        same += 1;
                        c[1] += 1;
                    }
                    Err(err) => {
                        let why = format!("{err:#}");
                        println!("{}/{name}: {why}", a.label);
                        *refused.entry(why.chars().take(70).collect()).or_default() += 1;
                    }
                }
            }
        }
        println!("{same} of {} models came back as their own bytes ({empty} without geometry); by type {by_ext:?}; refused: {refused:#?}", by_ext.values().map(|c| c[0]).sum::<usize>());
        assert!(same > 0);
        assert!(refused.is_empty(), "{refused:#?}");
    }

    /// The same entries with their vertices changed before the glb is written: the first geometry of every drawable
    /// doubled about its first vertex and its second vertex pulled out by 0.5. The entry read back with the reader
    /// holds the new positions within the coarsest quantization step of the geometry, the other geometries as they
    /// were, and the boxes hold every vertex. Also the meshlet radius: it is at least half the largest side of the
    /// meshlet's own vertices' box in every meshlet of the entries read.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn moved_vertices_read_back_at_their_new_positions() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        // the name list, for VICERPF_MODELS
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let step: usize = std::env::var("VICERPF_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
        let named = std::env::var("VICERPF_MODELS").unwrap_or_default();
        let (mut seen, mut done, mut skipped) = (0, 0, BTreeMap::<String, usize>::new());
        let mut kinds = BTreeMap::<&str, usize>::new();
        let (mut counted, mut small, mut lost, mut unset, mut words, mut words_ok, mut boxes_left) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.ty.is_some_and(|t| [2, 3, 4].contains(&t)) && e.virt > 0 && e.size < 8 << 20 && e.cipher.is_none()) {
                let name = ctx.name(e);
                let pick = named.split(',').any(|n| !n.is_empty() && name.contains(n));
                seen += 1;
                if !pick && seen % step != 0 {
                    continue;
                }
                let (d, virt) = (a.read(&ctx.exe, e).unwrap(), e.virt as usize);
                let Ok(mut ds) = model::drawables(&d, virt) else { continue };
                let (old_ds, places) = (model::drawables(&d, virt).unwrap(), model::locate(&d, virt).unwrap());
                // the meshlet radius against the vertices of each meshlet
                let r = R { d: &d, virt };
                for (di, (_, geos)) in places.iter().enumerate() {
                    for (gi, &(_, g)) in geos.iter().enumerate() {
                        let all = meshlets(&r, g).unwrap_or_default();
                        // the first word of a record: (triangles - 1) << 7 | (vertices - 1)
                        let md = r.p(r.v(r.v(g + 0x40).unwrap()).unwrap() + 0x18).unwrap();
                        let (mut firsts, mut last) = (Vec::new(), 0usize);
                        for (rec, _) in &all {
                            let mut t = r.u16(rec + 6).unwrap() as usize;
                            while t < last {
                                t += 1 << 16;
                            }
                            (firsts.push(t), last = t);
                        }
                        for (k, (rec, list)) in all.iter().enumerate() {
                            let tris = firsts.get(k + 1).copied().unwrap_or(r.u32(md + 4).unwrap() as usize) - firsts[k];
                            words += 1;
                            words_ok += (list.len() > 0 && r.u16(*rec).unwrap() as usize == (tris - 1) << 7 | (list.len() - 1)) as usize;
                        }
                        {
                            let u = all.iter().filter(|(rec, _)| r.d[rec + 8..rec + 16] == UNSET).count();
                            *kinds.entry(if all.is_empty() { "no meshlets" } else if u == 0 { "no meshlet unset" } else if u == all.len() { "all meshlets unset" } else { "some unset" }).or_default() += 1;
                        }
                        for (rec, list) in all {
                            let pts: Vec<[f32; 3]> = list.iter().filter_map(|&i| old_ds[di].geometries[gi].positions.get(i).copied()).collect();
                            if pts.len() != list.len() || pts.is_empty() {
                                continue;
                            }
                            let (lo, hi) = bounds(&pts);
                            let side = (0..3).map(|k| hi[k] - lo[k]).fold(0.0f32, f32::max);
                            let radius = half::f16::from_bits(r.u16(rec + 2).unwrap()).to_f32();
                            if r.d[rec + 8..rec + 16] == UNSET {
                                unset += 1;
                                continue;
                            }
                            counted += 1;
                            small += (radius < 0.49 * side) as usize;
                        }
                    }
                }
                let mut expect: Vec<(usize, usize, Vec<[f32; 3]>)> = Vec::new();
                for (di, dr) in ds.iter_mut().enumerate() {
                    if let Some(g) = dr.geometries.first_mut().filter(|g| g.positions.len() > 1) {
                        let o = g.positions[0];
                        g.positions.iter_mut().for_each(|p| (0..3).for_each(|k| p[k] = o[k] + 2.0 * (p[k] - o[k])));
                        g.positions[1][2] += 0.5;
                        expect.push((di, 0, g.positions.clone()));
                    }
                }
                let Ok(glb) = model::glb("t", &ds, &mut |_| None) else { continue };
                let out = match apply(&d, virt, &glb) {
                    Ok(o) => o,
                    Err(err) => {
                        *skipped.entry(format!("{err:#}").chars().take(80).collect()).or_default() += 1;
                        continue;
                    }
                };
                assert_eq!(out.len(), d.len());
                // a drawable 0x10 bytes after another one (its third model list taken for a first) is not found any more once
                // the real one's sphere is written: the drawables are matched by where they lie
                let back = model::drawables(&out, virt).unwrap();
                let at = |di: usize| model::locate(&out, virt).unwrap().iter().position(|p| p.0 == places[di].0);
                for (di, gi, want) in &expect {
                    let Some(bi) = at(*di) else {
                        lost += 1;
                        continue;
                    };
                    let got = &back[bi].geometries[*gi].positions;
                    let (lo, hi) = bounds(want);
                    // half the coarsest scale the vertex data now has, what a vertex may differ by and count as unmoved (`same`), and what floats cannot tell apart
                    let ro = R { d: &out, virt };
                    let vd = ro.p(ro.v(places[*di].1[*gi].1 + 8).unwrap() + 0x18).unwrap();
                    let tol = (0..3).map(|k| ro.f32(vd + 0x70 + 4 * k).unwrap()).fold(0.0f32, f32::max) * 0.51 + 3e-6 * (0..3).map(|k| hi[k] - lo[k]).fold(0.0f32, f32::max) + 4e-7 * (0..3).map(|k| hi[k].abs().max(lo[k].abs())).fold(0.0f32, f32::max);
                    for (i, (p, q)) in got.iter().zip(want).enumerate() {
                        assert!((0..3).all(|k| (p[k] - q[k]).abs() <= tol), "{}/{name}: drawable {di} vertex {i}: {p:?} for {q:?}, step {tol}", a.label);
                    }
                }
                // the geometries not touched are as they were
                for (di, dr) in old_ds.iter().enumerate() {
                    let Some(bi) = at(di) else { continue };
                    for (gi, g) in dr.geometries.iter().enumerate().filter(|(gi, _)| *gi > 0 || !expect.iter().any(|x| x.0 == di)) {
                        assert!(back[bi].geometries[gi].positions == g.positions, "{}/{name}: drawable {di} geometry {gi} changed", a.label);
                    }
                }
                let rb = R { d: &out, virt };
                for (di, gi, want) in &expect {
                    let Some(bi) = at(*di) else { continue };
                    let (m, _) = places[*di].1[*gi];
                    if let Some(b) = rb.v(m + 0x18) {
                        let (lo, hi) = bounds(&back[bi].geometries[*gi].positions);
                        let f = |o: usize| (0..3).map(|k| rb.f32(o + 4 * k).unwrap()).collect::<Vec<_>>();
                        assert!((0..3).all(|k| f(b)[k] <= lo[k] + 1e-6 && f(b + 16)[k] >= hi[k] - 1e-6), "{}/{name}: the model's box misses the first geometry", a.label);
                    }
                    let o = places[*di].0;
                    let (lo, hi) = bounds(want);
                    // (a drawable's box is only written where it was in the models' space, and not for a lower level of detail's
                    // drawable: the real drawable's box takes it in)
                    if d[o + 0x20..o + 0x50] == out[o + 0x20..o + 0x50] || places.iter().any(|p| p.0 + 0x10 == o) {
                        boxes_left += 1;
                        continue;
                    }
                    let vd = rb.p(rb.v(places[*di].1[*gi].1 + 8).unwrap() + 0x18).unwrap();
                    let step = (0..3).map(|k| rb.f32(vd + 0x70 + 4 * k).unwrap()).fold(0.0f32, f32::max) + 3e-6 * (0..3).map(|k| hi[k] - lo[k]).fold(0.0f32, f32::max) + 2e-4;
                    assert!((0..3).all(|k| rb.f32(o + 0x30 + 4 * k).unwrap() <= lo[k] + step + 2e-7 * lo[k].abs() && rb.f32(o + 0x40 + 4 * k).unwrap() >= hi[k] - step - 2e-7 * hi[k].abs()), "{}/{name}: the drawable's box misses the first geometry: {:?} {:?} for {lo:?} {hi:?}, step {step}", a.label, (0..3).map(|k| rb.f32(o + 0x30 + 4 * k).unwrap()).collect::<Vec<_>>(), (0..3).map(|k| rb.f32(o + 0x40 + 4 * k).unwrap()).collect::<Vec<_>>());
                }
                done += 1;
            }
        }
        println!("geometries: {kinds:?}"); println!("{done} models edited and read back; {counted} meshlets with values (and {unset} without), {small} with a radius under half their box's longest side; {words_ok} of {words} first words are (triangles - 1) << 7 | (vertices - 1); {boxes_left} drawable boxes left as they were; {lost} drawables not found again by the reader (a lower level of detail it took for a drawable); not taken: {skipped:#?}");
        assert!(done > 0 && skipped.is_empty(), "{skipped:#?}");
        assert!(small * 100_000 <= counted, "{small} radii smaller than their vertices need, of {counted}");
    }

    /// A model that `fit` puts into the donor is in its second level too, and nothing of the donor is left there.
    #[test]
    fn a_placed_model_is_in_the_lower_level() {
        let (d, virt) = two_levels();
        let model = model_triangles(b"v 0 0 0\nv 2 0 0\nv 2 0 -1\nvt 0.25 0.5\nvt 0.5 0.5\nvt 0.5 0.75\nf 1/1 2/2 3/3\n").unwrap();
        let (glb, used, could) = fit(&glb_of(&d, virt, |_| {}), &model).unwrap();
        assert_eq!((used, could), (1, 1));
        let (out, notes) = apply_noted(&d, virt, &glb).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        let r = R { d: &out, virt };
        for level in 0..2 {
            let m = crate::carwrite::model_list(&r, 0, level).unwrap().unwrap()[0];
            let g = model::geometry(&r, r.v(r.v(m + 8).unwrap()).unwrap(), 0).unwrap();
            let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 2e-3);
            for (c, &i) in model[0].iter().zip(&g.indices[..3]) {
                let (i, uv) = (i as usize, g.uvs.as_ref().unwrap()[i as usize]);
                assert!(near(g.positions[i], c.pos), "level {level}: {:?} for {:?}", g.positions[i], c.pos);
                assert!(near(g.normals[i], c.normal), "level {level}: {:?} for {:?}", g.normals[i], c.normal);
                assert!((0..2).all(|k| (uv[k] - c.uv[k]).abs() < 2e-3), "level {level}: {uv:?} for {:?}", c.uv);
            }
            // the fourth vertex is folded away into the middle, and the model's box holds the new shape
            assert!(near(g.positions[3], [1.0, 0.5, 0.0]), "level {level}: {:?}", g.positions[3]);
            let f = |k: usize| r.f32(r.v(m + 0x18).unwrap() + 4 * k).unwrap();
            assert!(near([f(0), f(1), f(2)], [0.0, 0.0, 0.0]) && near([f(4), f(5), f(6)], [2.0, 1.0, 0.0]), "level {level}");
        }
    }

    /// What `fit`'s models look like in the lower levels of the game's props: how many levels take a ball and a box, and
    /// why others don't.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn placed_models_are_in_the_lower_levels() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let step: usize = std::env::var("VICERPF_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
        let ball = |n: usize| -> Vec<[Corner; 3]> {
            let at = |i: usize, j: usize| {
                let (a, b) = (std::f32::consts::TAU * (i % n) as f32 / n as f32, std::f32::consts::PI * j as f32 / (n / 2) as f32);
                let normal = [a.cos() * b.sin(), a.sin() * b.sin(), if j == 0 { 1.0 } else if 2 * j == n { -1.0 } else { b.cos() }];
                Corner { pos: normal, normal, uv: [0.0; 2] }
            };
            let square = |i, j| [[at(i, j), at(i, j + 1), at(i + 1, j + 1)], [at(i, j), at(i + 1, j + 1), at(i + 1, j)]];
            let flat = |t: &[Corner; 3]| (0..3).all(|k| (0..3).any(|c| (t[k].pos[c] - t[(k + 1) % 3].pos[c]).abs() > 1e-5));
            (0..n).flat_map(|i| (0..n / 2).flat_map(move |j| square(i, j))).filter(flat).collect()
        };
        let cube = model_triangles(CUBE_OBJ.as_bytes()).unwrap();
        let models = [("box, 12", cube), ("ball, 80", ball(10)), ("ball, 360", ball(20)), ("ball, 1520", ball(40))];
        let mut tally = BTreeMap::<(&str, String), (usize, String)>::new();
        let (mut seen, mut slow, mut wrong) = (0, (std::time::Duration::ZERO, String::new()), Vec::new());
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.ty.is_some_and(|t| [2, 3, 4].contains(&t)) && e.virt > 0 && e.size < 8 << 20 && e.cipher.is_none()) {
                seen += 1;
                if seen % step != 0 {
                    continue;
                }
                let (d, virt) = (a.read(&ctx.exe, e).unwrap(), e.virt as usize);
                let Ok(ds) = model::drawables(&d, virt) else { continue };
                let places = model::locate(&d, virt).unwrap();
                let r = R { d: &d, virt };
                let levels: usize = places.iter().filter(|p| !places.iter().any(|q| q.0 + 0x10 == p.0)).map(|p| (1..4).filter(|l| crate::carwrite::model_list(&r, p.0, *l).ok().flatten().is_some_and(|m| !m.is_empty())).count()).sum();
                if levels == 0 {
                    continue;
                }
                let Ok(donor) = model::glb("t", &ds, &mut |_| None) else { continue };
                for (name, m) in &models {
                    let from = std::time::Instant::now();
                    let mut count = |what: String| { let t = tally.entry((name, what)).or_insert((0, ctx.name(e))); t.0 += 1; };
                    let glb = match fit(&donor, m) { Ok(g) => g.0, Err(_) => { count("- the donor can't take it".into()); continue } };
                    match apply_noted(&d, virt, &glb) {
                        Err(why) => count(format!("- not written: {}", format!("{why:#}").chars().filter(|c| !c.is_ascii_digit()).collect::<String>())),
                        Ok((out, notes)) => {
                            // read back: each level that has no note is laid out as `fit` does it, with the model or with nothing
                            let mut right = 0;
                            for (dr, (at, _)) in ds.iter().zip(&places).filter(|p| !places.iter().any(|q| q.0 + 0x10 == p.1 .0)) {
                                for l in 1..4 {
                                    let Ok((_, was)) = read_level(&r, dr, *at, l) else { continue };
                                    let (_, now) = read_level(&R { d: &out, virt }, dr, *at, l).unwrap();
                                    right += (!was.is_empty() && crate::fitlevels::Placed::find_near(&was, &now, 0.1).is_some_and(|p| p.is_like(m))) as usize;
                                }
                            }
                            if right + notes.len() != levels {
                                wrong.push(format!("{name} {}: {right} right, {} notes, {levels} levels", ctx.name(e), notes.len()));
                            }
                            (notes.len()..levels).for_each(|_| count("a level with the model".into()));
                            notes.iter().for_each(|n| count(n.split_once(": ").unwrap().1.chars().filter(|c| !c.is_ascii_digit()).collect()));
                        }
                    }
                    if from.elapsed() > slow.0 {
                        slow = (from.elapsed(), format!("{name} {}", ctx.name(e)));
                    }
                }
            }
        }
        tally.iter().for_each(|((name, what), (n, at))| println!("{name:12} {n:6} {what} ({at})"));
        println!("the slowest: {slow:?}; not as they should be: {} {:#?}", wrong.len(), &wrong[..wrong.len().min(30)]);
        assert!(wrong.is_empty());
        assert!(tally.keys().any(|k| k.1 == "a level with the model"));
    }

    /// How well the lower levels follow some edits, by entry: the numbers behind `levels::Fit::good`.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn the_lower_levels_follow_an_edit() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let step: usize = std::env::var("VICERPF_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
        // a vertex, its number, the model's size and the number of its geometry
        type Move = fn([f32; 3], usize, f32, usize) -> [f32; 3];
        let edits: [(&str, Move); 9] = [
            ("taller", |p, _, _, _| [p[0], p[1], 3.0 * p[2]]),
            ("larger", |p, _, _, _| p.map(|c| 2.0 * c)),
            ("bent", |p, _, s, _| [p[0] + p[2] * p[2] / s, p[1], p[2]]),
            ("dent", |p, _, s, _| [p[0], p[1], p[2] + 0.1 * s * (-(p[0] * p[0] + p[1] * p[1]) * 16.0 / (s * s)).exp()]),
            ("ball", |p, i, s, _| { let (a, z) = (i as f32 * 2.4, (i * 7919 % 1000) as f32 / 500.0 - 1.0); let _ = p; let c = (1.0 - z * z).sqrt(); [a.cos() * c * s / 3.0, a.sin() * c * s / 3.0, z * s / 3.0] }),
            // triangles apart from each other all over a ball, and the rest in its middle, as `fit` does it
            ("fit", |_, i, s, _| { let k = i / 3; if k % 4 != 0 { return [0.0; 3]; } let (a, z) = (k as f32 * 2.4, (k * 7919 % 1000) as f32 / 500.0 - 1.0); let c = (1.0 - z * z).sqrt(); [a.cos() * c * s / 3.0 + (i % 3) as f32 * 0.02 * s, a.sin() * c * s / 3.0, z * s / 3.0 + (i % 2) as f32 * 0.02 * s] }),
            ("heap", |_, i, s, _| { let f = |k: usize| ((i * k % 1009) as f32 / 1009.0 - 0.5) * s / 2.0; [f(7919), f(104_729), f(1_299_709)] }),
            // one part put out of sight
            ("down", |p, _, _, g| if g == 0 { [p[0], p[1], p[2] - 1000.0] } else { p }),
            ("point", |p, _, _, g| if g == 0 { [0.0; 3] } else { p }),
        ];
        let mut all = BTreeMap::<&str, Vec<(f64, crate::levels::Fit, String)>>::new();
        let (mut common, mut own_shared) = ([0; 3], 0);
        let mut kept_edges = BTreeMap::<&str, Vec<(f64, String)>>::new();
        let edge = |of: &[model::Geometry]| {
            let far = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] as f64 - b[k] as f64).powi(2)).sum::<f64>().sqrt();
            of.iter().flat_map(|g| g.indices.chunks_exact(3).flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]).map(|(a, b)| far(g.positions[a as usize], g.positions[b as usize]))).fold(0.0, f64::max)
        };
        let (mut seen, mut bad, mut slow) = (0, 0, (std::time::Duration::ZERO, String::new()));
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.ty.is_some_and(|t| [2, 3, 4].contains(&t)) && e.virt > 0 && e.size < 8 << 20 && e.cipher.is_none()) {
                seen += 1;
                if seen % step != 0 {
                    continue;
                }
                let (d, virt) = (a.read(&ctx.exe, e).unwrap(), e.virt as usize);
                let (Ok(ds), Ok(places)) = (model::drawables(&d, virt), model::locate(&d, virt)) else { continue };
                let r = R { d: &d, virt };
                let users = vertex_users(&r, &places).unwrap();
                for (dr, (at, geos)) in ds.iter().zip(&places) {
                    if places.iter().any(|p| p.0 + 0x10 == *at) || dr.geometries.is_empty() || (1..4).all(|l| r.v(at + 0x50 + 8 * l).is_none()) {
                        continue;
                    }
                    let every: Vec<[f32; 3]> = dr.geometries.iter().flat_map(|g| g.positions.clone()).collect();
                    let (lo, hi) = bounds(&every);
                    let size = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f32>().sqrt();
                    for level in 1..4 {
                        let Ok((own, low)) = read_level(&r, dr, *at, level) else { bad += 1; continue };
                        if low.is_empty() {
                            continue;
                        }
                        let near: BTreeSet<usize> = geos.iter().map(|g| g.1).collect();
                        let n = own.iter().filter(|o| shares(&users, &near, o.2)).count();
                        common[if n == 0 { 0 } else if n == own.len() { 1 } else { 2 }] += 1;
                        if own.iter().any(|o| !shares(&users, &near, o.2) && users.values().any(|u| u.contains(&o.2) && u.len() > 1)) {
                            own_shared += 1;
                        }
                        for (name, edit) in &edits {
                            let mut new = dr.geometries.clone();
                            let mut i = 0;
                            for (g, p) in new.iter_mut().enumerate().flat_map(|(g, geo)| geo.positions.iter_mut().map(move |p| (g, p))) {
                                (*p, i) = (edit(*p, i, size, g), i + 1);
                            }
                            let from = std::time::Instant::now();
                            let Some(ed) = crate::levels::Edit::new(&dr.geometries, &new) else { continue };
                            let (got, fit) = ed.carry(&low, &[]);
                            if fit.good() {
                                let (a, b) = (edge(&new), edge(&got));
                                kept_edges.entry(name).or_default().push((b / a.max(edge(&low)).max(1e-9), format!("{b:.2} m, nearest {a:.2} m, before {:.2} m, {fit:?} {} level {level}", edge(&low), ctx.name(e))));
                            }
                            if from.elapsed() > slow.0 {
                                slow = (from.elapsed(), ctx.name(e));
                            }
                            // what is left when twice the old distance is taken off, by the size
                            all.entry(name).or_default().push(((fit.after - 2.0 * fit.before) / fit.size, fit, format!("{} 0x{at:x} level {level}", ctx.name(e))));
                        }
                    }
                }
            }
        }
        println!("levels that can't be read: {bad}; the slowest: {slow:?}");
        println!("levels with vertices of the nearest one: no part {}, every part {}, some parts {}; with a part whose vertices another lower part has too: {own_shared}", common[0], common[1], common[2]);
        for (name, mut l) in kept_edges {
            l.sort_by(|a, b| b.0.total_cmp(&a.0));
            println!("{name:8} longest edge of a kept level by the longest of the nearest level or of the old one: half {:.2} 1% over {:.2}", l[l.len() / 2].0, l[l.len() / 100].0);
            l.iter().take(3).for_each(|x| println!("    {:.2} {}", x.0, x.1));
        }
        for (name, mut l) in all {
            l.sort_by(|a, b| a.0.total_cmp(&b.0));
            let at = |q: f64| l[((l.len() - 1) as f64 * q) as usize].0;
            let mut torn: Vec<f64> = l.iter().map(|x| x.1.torn / x.1.size).collect();
            torn.sort_by(f64::total_cmp);
            let t = |q: f64| torn[((torn.len() - 1) as f64 * q) as usize];
            let mut worst: Vec<f64> = l.iter().map(|x| x.1.worst / x.1.size).collect();
            worst.sort_by(f64::total_cmp);
            let w = |q: f64| worst[((worst.len() - 1) as f64 * q) as usize];
            println!("{name:8} worst triangle, by size: 10% {:.4} half {:.4} 90% {:.4} 95% {:.4} 98% {:.4} 99% {:.4} most {:.4}", w(0.1), w(0.5), w(0.9), w(0.95), w(0.98), w(0.99), w(1.0));
            println!("{name:8} torn, by size: least {:.4} 1% {:.4} 10% {:.4} half {:.4} 90% {:.4} 99% {:.4} most {:.4}", t(0.0), t(0.01), t(0.1), t(0.5), t(0.9), t(0.99), t(1.0));
            println!("{name:8} {} levels, {} good; over twice the old distance, by size: 1% {:.4} 10% {:.4} half {:.4} 90% {:.4} 99% {:.4} most {:.4}", l.len(), l.iter().filter(|x| x.1.good()).count(), at(0.01), at(0.1), at(0.5), at(0.9), at(0.99), at(1.0));
            for x in l.iter().rev().take(4).chain(l.iter().take(2)) {
                println!("    {:.4} {:?} {}", x.0, x.1, x.2);
            }
        }
    }

    /// A glb from another program (VICERPF_GLB, for the entry whose name holds VICERPF_ENTRY; with VICERPF_OUT the
    /// rewritten entry is saved there): how many bytes of the entry it changes, and how far its vertices are from the entry's.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... VICERPF_GLB=... VICERPF_ENTRY=... cargo test --release -- --ignored --nocapture"]
    fn a_glb_from_another_program_is_taken() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        let (Ok(glb), Ok(want)) = (std::env::var("VICERPF_GLB"), std::env::var("VICERPF_ENTRY")) else { return };
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let glb = std::fs::read(glb).unwrap();
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.ty.is_some_and(|t| [2, 3, 4].contains(&t)) && e.virt > 0 && ctx.name(e).contains(&want)) {
                let (d, virt) = (a.read(&ctx.exe, e).unwrap(), e.virt as usize);
                let out = apply(&d, virt, &glb).unwrap();
                let (was, now) = (model::drawables(&d, virt).unwrap(), model::drawables(&out, virt).unwrap());
                let mut far = 0.0f32;
                for (a, b) in was.iter().flat_map(|d| &d.geometries).zip(now.iter().flat_map(|d| &d.geometries)) {
                    far = a.positions.iter().zip(&b.positions).flat_map(|(p, q)| (0..3).map(|k| (p[k] - q[k]).abs())).fold(far, f32::max);
                }
                println!("{}/{}: {} of {} bytes changed, vertices up to {far} away", a.label, ctx.name(e), (0..d.len()).filter(|&i| d[i] != out[i]).count(), d.len());
                println!("at {:x?}", (0..d.len()).filter(|&i| d[i] != out[i]).take(60).collect::<Vec<_>>());
                if let Ok(p) = std::env::var("VICERPF_OUT") {
                    std::fs::write(p, &out).unwrap();
                }
            }
        }
    }

    /// The bounds the entries hold against their vertices (VICERPF_GAME_DIR, every `VICERPF_STEP`th model under 8 MB,
    /// default 40): the model's boxes (one box for a model of one geometry, else the model's and one for each geometry),
    /// the fourth float of each corner, and the drawable's sphere and box. Prints the counts the docs quote.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn the_bounds_follow_the_vertices() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let step: usize = std::env::var("VICERPF_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
        let near = |a: &[f32], b: &[f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-3 + 1e-3 * y.abs());
        let mut c = BTreeMap::<&str, usize>::new();
        let mut seen = 0;
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.ty.is_some_and(|t| [2, 3, 4].contains(&t)) && e.virt > 0 && e.size < 8 << 20 && e.cipher.is_none()) {
                seen += 1;
                if seen % step != 0 {
                    continue;
                }
                let (d, virt) = (a.read(&ctx.exe, e).unwrap(), e.virt as usize);
                let (Ok(ds), Ok(places)) = (model::drawables(&d, virt), model::locate(&d, virt)) else { continue };
                let r = R { d: &d, virt };
                for (di, (o, geos)) in places.iter().enumerate() {
                    if places.iter().any(|p| p.0 + 0x10 == *o) {
                        continue;
                    }
                    let mut models: Vec<usize> = geos.iter().map(|g| g.0).collect();
                    models.dedup();
                    let mut union: Option<Box3> = None;
                    for m in models {
                        let Some(b) = r.v(m + 0x18) else {
                            *c.entry("models without a box pointer").or_default() += 1;
                            continue;
                        };
                        let first = geos.iter().position(|g| g.0 == m).unwrap();
                        let n = geos.iter().filter(|g| g.0 == m).count();
                        let f = |e: usize, k: usize| r.f32(b + 32 * e + 4 * k).unwrap();
                        let bx = |e: usize| ([f(e, 0), f(e, 1), f(e, 2)], [f(e, 4), f(e, 5), f(e, 6)]);
                        let of = |gi: usize| bounds(&ds[di].geometries[first + gi].positions);
                        *c.entry(if n == 1 { "models of one geometry" } else { "models of several" }).or_default() += 1;
                        let w_is_x = |e: usize| f(e, 3) == f(e, 0) && f(e, 7) == f(e, 4);
                        *c.entry("boxes whose fourth floats are the x of their corner").or_default() += (0..if n == 1 { 1 } else { n + 1 }).filter(|&e| w_is_x(e)).count();
                        *c.entry("boxes read").or_default() += if n == 1 { 1 } else { n + 1 };
                        if n == 1 {
                            let (lo, hi) = of(0);
                            *c.entry("one-geometry models whose box is its vertices'").or_default() += (near(&bx(0).0, &lo) && near(&bx(0).1, &hi)) as usize;
                        } else {
                            let ok = (0..n).filter(|&gi| near(&bx(gi + 1).0, &of(gi).0) && near(&bx(gi + 1).1, &of(gi).1)).count();
                            *c.entry("geometry boxes read").or_default() += n;
                            *c.entry("geometry boxes that are its vertices'").or_default() += ok;
                            let (lo, hi) = (0..n).map(of).fold(([f32::MAX; 3], [f32::MIN; 3]), |(l, h), (a, b)| (min3(l, a), max3(h, b)));
                            *c.entry("several-geometry models whose box is the union").or_default() += (near(&bx(0).0, &lo) && near(&bx(0).1, &hi)) as usize;
                        }
                        let mb = bx(0);
                        union = Some(union.map_or(mb, |u| (min3(u.0, mb.0), max3(u.1, mb.1))));
                    }
                    let f = |k: usize| r.f32(o + 0x20 + 4 * k).unwrap();
                    if d[o + 0x20..o + 0x50].iter().all(|&b| b == 0) {
                        *c.entry("drawables with no bounds").or_default() += 1;
                    } else if let Some((lo, hi)) = union {
                        *c.entry("drawables with bounds").or_default() += 1;
                        let (bl, bh) = ([f(4), f(5), f(6)], [f(8), f(9), f(10)]);
                        *c.entry("drawables whose box holds the models' boxes within 1 mm").or_default() += (0..3).all(|k| bl[k] <= lo[k] + 1e-3 && bh[k] >= hi[k] - 1e-3) as usize;
                        let ctr: [f32; 3] = [(bl[0] + bh[0]) / 2.0, (bl[1] + bh[1]) / 2.0, (bl[2] + bh[2]) / 2.0];
                        let rad = ((0..3).map(|k| (bh[k] - bl[k]).powi(2)).sum::<f32>()).sqrt() / 2.0;
                        *c.entry("drawables whose sphere is their box's centre and half its diagonal").or_default() += (near(&[f(0), f(1), f(2)], &ctr) && (f(3) - rad).abs() <= 1e-3 + 1e-3 * rad) as usize;
                    }
                }
            }
        }
        println!("{c:#?}");
        assert!(!c.is_empty());
    }
}
