//! Models: drawables (`.zdr`), drawable dictionaries (`.zdd`) and fragments (`.zft`) to glTF binary
//! (`.glb`), with their diffuse textures from the package's texture stores (`data/ttdb/**/*.ttpf`),
//! where a texture the stores lack under its own hash is looked up through the duplicates tables.
//!
//! What is read (docs/FORMAT.md, "Models", has the layouts):
//! - drawables: pointer to the shader group at +0x10, the high-detail model list at +0x50; found by
//!   that shape, so dictionaries and fragments (whose drawables sit inside other structures) need no
//!   parsing of their own. A drawable without shaders (a fragment's child) uses the first one's.
//! - models: geometries (+0x08, count +0x36) and their shader indices (+0x20, u16 each).
//! - geometries: a vertex buffer (+0x08: data +0x18, declaration +0x40: 52 stream offsets, sizes and
//!   formats) and meshlets (+0x40: buffer with a header, 16-byte meshlets, 32-bit triangles of three
//!   7-bit local indices, and u16 vertex references).
//! - positions: 64 bits a vertex (fields of 24, 24 and 16 bits, offset and scale in the stream
//!   header, axis order by header +0x6C) or three floats; UV sets 0 to 7 (streams 28 to 35):
//!   16-bit integers, 8192 a texture, or two floats.
//! - normals (stream 4): in 32 bits, an octahedral map of two 10-bit fields (bit 31 set) or of two
//!   8-bit fields (bit 31 clear; the bits above the fields are not decoded), or three 10-bit
//!   fields, or three floats.
//! - skeletons: the pointer at +0x18 of a drawable: 0x50-byte bones (+0x28, count +0x6C) with a name,
//!   a parent and a local translation, rotation and scale, and inverse bind matrices (+0x30).
//! - skins: bone numbers (streams 20 and 21) and weights (streams 16 and 17), up to eight a vertex.
//!   A ped's parts name their bones by hash (a list at +0x28 of the model); its skeleton is in
//!   another entry, so those bones come out without a place unless `join` gives them that
//!   skeleton's.
//!
//! A `.zvert` is a dictionary of vertex buffers alone (other vertices for a model's triangles); its
//! positions go to glTF as points.
//!
//! shortcut: no tangents, colours or lower LODs.

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// joaat("DiffuseTex"): the shader parameter of the base colour map.
const DIFFUSE: u32 = 0xC8E8_C282;
/// joaat("BumpTex"): the normal map's.
const BUMP: u32 = 0x1E77_BF4C;
/// The texture hash a shader names for "no texture" (docs/FORMAT.md, "Models").
pub const NO_TEXTURE: u64 = 0x5D7A_3A87_CC19_967D;

#[derive(Clone)]
pub struct Geometry {
    pub positions: Vec<[f32; 3]>,
    pub uvs: Option<Vec<[f32; 2]>>,
    /// The UV sets after the first, streams 29 to 35, one pair a vertex; `None` where a geometry
    /// skips a set, so that a set keeps its number.
    pub more_uvs: Vec<Option<Vec<[f32; 2]>>>,
    /// Unit vectors in the model's own space, one a vertex; empty when the geometry has none.
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub shader: usize,
    /// Per vertex, up to eight bones (indices into the drawable's `bones`) and their weights, of
    /// 255, as the entry has them. Both are empty when the geometry follows no bone.
    pub joints: Vec<[u16; 8]>,
    pub weights: Vec<[u8; 8]>,
}

#[derive(Clone)]
pub struct Bone {
    /// The name the entry gives; empty for a bone a model names by hash alone.
    pub name: String,
    /// joaat of the name.
    pub hash: u32,
    pub parent: Option<usize>,
    /// In a ped's part: joaat of the name of the ped's bone that this bone hangs on, or the top bone it is under; else 0.
    pub on: u32,
    /// Relative to the parent, in the game's axes; the rotation is a quaternion (x, y, z, w). A bone without a parent
    /// is relative to the bone `on`.
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
    /// Model space to the bone's space, the 16 floats of the entry: the translation is 12 to 14.
    pub inverse_bind: [f32; 16],
}

pub struct Drawable {
    pub geometries: Vec<Geometry>,
    /// Per shader, its diffuse texture's hash (the texture stores' key).
    pub diffuse: Vec<Option<u64>>,
    /// Per shader, its normal map's hash (BumpTex), when it names one; empty when none was read.
    pub bump: Vec<Option<u64>>,
    /// The skeleton's bones, parents first, then the bones a model names that the skeleton lacks.
    /// Empty with geometries that follow bones: those of the drawable before it (see `join`).
    pub bones: Vec<Bone>,
    /// What its nodes are called in the glTF; empty for the file's name and the drawable's number.
    pub name: String,
}

pub(crate) struct R<'a> {
    pub(crate) d: &'a [u8],
    pub(crate) virt: usize,
}

impl R<'_> {
    pub(crate) fn u16(&self, o: usize) -> Result<u16> {
        Ok(u16::from_le_bytes(self.d.get(o..o + 2).context("model: read past the end")?.try_into()?))
    }
    pub(crate) fn u32(&self, o: usize) -> Result<u32> {
        Ok(u32::from_le_bytes(self.d.get(o..o + 4).context("model: read past the end")?.try_into()?))
    }
    pub(crate) fn u64(&self, o: usize) -> Result<u64> {
        Ok(u64::from_le_bytes(self.d.get(o..o + 8).context("model: read past the end")?.try_into()?))
    }
    pub(crate) fn f32(&self, o: usize) -> Result<f32> {
        Ok(f32::from_bits(self.u32(o)?))
    }
    /// The virtual-block offset a pointer at `o` points to.
    pub(crate) fn v(&self, o: usize) -> Option<usize> {
        let p = self.u64(o).ok()?;
        (0x5000_0000..0x5000_0000 + self.virt as u64).contains(&p).then(|| (p - 0x5000_0000) as usize)
    }
    /// The entry offset of the physical-block pointer at `o`.
    pub(crate) fn p(&self, o: usize) -> Option<usize> {
        let p = self.u64(o).ok()?;
        (0x6000_0000..0x6000_0000 + (self.d.len() - self.virt) as u64).contains(&p).then(|| self.virt + (p - 0x6000_0000) as usize)
    }
    fn geometry_like(&self, g: usize) -> bool {
        (|| Some(self.p(self.v(g + 8)? + 0x18)? > 0 && self.v(self.v(g + 8)? + 0x40).is_some() && self.p(self.v(self.v(g + 0x40)?)? + 0x18).is_some()))().unwrap_or(false)
    }
    /// The models of the model list at `l`, when it is one. The longest of the game's own holds 89, the Ferris wheel's
    /// (`prefab_am_ferris_wheel_hd`), and only its three files have more than 64. 256 leaves room for a mod's.
    pub(crate) fn models(&self, l: usize) -> Option<Vec<usize>> {
        let (a, n) = (self.v(l)?, self.u16(l + 8).ok()? as usize);
        if n == 0 || n > 256 {
            return None;
        }
        let ms: Option<Vec<usize>> = (0..n).map(|i| self.v(a + 8 * i)).collect();
        ms.filter(|ms| ms.iter().all(|&m| self.model_like(m)))
    }
    fn model_like(&self, m: usize) -> bool {
        let (Some(ga), Ok(gn)) = (self.v(m + 8), self.u16(m + 0x36)) else { return false };
        (1..=1024).contains(&gn) && (0..gn as usize).all(|i| self.v(ga + 8 * i).is_some_and(|g| self.geometry_like(g)))
    }
    /// The models of the nearest level of a drawable at `o`; none when no drawable is there. An error for a list whose first
    /// model reads but not the whole list. The third level of a drawable also looks like the nearest of one 0x10 bytes on: an
    /// error when the real nearest one doesn't read, so that a far level never stands in for it.
    pub(crate) fn nearest(&self, o: usize) -> Result<Option<Vec<usize>>> {
        let Some(l) = self.v(o + 0x50) else { return Ok(None) };
        let list = self.models(l);
        if list.is_none() {
            // only the first: other data with a number at +8 that is no count often leads to a model further on
            let (first, n) = (self.v(l).and_then(|a| self.v(a)), self.u16(l + 8).unwrap_or(0));
            ensure!(n == 0 || !first.is_some_and(|m| self.model_like(m)), "the model list at 0x{l:x} does not read ({n} models, at most 256)");
        } else if (0x5000_0000..0x6000_0000).contains(&self.u64(o + 0x40)?) {
            let near = self.v(o + 0x40).and_then(|l| self.models(l));
            ensure!(near.is_some(), "the model list of the nearest level (named at 0x{:x}) does not read", o + 0x40);
        }
        Ok(list)
    }
}

/// Every drawable of a decoded `.zdr`, `.zdd` or `.zft` entry whose virtual block is `virt` bytes.
pub fn drawables(d: &[u8], virt: usize) -> Result<Vec<Drawable>> {
    ensure!(virt <= d.len(), "virtual block past the end");
    let r = R { d, virt };
    let mut out = Vec::new();
    let mut first_shaders: Option<(Vec<Option<u64>>, Vec<Option<u64>>)> = None;
    for o in (0..virt.saturating_sub(0x60)).step_by(16) {
        let Some(models) = r.nearest(o)? else { continue };
        let sg = r.u64(o + 0x10)?;
        let (diffuse, bump) = match r.v(o + 0x10) {
            Some(sg) => (shaders(&r, sg, DIFFUSE)?, shaders(&r, sg, BUMP)?.into_iter().map(|h| h.filter(|&h| h != NO_TEXTURE)).collect()),
            None if sg == 0 => first_shaders.clone().unwrap_or_default(),
            None => continue,
        };
        first_shaders.get_or_insert_with(|| (diffuse.clone(), bump.clone()));
        let mut bones = match r.v(o + 0x18) {
            Some(s) => skeleton(&r, s).unwrap_or_else(|e| {
                eprintln!("skeleton at 0x{s:x}: {e:#}");
                Vec::new()
            }),
            None => Vec::new(),
        };
        if models.iter().any(|&m| bone_list(&r, m).is_some()) {
            more_bones(&r, o, &mut bones).unwrap_or_else(|e| eprintln!("the other skeletons of the drawable at 0x{o:x}: {e:#}"));
        }
        let mut geometries = Vec::new();
        for m in models {
            let (ga, gn) = (r.v(m + 8).unwrap(), r.u16(m + 0x36)? as usize);
            let map = r.v(m + 0x20);
            for i in 0..gn {
                let shader = match map {
                    Some(s) => r.u16(s + 2 * i)? as usize,
                    None => 0,
                };
                let g = r.v(ga + 8 * i).unwrap();
                let mut geo = geometry(&r, g, shader).with_context(|| format!("geometry at 0x{g:x}"))?;
                if let Err(e) = bind(&r, m, &mut bones, &mut geo) {
                    eprintln!("geometry at 0x{g:x}: {e:#}");
                    (geo.joints, geo.weights) = (Vec::new(), Vec::new());
                }
                geometries.push(geo);
            }
        }
        if bones.is_empty() {
            // numbers without a weight leave no bone: nothing to follow (and `glb` would take the
            // geometry for a joined part)
            geometries.iter_mut().for_each(|g| (g.joints, g.weights) = (Vec::new(), Vec::new()));
        }
        out.push(Drawable { geometries, diffuse, bump, bones, name: String::new() });
    }
    Ok(out)
}

/// Where the drawables `drawables` returns lie, in its order: each one's virtual-block offset and the
/// offsets (model, geometry) of its geometries (the models' in order, a model's geometries in order).
pub(crate) fn locate(d: &[u8], virt: usize) -> Result<Vec<(usize, Vec<(usize, usize)>)>> {
    ensure!(virt <= d.len(), "virtual block past the end");
    let r = R { d, virt };
    let mut out = Vec::new();
    for o in (0..virt.saturating_sub(0x60)).step_by(16) {
        let Some(models) = r.nearest(o)? else { continue };
        if r.v(o + 0x10).is_none() && r.u64(o + 0x10)? != 0 {
            continue;
        }
        let mut geos = Vec::new();
        for m in models {
            let ga = r.v(m + 8).context("model without geometries")?;
            for i in 0..r.u16(m + 0x36)? as usize {
                geos.push((m, r.v(ga + 8 * i).context("geometry pointer")?));
            }
        }
        out.push((o, geos));
    }
    Ok(out)
}

/// The vertices and meshlets of a decoded model, of every level of detail, or the vertices of a vertex buffer
/// dictionary when `buffers`: each one's kind, place in `d` and length. The game maps each as one piece, so none may
/// lie across two memory blocks.
pub(crate) fn data_parts(d: &[u8], virt: usize, buffers: bool) -> Result<Vec<(&'static str, usize, usize)>> {
    ensure!(virt <= d.len(), "virtual block past the end");
    let r = R { d, virt };
    let vertices = |vb: usize| -> Result<_> {
        let at = r.p(vb + 0x18).context("vertex data not in the physical block")?;
        Ok(("vertices", at, r.u32(vb + 8)? as usize * (r.u16(vb + 0xC)? & 0xFFF) as usize))
    };
    let (mut out, mut seen) = (Vec::new(), std::collections::HashSet::new());
    if buffers {
        let a = r.v(0x10).context("not a vertex buffer dictionary")?;
        for i in 0..r.u16(0x18)? as usize {
            out.push(vertices(r.v(a + 8 * i).context("vertex buffer pointer")?)?);
        }
    }
    for (o, _) in if buffers { Vec::new() } else { locate(d, virt)? } {
        // the levels of detail, nearest first: a list of models each, which two levels may share
        let mut models = Vec::new();
        for l in [0x50, 0x58, 0x60, 0x68] {
            // the game leaves 0, or a value that is no address, where a drawable has no such level
            if (0x5000_0000..0x6000_0000).contains(&r.u64(o + l)?) {
                models.extend(r.v(o + l).and_then(|l| r.models(l)).with_context(|| format!("the model list at 0x{:x} is not one", o + l))?);
            }
        }
        for m in models {
            let ga = r.v(m + 8).context("model without geometries")?;
            for i in 0..r.u16(m + 0x36)? as usize {
                let g = r.v(ga + 8 * i).context("geometry pointer")?;
                if !seen.insert(g) {
                    continue;
                }
                out.extend(r.v(g + 8).and_then(|vb| vertices(vb).ok()));
                let ml = r.v(g + 0x40).and_then(|l| r.v(l));
                if let Some((ml, at)) = ml.and_then(|ml| Some((ml, r.p(ml + 0x18)?))) {
                    out.push(("meshlets", at, r.u32(ml + 8)? as usize * (r.u16(ml + 0xC)? & 0xFFF) as usize));
                }
            }
        }
    }
    for (what, at, len) in &out {
        ensure!(at.checked_add(*len).is_some_and(|end| end <= d.len()), "its {what} (0x{len:x} bytes at 0x{at:x}) run past the end of the file");
    }
    Ok(out)
}

/// The name of the material `glb` gives the geometry `gi` of the drawable `di` of `d`: the shader's place, and
/// the geometry's number when an earlier geometry of the drawable uses the same shader (a material of
/// its own each, so that Blender does not merge their meshes).
pub(crate) fn material_name(d: &Drawable, di: usize, gi: usize) -> Option<String> {
    let g = &d.geometries[gi];
    (g.shader < d.diffuse.len()).then(|| match d.geometries[..gi].iter().any(|e| e.shader == g.shader && !e.positions.is_empty()) {
        false => format!("drawable{di}_shader{}", g.shader),
        true => format!("drawable{di}_shader{}_{gi}", g.shader),
    })
}

/// The bones of the skeleton at `s`: 0x50 bytes each at +0x28, their count at +0x6C, and at +0x30 a
/// 4x4 inverse bind matrix for each.
pub(crate) fn skeleton(r: &R, s: usize) -> Result<Vec<Bone>> {
    let (bones, inverse) = (r.v(s + 0x28).context("no bones")?, r.v(s + 0x30).context("no inverse bind matrices")?);
    let floats = |o: usize, n: usize| (0..n).map(|k| r.f32(o + 4 * k)).collect::<Result<Vec<f32>>>();
    let mut out = Vec::new();
    for i in 0..r.u16(s + 0x6C)? as usize {
        let b = bones + 0x50 * i;
        let parent = r.u16(b + 0x46)? as i16;
        ensure!((parent as i32) < i as i32, "bone {i}: its parent {parent} does not come before it");
        let name = match r.v(b + 0x30) {
            Some(n) => String::from_utf8_lossy(r.d[n..r.virt].split(|&c| c == 0).next().unwrap_or_default()).into_owned(),
            None => String::new(),
        };
        out.push(Bone {
            name,
            hash: r.u32(b + 0x1C)?,
            parent: usize::try_from(parent).ok(),
            on: r.u32(b + 0x2C)?,
            translation: floats(b + 0x10, 3)?.try_into().unwrap(),
            rotation: floats(b, 4)?.try_into().unwrap(),
            scale: floats(b + 0x20, 3)?.try_into().unwrap(),
            inverse_bind: floats(inverse + 0x40 * i, 16)?.try_into().unwrap(),
        });
    }
    Ok(out)
}

/// Adds the bones of the other skeletons of the drawable at `o`, a ped's part: +0xA0 points to their pointers and u32
/// +0x9C is how many there are. A skeleton is read once: a broken file can name one over and over, the drawable's own too. None
/// is added when one cannot be read, or when there would be more than 65,536 bones, the most `join` takes.
fn more_bones(r: &R, o: usize, bones: &mut Vec<Bone>) -> Result<()> {
    let Some(list) = r.v(o + 0xA0) else { return Ok(()) };
    let mut more = Vec::new();
    let mut seen: std::collections::HashSet<usize> = r.v(o + 0x18).into_iter().collect();
    for i in 0..r.u32(o + 0x9C)? as usize {
        let s = r.v(list + 8 * i).with_context(|| format!("no skeleton {i}"))?;
        if !seen.insert(s) {
            continue;
        }
        let first = bones.len() + more.len();
        let next = skeleton(r, s)?;
        ensure!(first + next.len() <= 1 << 16, "more than 65,536 bones");
        more.extend(next.into_iter().map(|b| Bone { parent: b.parent.map(|p| first + p), ..b }));
    }
    bones.append(&mut more);
    Ok(())
}

/// The list of name hashes (their count at +0x14) of a model that names its bones by hash: +0x28 points to it when +0x31
/// has bit 2 and neither bit 4 nor 5 (0x05 and 0x0D: the parts of peds); with bit 4 the pointer leads to something else,
/// and with bit 5 alone it is null.
fn bone_list(r: &R, m: usize) -> Option<usize> {
    r.d.get(m + 0x31).filter(|f| *f & 0x34 == 4).and_then(|_| r.v(m + 0x28))
}

/// Turns the bone numbers of a geometry of the model at `m` into indices of `bones`. They are the
/// skeleton's own, except in a model that names its bones by hash, where a number is a place in the
/// sorted list of them (`bone_list`). A hash the skeleton lacks (a ped's skeleton is in another
/// entry) becomes a bone without a place.
pub(crate) fn bind(r: &R, m: usize, bones: &mut Vec<Bone>, g: &mut Geometry) -> Result<()> {
    let list = bone_list(r, m);
    if list.is_none() && bones.is_empty() {
        // no skeleton to count in: a drawable without one, or a lower level of detail that the
        // search took for a drawable (its skeleton is not at +0x18)
        (g.joints, g.weights) = (Vec::new(), Vec::new());
        return Ok(());
    }
    let mut places = vec![None; if list.is_some() { r.u16(m + 0x14)? as usize } else { 0 }];
    for (joints, weights) in g.joints.iter_mut().zip(&g.weights) {
        for (j, _) in joints.iter_mut().zip(weights).filter(|(_, w)| **w != 0) {
            let Some(list) = list else {
                ensure!((*j as usize) < bones.len(), "bone {j} of {}", bones.len());
                continue;
            };
            let place = places.get_mut(*j as usize).with_context(|| format!("bone {j} past the model's list"))?;
            if place.is_none() {
                let hash = r.u32(list + 4 * *j as usize)?;
                *place = Some(bones.iter().position(|b| b.hash == hash).unwrap_or_else(|| {
                    let unit = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
                    bones.push(Bone { name: String::new(), hash, parent: None, on: 0, translation: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3], inverse_bind: unit });
                    bones.len() - 1
                }));
            }
            *j = u16::try_from(place.unwrap()).context("more than 65,536 bones")?;
        }
    }
    Ok(())
}

/// The stand-in the ped archives hold for a hair they do not draw as a model: a cube of 24 vertices and
/// 12 triangles, half a metre wide on the origin (every coordinate is 0.25 either way, within 1e-6).
/// 7 of the 553 models of metapeds_hair.rpf are one; its 531 one-triangle stand-ins are 1.5 cm across
/// and stay in. None of the 2,439 models of four other ped archives is a cube.
pub fn is_stand_in_box(d: &Drawable) -> bool {
    let (v, i) = d.geometries.iter().fold((0, 0), |(v, i), g| (v + g.positions.len(), i + g.indices.len()));
    v == 24 && i == 36 && d.geometries.iter().flat_map(|g| &g.positions).all(|p| p.iter().all(|c| (c.abs() - 0.25).abs() < 1e-6))
}

/// Per drawable of a decoded entry, in the order of `drawables`, the name hashes of its shaders (the
/// u32 a shader starts with): what tells a glass shader from a paint shader. A drawable without a
/// shader group has the first one's, as its materials do.
pub fn shader_names(d: &[u8], virt: usize) -> Result<Vec<Vec<u32>>> {
    ensure!(virt <= d.len(), "virtual block past the end");
    let r = R { d, virt };
    let mut out: Vec<Vec<u32>> = Vec::new();
    for o in (0..virt.saturating_sub(0x60)).step_by(16) {
        if r.nearest(o)?.is_none() {
            continue;
        }
        let names = match r.v(o + 0x10) {
            Some(sg) => match r.v(sg + 0x10) {
                Some(a) => (0..r.u16(sg + 0x18)? as usize).map(|i| r.v(a + 8 * i).and_then(|s| r.u32(s).ok()).unwrap_or(0)).collect(),
                None => Vec::new(),
            },
            None if r.u64(o + 0x10)? == 0 => out.first().cloned().unwrap_or_default(),
            None => continue,
        };
        out.push(names);
    }
    Ok(out)
}

/// Per shader of the shader group at `sg`, the hash of its texture for the parameter `param` (DIFFUSE, BUMP):
/// `NO_TEXTURE` for the parameter without a texture (the skin shaders of ped heads), None for a shader without it.
fn shaders(r: &R, sg: usize, param: u32) -> Result<Vec<Option<u64>>> {
    let (Some(a), n) = (r.v(sg + 0x10), r.u16(sg + 0x18)? as usize) else { return Ok(Vec::new()) };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let found = (|| -> Option<u64> {
            let s = r.v(a + 8 * i)?;
            let (texs, params) = (r.v(s + 0x10), r.v(s + 0x20)?);
            let count = *r.d.get(params + 1)? as usize;
            (0..count).find_map(|k| {
                let e = params + 8 + 8 * k;
                (r.u32(e).ok()? == param).then_some(())?;
                let t = texs.and_then(|texs| r.v(texs + 8 * (r.u32(e + 4).ok()? as usize / 4)));
                // the texture's name record: its hash
                Some(t.and_then(|t| r.u64(r.v(t + 0x30)? + 8).ok()).unwrap_or(NO_TEXTURE))
            })
        })();
        out.push(found);
    }
    Ok(out)
}

/// Every texture the shaders of the shader group at `sg` name, as (the parameter's name hash, the
/// texture's hash), "no texture" left out: the first entries of a shader's parameter table (its byte +1
/// counts them) are its textures, each with its place among the shader's texture pointers.
fn shader_maps(r: &R, sg: usize) -> Vec<(u32, u64)> {
    let (Some(a), Ok(n)) = (r.v(sg + 0x10), r.u16(sg + 0x18)) else { return Vec::new() };
    let mut out = Vec::new();
    for i in 0..n as usize {
        let Some(s) = r.v(a + 8 * i) else { continue };
        let (Some(texs), Some(params)) = (r.v(s + 0x10), r.v(s + 0x20)) else { continue };
        for k in 0..r.d.get(params + 1).copied().unwrap_or(0) as usize {
            let e = params + 8 + 8 * k;
            let tex = (|| r.u64(r.v(r.v(texs + 8 * (r.u32(e + 4).ok()? as usize / 4))? + 0x30)? + 8).ok())();
            if let (Ok(p), Some(t)) = (r.u32(e), tex.filter(|&t| t != NO_TEXTURE)) {
                out.push((p, t));
            }
        }
    }
    out
}

/// The shader parameter whose texture is the model's own, in no store: 18,581 of the 18,775 textures under it that a
/// sampled seventh of the package's models name are not in the model's texture list (measured 2026-12-21).
const OWN_TEXTURE: u32 = 0x2C8D_7182;

/// The textures an archive lists for a model entry (`COL_TEXTURES`; the game makes them ready for its far levels, and
/// draws a model without the list with no textures from about 10 m): every one its shaders name but `OWN_TEXTURE`'s.
pub fn listed_textures(d: &[u8], virt: usize) -> Result<Vec<u64>> {
    Ok(maps(d, virt)?.into_iter().filter(|m| m.1.iter().any(|&p| p != OWN_TEXTURE)).map(|m| m.0).collect())
}

/// The textures the shaders of a `.zdr`, `.zdd` or `.zft` entry (virtual block `virt` bytes) name, every map
/// (DiffuseTex, BumpTex, SpecularTex, the rest of a shader's texture entries), each texture once in the order
/// met with the parameters that name it. The geometry is not read.
pub fn maps(d: &[u8], virt: usize) -> Result<Vec<(u64, Vec<u32>)>> {
    ensure!(virt <= d.len(), "virtual block past the end");
    let r = R { d, virt };
    let mut out: Vec<(u64, Vec<u32>)> = Vec::new();
    for o in (0..virt.saturating_sub(0x60)).step_by(16) {
        let (Some(_), Some(sg)) = (r.nearest(o)?, r.v(o + 0x10)) else { continue };
        for (p, t) in shader_maps(&r, sg) {
            match out.iter_mut().find(|m| m.0 == t) {
                Some(m) if !m.1.contains(&p) => m.1.push(p),
                Some(_) => {}
                None => out.push((t, vec![p])),
            }
        }
    }
    Ok(out)
}

pub(crate) fn geometry(r: &R, g: usize, shader: usize) -> Result<Geometry> {
    let vb = r.v(g + 8).context("no vertex buffer")?;
    let vd = r.p(vb + 0x18).context("vertex data not in the physical block")?;
    let decl = r.v(vb + 0x40).context("no vertex declaration")?;
    let ml = r.v(r.v(g + 0x40).context("no meshlets")?).context("no meshlet buffer")?;
    let md = r.p(ml + 0x18).context("meshlets not in the physical block")?;
    let md_len = r.u32(ml + 8)? as usize * (r.u16(ml + 0xC)? & 0xFFF) as usize;

    // meshlets: { u16 count, u16, u32 triangles, u32 references }, 16 bytes each, triangles, references
    let (cnt, ntri, nref) = (r.u16(md)? as usize, r.u32(md + 4)? as usize, r.u32(md + 8)? as usize);
    let tris = md + 12 + 16 * cnt;
    let refs = tris + 4 * ntri;
    ensure!(refs + 2 * nref <= r.d.len(), "its {ntri} triangles and {nref} references run past the end of the file");
    let wide = 12 + 16 * cnt + 4 * ntri + 2 * nref > md_len.max(1) && md_len > 0;
    let rf = |i: usize| -> Result<u32> { if wide { r.u32(refs + 4 * i) } else { Ok(r.u16(refs + 2 * i)? as u32) } };
    // a meshlet's first reference and triangle, as u16s that wrap
    let (mut starts, mut last) = (Vec::with_capacity(cnt), (0usize, 0usize));
    for k in 0..cnt {
        let (mut v, mut t) = (r.u16(md + 12 + 16 * k + 4)? as usize, r.u16(md + 12 + 16 * k + 6)? as usize);
        while v < last.0 { v += 1 << 16 }
        while t < last.1 { t += 1 << 16 }
        starts.push((v, t));
        last = (v, t);
    }
    let mut indices = Vec::with_capacity(3 * ntri);
    for k in 0..cnt {
        let (vb0, t0) = starts[k];
        let (vb1, t1) = if k + 1 < cnt { starts[k + 1] } else { (nref, ntri) };
        ensure!(t0 <= t1 && t1 <= ntri && vb0 <= vb1 && vb1 <= nref, "meshlet {k} out of range");
        for t in t0..t1 {
            let w = r.u32(tris + 4 * t)?;
            for l in [w & 127, (w >> 7) & 127, (w >> 14) & 127] {
                ensure!((l as usize) < vb1 - vb0, "meshlet {k}: index {l} past its {} vertices", vb1 - vb0);
                indices.push(rf(vb0 + l as usize)?);
            }
        }
    }
    let n = indices.iter().max().map_or(0, |&m| m as usize + 1);
    let positions = positions(r, vd, decl, n)?;
    let uvs = uv_set(r, vd, decl, n, 0)?;
    // a set that can't be read is no reason to lose the model
    let mut more_uvs: Vec<_> = (1..UV_SETS)
        .map(|set| {
            uv_set(r, vd, decl, n, set).unwrap_or_else(|e| {
                eprintln!("geometry at 0x{g:x}: UV set {set}: {e:#}");
                None
            })
        })
        .collect();
    while more_uvs.last().is_some_and(Option::is_none) {
        more_uvs.pop();
    }
    let normals = normals(r, vd, decl, n).unwrap_or_else(|e| {
        eprintln!("geometry at 0x{g:x}: {e:#}");
        Default::default()
    });
    let (joints, weights) = skin(r, vd, decl, n).unwrap_or_else(|e| {
        eprintln!("geometry at 0x{g:x}: {e:#}");
        Default::default()
    });
    Ok(Geometry { positions, uvs, more_uvs, normals, indices, shader, joints, weights })
}

/// How many UV sets a vertex declaration has room for: streams 28 to 35.
pub const UV_SETS: usize = 8;

/// The first `n` pairs of UV set `set` of the vertex data at `vd`, `None` when the declaration at
/// `decl` has no such stream or has it in a format that isn't known.
fn uv_set(r: &R, vd: usize, decl: usize, n: usize, set: usize) -> Result<Option<Vec<[f32; 2]>>> {
    let s = 28 + set;
    let at = vd + r.u32(decl + 4 * s)? as usize;
    Ok(match (r.d[decl + 0xD0 + s], r.d[decl + 0x104 + s]) {
        (4, 0x26) => Some((0..n).map(|i| Ok([r.u16(at + 4 * i)? as i16 as f32 / 8192.0, r.u16(at + 4 * i + 2)? as i16 as f32 / 8192.0])).collect::<Result<_>>()?),
        (8, 0x10) => Some((0..n).map(|i| Ok([r.f32(at + 8 * i)?, r.f32(at + 8 * i + 4)?])).collect::<Result<_>>()?),
        _ => None,
    })
}

/// The first `n` normals of the vertex data at `vd` (stream 4 of the declaration at `decl`), as unit
/// vectors; none when the declaration has no such stream. The 32-bit form (format 0x29) is an
/// octahedral map: two fields, each `v / max * 2 - 1`, are x and y; z is `1 - |x| - |y|`, and where
/// that is negative x and y are folded over the diagonals. The fields are 10 bits wide, at bits 0
/// and 10, when bit 31 is set, and 8 bits wide, at bits 0 and 8, when it is clear; the bits above are
/// not read (`modeledit::encode_tangent` writes them). With format 0x18 the three 10-bit fields are x, y and z.
fn normals(r: &R, vd: usize, decl: usize, n: usize) -> Result<Vec<[f32; 3]>> {
    let (size, ty) = (r.d[decl + 0xD0 + 4], r.d[decl + 0x104 + 4]);
    let at = vd + r.u32(decl + 4 * 4)? as usize;
    let unit = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0.0 { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 0.0, 1.0] }
    };
    let field = |w: u32, k: u32, bits: u32| (w >> (bits * k) & ((1 << bits) - 1)) as f32 / ((1 << bits) - 1) as f32 * 2.0 - 1.0;
    (0..n * (size != 0) as usize)
        .map(|i| {
            let v = match (size, ty) {
                (4, 0x29) => {
                    let w = r.u32(at + 4 * i)?;
                    let bits = if w >> 31 == 1 { 10 } else { 8 };
                    let (x, y) = (field(w, 0, bits), field(w, 1, bits));
                    let z = 1.0 - x.abs() - y.abs();
                    let fold = (-z).max(0.0);
                    [x - fold.copysign(x), y - fold.copysign(y), z]
                }
                (4, 0x18) => {
                    let w = r.u32(at + 4 * i)?;
                    [field(w, 0, 10), field(w, 1, 10), field(w, 2, 10)]
                }
                (12, 6) => [r.f32(at + 12 * i)?, r.f32(at + 12 * i + 4)?, r.f32(at + 12 * i + 8)?],
                (s, t) => bail!("normals of {s} bytes, format 0x{t:x}, are not known"),
            };
            Ok(unit(v))
        })
        .collect()
}

/// The first `n` vertices' bone numbers and weights, as the entry has them. Slots 20 and 21 hold up
/// to four numbers each and slots 16 and 17 their weights (four bytes); a vertex with numbers and
/// no weights follows its first bone alone. A number is a byte, a u16, or the low 12 bits of a u32
/// (what the 20 bits above are is not known). A bone without weight gets the number 0.
fn skin(r: &R, vd: usize, decl: usize, n: usize) -> Result<(Vec<[u16; 8]>, Vec<[u8; 8]>)> {
    let slot = |s: usize| Ok::<_, anyhow::Error>((vd + r.u32(decl + 4 * s)? as usize, r.d[decl + 0xD0 + s], r.d[decl + 0x104 + s]));
    if slot(20)?.1 == 0 {
        return Ok(Default::default());
    }
    let (mut joints, mut weights) = (vec![[0u16; 8]; n], vec![[0u8; 8]; n]);
    for (set, (js, ws)) in [(20, 16), (21, 17)].into_iter().enumerate() {
        let ((jo, jsize, jty), (wo, wsize, wty)) = (slot(js)?, slot(ws)?);
        if jsize == 0 {
            continue;
        }
        let (width, count) = match (jsize, jty) {
            (1, 0x3E) => (1, 1),
            (2, 0x39) => (2, 1),
            (4, 0x1E) => (1, 4),
            (8, 0x0C) => (2, 4),
            (16, 0x03) => (4, 4),
            (s, t) => bail!("bone numbers of {s} bytes, format 0x{t:x}, are not known"),
        };
        ensure!(matches!((wsize, wty), (0, _) | (4, 0x1C)), "weights of {wsize} bytes, format 0x{wty:x}, are not known");
        for i in 0..n {
            for k in 0..count {
                let w = if wsize == 0 { [255, 0, 0, 0][k] } else { *r.d.get(wo + 4 * i + k).context("model: read past the end")? };
                let at = jo + jsize as usize * i + width * k;
                let j = match width {
                    1 => *r.d.get(at).context("model: read past the end")? as u16,
                    2 => r.u16(at)?,
                    _ => r.u32(at)? as u16 & 0xFFF,
                };
                (joints[i][4 * set + k], weights[i][4 * set + k]) = (if w == 0 { 0 } else { j }, w);
            }
        }
    }
    Ok((joints, weights))
}

/// The first `n` positions of the vertex data at `vd`, laid out by the declaration at `decl`.
pub(crate) fn positions(r: &R, vd: usize, decl: usize, n: usize) -> Result<Vec<[f32; 3]>> {
    ensure!(decl + 0x138 <= r.virt, "vertex declaration past the virtual block");
    let (psize, pty) = (r.d[decl + 0xD0], r.d[decl + 0x104]);
    let pos = vd + r.u32(decl)? as usize;
    ensure!(n <= r.d.len().saturating_sub(pos) / (psize as usize).max(1), "its {n} vertices run past the end of the file");
    let mut positions = Vec::with_capacity(n);
    match (psize, pty) {
        (8, 0x10) => {
            // fields: bits 8-31, bits 32-47 above bits 0-7, bits 48-63; header +0x60 offsets, +0x70 scales
            let o = [r.f32(vd + 0x60)?, r.f32(vd + 0x64)?, r.f32(vd + 0x68)?];
            let s = [r.f32(vd + 0x70)?, r.f32(vd + 0x74)?, r.f32(vd + 0x78)?];
            let order: [usize; 3] = match r.u32(vd + 0x6C)? {
                0 => [2, 1, 0], // fields are z, y, x: the 16-bit one is x
                1 => [1, 2, 0], // z, x, y
                2 => [0, 1, 2], // x, y, z
                m => bail!("position axis order {m} is not known"),
            };
            for i in 0..n {
                let q = r.u64(pos + 8 * i)?;
                let f = [((q >> 8) & 0xFF_FFFF) as f32, (((q >> 32) & 0xFFFF) << 8 | (q & 0xFF)) as f32, (q >> 48) as f32];
                let v: Vec<f32> = (0..3).map(|k| f[k] * s[k] + o[k]).collect();
                positions.push([v[order[0]], v[order[1]], v[order[2]]]);
            }
        }
        (12, 6) => {
            for i in 0..n {
                positions.push([r.f32(pos + 12 * i)?, r.f32(pos + 12 * i + 4)?, r.f32(pos + 12 * i + 8)?]);
            }
        }
        (s, t) => bail!("positions of {s} bytes, format 0x{t:x}, are not known"),
    }
    Ok(positions)
}

/// The vertex buffers of a decoded `.zvert` entry (a dictionary of them: pointers at +0x10, count
/// at +0x18), each as a drawable of points: a `.zvert` has no triangles of its own.
pub fn vertex_sets(d: &[u8], virt: usize) -> Result<Vec<Drawable>> {
    ensure!(virt <= d.len(), "virtual block past the end");
    let r = R { d, virt };
    let (Some(a), n) = (r.v(0x10), r.u16(0x18)? as usize) else { bail!("not a vertex buffer dictionary") };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let vb = r.v(a + 8 * i).context("vertex buffer pointer")?;
        let (vd, decl) = (r.p(vb + 0x18).context("vertex data not in the physical block")?, r.v(vb + 0x40).context("no vertex declaration")?);
        ensure!(decl + 0x138 <= r.virt, "vertex declaration past the virtual block");
        // the positions run to the next stream, or to the end of the buffer
        let start = r.u32(decl)? as usize;
        let bytes = r.u32(vb + 8)? as usize * (r.u16(vb + 0xC)? & 0xFFF) as usize;
        let end = (1..52).filter(|&s| r.d[decl + 0xD0 + s] != 0).filter_map(|s| r.u32(decl + 4 * s).ok()).map(|o| o as usize).filter(|&o| o > start).min().unwrap_or(bytes);
        let size = r.d[decl + 0xD0].max(1) as usize;
        let positions = positions(&r, vd, decl, end.saturating_sub(start) / size).with_context(|| format!("vertex buffer {i}"))?;
        out.push(Drawable { geometries: vec![Geometry { positions, uvs: None, more_uvs: Vec::new(), normals: Vec::new(), indices: Vec::new(), shader: usize::MAX, joints: Vec::new(), weights: Vec::new() }], diffuse: Vec::new(), bump: Vec::new(), bones: Vec::new(), name: String::new() });
    }
    Ok(out)
}

/// The drawables of a ped's parts on the ped's skeleton, which is another entry's (a fragment):
/// first a drawable of the bones alone, then the parts, their bone numbers turned into its. A bone
/// of a part is the skeleton's bone of the same name hash; the game's skeletons hold a table from
/// that hash to the bone (+0x20). A bone the skeleton lacks is added after the skeleton's, with
/// the place and the parent the part gives it, or without a place when no part has it in a
/// skeleton of its own. One that no part gives a parent (a garment's bones, the top of a face rig)
/// is hung on the bone of the skeleton that it names (`Bone::on`).
pub fn join(mut bones: Vec<Bone>, mut parts: Vec<Drawable>) -> Result<Vec<Drawable>> {
    let skeleton = bones.len();
    for d in &mut parts {
        let mut place: Vec<usize> = Vec::new();
        for b in std::mem::take(&mut d.bones) {
            // a part's own skeleton has parents first
            let b = Bone { parent: b.parent.and_then(|p| place.get(p).copied()), ..b };
            place.push(match bones.iter().position(|s| s.hash == b.hash) {
                Some(i) => {
                    // the parent must not be under the bone itself, or the bones make a loop
                    if i >= skeleton && bones[i].name.is_empty() && !b.name.is_empty() && !b.parent.is_some_and(|p| under(&bones, p, i)) {
                        bones[i] = b; // a part before this one only named the bone; this one holds it
                    }
                    i
                }
                None => {
                    bones.push(b);
                    bones.len() - 1
                }
            });
        }
        ensure!(bones.len() <= 1 << 16, "more than 65,536 bones");
        for g in &mut d.geometries {
            for (joints, weights) in g.joints.iter_mut().zip(&g.weights) {
                for (j, _) in joints.iter_mut().zip(weights).filter(|(_, w)| **w != 0) {
                    *j = *place.get(*j as usize).with_context(|| format!("bone {j} of {}", place.len()))? as u16;
                }
            }
        }
    }
    let (body, own) = bones.split_at(skeleton);
    let holders: Vec<Option<usize>> = own.iter().map(|b| body.iter().position(|s| b.parent.is_none() && b.on != 0 && s.hash == b.on)).collect();
    for i in skeleton..bones.len() {
        // the parents here are still the part's: the walk ends at the top bone
        let mut top = i;
        while let Some(p) = bones[top].parent {
            top = p;
        }
        if let Some(h) = top.checked_sub(skeleton).and_then(|t| holders[t]) {
            // the part gives its bones in that bone's frame: their model space is its space
            bones[i].inverse_bind = affine(&bones[i].inverse_bind, &bones[h].inverse_bind);
        }
    }
    for (b, h) in bones[skeleton..].iter_mut().zip(holders).filter(|(_, h)| h.is_some()) {
        b.parent = h;
    }
    parts.insert(0, Drawable { geometries: Vec::new(), diffuse: Vec::new(), bump: Vec::new(), bones, name: String::new() });
    Ok(parts)
}

/// Whether bone `i` is `top` or under it.
fn under(bones: &[Bone], mut i: usize, top: usize) -> bool {
    for _ in 0..=bones.len() {
        if i == top {
            return true;
        }
        match bones[i].parent {
            Some(p) => i = p,
            None => return false,
        }
    }
    false
}

/// `a` after `b`, as matrices of 16 floats by columns whose fourth row is taken as 0, 0, 0, 1 (the
/// entries' inverse bind matrices have other values there).
fn affine(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut c = *a;
    for col in 0..4 {
        for r in 0..3 {
            c[col * 4 + r] = (0..3).map(|k| a[k * 4 + r] * b[col * 4 + k]).sum::<f32>() + if col == 3 { a[12 + r] } else { 0.0 };
        }
    }
    c
}

/// The base colour texture of a ped's part, for the shaders of the part that name none of their own:
/// `<set>_c0_000_ab` (name64), where `<set>` is the part's entry name without `+hi`/`+lo`, its
/// extension and its last word (two when the last is a number: `_cull_00`). The part's own textures
/// are named that way (`_ab` DiffuseTex, `_nm` the normal map, `_muv_id` and `_muv_nm` the material
/// maps of the clothes' shaders, joaat 0xD5ED50F4): in the 980 part entries of four ped archives, of 1,037
/// shader slots for which a texture of that name and kind is in a store, 1,020 hold it. The game
/// builds no such name (it gives a part its base colour at run time, 0x1435B5170), so the albedo is
/// taken only when `data`, the decoded entry, names a texture of the same set (an aligned u64 equal
/// to its name64: a texture's name record is 8-aligned).
pub fn part_albedo(name: &str, data: &[u8]) -> Option<u64> {
    let w: Vec<&str> = part_stem(name).split('_').collect();
    let cut = if w.len() > 2 && w[w.len() - 1].bytes().all(|c| c.is_ascii_digit()) { 2 } else { 1 };
    let set = w[..w.len().checked_sub(cut).filter(|&n| n > 0)?].join("_");
    let named = |kind: &str| names(data, vicerpf_core::hash::name64(&format!("{set}_c0_000_{kind}")));
    ["nm", "muv_id", "muv_nm"].into_iter().any(named).then(|| vicerpf_core::hash::name64(&format!("{set}_c0_000_ab")))
}

/// The base colour a ped kit gives a part. The kits (`character_kits_streamed.zmt`, a PSIN file; `kits`
/// is the file) list each part with its textures in a 56-byte structure (0x147FDAB5; parser record
/// 0x146C565F8): +0x00 the name64 of the part's name (as `part_stem`), +0x08 the base colour, +0x10
/// the normal map, +0x18 the material, +0x20 a map of more. A part has several when it comes in
/// several colours (skin tones, chosen per ped at run time); the one taken is the first whose normal
/// map the part itself names (`data`, its decoded entry), else the first. In 43 parts of four ped
/// archives that are in a kit and whose own shader names a DiffuseTex, 33 name a kit's base colour.
/// The game takes the base colour of a part from its component at run time (0x1435B5170 puts the
/// component's +0x60 texture where 0x140293C10 sets DiffuseTex); that +0x60 is the kit's +0x08 was
/// not traced in the executable.
pub fn kit_albedo(kits: &[u8], name: &str, data: &[u8]) -> Option<u64> {
    let stem = part_stem(name);
    // an entry with no name in the list is shown as its name64
    let part = u64::from_str_radix(stem, 16).ok().filter(|_| stem.len() == 16).unwrap_or_else(|| vicerpf_core::hash::name64(stem)).to_le_bytes();
    let word = |i: usize| kits.get(8 * i..8 * i + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
    let entries: Vec<(u64, u64)> = kits.chunks_exact(8).enumerate().filter(|(_, c)| *c == part).filter_map(|(i, _)| Some((word(i + 1)?, word(i + 2)?))).filter(|&(a, n)| a != 0 && n != 0).collect();
    entries.iter().find(|&&(_, n)| names(data, n)).or(entries.first()).map(|&(a, _)| a)
}

/// A part's entry name without its folder, extension and `+hi`/`+lo`.
fn part_stem(name: &str) -> &str {
    let stem = name.rsplit('/').next().unwrap_or(name);
    let stem = stem.rsplit_once('.').map_or(stem, |(s, _)| s);
    stem.strip_suffix("+hi").or_else(|| stem.strip_suffix("+lo")).unwrap_or(stem)
}

/// Whether `data` holds `hash` as an aligned u64 (a texture's name record is 8-aligned).
fn names(data: &[u8], hash: u64) -> bool {
    data.chunks_exact(8).any(|c| c == hash.to_le_bytes())
}

/// The package's texture stores, by texture hash. Only a store's tables are read (src/ttpf.rs, which
/// `convert` of a store uses too), and then the chunks a wanted texture covers.
pub struct Stores {
    files: Vec<PathBuf>,
    index: HashMap<u64, usize>,
    stores: HashMap<usize, crate::ttpf::Store>,
    png: HashMap<u64, Option<Vec<u8>>>,
    /// Duplicate texture hash -> the hash the stores hold the texture under.
    alias: HashMap<u64, u64>,
}

impl Stores {
    /// The stores under `game`/data/ttdb and `game`/pack/*/data/ttdb.
    pub fn open(game: &Path) -> Stores {
        let mut files = Vec::new();
        let mut dirs = vec![game.join("data").join("ttdb")];
        if let Ok(rd) = std::fs::read_dir(game.join("pack")) {
            dirs.extend(rd.flatten().map(|e| e.path().join("data").join("ttdb")));
        }
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttpf")) {
                    files.push(p);
                }
            }
        }
        files.sort();
        let (mut index, mut stores) = (HashMap::new(), HashMap::new());
        for (i, f) in files.iter().enumerate() {
            match crate::ttpf::Store::open(f) {
                Ok(st) => {
                    for t in &st.textures {
                        index.entry(t.hash).or_insert(i);
                    }
                    stores.insert(i, st);
                }
                Err(err) => eprintln!("{}: {err:#}", f.display()),
            }
        }
        Stores { files, index, stores, png: HashMap::new(), alias: HashMap::new() }
    }

    /// Adds a duplicates table (`ttdb/globalduplicates.ztdup` of an archive; src/tables.rs reads it).
    pub fn duplicates(&mut self, d: &[u8]) -> Result<()> {
        self.alias.extend(crate::tables::duplicates(d)?);
        Ok(())
    }

    /// Every texture hash a store holds.
    pub fn hashes(&self) -> impl Iterator<Item = u64> + '_ {
        self.index.keys().copied()
    }

    /// The store file that holds a texture.
    pub fn file(&self, hash: u64) -> Option<&Path> {
        self.index.get(&hash).map(|&i| self.files[i].as_path())
    }

    /// Every store file that holds a texture, and the texture's entry there. A few are in two or more.
    pub fn all(&self, hash: u64) -> Vec<(&Path, &bcpack::ttpf::Texture)> {
        let entry = |i: usize| self.stores.get(&i)?.textures.iter().find(|t| t.hash == hash);
        self.files.iter().enumerate().filter_map(|(i, f)| Some((f.as_path(), entry(i)?))).collect()
    }

    /// A texture as PNG, when a store has it and it decodes.
    pub fn png(&mut self, hash: u64) -> Option<Vec<u8>> {
        let hash = self.stored(hash); // one image per stored texture, however many names reach it
        if let Some(p) = self.png.get(&hash) {
            return p.clone();
        }
        let got = self.decode(hash).map_err(|e| eprintln!("texture {hash:016x}: {e:#}")).ok().flatten();
        self.png.insert(hash, got.clone());
        got
    }

    /// Whether a store holds the texture `hash`, under its own hash or through a duplicates table.
    pub fn holds(&self, hash: u64) -> bool {
        self.index.contains_key(&self.stored(hash))
    }

    /// The hash the stores hold the texture `hash` under: its own, else the one a duplicates table names.
    pub(crate) fn stored(&self, hash: u64) -> u64 {
        if self.index.contains_key(&hash) { hash } else { self.alias.get(&hash).copied().unwrap_or(hash) }
    }

    fn decode(&self, hash: u64) -> Result<Option<Vec<u8>>> {
        let hash = self.stored(hash);
        let Some(&i) = self.index.get(&hash) else { return Ok(None) };
        let st = &self.stores[&i];
        Ok(Some(st.png(st.textures.iter().find(|t| t.hash == hash).unwrap())?))
    }
}

/// A normal map as glTF wants it. The game's green points down the picture (docs/FORMAT.md, "Models") and glTF's up, so it is turned
/// over (`turn`): left as it is, what stands out would go in. GTA V's stay as they are, as which way theirs points was not checked. One
/// whose blue is 0 everywhere (BC5: x and y only) gets its z too, sqrt(1 - x^2 - y^2). BC1 and BC7 ones hold it in blue, about 255 on
/// flat parts.
fn for_gltf(png: &[u8], turn: bool) -> Option<Vec<u8>> {
    let mut img = crate::texture::read_png(png).ok().filter(|i| i.kind == crate::texture::Px::Rgba8)?;
    let bare = img.px.chunks_exact(4).all(|p| p[2] == 0);
    for p in img.px.chunks_exact_mut(4) {
        if turn {
            p[1] = 255 - p[1];
        }
        if bare {
            let (x, y) = (p[0] as f32 / 127.5 - 1.0, p[1] as f32 / 127.5 - 1.0);
            p[2] = (((1.0 - x * x - y * y).max(0.0).sqrt() + 1.0) * 127.5).round() as u8;
        }
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, img.width, img.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().ok()?.write_image_data(&img.px).ok()?;
    Some(out)
}

/// glTF binary of the drawables: a node and mesh per drawable, a primitive per geometry, a material
/// per shader with its diffuse texture and its normal map (PNG, from `tex`) when it has them. The game's Z-up axes
/// become glTF's Y-up ones. A drawable with bones also gets a node per bone, under one node of
/// their own, and a skin of them all; its geometries that follow bones are a second mesh on a
/// node with that skin (glTF wants every primitive of a skinned mesh to have joints). A drawable
/// without bones whose geometries follow some takes the skin before it: a ped's part after `join`.
pub fn glb(name: &str, ds: &[Drawable], tex: &mut dyn FnMut(u64) -> Option<Vec<u8>>) -> Result<Vec<u8>> {
    glb_of(name, ds, tex, true)
}

/// `glb` for GTA V's drawables, whose normal maps keep their green (`for_gltf`).
pub fn glb_gta5(name: &str, ds: &[Drawable], tex: &mut dyn FnMut(u64) -> Option<Vec<u8>>) -> Result<Vec<u8>> {
    glb_of(name, ds, tex, false)
}

fn glb_of(name: &str, ds: &[Drawable], tex: &mut dyn FnMut(u64) -> Option<Vec<u8>>, turn: bool) -> Result<Vec<u8>> {
    let mut bin: Vec<u8> = Vec::new();
    let (mut skins, mut roots) = (Vec::new(), Vec::new());
    let (mut views, mut accessors, mut meshes, mut nodes) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut materials, mut textures, mut images) = (Vec::new(), Vec::new(), Vec::new());
    // a texture's image, by its hash and whether it is a normal map (`for_gltf`)
    let mut image_of: HashMap<(u64, bool), Option<usize>> = HashMap::new();
    let mut view = |bin: &mut Vec<u8>, bytes: &[u8], target: Option<u32>| -> usize {
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let mut v = json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() });
        if let Some(t) = target {
            v["target"] = t.into();
        }
        bin.extend_from_slice(bytes);
        views.push(v);
        views.len() - 1
    };
    for (di, d) in ds.iter().enumerate() {
        let label = if d.name.is_empty() { format!("{name}_{di}") } else { d.name.clone() };
        // a material for each shader a primitive uses, none for the rest (a drawable that shares its
        // group's shaders with others names them all)
        let mut slot = vec![None; d.diffuse.len()];
        for (si, h) in d.diffuse.iter().enumerate().filter(|(si, _)| d.geometries.iter().any(|g| g.shader == *si && !g.positions.is_empty())) {
            slot[si] = Some(materials.len());
            let mut m = json!({ "name": format!("drawable{di}_shader{si}"), "doubleSided": true,
                "pbrMetallicRoughness": { "metallicFactor": 0.0, "roughnessFactor": 0.8 } });
            let maps = [(*h, false), (d.bump.get(si).copied().flatten(), true)];
            for (h, normal) in maps {
                let Some(h) = h else { continue };
                let img = *image_of.entry((h, normal)).or_insert_with(|| {
                    tex(h).map(|png| if normal { for_gltf(&png, turn).unwrap_or(png) } else { png }).map(|png| {
                        let v = view(&mut bin, &png, None);
                        images.push(json!({ "name": format!("{h:016x}"), "bufferView": v, "mimeType": "image/png" }));
                        images.len() - 1
                    })
                });
                if let Some(i) = img {
                    textures.push(json!({ "source": i, "sampler": 0 }));
                    if normal {
                        m["normalTexture"] = json!({ "index": textures.len() - 1 });
                    } else {
                        m["pbrMetallicRoughness"]["baseColorTexture"] = json!({ "index": textures.len() - 1 });
                    }
                }
            }
            materials.push(m);
        }
        let (mut prims, mut skinned) = (Vec::new(), Vec::new());
        // the second four bones of a vertex are written when any vertex of the drawable has them
        let sets = if d.geometries.iter().any(|g| g.weights.iter().any(|w| w[4..] != [0; 4])) { 2 } else { 1 };
        for (gi, g) in d.geometries.iter().enumerate() {
            if g.positions.is_empty() {
                continue;
            }
            let pos: Vec<[f32; 3]> = g.positions.iter().map(|p| [p[0], p[2], -p[1]]).collect();
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for p in &pos {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            let pv = view(&mut bin, &pos.iter().flatten().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>(), Some(34962));
            accessors.push(json!({ "bufferView": pv, "componentType": 5126, "count": pos.len(), "type": "VEC3", "min": lo, "max": hi }));
            let mut attrs = json!({ "POSITION": accessors.len() - 1 });
            if g.normals.len() == pos.len() {
                let nv = view(&mut bin, &g.normals.iter().flat_map(|n| [n[0], n[2], -n[1]]).flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>(), Some(34962));
                accessors.push(json!({ "bufferView": nv, "componentType": 5126, "count": pos.len(), "type": "VEC3" }));
                attrs["NORMAL"] = (accessors.len() - 1).into();
            }
            // glTF wants the sets numbered without a gap, so a skipped one goes out as zeros
            let none = vec![[0.0f32; 2]; pos.len()];
            let first = if g.more_uvs.is_empty() { g.uvs.as_ref() } else { Some(g.uvs.as_ref().unwrap_or(&none)) };
            for (set, uv) in first.into_iter().chain(g.more_uvs.iter().map(|s| s.as_ref().unwrap_or(&none))).enumerate() {
                let uvv = view(&mut bin, &uv.iter().flatten().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>(), Some(34962));
                accessors.push(json!({ "bufferView": uvv, "componentType": 5126, "count": uv.len(), "type": "VEC2" }));
                attrs[format!("TEXCOORD_{set}")] = (accessors.len() - 1).into();
            }
            let follows = !g.joints.is_empty() && !(d.bones.is_empty() && skins.is_empty());
            for set in 0..if follows { sets } else { 0 } {
                let jv = view(&mut bin, &g.joints.iter().flat_map(|j| &j[4 * set..4 * set + 4]).flat_map(|j| j.to_le_bytes()).collect::<Vec<u8>>(), Some(34962));
                accessors.push(json!({ "bufferView": jv, "componentType": 5123, "count": pos.len(), "type": "VEC4" }));
                attrs[format!("JOINTS_{set}")] = (accessors.len() - 1).into();
                let wv = view(&mut bin, &g.weights.iter().flat_map(|w| &w[4 * set..4 * set + 4]).copied().collect::<Vec<u8>>(), Some(34962));
                accessors.push(json!({ "bufferView": wv, "componentType": 5121, "normalized": true, "count": pos.len(), "type": "VEC4" }));
                attrs[format!("WEIGHTS_{set}")] = (accessors.len() - 1).into();
            }
            let mut p = json!({ "attributes": attrs, "extras": { "vicerpf": { "drawable": di, "geometry": gi } } });
            if g.indices.is_empty() {
                p["mode"] = 0.into(); // points
            } else {
                let iv = view(&mut bin, &g.indices.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<u8>>(), Some(34963));
                accessors.push(json!({ "bufferView": iv, "componentType": 5125, "count": g.indices.len(), "type": "SCALAR" }));
                p["indices"] = (accessors.len() - 1).into();
            }
            if let Some(&Some(m)) = slot.get(g.shader) {
                // a second geometry on one shader gets a copy of the material, named for it (`material_name`)
                let m = match material_name(d, di, gi) {
                    Some(n) if !n.ends_with(&format!("_shader{}", g.shader)) => {
                        let mut copy = materials[m].clone();
                        copy["name"] = n.into();
                        materials.push(copy);
                        materials.len() - 1
                    }
                    _ => m,
                };
                p["material"] = m.into();
            }
            if follows { skinned.push(p) } else { prims.push(p) }
        }
        if !prims.is_empty() {
            meshes.push(json!({ "name": label, "primitives": prims }));
            nodes.push(json!({ "name": label, "mesh": meshes.len() - 1 }));
            roots.push(nodes.len() - 1);
        }
        if d.bones.is_empty() {
            if !skinned.is_empty() {
                meshes.push(json!({ "name": format!("{label}_skinned"), "primitives": skinned }));
                nodes.push(json!({ "name": format!("{label}_skinned"), "mesh": meshes.len() - 1, "skin": skins.len() - 1 }));
                roots.push(nodes.len() - 1);
            }
            continue;
        }
        let base = nodes.len();
        let mut children = vec![Vec::new(); d.bones.len() + 1];
        for (i, b) in d.bones.iter().enumerate() {
            children[b.parent.unwrap_or(d.bones.len())].push(base + i);
        }
        let mut inverse = Vec::with_capacity(64 * d.bones.len());
        for (b, kids) in d.bones.iter().zip(&children) {
            let (t, q, s, m) = (b.translation, b.rotation, b.scale, &b.inverse_bind);
            let mut n = json!({ "name": if b.name.is_empty() { format!("{:08x}", b.hash) } else { b.name.clone() },
                "translation": [t[0], t[2], -t[1]], "rotation": [q[0], q[2], -q[1], q[3]], "scale": [s[0], s[2], s[1]] });
            if !kids.is_empty() {
                n["children"] = json!(kids);
            }
            nodes.push(n);
            // the axes turn on both sides of the matrix; its fourth row is not the entry's (it has other values there)
            for column in [[m[0], m[2], -m[1], 0.0], [m[8], m[10], -m[9], 0.0], [-m[4], -m[6], m[5], 0.0], [m[12], m[14], -m[13], 1.0]] {
                inverse.extend(column.iter().flat_map(|f| f.to_le_bytes()));
            }
        }
        nodes.push(json!({ "name": format!("{label}_skeleton"), "children": children[d.bones.len()] }));
        roots.push(nodes.len() - 1);
        let iv = view(&mut bin, &inverse, None);
        accessors.push(json!({ "bufferView": iv, "componentType": 5126, "count": d.bones.len(), "type": "MAT4" }));
        skins.push(json!({ "name": label, "joints": (base..base + d.bones.len()).collect::<Vec<_>>(),
            "inverseBindMatrices": accessors.len() - 1, "skeleton": nodes.len() - 1 }));
        if !skinned.is_empty() {
            meshes.push(json!({ "name": format!("{label}_skinned"), "primitives": skinned }));
            nodes.push(json!({ "name": format!("{label}_skinned"), "mesh": meshes.len() - 1, "skin": skins.len() - 1 }));
            roots.push(nodes.len() - 1);
        }
    }
    ensure!(!meshes.is_empty(), "no geometry");
    let mut doc = json!({
        "asset": { "version": "2.0", "generator": concat!("vicerpf ", env!("CARGO_PKG_VERSION")) },
        "scene": 0,
        "scenes": [{ "nodes": roots }],
        "nodes": nodes, "meshes": meshes, "accessors": accessors, "bufferViews": views,
        "buffers": [{ "byteLength": bin.len() }],
    });
    if !skins.is_empty() {
        doc["skins"] = Value::Array(skins);
    }
    if !materials.is_empty() {
        doc["materials"] = Value::Array(materials);
    }
    if !images.is_empty() {
        doc["images"] = Value::Array(images);
        doc["textures"] = Value::Array(textures);
        doc["samplers"] = json!([{ "wrapS": 10497, "wrapT": 10497 }]);
    }
    let mut js = serde_json::to_vec(&doc)?;
    while js.len() % 4 != 0 {
        js.push(b' ');
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let total = 12 + 8 + js.len() + 8 + bin.len();
    ensure!(total <= u32::MAX as usize, "the model is over 4 GiB");
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(js.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&js);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A model built by hand, one triangle whose shader names the texture `tex` as its diffuse map, and its virtual
    /// block's size. The physical block is `phys` bytes, with the vertices (36 bytes) at `at` and the meshlet (40)
    /// 0x80 after them.
    pub(crate) fn textured_model(tex: u64, phys: usize, at: usize) -> (Vec<u8>, usize) {
        const VIRT: usize = 0x700;
        let (v, p) = (|o: u64| (0x5000_0000 + o).to_le_bytes(), |o: usize| (0x6000_0000 + o as u64).to_le_bytes());
        let mut d = vec![0u8; VIRT + phys];
        // drawable -> models -> model -> geometry -> vertex buffer and meshlets; drawable -> shaders -> shader -> maps
        for (o, to) in [(0x50, 0x100), (0x100, 0x110), (0x110, 0x120), (0x128, 0x158), (0x158, 0x160), (0x168, 0x1C0), (0x1A0, 0x210), (0x200, 0x440), (0x210, 0x220), (0x10, 0x600), (0x610, 0x620), (0x620, 0x640), (0x650, 0x680), (0x660, 0x690), (0x680, 0x6A0), (0x6D0, 0x6E0)] {
            put(&mut d, o, &v(to));
        }
        for o in [0x108, 0x130, 0x156, 0x618] {
            put(&mut d, o, &1u16.to_le_bytes());
        }
        put(&mut d, 0x1C8, &3u32.to_le_bytes());
        put(&mut d, 0x1CC, &12u16.to_le_bytes());
        put(&mut d, 0x1D8, &p(at));
        put(&mut d, 0x228, &10u32.to_le_bytes());
        put(&mut d, 0x22C, &4u16.to_le_bytes());
        put(&mut d, 0x238, &p(at + 0x80));
        (d[0x440 + 0xD0], d[0x440 + 0x104]) = (12, 6);
        d[0x691] = 1;
        put(&mut d, 0x698, &DIFFUSE.to_le_bytes());
        put(&mut d, 0x6E8, &tex.to_le_bytes());
        for (i, x) in [0f32, 0., 0., 1., 0., 0., 0., 1., 0.].iter().enumerate() {
            put(&mut d, VIRT + at + 4 * i, &x.to_le_bytes());
        }
        let m = VIRT + at + 0x80;
        put(&mut d, m, &1u16.to_le_bytes());
        put(&mut d, m + 4, &1u32.to_le_bytes());
        put(&mut d, m + 8, &3u32.to_le_bytes());
        put(&mut d, m + 28, &(1u32 << 7 | 2 << 14).to_le_bytes());
        for i in 0..3u16 {
            put(&mut d, m + 32 + 2 * i as usize, &i.to_le_bytes());
        }
        (d, VIRT)
    }

    #[test]
    fn a_model_built_by_hand_reads() {
        let (d, virt) = textured_model(0xABCD, 0x100, 0);
        let m = drawables(&d, virt).unwrap();
        assert_eq!((m.len(), m[0].geometries.len(), m[0].geometries[0].positions.len(), &m[0].geometries[0].indices[..]), (1, 1, 3, &[0, 1, 2][..]));
        assert_eq!(listed_textures(&d, virt).unwrap(), [0xABCD]);
        assert_eq!(data_parts(&d, virt, false).unwrap(), [("vertices", virt, 36), ("meshlets", virt + 0x80, 40)]);
    }

    /// A level of detail with more than 64 models, as three of the game's own files have, reads whole. One with more than
    /// `models` takes, or with a pointer that leads nowhere, is an error, also with a far level that reads: that one never
    /// stands in for it.
    #[test]
    fn a_long_model_list_reads() {
        let (d, virt) = textured_model(0xABCD, 0x100, 0);
        // the pointers of the list go behind the virtual block, all to the one model
        let list = |n: usize| {
            let mut d = [&d[..virt], &0x5000_0120u64.to_le_bytes().repeat(n), &d[virt..]].concat();
            put(&mut d, 0x100, &(0x5000_0000 + virt as u64).to_le_bytes());
            put(&mut d, 0x108, &(n as u16).to_le_bytes());
            (d, virt + 8 * n)
        };
        for n in [1, 64, 65, 89, 256] {
            let (d, virt) = list(n);
            let m = drawables(&d, virt).unwrap();
            assert_eq!((m.len(), m[0].geometries.len()), (1, n));
            assert_eq!(data_parts(&d, virt, false).unwrap(), [("vertices", virt, 36), ("meshlets", virt + 0x80, 40)], "{n}");
        }
        // every reader of a file's drawables says so, and none gives the far level (its list of one goes in at 0x6F0)
        let refused = |mut d: Vec<u8>, virt: usize, what: &str| {
            for far in [false, true] {
                if far {
                    for (at, to) in [(0x60, 0x6F0), (0x6F0, 0x110)] {
                        put(&mut d, at, &(0x5000_0000u64 + to).to_le_bytes());
                    }
                    put(&mut d, 0x6F8, &1u16.to_le_bytes());
                    assert!(R { d: &d, virt }.models(0x6F0).is_some());
                }
                for e in [drawables(&d, virt).err(), locate(&d, virt).err(), shader_names(&d, virt).err(), maps(&d, virt).err(), data_parts(&d, virt, false).err()] {
                    let e = format!("{:#}", e.unwrap_or_else(|| panic!("{what}, far {far}: read")));
                    assert!(e.contains("the model list"), "{what}: {e}");
                }
            }
        };
        let (d, virt) = list(257);
        refused(d, virt, "257 models");
        // the last of 89, or the count: the pointer after them is the vertices' first bytes
        let (mut d, virt) = list(89);
        put(&mut d, 0x108, &90u16.to_le_bytes());
        refused(d.clone(), virt, "a count of 90");
        put(&mut d, 0x108, &89u16.to_le_bytes());
        put(&mut d, virt - 8, &(0x5000_0000 + virt as u64).to_le_bytes());
        refused(d, virt, "a bad last pointer");
        // a list without one model that reads is only known by the far level behind it
        for to in [0x5000_0700u64, 0x5FFF_FFF0] {
            let (mut d, virt) = textured_model(0xABCD, 0x100, 0);
            for (at, to) in [(0x50, to), (0x60, 0x5000_06F0), (0x6F0, 0x5000_0110)] {
                put(&mut d, at, &to.to_le_bytes());
            }
            put(&mut d, 0x6F8, &1u16.to_le_bytes());
            assert!(R { d: &d, virt }.models(0x6F0).is_some());
            assert!(format!("{:#}", drawables(&d, virt).err().unwrap()).contains("the nearest level"));
        }
    }

    /// The parts of a lower level of detail are listed too, once when two levels share them.
    #[test]
    fn every_level_of_detail_has_its_parts() {
        let (near, virt) = textured_model(0xABCD, 0x100, 0);
        let (far, _) = textured_model(0xABCD, 0x100, 0x40);
        // `far` behind `near` in the virtual block, its pointers moved along; its models are level `l`
        let mut both = [&near[..virt], &far[..virt], &near[virt..]].concat();
        for o in (virt..2 * virt).step_by(8) {
            let p = u64::from_le_bytes(both[o..o + 8].try_into().unwrap());
            if (0x5000_0000..0x5000_0000 + virt as u64).contains(&p) {
                put(&mut both, o, &(p + virt as u64).to_le_bytes());
            }
        }
        // only the levels lead to it, not a drawable of its own
        put(&mut both, virt + 0x50, &[0; 8]);
        let parts = |at: usize| [("vertices", 2 * virt + at, 36), ("meshlets", 2 * virt + at + 0x80, 40)];
        for l in [0x58, 0x60, 0x68] {
            let mut d = both.clone();
            put(&mut d, l, &(0x5000_0100 + virt as u64).to_le_bytes());
            assert_eq!(data_parts(&d, 2 * virt, false).unwrap(), [parts(0), parts(0x40)].concat(), "{l:#x}");
            put(&mut d, l, &0x5000_0100u64.to_le_bytes());
            assert_eq!(data_parts(&d, 2 * virt, false).unwrap(), parts(0), "{l:#x}");
        }
    }

    /// Counts that ask for more than the file holds are an error before any memory is set aside for them.
    #[test]
    fn a_count_past_the_file_is_an_error() {
        let (d, virt) = textured_model(0xABCD, 0x100, 0);
        // the triangles and the references of the meshlets
        for o in [4, 8] {
            let mut bad = d.clone();
            put(&mut bad, virt + 0x80 + o, &0x4000_0000u32.to_le_bytes());
            let e = format!("{:#}", drawables(&bad, virt).err().unwrap());
            assert!(e.contains("references run past the end of the file"), "{e}");
        }
        // a dictionary of the one vertex buffer
        let mut d = d;
        put(&mut d, 0x10, &0x5000_0168u64.to_le_bytes());
        put(&mut d, 0x18, &1u16.to_le_bytes());
        put(&mut d, 0x168, &0x5000_01C0u64.to_le_bytes());
        assert_eq!(vertex_sets(&d, virt).unwrap().len(), 1);
        put(&mut d, 0x1C8, &u32::MAX.to_le_bytes());
        let e = format!("{:#}", vertex_sets(&d, virt).err().unwrap());
        assert!(e.contains("4294967295 vertices run past the end of the file"), "{e}");
    }

    /// Every map of every shader is read, not the diffuse one alone; "no texture" is left out.
    #[test]
    fn a_shader_groups_maps() {
        let mut d = vec![0u8; 0x300];
        let put = |d: &mut Vec<u8>, at: usize, v: u64| d[at..at + 8].copy_from_slice(&v.to_le_bytes());
        let p = |o: u64| 0x5000_0000 + o;
        // shader group 0x00: shaders at 0x40 (A at 0x60, B at 0xA0), two of them
        put(&mut d, 0x10, p(0x40));
        d[0x18] = 2;
        put(&mut d, 0x40, p(0x60));
        put(&mut d, 0x48, p(0xA0));
        // A: textures at 0xE0 (objects 0x180 and 0x1A0), parameters at 0x100: DiffuseTex -> 0, BumpTex -> 1
        put(&mut d, 0x60 + 0x10, p(0xE0));
        put(&mut d, 0x60 + 0x20, p(0x100));
        put(&mut d, 0xE0, p(0x180));
        put(&mut d, 0xE8, p(0x1A0));
        d[0x101] = 2;
        d[0x108..0x10C].copy_from_slice(&DIFFUSE.to_le_bytes());
        d[0x110..0x114].copy_from_slice(&0x1E77_BF4Cu32.to_le_bytes());
        d[0x114..0x118].copy_from_slice(&4u32.to_le_bytes());
        // B: textures at 0x140 (objects 0x1C0, no texture, and 0x180 again), parameters at 0x160
        put(&mut d, 0xA0 + 0x10, p(0x140));
        put(&mut d, 0xA0 + 0x20, p(0x160));
        put(&mut d, 0x140, p(0x1C0));
        put(&mut d, 0x148, p(0x180));
        d[0x161] = 2;
        d[0x168..0x16C].copy_from_slice(&DIFFUSE.to_le_bytes());
        d[0x170..0x174].copy_from_slice(&0xC6F4_6E79u32.to_le_bytes());
        d[0x174..0x178].copy_from_slice(&4u32.to_le_bytes());
        // texture objects point to name records whose +8 is the hash
        for (obj, rec, h) in [(0x180, 0x200, 0x1111), (0x1A0, 0x220, 0x2222), (0x1C0, 0x240, NO_TEXTURE)] {
            put(&mut d, obj + 0x30, p(rec));
            put(&mut d, rec as usize + 8, h);
        }
        let r = R { d: &d, virt: d.len() };
        assert_eq!(shader_maps(&r, 0), [(DIFFUSE, 0x1111), (0x1E77_BF4C, 0x2222), (0xC6F4_6E79, 0x1111)]);
    }


    fn put(d: &mut [u8], o: usize, b: &[u8]) {
        d[o..o + b.len()].copy_from_slice(b);
    }

    /// A drawable built by hand with a skeleton of two bones and one triangle whose model names its
    /// bones by hash: the bones read back, a bone number becomes the bone of that hash, a hash the
    /// skeleton lacks becomes a bone of its own, and the glTF has the bone nodes and a skin. With
    /// the flag that says so, the numbers are the skeleton's own.
    #[test]
    fn a_skeleton_and_a_skin_read_back_and_make_gltf() {
        const VIRT: usize = 0x580;
        let v = |o: u64| (0x5000_0000 + o).to_le_bytes();
        let p = |o: u64| (0x6000_0000 + o).to_le_bytes();
        let floats = |f: &[f32]| f.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let mut d = vec![0u8; VIRT + 0x100];
        put(&mut d, 0x18, &v(0x280)); // drawable: skeleton, model list
        put(&mut d, 0x50, &v(0x100));
        put(&mut d, 0x100, &v(0x110));
        put(&mut d, 0x108, &1u16.to_le_bytes());
        put(&mut d, 0x110, &v(0x120)); // the model: one geometry (+0x10 and +0x36), a list of three hashes
        put(&mut d, 0x128, &v(0x158));
        put(&mut d, 0x130, &1u16.to_le_bytes());
        put(&mut d, 0x134, &3u16.to_le_bytes());
        put(&mut d, 0x148, &v(0x260));
        d[0x151] = 0x05;
        put(&mut d, 0x156, &1u16.to_le_bytes());
        put(&mut d, 0x158, &v(0x160)); // the geometry
        put(&mut d, 0x168, &v(0x1C0));
        put(&mut d, 0x1A0, &v(0x210));
        put(&mut d, 0x1D8, &p(0)); // vertex buffer: data, declaration
        put(&mut d, 0x200, &v(0x440));
        put(&mut d, 0x210, &v(0x220)); // meshlets: their buffer
        put(&mut d, 0x228, &10u32.to_le_bytes());
        put(&mut d, 0x22C, &4u16.to_le_bytes());
        put(&mut d, 0x238, &p(0x80));
        for (i, h) in [0x1111_1111u32, 0x2222_2222, 0x3333_3333].iter().enumerate() {
            put(&mut d, 0x260 + 4 * i, &h.to_le_bytes());
        }
        put(&mut d, 0x2A8, &v(0x300)); // skeleton: bones, inverse bind matrices, count
        put(&mut d, 0x2B0, &v(0x3A0));
        put(&mut d, 0x2EC, &2u16.to_le_bytes());
        for (i, (hash, name, parent, t)) in [(0x1111_1111u32, 0x420, -1i16, [0.0f32; 3]), (0x3333_3333, 0x428, 0, [1.0, 2.0, 3.0])].iter().enumerate() {
            let b = 0x300 + 0x50 * i;
            put(&mut d, b, &floats(&[0.0, 0.0, 0.0, 1.0]));
            put(&mut d, b + 0x10, &floats(t));
            put(&mut d, b + 0x1C, &hash.to_le_bytes());
            put(&mut d, b + 0x20, &floats(&[1.0; 3]));
            put(&mut d, b + 0x30, &v(*name));
            put(&mut d, b + 0x46, &parent.to_le_bytes());
            // the game leaves other values in the matrix's fourth row
            put(&mut d, 0x3A0 + 0x40 * i, &floats(&[1.0, 0.0, 0.0, 9.0, 0.0, 1.0, 0.0, 9.0, 0.0, 0.0, 1.0, 9.0, -t[0], -t[1], -t[2], 9.0]));
        }
        put(&mut d, 0x420, b"root");
        put(&mut d, 0x428, b"arm");
        put(&mut d, 0x440 + 4 * 16, &0x30u32.to_le_bytes()); // declaration: positions, weights, bone numbers
        put(&mut d, 0x440 + 4 * 20, &0x40u32.to_le_bytes());
        (d[0x440 + 0xD0], d[0x440 + 0x104]) = (12, 6);
        (d[0x440 + 0xD0 + 16], d[0x440 + 0x104 + 16]) = (4, 0x1C);
        (d[0x440 + 0xD0 + 20], d[0x440 + 0x104 + 20]) = (4, 0x1E);
        let vd = VIRT;
        put(&mut d, vd, &floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]));
        put(&mut d, vd + 0x30, &[255, 0, 0, 0, 128, 127, 0, 0, 255, 0, 0, 0]);
        put(&mut d, vd + 0x40, &[0, 0, 0, 0, 2, 1, 0, 0, 2, 7, 0, 0]); // the 7 has no weight
        let md = VIRT + 0x80;
        put(&mut d, md, &1u16.to_le_bytes());
        put(&mut d, md + 4, &1u32.to_le_bytes());
        put(&mut d, md + 8, &3u32.to_le_bytes());
        put(&mut d, md + 28, &(1u32 << 7 | 2 << 14).to_le_bytes());
        for i in 0..3u16 {
            put(&mut d, md + 32 + 2 * i as usize, &i.to_le_bytes());
        }

        let ds = drawables(&d, VIRT).unwrap();
        assert_eq!(ds.len(), 1);
        let b = &ds[0].bones;
        assert_eq!(b.iter().map(|b| (b.name.as_str(), b.hash, b.parent)).collect::<Vec<_>>(), [("root", 0x1111_1111, None), ("arm", 0x3333_3333, Some(0)), ("", 0x2222_2222, None)]);
        assert_eq!(b[1].translation, [1.0, 2.0, 3.0]);
        let g = &ds[0].geometries[0];
        assert_eq!(g.joints, [[0; 8], [1, 2, 0, 0, 0, 0, 0, 0], [1, 0, 0, 0, 0, 0, 0, 0]]);
        assert_eq!(g.weights[1], [128, 127, 0, 0, 0, 0, 0, 0]);

        let glb = glb("t", &ds, &mut |_| None).unwrap();
        let n = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&glb[20..20 + n]).unwrap();
        let names: Vec<&str> = doc["nodes"].as_array().unwrap().iter().map(|n| n["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["root", "arm", "22222222", "t_0_skeleton", "t_0_skinned"]);
        assert_eq!(doc["nodes"][0]["children"], json!([1]));
        assert_eq!(doc["nodes"][1]["translation"], json!([1.0, 3.0, -2.0])); // z up became y up
        assert_eq!(doc["nodes"][3]["children"], json!([0, 2]));
        assert_eq!(doc["scenes"][0]["nodes"], json!([3, 4]));
        assert_eq!(doc["skins"][0]["joints"], json!([0, 1, 2]));
        assert_eq!(doc["nodes"][4]["skin"], 0);
        let attributes = &doc["meshes"][0]["primitives"][0]["attributes"];
        assert!(attributes["JOINTS_0"].is_u64() && attributes["WEIGHTS_0"].is_u64() && attributes["JOINTS_1"].is_null());
        let inverse = &doc["accessors"][doc["skins"][0]["inverseBindMatrices"].as_u64().unwrap() as usize];
        assert_eq!((&inverse["type"], &inverse["count"]), (&json!("MAT4"), &json!(3)));
        let at = 20 + n + 8 + doc["bufferViews"][inverse["bufferView"].as_u64().unwrap() as usize]["byteOffset"].as_u64().unwrap() as usize;
        let arm: Vec<f32> = (0..16).map(|k| f32::from_le_bytes(glb[at + 64 + 4 * k..at + 68 + 4 * k].try_into().unwrap())).collect();
        assert_eq!(arm[12..], [-1.0, -3.0, 2.0, 1.0]);
        assert_eq!((arm[3], arm[7], arm[11]), (0.0, 0.0, 0.0));

        // without the list the numbers are the skeleton's own, and one past its bones costs the skin
        d[0x151] = 0x21;
        put(&mut d, vd + 0x44, &[1, 0]);
        put(&mut d, vd + 0x48, &[1]);
        let ds = drawables(&d, VIRT).unwrap();
        assert_eq!((ds[0].bones.len(), ds[0].geometries[0].joints[1]), (2, [1, 0, 0, 0, 0, 0, 0, 0]));
        put(&mut d, vd + 0x44, &[2]);
        assert!(drawables(&d, VIRT).unwrap()[0].geometries[0].joints.is_empty());
    }

    /// Two parts of a ped joined to its skeleton: a bone a part names by hash becomes the skeleton's
    /// bone of that hash, a bone the skeleton lacks is added once, with the place and the parent of
    /// the part that holds it (whichever part comes first), and the glTF has one skeleton and one
    /// skin that both parts' meshes follow.
    #[test]
    fn parts_join_one_skeleton() {
        let bone = |name: &str, hash: u32, parent: Option<usize>, x: f32| Bone {
            name: name.into(),
            hash,
            parent,
            on: 0,
            translation: [x, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
            inverse_bind: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -x, 0.0, 0.0, 1.0],
        };
        let part = |name: &str, bones: Vec<Bone>, joints: [u16; 8]| Drawable {
            geometries: vec![Geometry { positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], uvs: None, more_uvs: Vec::new(), normals: Vec::new(), indices: vec![0, 1, 2], shader: 0, joints: vec![joints; 3], weights: vec![[128, 127, 0, 0, 0, 0, 0, 0]; 3] }],
            diffuse: vec![None],
            bump: Vec::new(),
            bones,
            name: name.into(),
        };
        let skeleton = vec![bone("root", 1, None, 0.0), bone("arm", 2, Some(0), 1.0)];
        // the body names the arm and a bone the skeleton lacks; the face holds that bone, under one of its own
        let body = part("body", vec![bone("", 2, None, 0.0), bone("", 4, None, 0.0)], [1, 0, 9, 0, 0, 0, 0, 0]); // the 9 has no weight
        let face = part("face", vec![bone("jaw", 3, None, 5.0), bone("lip", 4, Some(0), 6.0), bone("", 1, None, 0.0)], [1, 2, 0, 0, 0, 0, 0, 0]);
        let ds = join(skeleton, vec![body, face]).unwrap();
        assert_eq!(ds.len(), 3);
        assert_eq!(ds[0].bones.iter().map(|b| (b.name.as_str(), b.hash, b.parent)).collect::<Vec<_>>(), [("root", 1, None), ("arm", 2, Some(0)), ("lip", 4, Some(3)), ("jaw", 3, None)]);
        assert_eq!(ds[0].bones[2].translation, [6.0, 0.0, 0.0]);
        assert!(ds[1].bones.is_empty() && ds[2].bones.is_empty());
        assert_eq!((ds[1].geometries[0].joints[0], ds[2].geometries[0].joints[0]), ([2, 1, 9, 0, 0, 0, 0, 0], [2, 0, 0, 0, 0, 0, 0, 0]));

        let glb = glb("t", &ds, &mut |_| None).unwrap();
        let n = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&glb[20..20 + n]).unwrap();
        let names: Vec<&str> = doc["nodes"].as_array().unwrap().iter().map(|n| n["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["root", "arm", "lip", "jaw", "t_0_skeleton", "body_skinned", "face_skinned"]);
        assert_eq!((&doc["nodes"][3]["children"], &doc["nodes"][4]["children"]), (&json!([2]), &json!([0, 3])));
        assert_eq!(doc["skins"].as_array().unwrap().len(), 1);
        assert_eq!(doc["skins"][0]["joints"], json!([0, 1, 2, 3]));
        assert_eq!((&doc["nodes"][5]["skin"], &doc["nodes"][6]["skin"]), (&json!(0), &json!(0)));
        assert_eq!(doc["scenes"][0]["nodes"], json!([4, 5, 6]));

        // a bone number past a part's bones is refused
        let bad = part("bad", vec![bone("", 2, None, 0.0)], [1, 0, 0, 0, 0, 0, 0, 0]);
        assert!(join(vec![bone("root", 1, None, 0.0)], vec![bad]).is_err());

        // a part's top bone hangs on the skeleton's bone it names, and the inverse bind matrices of the bones under it
        // take that bone's; one that names a bone the skeleton lacks stays
        let skeleton = vec![bone("root", 1, None, 0.0), bone("head", 2, Some(0), 1.0)];
        let on = |on: u32, b: Bone| Bone { on, ..b };
        let eyes = part("eyes", vec![on(2, bone("face", 3, None, 0.0)), on(2, bone("eye", 5, Some(0), 2.0)), on(9, bone("tail", 6, None, 4.0))], [1, 0, 0, 0, 0, 0, 0, 0]);
        let ds = join(skeleton, vec![eyes]).unwrap();
        assert_eq!(ds[0].bones.iter().map(|b| b.parent).collect::<Vec<_>>(), [None, Some(0), Some(1), Some(2), None]);
        assert_eq!([2, 3, 4].map(|i| ds[0].bones[i].inverse_bind[12]), [-1.0, -3.0, -4.0]);

        // a later part's parent under the bone it would place is not taken: that would be a loop
        let a = part("a", vec![bone("", 4, None, 0.0), bone("c", 6, Some(0), 1.0)], [0; 8]);
        let b = part("b", vec![bone("c", 6, None, 1.0), bone("x", 4, Some(0), 2.0)], [0; 8]);
        let ds = join(vec![bone("root", 1, None, 0.0)], vec![a, b]).unwrap();
        assert_eq!(ds[0].bones.iter().map(|b| (b.hash, b.parent)).collect::<Vec<_>>(), [(1, None), (4, None), (6, Some(1))]);

        // the fourth row is taken as 0, 0, 0, 1: a quarter turn about z after a step along x is a step along y
        let turn = [0.0, 1.0, 0.0, 9.0, -1.0, 0.0, 0.0, 9.0, 0.0, 0.0, 1.0, 9.0, 0.0, 0.0, 0.0, 9.0];
        let step = [1.0, 0.0, 0.0, 9.0, 0.0, 1.0, 0.0, 9.0, 0.0, 0.0, 1.0, 9.0, 1.0, 0.0, 0.0, 9.0];
        assert_eq!(&affine(&turn, &step)[12..15], &[0.0, 1.0, 0.0]);
        assert_eq!(&affine(&turn, &step)[..3], &[0.0, 1.0, 0.0]);
    }

    /// A drawable whose own skeleton is at 0x200, with a list at 0xB0 of the skeletons `names` counts from there. The skeletons
    /// are 0x80 bytes apart and share their `n` bones at 0x400, which are read as their matrices too.
    fn listed(names: &[u64], n: u16) -> Vec<u8> {
        let mut d = vec![0u8; 0x400 + 0x50 * n as usize];
        let mut put = |at: usize, b: &[u8]| d[at..at + b.len()].copy_from_slice(b);
        let v = |o: u64| (0x5000_0000 + o).to_le_bytes();
        put(0x18, &v(0x200));
        put(0x9C, &(names.len() as u32).to_le_bytes());
        put(0xA0, &v(0xB0));
        for (i, s) in names.iter().enumerate() {
            put(0xB0 + 8 * i, &v(0x200 + 0x80 * s));
        }
        for s in (0x200..0x400).step_by(0x80) {
            put(s + 0x28, &v(0x400));
            put(s + 0x30, &v(0x400));
            put(s + 0x6C, &n.to_le_bytes());
        }
        for i in 0..n as usize {
            put(0x400 + 0x50 * i + 0x46, &(-1i16).to_le_bytes());
        }
        d
    }

    /// A skeleton that a drawable names over and over is read once, and its own is not read again.
    #[test]
    fn a_skeleton_named_over_and_over_is_read_once() {
        let d = listed(&[0, 1, 1, 0, 2, 1, 2], 10);
        let r = R { d: &d, virt: d.len() };
        let mut bones = skeleton(&r, 0x200).unwrap();
        more_bones(&r, 0, &mut bones).unwrap();
        assert_eq!(bones.len(), 30);
    }

    /// Two other skeletons of 30,000 bones are added. With a third there would be more than 65,536 bones, and none is.
    #[test]
    fn skeletons_of_too_many_bones_are_left_out() {
        let read = |names: &[u64]| {
            let (d, mut bones) = (listed(names, 30_000), Vec::new());
            let done = more_bones(&R { d: &d, virt: d.len() }, 0, &mut bones);
            (bones.len(), done.map_err(|e| e.to_string()))
        };
        assert_eq!(read(&[1, 2]), (60_000, Ok(())));
        assert_eq!(read(&[1, 2, 3]), (0, Err("more than 65,536 bones".into())));
    }

    /// Each bone of a ped's part names a bone of a ped's skeleton, the same one as the bone it is under, and the bones
    /// of those skeletons name none.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn a_part_names_the_bone_it_hangs_on() {
        use rayon::prelude::*;
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let read = |archive: &str| -> Vec<Vec<Bone>> {
            let (a, _) = ctx.open(&format!("{}/packs.rpf/packs/base/models/{archive}.rpf", dir.display())).unwrap();
            let entries: Vec<_> = a.entries.iter().filter(|e| !a.is_archive(e) && e.virt > 0 && ["dr", "dd", "ft"].iter().any(|x| ctx.name(e).ends_with(&ctx.exe.platform.ext(x)))).collect();
            entries.par_iter().flat_map_iter(|e| {
                let d = a.read(&ctx.exe, e).unwrap();
                let r = R { d: &d, virt: e.virt as usize };
                locate(&d, r.virt).unwrap().into_iter().map(|(o, _)| {
                    let mut bones = r.v(o + 0x18).map(|s| skeleton(&r, s).unwrap()).unwrap_or_default();
                    more_bones(&r, o, &mut bones).unwrap();
                    bones
                }).filter(|b| !b.is_empty()).collect::<Vec<_>>()
            }).collect()
        };
        let bodies = read("metaped_fragments");
        assert!(bodies.iter().flatten().all(|b| b.on == 0));
        let names: std::collections::HashSet<u32> = bodies.iter().flatten().map(|b| b.hash).collect();
        let (mut skeletons, mut tops, mut under) = (0, 0, 0);
        for letter in "a b c d e f g h j l m n p r s t u v w hair hand player animals head_fb head_fo head_fr head_mb head_mo head_mr cutscene_a_f cutscene_g_l cutscene_m_r cutscene_s_z".split(' ') {
            for bones in read(&format!("metapeds_{letter}")) {
                skeletons += 1;
                for b in &bones {
                    match b.parent {
                        Some(p) => {
                            assert_eq!(b.on, bones[p].on, "{letter}: {}", b.name);
                            under += 1;
                        }
                        None => {
                            assert!(names.contains(&b.on), "{letter}: {} {:08x} is on {:08x}", b.name, b.hash, b.on);
                            tops += 1;
                        }
                    }
                }
            }
        }
        eprintln!("{skeletons} parts with bones of their own: {tops} top bones on a bone of the {} skeletons of peds, {under} bones under them", bodies.len());
    }

    /// A drawable writes a material for each shader a primitive uses (named by the shader's place), and
    /// each primitive names its own; the shaders of the group that no primitive uses get none.
    #[test]
    fn only_the_materials_a_primitive_uses_are_written() {
        let tri = |shader| Geometry { positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], uvs: None, more_uvs: Vec::new(), normals: Vec::new(), indices: vec![0, 1, 2], shader, joints: Vec::new(), weights: Vec::new() };
        let d = Drawable { geometries: vec![tri(2), tri(0)], diffuse: vec![None, Some(NO_TEXTURE), None], bump: Vec::new(), bones: Vec::new(), name: "d".into() };
        let glb = glb("t", &[d], &mut |_| None).unwrap();
        let n = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&glb[20..20 + n]).unwrap();
        let names: Vec<&str> = doc["materials"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["drawable0_shader0", "drawable0_shader2"]);
        let used: Vec<&Value> = doc["meshes"][0]["primitives"].as_array().unwrap().iter().map(|p| &p["material"]).collect();
        assert_eq!(used, [&json!(1), &json!(0)]);
    }

    /// Every primitive says which geometry of which drawable it is (the extras `modeledit` reads), and a second
    /// geometry on one shader gets a material of its own, named for it, so Blender keeps the meshes apart.
    #[test]
    fn primitives_name_their_geometry_and_share_no_material() {
        let tri = |shader| Geometry { positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], uvs: None, more_uvs: Vec::new(), normals: Vec::new(), indices: vec![0, 1, 2], shader, joints: Vec::new(), weights: Vec::new() };
        let d = Drawable { geometries: vec![tri(1), tri(1), tri(0), tri(1)], diffuse: vec![None, None], bump: Vec::new(), bones: Vec::new(), name: "d".into() };
        assert_eq!((0..4).map(|g| material_name(&d, 7, g).unwrap()).collect::<Vec<_>>(), ["drawable7_shader1", "drawable7_shader1_1", "drawable7_shader0", "drawable7_shader1_3"]);
        assert_eq!(material_name(&Drawable { diffuse: Vec::new(), ..d }, 0, 0), None);
        let d = Drawable { geometries: vec![tri(1), tri(1), tri(0), tri(1)], diffuse: vec![None, None], bump: Vec::new(), bones: Vec::new(), name: "d".into() };
        let glb = glb("t", &[d], &mut |_| None).unwrap();
        let n = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&glb[20..20 + n]).unwrap();
        let prims = doc["meshes"][0]["primitives"].as_array().unwrap();
        assert_eq!(prims.iter().map(|p| (p["extras"]["vicerpf"]["drawable"].as_u64().unwrap(), p["extras"]["vicerpf"]["geometry"].as_u64().unwrap())).collect::<Vec<_>>(), [(0, 0), (0, 1), (0, 2), (0, 3)]);
        let names: Vec<&str> = prims.iter().map(|p| doc["materials"][p["material"].as_u64().unwrap() as usize]["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["drawable0_shader1", "drawable0_shader1_1", "drawable0_shader0", "drawable0_shader1_3"]);
    }

    /// The hair stand-in of the ped archives (a cube half a metre wide) is told from a real part by its
    /// numbers: 24 vertices, 12 triangles, every coordinate 0.25 either way.
    #[test]
    fn a_stand_in_box_is_told_by_its_numbers() {
        let cube = |h: f32| Drawable {
            geometries: vec![Geometry {
                positions: (0..24).map(|i| [if i & 1 == 0 { -h } else { h }, if i & 2 == 0 { -h } else { h }, if i & 4 == 0 { -h } else { h }]).collect(),
                uvs: None,
                more_uvs: Vec::new(),
                normals: Vec::new(),
                indices: (0..36).map(|i| i % 24).collect(),
                shader: 0,
                joints: Vec::new(),
                weights: Vec::new(),
            }],
            diffuse: vec![None],
            bump: Vec::new(),
            bones: Vec::new(),
            name: String::new(),
        };
        assert!(is_stand_in_box(&cube(0.25)));
        assert!(is_stand_in_box(&cube(0.250_000_03)));
        assert!(!is_stand_in_box(&cube(0.2)));
        let mut few = cube(0.25);
        few.geometries[0].positions.truncate(8);
        assert!(!is_stand_in_box(&few));
        let mut fewer = cube(0.25);
        fewer.geometries[0].indices.truncate(3);
        assert!(!is_stand_in_box(&fewer));
    }

    /// A part's albedo is its set's `_c0_000_ab`, the set being the name without its last word (two
    /// with a number), and only when the part names another texture of that set.
    #[test]
    fn a_part_names_its_albedo_by_its_set() {
        use vicerpf_core::hash::name64;
        let with = |t: &str| [vec![0u8; 8], name64(t).to_le_bytes().to_vec()].concat();
        let ab = name64("shirt_mr1_000_regular_c0_000_ab");
        assert_eq!(part_albedo("a.rpf/shirt_mr1_000_regular_full+hi.zdd", &with("shirt_mr1_000_regular_c0_000_muv_id")), Some(ab));
        assert_eq!(part_albedo("shirt_mr1_000_regular_cull_00+lo.zdd", &with("shirt_mr1_000_regular_c0_000_nm")), Some(ab));
        assert_eq!(part_albedo("shirt_mr1_000_regular_full.zdd", &with("shirt_mr1_000_regular_c0_000_muv_nm")), Some(ab));
        // the part names no texture of the set, or names it off the 8-byte grid
        assert_eq!(part_albedo("shirt_mr1_000_regular_full.zdd", &with("shirt_mr1_001_regular_c0_000_nm")), None);
        assert_eq!(part_albedo("shirt_mr1_000_regular_full.zdd", &with("shirt_mr1_000_regular_c0_000_nm")[1..]), None);
        assert_eq!(part_albedo("full.zdd", &with("_c0_000_nm")), None);
    }

    /// A kit gives a part the base colour of its entry whose normal map the part names, else of its
    /// first entry; entries of other parts and with a zero texture are passed over.
    #[test]
    fn a_kit_gives_a_part_its_base_colour() {
        use vicerpf_core::hash::name64;
        let (hand, foot) = (name64("hand_mr1_000_nude_cull"), name64("foot"));
        let mut kits = vec![0u64, 7];
        for e in [[foot, 1, 2], [hand, 0, 3], [hand, 10, 11], [hand, 20, 21]] {
            kits.extend(e);
            kits.extend([0, 0]); // +0x18 and the map
        }
        let kits: Vec<u8> = kits.iter().flat_map(|w| w.to_le_bytes()).collect();
        let part = |normal: u64| [5u64, normal].iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        assert_eq!(kit_albedo(&kits, "x.rpf/hand_mr1_000_nude_cull+hi.zdd", &part(21)), Some(20));
        assert_eq!(kit_albedo(&kits, "hand_mr1_000_nude_cull.zdd", &part(99)), Some(10));
        assert_eq!(kit_albedo(&kits, "hand_mr1_000_nude_cull.zdd", &part(3)), Some(10)); // its albedo is 0
        assert_eq!(kit_albedo(&kits, "head.zdd", &part(2)), None);
        let unnamed = format!("{:016x}.zdd", vicerpf_core::hash::name64("hand_mr1_000_nude_cull"));
        assert_eq!(kit_albedo(&kits, &unnamed, &part(21)), Some(20));
    }

    /// A drawable built by hand (one model, one geometry, one meshlet of one triangle, positions
    /// packed with the 16-bit field as z) reads back, and its glTF is well formed.
    #[test]
    fn a_drawable_reads_back_and_makes_gltf() {
        const VIRT: usize = 0x380;
        let v = |o: u64| (0x5000_0000 + o).to_le_bytes();
        let p = |o: u64| (0x6000_0000 + o).to_le_bytes();
        let mut d = vec![0u8; VIRT + 0x130];
        put(&mut d, 0x50, &v(0x100)); // drawable: model list
        put(&mut d, 0x100, &v(0x110));
        put(&mut d, 0x108, &1u16.to_le_bytes());
        put(&mut d, 0x110, &v(0x120)); // the model: geometry pointers, their count (+0x10 and +0x36)
        put(&mut d, 0x128, &v(0x158));
        put(&mut d, 0x130, &1u16.to_le_bytes());
        put(&mut d, 0x156, &1u16.to_le_bytes());
        put(&mut d, 0x158, &v(0x160)); // the geometry
        put(&mut d, 0x168, &v(0x1C0));
        put(&mut d, 0x1A0, &v(0x210));
        put(&mut d, 0x1D8, &p(0)); // vertex buffer: data, declaration
        put(&mut d, 0x200, &v(0x240));
        put(&mut d, 0x210, &v(0x220)); // meshlets: their buffer
        put(&mut d, 0x228, &10u32.to_le_bytes());
        put(&mut d, 0x22C, &4u16.to_le_bytes());
        put(&mut d, 0x238, &p(0x100));
        put(&mut d, 0x240, &0x80u32.to_le_bytes()); // declaration: positions, normals, UV set 0
        put(&mut d, 0x240 + 4 * 4, &0xA8u32.to_le_bytes());
        put(&mut d, 0x240 + 4 * 28, &0x98u32.to_le_bytes());
        (d[0x240 + 0xD0], d[0x240 + 0x104]) = (8, 0x10);
        (d[0x240 + 0xD0 + 4], d[0x240 + 0x104 + 4]) = (4, 0x29);
        (d[0x240 + 0xD0 + 28], d[0x240 + 0x104 + 28]) = (4, 0x26);
        let vd = VIRT;
        for (k, f) in [1.0f32, 2.0, 3.0].iter().enumerate() {
            put(&mut d, vd + 0x60 + 4 * k, &f.to_le_bytes());
        }
        put(&mut d, vd + 0x6C, &2u32.to_le_bytes());
        for (k, f) in [0.5f32, 0.25, 2.0].iter().enumerate() {
            put(&mut d, vd + 0x70 + 4 * k, &f.to_le_bytes());
        }
        let fields = [[2u64, 0x1234, 7], [4, 8, 1], [0xFF_FFFF, 0xFF_FFFF, 0xFFFF]];
        for (i, f) in fields.iter().enumerate() {
            let q = f[0] << 8 | (f[1] >> 8) << 32 | (f[1] & 0xFF) | f[2] << 48;
            put(&mut d, vd + 0x80 + 8 * i, &q.to_le_bytes());
            put(&mut d, vd + 0x98 + 4 * i, &(4096i16 * i as i16).to_le_bytes());
            put(&mut d, vd + 0x9A + 4 * i, &(-8192i16).to_le_bytes());
        }
        // octahedral normals of 10 bits: (1, 1) is the corner that is straight down; (1, 0) and (0, 0) are 0.001 off the axes
        for (i, w) in [1023u32 | 1023 << 10 | 1 << 31, 1023 | 512 << 10 | 3 << 30, 511 | 512 << 10 | 1023 << 20 | 1 << 31].iter().enumerate() {
            put(&mut d, vd + 0xA8 + 4 * i, &w.to_le_bytes());
        }
        let md = VIRT + 0x100;
        put(&mut d, md, &1u16.to_le_bytes());
        put(&mut d, md + 4, &1u32.to_le_bytes());
        put(&mut d, md + 8, &3u32.to_le_bytes());
        put(&mut d, md + 28, &(1u32 << 7 | 2 << 14).to_le_bytes());
        for i in 0..3u16 {
            put(&mut d, md + 32 + 2 * i as usize, &i.to_le_bytes());
        }

        let ds = drawables(&d, VIRT).unwrap();
        assert_eq!(ds.len(), 1);
        let g = &ds[0].geometries[0];
        assert_eq!(g.indices, [0, 1, 2]);
        assert_eq!(g.positions[0], [2.0, 0x1234 as f32 * 0.25 + 2.0, 17.0]);
        assert_eq!(g.positions[2], [0xFF_FFFF as f32 * 0.5 + 1.0, 0xFF_FFFF as f32 * 0.25 + 2.0, 65535.0 * 2.0 + 3.0]);
        assert_eq!(g.uvs.as_ref().unwrap()[1], [0.5, -1.0]);
        assert!(g.more_uvs.is_empty());
        assert!(!String::from_utf8_lossy(&glb("d", &ds, &mut |_| None).unwrap()).contains("TEXCOORD_1"));
        // a second set as floats, no third, and a fourth in the first one's bytes
        let mut four = d.clone();
        put(&mut four, 0x240 + 4 * 29, &0x80u32.to_le_bytes());
        put(&mut four, 0x240 + 4 * 31, &0x98u32.to_le_bytes());
        (four[0x240 + 0xD0 + 29], four[0x240 + 0x104 + 29]) = (8, 0x10);
        (four[0x240 + 0xD0 + 31], four[0x240 + 0x104 + 31]) = (4, 0x26);
        put(&mut four, vd + 0x80 + 8, &0.5f32.to_le_bytes());
        put(&mut four, vd + 0x80 + 12, &3.0f32.to_le_bytes());
        let more = drawables(&four, VIRT).unwrap();
        let h = &more[0].geometries[0];
        assert_eq!(h.uvs, g.uvs);
        assert_eq!(h.more_uvs.len(), 3);
        assert_eq!(h.more_uvs[0].as_ref().unwrap()[1], [0.5, 3.0]);
        assert!(h.more_uvs[1].is_none());
        assert_eq!(h.more_uvs[2], g.uvs);
        let text = String::from_utf8_lossy(&glb("d", &more, &mut |_| None).unwrap()).into_owned();
        assert!((0..4).all(|s| text.contains(&format!("TEXCOORD_{s}"))) && !text.contains("TEXCOORD_4"));
        // a set past the end of the file is left out, the rest stays
        put(&mut four, 0x240 + 4 * 31, &0xFFFF_0000u32.to_le_bytes());
        assert_eq!(drawables(&four, VIRT).unwrap()[0].geometries[0].more_uvs.len(), 1);
        let want = [[0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        for (n, w) in g.normals.iter().zip(want) {
            assert!(n.iter().zip(w).all(|(a, b)| (a - b).abs() < 0.01) && (n.iter().map(|a| a * a).sum::<f32>() - 1.0).abs() < 1e-5, "{n:?} is not {w:?}");
        }

        let glb = glb("t", &ds, &mut |_| None).unwrap();
        assert_eq!(&glb[..4], b"glTF");
        assert_eq!(u32::from_le_bytes(glb[8..12].try_into().unwrap()) as usize, glb.len());
        let n = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&glb[20..20 + n]).unwrap();
        assert_eq!(doc["accessors"][0]["count"], 3);
        assert_eq!(doc["accessors"][0]["min"][1], 5.0); // z up became y up
        let attrs = &doc["meshes"][0]["primitives"][0]["attributes"];
        assert_eq!(doc["accessors"][attrs["NORMAL"].as_u64().unwrap() as usize]["count"], 3);
        let nv = &doc["bufferViews"][doc["accessors"][attrs["NORMAL"].as_u64().unwrap() as usize]["bufferView"].as_u64().unwrap() as usize];
        let (bin, at) = (&glb[20 + n + 8..], nv["byteOffset"].as_u64().unwrap() as usize);
        let f = |k: usize| f32::from_le_bytes(bin[at + 4 * k..at + 4 * k + 4].try_into().unwrap());
        assert!(f(0).abs() < 0.01 && (f(1) + 1.0).abs() < 0.01 && f(2).abs() < 0.01); // down in the game's axes is -y in glTF's
    }

    /// Stream 4 in each of its forms, and none: unit vectors in every case.
    #[test]
    fn normals_read_in_each_form() {
        let read = |size: u8, ty: u8, words: &[u8], n: usize| {
            let mut d = vec![0u8; 0x138 + words.len()];
            put(&mut d, 16, &0x138u32.to_le_bytes());
            (d[0xD0 + 4], d[0x104 + 4]) = (size, ty);
            d[0x138..].copy_from_slice(words);
            normals(&R { d: &d, virt: 0x138 }, 0, 0, n)
        };
        let near = |a: &[f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01) && (a.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-5;
        let bytes = |w: &[u32]| w.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        // octahedral, 10 bits (bit 31 set): (0.5, 0.5) is above the diagonal, (0.75, 0.75) is folded (z = -0.5
        // unfolded), the corner (1, 1) is straight down
        let top = 1u32 << 31;
        let n = read(4, 0x29, &bytes(&[767 | 767 << 10 | top, 895 | 895 << 10 | top, !0]), 3).unwrap();
        assert!(near(&n[0], [0.707, 0.707, 0.0]), "{:?}", n[0]);
        assert!(near(&n[1], [0.409, 0.409, -0.816]), "{:?}", n[1]);
        assert!(near(&n[2], [0.0, 0.0, -1.0]));
        // 8 bits (bit 31 clear): the same map in the low 16 bits, whatever the bits above hold
        let n = read(4, 0x29, &bytes(&[191 | 191 << 8 | 0x7FFF << 16, 255 | 255 << 8]), 2).unwrap();
        assert!(near(&n[0], [0.707, 0.707, 0.0]) && near(&n[1], [0.0, 0.0, -1.0]), "{n:?}");
        // three 10-bit fields, and floats
        let n = read(4, 0x18, &bytes(&[1023 | 1023 << 20]), 1).unwrap();
        assert!(near(&n[0], [0.577, -0.577, 0.577]));
        let f = [0.0f32, 3.0, 4.0].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        assert!(near(&read(12, 6, &f, 1).unwrap()[0], [0.0, 0.6, 0.8]));
        // none, and a form that is not known
        assert!(read(0, 0, &[], 3).unwrap().is_empty());
        assert!(read(2, 0x39, &[0; 6], 3).is_err());
    }

    /// The normals `geometry` reads against the faces: two models of every archive (VICERPF_GAME_DIR,
    /// under 8 MB). Per form of stream 4 (size, format), the share of vertices whose normal points to
    /// the same side as the sum of the area-weighted normals of the faces around the vertex (the
    /// game's triangles run the way `cross(b - a, c - a)` takes them), and the share within 26 degrees
    /// of it (curved surfaces and cloth are meant to differ somewhat).
    #[test]
    #[ignore]
    fn normals_agree_with_the_faces() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let mut forms: std::collections::BTreeMap<(u8, u8), [usize; 3]> = Default::default();
        for a in ctx.archives(&dir).unwrap() {
            let entries: Vec<_> = a.entries.iter().filter(|e| e.ty.is_some_and(|t| [2, 3, 4].contains(&t)) && e.size < 8 << 20 && e.virt > 0).collect();
            for e in entries.iter().step_by((entries.len() / 2).max(1)).take(2) {
                let Ok(d) = a.read(&ctx.exe, e) else { continue };
                let r = R { d: &d, virt: e.virt as usize };
                let mut seen = std::collections::BTreeSet::new();
                for o in (0..r.virt.saturating_sub(0x60)).step_by(16) {
                    for m in r.v(o + 0x50).and_then(|l| r.models(l)).unwrap_or_default() {
                        for i in 0..r.u16(m + 0x36).unwrap() as usize {
                            let g = r.v(r.v(m + 8).unwrap() + 8 * i).unwrap();
                            let decl = r.v(r.v(g + 8).unwrap() + 0x40).unwrap();
                            let Ok(geo) = geometry(&r, g, 0) else { continue };
                            if !seen.insert(g) || geo.normals.len() != geo.positions.len() || geo.normals.is_empty() {
                                continue;
                            }
                            let mut sum = vec![[0f64; 3]; geo.positions.len()];
                            for t in geo.indices.chunks_exact(3) {
                                let p = |k: usize| geo.positions[t[k] as usize].map(f64::from);
                                let (a, b, c) = (p(0), p(1), p(2));
                                let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                                let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                                for &i in t {
                                    (0..3).for_each(|k| sum[i as usize][k] += n[k]);
                                }
                            }
                            let f = forms.entry((d[decl + 0xD0 + 4], d[decl + 0x104 + 4])).or_default();
                            for (n, s) in geo.normals.iter().zip(&sum) {
                                let l = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
                                if l > 0.0 {
                                    let dot = (0..3).map(|k| f64::from(n[k]) * s[k]).sum::<f64>() / l;
                                    (f[0], f[1], f[2]) = (f[0] + 1, f[1] + (dot > 0.0) as usize, f[2] + (dot > 0.9) as usize);
                                }
                            }
                        }
                    }
                }
            }
        }
        for ((size, ty), [n, same, near]) in &forms {
            println!("stream 4, {size} bytes, format 0x{ty:02x}: {n} vertices, same side {:.1}%, within 26 degrees {:.1}%", 100.0 * *same as f64 / *n as f64, 100.0 * *near as f64 / *n as f64);
            assert!(*n < 1000 || *same as f64 / *n as f64 > 0.95, "form {size}/0x{ty:x} does not follow the faces");
        }
        assert!(!forms.is_empty());
    }

    /// A normal map's green is turned over. A two-channel one gets its z: flat (128, 128) becomes blue 255, an x of 0.71
    /// (218, 128) z 0.70, 217; a map that has its z (blue not 0) keeps it.
    #[test]
    fn a_normal_map_is_turned_to_gltf() {
        let enc = |px: &[u8]| {
            let mut out = Vec::new();
            {
                let mut e = png::Encoder::new(&mut out, 2, 1);
                e.set_color(png::ColorType::Rgba);
                e.write_header().unwrap().write_image_data(px).unwrap();
            }
            out
        };
        let made = |px: &[u8], turn| crate::texture::read_png(&for_gltf(&enc(px), turn).unwrap()).unwrap().px;
        assert_eq!(made(&[128, 128, 0, 255, 218, 128, 0, 255], true), [128, 127, 255, 255, 218, 127, 217, 255]);
        assert_eq!(made(&[128, 200, 250, 255, 128, 55, 0, 90], true), [128, 55, 250, 255, 128, 200, 0, 90]);
        // GTA V's: the z alone
        assert_eq!(made(&[128, 128, 0, 255, 218, 128, 0, 255], false), [128, 128, 255, 255, 218, 128, 217, 255]);
        assert_eq!(made(&[128, 200, 250, 255, 128, 55, 0, 90], false), [128, 200, 250, 255, 128, 55, 0, 90]);
    }

    /// The formats of the textures models name as their normal (BumpTex) and specular (SpecularTex) maps.
    #[test]
    #[ignore]
    fn map_formats() {
        let Ok(dir) = std::env::var("VICERPF_GAME_DIR") else { return };
        let mut stores = Stores::open(Path::new(&dir));
        let mut seen = std::collections::BTreeMap::<(&str, u32), usize>::new();
        let mut sample: Vec<(&str, u32, u64)> = Vec::new();
        let mut hashes = std::collections::HashSet::new();
        crate::tests::virtual_blocks(&[2, 3, 4], |_, _, d, virt| {
            for (h, params) in maps(d, virt).unwrap_or_default() {
                for p in params {
                    let kind = match p { 0x1E77_BF4C => "BumpTex", 0xC6F4_6E79 => "SpecularTex", _ => continue };
                    if !hashes.insert((kind, h)) {
                        continue;
                    }
                    let dxgi = stores.index.get(&stores.stored(h)).and_then(|i| stores.stores[i].textures.iter().find(|t| t.hash == stores.stored(h))).map_or(0, |t| t.dxgi);
                    let k = seen.entry((kind, dxgi)).or_default();
                    *k += 1;
                    if *k <= 4 && [71, 83, 98].contains(&dxgi) {
                        sample.push((kind, dxgi, h));
                    }
                }
            }
        });
        for (kind, dxgi, h) in sample {
            let Some(png) = stores.png(h) else { continue };
            let img = crate::texture::read_png(&png).unwrap();
            let n = (img.width * img.height) as f64;
            let mean: Vec<String> = (0..4).map(|c| format!("{:.0}", img.px.iter().skip(c).step_by(4).map(|&v| v as f64).sum::<f64>() / n)).collect();
            println!("{kind} DXGI {dxgi} {h:016x} {}x{} RGBA means {}", img.width, img.height, mean.join(" "));
        }
        for ((k, d), n) in &seen {
            println!("{k} DXGI {d}: {n}");
        }
    }

    /// Every model and `.zvert` of the package (VICERPF_GAME_DIR; virtual blocks only): a model's
    /// geometry count at +0x10 against the one the game's drawable constructor 0x14054BF10 takes at
    /// +0x36, in the four model lists of every drawable found by its shape (a model list at +0x50, as
    /// `drawables` finds them); and the bits above the low 12 of a buffer's u16 at +0x0C, which the
    /// game's buffer constructor 0x144EC59E0 masks off.
    #[test]
    #[ignore]
    fn the_games_counts_agree_with_the_ones_read() {
        let (mut models, mut counts, mut buffers, mut high) = (0, Vec::new(), 0, Vec::new());
        crate::tests::virtual_blocks(&[2, 3, 4, 18], |name, ty, d, virt| {
            let r = R { d, virt };
            let mut bufs = std::collections::BTreeSet::new();
            if ty == 18 {
                if let Some(a) = r.v(0x10) {
                    bufs.extend((0..r.u16(0x18).unwrap() as usize).filter_map(|i| r.v(a + 8 * i)));
                }
            }
            let mut seen = std::collections::BTreeSet::new();
            for o in (0..virt.saturating_sub(0x60)).step_by(16).filter(|o| ty != 18 && r.v(o + 0x50).and_then(|l| r.models(l)).is_some()) {
                for l in [0x50, 0x58, 0x60, 0x68] {
                    for m in r.v(o + l).and_then(|l| r.models(l)).unwrap_or_default().into_iter().filter(|&m| seen.insert(m)) {
                        let (n, game) = (r.u16(m + 0x10).unwrap(), r.u16(m + 0x36).unwrap());
                        models += 1;
                        if n != game {
                            counts.push(format!("{name}: model at 0x{m:x}: +0x10 {n}, +0x36 {game}"));
                        }
                        for i in 0..n.max(game) as usize {
                            let Some(g) = r.v(r.v(m + 8).unwrap() + 8 * i) else { continue };
                            bufs.extend(r.v(g + 8));
                            bufs.extend(r.v(g + 0x40).and_then(|x| r.v(x)));
                        }
                    }
                }
            }
            for b in bufs {
                buffers += 1;
                let u = r.u16(b + 0xC).unwrap();
                if u >> 12 != 0 {
                    high.push(format!("{name}: buffer at 0x{b:x}: u16 0x{u:04x}"));
                }
            }
        });
        println!("{models} models, {} with +0x10 != +0x36; {buffers} buffers, {} with bits above the low 12 set", counts.len(), high.len());
        for x in counts.iter().take(20).chain(high.iter().take(20)) {
            println!("  {x}");
        }
        assert!(models > 0 && counts.is_empty() && high.is_empty());
    }

    /// A duplicates table maps a hash the stores lack to the one they hold, and a hash they hold keeps
    /// its own; a table that is not one, or is cut short, is refused.
    #[test]
    fn a_duplicates_table_names_the_stored_hash() {
        let mut t = b"EDUP".to_vec();
        t.extend_from_slice(&2u32.to_le_bytes());
        for (dup, held) in [(5u64, 100u64), (7, 200)] {
            t.extend_from_slice(&dup.to_le_bytes());
            t.extend_from_slice(&held.to_le_bytes());
        }
        t.extend_from_slice(&[0xAA; 12]); // data after the pairs is not read
        let mut s = Stores { files: Vec::new(), index: HashMap::from([(100, 0), (7, 0)]), stores: HashMap::new(), png: HashMap::new(), alias: HashMap::new() };
        assert_eq!(s.stored(5), 5);
        s.duplicates(&t).unwrap();
        assert_eq!((s.stored(5), s.stored(100), s.stored(9)), (100, 100, 9));
        assert_eq!(s.stored(7), 7); // held under its own hash: the table is not asked
        assert!(s.duplicates(&t[..t.len() - 16 - 12]).is_err());
        assert!(s.duplicates(b"EDUQ\0\0\0\0").is_err());
    }
}
