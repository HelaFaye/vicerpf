//! GTA V's models (`.ydr`) to glTF binary, with the textures and the collision that are inside them: `vicerpf gta5
//! model`. Code of our own.
//!
//! A `.ydr` is an `RSC7` resource of version 165, in the two blocks of a `.ytd` (src/ytd.rs). The drawable is at 0:
//! - shader group +0x10: texture dictionary +0x08 (null when it has none), shader pointers +0x10, their count u16 +0x18.
//!   A shader: parameters +0x00, their count u8 +0x10. The parameters are 16 bytes each (type u8: 0 a texture, n that
//!   many vectors; pointer +0x08), then come the vectors, then joaat of each parameter's name (u32). A texture's name is
//!   the pointer at +0x28 of it, also when its pixels are in another file.
//! - the most detailed level's model list +0x50: model pointers +0x00, their count u16 +0x08. A model: geometry
//!   pointers +0x08, their count u16 +0x10, each one's shader u16 at +0x20, and u32 +0x28: bits 24 to 31 the bone it
//!   follows, bits 8 to 15 set when it has weights.
//! - a geometry: vertex buffer +0x18, index buffer +0x38, u32 +0x58 indices. The index buffer has a pointer to u16
//!   numbers at +0x10. The vertex buffer: u16 +0x08 bytes a vertex, data +0x10 (or +0x20 when that is null), u32 +0x18
//!   vertices, declaration +0x30: u32 of which parts a vertex has, in the order of the bits, and at +0x08 a u64 with 4
//!   bits a part for its type. Part 0 is the position, 3 the normal, 6 texture coordinate set 0.
//! - lights: +0xB0, their count u16 +0xB8. Each is 0xA8 bytes: its place +0x08, and u16 +0x24 the tag of
//!   the bone it hangs on. Its place counts from that bone. The skeleton is the one of a `.yft` (src/yft.rs).
//! - collision +0xC8 (null when it has none). A shape's kind is u8 +0x10. 10 holds children: pointers +0x70, a 64-byte
//!   matrix each +0x78, count u16 +0xA0. 4 and 8 are meshes laid out as GTA VI's (src/bound.rs), but a primitive's type
//!   is the low 3 bits of its first byte. A material is a u64 (+0xF0), and its number is the low byte.
//!
//! A prop's `.yft` has the same drawable at another place (src/yft.rs), and `read_prop` takes both.
//!
//! shortcut: the most detailed level only, no vertex colours but those that pick the picture of ground, and a model with
//! bones as it stands before anything moves it. Weights and bones come with the first use for them.

use crate::bound::{place, then, IDENTITY};
use crate::gta5::u32_at;
use crate::model::{self, Drawable, Geometry};
use crate::world::R;
use crate::pso::f16_to_f32;
use crate::texture::Texture;
use crate::{yft, ytd};
use anyhow::{bail, ensure, Context, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::path::Path;
use vicerpf_core::hash::joaat;

/// The version of a GTA V `.ydr`. The 2025 Enhanced edition's has another and another layout.
pub const YDR: u32 = 165;

/// How many bytes of vertices and indices geometries may use more than once, all together.
const MOST_SHARED: usize = 64 << 20;

/// The most geometries of a model. Each one is a draw call of its own, so no real model comes near it.
const MOST_GEOMETRIES: usize = 4096;

/// The most the names of a file's textures may take, each shader's counted. Shaders can share their parameters, so a
/// small file could name the same ones millions of times. A real file has some 100 KB of them.
const MOST_NAMES: usize = 2 << 20;

/// The collision of a `.ydr`, its children's matrices applied.
#[derive(Default)]
pub struct Collision {
    pub positions: Vec<[f32; 3]>,
    /// Corners and the material's number in GTA V.
    pub triangles: Vec<([u32; 3], u8)>,
    /// Shapes that are not triangles, by kind: not converted.
    pub left: BTreeMap<&'static str, usize>,
    /// Bytes of the file read for it, those read again counted again.
    used: usize,
}

/// What the geometries read so far have, all together.
#[derive(Default)]
pub(crate) struct Seen {
    /// Bytes of vertices and indices, those read again counted again.
    used: usize,
    /// The parts of a vertex any of them has, a bit each.
    parts: u32,
}

impl Seen {
    /// Counts `n` more bytes read.
    pub(crate) fn spend(&mut self, r: &R, n: usize) -> Result<()> {
        self.used += n;
        ensure!(self.used <= r.d.len() + MOST_SHARED, "the geometries use the same vertices over and over");
        Ok(())
    }

    /// The parts of a vertex the files have that are not converted, with why.
    pub(crate) fn left(&self) -> Vec<(String, String)> {
        [(0x30, "vertex colours"), (0x3F80, "the other sets of texture coordinates"), (0x4000, "tangents")].iter()
            .filter(|(bits, _)| self.parts & bits != 0).map(|(_, what)| (what.to_string(), "not converted yet".to_string())).collect()
    }
}

/// The bytes of a light.
const LIGHT: usize = 0xA8;

/// A shader of a model.
pub(crate) struct Shader {
    /// joaat of its name
    pub name: u32,
    /// when it is drawn: 0 with the solid things, 1 see-through, 2 on another surface, 3 with holes, 6 water
    pub bucket: u8,
    /// joaat of each texture parameter's name, and the texture it names
    pub textures: Vec<(u32, String)>,
    /// On a car: it is drawn in the main colour of the body.
    pub body: bool,
}

pub struct Model {
    pub drawable: Drawable,
    /// Per shader, the names of its diffuse texture and its normal map.
    pub maps: Vec<(Option<String>, Option<String>)>,
    pub collision: Collision,
    /// The shader of each of `maps`, None for one that is only another picture of ground.
    pub(crate) shaders: Vec<Option<Shader>>,
    /// Where the texture dictionaries inside it are.
    pub(crate) dictionaries: Vec<usize>,
    /// How many of its parts have a model of their own, as a car's wheels: not converted.
    pub(crate) apart: usize,
    /// Where its lights are.
    pub lights: Vec<[f32; 3]>,
    /// What the file has that is not converted, with why.
    pub left: Vec<(String, String)>,
}

/// The offset of the texture dictionary inside a `.ydr`, None when it has none.
pub fn dictionary(v: &[u8]) -> Result<Option<usize>> {
    dictionary_of(&R { d: v, virt: v.len() }, 0)
}

/// The offset of the texture dictionary of the drawable at `drawable`, None when it has none.
pub(crate) fn dictionary_of(r: &R, drawable: usize) -> Result<Option<usize>> {
    Ok(match r.ptr(drawable + 0x10)? {
        Some(group) => r.ptr(group + 8)?,
        None => None,
    })
}

/// The model in the `.ydr` `d`; `name` is what it is called in the glTF.
pub fn read(d: &[u8], name: &str) -> Result<Model> {
    ensure!(u32_at(d, 4)? == YDR, "not a .ydr of GTA V Legacy (resource version {YDR})");
    read_prop(d, name)
}

/// The model in `d`, a `.ydr` or the `.yft` of a prop.
pub(crate) fn read_prop(d: &[u8], name: &str) -> Result<Model> {
    let (mut data, p) = ytd::blocks(d)?;
    let virt = data.len();
    data.extend(p);
    let r = R { d: &data, virt };
    match u32_at(d, 4)? {
        YDR => read_blocks(&r, name, &yft::Prop::of_ydr(&r)?),
        yft::YFT => read_blocks(&r, name, &yft::prop(&r)?),
        v => bail!("a resource of version {v}, not a .ydr ({YDR}) or a .yft ({}) of GTA V Legacy", yft::YFT),
    }
}

fn read_blocks(r: &R, name: &str, of: &yft::Prop) -> Result<Model> {
    let (mut geometries, mut seen, mut names) = (Vec::new(), Seen::default(), 0);
    let (mut maps, mut kinds, mut dictionaries, mut moves) = (Vec::new(), Vec::new(), Vec::new(), false);
    for &drawable in &of.drawables {
        let first = maps.len();
        let (its, layers, shaders) = shaders(r, drawable, &mut names)?;
        moves |= level(r, drawable, first, &layers, &mut geometries, &mut seen)?;
        kinds.extend(shaders.into_iter().map(Some));
        maps.extend(its);
        kinds.resize_with(maps.len(), || None);
        dictionaries.extend(dictionary_of(r, drawable)?.filter(|d| !dictionaries.contains(d)));
    }
    let mut collision = Collision::default();
    if let Some(o) = of.collision {
        shape(r, o, &IDENTITY, 0, &mut collision).context("its collision")?;
    }
    let key = |n: &Option<String>| n.as_ref().map(|n| joaat(n) as u64);
    let drawable = Drawable { geometries, diffuse: maps.iter().map(|m| key(&m.0)).collect(), bump: maps.iter().map(|m| key(&m.1)).collect(), bones: Vec::new(), name: name.to_string() };
    let mut left = seen.left();
    if moves {
        left.push(("the bones that move its parts".to_string(), "not converted, so it stands still".to_string()));
    }
    let count = r.u16(of.lights + 8)? as usize;
    if count > 0 {
        left.push((format!("lights ({count})"), "not converted yet".to_string()));
    }
    // a light that does not read is no reason to lose the model
    let list = r.ptr(of.lights).ok().flatten().filter(|_| count > 0);
    let bones = if list.is_some() { yft::skeleton(r, of.drawables[0]).unwrap_or_default() } else { Default::default() };
    let mut lights = Vec::new();
    for at in list.into_iter().flat_map(|o| (0..count).map(move |i| o + LIGHT * i)) {
        let (Ok(p), Ok(tag)) = (r.f3(at + 8), r.u16(at + 0x24)) else { break };
        let p = bones.tags.iter().position(|&t| t == tag).map_or(p, |b| place(&bones.world[b], p));
        if p.iter().all(|v| v.is_finite()) {
            lights.push(p);
        }
    }
    Ok(Model { drawable, maps, collision, shaders: kinds, dictionaries, apart: of.apart, lights, left })
}

impl Model {
    /// The textures inside it that read. `v` and `p` are the blocks of its file.
    pub(crate) fn pictures(&self, v: &[u8], p: &[u8]) -> Vec<Texture> {
        self.dictionaries.iter().filter_map(|&at| ytd::dictionary(v, p, at).ok()).flat_map(|t| t.0).collect()
    }
}

/// Adds the geometries of the most detailed level of the drawable at `drawable`, whose first shader is number `first` of
/// the model. Gives whether any of them moves with bones.
fn level(r: &R, drawable: usize, first: usize, layers: &[Option<Layers>], geometries: &mut Vec<Geometry>, seen: &mut Seen) -> Result<bool> {
    let list = r.ptr(drawable + 0x50)?.context("it has no detailed level")?;
    let models = r.ptr(list)?.context("its detailed level has no models")?;
    let (mut bones, mut moves) = (None, false);
    for m in 0..r.u16(list + 8)? as usize {
        let at = r.ptr(models + 8 * m)?.with_context(|| format!("model {m} is missing"))?;
        let bind = r.u32(at + 0x28)?;
        let (weighted, bone) = (bind >> 8 & 0xFF != 0, (bind >> 24) as usize);
        moves |= weighted || bone > 0;
        if bones.is_none() {
            bones = Some(yft::skeleton(r, drawable).context("its bones")?);
        }
        // one with weights has its vertices where they stand already
        let to = match bones.as_ref().map(|b| &b.world).filter(|w| !weighted && !(w.is_empty() && bone == 0)) {
            Some(world) => Some(world.get(bone).with_context(|| format!("model {m} follows bone {bone}, of {}", world.len()))?).filter(|to| **to != IDENTITY),
            None => None,
        };
        let count = r.u16(at + 0x10)? as usize;
        if count == 0 {
            continue;
        }
        let list = r.ptr(at + 8)?.with_context(|| format!("model {m} says it has {count} geometries and has no list of them"))?;
        let of = r.ptr(at + 0x20)?.with_context(|| format!("model {m} does not say which shaders its {count} geometries have"))?;
        ensure!(geometries.len() + count <= MOST_GEOMETRIES, "it has more than {MOST_GEOMETRIES} geometries");
        for g in 0..count {
            let read = r.ptr(list + 8 * g)?.context("it is missing").and_then(|o| {
                let mut read = geometry(r, o, r.u16(of + 2 * g)? as usize, seen)?;
                to.map_or(Ok(()), |to| yft::stand(&mut read, to))?;
                Ok((read, o))
            });
            let (mut read, o) = read.with_context(|| format!("model {m}, geometry {g}"))?;
            let of = layers.get(read.shader).with_context(|| format!("model {m}, geometry {g} has shader {}, of {}", read.shader, layers.len()))?;
            match of {
                Some(of) => {
                    let colours = part(r, o, 5, seen).with_context(|| format!("model {m}, geometry {g}"))?;
                    let parts = by_layer(read, colours.filter(|c| c.0 == 8 || c.0 == 9).map(|c| c.1), of);
                    geometries.extend(parts.into_iter().map(|g| Geometry { shader: g.shader + first, ..g }));
                }
                None => {
                    read.shader += first;
                    geometries.push(read);
                }
            }
        }
    }
    Ok(moves)
}

/// Which map each picture of a shader for ground is, None for one it does not have.
type Layers = [Option<usize>; 4];

/// Each shader's diffuse texture and normal map, by name, and its layers when it is one for GTA V's ground. Such a
/// shader has up to four of each instead of one. The first it has takes the shader's place, the others come after the last
/// shader. Then the shaders of the drawable at `drawable` themselves.
#[allow(clippy::type_complexity)]
fn shaders(r: &R, drawable: usize, names: &mut usize) -> Result<(Vec<(Option<String>, Option<String>)>, Vec<Option<Layers>>, Vec<Shader>)> {
    let one = ["DiffuseSampler", "BumpSampler"].map(joaat);
    let layer: [[u32; 2]; 4] = std::array::from_fn(|i| ["TextureSampler", "BumpSampler"].map(|n| joaat(&format!("{n}_layer{i}"))));
    let named = |s: &Shader, map: u32| s.textures.iter().rev().find(|t| t.0 == map).map(|t| t.1.clone());
    let all = shaders_of(r, drawable, |map| one.contains(&map) || layer.as_flattened().contains(&map), names)?;
    let mut maps: Vec<_> = all.iter().map(|s| (named(s, one[0]), named(s, one[1]))).collect();
    let mut layers = vec![None; all.len()];
    for (i, s) in all.iter().enumerate().filter(|&(_, s)| named(s, one[0]).is_none()) {
        let mut of: Layers = [None; 4];
        for (o, l) in of.iter_mut().zip(layer) {
            let Some(picture) = named(s, l[0]) else { continue };
            let map = (Some(picture), named(s, l[1]));
            if maps[i].0.is_none() {
                (maps[i], *o) = (map, Some(i));
            } else {
                *o = Some(maps.len());
                maps.push(map);
            }
        }
        layers[i] = maps[i].0.is_some().then_some(of);
    }
    Ok((maps, layers, all))
}

/// Ground of GTA V, one geometry for each of its pictures. The second colour of a corner says how much it has of each:
/// blue goes from the first picture to the second and from the third to the fourth, green from those two to these. A prop
/// has one picture, so each triangle gets the one it has most of.
fn by_layer(g: Geometry, colours: Option<Vec<&[u8]>>, of: &Layers) -> Vec<Geometry> {
    let share = |v: u32| {
        let [green, blue] = colours.as_ref().map_or([0; 2], |c| [1, 2].map(|k| u32::from(c[v as usize][k])));
        [(255 - green) * (255 - blue), (255 - green) * blue, green * (255 - blue), green * blue]
    };
    let mut parts: [Vec<u32>; 4] = Default::default();
    for t in g.indices.chunks_exact(3) {
        let l = [share(t[0]), share(t[1]), share(t[2])];
        let has = |k: &usize| l.iter().map(|s| s[*k]).sum::<u32>();
        // the first of two that are the same
        let most = (0..4).rev().filter(|k| of[*k].is_some()).max_by_key(has).unwrap_or(0);
        parts[most].extend(t);
    }
    let own = |(k, corners): (usize, Vec<u32>)| {
        let (mut new, mut old) = (HashMap::new(), Vec::new());
        let indices = corners.iter().map(|&v| *new.entry(v).or_insert_with(|| {
            old.push(v as usize);
            old.len() as u32 - 1
        })).collect();
        Geometry {
            positions: old.iter().map(|&v| g.positions[v]).collect(),
            uvs: g.uvs.as_ref().map(|l| old.iter().map(|&v| l[v]).collect()),
            normals: if g.normals.is_empty() { Vec::new() } else { old.iter().map(|&v| g.normals[v]).collect() },
            more_uvs: Vec::new(),
            shader: of[k].unwrap_or(g.shader),
            joints: Vec::new(),
            weights: Vec::new(),
            indices,
        }
    };
    parts.into_iter().enumerate().filter(|p| !p.1.is_empty()).map(own).collect()
}

/// The shaders of the drawable at `drawable`, with the textures of the parameters whose names' joaat `want` takes.
/// `used` counts what the names take, over all the drawables of a file.
pub(crate) fn shaders_of(r: &R, drawable: usize, want: impl Fn(u32) -> bool, used: &mut usize) -> Result<Vec<Shader>> {
    let Some(group) = r.ptr(drawable + 0x10)? else { return Ok(Vec::new()) };
    let Some(list) = r.ptr(group + 0x10)? else { return Ok(Vec::new()) };
    let colour = joaat("matDiffuseColor");
    let mut one = |i: usize| -> Result<_> {
        let s = r.ptr(list + 8 * i)?.context("it is missing")?;
        let n = r.u8(s + 0x10)? as usize;
        let mut out = Shader { name: r.u32(s + 8)?, bucket: r.u8(s + 0x11)?, textures: Vec::new(), body: false };
        let Some(at) = r.ptr(s)? else { return Ok(out) };
        let vectors: usize = (0..n).map(|k| r.u8(at + 16 * k).map(usize::from)).sum::<Result<_>>()?;
        for k in 0..n {
            let named = r.u32(at + 16 * n + 16 * vectors + 4 * k);
            if r.u8(at + 16 * k)? != 0 {
                // 2 and then the number of one of the car's colours, or a colour of its own. One that can't be read is none
                let number = |i: usize| r.ptr(at + 16 * k + 8).ok().flatten().and_then(|o| r.u32(o + 4 * i).ok()).map(f32::from_bits);
                out.body |= named.is_ok_and(|n| n == colour) && number(0) == Some(2.0) && number(1) == Some(1.0);
                continue;
            }
            let named = named?;
            if !want(named) {
                continue;
            }
            if let Some(t) = r.ptr(at + 16 * k + 8)? {
                let Some(name) = r.ptr(t + 0x28)?.map(|o| text(r, o)) else { continue };
                // the text and what keeping it takes
                *used += name.len() + 64;
                ensure!(*used <= MOST_NAMES, "the shaders name the same textures over and over");
                out.textures.push((named, name));
            }
        }
        Ok(out)
    };
    (0..r.u16(group + 0x18)? as usize).map(|i| one(i).with_context(|| format!("shader {i}"))).collect()
}

/// The text at `o`, up to 255 bytes of it. A control character becomes a `?`, as in src/ytd.rs: names are printed.
pub(crate) fn text(r: &R, o: usize) -> String {
    String::from_utf8_lossy(r.d[o..].iter().take(255).take_while(|&&b| b != 0).copied().collect::<Vec<u8>>().as_slice()).replace(char::is_control, "?")
}

/// Where each part of a vertex is and its type, and the bytes a vertex takes.
#[allow(clippy::type_complexity)]
pub(crate) fn layout(flags: u32, types: u64) -> Result<([Option<(usize, u8)>; 16], usize)> {
    let (mut parts, mut at) = ([None; 16], 0);
    for (k, part) in parts.iter_mut().enumerate().filter(|(k, _)| flags >> k & 1 == 1) {
        let t = (types >> (4 * k) & 15) as u8;
        *part = Some((at, t));
        at += match t {
            1 | 2 | 8 | 9 | 10 => 4,
            3 | 5 => 8,
            6 => 12,
            7 => 16,
            _ => bail!("part {k} of its vertices has type {t}, which vicerpf does not know"),
        };
    }
    Ok((parts, at))
}

pub(crate) fn geometry(r: &R, o: usize, shader: usize, seen: &mut Seen) -> Result<Geometry> {
    let vb = r.ptr(o + 0x18)?.context("it has no vertices")?;
    let ib = r.ptr(o + 0x38)?.context("it has no triangles")?;
    let (stride, n) = (r.u16(vb + 8)? as usize, r.u32(vb + 0x18)? as usize);
    let data = match r.ptr(vb + 0x10)? {
        Some(at) => at,
        None => r.ptr(vb + 0x20)?.context("its vertices are missing")?,
    };
    let decl = r.ptr(vb + 0x30)?.context("its vertices have no layout")?;
    let flags = r.u32(decl)?;
    let (parts, size) = layout(flags, r.u32(decl + 8)? as u64 | (r.u32(decl + 12)? as u64) << 32)?;
    ensure!(size == stride, "its vertices take {stride} bytes each, and their layout says {size}");
    let count = r.u32(o + 0x58)? as usize;
    let numbers = r.ptr(ib + 0x10)?.context("its triangles are missing")?;
    ensure!(count % 3 == 0, "{count} corners are not whole triangles");
    let (vertices, indices) = (r.bytes(data, n * stride)?, r.bytes(numbers, 2 * count)?);
    seen.parts |= flags;
    seen.spend(r, vertices.len() + indices.len())?;
    // where a part is, and whether it is of the smaller of the types it can be
    let floats = |k: usize, want: u8, small: Option<u8>, what: &str| -> Result<Option<(usize, bool)>> {
        let Some((at, t)) = parts[k] else { return Ok(None) };
        ensure!(t == want || Some(t) == small, "its {what} are of type {t}, and vicerpf reads type {want}{}", small.map_or(String::new(), |s| format!(" or {s}")));
        Ok(Some((at, t != want)))
    };
    let f = |v: &[u8], at: usize| f32::from_le_bytes(v[at..at + 4].try_into().unwrap());
    let f3 = |at: usize| vertices.chunks_exact(stride).map(|v| [f(v, at), f(v, at + 4), f(v, at + 8)]).collect::<Vec<_>>();
    let position = floats(0, 6, None, "positions")?.context("its vertices have no position")?.0;
    // cloth has the small ones: a normal is 3 signed bytes and one that is 0, texture coordinates are half floats
    let normals = floats(3, 6, Some(10), "normals")?.map(|(at, small)| match small {
        true => vertices.chunks_exact(stride).map(|v| [0, 1, 2].map(|k| (v[at + k] as i8 as f32 / 127.0).max(-1.0))).collect(),
        false => f3(at),
    }).unwrap_or_default();
    let h = |v: &[u8], at: usize| f16_to_f32(u16::from_le_bytes([v[at], v[at + 1]]));
    let uvs = floats(6, 5, Some(1), "texture coordinates")?.map(|(at, small)| {
        vertices.chunks_exact(stride).map(|v| if small { [h(v, at), h(v, at + 2)] } else { [f(v, at), f(v, at + 4)] }).collect()
    });
    let indices: Vec<u32> = indices.chunks_exact(2).map(|i| u16::from_le_bytes([i[0], i[1]]) as u32).collect();
    ensure!(indices.iter().all(|&i| (i as usize) < n), "a triangle names a vertex past the {n}");
    let positions = f3(position);
    ensure!(positions.iter().flatten().all(|c| c.is_finite()), "a position is not a number");
    Ok(Geometry { positions, uvs, more_uvs: Vec::new(), normals, indices, shader, joints: Vec::new(), weights: Vec::new() })
}

/// Part `k` of each vertex of a geometry `geometry` has read: its type, and the vertex from there on. None when it has none.
#[allow(clippy::type_complexity)]
fn part<'a>(r: &'a R, o: usize, k: usize, seen: &mut Seen) -> Result<Option<(u8, Vec<&'a [u8]>)>> {
    let vb = r.ptr(o + 0x18)?.context("it has no vertices")?;
    let (stride, n) = (r.u16(vb + 8)? as usize, r.u32(vb + 0x18)? as usize);
    let data = match r.ptr(vb + 0x10)? {
        Some(at) => at,
        None => r.ptr(vb + 0x20)?.context("its vertices are missing")?,
    };
    let decl = r.ptr(vb + 0x30)?.context("its vertices have no layout")?;
    let (parts, size) = layout(r.u32(decl)?, r.u32(decl + 8)? as u64 | (r.u32(decl + 12)? as u64) << 32)?;
    ensure!(size == stride, "its vertices take {stride} bytes each, and their layout says {size}");
    let Some((at, t)) = parts[k] else { return Ok(None) };
    let vertices = r.bytes(data, n * stride)?;
    seen.spend(r, vertices.len())?;
    Ok(Some((t, vertices.chunks_exact(stride).map(|v| &v[at..]).collect())))
}

/// The second set of texture coordinates of a geometry `geometry` has read, None when it has none.
pub(crate) fn second_uvs(r: &R, o: usize, seen: &mut Seen) -> Result<Option<Vec<[f32; 2]>>> {
    let Some((5, l)) = part(r, o, 7, seen)? else { return Ok(None) };
    let f = |v: &[u8], at: usize| f32::from_le_bytes(v[at..at + 4].try_into().unwrap());
    Ok(Some(l.into_iter().map(|v| [f(v, 0), f(v, 4)]).collect()))
}

/// The last byte of the first colour of each vertex, None when they have no colour. On a car's lamps it says which lamp
/// the vertex belongs to.
pub(crate) fn colour_ends(r: &R, o: usize, seen: &mut Seen) -> Result<Option<Vec<u8>>> {
    let Some((8..=10, l)) = part(r, o, 4, seen)? else { return Ok(None) };
    Ok(Some(l.into_iter().map(|v| v[3]).collect()))
}

impl Collision {
    /// Counts `n` more bytes read. Shapes can point at the same ones, so a small file could keep us reading for days.
    fn spend(&mut self, r: &R, n: usize) -> Result<()> {
        self.used += n;
        ensure!(self.used <= r.d.len() + MOST_SHARED, "its shapes use the same parts of the file over and over");
        Ok(())
    }
}

fn shape(r: &R, o: usize, m: &[f32; 16], depth: usize, out: &mut Collision) -> Result<()> {
    ensure!(depth < 16, "shapes nested deeper than 16");
    out.spend(r, 0x80)?;
    let kind = r.u8(o + 0x10)?;
    match kind {
        10 => {
            let count = r.u16(o + 0xA0)? as usize;
            if count == 0 {
                return Ok(());
            }
            let children = r.ptr(o + 0x70)?.with_context(|| format!("a shape says it holds {count} others and has no list of them"))?;
            let matrices = r.ptr(o + 0x78)?;
            out.spend(r, (8 + 64) * count)?;
            for i in 0..count {
                let Some(c) = r.ptr(children + 8 * i)? else { continue };
                let mut own = IDENTITY;
                if let Some(at) = matrices {
                    for (k, f) in own.iter_mut().enumerate() {
                        *f = r.f32(at + 64 * i + 4 * k)?;
                    }
                }
                shape(r, c, &then(&own, m), depth + 1, out)?;
            }
        }
        4 | 8 => mesh(r, o, m, out)?,
        _ => {
            let kind = match kind { 0 => "sphere", 1 => "capsule", 3 => "box", 12 => "disc", 13 => "cylinder", 15 => "cloth", k => bail!("a shape of kind {k}, which vicerpf does not know") };
            *out.left.entry(kind).or_default() += 1;
        }
    }
    Ok(())
}

fn mesh(r: &R, o: usize, m: &[f32; 16], out: &mut Collision) -> Result<()> {
    let (nv, np) = (r.u32(o + 0xD0)? as usize, r.u32(o + 0xD4)? as usize);
    let (scale, offset) = (r.f3(o + 0x90)?, r.f3(o + 0xA0)?);
    let list = |at: usize, n: usize, what: &str| -> Result<usize> {
        let p = r.ptr(o + at)?;
        ensure!(n == 0 || p.is_some(), "a mesh says it has {n} {what} and has no list of them");
        Ok(p.unwrap_or(0))
    };
    let (vertices, primitives) = (list(0xB0, nv, "vertices")?, list(0x88, np, "primitives")?);
    let (materials, index) = (r.ptr(o + 0xF0)?, r.ptr(o + 0x118)?);
    let first = out.positions.len();
    let (vertices, primitives) = (r.bytes(vertices, 6 * nv)?, r.bytes(primitives, 16 * np)?);
    out.spend(r, vertices.len() + primitives.len())?;
    out.positions.extend(vertices.chunks_exact(6).map(|v| place(m, std::array::from_fn(|k| i16::from_le_bytes([v[2 * k], v[2 * k + 1]]) as f32 * scale[k] + offset[k]))));
    ensure!(out.positions[first..].iter().flatten().all(|c| c.is_finite()), "a position is not a number");
    for (i, p) in primitives.chunks_exact(16).enumerate() {
        let kind = match p[0] & 7 {
            0 => {
                let t = [4, 6, 8].map(|k| (u16::from_le_bytes([p[k], p[k + 1]]) & 0x7FFF) as usize);
                ensure!(t.iter().all(|&v| v < nv), "triangle {i} names a vertex past the {nv}");
                let material = match (materials, index) {
                    (Some(list), Some(index)) => r.u8(list + 8 * r.u8(index + i)? as usize)?,
                    _ => 0,
                };
                out.triangles.push((t.map(|v| (first + v) as u32), material));
                continue;
            }
            1 => "sphere",
            2 => "capsule",
            3 => "box",
            4 => "cylinder",
            k => bail!("primitive {i} is of type {k}, not 0 to 4"),
        };
        *out.left.entry(kind).or_default() += 1;
    }
    Ok(())
}

impl Collision {
    /// The triangles as a drawable, one geometry a material, whose number is the shader's.
    fn drawable(&self, name: &str) -> Drawable {
        let mut by: BTreeMap<u8, Vec<u32>> = BTreeMap::new();
        for (t, m) in &self.triangles {
            by.entry(*m).or_default().extend(t);
        }
        let geometry = |(m, corners): (u8, Vec<u32>)| {
            // only the vertices its triangles use
            let (mut slot, mut positions) = (HashMap::new(), Vec::new());
            let indices = corners.iter().map(|&c| *slot.entry(c).or_insert_with(|| {
                positions.push(self.positions[c as usize]);
                positions.len() as u32 - 1
            })).collect();
            Geometry { positions, uvs: None, more_uvs: Vec::new(), normals: Vec::new(), indices, shader: m as usize, joints: Vec::new(), weights: Vec::new() }
        };
        Drawable { geometries: by.into_iter().map(geometry).collect(), diffuse: vec![None; 256], bump: Vec::new(), bones: Vec::new(), name: name.to_string() }
    }
}

/// What came of the textures the model's shaders name.
#[derive(Default)]
struct Textures {
    /// Written into the glTF.
    written: usize,
    /// Names whose pixels are not in the `.ydr`.
    away: Vec<String>,
    /// Inside, but not in the glTF, with why.
    left: Vec<(String, String)>,
    /// Geometries whose shader names no diffuse texture.
    bare: usize,
}

/// The model as glTF binary with its textures, which are in the blocks `v` and `p` of its `.ydr`.
fn with_textures(m: &Model, name: &str, v: &[u8], p: &[u8]) -> Result<(Vec<u8>, Textures)> {
    let (inside, left) = ytd::inside(v, p).context("its textures")?;
    let mut out = Textures { left, ..Default::default() };
    let (mut written, mut failed) = (BTreeSet::new(), BTreeMap::new());
    let of: HashMap<u64, usize> = inside.iter().enumerate().map(|(i, t)| (joaat(&t.name) as u64, i)).collect();
    let glb = model::glb_gta5(name, std::slice::from_ref(&m.drawable), &mut |h| {
        let i = *of.get(&h)?;
        match ytd::as_png(&inside[i]) {
            Ok(png) => {
                written.insert(i);
                Some(png)
            }
            Err(why) => {
                failed.insert(i, why);
                None
            }
        }
    })?;
    out.written = written.len();
    for (i, t) in inside.iter().enumerate().filter(|(i, _)| !written.contains(i)) {
        let why = failed.remove(&i).unwrap_or_else(|| "no geometry has it as its diffuse texture or normal map".to_string());
        out.left.push((t.name.clone(), why));
    }
    let known: BTreeSet<u32> = inside.iter().map(|t| &t.name).chain(out.left.iter().map(|l| &l.0)).map(|n| joaat(n)).collect();
    let used: BTreeSet<usize> = m.drawable.geometries.iter().filter(|g| !g.positions.is_empty()).map(|g| g.shader).collect();
    let names: BTreeSet<&String> = used.iter().flat_map(|&s| [&m.maps[s].0, &m.maps[s].1]).flatten().collect();
    out.away = names.into_iter().filter(|n| !known.contains(&joaat(n))).cloned().collect();
    out.bare = m.drawable.geometries.iter().filter(|g| !g.positions.is_empty() && m.maps[g.shader].0.is_none()).count();
    Ok((glb, out))
}

/// Writes the files, none of which may be there. When one fails, those before it are taken away again.
pub(crate) fn write_new(files: &[(&Path, Vec<u8>)]) -> Result<()> {
    let mut made = Vec::new();
    let all = files.iter().try_for_each(|(to, bytes)| {
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir).with_context(|| dir.display().to_string())?;
        }
        let mut f = std::fs::File::create_new(to).with_context(|| to.display().to_string())?;
        made.push(*to);
        f.write_all(bytes).with_context(|| to.display().to_string())
    });
    if all.is_err() {
        for p in made {
            let _ = std::fs::remove_file(p);
        }
    }
    all
}

/// `vicerpf gta5 model`: writes the glTF, and the collision's when asked, and says what was left out.
pub fn print(ydr: &Path, out: &Path, collision: Option<&Path>, json: bool) -> Result<()> {
    let shown = || ydr.display().to_string();
    let bytes = std::fs::read(ydr).with_context(shown)?;
    let name = ydr.file_stem().context("no file name")?.to_string_lossy();
    let m = read(&bytes, &name).with_context(shown)?;
    for o in [Some(out), collision].into_iter().flatten() {
        ensure!(o.extension().is_some_and(|e| e.eq_ignore_ascii_case("glb")), "{}: give the .glb file to write", o.display());
        ensure!(!o.exists(), "{} is there already: give another name", o.display());
    }
    let others: Vec<String> = m.collision.left.iter().map(|(kind, n)| format!("{n} of kind {kind}")).collect();
    let others = if others.is_empty() { String::new() } else { format!(", only shapes vicerpf does not convert yet ({})", others.join(", ")) };
    ensure!(collision.is_none() || !m.collision.triangles.is_empty(), "{} has no triangles of collision inside{others}: leave out --collision", ydr.display());
    let (v, p) = ytd::blocks(&bytes)?;
    let (glb, t) = with_textures(&m, &name, &v, &p).with_context(shown)?;
    let mut files = vec![(out, glb)];
    if let Some(to) = collision {
        files.push((to, model::glb(&name, &[m.collision.drawable(&name)], &mut |_| None)?));
    }
    write_new(&files)?;
    let count = |f: fn(&Geometry) -> usize| m.drawable.geometries.iter().map(f).sum::<usize>();
    let (vertices, triangles, geometries) = (count(|g| g.positions.len()), count(|g| g.indices.len() / 3), m.drawable.geometries.len());
    let left: Vec<_> = t.left.iter().chain(&m.left).collect();
    let mut materials: BTreeMap<u8, usize> = BTreeMap::new();
    for (_, k) in &m.collision.triangles {
        *materials.entry(*k).or_default() += 1;
    }
    if json {
        println!("{}", serde_json::json!({ "file": crate::shown(out), "geometries": geometries, "vertices": vertices, "triangles": triangles, "textures": t.written,
            "textures_elsewhere": t.away, "geometries_without_texture": t.bare, "left_out": left.iter().map(|(n, why)| serde_json::json!({ "name": n, "why": why })).collect::<Vec<_>>(),
            "collision": { "file": collision.map(crate::shown), "triangles": m.collision.triangles.len(), "materials": materials, "not_converted": m.collision.left } }));
        return Ok(());
    }
    println!("{}: {triangles} triangles, {vertices} vertices, {geometries} geometries, {} textures", out.display(), t.written);
    for n in &t.away {
        println!("  {n}: its pixels are not in the .ydr, look for a .ytd that has it");
    }
    if t.bare > 0 {
        println!("  {} geometries have a shader that names no diffuse texture", t.bare);
    }
    for (n, why) in left {
        println!("  left out: {n}: {why}");
    }
    if !m.collision.triangles.is_empty() {
        let each: Vec<String> = materials.iter().map(|(k, n)| format!("{n} of material {k}")).collect();
        println!("collision: {} triangles ({}){}", m.collision.triangles.len(), each.join(", "), collision.map_or(", --collision writes them".to_string(), |c| format!(", in {}", c.display())));
    }
    for (kind, n) in &m.collision.left {
        println!("  left out: {n} collision shapes of kind {kind}");
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn put(v: &mut [u8], o: usize, b: &[u8]) {
        v[o..o + b.len()].copy_from_slice(b);
    }

    pub(crate) fn add(v: &mut Vec<u8>, b: &[u8]) -> usize {
        v.resize(v.len().next_multiple_of(16), 0);
        v.extend(b);
        v.len() - b.len()
    }

    pub(crate) fn ptr(o: usize) -> [u8; 8] {
        (0x5000_0000 + o as u64).to_le_bytes()
    }

    pub(crate) fn floats(f: &[f32]) -> Vec<u8> {
        f.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    /// Shaders that are all the same one, its 255 parameters all the same texture.
    #[test]
    fn shared_texture_names_are_refused() {
        let mut v = vec![0; 0x20];
        let name = add(&mut v, &[&[b'a'; 255][..], &[0]].concat());
        let t = add(&mut v, &[0; 0x90]);
        put(&mut v, t + 0x28, &ptr(name));
        let parameters: Vec<u8> = (0..255).flat_map(|_| [[0; 8], ptr(t)].concat()).chain((0..255).flat_map(|_| joaat("DiffuseSampler").to_le_bytes())).collect();
        let at = add(&mut v, &parameters);
        let s = add(&mut v, &[0; 0x20]);
        put(&mut v, s, &ptr(at));
        v[s + 0x10] = 255;
        let list = add(&mut v, &ptr(s).repeat(0xFFFF));
        let group = add(&mut v, &[0; 0x20]);
        put(&mut v, group + 0x10, &ptr(list));
        put(&mut v, 0x10, &ptr(group));
        for (n, good) in [(20u16, true), (0xFFFF, false)] {
            put(&mut v, group + 0x18, &n.to_le_bytes());
            match shaders(&R { d: &v, virt: v.len() }, 0, &mut 0) {
                Ok((all, ..)) => assert!(good && all.len() == 20 && all[19] == (Some("a".repeat(255)), None)),
                Err(e) => assert!(!good && format!("{e:#}").contains("name the same textures over and over")),
            }
        }
    }

    /// A shape that holds `children`, each with its matrix.
    fn composite(v: &mut Vec<u8>, children: &[usize], matrices: &[[f32; 16]]) -> usize {
        let list = add(v, &children.iter().flat_map(|&c| ptr(c)).collect::<Vec<u8>>());
        let matrices = add(v, &floats(&matrices.concat()));
        let o = add(v, &[0; 0xB0]);
        v[o + 0x10] = 10;
        put(v, o + 0x70, &ptr(list));
        put(v, o + 0x78, &ptr(matrices));
        put(v, o + 0xA0, &(children.len() as u16).to_le_bytes());
        o
    }

    /// A `.ydr` made here: a square of two triangles on a shader with the texture inside and a square on one whose
    /// texture is not, a second set of collision shapes under a matrix, and the pixels of the texture.
    fn made() -> (Vec<u8>, Vec<u8>) {
        let (mut v, mut p) = (vec![0u8; 0x100], Vec::new());
        // the textures, 16 x 16 and one colour: A8R8G8B8, a format that is not converted, and one no shader names
        let mut textures = [(&b"Planks\0"[..], 21), (b"odd\0", u32::from_le_bytes(*b"ATI2")), (b"spare\0", 21), (b"far_away\0", 0), (b"far_\x1bbump\0", 0)].map(|(name, format)| {
            let name = add(&mut v, name);
            let t = add(&mut v, &[0; 0x90]);
            put(&mut v, t + 0x28, &ptr(name));
            put(&mut v, t + 0x50, &[16u16, 16, 1, 64].map(u16::to_le_bytes).concat());
            put(&mut v, t + 0x58, &format.to_le_bytes());
            v[t + 0x5D] = 1;
            put(&mut v, t + 0x70, &0x6000_0000u64.to_le_bytes());
            t
        });
        p.extend([10u8, 20, 30, 255].repeat(256));
        // the last two are only named
        let list = add(&mut v, &textures.map(ptr)[..3].concat());
        let dictionary = add(&mut v, &[0; 0x40]);
        put(&mut v, dictionary + 0x30, &ptr(list));
        put(&mut v, dictionary + 0x38, &3u16.to_le_bytes());
        textures.swap(2, 3);
        // two shaders: a parameter of two vectors, then the diffuse texture and the normal map
        let shaders = [[textures[0], textures[1]], [textures[2], textures[4]]].map(|t| {
            let at = add(&mut v, &[0; 16 * 3 + 16 * 2 + 12]);
            v[at] = 2;
            put(&mut v, at + 8, &ptr(at + 48));
            put(&mut v, at + 24, &ptr(t[0]));
            put(&mut v, at + 40, &ptr(t[1]));
            put(&mut v, at + 80, &["hardAlphaBlend", "DiffuseSampler", "BumpSampler"].map(joaat).map(u32::to_le_bytes).concat());
            let s = add(&mut v, &[0; 0x20]);
            put(&mut v, s, &ptr(at));
            v[s + 0x10] = 3;
            s
        });
        let list = add(&mut v, &shaders.map(ptr).concat());
        let group = add(&mut v, &[0; 0x20]);
        put(&mut v, group + 8, &ptr(dictionary));
        put(&mut v, group + 0x10, &ptr(list));
        put(&mut v, group + 0x18, &2u16.to_le_bytes());
        put(&mut v, 0x10, &ptr(group));
        // two geometries: position, normal, colour, texture coordinates; the second's vertices are at +0x20
        let geometries = [0x10, 0x20].map(|at| {
            let mut data = Vec::new();
            for (x, y) in [(0.0, 0.0), (2.0, 0.0), (2.0, 3.0), (0.0, 3.0)] {
                data.extend(floats(&[x, y, at as f32, 0.0, 0.0, 1.0]));
                data.extend([255; 4]);
                data.extend(floats(&[x / 2.0, y / 3.0]));
            }
            let data = add(&mut v, &data);
            let decl = add(&mut v, &[&0x59u32.to_le_bytes()[..], &36u32.to_le_bytes(), &0x7755_5555_5599_6996u64.to_le_bytes()].concat());
            let vb = add(&mut v, &[0; 0x40]);
            put(&mut v, vb + 8, &36u16.to_le_bytes());
            put(&mut v, vb + at, &ptr(data));
            put(&mut v, vb + 0x18, &4u32.to_le_bytes());
            put(&mut v, vb + 0x30, &ptr(decl));
            let numbers = add(&mut v, &[0u16, 1, 2, 0, 2, 3].map(u16::to_le_bytes).concat());
            let ib = add(&mut v, &[0; 0x20]);
            put(&mut v, ib + 8, &6u32.to_le_bytes());
            put(&mut v, ib + 0x10, &ptr(numbers));
            let g = add(&mut v, &[0; 0x70]);
            put(&mut v, g + 0x18, &ptr(vb));
            put(&mut v, g + 0x38, &ptr(ib));
            put(&mut v, g + 0x58, &[6u32, 2].map(u32::to_le_bytes).concat());
            g
        });
        let list = add(&mut v, &geometries.map(ptr).concat());
        let of = add(&mut v, &[1u16, 0].map(u16::to_le_bytes).concat());
        let model = add(&mut v, &[0; 0x30]);
        put(&mut v, model + 8, &ptr(list));
        put(&mut v, model + 0x10, &2u16.to_le_bytes());
        put(&mut v, model + 0x20, &ptr(of));
        let list = add(&mut v, &ptr(model));
        let level = add(&mut v, &[&ptr(list)[..], &1u64.to_le_bytes()].concat());
        put(&mut v, 0x50, &ptr(level));
        // collision: a mesh of a triangle and a sphere, moved by its matrix, and a box beside it
        let mesh = add(&mut v, &[0; 0x150]);
        v[mesh + 0x10] = 8;
        put(&mut v, mesh + 0x90, &floats(&[0.5, 0.5, 0.5]));
        put(&mut v, mesh + 0xA0, &floats(&[1.0, 2.0, 3.0]));
        put(&mut v, mesh + 0xD0, &[3u32, 2].map(u32::to_le_bytes).concat());
        let primitives = add(&mut v, &[0; 32]);
        // a triangle's area with its low 3 bits clear, and corner 2 with the flag bit
        put(&mut v, primitives, &0x3F80_0008u32.to_le_bytes());
        put(&mut v, primitives + 4, &[0u16, 1, 0x8002].map(u16::to_le_bytes).concat());
        v[primitives + 16] = 1;
        let corners = add(&mut v, &[0i16, 0, 0, 4, 0, 0, 0, -6, 0].map(i16::to_le_bytes).concat());
        let materials = add(&mut v, &[0x0010_0007u64, 0x38].map(u64::to_le_bytes).concat());
        let index = add(&mut v, &[1, 0]);
        for (at, to) in [(0x88, primitives), (0xB0, corners), (0xF0, materials), (0x118, index)] {
            put(&mut v, mesh + at, &ptr(to));
        }
        v[mesh + 0x120] = 2;
        let cube = add(&mut v, &[0; 0x80]);
        v[cube + 0x10] = 3;
        // the files have any number in a matrix's fourth column
        let moved = [1.0, 0.0, 0.0, f32::NAN, 0.0, 1.0, 0.0, f32::NAN, 0.0, 0.0, 1.0, f32::NAN, 100.0, 0.0, 0.0, f32::NAN];
        let root = composite(&mut v, &[mesh, cube], &[moved; 2]);
        put(&mut v, 0xC8, &ptr(root));
        // four lights, one of them nowhere, and one on a bone that is turned half round and 10 m up
        let lights: Vec<u8> = [1.0, 2.0, f32::NAN, 4.0].iter().flat_map(|x| [&[0; 8][..], &floats(&[*x, 5.0, 6.0]), &[0; LIGHT - 20]].concat()).collect();
        let lights = add(&mut v, &lights);
        put(&mut v, lights + LIGHT + 0x24, &77u16.to_le_bytes());
        let bones = add(&mut v, &[0; 0x50 * 2]);
        put(&mut v, bones + 0x32, &(-1i16).to_le_bytes());
        put(&mut v, bones + 0x50, &floats(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 10.0]));
        put(&mut v, bones + 0x50 + 0x44, &77u16.to_le_bytes());
        let skeleton = add(&mut v, &[0; 0x60]);
        put(&mut v, skeleton + 0x20, &ptr(bones));
        put(&mut v, skeleton + 0x5E, &2u16.to_le_bytes());
        put(&mut v, 0x18, &ptr(skeleton));
        put(&mut v, 0xB0, &ptr(lights));
        put(&mut v, 0xB8, &4u16.to_le_bytes());
        (v, p)
    }

    /// The model, both textures' names and the collision come out where the file has them.
    #[test]
    fn a_ydr_gives_its_model_and_collision() {
        let (v, p) = made();
        let m = read(&ytd::resource(YDR, v, p), "bridge").unwrap();
        let g = &m.drawable.geometries;
        assert_eq!(g.iter().map(|g| (g.shader, g.positions.len(), g.indices.clone())).collect::<Vec<_>>(), [(1, 4, vec![0, 1, 2, 0, 2, 3]), (0, 4, vec![0, 1, 2, 0, 2, 3])]);
        assert_eq!((g[1].positions[2], g[1].normals[2], g[1].uvs.as_ref().unwrap()[2]), ([2.0, 3.0, 32.0], [0.0, 0.0, 1.0], [1.0, 1.0]));
        assert_eq!(m.maps, [("Planks", "odd"), ("far_away", "far_?bump")].map(|(a, b)| (Some(a.to_string()), Some(b.to_string()))));
        assert_eq!(m.left.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["vertex colours", "lights (4)"]);
        assert_eq!(m.lights, [[1.0, 5.0, 6.0], [-2.0, -5.0, 16.0], [4.0, 5.0, 6.0]]);
        let c = &m.collision;
        assert_eq!(c.positions, [[101.0, 2.0, 3.0], [103.0, 2.0, 3.0], [101.0, -1.0, 3.0]]);
        assert_eq!(c.triangles, [([0, 1, 2], 0x38)]);
        assert_eq!(c.left, BTreeMap::from([("box", 1), ("sphere", 1)]));
    }

    /// A model that moves with bones comes out as it stands: one with weights is where the file has it, one that follows a
    /// bone is where the bone is.
    #[test]
    fn a_model_with_bones_stands_still() {
        let (mut v, p) = made();
        // a normal that is a little short, as many are in GTA V's files
        let corner = floats(&[2.0, 3.0, 32.0, 0.0, 0.0, 1.0]);
        let short = (0..v.len()).find(|&o| v[o..].starts_with(&corner)).unwrap() + 20;
        put(&mut v, short, &0.998_f32.to_le_bytes());
        let r = R { d: &v, virt: v.len() };
        let model = [0x50, 0, 0].iter().fold(0, |o, k| r.ptr(o + k).unwrap().unwrap());
        let of = |bind: u32| {
            let mut v = v.clone();
            put(&mut v, model + 0x28, &bind.to_le_bytes());
            let m = read(&ytd::resource(YDR, v, p.clone()), "x").unwrap();
            (m.drawable.geometries[1].positions[2], m.drawable.geometries[1].normals[2], m.left.iter().any(|l| l.0.contains("bones")))
        };
        assert_eq!(of(0), ([2.0, 3.0, 32.0], [0.0, 0.0, 0.998], false));
        assert_eq!(of(0x100), ([2.0, 3.0, 32.0], [0.0, 0.0, 0.998], true));
        assert_eq!(of(0x0100_0000), ([-2.0, -3.0, 42.0], [0.0, 0.0, 1.0], true));
    }

    /// GTA V's ground has a picture per layer, and a triangle gets the one its corners have most of.
    #[test]
    fn ground_gets_the_picture_it_has_most_of() {
        let (mut v, p) = made();
        let swap = |v: &mut Vec<u8>, from: &[u8], to: &[u8]| {
            let l: Vec<usize> = (0..=v.len() - from.len()).filter(|&at| v[at..].starts_with(from)).collect();
            assert_eq!(l.len(), 2);
            for at in l {
                put(v, at, to);
            }
        };
        for (from, to) in [("DiffuseSampler", "TextureSampler_layer1"), ("BumpSampler", "TextureSampler_layer3")] {
            swap(&mut v, &joaat(from).to_le_bytes(), &joaat(to).to_le_bytes());
        }
        let colours = |v: &mut Vec<u8>, l: [[u8; 2]; 4]| {
            for (at, (x, y)) in [16.0_f32, 32.0].iter().flat_map(|z| [(0.0, 0.0), (2.0, 0.0), (2.0, 3.0), (0.0, 3.0)].map(|c| (*z, c))) {
                let corner = floats(&[x, y, at, 0.0, 0.0, 1.0]);
                let o = (0..v.len()).find(|&o| v[o..].starts_with(&corner)).unwrap();
                let [green, blue] = l[[(0.0, 0.0), (2.0, 0.0), (2.0, 3.0), (0.0, 3.0)].iter().position(|c| *c == (x, y)).unwrap()];
                put(v, o + 24, &[0, green, blue, 255]);
            }
        };
        let of = |v: &[u8]| {
            let m = read(&ytd::resource(YDR, v.to_vec(), p.clone()), "x").unwrap();
            m.drawable.geometries.iter().map(|g| (m.maps[g.shader].0.clone().unwrap(), g.positions.clone(), g.indices.clone())).collect::<Vec<_>>()
        };
        let [a, b, c, d] = [[0.0, 0.0, 32.0], [2.0, 0.0, 32.0], [2.0, 3.0, 32.0], [0.0, 3.0, 32.0]];
        // without the second colour all of it is the first picture there is
        let l = of(&v);
        assert_eq!((l.len(), &l[1]), (2, &("Planks".to_string(), vec![a, b, c, d], vec![0, 1, 2, 0, 2, 3])));
        // the colours are the second ones now. The first and the third corner are in both triangles
        swap(&mut v, &[0x59u32, 36].map(u32::to_le_bytes).concat(), &0x69u32.to_le_bytes());
        colours(&mut v, [[0, 255], [0, 255], [255, 255], [255, 255]]);
        let l = of(&v);
        assert_eq!(l.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["far_away", "far_?bump", "Planks", "odd"]);
        assert_eq!((&l[2].1, &l[2].2, &l[3].1, &l[3].2), (&vec![a, b, c], &vec![0, 1, 2], &vec![a, c, d], &vec![0, 1, 2]));
        // green alone is the third picture, which this one has not
        colours(&mut v, [[255, 100]; 4]);
        assert_eq!(of(&v).iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["far_?bump", "odd"]);
        colours(&mut v, [[100, 255]; 4]);
        assert_eq!(of(&v).iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["far_away", "Planks"]);
        // the ground of a second part has that part's own pictures, which come after the first part's
        let r = R { d: &v, virt: v.len() };
        let mut twice = yft::Prop::of_ydr(&r).unwrap();
        twice.drawables = twice.drawables.repeat(2);
        let m = read_blocks(&r, "x", &twice).unwrap();
        let l: Vec<usize> = m.drawable.geometries.iter().map(|g| g.shader).collect();
        assert_eq!((l.len(), l[2], l[3]), (4, l[0] + m.maps.len() / 2, l[1] + m.maps.len() / 2));
    }

    /// Every texture is accounted for: written, named with why it was left out, or somewhere else.
    #[test]
    fn each_texture_is_written_or_named() {
        let (mut v, p) = made();
        let said = |v: &[u8]| {
            let m = read(&ytd::resource(YDR, v.to_vec(), p.clone()), "x").unwrap();
            with_textures(&m, "x", v, &p).unwrap().1
        };
        let t = said(&v);
        assert_eq!((t.written, t.bare, t.away), (1, 0, vec!["far_?bump".to_string(), "far_away".to_string()]));
        assert_eq!(t.left, [("odd", "format ATI2 is not converted yet"), ("spare", "no geometry has it as its diffuse texture or normal map")].map(|(a, b)| (a.to_string(), b.to_string())));
        // no shader says which one is the diffuse texture
        let name = joaat("DiffuseSampler").to_le_bytes();
        for at in (0..v.len() - 4).filter(|&at| v[at..at + 4] == name).collect::<Vec<_>>() {
            v[at] ^= 1;
        }
        let t = said(&v);
        assert_eq!((t.written, t.bare, t.away, t.left.len()), (0, 2, vec!["far_?bump".to_string()], 3));
        // a model with no textures inside
        let group = R { d: &v, virt: v.len() }.ptr(0x10).unwrap().unwrap();
        put(&mut v, group + 8, &[0; 8]);
        let t = said(&v);
        assert_eq!((t.written, t.away, t.left.len()), (0, vec!["far_?bump".to_string(), "odd".to_string()], 0));
    }

    /// A child's own matrix comes before its parent's, and each child has its own.
    #[test]
    fn nested_shapes_go_where_all_their_matrices_put_them() {
        let mut v = vec![0; 0x100];
        let mesh = add(&mut v, &[0; 0x150]);
        v[mesh + 0x10] = 4;
        put(&mut v, mesh + 0x90, &floats(&[1.0; 3]));
        put(&mut v, mesh + 0xD0, &1u32.to_le_bytes());
        let corner = add(&mut v, &[1i16, 2, 3].map(i16::to_le_bytes).concat());
        for at in [0x88, 0xB0] {
            put(&mut v, mesh + at, &ptr(corner));
        }
        let still = IDENTITY;
        let away = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 100., 0., 0., 1.];
        // x to y, then 10 along x; y to z, then 5 up
        let inner = [0., 1., 0., 0., -1., 0., 0., 0., 0., 0., 1., 0., 10., 0., 0., 1.];
        let outer = [1., 0., 0., 0., 0., 0., 1., 0., 0., -1., 0., 0., 0., 0., 5., 1.];
        let inside = composite(&mut v, &[mesh, mesh], &[inner, still]);
        let root = composite(&mut v, &[inside, mesh], &[outer, away]);
        let mut c = Collision::default();
        shape(&R { d: &v, virt: v.len() }, root, &IDENTITY, 0, &mut c).unwrap();
        assert_eq!(c.positions, [[8., -3., 6.], [1., -3., 7.], [101., 2., 3.]]);
        put(&mut v, mesh + 0x90, &floats(&[f32::NAN]));
        let e = shape(&R { d: &v, virt: v.len() }, root, &IDENTITY, 0, &mut Collision::default()).unwrap_err().to_string();
        assert!(e.contains("not a number"), "{e}");
    }

    /// A small file whose parts point at the same data many times stops soon, and does not run on or fill the memory.
    #[test]
    fn the_same_data_over_and_over_is_refused() {
        let refused = |v: &[u8], root: usize| {
            let e = shape(&R { d: v, virt: v.len() }, root, &IDENTITY, 0, &mut Collision::default()).unwrap_err().to_string();
            assert!(e.contains("over and over"), "{e}");
        };
        // 200 to the power of 12 boxes
        let mut v = vec![0; 0x100];
        let mut o = add(&mut v, &[0; 0x80]);
        v[o + 0x10] = 3;
        for _ in 0..12 {
            o = composite(&mut v, &[o; 200], &[IDENTITY; 200]);
        }
        refused(&v, o);
        // a mesh of 50,000 spheres, 1,000 times
        let mut v = vec![0; 0x100];
        let spheres = add(&mut v, &[1; 16].repeat(50_000));
        let mesh = add(&mut v, &[0; 0x150]);
        v[mesh + 0x10] = 8;
        put(&mut v, mesh + 0xD4, &50_000u32.to_le_bytes());
        for at in [0x88, 0xB0] {
            put(&mut v, mesh + at, &ptr(spheres));
        }
        let root = composite(&mut v, &[mesh; 1000], &[IDENTITY; 1000]);
        refused(&v, root);
        // one geometry 5,000 times
        let (mut v, p) = made();
        let r = R { d: &v, virt: v.len() };
        let model = [0x50, 0, 0].iter().fold(0, |o, k| r.ptr(o + k).unwrap().unwrap());
        let one = r.ptr(r.ptr(model + 8).unwrap().unwrap()).unwrap().unwrap();
        let list = add(&mut v, &ptr(one).repeat(5000));
        put(&mut v, model + 8, &ptr(list));
        put(&mut v, model + 0x10, &5000u16.to_le_bytes());
        let e = read(&ytd::resource(YDR, v, p), "x").err().unwrap().to_string();
        assert!(e.contains("more than 4096 geometries"), "{e}");
    }

    /// The command writes a glTF that our own reader takes, with the texture in it, and the collision as a second one.
    /// It does not write over a file.
    #[test]
    fn the_command_writes_the_model_with_its_texture() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ydr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to, solid) = (dir.join("bridge.ydr"), dir.join("bridge.glb"), dir.join("solid.glb"));
        let (v, p) = made();
        std::fs::write(&from, ytd::resource(YDR, v, p)).unwrap();
        let _ = (std::fs::remove_file(&to), std::fs::remove_file(&solid));
        print(&from, &to, Some(&solid), false).unwrap();
        let glb = std::fs::read(&to).unwrap();
        let t = crate::modeledit::model_triangles(&glb).unwrap();
        assert_eq!(t.len(), 4);
        assert_eq!((t[2][1].pos, t[2][1].normal), ([2.0, 0.0, 32.0], [0.0, 0.0, 1.0]));
        assert_eq!(glb.windows(8).filter(|w| w == b"\x89PNG\r\n\x1a\n").count(), 1);
        // the texture is on the second geometry's material, and the first one has none
        let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + u32_at(&glb, 12).unwrap() as usize]).unwrap();
        let has = |k: usize| !doc["materials"][doc["meshes"][0]["primitives"][k]["material"].as_u64().unwrap() as usize]["pbrMetallicRoughness"]["baseColorTexture"].is_null();
        assert_eq!((has(0), has(1)), (false, true));
        let t = crate::modeledit::model_triangles(&std::fs::read(&solid).unwrap()).unwrap();
        assert_eq!((t.len(), t[0][2].pos), (1, [101.0, -1.0, 3.0]));
        assert!(print(&from, &to, None, false).unwrap_err().to_string().contains("there already"));
        // the same file under two names is not written over, and a failed one leaves nothing
        std::fs::remove_file(&to).unwrap();
        for second in [dir.join(".").join("bridge.glb"), from.join("solid.glb")] {
            assert!(print(&from, &to, Some(&second), false).is_err());
            assert!(!to.exists(), "{}", second.display());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What is not handled stops with why, and no changed byte makes it panic.
    #[test]
    fn a_bad_ydr_is_refused() {
        let (v, p) = made();
        let says = |v: &[u8], what: &str| {
            let e = format!("{:#}", read(&ytd::resource(YDR, v.to_vec(), p.clone()), "x").err().unwrap());
            assert!(e.contains(what), "{e}");
        };
        let at = |r: &R, path: &[usize]| path.iter().fold(0, |o, &k| r.ptr(o + k).unwrap().unwrap());
        let r = R { d: &v, virt: v.len() };
        let model = at(&r, &[0x50, 0, 0]);
        let mut lost = v.clone();
        lost[model + 0x2B] = 2;
        says(&lost, "model 0 follows bone 2, of 2");
        let mut short = v.clone();
        short[at(&r, &[0x50, 0, 0, 8, 0, 0x18]) + 8] = 40;
        says(&short, "their layout says 36");
        let mut past = v.clone();
        past[at(&r, &[0x50, 0, 0, 8, 0, 0x38, 0x10])] = 9;
        says(&past, "past the 4");
        // a list that is not there, with a count that says it is
        let root = at(&r, &[0xC8]);
        let mesh = at(&r, &[0xC8, 0x70, 0]);
        for (o, what) in [(model + 8, "2 geometries and has no list"), (model + 0x20, "which shaders its 2"), (root + 0x70, "holds 2 others"), (mesh + 0xB0, "3 vertices and"), (mesh + 0x88, "2 primitives and")] {
            let mut gone = v.clone();
            put(&mut gone, o, &[0; 8]);
            says(&gone, what);
        }
        // the same with a count of 0 is an empty part
        let mut empty = v.clone();
        for (o, n) in [(model + 8, 8), (model + 0x10, 2), (root + 0x70, 8), (root + 0xA0, 2)] {
            put(&mut empty, o, &vec![0; n]);
        }
        let m = read(&ytd::resource(YDR, empty, p.clone()), "x").unwrap();
        assert!(m.drawable.geometries.is_empty() && m.collision.triangles.is_empty());
        for i in 0..v.len() {
            let mut v = v.clone();
            v[i] ^= 0xFF;
            let whole = [&v[..], &p].concat();
            let r = R { d: &whole, virt: v.len() };
            if let Ok(m) = yft::Prop::of_ydr(&r).and_then(|of| read_blocks(&r, "x", &of)) {
                let _ = with_textures(&m, "x", &v, &p);
            }
        }
    }
}
