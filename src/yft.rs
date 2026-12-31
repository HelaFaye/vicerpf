//! GTA V's cars (`.yft`) to glTF binary: `vicerpf gta5 car`. Code of our own.
//!
//! A `.yft` is an `RSC7` resource of version 162, in the two blocks of a `.ytd` (src/ytd.rs). At 0:
//! - +0x30 the car's drawable, +0xF0 its physics (levels +0x10, +0x18, +0x20; cars fill only the first), +0x110 its
//!   lights and u16 +0x118 their count, +0x120 how its windows break. +0xF8 is a second drawable with what is cloth, such
//!   as the top of a parasol, with its own shaders and bones.
//! - a drawable is the one of a `.ydr` (src/ydr.rs), with its skeleton at +0x18, its level lists at +0x50, +0x58, +0x60
//!   and +0x68 (the most detailed first) and how far each is seen as 4 floats at +0x70.
//! - the skeleton: bones +0x20, their count u16 +0x5E. A bone is 0x50 bytes: rotation x y z w +0x00, position +0x10,
//!   scale +0x20, parent i16 +0x32 (-1 for none), name +0x38, tag u16 +0x44. All of it is relative to the parent.
//! - a model with weights has its vertices in the car's space: part 1 of a vertex is 4 weights and part 2 their 4 bones,
//!   which index the geometry's own list of bones (+0x68, count u16 +0x72) when it has one. A model without them is in
//!   the space of the bone it follows.
//! - a physics level: children +0xD0, their count u8 +0x11E. A child: the tag of its bone u16 +0x12, drawable +0xA0, its
//!   damaged one +0xA8. Only the wheels have a model there, centred on the bone. Most cars have only the left front
//!   wheel's, and the game uses it for the others. A wheel's outer face is at -x, so a right one is turned half around.
//!   The level's collision is +0xE8, a list with a shape for each child, null for cloth, all in the model's space.
//!
//! shortcut: the wheels are the only children converted.

use crate::bound::{place, then, IDENTITY};
use crate::gta5::u32_at;
use crate::model::{self, Bone, Drawable, Geometry};
use crate::texture::Texture;
use crate::world::R;
use crate::ydr::{self, Seen, Shader};
use crate::ytd;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use vicerpf_core::hash::joaat;

/// The version of a GTA V `.yft`.
pub const YFT: u32 = 162;

/// The most of each thing a file may have, and the most geometries of the whole glTF, each wheel counted.
const MOST_GEOMETRIES: usize = 4096;
const MOST_BONES: usize = 1024;
const MOST_SHADERS: usize = 1024;
/// The most vertices and corners of the whole glTF, each wheel counted: 4 times those of the largest car we have.
const MOST_VERTICES: usize = 3 << 20;
const MOST_CORNERS: usize = 10 << 20;
/// How many bytes more than the file has its texture dictionaries may use, as they can share pixels.
const MOST_SHARED: usize = 64 << 20;
/// The most the texture names in the materials' extras may take: each geometry has a material of its own.
const MOST_MAPS: usize = 64 << 20;
/// The most textures of all the dictionaries of a file, as they can share them.
const MOST_TEXTURES: usize = 0xFFFF;
/// The most the pictures in the glTF may take, as PNGs.
const MOST_PICTURES: usize = 1 << 30;
/// How many of the textures left out are listed.
const MOST_LISTED: usize = 1000;

const LEVELS: [&str; 4] = ["high", "med", "low", "vlow"];

const WHEELS: [&str; 10] = ["wheel_lf", "wheel_rf", "wheel_lm1", "wheel_rm1", "wheel_lm2", "wheel_rm2", "wheel_lm3", "wheel_rm3", "wheel_lr", "wheel_rr"];

/// The doors in the order of their numbers in GTA V.
const DOORS: [&str; 6] = ["door_dside_f", "door_pside_f", "door_dside_r", "door_pside_r", "bonnet", "boot"];

/// Names to know a texture parameter by its hash. One that is not here is shown as its hash.
const PARAMETERS: [&str; 16] = ["DiffuseSampler", "DiffuseSampler2", "DiffuseSampler3", "BumpSampler", "SpecSampler", "DirtSampler", "DamageSampler", "DetailSampler",
    "SnowSampler", "SnowSampler0", "SnowSampler1", "PlateBgSampler", "PlateBgBumpSampler", "FontSampler", "FontNormalSampler", "EnvironmentSampler"];

/// Names to know a shader by its hash, without the `vehicle_` they start with.
const SHADERS: [&str; 56] = ["basic", "badges", "blurredrotor", "blurredrotor_emissive", "cloth", "cloth2", "cutout", "dash_emissive", "dash_emissive_opaque", "decal",
    "decal2", "detail", "detail2", "emissive_alpha", "emissive_opaque", "generic", "interior", "interior2", "licenseplate", "lightsemissive",
    "lightsemissive_siren", "mesh", "mesh_enveff", "mesh2_enveff", "nosplash", "nowater", "paint1", "paint1_enveff", "paint2", "paint2_enveff",
    "paint3", "paint3_enveff", "paint3_lvr", "paint4", "paint4_emissive", "paint4_enveff", "paint5", "paint5_enveff", "paint6", "paint6_enveff",
    "paint7", "paint7_enveff", "paint8", "paint9", "shuts", "tire", "tire_emissive", "track", "track2", "track2_emissive",
    "track_ammo", "track_emissive", "track_siren", "vehglass", "vehglass_inner", "vehglass_crack"];

/// A car's bones.
#[derive(Default)]
pub(crate) struct Skeleton {
    pub(crate) bones: Vec<Bone>,
    pub(crate) tags: Vec<u16>,
    /// Where each one is in the car, rows as `place` takes them.
    pub(crate) world: Vec<[f32; 16]>,
}

impl Skeleton {
    fn find(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }
}

/// The model of one wheel, around its own middle.
struct Wheel {
    bone: String,
    /// Whose shaders it has, a place in `File::groups`.
    group: usize,
    levels: [Vec<Geometry>; 4],
}

/// The shaders of the body, or of a wheel that has its own.
#[derive(Default)]
struct Group {
    shaders: Vec<Shader>,
    /// Where the texture dictionary they came with is.
    dictionary: Option<usize>,
}

/// What a `.yft` has.
struct File {
    skeleton: Skeleton,
    /// The car's shaders, then those of the wheels that have their own.
    groups: Vec<Group>,
    body: [Vec<Geometry>; 4],
    wheels: Vec<Wheel>,
    distances: [f32; 4],
    /// The textures inside it, each with where its dictionary is.
    textures: Vec<(usize, Texture)>,
    /// The textures inside it that were not read, with why.
    unread: Vec<(String, String)>,
    left: Vec<(String, String)>,
}

/// One mesh of the glTF: the body or a wheel, at one level.
struct Part {
    drawable: Drawable,
    level: &'static str,
    /// 0 the car's file, 1 its `_hi.yft`
    file: usize,
    group: usize,
    wheel: Option<Fitted>,
}

/// Where a wheel's model comes from.
#[derive(Clone)]
struct Fitted {
    bone: &'static str,
    from: String,
    /// It was turned half around, to the other side of the car.
    turned: bool,
}

struct Car {
    files: Vec<File>,
    /// The first one is the body at the most detailed level, and has the bones.
    parts: Vec<Part>,
    left: Vec<(String, String)>,
}

/// Where the texture dictionaries of a `.yft` are in its virtual block.
#[derive(Default)]
pub struct Dictionaries {
    pub body: Option<usize>,
    /// Those of the wheels and the other parts with a model of their own, each with what it is. One that is there twice, or
    /// is the body's, is named once.
    pub parts: Vec<(String, usize)>,
    /// The parts whose dictionary was not found, with why.
    pub left: Vec<(String, String)>,
}

/// The texture dictionaries inside the virtual block of a `.yft`. Only a body that cannot be read is an error.
pub fn dictionaries(v: &[u8]) -> Result<Dictionaries> {
    let r = R { d: v, virt: v.len() };
    let mut out = Dictionaries::default();
    let body = r.ptr(0x30)?;
    if let Some(body) = body {
        out.body = ydr::dictionary_of(&r, body)?;
    }
    let parts = match physics(&r).and_then(|p| p.map_or(Ok(Vec::new()), |p| children(&r, p))) {
        Ok(parts) => parts,
        Err(e) => {
            out.left.push(("the textures of the wheels".to_string(), format!("{e:#}")));
            return Ok(out);
        }
    };
    // only for the names of the parts
    let skeleton = body.and_then(|b| skeleton(&r, b).ok()).unwrap_or_default();
    for part in parts {
        let root = r.ptr(part + 0xA0).and_then(|model| model.map_or(Ok(None), |m| ydr::dictionary_of(&r, m)));
        if matches!(root, Ok(root) if root.is_none() || root == out.body || out.parts.iter().any(|p| Some(p.1) == root)) {
            continue;
        }
        let name = format!("the textures of {}", r.u16(part + 0x12).map_or("a part".to_string(), |tag| bone_of(&skeleton, tag)));
        match root {
            Ok(root) => out.parts.extend(root.map(|root| (name, root))),
            Err(e) => out.left.push((name, format!("{e:#}"))),
        }
    }
    Ok(out)
}

/// The name of the bone that has the tag `tag`.
fn bone_of(skeleton: &Skeleton, tag: u16) -> String {
    skeleton.tags.iter().position(|&t| t == tag).map_or(format!("the bone of tag {tag}"), |b| skeleton.bones[b].name.clone())
}

/// The first level of the physics.
fn physics(r: &R) -> Result<Option<usize>> {
    r.ptr(0xF0)?.map_or(Ok(None), |p| r.ptr(p + 0x10))
}

/// Where the pieces of a `.ydr`, or of the `.yft` of a prop, are.
pub(crate) struct Prop {
    /// Its model, then its cloth.
    pub(crate) drawables: Vec<usize>,
    pub(crate) collision: Option<usize>,
    /// The pointer to its lights, with their count behind it.
    pub(crate) lights: usize,
    /// How many of its parts have a model of their own.
    pub(crate) apart: usize,
}

impl Prop {
    pub(crate) fn of_ydr(r: &R) -> Result<Prop> {
        Ok(Prop { drawables: vec![0], collision: r.ptr(0xC8)?, lights: 0xB0, apart: 0 })
    }
}

/// Where the pieces of a `.yft` are.
pub(crate) fn prop(r: &R) -> Result<Prop> {
    let mut drawables = vec![r.ptr(0x30)?.context("it has no model")?];
    drawables.extend(r.ptr(0xF8)?);
    let mut apart = 0;
    if let Some(level) = physics(r)? {
        for part in children(r, level)? {
            let Some(models) = r.ptr(part + 0xA0)?.map_or(Ok(None), |d| r.ptr(d + 0x50))? else { continue };
            apart += (r.u16(models + 8)? > 0) as usize;
        }
    }
    Ok(Prop { drawables, collision: solid(r)?, lights: 0x110, apart })
}

/// The collision of a `.yft`: a list with a shape for each part of its physics.
pub(crate) fn solid(r: &R) -> Result<Option<usize>> {
    physics(r)?.map_or(Ok(None), |level| r.ptr(level + 0xE8))
}

/// The parts of the physics level at `physics`.
fn children(r: &R, physics: usize) -> Result<Vec<usize>> {
    let count = r.u8(physics + 0x11E)? as usize;
    let list = r.ptr(physics + 0xD0)?;
    ensure!(count == 0 || list.is_some(), "the parts of its physics are missing");
    (0..count).map(|i| r.ptr(list.unwrap_or(0) + 8 * i)?.with_context(|| format!("part {i} of its physics is missing"))).collect()
}

pub(crate) fn skeleton(r: &R, drawable: usize) -> Result<Skeleton> {
    let mut out = Skeleton::default();
    let Some(s) = r.ptr(drawable + 0x18)? else { return Ok(out) };
    let n = r.u16(s + 0x5E)? as usize;
    ensure!(n <= MOST_BONES, "it has {n} bones, more than {MOST_BONES}");
    if n == 0 {
        return Ok(out);
    }
    let list = r.ptr(s + 0x20)?.context("its bones are missing")?;
    let mut own = Vec::new();
    for i in 0..n {
        let b = list + 0x50 * i;
        let name = r.ptr(b + 0x38)?.map(|o| ydr::text(r, o)).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("bone_{i}"));
        let mut q = [r.f32(b)?, r.f32(b + 4)?, r.f32(b + 8)?, r.f32(b + 12)?];
        let long = q.iter().map(|c| c * c).sum::<f32>().sqrt();
        ensure!(long.is_finite(), "bone {name} has a rotation that is not a number");
        q = if long > 1e-6 { q.map(|c| c / long) } else { [0.0, 0.0, 0.0, 1.0] };
        let (t, s) = (r.f3(b + 0x10)?, r.f3(b + 0x20)?.map(|c| if c == 0.0 { 1.0 } else { c }));
        let parent = r.i16(b + 0x32)?;
        ensure!((parent as i64) < n as i64, "bone {name} has parent {parent}, of {n} bones");
        let [x, y, z, w] = q;
        own.push([
            s[0] * (1.0 - 2.0 * (y * y + z * z)), s[0] * 2.0 * (x * y + z * w), s[0] * 2.0 * (x * z - y * w), 0.0,
            s[1] * 2.0 * (x * y - z * w), s[1] * (1.0 - 2.0 * (x * x + z * z)), s[1] * 2.0 * (y * z + x * w), 0.0,
            s[2] * 2.0 * (x * z + y * w), s[2] * 2.0 * (y * z - x * w), s[2] * (1.0 - 2.0 * (x * x + y * y)), 0.0,
            t[0], t[1], t[2], 1.0,
        ]);
        out.tags.push(r.u16(b + 0x44)?);
        out.bones.push(Bone { hash: joaat(&name), name, parent: usize::try_from(parent).ok(), on: 0, translation: t, rotation: q, scale: s, inverse_bind: IDENTITY });
    }
    for i in 0..n {
        let (mut m, mut at, mut steps) = (own[i], out.bones[i].parent, 0);
        while let Some(p) = at {
            steps += 1;
            ensure!(steps < n, "the parents of bone {} go round in a loop", out.bones[i].name);
            m = then(&m, &own[p]);
            at = out.bones[p].parent;
        }
        out.bones[i].inverse_bind = inverse(&m).with_context(|| format!("bone {} has no usable place", out.bones[i].name))?;
        out.world.push(m);
    }
    Ok(out)
}

/// What takes a point `m` placed back again, None when nothing does.
pub(crate) fn inverse(m: &[f32; 16]) -> Option<[f32; 16]> {
    let a = |i: usize, k: usize| m[4 * (i % 3) + k % 3] as f64;
    let co = |i: usize, k: usize| a(i + 1, k + 1) * a(i + 2, k + 2) - a(i + 1, k + 2) * a(i + 2, k + 1);
    let det = (0..3).map(|k| a(0, k) * co(0, k)).sum::<f64>();
    let mut out = IDENTITY;
    for i in 0..3 {
        for k in 0..3 {
            out[4 * i + k] = (co(k, i) / det) as f32;
        }
    }
    let back = place(&out, [m[12], m[13], m[14]]);
    for k in 0..3 {
        out[12 + k] = -back[k];
    }
    (det != 0.0 && m.iter().chain(&out).all(|c| c.is_finite())).then_some(out)
}

/// A direction through `m`, of length 1 again.
pub(crate) fn turn(m: &[f32; 16], n: [f32; 3]) -> [f32; 3] {
    let v: [f32; 3] = std::array::from_fn(|i| n[0] * m[i] + n[1] * m[4 + i] + n[2] * m[8 + i]);
    let long = v.iter().map(|c| c * c).sum::<f32>().sqrt();
    if long > 0.0 && long.is_finite() { v.map(|c| c / long) } else { n }
}

/// Whether `m` makes a mirror image, which turns every triangle inside out.
fn mirrors(m: &[f32; 16]) -> bool {
    let a = |i: usize, k: usize| m[4 * i + k % 3] as f64;
    (0..3).map(|k| a(0, k) * (a(1, k + 1) * a(2, k + 2) - a(1, k + 2) * a(2, k + 1))).sum::<f64>() < 0.0
}

/// Moves a geometry with `m`.
pub(crate) fn stand(g: &mut Geometry, m: &[f32; 16]) -> Result<()> {
    g.positions.iter_mut().for_each(|p| *p = place(m, *p));
    g.normals.iter_mut().for_each(|n| *n = turn(m, *n));
    ensure!(g.positions.iter().flatten().all(|c| c.is_finite()), "a position is not a number");
    if mirrors(m) {
        g.indices.chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
    }
    Ok(())
}

/// Moves a geometry with `m` and hangs it on `bone`.
fn hang(g: &mut Geometry, m: &[f32; 16], bone: usize) -> Result<()> {
    stand(g, m)?;
    g.joints = vec![[bone as u16, 0, 0, 0, 0, 0, 0, 0]; g.positions.len()];
    g.weights = vec![[255, 0, 0, 0, 0, 0, 0, 0]; g.positions.len()];
    Ok(())
}

/// The bones and weights of a geometry's vertices, which `ydr::geometry` has read and checked.
fn weigh(r: &R, o: usize, g: &mut Geometry, bones: usize, seen: &mut Seen) -> Result<()> {
    // a vertex whose weights are all 0 goes on bone 0
    ensure!(bones > 0, "it has weights, and there are no bones");
    let vb = r.ptr(o + 0x18)?.context("it has no vertices")?;
    let data = match r.ptr(vb + 0x10)? {
        Some(at) => at,
        None => r.ptr(vb + 0x20)?.context("its vertices are missing")?,
    };
    let decl = r.ptr(vb + 0x30)?.context("its vertices have no layout")?;
    let (parts, stride) = ydr::layout(r.u32(decl)?, r.u32(decl + 8)? as u64 | (r.u32(decl + 12)? as u64) << 32)?;
    let (Some((weights, a)), Some((indices, b))) = (parts[1], parts[2]) else { bail!("it has weights, and its vertices do not") };
    ensure!(a == 9 && b == 9, "its weights are of types {a} and {b}, and vicerpf reads type 9");
    let list = match (r.ptr(o + 0x68)?, r.u16(o + 0x72)? as usize) {
        (Some(_), n) if n > 0 && seen.spend(r, 2 * n).is_err() => bail!("the geometries use the same list of bones over and over"),
        (Some(at), n) if n > 0 => Some((0..n).map(|i| r.u16(at + 2 * i)).collect::<Result<Vec<_>>>()?),
        _ => None,
    };
    for v in r.bytes(data, g.positions.len() * stride)?.chunks_exact(stride) {
        let w: [u8; 4] = v[weights..weights + 4].try_into().unwrap();
        let sum: u32 = w.iter().map(|&w| w as u32).sum();
        let (mut joints, mut shares) = ([0u16; 8], [0u8; 8]);
        for k in (0..4).filter(|&k| w[k] > 0) {
            let i = v[indices + k] as usize;
            let bone = match &list {
                Some(list) => *list.get(i).with_context(|| format!("a vertex follows bone {i} of the {} in its list", list.len()))?,
                None => i as u16,
            };
            ensure!((bone as usize) < bones, "a vertex follows bone {bone}, of {bones}");
            joints[k] = bone;
            shares[k] = (w[k] as u32 * 255 / sum) as u8;
        }
        // what rounding down took goes to the largest, so that they add up to 1
        let most = (0..4).max_by_key(|&k| shares[k]).unwrap_or(0);
        shares[most] += (255 - shares.iter().map(|&s| s as u32).sum::<u32>()) as u8;
        g.joints.push(joints);
        g.weights.push(shares);
    }
    Ok(())
}

/// Counts what is read from one file, the body and the wheels together. What is read again is counted again.
#[derive(Default)]
pub(crate) struct Read {
    pub(crate) seen: Seen,
    geometries: usize,
    pub(crate) vertices: usize,
    pub(crate) corners: usize,
    /// What the names of the shaders' textures take.
    pub(crate) names: usize,
}

/// The geometries of the level list whose pointer is at `at`. With no `skeleton` they stay where the file has them.
fn level(r: &R, at: usize, skeleton: Option<&Skeleton>, shaders: usize, read: &mut Read) -> Result<Vec<Geometry>> {
    let mut out = Vec::new();
    let Some(list) = r.ptr(at)? else { return Ok(out) };
    let models = r.u16(list + 8)? as usize;
    if models == 0 {
        return Ok(out);
    }
    let pointers = r.ptr(list)?.context("its models are missing")?;
    for m in 0..models {
        let at = r.ptr(pointers + 8 * m)?.with_context(|| format!("model {m} is missing"))?;
        let count = r.u16(at + 0x10)? as usize;
        if count == 0 {
            continue;
        }
        read.geometries += count;
        ensure!(read.geometries <= MOST_GEOMETRIES, "it has more than {MOST_GEOMETRIES} geometries");
        let list = r.ptr(at + 8)?.with_context(|| format!("model {m} has no list of geometries"))?;
        let of = r.ptr(at + 0x20)?.with_context(|| format!("model {m} has no list of shaders"))?;
        let bind = r.u32(at + 0x28)?;
        let (weighted, bone) = (bind >> 8 & 0xFF != 0, (bind >> 24) as usize);
        let mut one = |k: usize| -> Result<Geometry> {
            let o = r.ptr(list + 8 * k)?.context("it is missing")?;
            let mut g = ydr::geometry(r, o, r.u16(of + 2 * k)? as usize, &mut read.seen)?;
            read.vertices += g.positions.len();
            read.corners += g.indices.len();
            ensure!(read.vertices <= MOST_VERTICES && read.corners <= MOST_CORNERS, "it has more than {MOST_VERTICES} vertices or {} triangles", MOST_CORNERS / 3);
            ensure!(g.shader < shaders, "it has shader {}, of {shaders}", g.shader);
            match skeleton {
                None => {}
                Some(s) if weighted => weigh(r, o, &mut g, s.bones.len(), &mut read.seen)?,
                Some(s) if s.bones.is_empty() => ensure!(bone == 0, "it follows bone {bone}, and there are none"),
                Some(s) => hang(&mut g, s.world.get(bone).with_context(|| format!("it follows bone {bone}, of {}", s.world.len()))?, bone)?,
            }
            Ok(g)
        };
        for k in 0..count {
            out.push(one(k).with_context(|| format!("model {m}, geometry {k}"))?);
        }
    }
    Ok(out)
}

pub(crate) fn levels(r: &R, drawable: usize, skeleton: Option<&Skeleton>, shaders: usize, read: &mut Read) -> Result<[Vec<Geometry>; 4]> {
    let mut out: [Vec<Geometry>; 4] = Default::default();
    for (l, to) in out.iter_mut().enumerate() {
        *to = level(r, drawable + 0x50 + 8 * l, skeleton, shaders, read).with_context(|| format!("level {}", LEVELS[l]))?;
    }
    Ok(out)
}

/// The shaders of a drawable with all their textures, None when it has none of its own.
pub(crate) fn group(r: &R, drawable: usize, names: &mut usize) -> Result<Option<Vec<Shader>>> {
    let Some(group) = r.ptr(drawable + 0x10)? else { return Ok(None) };
    let n = r.u16(group + 0x18)? as usize;
    ensure!(n <= MOST_SHADERS, "it has {n} shaders, more than {MOST_SHADERS}");
    Ok(Some(ydr::shaders_of(r, drawable, |_| true, names)?).filter(|s| !s.is_empty()))
}

/// Reads a `.yft`.
fn read(d: &[u8]) -> Result<File> {
    let (mut data, p) = ytd::blocks(d)?;
    ensure!(u32_at(d, 4)? == YFT, "not a .yft of GTA V Legacy (resource version {YFT})");
    let virt = data.len();
    data.extend(p);
    read_blocks(&R { d: &data, virt })
}

/// One geometry of a car's body, in the car's place, with its bones.
pub(crate) struct BodyPart {
    pub geometry: Geometry,
    /// Its second set of texture coordinates.
    pub second: Option<Vec<[f32; 2]>>,
    /// The number of the lamp each vertex belongs to, only of the car's lamps.
    pub lamps: Option<Vec<u8>>,
}

/// The shader of the lamps whose vertices have the number of their lamp.
pub(crate) const LAMPS: &str = "vehicle_lightsemissive";

/// The body of a car, for `carbody.rs`.
pub(crate) struct Body {
    pub bones: Vec<Bone>,
    /// The shaders' names, or their hashes.
    pub shaders: Vec<String>,
    /// The shaders that are drawn in the main colour of the body.
    pub painted: Vec<bool>,
    /// high, med, low, vlow
    pub levels: [Vec<BodyPart>; 4],
    /// The bones of the wheels that have collision, each with the wheel's radius and half its width.
    pub wheels: Vec<(String, [f32; 2])>,
}

/// The size of each wheel's collision. The first part that a bone has counts.
fn wheel_sizes(r: &R, skeleton: &Skeleton) -> Result<Vec<(String, [f32; 2])>> {
    /// The kinds of collision: a list of parts, and the two a wheel can have.
    const LIST: u8 = 10;
    const ROUND: [u8; 2] = [12, 13];
    let mut out: Vec<(String, [f32; 2])> = Vec::new();
    let Some(physics) = physics(r)? else { return Ok(out) };
    let Some(all) = r.ptr(physics + 0xE8)? else { return Ok(out) };
    let Some(parts) = r.ptr(all + 0x70)?.filter(|_| r.u8(all + 0x10).is_ok_and(|kind| kind == LIST)) else { return Ok(out) };
    let count = r.u16(all + 0xA0)? as usize;
    // a part of the collision is that of the part of the physics with its number
    for (i, child) in children(r, physics)?.into_iter().enumerate().take(count) {
        let Some(part) = r.ptr(parts + 8 * i)? else { continue };
        let name = bone_of(skeleton, r.u16(child + 0x12)?);
        if name.starts_with("wheel_") && ROUND.contains(&r.u8(part + 0x10)?) && out.iter().all(|(n, _)| *n != name) {
            let [x, y, z] = r.f3(part + 0x20)?;
            out.push((name, [y.max(z), x]));
        }
    }
    Ok(out)
}

/// The bones of a `.yft`, without its meshes.
pub(crate) fn bones(d: &[u8]) -> Result<Vec<Bone>> {
    let (mut data, p) = ytd::blocks(d)?;
    ensure!(u32_at(d, 4)? == YFT, "not a .yft of GTA V Legacy (resource version {YFT})");
    let virt = data.len();
    data.extend(p);
    let r = R { d: &data, virt };
    let drawable = r.ptr(0x30)?.context("it has no model")?;
    Ok(skeleton(&r, drawable)?.bones)
}

/// Reads the body of a `.yft`.
pub(crate) fn body(d: &[u8]) -> Result<Body> {
    let (mut data, p) = ytd::blocks(d)?;
    ensure!(u32_at(d, 4)? == YFT, "not a .yft of GTA V Legacy (resource version {YFT})");
    let virt = data.len();
    data.extend(p);
    let r = R { d: &data, virt };
    let file = read_blocks(&r)?;
    let drawable = r.ptr(0x30)?.context("it has no model")?;
    let mut seen = Seen::default();
    let shaders: Vec<String> = file.groups[0].shaders.iter().map(|s| known(s.name, &SHADERS, "vehicle_")).collect();
    let painted = file.groups[0].shaders.iter().map(|s| s.body).collect();
    let mut levels: [Vec<BodyPart>; 4] = Default::default();
    for (l, geometries) in file.body.into_iter().enumerate() {
        // the same order as in `level`: the geometries of each model, one model after the other
        let mut second = Vec::new();
        if let Some(list) = r.ptr(drawable + 0x50 + 8 * l)?.filter(|_| !geometries.is_empty()) {
            let models = r.ptr(list)?.context("its models are missing")?;
            for m in 0..r.u16(list + 8)? as usize {
                let model = r.ptr(models + 8 * m)?.with_context(|| format!("model {m} is missing"))?;
                for k in 0..r.u16(model + 0x10)? as usize {
                    let list = r.ptr(model + 8)?.with_context(|| format!("model {m} has no list of geometries"))?;
                    let at = r.ptr(list + 8 * k)?.context("it is missing")?;
                    let lamp = geometries.get(second.len()).and_then(|g| shaders.get(g.shader)).is_some_and(|s| s == LAMPS);
                    let lamps = if lamp { ydr::colour_ends(&r, at, &mut seen)? } else { None };
                    second.push((ydr::second_uvs(&r, at, &mut seen)?, lamps));
                }
            }
        }
        levels[l] = geometries.into_iter().zip(second).map(|(geometry, (second, lamps))| BodyPart { geometry, second, lamps }).collect();
    }
    // a body is still a body without them
    let wheels = wheel_sizes(&r, &file.skeleton).unwrap_or_default();
    Ok(Body { bones: file.skeleton.bones, shaders, painted, levels, wheels })
}

fn read_blocks(r: &R) -> Result<File> {
    let drawable = r.ptr(0x30)?.context("it has no model")?;
    let skeleton = skeleton(r, drawable)?;
    let mut counts = Read::default();
    let shaders = group(r, drawable, &mut counts.names)?.unwrap_or_default();
    // a car whose textures cannot be read is still a car
    let mut unfound = Vec::new();
    let mut dictionary = |of: usize| ydr::dictionary_of(r, of).unwrap_or_else(|e| {
        unfound.push(("the textures inside".to_string(), format!("{e:#}")));
        None
    });
    let mut groups = vec![Group { shaders, dictionary: dictionary(drawable) }];
    let body = levels(r, drawable, Some(&skeleton), groups[0].shaders.len(), &mut counts)?;
    let mut distances = [0.0; 4];
    for (k, d) in distances.iter_mut().enumerate() {
        *d = Some(r.f32(drawable + 0x70 + 4 * k)?).filter(|d| d.is_finite()).unwrap_or(0.0);
    }
    let not_yet = || "not converted yet".to_string();
    let (mut left, mut wheels) = (Vec::new(), Vec::<Wheel>::new());
    let (mut damaged, mut others) = (0, BTreeSet::new());
    if let Some(physics) = physics(r)? {
        left.push(("collision and physics".to_string(), not_yet()));
        for c in children(r, physics)? {
            damaged += r.ptr(c + 0xA8)?.is_some() as usize;
            let Some(model) = r.ptr(c + 0xA0)? else { continue };
            let mut has = false;
            for l in 0..4 {
                has |= r.ptr(model + 0x50 + 8 * l)?.map_or(Ok(0), |list| r.u16(list + 8))? > 0;
            }
            if !has {
                continue;
            }
            let tag = r.u16(c + 0x12)?;
            let bone = bone_of(&skeleton, tag);
            // some cars name a wheel's model twice
            if !WHEELS.contains(&bone.as_str()) || wheels.iter().any(|w| w.bone == bone) {
                others.insert(bone);
                continue;
            }
            let group = match group(r, model, &mut counts.names).with_context(|| bone.clone())? {
                Some(shaders) => {
                    groups.push(Group { shaders, dictionary: dictionary(model) });
                    groups.len() - 1
                }
                None => 0,
            };
            let levels = levels(r, model, None, groups[group].shaders.len(), &mut counts).with_context(|| bone.clone())?;
            wheels.push(Wheel { bone, group, levels });
        }
    }
    for bone in others {
        let twice = WHEELS.contains(&bone.as_str());
        left.push((format!("the {} on {bone}", if twice { "second model" } else { "separate model" }), if twice { "the first one is used".to_string() } else { not_yet() }));
    }
    if damaged > 0 {
        left.push((format!("damaged parts ({damaged})"), not_yet()));
    }
    if r.ptr(0x120)?.is_some() {
        left.push(("how the windows break".to_string(), not_yet()));
    }
    match r.u16(0x118)? {
        0 => {}
        n => left.push((format!("lights ({n})"), not_yet())),
    }
    // zero in every car we have: what they hold is not proven. +0x48 is a u32, and the one after it is -1 in every car
    let mut unknown = Vec::new();
    for at in [0x38, 0x48, 0x60, 0xF8] {
        if r.u32(at)? != 0 || at != 0x48 && r.u32(at + 4)? != 0 {
            unknown.push(format!("+0x{at:X}"));
        }
    }
    if !unknown.is_empty() {
        left.push((format!("the data at {}", unknown.join(", ")), "the file has it, and vicerpf does not read it".to_string()));
    }
    left.splice(0..0, counts.seen.left());
    left.extend(unfound);
    let (mut textures, mut unread, mut used, mut count) = (Vec::new(), Vec::new(), 0, 0);
    let mut dictionaries = Vec::new();
    for root in groups.iter().filter_map(|g| g.dictionary) {
        if !dictionaries.contains(&root) {
            dictionaries.push(root);
        }
    }
    for root in dictionaries {
        // `dictionary` says it when this cannot be read
        count += r.d[..r.virt].get(root + 0x38..root + 0x3A).map_or(0, |n| u16::from_le_bytes([n[0], n[1]]) as usize);
        if count > MOST_TEXTURES {
            left.push(("the other textures inside".to_string(), format!("the wheels and the car name more than {MOST_TEXTURES}")));
            break;
        }
        match ytd::dictionary(&r.d[..r.virt], &r.d[r.virt..], root) {
            Ok((read, not)) => {
                used += read.iter().map(|t| t.data.len()).sum::<usize>();
                if used > r.d.len() + MOST_SHARED {
                    left.push(("the other textures inside".to_string(), "the wheels and the car use the same pixels over and over".to_string()));
                    break;
                }
                textures.extend(read.into_iter().map(|t| (root, t)));
                unread.extend(not);
            }
            Err(e) => left.push(("the textures inside".to_string(), format!("{e:#}"))),
        }
    }
    Ok(File { skeleton, groups, body, wheels, distances, textures, unread, left })
}

fn copy(g: &Geometry) -> Geometry {
    Geometry { positions: g.positions.clone(), uvs: g.uvs.clone(), more_uvs: g.more_uvs.clone(), normals: g.normals.clone(), indices: g.indices.clone(), shader: g.shader, joints: g.joints.clone(), weights: g.weights.clone() }
}

/// The texture a shader has for the parameter `map`.
fn map<'a>(s: &'a Shader, map: &str) -> Option<&'a String> {
    s.textures.iter().rev().find(|t| t.0 == joaat(map)).map(|t| &t.1)
}

/// A drawable that has no pictures yet: `write` finds them.
fn part(geometries: Vec<Geometry>, name: String) -> Drawable {
    Drawable { geometries, diffuse: Vec::new(), bump: Vec::new(), bones: Vec::new(), name }
}

/// Puts the body and the wheels of the car, and of its `_hi.yft`, on the car's bones.
fn build(main: File, hi: Option<File>) -> Result<Car> {
    let mut files: Vec<File> = [Some(main), hi].into_iter().flatten().collect();
    let mut said = HashSet::new();
    let mut left: Vec<(String, String)> = files.iter_mut().flat_map(|f| std::mem::take(&mut f.left)).filter(|l| said.insert(l.clone())).collect();
    let mut bodies: Vec<_> = std::mem::take(&mut files[0].body).into_iter().zip(LEVELS).map(|(g, l)| (0, l, g)).collect();
    if files.len() > 1 {
        let mut body = std::mem::take(&mut files[1].body[0]);
        let (theirs, ours) = (&files[1].skeleton, &files[0].skeleton);
        // the first bone of a name, as `find`
        let places: HashMap<&str, usize> = ours.bones.iter().enumerate().rev().map(|(i, b)| (b.name.as_str(), i)).collect();
        let mut to = Vec::new();
        let mut lost = Vec::new();
        for (i, b) in theirs.bones.iter().enumerate() {
            let (mut at, mut found) = (Some(i), None);
            // the parents end: `skeleton` has checked them
            while let (Some(b), None) = (at, found) {
                found = places.get(theirs.bones[b].name.as_str()).copied();
                at = theirs.bones[b].parent;
            }
            if found.is_none_or(|f| ours.bones[f].name != b.name) {
                lost.push(b.name.as_str());
            }
            to.push(found.unwrap_or(0) as u16);
        }
        if !lost.is_empty() {
            let why = if ours.bones.is_empty() { "the car has no bones, so nothing of the _hi.yft's body follows one" } else { "what the body has on them follows their nearest parent that the car has, or its first bone" };
            left.push((format!("bones only the _hi.yft has: {}", lost.join(", ")), why.to_string()));
        }
        let more: Vec<&str> = (1..4).filter(|&l| !files[1].body[l].is_empty() || files[1].wheels.iter().any(|w| !w.levels[l].is_empty())).map(|l| LEVELS[l]).collect();
        let none = body.is_empty() && files[1].wheels.iter().all(|w| w.levels[0].is_empty());
        if none {
            let has = if more.is_empty() { "it has no model".to_string() } else { format!("it has no high level, only {}", more.join(", ")) };
            left.push(("the _hi.yft".to_string(), format!("nothing of it is taken: {has}")));
        } else if !more.is_empty() {
            left.push((format!("more levels of the _hi.yft: {}", more.join(", ")), "only its most detailed one is taken".to_string()));
        }
        for w in files[1].wheels.iter().filter(|w| ours.find(&w.bone).is_none()) {
            left.push((format!("{} of the _hi.yft", w.bone), "the car has no bone of that name".to_string()));
        }
        for g in &mut body {
            if ours.bones.is_empty() {
                (g.joints, g.weights) = (Vec::new(), Vec::new());
            }
            for (j, w) in g.joints.iter_mut().zip(&g.weights) {
                for k in (0..8).filter(|&k| w[k] > 0) {
                    j[k] = to[j[k] as usize];
                }
            }
        }
        if !body.is_empty() {
            bodies.push((1, "hi", body));
        }
    }
    let mut parts = Vec::new();
    let mut room = (MOST_VERTICES, MOST_CORNERS);
    let mut draws = 0;
    let mut take = |gs: &[Geometry]| -> Result<()> {
        draws += gs.len();
        ensure!(draws <= MOST_GEOMETRIES, "it has more than {MOST_GEOMETRIES} geometries, each wheel counted");
        for g in gs {
            let left = (room.0.checked_sub(g.positions.len()), room.1.checked_sub(g.indices.len()));
            let (Some(v), Some(c)) = left else { bail!("it has more than {MOST_VERTICES} vertices or {} triangles", MOST_CORNERS / 3) };
            room = (v, c);
        }
        Ok(())
    };
    for (file, level, body) in bodies {
        take(&body)?;
        parts.push(Part { drawable: part(body, format!("body_{level}")), level, file, group: 0, wheel: None });
    }
    let ours = &files[0].skeleton;
    for (file, f) in files.iter().enumerate() {
        for name in WHEELS {
            let Some(bone) = ours.find(name) else { continue };
            let right = name.starts_with("wheel_r");
            let twin = name.replacen("wheel_r", "wheel_l", 1);
            let from = [name, &twin, "wheel_lr", "wheel_lf"].into_iter().find_map(|n| f.wheels.iter().find(|w| w.bone == n));
            let Some(from) = from else {
                left.push((format!("{name}{}", ["", " of the _hi.yft"][file]), "the file has no model for it".to_string()));
                continue;
            };
            let turned = right && from.bone.starts_with("wheel_l");
            let half = [-1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
            let m = if turned { then(&half, &ours.world[bone]) } else { ours.world[bone] };
            for (l, gs) in from.levels.iter().enumerate().filter(|(l, gs)| !gs.is_empty() && (file == 0 || *l == 0)) {
                take(gs)?;
                let mut gs: Vec<Geometry> = gs.iter().map(copy).collect();
                gs.iter_mut().try_for_each(|g| hang(g, &m, bone)).with_context(|| name)?;
                let level = if file == 0 { LEVELS[l] } else { "hi" };
                let wheel = Some(Fitted { bone: name, from: from.bone.clone(), turned });
                parts.push(Part { drawable: part(gs, format!("{name}_{level}")), level, file, group: from.group, wheel });
            }
        }
    }
    parts[0].drawable.bones = std::mem::take(&mut files[0].skeleton.bones);
    ensure!(parts.iter().any(|p| p.drawable.geometries.iter().any(|g| !g.positions.is_empty())), "it has no geometry");
    // the maps a glTF material has no place for
    let mut maps: BTreeMap<String, usize> = BTreeMap::new();
    for (name, _) in files.iter().flat_map(|f| f.groups.iter().flat_map(|g| &g.shaders)).flat_map(|s| &s.textures) {
        if ![joaat("DiffuseSampler"), joaat("BumpSampler")].contains(name) {
            *maps.entry(known(*name, &PARAMETERS, "")).or_default() += 1;
        }
    }
    left.extend(maps.into_iter().map(|(name, n)| (format!("{name} ({n} shader{})", if n == 1 { "" } else { "s" }), "not in the picture, only named in the material's extras".to_string())));
    Ok(Car { files, parts, left })
}

/// The name of `names` that has this hash, with `before` in front, or the hash.
fn known(hash: u32, names: &[&str], before: &str) -> String {
    names.iter().map(|n| format!("{before}{n}")).find(|n| joaat(n) == hash).unwrap_or_else(|| format!("{hash:08x}"))
}

impl Car {
    fn bones(&self) -> &[Bone] {
        &self.parts[0].drawable.bones
    }

    /// The doors it has, by their numbers in GTA V.
    fn doors(&self) -> Vec<(usize, &'static str)> {
        DOORS.into_iter().enumerate().filter(|(_, d)| self.bones().iter().any(|b| b.name == *d)).collect()
    }

    fn extras(&self) -> Vec<&str> {
        let number = |n: &str| n.strip_prefix("extra_").filter(|n| n.bytes().all(|b| b.is_ascii_digit())).and_then(|n| n.parse::<u32>().ok());
        let mut out: Vec<(u32, &str)> = self.bones().iter().filter_map(|b| number(&b.name).map(|n| (n, b.name.as_str()))).collect();
        out.sort_unstable();
        out.into_iter().map(|e| e.1).collect()
    }

    fn wheels(&self) -> Vec<&Fitted> {
        let mut out: Vec<&Fitted> = Vec::new();
        for w in self.parts.iter().filter_map(|p| p.wheel.as_ref()) {
            if !out.iter().any(|o| o.bone == w.bone) {
                out.push(w);
            }
        }
        out
    }

    /// Width, length and height in metres, of the most detailed level of the car's own file that has anything.
    fn size(&self) -> [f32; 3] {
        let points = |level: &str| -> Vec<[f32; 3]> { self.parts.iter().filter(|p| p.level == level).flat_map(|p| &p.drawable.geometries).flat_map(|g| g.positions.iter().copied()).collect() };
        let points = LEVELS.into_iter().chain(["hi"]).map(points).find(|p| !p.is_empty()).unwrap_or_default();
        std::array::from_fn(|k| points.iter().fold(f32::MIN, |a, p| a.max(p[k])) - points.iter().fold(f32::MAX, |a, p| a.min(p[k])))
    }

    /// Geometries, vertices and triangles of the body and of the wheels, each level that has any.
    fn counts(&self) -> Vec<(&'static str, [usize; 3], [usize; 3])> {
        let mut out = Vec::new();
        for level in LEVELS.into_iter().chain(["hi"]) {
            let sum = |wheel: bool| {
                let gs = self.parts.iter().filter(|p| p.level == level && p.wheel.is_some() == wheel).flat_map(|p| &p.drawable.geometries);
                gs.fold([0; 3], |[g, v, t], a| [g + 1, v + a.positions.len(), t + a.indices.len() / 3])
            };
            let (body, wheels) = (sum(false), sum(true));
            if body[0] + wheels[0] > 0 {
                out.push((level, body, wheels));
            }
        }
        out
    }
}

/// What came of the textures of the car's shaders.
#[derive(Default)]
struct Textures {
    written: usize,
    /// Names whose pixels are not in the files.
    away: Vec<String>,
    /// Geometries whose shader names no diffuse texture.
    bare: usize,
}

/// Whether two textures of one name are the same picture.
fn same(a: &Texture, b: &Texture) -> bool {
    let shape = |t: &Texture| (t.width, t.height, t.depth, t.format.dxgi, t.levels);
    shape(a) == shape(b) && a.data == b.data
}

/// The pictures inside the car's files. The key of one is the hash of its name, and above that the number of the others of
/// that name before it, as a wheel or the `_hi.yft` can have another picture of the same name.
#[derive(Default)]
struct Pictures<'a> {
    all: Vec<(u64, &'a Texture)>,
    /// The pictures of a name, in the order of their keys.
    names: HashMap<u32, Vec<&'a Texture>>,
    /// The key by file, dictionary and name.
    keys: HashMap<(usize, usize, u32), u64>,
    /// The key of the first one of a name in a file.
    first: HashMap<(usize, u32), u64>,
}

impl<'a> Pictures<'a> {
    fn new(files: &'a [File]) -> Self {
        let mut out = Pictures::default();
        for (f, (root, t)) in files.iter().enumerate().flat_map(|(f, file)| file.textures.iter().map(move |t| (f, t))) {
            let hash = joaat(&t.name);
            let of = out.names.entry(hash).or_default();
            let n = of.iter().position(|o| same(o, t)).unwrap_or(of.len());
            let key = hash as u64 | (n as u64) << 32;
            if n == of.len() {
                of.push(t);
                out.all.push((key, t));
            }
            out.keys.insert((f, *root, hash), key);
            out.first.entry((f, hash)).or_insert(key);
        }
        out
    }

    /// The picture `name` is for the shaders of `group`: from their own dictionary, the body's, the rest of the file, or
    /// the other file.
    fn find(&self, files: &[File], file: usize, group: usize, name: &str) -> Option<u64> {
        let hash = joaat(name);
        let own = [group, 0].into_iter().filter_map(|g| files[file].groups[g].dictionary).find_map(|root| self.keys.get(&(file, root, hash)));
        own.or_else(|| [file, 1 - file].iter().find_map(|&f| self.first.get(&(f, hash)))).copied()
    }

    fn get(&self, key: u64) -> Option<&'a Texture> {
        self.names.get(&(key as u32))?.get((key >> 32) as usize).copied()
    }
}

/// The car as glTF binary. What the glTF format has no place for is in the `vicerpf` extras: a bone's tag, a mesh's
/// level and wheel, a primitive's shader, a material's shader and all its maps, and on the scene the doors, the extras,
/// the wheels and how far each level is seen.
fn write(car: &mut Car, name: &str) -> Result<(Vec<u8>, Textures)> {
    write_up_to(car, name, MOST_PICTURES)
}

/// `write` with up to `most` bytes of pictures. The first one over that and all after it are left out.
fn write_up_to(car: &mut Car, name: &str, most: usize) -> Result<(Vec<u8>, Textures)> {
    let inside = Pictures::new(&car.files);
    for p in &mut car.parts {
        let keys = |m: &str| car.files[p.file].groups[p.group].shaders.iter()
            .map(|s| map(s, m).map(|n| inside.find(&car.files, p.file, p.group, n).unwrap_or(joaat(n) as u64))).collect();
        (p.drawable.diffuse, p.drawable.bump) = (keys("DiffuseSampler"), keys("BumpSampler"));
    }
    let (mut written, mut failed) = (BTreeSet::new(), BTreeMap::new());
    // None when they are full
    let mut room = Some(most);
    let ds: Vec<Drawable> = car.parts.iter_mut().map(|p| std::mem::replace(&mut p.drawable, part(Vec::new(), String::new()))).collect();
    let glb = model::glb_gta5(name, &ds, &mut |h| {
        let t = inside.get(h)?;
        let png = if room.is_some() { ytd::as_png(t) } else { Err(String::new()) };
        // one that has no PNG form takes no room
        if let (Some(left), Ok(png)) = (room, &png) {
            room = left.checked_sub(png.len());
        }
        let png = if room.is_some() { png } else { Err(format!("the pictures would take more than {} MB", most >> 20)) };
        png.inspect(|_| {
            written.insert(h);
        }).map_err(|why| failed.insert(h, why)).ok()
    });
    car.parts.iter_mut().zip(ds).for_each(|(p, d)| p.drawable = d);
    let glb = glb?;
    let mut out = Textures { written: written.len(), ..Default::default() };
    let mut away = BTreeSet::new();
    let unread: BTreeSet<&(String, String)> = car.files.iter().flat_map(|f| &f.unread).collect();
    let said: HashSet<&str> = unread.iter().map(|l| l.0.as_str()).collect();
    for p in &car.parts {
        for g in p.drawable.geometries.iter().filter(|g| !g.positions.is_empty()) {
            let s = &car.files[p.file].groups[p.group].shaders[g.shader];
            let maps = [map(s, "DiffuseSampler"), map(s, "BumpSampler")];
            out.bare += maps[0].is_none() as usize;
            away.extend(maps.into_iter().flatten().filter(|n| inside.find(&car.files, p.file, p.group, n).is_none() && !said.contains(n.as_str())).cloned());
        }
    }
    out.away = away.into_iter().collect();
    let unwritten = inside.all.iter().filter(|(key, _)| !written.contains(key)).map(|(key, t)| {
        (t.name.clone(), failed.remove(key).unwrap_or_else(|| "no geometry has it as its diffuse texture or normal map".to_string()))
    });
    let mut textures: Vec<(String, String)> = unread.into_iter().cloned().chain(unwritten).collect();
    let more = textures.len().saturating_sub(MOST_LISTED);
    if more > 0 {
        textures.truncate(MOST_LISTED);
        textures.push((format!("{more} more textures inside"), format!("only the first {MOST_LISTED} are listed")));
    }
    car.left.extend(textures);

    let length = u32_at(&glb, 12)? as usize;
    let mut doc: Value = serde_json::from_slice(&glb[20..20 + length])?;
    let joints: Vec<usize> = doc["skins"][0]["joints"].as_array().into_iter().flatten().filter_map(|j| j.as_u64().map(|j| j as usize)).collect();
    for (node, tag) in joints.into_iter().zip(&car.files[0].skeleton.tags) {
        doc["nodes"][node]["extras"] = json!({ "vicerpf": { "tag": tag } });
    }
    let mut materials = Vec::new();
    for mesh in doc["meshes"].as_array_mut().into_iter().flatten() {
        let mut of = None;
        for p in mesh["primitives"].as_array_mut().into_iter().flatten() {
            let at = |p: &Value, k: &str| p["extras"]["vicerpf"][k].as_u64().unwrap_or(0) as usize;
            let part = &car.parts[at(p, "drawable")];
            let shader = part.drawable.geometries[at(p, "geometry")].shader;
            p["extras"]["vicerpf"]["shader"] = shader.into();
            if let Some(m) = p["material"].as_u64() {
                materials.push((m as usize, part, shader));
            }
            of = Some(part);
        }
        if let Some(part) = of {
            let wheel = part.wheel.as_ref().map(|w| w.bone);
            mesh["extras"] = json!({ "vicerpf": { "level": part.level, "file": (["car", "hi"][part.file]), "wheel": wheel } });
        }
    }
    let mut used = 0;
    for (m, part, shader) in materials {
        let s = &car.files[part.file].groups[part.group].shaders[shader];
        used += s.textures.iter().map(|t| t.1.len() + 64).sum::<usize>();
        ensure!(used <= MOST_MAPS, "its geometries name the same textures over and over");
        let maps: BTreeMap<String, &String> = s.textures.iter().map(|(p, t)| (known(*p, &PARAMETERS, ""), t)).collect();
        doc["materials"][m]["extras"] = json!({ "vicerpf": { "shader": shader, "name": known(s.name, &SHADERS, "vehicle_"), "maps": maps } });
    }
    doc["scenes"][0]["extras"] = json!({ "vicerpf": { "doors": doors(car), "extras": car.extras(), "wheels": wheels(car), "distances": car.files[0].distances } });
    let mut text = serde_json::to_vec(&doc)?;
    text.resize(text.len().next_multiple_of(4), b' ');
    let rest = &glb[20 + length..];
    let total = u32::try_from(20 + text.len() + rest.len()).context("the model is over 4 GiB")?;
    Ok(([&glb[..8], &total.to_le_bytes(), &(text.len() as u32).to_le_bytes(), b"JSON", &text, rest].concat(), out))
}

fn doors(car: &Car) -> Value {
    car.doors().iter().map(|(n, bone)| json!({ "number": n, "bone": bone })).collect()
}

fn wheels(car: &Car) -> Value {
    car.wheels().iter().map(|w| json!({ "bone": w.bone, "from": w.from, "turned": w.turned })).collect()
}

/// `vicerpf gta5 car`: writes the glTF and says what was left out.
pub fn print(yft: &Path, hi: Option<&Path>, out: &Path, json: bool) -> Result<()> {
    ensure!(out.extension().is_some_and(|e| e.eq_ignore_ascii_case("glb")), "{}: give the .glb file to write", out.display());
    ensure!(!out.exists(), "{} is there already: give another name", out.display());
    let open = |p: &Path| std::fs::read(p).map_err(Into::into).and_then(|d| read(&d)).with_context(|| p.display().to_string());
    let name = yft.file_stem().context("no file name")?.to_string_lossy();
    let (main, hi) = (open(yft)?, hi.map(open).transpose()?);
    let mut car = build(main, hi).with_context(|| yft.display().to_string())?;
    let (glb, t) = write(&mut car, &name).with_context(|| yft.display().to_string())?;
    ydr::write_new(&[(out, glb)])?;
    let (size, counts, bones) = (car.size(), car.counts(), car.bones().len());
    if json {
        let sum = |[g, v, t]: [usize; 3]| json!({ "geometries": g, "vertices": v, "triangles": t });
        println!("{}", json!({ "file": crate::shown(out), "bones": bones, "size": size,
            "levels": counts.iter().map(|(l, body, wheels)| json!({ "level": l, "body": sum(*body), "wheels": sum(*wheels) })).collect::<Vec<_>>(),
            "distances": car.files[0].distances, "wheels": wheels(&car), "doors": doors(&car), "extras": car.extras(),
            "textures": t.written, "textures_elsewhere": t.away, "geometries_without_texture": t.bare,
            "left_out": car.left.iter().map(|(n, why)| json!({ "name": n, "why": why })).collect::<Vec<_>>() }));
        return Ok(());
    }
    println!("{}: {bones} bones, {:.2} x {:.2} x {:.2} m, {} textures", out.display(), size[0], size[1], size[2], t.written);
    for (l, b, w) in counts {
        println!("  level {l}: body {} triangles, {} vertices, {} geometries; wheels {} triangles, {} vertices, {} geometries", b[2], b[1], b[0], w[2], w[1], w[0]);
    }
    let said = |what: &str, all: Vec<String>| println!("  {what}: {}", if all.is_empty() { "none".to_string() } else { all.join(", ") });
    said("wheels", car.wheels().iter().map(|w| if w.from == w.bone { w.bone.to_string() } else { format!("{} (the model of {})", w.bone, w.from) }).collect());
    said("doors", car.doors().iter().map(|d| d.1.to_string()).collect());
    said("extras", car.extras().iter().map(|e| e.to_string()).collect());
    for n in &t.away {
        println!("  {n}: its pixels are not in the .yft, look for a .ytd that has it");
    }
    if t.bare > 0 {
        println!("  {} geometries have a shader that names no diffuse texture", t.bare);
    }
    for (n, why) in &car.left {
        println!("  left out: {n}: {why}");
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ydr::tests::{add, floats, ptr, put};

    /// The bones of the made car: name, parent, position. The door is turned a quarter around Z.
    const BONES: [(&str, i16, [f32; 3]); 10] = [("chassis", -1, [0.0, 0.0, 1.0]), ("door_dside_f", 0, [-1.0, 0.0, 0.0]), ("wheel_lf", 0, [-1.0, 2.0, -1.0]),
        ("wheel_rf", 0, [1.0, 2.0, -1.0]), ("wheel_lr", 0, [-1.0, -2.0, -1.0]), ("wheel_rr", 0, [1.0, -2.0, -1.0]), ("extra_10", 1, [0.0, 0.0, 0.5]),
        ("extra_2", 0, [0.0; 3]), ("extralight_1", 0, [0.0; 3]), ("boot", 0, [0.0; 3])];

    /// A geometry of one triangle, (0,0,0) (1,0,0) (0,2,0), its normals at -x: position, weights and bones when it has
    /// them, normal, texture coordinates.
    pub(crate) fn triangle(v: &mut Vec<u8>, weights: Option<([[u8; 4]; 2], &[u16])>) -> usize {
        let mut data = Vec::new();
        for p in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]] {
            data.extend(floats(&p));
            data.extend(weights.iter().flat_map(|w| w.0.concat()));
            data.extend(floats(&[-1.0, 0.0, 0.0, 0.25, 0.75]));
        }
        let (flags, stride) = if weights.is_some() { (0x4Fu32, 40u16) } else { (0x49, 32) };
        let data = add(v, &data);
        let decl = add(v, &[&flags.to_le_bytes()[..], &(stride as u32).to_le_bytes(), &0x7755_5555_5599_6996u64.to_le_bytes()].concat());
        let vb = add(v, &[0; 0x40]);
        put(v, vb + 8, &stride.to_le_bytes());
        put(v, vb + 0x10, &ptr(data));
        put(v, vb + 0x18, &3u32.to_le_bytes());
        put(v, vb + 0x30, &ptr(decl));
        let numbers = add(v, &[0u16, 1, 2].map(u16::to_le_bytes).concat());
        let ib = add(v, &[0; 0x20]);
        put(v, ib + 8, &3u32.to_le_bytes());
        put(v, ib + 0x10, &ptr(numbers));
        let g = add(v, &[0; 0x80]);
        put(v, g + 0x18, &ptr(vb));
        put(v, g + 0x38, &ptr(ib));
        put(v, g + 0x58, &3u32.to_le_bytes());
        if let Some((_, list)) = weights.filter(|w| !w.1.is_empty()) {
            let at = add(v, &list.iter().flat_map(|b| b.to_le_bytes()).collect::<Vec<u8>>());
            put(v, g + 0x68, &ptr(at));
            put(v, g + 0x72, &(list.len() as u16).to_le_bytes());
        }
        g
    }

    /// Gives `drawable` a level of models, each one geometry with its shader and what it is bound to.
    pub(crate) fn level_of(v: &mut Vec<u8>, drawable: usize, level: usize, models: &[(usize, u16, u32)]) {
        let models: Vec<[u8; 8]> = models.iter().map(|&(g, shader, bind)| {
            let (list, of) = (add(v, &ptr(g)), add(v, &shader.to_le_bytes()));
            let m = add(v, &[0; 0x30]);
            put(v, m + 8, &ptr(list));
            put(v, m + 0x10, &1u16.to_le_bytes());
            put(v, m + 0x20, &ptr(of));
            put(v, m + 0x28, &bind.to_le_bytes());
            ptr(m)
        }).collect();
        let list = add(v, &models.concat());
        let level_ = add(v, &[&ptr(list)[..], &(models.len() as u64).to_le_bytes()].concat());
        put(v, drawable + 0x50 + 8 * level, &ptr(level_));
    }

    /// Gives `drawable` shaders, each with a diffuse texture that is only named.
    pub(crate) fn shaders(v: &mut Vec<u8>, drawable: usize, names: &[&str]) {
        let list: Vec<[u8; 8]> = names.iter().map(|name| {
            let name = add(v, format!("{name}\0").as_bytes());
            let t = add(v, &[0; 0x90]);
            put(v, t + 0x28, &ptr(name));
            let at = add(v, &[0; 16 * 2 + 8]);
            put(v, at + 8, &ptr(t));
            put(v, at + 24, &ptr(t));
            put(v, at + 32, &["DiffuseSampler", "DirtSampler"].map(joaat).map(u32::to_le_bytes).concat());
            let s = add(v, &[0; 0x20]);
            put(v, s, &ptr(at));
            put(v, s + 8, &joaat("vehicle_paint1").to_le_bytes());
            v[s + 0x10] = 2;
            ptr(s)
        }).collect();
        let list = add(v, &list.concat());
        let group = add(v, &[0; 0x20]);
        put(v, group + 0x10, &ptr(list));
        put(v, group + 0x18, &(names.len() as u16).to_le_bytes());
        put(v, drawable + 0x10, &ptr(group));
    }

    /// A `.yft` made here. High: a part with weights on the boot and the chassis, and one fixed to the door. Low: one on
    /// the chassis. The left front wheel has two levels and a second model, the left rear one its own shader, and the
    /// chassis a model that is not converted and a damaged one.
    fn made() -> Vec<u8> {
        let mut v = vec![0u8; 0x130];
        let car = add(&mut v, &[0; 0xB0]);
        put(&mut v, 0x30, &ptr(car));
        put(&mut v, car + 0x70, &floats(&[60.0, 120.0, 250.0, 9998.0]));
        shaders(&mut v, car, &["paint", "tyre"]);
        let mut bones = Vec::new();
        for (i, (name, parent, at)) in BONES.into_iter().enumerate() {
            let name = add(&mut v, format!("{name}\0").as_bytes());
            let mut b = [0; 0x50];
            let half = std::f32::consts::FRAC_1_SQRT_2;
            put(&mut b, 0, &floats(&if i == 1 { [0.0, 0.0, half, half] } else { [0.0, 0.0, 0.0, 1.0] }));
            put(&mut b, 0x10, &floats(&at));
            put(&mut b, 0x20, &floats(&[1.0; 3]));
            put(&mut b, 0x32, &parent.to_le_bytes());
            put(&mut b, 0x38, &ptr(name));
            put(&mut b, 0x44, &(100 * i as u16).to_le_bytes());
            bones.extend(b);
        }
        let bones = add(&mut v, &bones);
        let s = add(&mut v, &[0; 0x60]);
        put(&mut v, s + 0x20, &ptr(bones));
        put(&mut v, s + 0x5E, &(BONES.len() as u16).to_le_bytes());
        put(&mut v, car + 0x18, &ptr(s));
        let (weighted, fixed, far) = (triangle(&mut v, Some(([[192, 63, 0, 0], [1, 0, 0, 0]], &[0, 9]))), triangle(&mut v, None), triangle(&mut v, None));
        level_of(&mut v, car, 0, &[(weighted, 1, 0x0000_0100), (fixed, 0, 0x0100_0000)]);
        level_of(&mut v, car, 2, &[(far, 0, 0)]);
        let children: Vec<[u8; 8]> = [2u16, 2, 4, 0].map(|bone| {
            let d = add(&mut v, &[0; 0xB0]);
            let g = triangle(&mut v, None);
            level_of(&mut v, d, 0, &[(g, (bone == 2) as u16, 0)]);
            if bone == 2 {
                level_of(&mut v, d, 1, &[(g, 1, 0)]);
            }
            if bone == 4 {
                shaders(&mut v, d, &["rear_tyre"]);
            }
            let c = add(&mut v, &[0; 0xB0]);
            put(&mut v, c + 0x12, &(100 * bone).to_le_bytes());
            put(&mut v, c + 0xA0, &ptr(d));
            if bone == 0 {
                put(&mut v, c + 0xA8, &ptr(d));
            }
            ptr(c)
        }).to_vec();
        let list = add(&mut v, &children.concat());
        let physics = add(&mut v, &[0; 0x120]);
        put(&mut v, physics + 0xD0, &ptr(list));
        v[physics + 0x11E] = 4;
        let group = add(&mut v, &[0; 0x20]);
        put(&mut v, group + 0x10, &ptr(physics));
        put(&mut v, 0xF0, &ptr(group));
        put(&mut v, 0x120, &ptr(group));
        v
    }

    fn file(v: Vec<u8>) -> Vec<u8> {
        ytd::resource(YFT, v, Vec::new())
    }

    /// A prop of two triangles, one on `tyre`, a shader that lets you see through it, and one on `paint`. Four of its parts
    /// have a model of their own.
    pub(crate) fn see_through_in_part() -> Vec<u8> {
        let mut v = made();
        let r = R { d: &v, virt: v.len() };
        let list = [0x30, 0x10, 0x10].iter().fold(0, |o, k| r.ptr(o + k).unwrap().unwrap());
        let tyre = r.ptr(list + 8).unwrap().unwrap();
        v[tyre + 0x11] = 2;
        file(v)
    }

    /// A `.yft` that has these bones and no mesh: name, parent, position.
    pub(crate) fn only_bones(of: &[(&str, i16, [f32; 3])]) -> Vec<u8> {
        let mut v = vec![0u8; 0x130];
        let car = add(&mut v, &[0; 0xB0]);
        put(&mut v, 0x30, &ptr(car));
        let mut bones = Vec::new();
        for (name, parent, at) in of {
            let name = add(&mut v, format!("{name}\0").as_bytes());
            let mut b = [0; 0x50];
            put(&mut b, 0, &floats(&[0.0, 0.0, 0.0, 1.0]));
            put(&mut b, 0x10, &floats(at));
            put(&mut b, 0x20, &floats(&[1.0; 3]));
            put(&mut b, 0x32, &parent.to_le_bytes());
            put(&mut b, 0x38, &ptr(name));
            bones.extend(b);
        }
        let bones = add(&mut v, &bones);
        let s = add(&mut v, &[0; 0x60]);
        put(&mut v, s + 0x20, &ptr(bones));
        put(&mut v, s + 0x5E, &(of.len() as u16).to_le_bytes());
        put(&mut v, car + 0x18, &ptr(s));
        file(v)
    }

    #[test]
    fn the_bones_are_read_without_the_meshes() {
        let whole = file(made());
        let (got, all) = (bones(&whole).unwrap(), body(&whole).unwrap().bones);
        let of = |b: &[Bone]| b.iter().map(|b| (b.name.clone(), b.parent, b.translation)).collect::<Vec<_>>();
        assert_eq!(of(&got), of(&all));
        assert_eq!(of(&bones(&only_bones(&BONES)).unwrap()), of(&all));
        assert!(bones(&ytd::resource(ydr::YDR, made(), Vec::new())).is_err());
        assert!(bones(&file(vec![0; 0x130])).is_err());
    }

    fn close(a: [f32; 3], b: [f32; 3]) {
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5), "{a:?} is not {b:?}");
    }

    /// The parts of the made car are the left front wheel twice, the left rear one and the chassis.
    #[test]
    fn a_wheel_has_the_size_of_its_collision() {
        let mut v = made();
        assert!(body(&file(v.clone())).unwrap().wheels.is_empty());
        let shapes = [(12, [0.125, 0.35, 0.35]), (12, [0.5, 0.5, 0.5]), (13, [0.25, 0.375, 0.4]), (3, [2.0; 3])].map(|(kind, high)| {
            let at = add(&mut v, &[0; 0x80]);
            v[at + 0x10] = kind;
            put(&mut v, at + 0x20, &floats(&high));
            ptr(at)
        });
        let list = add(&mut v, &shapes.concat());
        let all = add(&mut v, &[0; 0xB0]);
        put(&mut v, all + 0x70, &ptr(list));
        put(&mut v, all + 0xA0, &4u16.to_le_bytes());
        v[all + 0x10] = 10;
        let r = R { d: &v, virt: v.len() };
        let physics = physics(&r).unwrap().unwrap();
        put(&mut v, physics + 0xE8, &ptr(all));
        assert_eq!(body(&file(v.clone())).unwrap().wheels, [("wheel_lf".to_string(), [0.35, 0.125]), ("wheel_lr".to_string(), [0.4, 0.25])]);
        // collision that can't be read is no reason to stop
        put(&mut v, all + 0x70, &ptr(0x0FFF_0000));
        assert!(body(&file(v.clone())).unwrap().wheels.is_empty());
        put(&mut v, all + 0x70, &ptr(list));
        v[all + 0x10] = 4;
        assert!(body(&file(v)).unwrap().wheels.is_empty());
    }

    /// A material says 2 and the number of one of the car's colours, or a colour of its own. 1 is the main one.
    #[test]
    fn a_shader_in_the_bodys_colour_is_known() {
        let mut v = made();
        let car = u64::from_le_bytes(v[0x30..0x38].try_into().unwrap()) as usize & 0xFF_FFFF;
        let colours: [Option<[f32; 4]>; 6] = [Some([2.0, 1.0, 1.0, 0.0]), Some([2.0, 5.0, 5.0, 0.0]), Some([1.0, 1.0, 1.0, 0.0]), Some([2.0, 2.0, 2.0, 0.0]), Some([f32::NAN; 4]), None];
        let list: Vec<[u8; 8]> = colours.iter().map(|c| {
            // the parameters, their values, then the names
            let at = add(&mut v, &[0; 16 + 16 + 4]);
            v[at] = 1;
            let to = c.map_or(ptr(0xFF_FF00), |_| ptr(at + 16));
            put(&mut v, at + 8, &to);
            put(&mut v, at + 16, &floats(&c.unwrap_or([2.0, 1.0, 1.0, 0.0])));
            put(&mut v, at + 32, &joaat("matDiffuseColor").to_le_bytes());
            let s = add(&mut v, &[0; 0x20]);
            put(&mut v, s, &ptr(at));
            v[s + 0x10] = 1;
            ptr(s)
        }).collect();
        let list = add(&mut v, &list.concat());
        let group = add(&mut v, &[0; 0x20]);
        put(&mut v, group + 0x10, &ptr(list));
        put(&mut v, group + 0x18, &6u16.to_le_bytes());
        put(&mut v, car + 0x10, &ptr(group));
        assert_eq!(body(&file(v)).unwrap().painted, [true, false, false, false, false, false]);
    }

    /// A prop has its model where its bones put it, then its cloth with the shaders and textures of that.
    #[test]
    fn a_prop_stands_with_its_cloth() {
        let mut v = made();
        let read = |v: &[u8]| ydr::read_prop(&file(v.to_vec()), "parasol").unwrap();
        let plain = read(&v);
        assert_eq!((plain.drawable.geometries.len(), plain.apart, plain.maps.len(), plain.shaders.len()), (2, 4, 2, 2));
        assert!(plain.collision.triangles.is_empty() && plain.collision.left.is_empty() && plain.lights.is_empty() && plain.dictionaries.is_empty());
        assert_eq!(plain.left.last().unwrap().0, "the bones that move its parts");
        // no car, so none of its parts has a model. Its cloth has no skeleton here
        let r = R { d: &v, virt: v.len() };
        let (body, physics) = (r.ptr(0x30).unwrap().unwrap(), physics(&r).unwrap().unwrap());
        let group = r.ptr(body + 0x10).unwrap().unwrap();
        v[physics + 0x11E] = 0;
        let cloth = add(&mut v, &[0; 0xB0]);
        shaders(&mut v, cloth, &["pole", "canopy"]);
        let top = triangle(&mut v, None);
        level_of(&mut v, cloth, 0, &[(top, 1, 0)]);
        // the corners of cloth have small normals and texture coordinates
        let small: Vec<u8> = [[0.0, 0.0], [1.0, 0.0], [0.0, 2.0]].iter().flat_map(|p| [&floats(&[p[0], p[1], 0.0])[..], &[0, 129, 0, 0], &[0x00, 0x34, 0x00, 0xBC]].concat()).collect();
        let small = add(&mut v, &small);
        let r = R { d: &v, virt: v.len() };
        let vb = r.ptr(top + 0x18).unwrap().unwrap();
        let decl = r.ptr(vb + 0x30).unwrap().unwrap();
        put(&mut v, vb + 8, &20u16.to_le_bytes());
        put(&mut v, vb + 0x10, &ptr(small));
        put(&mut v, decl + 4, &20u32.to_le_bytes());
        put(&mut v, decl + 8, &0x0100_A006u64.to_le_bytes());
        put(&mut v, 0xF8, &ptr(cloth));
        let of_cloth = R { d: &v, virt: v.len() }.ptr(cloth + 0x10).unwrap().unwrap();
        for (group, bucket) in [(group, 0), (of_cloth, 3)] {
            let dictionary = add(&mut v, &[0; 0x40]);
            put(&mut v, group + 8, &ptr(dictionary));
            let r = R { d: &v, virt: v.len() };
            let shader = r.ptr(r.ptr(group + 0x10).unwrap().unwrap() + 8).unwrap().unwrap();
            v[shader + 0x11] = bucket;
        }
        // a lamp on the door's bone, and one on none
        let lights = add(&mut v, &[0; 0xA8 * 2]);
        for (at, tag) in [(lights, 100u16), (lights + 0xA8, 7)] {
            put(&mut v, at + 8, &floats(&[1.0, 0.0, 0.0]));
            put(&mut v, at + 0x24, &tag.to_le_bytes());
        }
        put(&mut v, 0x110, &ptr(lights));
        put(&mut v, 0x118, &2u16.to_le_bytes());
        // collision: a part of it is the cloth, which has none
        let cube = add(&mut v, &[0; 0x80]);
        v[cube + 0x10] = 3;
        put(&mut v, cube + 0x20, &floats(&[1.0; 3]));
        put(&mut v, cube + 0x30, &floats(&[-1.0; 3]));
        let list = add(&mut v, &[[0; 8], ptr(cube)].concat());
        let all = add(&mut v, &[0; 0xB0]);
        v[all + 0x10] = 10;
        put(&mut v, all + 0x70, &ptr(list));
        put(&mut v, all + 0xA0, &2u16.to_le_bytes());
        put(&mut v, physics + 0xE8, &ptr(all));
        let m = read(&v);
        let [weighted, fixed, canopy] = &m.drawable.geometries[..] else { panic!("{}", m.drawable.geometries.len()) };
        close(weighted.positions[1], [1.0, 0.0, 0.0]);
        close(fixed.positions[1], [-1.0, 1.0, 1.0]);
        close(fixed.normals[0], [0.0, -1.0, 0.0]);
        close(canopy.positions[1], [1.0, 0.0, 0.0]);
        assert_eq!((canopy.normals[2], canopy.uvs.as_ref().unwrap()[2]), ([0.0, -1.0, 0.0], [0.25, -1.0]));
        assert!(m.drawable.geometries.iter().all(|g| g.joints.is_empty() && g.weights.is_empty()));
        assert_eq!([weighted, fixed, canopy].map(|g| m.maps[g.shader].0.as_deref().unwrap()), ["tyre", "paint", "canopy"]);
        assert_eq!([weighted, canopy].map(|g| m.shaders[g.shader].as_ref().unwrap().bucket), [0, 3]);
        assert_eq!((m.maps.len(), m.shaders.len(), m.dictionaries.len(), m.apart), (4, 4, 2, 0));
        assert_eq!(m.collision.left, BTreeMap::from([("box", 1)]));
        close(m.lights[0], [-1.0, 1.0, 1.0]);
        close(m.lights[1], [1.0, 0.0, 0.0]);
        // and that collision goes into a prop
        let (d, notes) = crate::zbn::convert(&file(v.clone()), &IDENTITY).unwrap();
        assert!(d.len() > 16, "{notes:?}");
        put(&mut v, 0xF0, &[0; 8]);
        let e = crate::zbn::convert(&file(v.clone()), &IDENTITY).err().unwrap();
        assert!(format!("{e:#}").contains(".yft has no collision"), "{e:#}");
        // the same dictionary in both is read once
        let r = R { d: &v, virt: v.len() };
        let one = r.ptr(group + 8).unwrap().unwrap();
        put(&mut v, of_cloth + 8, &ptr(one));
        assert_eq!(read(&v).dictionaries, [one]);
    }

    fn document(glb: &[u8]) -> Value {
        serde_json::from_slice(&glb[20..20 + u32_at(glb, 12).unwrap() as usize]).unwrap()
    }

    /// Bones, weights through the geometry's own list, a part fixed to a turned bone, and each level in its own mesh.
    #[test]
    fn the_body_is_on_its_bones() {
        let car = build(read(&file(made())).unwrap(), None).unwrap();
        assert_eq!(car.bones().iter().map(|b| (b.name.as_str(), b.parent)).collect::<Vec<_>>(), BONES.map(|b| (b.0, usize::try_from(b.1).ok())));
        assert_eq!(car.files[0].skeleton.tags[9], 900);
        let bodies: Vec<_> = car.parts.iter().filter(|p| p.wheel.is_none()).map(|p| (p.level, p.drawable.geometries.len())).collect();
        assert_eq!(bodies, [("high", 2), ("med", 0), ("low", 1), ("vlow", 0)]);
        let [weighted, fixed] = &car.parts[0].drawable.geometries[..] else { panic!() };
        // the weighted one is in the car's space already
        close(weighted.positions[1], [1.0, 0.0, 0.0]);
        assert_eq!((weighted.joints[0], weighted.weights[0], weighted.shader), ([9, 0, 0, 0, 0, 0, 0, 0], [192, 63, 0, 0, 0, 0, 0, 0], 1));
        close(fixed.positions[1], [-1.0, 1.0, 1.0]);
        close(fixed.positions[2], [-3.0, 0.0, 1.0]);
        close(fixed.normals[0], [0.0, -1.0, 0.0]);
        assert_eq!((fixed.joints[0][0], fixed.weights[0][0]), (1, 255));
        // a bone's inverse takes its own place to 0
        for (b, w) in car.bones().iter().zip(&car.files[0].skeleton.world) {
            close(place(&b.inverse_bind, place(w, [1.0, 2.0, 3.0])), [1.0, 2.0, 3.0]);
        }
        assert_eq!((car.extras(), car.doors()), (vec!["extra_2", "extra_10"], vec![(0, "door_dside_f"), (5, "boot")]));
        let left: Vec<&str> = car.left.iter().map(|l| l.0.as_str()).collect();
        assert_eq!(left, ["collision and physics", "the separate model on chassis", "the second model on wheel_lf", "damaged parts (1)", "how the windows break", "DirtSampler (3 shaders)"]);
    }

    /// A mirrored bone must not turn a part inside out: the triangle still looks the way its normal does.
    #[test]
    fn a_mirrored_part_keeps_its_outside() {
        let scaled = |s: [f32; 3]| [s[0], 0.0, 0.0, 0.0, 0.0, s[1], 0.0, 0.0, 0.0, 0.0, s[2], 0.0, 4.0, 5.0, 6.0, 1.0];
        let quarter = [0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        let mirror = scaled([-1.0, 1.0, 1.0]);
        for (m, corners) in [
            (IDENTITY, [0, 1, 2]),
            (quarter, [0, 1, 2]),
            (mirror, [0, 2, 1]),
            (then(&mirror, &quarter), [0, 2, 1]),
            (scaled([1.0, 1.0, -2.0]), [0, 2, 1]),
            // two sides mirrored are half a turn
            (scaled([-1.0, -1.0, 1.0]), [0, 1, 2]),
            (scaled([-1.0; 3]), [0, 2, 1]),
        ] {
            let normal = [0.0, 0.0, 1.0];
            let positions = vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
            let mut g = Geometry { positions, normals: vec![normal; 3], uvs: None, more_uvs: Vec::new(), indices: vec![0, 1, 2], shader: 0, joints: Vec::new(), weights: Vec::new() };
            hang(&mut g, &m, 3).unwrap();
            assert_eq!(g.indices, corners, "{m:?}");
            let p = corners.map(|c| g.positions[c as usize]);
            let (a, b): ([f32; 3], [f32; 3]) = (std::array::from_fn(|i| p[1][i] - p[0][i]), std::array::from_fn(|i| p[2][i] - p[0][i]));
            let face = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            assert!(face.iter().zip(g.normals[0]).map(|(f, n)| f * n).sum::<f32>() > 0.0, "{m:?}");
        }
    }

    /// Each wheel is at its own bone, and one that has no model of its own gets a left one turned around.
    #[test]
    fn wheels_on_both_sides() {
        let car = build(read(&file(made())).unwrap(), None).unwrap();
        let wheels: Vec<_> = car.wheels().iter().map(|w| (w.bone, w.from.clone(), w.turned)).collect();
        assert_eq!(wheels, [("wheel_lf", "wheel_lf", false), ("wheel_rf", "wheel_lf", true), ("wheel_lr", "wheel_lr", false), ("wheel_rr", "wheel_lr", true)].map(|(a, b, c)| (a, b.to_string(), c)));
        let of = |bone: &str, level: &str| car.parts.iter().find(|p| p.level == level && p.wheel.as_ref().is_some_and(|w| w.bone == bone));
        for (bone, at, side) in [("wheel_lf", [-1.0, 2.0, 0.0], 1.0), ("wheel_rf", [1.0, 2.0, 0.0], -1.0), ("wheel_lr", [-1.0, -2.0, 0.0], 1.0), ("wheel_rr", [1.0, -2.0, 0.0], -1.0)] {
            let g = &of(bone, "high").unwrap().drawable.geometries[0];
            close(g.positions[0], at);
            close(g.positions[1], [at[0] + side, at[1], at[2]]);
            close(g.positions[2], [at[0], at[1] + 2.0 * side, at[2]]);
            close(g.normals[0], [-side, 0.0, 0.0]);
            assert_eq!(car.bones()[g.joints[0][0] as usize].name, bone);
        }
        assert!(of("wheel_rf", "med").is_some() && of("wheel_rr", "med").is_none());
        assert_eq!((of("wheel_rr", "high").unwrap().group, of("wheel_rf", "high").unwrap().group), (1, 0));
    }

    /// The `_hi.yft` is one more level on the same bones, matched by name.
    #[test]
    fn the_hi_file_is_one_more_level() {
        let (main, mut hi) = (made(), made());
        // its boot has another name, and its first two wheels have changed places
        let boot = hi.windows(5).position(|w| w == b"boot\0").unwrap();
        hi[boot] = b'r';
        for (at, side) in hi.windows(9).enumerate().filter_map(|(i, w)| (w == b"wheel_lf\0").then_some((i, b'r')).or((w == b"wheel_rf\0").then_some((i, b'l')))).collect::<Vec<_>>() {
            hi[at + 6] = side;
        }
        let mut car = build(read(&file(main)).unwrap(), Some(read(&file(hi)).unwrap())).unwrap();
        let body = car.parts.iter().find(|p| p.level == "hi" && p.wheel.is_none()).unwrap();
        assert_eq!(body.drawable.geometries[0].joints[0], [0; 8]);
        for what in ["bones only the _hi.yft has: root", "more levels of the _hi.yft: med, low"] {
            assert!(car.left.iter().any(|l| l.0 == what), "{what}");
        }
        assert_eq!(car.parts.iter().filter(|p| p.level == "hi").count(), 5);
        let wheel = car.parts.iter().find(|p| p.level == "hi" && p.wheel.as_ref().is_some_and(|w| w.bone == "wheel_rf")).unwrap();
        assert!(!wheel.wheel.as_ref().unwrap().turned);
        close(wheel.drawable.geometries[0].positions[0], [1.0, 2.0, 0.0]);
        write(&mut car, "x").unwrap();
    }

    /// A `_hi.yft` with no high level gives nothing, and it says so.
    #[test]
    fn a_hi_file_with_no_high_level() {
        let said = |empty: std::ops::Range<usize>| {
            let mut hi = read(&file(made())).unwrap();
            for l in empty {
                hi.body[l].clear();
                hi.wheels.iter_mut().for_each(|w| w.levels[l].clear());
            }
            let car = build(read(&file(made())).unwrap(), Some(hi)).unwrap();
            assert!(!car.parts.iter().any(|p| p.level == "hi"));
            assert!(!car.left.iter().any(|l| l.0.starts_with("more levels")));
            car.left.into_iter().find(|l| l.0 == "the _hi.yft").unwrap().1
        };
        assert_eq!(said(0..1), "nothing of it is taken: it has no high level, only med, low");
        assert_eq!(said(0..4), "nothing of it is taken: it has no model");
    }

    /// The glTF has the car's structure in its extras, and a texture that is elsewhere is said and not an error.
    #[test]
    fn the_command_keeps_the_structure() {
        let dir = std::env::temp_dir().join(format!("vicerpf-yft-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("car.yft"), dir.join("car.glb"));
        std::fs::write(&from, file(made())).unwrap();
        let _ = std::fs::remove_file(&to);
        print(&from, None, &to, true).unwrap();
        assert!(print(&from, None, &to, false).unwrap_err().to_string().contains("there already"));
        let glb = std::fs::read(&to).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(u32_at(&glb, 8).unwrap() as usize, glb.len());
        assert_eq!(crate::modeledit::model_triangles(&glb).unwrap().len(), 9);
        let doc = document(&glb);
        let own = |v: &Value| v["extras"]["vicerpf"].clone();
        let joints = doc["skins"][0]["joints"].as_array().unwrap();
        let boot = &doc["nodes"][joints[9].as_u64().unwrap() as usize];
        assert_eq!((boot["name"].as_str(), own(boot)["tag"].as_u64()), (Some("boot"), Some(900)));
        let scene = own(&doc["scenes"][0]);
        assert_eq!(scene["doors"], json!([{ "number": 0, "bone": "door_dside_f" }, { "number": 5, "bone": "boot" }]));
        assert_eq!((&scene["extras"], &scene["distances"]), (&json!(["extra_2", "extra_10"]), &json!([60.0, 120.0, 250.0, 9998.0])));
        assert_eq!(scene["wheels"][3], json!({ "bone": "wheel_rr", "from": "wheel_lr", "turned": true }));
        let mesh = |level: &str, wheel: Value| doc["meshes"].as_array().unwrap().iter().find(|m| own(m) == json!({ "file": "car", "level": level, "wheel": wheel })).unwrap();
        let first = &mesh("high", Value::Null)["primitives"][0];
        assert_eq!(own(first)["shader"], 1);
        assert_eq!(own(&doc["materials"][first["material"].as_u64().unwrap() as usize]), json!({ "shader": 1, "name": "vehicle_paint1", "maps": { "DiffuseSampler": "tyre", "DirtSampler": "tyre" } }));
        let rear = &mesh("high", "wheel_rr".into())["primitives"][0];
        assert_eq!(own(&doc["materials"][rear["material"].as_u64().unwrap() as usize])["maps"]["DiffuseSampler"], "rear_tyre");
        let (_, t) = write(&mut build(read(&file(made())).unwrap(), None).unwrap(), "x").unwrap();
        assert_eq!((t.written, t.bare, t.away), (0, 0, ["paint", "rear_tyre", "tyre"].map(String::from).to_vec()));
    }

    /// A tuning part has no wheels and no physics, and is still a model.
    #[test]
    fn a_part_with_no_wheels() {
        let mut v = made();
        put(&mut v, 0xF0, &[0; 8]);
        let car = build(read(&file(v)).unwrap(), None).unwrap();
        assert_eq!((car.wheels().len(), car.parts.len()), (0, 4));
        assert_eq!(car.left.iter().filter(|l| l.1 == "the file has no model for it").count(), 4);
    }

    /// A shader of 255 parameters, all naming one texture of the longest name there is.
    fn wordy(v: &mut Vec<u8>) -> usize {
        let name = add(v, &[[0xFF; 255].as_slice(), &[0]].concat());
        let t = add(v, &[0; 0x90]);
        put(v, t + 0x28, &ptr(name));
        let parameters: Vec<u8> = (0..255).flat_map(|_| [[0; 8], ptr(t)].concat()).chain((0..255u32).flat_map(u32::to_le_bytes)).collect();
        let at = add(v, &parameters);
        let s = add(v, &[0; 0x20]);
        put(v, s, &ptr(at));
        v[s + 0x10] = 255;
        s
    }

    /// Gives `drawable` a list of shaders that is `n` times the one at `shader`.
    fn same_shader(v: &mut Vec<u8>, drawable: usize, shader: usize, n: u16) {
        let list = add(v, &ptr(shader).repeat(n as usize));
        let group = add(v, &[0; 0x20]);
        put(v, group + 0x10, &ptr(list));
        put(v, group + 0x18, &n.to_le_bytes());
        put(v, drawable + 0x10, &ptr(group));
    }

    /// Gives `drawable` one model that is `n` times the geometry at `g`.
    fn same_geometry(v: &mut Vec<u8>, drawable: usize, g: usize, n: u16, bind: u32) {
        level_of(v, drawable, 0, &[(g, 0, bind)]);
        let r = R { d: v, virt: v.len() };
        let model = [0x50, 0, 0].iter().fold(drawable, |o, &k| r.ptr(o + k).unwrap().unwrap());
        let (list, of) = (add(v, &ptr(g).repeat(n as usize)), add(v, &vec![0; 2 * n as usize]));
        put(v, model + 8, &ptr(list));
        put(v, model + 0x10, &n.to_le_bytes());
        put(v, model + 0x20, &ptr(of));
    }

    /// A `.yft` with a bone for each of the ten wheels. `fill` gives the car's drawable what it has, and returns the
    /// drawables of the first wheels.
    fn ten_wheels(fill: impl Fn(&mut Vec<u8>, usize) -> Vec<usize>) -> Vec<u8> {
        let mut v = vec![0u8; 0x130];
        let car = add(&mut v, &[0; 0xB0]);
        put(&mut v, 0x30, &ptr(car));
        let mut bones = Vec::new();
        for (i, name) in WHEELS.iter().enumerate() {
            let name = add(&mut v, format!("{name}\0").as_bytes());
            let mut b = [0; 0x50];
            put(&mut b, 0x32, &(-1i16).to_le_bytes());
            put(&mut b, 0x38, &ptr(name));
            put(&mut b, 0x44, &(i as u16).to_le_bytes());
            bones.extend(b);
        }
        let bones = add(&mut v, &bones);
        let s = add(&mut v, &[0; 0x60]);
        put(&mut v, s + 0x20, &ptr(bones));
        put(&mut v, s + 0x5E, &[10, 0]);
        put(&mut v, car + 0x18, &ptr(s));
        let children: Vec<[u8; 8]> = fill(&mut v, car).into_iter().enumerate().map(|(i, d)| {
            let c = add(&mut v, &[0; 0xB0]);
            put(&mut v, c + 0x12, &(i as u16).to_le_bytes());
            put(&mut v, c + 0xA0, &ptr(d));
            ptr(c)
        }).collect();
        let list = add(&mut v, &children.concat());
        let physics = add(&mut v, &[0; 0x120]);
        put(&mut v, physics + 0xD0, &ptr(list));
        v[physics + 0x11E] = children.len() as u8;
        let group = add(&mut v, &[0; 0x20]);
        put(&mut v, group + 0x10, &ptr(physics));
        put(&mut v, 0xF0, &ptr(group));
        v
    }

    /// The error for a small file whose parts share their data, all of it on one line.
    fn refused(name: &str, v: Vec<u8>) -> String {
        let d = file(v);
        assert!(d.len() < 1 << 20, "{name}: {} bytes", d.len());
        let e = format!("{:#}", read(&d).and_then(|f| build(f, None)).and_then(|mut car| write(&mut car, "x")).err().unwrap());
        assert!(!e.contains('\n'), "{e}");
        e
    }

    /// Geometries that share their vertices or their list of bones, in the body and in wheels that share a drawable.
    #[test]
    fn shared_geometries_are_refused() {
        // 20 times 640 KB of vertices in each of 11 drawables: none is too much alone
        let vertices = ten_wheels(|v, car| {
            let shader = add(v, &[0; 0x20]);
            same_shader(v, car, shader, 1);
            let g = triangle(v, None);
            let vb = R { d: v, virt: v.len() }.ptr(g + 0x18).unwrap().unwrap();
            let data = add(v, &vec![0; 32 * 20_000]);
            put(v, vb + 0x10, &ptr(data));
            put(v, vb + 0x18, &20_000u32.to_le_bytes());
            same_geometry(v, car, g, 20, 0);
            vec![car; 10]
        });
        let e = refused("vertices", vertices);
        assert!(e.contains("wheel_") && e.contains("the same vertices over and over"), "{e}");
        let bones = ten_wheels(|v, car| {
            let shader = add(v, &[0; 0x20]);
            same_shader(v, car, shader, 1);
            let g = triangle(v, Some(([[255, 0, 0, 0], [0; 4]], &[0; 0xFFFF])));
            same_geometry(v, car, g, 4096, 0x100);
            Vec::new()
        });
        let e = refused("bones", bones);
        assert!(e.contains("the same list of bones over and over"), "{e}");
        // one wheel of 4096 geometries, for all ten
        let wheels = ten_wheels(|v, _| {
            let wheel = add(v, &[0; 0xB0]);
            let shader = add(v, &[0; 0x20]);
            same_shader(v, wheel, shader, 1);
            let g = triangle(v, None);
            same_geometry(v, wheel, g, 4096, 0);
            vec![wheel]
        });
        let e = refused("wheels", wheels);
        assert!(e.contains("more than 4096 geometries, each wheel counted"), "{e}");
    }

    /// Shaders that share their parameters, over the body and the wheels, and geometries that share one shader.
    #[test]
    fn shared_texture_names_are_refused() {
        let shaders = ten_wheels(|v, car| {
            let shader = wordy(v);
            same_shader(v, car, shader, 5);
            let g = triangle(v, None);
            same_geometry(v, car, g, 1, 0);
            vec![car; 10]
        });
        let e = refused("names", shaders);
        assert!(e.contains("wheel_") && e.contains("name the same textures over and over"), "{e}");
        let geometries = ten_wheels(|v, car| {
            let shader = wordy(v);
            same_shader(v, car, shader, 1);
            let wheel = add(v, &[0; 0xB0]);
            let g = triangle(v, None);
            same_geometry(v, wheel, g, 400, 0);
            vec![wheel]
        });
        let e = refused("materials", geometries);
        assert!(e.contains("its geometries name the same textures over and over"), "{e}");
    }

    /// Dictionaries that share pixels: the car is still read, with the textures up to there.
    #[test]
    fn shared_pixels_are_left_out() {
        let v = ten_wheels(|v, car| {
            let shader = add(v, &[0; 0x20]);
            same_shader(v, car, shader, 1);
            let g = triangle(v, None);
            // 16 textures of the same 2 MB
            let textures: Vec<[u8; 8]> = (0..16).map(|i| {
                let name = add(v, format!("t{i}\0").as_bytes());
                let t = add(v, &[0; 0x90]);
                put(v, t + 0x28, &ptr(name));
                put(v, t + 0x50, &[2048u16, 2048, 1, 1024].map(u16::to_le_bytes).concat());
                put(v, t + 0x58, b"DXT1");
                v[t + 0x5D] = 1;
                put(v, t + 0x70, &0x6000_0000u64.to_le_bytes());
                ptr(t)
            }).collect();
            let list = add(v, &textures.concat());
            (0..10).map(|_| {
                let wheel = add(v, &[0; 0xB0]);
                same_geometry(v, wheel, g, 1, 0);
                let shader = add(v, &[0; 0x20]);
                same_shader(v, wheel, shader, 1);
                let group = R { d: v, virt: v.len() }.ptr(wheel + 0x10).unwrap().unwrap();
                let dictionary = add(v, &[0; 0x40]);
                put(v, dictionary + 0x30, &ptr(list));
                put(v, dictionary + 0x38, &[16, 0]);
                put(v, group + 8, &ptr(dictionary));
                wheel
            }).collect()
        });
        let d = ytd::resource(YFT, v, vec![0; 2 << 20]);
        let f = read(&d).unwrap();
        assert_eq!((f.wheels.len(), f.textures.len()), (10, 32));
        assert_eq!(f.left.iter().filter(|l| l.1.contains("the same pixels over and over")).count(), 1);
    }

    /// Gives the shaders of `drawable` a dictionary of textures of 4 x 4 DXT1, each with a name and where its pixels are.
    fn textures(v: &mut Vec<u8>, drawable: usize, of: &[(&str, u64)]) {
        wide_textures(v, drawable, of, 4);
    }

    /// `textures` of `side` x `side`.
    fn wide_textures(v: &mut Vec<u8>, drawable: usize, of: &[(&str, u64)], side: u16) {
        let list: Vec<[u8; 8]> = of.iter().map(|(name, at)| {
            let name = add(v, format!("{name}\0").as_bytes());
            let t = add(v, &[0; 0x90]);
            put(v, t + 0x28, &ptr(name));
            put(v, t + 0x50, &[side, side, 1, side / 2].map(u16::to_le_bytes).concat());
            put(v, t + 0x58, b"DXT1");
            v[t + 0x5D] = 1;
            put(v, t + 0x70, &(0x6000_0000 + at).to_le_bytes());
            ptr(t)
        }).collect();
        let list = add(v, &list.concat());
        let group = R { d: v, virt: v.len() }.ptr(drawable + 0x10).unwrap().unwrap();
        let dictionary = add(v, &[0; 0x40]);
        put(v, dictionary + 0x30, &ptr(list));
        put(v, dictionary + 0x38, &(of.len() as u16).to_le_bytes());
        put(v, group + 8, &ptr(dictionary));
    }

    /// A car with a body that shows `paint`, a left wheel that shows `tyre` and one that shows `tyre` and `paint`. The
    /// second wheel's `tyre` has other pixels, and its `paint` has the body's.
    fn painted() -> Vec<u8> {
        let v = ten_wheels(|v, car| {
            let g = triangle(v, None);
            shaders(v, car, &["paint"]);
            level_of(v, car, 0, &[(g, 0, 0)]);
            textures(v, car, &[("paint", 0), ("car_spec", 8)]);
            [(&["tyre"][..], &[("tyre", 16)][..]), (&["tyre", "paint"], &[("tyre", 24), ("paint", 32)])].into_iter().map(|(names, of)| {
                let wheel = add(v, &[0; 0xB0]);
                shaders(v, wheel, names);
                level_of(v, wheel, 0, &(0..names.len()).map(|s| (g, s as u16, 0)).collect::<Vec<_>>());
                textures(v, wheel, of);
                wheel
            }).collect()
        });
        // red, then its spec map, two kinds of tyre, and the same red again
        let block = |colour: u16| [&colour.to_le_bytes()[..], &[0; 6]].concat();
        ytd::resource(YFT, v, [0xF800, 0x1234, 0x07E0, 0x001F, 0xF800].map(block).concat())
    }

    /// Two pictures of one name are both kept, each where it belongs. The same picture is there once, and one that is not
    /// used is said.
    #[test]
    fn a_wheel_keeps_its_own_picture() {
        let mut car = build(read(&painted()).unwrap(), None).unwrap();
        let (glb, t) = write(&mut car, "x").unwrap();
        assert_eq!((t.written, t.away.len(), t.bare), (3, 0, 0));
        assert_eq!(document(&glb)["images"].as_array().unwrap().len(), 3);
        let shown = |bone: &str| write_keys(&painted(), bone);
        let tyre = joaat("tyre") as u64;
        assert_eq!((shown(""), shown("wheel_lf"), shown("wheel_rf")), (vec![joaat("paint") as u64], vec![tyre], vec![tyre | 1 << 32, joaat("paint") as u64]));
        let spec: Vec<_> = car.left.iter().filter(|l| l.0 == "car_spec").collect();
        assert_eq!(spec, [&("car_spec".to_string(), "no geometry has it as its diffuse texture or normal map".to_string())]);
        assert!(!car.left.iter().any(|l| l.0 == "tyre" || l.0 == "paint"));
        // the same file as the _hi.yft: nothing more
        let mut car = build(read(&painted()).unwrap(), Some(read(&painted()).unwrap())).unwrap();
        let (_, t) = write(&mut car, "x").unwrap();
        assert_eq!((t.written, car.left.iter().filter(|l| l.0 == "car_spec").count()), (3, 1));
        // no room for any of them
        let mut car = build(read(&painted()).unwrap(), None).unwrap();
        let (glb, t) = write_up_to(&mut car, "x", 1).unwrap();
        assert!(t.written == 0 && document(&glb)["images"].is_null());
        assert_eq!(car.left.iter().filter(|l| l.1.contains("the pictures would take more than")).count(), 3, "{:?}", car.left);
    }

    /// A car whose texture dictionaries are not where it says they are is still a car.
    #[test]
    fn a_car_without_its_textures() {
        let (v, p) = ytd::blocks(&painted()).unwrap();
        let inside = dictionaries(&v).unwrap();
        let end = 0x5000_0000 + v.len() as u64 - 8;
        for root in [inside.body.unwrap(), inside.parts[0].1] {
            let holder = v.windows(8).position(|w| w == (0x5000_0000 + root as u64).to_le_bytes()).unwrap();
            // outside the block, and too near its end
            for to in [0x12345, end] {
                let mut v = v.clone();
                put(&mut v, holder, &to.to_le_bytes());
                let car = build(read(&ytd::resource(YFT, v, p.clone())).unwrap(), None).unwrap();
                assert_eq!(car.left.iter().filter(|l| l.0 == "the textures inside").count(), 1, "0x{to:x}: {:?}", car.left);
            }
        }
    }

    /// The keys of the pictures the first level of a wheel shows, or the body's for no name.
    fn write_keys(d: &[u8], bone: &str) -> Vec<u64> {
        let car = build(read(d).unwrap(), None).unwrap();
        let inside = Pictures::new(&car.files);
        let p = car.parts.iter().find(|p| p.wheel.as_ref().map_or("", |w| w.bone) == bone).unwrap();
        car.files[0].groups[p.group].shaders.iter().map(|s| inside.find(&car.files, 0, p.group, map(s, "DiffuseSampler").unwrap()).unwrap()).collect()
    }

    /// A long list of unused textures is cut, and the last line says how many more there are.
    #[test]
    fn the_list_of_unused_textures_ends() {
        let v = ten_wheels(|v, car| {
            let g = triangle(v, None);
            shaders(v, car, &["paint"]);
            level_of(v, car, 0, &[(g, 0, 0)]);
            let names: Vec<String> = (0..MOST_LISTED + 5).map(|i| format!("t{i}")).collect();
            textures(v, car, &names.iter().map(|n| (n.as_str(), 0)).collect::<Vec<_>>());
            Vec::new()
        });
        let mut car = build(read(&ytd::resource(YFT, v, vec![0; 8])).unwrap(), None).unwrap();
        write(&mut car, "x").unwrap();
        assert_eq!(car.left.last().unwrap().0, "5 more textures inside");
        assert!(car.left.len() < MOST_LISTED + 20);
    }

    /// The command for textures reads the wheels' too, also when the body has none.
    #[test]
    fn the_textures_of_the_wheels() {
        let v = ytd::blocks(&painted()).unwrap();
        let inside = dictionaries(&v.0).unwrap();
        assert!(inside.body.is_some() && inside.left.is_empty());
        assert_eq!(inside.parts.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["the textures of wheel_lf", "the textures of wheel_rf"]);
        let names = |d: &[u8]| ytd::convert(d).map(|c| (c.done.into_iter().map(|t| t.name).collect::<Vec<_>>(), c.left));
        let (all, left) = names(&painted()).unwrap();
        assert_eq!(all, ["car_spec", "tyre", "paint"]);
        assert_eq!(left.len(), 1);
        assert!(left[0].0 == "tyre" && left[0].1.contains("has its name and other pixels"), "{left:?}");
        // a body with no dictionary
        let (mut v, p) = v;
        let r = R { d: &v, virt: v.len() };
        let group = [0x30, 0x10].iter().fold(0, |o, &k| r.ptr(o + k).unwrap().unwrap());
        put(&mut v, group + 8, &[0; 8]);
        assert_eq!(names(&ytd::resource(YFT, v, p)).unwrap().0, ["tyre", "paint"]);
        let e = names(&file(made())).unwrap_err().to_string();
        assert!(e.contains("no textures inside"), "{e}");
    }

    /// A broken dictionary of a wheel is said, and the other textures are written. The body's own is an error.
    #[test]
    fn a_broken_dictionary_of_a_wheel() {
        let (v, p) = ytd::blocks(&painted()).unwrap();
        let inside = dictionaries(&v).unwrap();
        let (body, wheel) = (inside.body.unwrap(), inside.parts[0].1);
        let list = |root: usize| R { d: &v, virt: v.len() }.ptr(root + 0x30).unwrap().unwrap();
        let first = R { d: &v, virt: v.len() }.ptr(list(wheel)).unwrap().unwrap();
        let group = [0x30, 0x10].iter().fold(0, |o, &k| R { d: &v, virt: v.len() }.ptr(o + k).unwrap().unwrap());
        let convert = |at: &[usize]| {
            let mut v = v.clone();
            at.iter().for_each(|&at| put(&mut v, at, &0x12345u64.to_le_bytes()));
            ytd::convert(&ytd::resource(YFT, v, p.clone())).map(|c| (c.done.into_iter().map(|t| t.name).collect::<Vec<_>>(), c.left)).map_err(|e| format!("{e:#}"))
        };
        // its list, the header of its texture, and the name of that
        for at in [wheel + 0x30, list(wheel), first + 0x28] {
            let (all, left) = convert(&[at]).unwrap();
            assert_eq!(all, ["car_spec", "tyre", "paint"], "0x{at:x}");
            assert_eq!(left.len(), 1, "{left:?}");
            assert!(left[0].0 == "the textures of wheel_lf" && left[0].1.contains("0x12345"), "{left:?}");
        }
        // where the wheel says its dictionary is
        let holder = v.windows(8).position(|w| w == (0x5000_0000 + wheel as u64).to_le_bytes()).unwrap();
        assert_eq!(convert(&[holder]).unwrap().1[0].0, "the textures of wheel_lf");
        // the physics: which wheels there are is not known
        let (all, left) = convert(&[0xF0]).unwrap();
        assert_eq!((all, left[0].0.as_str()), (vec!["car_spec".to_string(), "paint".to_string()], "the textures of the wheels"));
        for at in [body + 0x30, list(body), group + 8] {
            assert!(convert(&[at]).unwrap_err().contains("0x12345"), "0x{at:x}");
        }
        // nothing else inside: the error says what is wrong
        let mut v = v.clone();
        put(&mut v, group + 8, &[0; 8]);
        inside.parts.iter().for_each(|p| put(&mut v, p.1 + 0x30, &0x12345u64.to_le_bytes()));
        let e = ytd::convert(&ytd::resource(YFT, v, p)).err().unwrap().to_string();
        assert!(e.contains("the textures of wheel_lf: ") && e.contains("the textures of wheel_rf: "), "{e}");
    }

    /// A wheel whose textures go over a limit is cut there, and the ones after it are read. The body's are an error.
    #[test]
    fn a_wheel_with_too_many_textures() {
        // 40 textures that share 2 MB of pixels, on the car's body or its first wheel
        let shared = |on_body: bool| {
            let v = ten_wheels(|v, car| {
                let g = triangle(v, None);
                let names: Vec<String> = (0..40).map(|i| format!("t{i}")).collect();
                let many: Vec<_> = names.iter().map(|n| (n.as_str(), 0)).collect();
                shaders(v, car, &["paint"]);
                level_of(v, car, 0, &[(g, 0, 0)]);
                if on_body { wide_textures(v, car, &many, 2048) } else { textures(v, car, &[("paint", 0)]) }
                [&many[..], &[("tyre", 8)]].into_iter().zip([2048, 4]).map(|(of, side)| {
                    let wheel = add(v, &[0; 0xB0]);
                    shaders(v, wheel, &["tyre"]);
                    level_of(v, wheel, 0, &[(g, 0, 0)]);
                    wide_textures(v, wheel, of, side);
                    wheel
                }).collect()
            });
            ytd::convert(&ytd::resource(YFT, v, vec![0; 2 << 20]))
        };
        let c = shared(false).unwrap();
        // 2 MB and 64 MB more, less the paint
        assert_eq!((c.done.len(), c.left.len()), (34, 1), "{:?}", c.left);
        assert!(["paint", "t31", "tyre"].iter().all(|n| c.done.iter().any(|t| t.name == *n)));
        assert!(c.left[0].0 == "the textures of wheel_lf" && c.left[0].1.contains("over and over"), "{:?}", c.left);
        let e = format!("{:#}", shared(true).err().unwrap());
        assert!(e.contains("over and over") && e.contains("Save the file again"), "{e}");
        // a wheel whose list has the most entries: one more than fits after the body's
        let (mut v, p) = ytd::blocks(&painted()).unwrap();
        let wheel = dictionaries(&v).unwrap().parts[0].1;
        let first = R { d: &v, virt: v.len() }.ptr(wheel + 0x30).unwrap().unwrap();
        let entry = v[first..first + 8].to_vec();
        let list = add(&mut v, &entry.repeat(0xFFFF));
        put(&mut v, wheel + 0x30, &ptr(list));
        put(&mut v, wheel + 0x38, &[0xFF; 2]);
        let c = ytd::convert(&ytd::resource(YFT, v, p)).unwrap();
        assert_eq!(c.done.len(), 3);
        assert!(c.left.len() == 1 && c.left[0].0 == "the textures of wheel_lf" && c.left[0].1.contains("more than 65535"), "{:?}", c.left);
    }

    /// The limits of the whole car: what is right at one passes, and one more does not.
    #[test]
    fn the_whole_car_has_limits() {
        let car = |vertices: usize, corners: usize, wheel: bool| {
            let v = ten_wheels(|v, car| {
                let g = triangle(v, None);
                shaders(v, car, &["paint"]);
                level_of(v, car, 0, &[(g, 0, 0)]);
                let d = add(v, &[0; 0xB0]);
                level_of(v, d, 0, &[(g, 0, 0)]);
                vec![d]
            });
            let mut f = read(&file(v)).unwrap();
            f.body[0].clear();
            let mut g = f.wheels[0].levels[0].remove(0);
            (g.positions, g.normals, g.uvs) = (vec![[0.0; 3]; vertices], Vec::new(), None);
            (g.joints, g.weights, g.indices) = (Vec::new(), Vec::new(), vec![0; corners]);
            if wheel { &mut f.wheels[0].levels[0] } else { &mut f.body[0] }.push(g);
            build(f, None).map(|_| ()).map_err(|e| e.to_string())
        };
        assert_eq!(car(MOST_VERTICES, 3, false), Ok(()));
        assert!(car(MOST_VERTICES + 1, 3, false).unwrap_err().contains("vertices"));
        assert_eq!(car(3, MOST_CORNERS, false), Ok(()));
        assert!(car(3, MOST_CORNERS + 1, false).unwrap_err().contains("triangles"));
        // a wheel counts once for each of the ten it is on
        assert_eq!(car(3, MOST_CORNERS / 10, true), Ok(()));
        assert!(car(3, MOST_CORNERS / 10 + 1, true).unwrap_err().contains("triangles"));
        assert!(car(MOST_VERTICES / 10 + 1, 3, true).unwrap_err().contains("vertices"));
    }

    /// A wheel of the `_hi.yft` for a bone the car does not have is said, and so is data that is not read.
    #[test]
    fn what_is_dropped_is_said() {
        let mut main = made();
        let at = main.windows(9).position(|w| w == b"wheel_lr\0").unwrap();
        main[at] = b'x';
        for at in [0x38, 0xF8] {
            put(&mut main, at, &ptr(0x30));
        }
        // the u32 after the count is no data
        put(&mut main, 0x4C, &[0xFF; 4]);
        let mut counted = main.clone();
        put(&mut counted, 0x48, &[1]);
        assert!(read(&file(counted)).unwrap().left.iter().any(|l| l.0 == "the data at +0x38, +0x48, +0xF8"));
        let car = build(read(&file(main)).unwrap(), Some(read(&file(made())).unwrap())).unwrap();
        for (what, why) in [("wheel_lr of the _hi.yft", "the car has no bone of that name"), ("the data at +0x38, +0xF8", "the file has it, and vicerpf does not read it")] {
            assert_eq!(car.left.iter().filter(|l| l.0 == what && l.1 == why).count(), 1, "{what}: {:?}", car.left);
        }
    }

    /// What is wrong in a file stops with why, and no changed byte makes it panic.
    #[test]
    fn a_bad_yft_is_refused() {
        let v = made();
        let at = |path: &[usize]| {
            let r = R { d: &v, virt: v.len() };
            path.iter().fold(0, |o, &k| r.ptr(o + k).unwrap().unwrap())
        };
        let says = |change: &[(usize, &[u8])], what: &str| {
            let mut v = v.clone();
            change.iter().for_each(|(o, b)| put(&mut v, *o, b));
            let e = format!("{:#}", read(&file(v)).and_then(|f| build(f, None)).err().unwrap());
            assert!(e.contains(what) && !e.contains('\n'), "{e}");
        };
        let (car, skeleton, bones) = (at(&[0x30]), at(&[0x30, 0x18]), at(&[0x30, 0x18, 0x20]));
        let (model, physics) = (at(&[0x30, 0x50, 0, 0]), at(&[0xF0, 0x10]));
        let geometry = at(&[0x30, 0x50, 0, 0, 8, 0]);
        says(&[(0x30, &[0; 8])], "it has no model");
        // the chassis under the extra that is under the door
        says(&[(bones + 0x32, &[6, 0])], "go round in a loop");
        says(&[(bones + 0x32, &[0, 0])], "go round in a loop");
        says(&[(bones + 0x32, &[10, 0])], "of 10 bones");
        says(&[(skeleton + 0x5E, &[0xFF, 0xFF])], "more than 1024");
        says(&[(skeleton + 0x5E, &[0, 4])], "");
        // no bones, and vertices whose weights are all 0
        let weights = at(&[0x30, 0x50, 0, 0, 8, 0, 0x18, 0x10]) + 12;
        says(&[(skeleton + 0x5E, &[0, 0]), (weights, &[0; 4]), (weights + 40, &[0; 4]), (weights + 80, &[0; 4])], "there are no bones");
        says(&[(model + 0x10, &[0xFF, 0xFF])], "more than 4096 geometries");
        says(&[(model + 0x10, &[9, 0])], "level high");
        says(&[(model + 8, &[0; 8])], "no list of geometries");
        says(&[(model + 0x20, &[0; 8])], "no list of shaders");
        says(&[(at(&[0x30, 0x50, 0, 0, 0x20]), &[2, 0])], "it has shader 2, of 2");
        says(&[(at(&[0x30, 0x60, 0, 0]) + 0x2B, &[10])], "it follows bone 10, of 10");
        says(&[(geometry + 0x72, &[1, 0])], "bone 1 of the 1 in its list");
        says(&[(at(&[0x30, 0x50, 0, 0, 8, 0, 0x68]) + 2, &[77, 0])], "a vertex follows bone 77, of 10");
        says(&[(at(&[0x30, 0x60, 0, 0]) + 0x29, &[1])], "its vertices do not");
        says(&[(at(&[0x30, 0x10]) + 0x18, &[0xFF, 0xFF])], "more than 1024");
        says(&[(physics + 0x11E, &[200])], "part");
        let ydr = ytd::resource(crate::ydr::YDR, v.clone(), Vec::new());
        assert!(read(&ydr).err().unwrap().to_string().contains("not a .yft"));
        assert!(car > 0 && read(&file(v.clone())[..40]).is_err());
        for i in 0..v.len() {
            for change in [0xFF, 0x01] {
                let mut v = v.clone();
                v[i] ^= change;
                if let Ok(f) = read_blocks(&R { d: &v, virt: v.len() }) {
                    let _ = build(f, None).and_then(|mut car| write(&mut car, "x"));
                }
            }
        }
    }
}
