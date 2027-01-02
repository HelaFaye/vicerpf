//! Vehicles: the paint colour, the glass and the wheels of a vehicle fragment, from the vehicle's own
//! metadata (docs/FORMAT.md, "A vehicle's colour and wheels").
//!
//! packs.rpf's `packs/base/data/vehicles/vehicle_metadata.rpf` has a folder a vehicle, and its
//! `vehicleinfo.zmt` is a PSO resource whose objects include the vehicle's recipes: each holds the
//! vehicle's joaat (member 0xFB1F80FF), the parts it is built of, and joaat("colour"), a u32 whose bytes
//! are red, green, blue and alpha. The first recipe's colour becomes the base colour factor of the
//! materials whose shader names no diffuse texture (the paint shaders). When it is 0xFFFF00FF
//! (magenta: the first recipe of 22 vehicles, every recipe of 16 of them), whose meaning was not
//! found, the vehicle is not painted.
//!
//! The first recipe's parts also name a rim and a tyre, models of
//! `levels.rpf/levels/americas/vehicles/vehicles_wheels.rpf` that are the same for every vehicle, and
//! size features; `wheel_size` and `wheels` say how the game sizes and places them and what of that
//! vicerpf does. The materials of the window glass shader are marked to blend (`glaze`).

use crate::model::{Bone, Drawable, Geometry};
use anyhow::{ensure, Context, Result};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use vicerpf_core::{exe::Exe, hash, names::Names, platform::Platform, rpf::Archive};

/// joaat("colour"): a recipe's colour.
const COLOUR: u32 = 0x5BDC_13E3;
/// The member of a recipe that holds the joaat of its vehicle's name.
const VEHICLE: u32 = 0xFB1F_80FF;
/// Magenta: the first recipe's colour of 22 vehicles, not painted (what it stands for was not found).
const UNSET: u32 = 0xFFFF_00FF;
/// The texture hash a shader names when it has no texture (docs/FORMAT.md, "Models").
const NO_TEXTURE: u64 = 0x5D7A_3A87_CC19_967D;
/// The name hash of the paint shader, which is the body panels' (its name is not known). Of the 324
/// `_hi` fragments of one-word names (the vehicles), 320 have it, and in them it is the untextured
/// shader with most vertices; it holds 34.8 of the 35.9 million vertices of untextured shaders. In a
/// picture of the phoenix with each shader's materials in a colour of its own, the body, the doors and
/// the bonnet are its. The other untextured shaders are 0x03B27476 (255 vehicles), 0x469EBE36 (120),
/// 0x4D2B05E7 (233: on the phoenix, the front lamp panels and a trim strip), 0xBD71BDBF (no parameter:
/// the wiper sweep) and six rarer ones: none is painted. Four of the 324 have untextured shaders of
/// those and none of this one (dzy80 has it, on textured materials only): there every untextured
/// shader is painted, as the lamps are not told apart. A number plate has the body's shader and the body's paint.
const PAINT: u32 = 0x4AA3_8282;
/// The name hash of the shader of window glass: the panes of six vehicles of five archives have it,
/// and its diffuse texture carries the glass's alpha.
const GLASS: u32 = 0xFA9C_C069;
/// Structures of the metadata, by the low 32 bits of their names (the executable's parser records
/// have the same): a part, a set of names, a size feature, an attachment, an element, the vehicle.
const PART: u32 = 0x0CAE_F606;
const SET: u32 = 0xF5E9_D7DF;
const SIZE: u32 = 0x9A17_2293;
const ATTACH: u32 = 0xCFFA_35BD;
const ELEMENT: u32 = 0x77F2_B89E;
const INFO: u32 = 0xE59A_A857;
/// Members: joaat("name"), ("slot"), ("elements"), ("FEATURES"), ("flags"); a recipe's parts, a set's
/// names, an element's model (a name64), an attachment's bone and turn (a structure of its own: the
/// bone's joaat, and 16 bytes on four floats), and the vehicle's rim radius front, rear and middle.
const NAME: u32 = 0xE6E1_7F14;
const SLOT: u32 = 0x37A6_F9EF;
const ELEMENTS: u32 = 0x7E5D_1612;
const FEATURES: u32 = 0x61E1_E572;
const FLAGS: u32 = 0x67D2_6872;
const MODS: u32 = 0xE89B_8540;
const ITEMS: u32 = 0xBF34_0AAB;
const MODEL: u32 = 0x8605_BF0E;
const ATTACH_AT: u32 = 0xA8F2_CFB7;
/// The structure of that member and its two members: the bone's joaat and the four floats.
const SPOT: u32 = 0x73F2_3C6B;
const SPOT_BONE: u32 = 0xCA4B_A271;
const SPOT_TURN: u32 = 0xAEC3_4EAC;
const TURNED: u32 = 0x5460_3423;
const RIM_FRONT: u32 = 0x9333_01BE;
const RIM_REAR: u32 = 0x7670_6238;
const RIM_MIDDLE: u32 = 0x3D6B_297A;
/// joaat("rims") and joaat("tyres"): the slots of a recipe's rim and tyre.
const RIMS: u32 = 0x5FBD_8E4D;
const TYRES: u32 = 0x85BE_39BE;
/// The executable's table of wheels (0x146C31470, 12 bytes a wheel): the joaat of the wheel's bone,
/// whether it is a front wheel (byte +8) and whether a middle one (byte +10).
const WHEEL_BONES: [(u32, bool, bool); 22] = [
    (0xC563_2281, true, false), (0x07F7_A965, true, false), (0x6512_E1D6, false, false), (0x638B_E088, false, false),
    (0x65A7_22CD, false, true), (0xAD5C_9421, false, true), (0x545B_8036, false, true), (0xA903_0B6E, false, true),
    (0xCA34_6BE2, false, true), (0xF73D_A7E2, false, true), (0x88B5_E8A1, true, false), (0xA958_D516, true, false),
    (0x8E1F_D1C6, false, false), (0xBB2C_A178, false, false), (0xB4E5_50F6, false, true), (0xEE7A_EA12, false, true),
    (0xDC01_9F9E, false, true), (0xFC09_D10A, false, true), (0xDEED_17E0, false, true), (0x9F17_0E47, false, true),
    (0x3A62_9B75, false, false), (0x931B_A397, false, false),
];
/// The name hashes of the two bones of a tyre model that carry its sidewalls (see `wheels`).
const SIDEWALL: [u32; 2] = [0xE11E_B2E5, 0xEB2B_8E36];

/// The vehicle a fragment entry is a model of: `picador` for `picador.zft`, `picador_mid.zft` and
/// `picador_hi.zft` (each of the 327 vehicles has these three).
fn vehicle_of<'a>(pf: &Platform, name: &'a str) -> Option<&'a str> {
    let stem = name.rsplit('/').next()?.strip_suffix(pf.ext("ft").as_str())?;
    Some(stem.strip_suffix("_hi").or_else(|| stem.strip_suffix("_mid")).unwrap_or(stem))
}

/// The colour, as its four bytes (red, green, blue, alpha), of the first recipe of the vehicle whose
/// name has the joaat `vehicle`, in a PSO resource; None when that colour is magenta. A recipe is an
/// object of a structure with a u32 (PSO type 21) member `COLOUR` and a name hash (type 74) member
/// `VEHICLE`; the objects of a structure lie in the regions of its kind, in the order of the root's
/// list (327 of 327 files).
pub fn colour(d: &[u8], vehicle: u32) -> Result<Option<[u8; 4]>> {
    ensure!(d.get(0x10..0x14) == Some(b"0DRP"), "not a PSO resource");
    let u16_ = |o: usize| -> Result<usize> { Ok(u16::from_le_bytes(d.get(o..o + 2).context("PSO: read past the end")?.try_into()?) as usize) };
    let u32_ = |o: usize| -> Result<u32> { Ok(u32::from_le_bytes(d.get(o..o + 4).context("PSO: read past the end")?.try_into()?)) };
    let ptr = |o: usize| -> Result<usize> {
        let p = u64::from_le_bytes(d.get(o..o + 8).context("PSO: read past the end")?.try_into()?);
        ensure!((0x5000_0000..0x5000_0000 + d.len() as u64).contains(&p), "PSO: pointer 0x{p:x} out of the resource");
        Ok((p - 0x5000_0000) as usize)
    };
    // structure schemas, 32 bytes each: { u64 name, 8 bytes, u64 members, u32 size, u16, u16 count };
    // members, 16 bytes each: { u32 name, u32 offset, u8 type, ... }
    let mut recipes = Vec::new();
    let schemas = ptr(0x28)?;
    for s in (0..u16_(0x48)?).map(|i| schemas + 32 * i) {
        let (members, size, n) = (ptr(s + 16)?, u32_(s + 24)? as usize, u16_(s + 30)?);
        let find = |name: u32, ty: u8| (0..n).map(|k| members + 16 * k).find(|&m| u32_(m).ok() == Some(name) && d.get(m + 8) == Some(&ty));
        if let (Some(c), Some(v), true) = (find(COLOUR, 21), find(VEHICLE, 74), size > 0) {
            recipes.push((u32_(s)?, size, u32_(c + 4)? as usize, u32_(v + 4)? as usize));
        }
    }
    // regions, 16 bytes each: { u32 kind (the low 32 bits of a structure's name), u32 bytes, u64 pointer }
    let regions = ptr(0x38)?;
    for r in (0..u16_(0x4C)?).map(|i| regions + 16 * i) {
        let (kind, bytes) = (u32_(r)?, u32_(r + 4)? as usize);
        for &(_, size, c, v) in recipes.iter().filter(|x| x.0 == kind) {
            let at = ptr(r + 8)?;
            for o in (0..bytes / size).map(|j| at + j * size) {
                if u32_(o + v)? == vehicle {
                    return Ok(Some(u32_(o + c)?).filter(|&c| c != UNSET).map(u32::to_le_bytes));
                }
            }
        }
    }
    Ok(None)
}

/// The glTF binary `glb` of `ds` with `rgba` as the base colour factor of every material of the paint
/// shader (`names`: the shader name hashes of each drawable, model::shader_names) that names no diffuse
/// texture; of a model without that shader, every material that names none; a shader no primitive uses
/// has no material. The four bytes are taken as linear values, which
/// is what glTF's factor is (the recipes' colours are dark: their brightest channel's median is 30 of
/// 255, against 102 and 123 in the palettes the same member `colour` holds, as linear values of such
/// colours would be; not checked against the executable).
pub fn paint(glb: &[u8], ds: &[Drawable], names: &[Vec<u32>], rgba: [u8; 4]) -> Result<Vec<u8>> {
    let factor = format!("\"baseColorFactor\":[{:?},{:?},{:?},{:?}],", rgba[0] as f64 / 255.0, rgba[1] as f64 / 255.0, rgba[2] as f64 / 255.0, rgba[3] as f64 / 255.0);
    // (drawable, shader, is the paint shader) of every shader that names no texture
    let untextured: Vec<(usize, usize, bool)> = ds.iter().enumerate().flat_map(|(di, d)| (0..d.diffuse.len()).filter(move |&si| d.diffuse[si] == Some(NO_TEXTURE)).map(move |si| (di, si, names.get(di).and_then(|n| n.get(si)) == Some(&PAINT)))).collect();
    // dzy80 has the paint shader on textured materials only: then the untextured ones are all there is
    let any = untextured.iter().any(|u| u.2);
    edit(glb, |js| {
        for &(di, si, _) in untextured.iter().filter(|u| u.2 || !any) {
            // model::glb names a material after its drawable and shader (and the geometry, for a copy)
            for at in materials(js, di, si).into_iter().rev() {
                if let Some(at) = js[at..].find("\"pbrMetallicRoughness\":{").map(|k| at + k + 24) {
                    js.insert_str(at, &factor);
                }
            }
        }
        Ok(())
    })
}

/// The glTF binary `glb` with `"alphaMode":"BLEND"` on every material of a glass shader, so that the
/// alpha of its texture shows: `names` are the shader name hashes of each drawable (model::shader_names).
/// A pane's texture is dark with an alpha of about a half where the glass is clear and 255 at its edge.
pub fn glaze(glb: &[u8], names: &[Vec<u32>]) -> Result<Vec<u8>> {
    edit(glb, |js| {
        for (di, d) in names.iter().enumerate() {
            for si in (0..d.len()).filter(|&si| d[si] == GLASS) {
                // a drawable without geometry of its own has no materials: nothing to mark
                for at in materials(js, di, si).into_iter().rev() {
                    js.insert_str(at, "\"alphaMode\":\"BLEND\",");
                }
            }
        }
        Ok(())
    })
}

/// Where the materials of the shader `si` of the drawable `di` start in the glTF's JSON text: the one `model::glb` names
/// `drawable{di}_shader{si}` and the copies it makes for other geometries of that shader (`..._shader{si}_{geometry}`).
fn materials(js: &str, di: usize, si: usize) -> Vec<usize> {
    let name = format!("\"name\":\"drawable{di}_shader{si}");
    js.match_indices(&name)
        .filter(|(at, _)| {
            let rest = &js[at + name.len()..];
            rest.starts_with('"') || rest.strip_prefix('_').and_then(|r| r.split_once('"')).is_some_and(|(g, _)| !g.is_empty() && g.bytes().all(|c| c.is_ascii_digit()))
        })
        .map(|(at, _)| at)
        .collect()
}

/// The JSON chunk of the glTF binary `glb` changed by `f`, and the rest as it is. The change goes into
/// the text: parsing it and writing it again would move other numbers by their last digit
/// (serde_json's parser does not round every float exactly).
fn edit(glb: &[u8], f: impl FnOnce(&mut String) -> Result<()>) -> Result<Vec<u8>> {
    ensure!(glb.len() >= 20 && glb.starts_with(b"glTF"), "not glTF binary");
    let n = u32::from_le_bytes(glb[12..16].try_into()?) as usize;
    let mut js = std::str::from_utf8(glb.get(20..20 + n).context("glTF: JSON chunk cut short")?)?.trim_end().to_string();
    f(&mut js)?;
    let mut js = js.into_bytes();
    while js.len() % 4 != 0 {
        js.push(b' ');
    }
    let bin = &glb[20 + n..];
    let total = 20 + js.len() + bin.len();
    ensure!(total <= u32::MAX as usize, "the model is over 4 GiB");
    Ok([b"glTF", &2u32.to_le_bytes()[..], &(total as u32).to_le_bytes(), &(js.len() as u32).to_le_bytes(), b"JSON", &js, bin].concat())
}

/// A PSO resource of the vehicle metadata: its structures' sizes and member offsets, its regions, and
/// its parts, sets, features and elements by the joaat in their member `name`.
pub struct Pso {
    d: Vec<u8>,
    structs: HashMap<u32, (usize, HashMap<u32, usize>)>,
    regions: Vec<(u32, usize, usize)>,
    named: HashMap<u32, (u32, usize)>,
}

impl Pso {
    pub fn parse(d: Vec<u8>) -> Result<Pso> {
        ensure!(d.get(0x10..0x14) == Some(b"0DRP"), "not a PSO resource");
        let mut p = Pso { d, structs: HashMap::new(), regions: Vec::new(), named: HashMap::new() };
        // structure schemas, 32 bytes each: { u64 name, 8 bytes, u64 members, u32 size, u16, u16 count };
        // members, 16 bytes each: { u32 name, u32 offset, ... }
        let schemas = p.ptr(0x28)?;
        for s in (0..p.u16(0x48)?).map(|i| schemas + 32 * i) {
            let (members, n) = (p.ptr(s + 16)?, p.u16(s + 30)?);
            let m = (0..n).map(|k| Ok((p.u32(members + 16 * k)?, p.u32(members + 16 * k + 4)? as usize))).collect::<Result<_>>()?;
            p.structs.insert(p.u32(s)?, (p.u32(s + 24)? as usize, m));
        }
        // regions, 16 bytes each: { u32 kind (a structure's name), u32 bytes, u64 pointer }
        let regions = p.ptr(0x38)?;
        for r in (0..p.u16(0x4C)?).map(|i| regions + 16 * i) {
            let bytes = p.u32(r + 4)? as usize;
            let at = if bytes > 0 { p.ptr(r + 8)? } else { 0 };
            ensure!(at + bytes <= p.d.len(), "PSO: region past the end");
            p.regions.push((p.u32(r)?, at, bytes));
        }
        for kind in [PART, SET, SIZE, ATTACH, ELEMENT] {
            let Some(&name) = p.structs.get(&kind).and_then(|s| s.1.get(&NAME)) else { continue };
            for o in p.objects(kind) {
                let h = p.u32(o + name)?;
                p.named.entry(h).or_insert((kind, o)); // the first of a name, as the first recipe is taken
            }
        }
        Ok(p)
    }
    fn u16(&self, o: usize) -> Result<usize> {
        Ok(u16::from_le_bytes(self.d.get(o..o + 2).context("PSO: read past the end")?.try_into()?) as usize)
    }
    fn u32(&self, o: usize) -> Result<u32> {
        Ok(u32::from_le_bytes(self.d.get(o..o + 4).context("PSO: read past the end")?.try_into()?))
    }
    fn f32(&self, o: usize) -> Result<f32> {
        Ok(f32::from_bits(self.u32(o)?))
    }
    fn u64(&self, o: usize) -> Result<u64> {
        Ok(u64::from_le_bytes(self.d.get(o..o + 8).context("PSO: read past the end")?.try_into()?))
    }
    fn ptr(&self, o: usize) -> Result<usize> {
        let p = self.u64(o)?;
        ensure!((0x5000_0000..0x5000_0000 + self.d.len() as u64).contains(&p), "PSO: pointer 0x{p:x} out of the resource");
        Ok((p - 0x5000_0000) as usize)
    }
    /// Where the objects of the structure `kind` start: one after the other in the regions of its kind.
    fn objects(&self, kind: u32) -> Vec<usize> {
        let size = self.structs.get(&kind).map_or(0, |s| s.0);
        self.regions.iter().filter(|r| r.0 == kind && size > 0).flat_map(|&(_, at, bytes)| (0..bytes / size).map(move |j| at + j * size)).collect()
    }
    /// Where the member `member` of the object at `o` is.
    fn at(&self, kind: u32, o: usize, member: u32) -> Result<usize> {
        let m = self.structs.get(&kind).and_then(|s| s.1.get(&member));
        Ok(o + *m.with_context(|| format!("PSO: structure {kind:08x} has no member {member:08x}"))?)
    }
    /// The joaats of an array member `{ u32 count, u32, u64 reference }`. A reference holds the
    /// region's number from 1 in its low 20 bits and the offset in it from bit 20.
    fn list(&self, kind: u32, o: usize, member: u32) -> Result<Vec<u32>> {
        let a = self.at(kind, o, member)?;
        let (n, r) = (self.u32(a)? as usize, self.u64(a + 8)?);
        if n == 0 {
            return Ok(Vec::new());
        }
        let region = self.regions.get(((r & 0xF_FFFF) as usize).wrapping_sub(1)).context("PSO: reference to no region")?;
        let (base, end) = (region.1 + (r >> 20) as usize, region.1 + region.2);
        ensure!(n <= 1 << 16 && base + 4 * n <= end, "PSO: array past its region");
        (0..n).map(|i| self.u32(base + 4 * i)).collect()
    }
}

/// A size feature (structure 0x9A172293): what the game's 0x1405F0BC0 reads of it. `rim` is the rim's
/// radius as a part of the tyre's (0.6 to 0.86), `wheel` a tyre radius and `width` a tyre width in
/// metres; with `add` the value is added to what is there, else it replaces it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub target: u32,
    pub axle: u32,
    pub base: f32,
    pub rim: f32,
    pub wheel: f32,
    pub width: f32,
    pub add: bool,
}

/// A wheel's sizes, in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wheel {
    pub rim: f32,
    pub tyre: f32,
    pub width: f32,
    pub rim_width: f32,
}

/// The sizes of the wheel at a wheel bone, as the game works them out. 0x145330DD0 starts from the
/// vehicle's rim radius `base_rim` (its metadata's value for the axle) and the radius and half width
/// of the wheel's bound in the fragment; 0x145331270 takes each size feature of the vehicle that is
/// for this axle (0 the front, 1 the middle ones, 2 the rear, 3 all) through 0x1405F0BC0 and then
/// turns the rim's part of the tyre into a radius; 0x1405EF6F0 keeps the rim under 0.99 of the tyre
/// and both between limits. None when a feature is for one wheel alone (`target`: which wheel it
/// names was not followed; no first recipe has one) or the rim's radius is not known. `features` are
/// taken in the order given: see `recipe` for that order.
pub fn wheel_size(base_rim: f32, radius: f32, half_width: f32, features: &[Size], front: bool, middle: bool) -> Option<Wheel> {
    let (mut rim, mut part, mut more, mut tyre, mut width) = (base_rim, 0.0f32, 0.0f32, radius, 2.0 * half_width);
    let mut rim_width = width;
    for f in features {
        if f.target != 0 {
            return None;
        }
        if !(f.axle == 3 || (f.axle == 0 && front) || (f.axle == 1 && middle) || (f.axle == 2 && !front && !middle)) {
            continue;
        }
        let (r, t) = if f.add { (rim + f.base, tyre + f.wheel) } else { (f.base, f.wheel) };
        if r != 0.0 {
            rim = r;
        }
        if t != 0.0 {
            tyre = t;
        }
        if f.add {
            more += f.rim;
        } else if f.rim > 0.0 {
            part = f.rim;
        }
        let w = if f.add { width + f.width } else { f.width };
        if w != 0.0 {
            rim_width = if width > 0.0 { w * rim_width / width } else { 0.0 };
            width = w;
        }
    }
    if part > 0.0 {
        rim = part * tyre;
    }
    if more != 0.0 {
        rim = (more * tyre + rim).max(0.0);
    }
    if !(rim > 0.0 && tyre > 0.0 && width > 0.0) {
        return None;
    }
    // 0x1405EF6F0: the rim under 0.99 of the tyre (0x14615ADA8), then the tyre between 0.05 and 5 and the
    // rim between 0.04 and 4.99 (0x14615D720, 0x14615D730)
    Some(Wheel { rim: rim.min(0.99 * tyre).clamp(0.04, 4.99), tyre: tyre.clamp(0.05, 5.0), width, rim_width })
}

/// The radius and half width of the bound of the wheel at the bone whose name has the joaat `bone`,
/// in a decoded fragment, the way 0x145330DD0 finds it: the group of that bone (0x70 bytes each from
/// the pointer at +0x20 of the root, their count at +0x34, the bone's joaat at +0x08) names a child at
/// +0x1A (0x50 bytes each from +0x28), the child a bound at +0x4A, a place in the pointers at +0x70 of
/// the bounds object ([[root + 0x10] + 0x20]); the bound has its half width at +0x20 and its radius at
/// +0x28.
/// None when there is none: the game then takes fixed sizes (0x145331216: tyre max(rim, 0.05), rim
/// max(tyre - 0.1, 0.04), width 0.25), and vicerpf writes no wheel.
pub fn wheel_bound(d: &[u8], virt: usize, bone: u32) -> Option<(f32, f32)> {
    let u16_ = |o: usize| Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?) as usize);
    let u32_ = |o: usize| Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?));
    let v = |o: usize| {
        let p = u64::from_le_bytes(d.get(o..o + 8)?.try_into().ok()?);
        (0x5000_0000..0x5000_0000 + virt.min(d.len()) as u64).contains(&p).then(|| (p - 0x5000_0000) as usize)
    };
    let (groups, children, bounds) = (v(0x20)?, v(0x28)?, v(v(v(0x10)? + 0x20)? + 0x70)?);
    let group = (0..u16_(0x34)?).map(|g| groups + 0x70 * g).find(|&g| u32_(g + 8) == Some(bone))?;
    let bound = v(bounds + 8 * u16_(children + 0x50 * u16_(group + 0x1A)? + 0x4A)?)?;
    let (half, radius) = (f32::from_bits(u32_(bound + 0x20)?), f32::from_bits(u32_(bound + 0x28)?));
    // the limit of 10 m is vicerpf's, against bytes that are no bound, not the executable's
    (half > 0.0 && radius > 0.0 && half < 10.0 && radius < 10.0).then_some((radius, half))
}

/// How a rim or a tyre sits at a wheel bone: an attachment feature (structure 0xCFFA35BD) of the part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attach {
    pub bone: u32,
    /// An axis (x, y, z) and an angle about it, in the game's axes.
    pub turn: [f32; 4],
    /// Bit 0 of the feature's flags: set on every attachment of a rim to a left wheel (of a tyre, only
    /// to the left front one; a tyre's is not used).
    pub left: bool,
    /// The feature's member 0x54603423: set where a rim's right attachment turns it about the upright.
    pub turned: bool,
}

/// A rim or a tyre of a recipe: the part's name, the name64 of its model's entry (its first element's)
/// and where it attaches.
#[derive(Debug, PartialEq)]
pub struct Part {
    pub name: u32,
    pub model: u64,
    pub at: Vec<Attach>,
}

/// What a vehicle's first recipe says of its wheels.
#[derive(Debug, Default, PartialEq)]
pub struct Recipe {
    pub rim: Option<Part>,
    pub tyre: Option<Part>,
    pub sizes: Vec<Size>,
    /// The vehicle's rim radius, front and rear, and a third value for middle wheels.
    pub base: [f32; 3],
}

/// The wheels of the first recipe of the vehicle whose name has the joaat `vehicle`: its parts are
/// looked up by name in the vehicle's own file `local`, then in `common`. A recipe (a structure with
/// the members `VEHICLE` and `MODS`) lists parts (0x0CAEF606); a part has a slot, elements and
/// features; a feature is a set of more names (0xF5E9D7DF), a size feature, an attachment or another
/// kind, which is passed over. The part in the slot joaat("rims") is the rim, joaat("tyres") the tyre.
/// None when the vehicle has no recipe.
///
/// shortcut: the size features come in the order this walk meets them (the recipe's list, depth
/// first). The game takes them in the order of an array of its vehicle instance (+0x308, its count at
/// +0x304, walked in 0x145331270), and how that array is filled was not followed. The order decides
/// only where two features for the same wheel replace the same value: in 4 of the 307 first recipes,
/// each with two rim parts 0.01 or 0.02 apart. Follow the array's filling before trusting those.
pub fn recipe(local: &Pso, common: &Pso, vehicle: u32) -> Result<Option<Recipe>> {
    let Some((&kind, _)) = local.structs.iter().find(|(_, s)| s.1.contains_key(&VEHICLE) && s.1.contains_key(&MODS)) else { return Ok(None) };
    let mut first = None;
    for o in local.objects(kind) {
        if local.u32(local.at(kind, o, VEHICLE)?)? == vehicle {
            first = Some(o);
            break;
        }
    }
    let Some(o) = first else { return Ok(None) };
    let mut out = Recipe::default();
    if let Some(&info) = local.objects(INFO).first() {
        for (k, m) in [RIM_FRONT, RIM_REAR, RIM_MIDDLE].into_iter().enumerate() {
            out.base[k] = local.f32(local.at(INFO, info, m)?)?;
        }
    }
    let find = |h: u32| local.named.get(&h).map(|&(k, o)| (local, k, o)).or_else(|| common.named.get(&h).map(|&(k, o)| (common, k, o)));
    let mut todo: Vec<u32> = local.list(kind, o, MODS)?;
    todo.reverse();
    let mut seen = HashSet::new();
    while let Some(h) = todo.pop() {
        let Some((p, k, o)) = find(h).filter(|_| seen.insert(h)) else { continue };
        let more = match k {
            PART => {
                let slot = p.u32(p.at(PART, o, SLOT)?)?;
                let place = if slot == RIMS { Some(&mut out.rim) } else if slot == TYRES { Some(&mut out.tyre) } else { None };
                let features = p.list(PART, o, FEATURES)?;
                if let Some(place) = place.filter(|p| p.is_none()) {
                    let element = p.list(PART, o, ELEMENTS)?.first().and_then(|&e| find(e)).filter(|e| e.1 == ELEMENT);
                    if let Some((ep, _, eo)) = element {
                        let mut at = Vec::new();
                        for (ap, _, ao) in features.iter().filter_map(|&f| find(f)).filter(|f| f.1 == ATTACH) {
                            let a = ap.at(ATTACH, ao, ATTACH_AT)?;
                            let t = ap.at(SPOT, a, SPOT_TURN)?;
                            let turn = [ap.f32(t)?, ap.f32(t + 4)?, ap.f32(t + 8)?, ap.f32(t + 12)?];
                            let byte = |m: u32| -> Result<u8> { ap.d.get(ap.at(ATTACH, ao, m)?).copied().context("PSO: read past the end") };
                            at.push(Attach { bone: ap.u32(ap.at(SPOT, a, SPOT_BONE)?)?, turn, left: byte(FLAGS)? & 1 != 0, turned: byte(TURNED)? != 0 });
                        }
                        *place = Some(Part { name: h, model: ep.u64(ep.at(ELEMENT, eo, MODEL)?)?, at });
                    }
                }
                features
            }
            SET => p.list(SET, o, ITEMS)?,
            SIZE => {
                let f = |m: u32| -> Result<f32> { p.f32(p.at(SIZE, o, m)?) };
                out.sizes.push(Size { target: p.u32(p.at(SIZE, o, 0xBA43_4B0E)?)?, axle: p.u32(p.at(SIZE, o, 0xA12D_16C3)?)?, base: f(0xAF61_C6DA)?, rim: f(0x3D37_E0DF)?,
                    wheel: f(0x50A7_6E0E)?, width: f(0x96BE_ECA0)?, add: p.d.get(p.at(SIZE, o, 0x0341_FF8F)?).is_some_and(|&b| b != 0) });
                Vec::new()
            }
            _ => Vec::new(),
        };
        todo.extend(more.into_iter().rev());
    }
    Ok(Some(out))
}

/// `v` turned about the axis and by the angle of `turn`.
fn turned(v: [f32; 3], turn: [f32; 4]) -> [f32; 3] {
    let len = (turn[0] * turn[0] + turn[1] * turn[1] + turn[2] * turn[2]).sqrt();
    if len == 0.0 || turn[3] == 0.0 {
        return v;
    }
    let k = [turn[0] / len, turn[1] / len, turn[2] / len];
    let (s, c) = (turn[3].sin(), turn[3].cos());
    let dot = k[0] * v[0] + k[1] * v[1] + k[2] * v[2];
    let cross = [k[1] * v[2] - k[2] * v[1], k[2] * v[0] - k[0] * v[2], k[0] * v[1] - k[1] * v[0]];
    [0, 1, 2].map(|i| v[i] * c + cross[i] * s + k[i] * dot * (1.0 - c))
}

/// Half the height of a model's box: what the game takes as the model's radius (0x140AFED70).
fn model_radius(ds: &[Drawable]) -> f32 {
    let z = ds.iter().flat_map(|d| &d.geometries).flat_map(|g| &g.positions).map(|p| p[2]);
    let (lo, hi) = z.fold((f32::MAX, f32::MIN), |(lo, hi), z| (lo.min(z), hi.max(z)));
    if hi > lo { 0.5 * (hi - lo) } else { 0.0 }
}

/// The drawables of a rim or tyre model as they stand on a vehicle, without bones: every vertex
/// scaled by `scale` (the axle is x), mirrored across the wheel's plane when `mirror`, turned as the
/// attachment says and moved to the wheel bone, whose matrix from model space to its own is `bone`
/// (a mirrored model's triangles are wound the other way, so that they still face out). `bead` is the scale across
/// the axle of the vertices that follow the two sidewall bones of a tyre, by their weight.
fn placed(model: &[Drawable], scale: [f32; 3], bead: f32, mirror: bool, turn: [f32; 4], bone: &[f32; 16]) -> Vec<Drawable> {
    let mut out = Vec::new();
    for d in model {
        let side: Vec<bool> = d.bones.iter().map(|b| SIDEWALL.contains(&b.hash)).collect();
        let mut geometries = Vec::new();
        for g in &d.geometries {
            let (mut positions, mut normals) = (Vec::with_capacity(g.positions.len()), Vec::with_capacity(g.normals.len()));
            for (i, p) in g.positions.iter().enumerate() {
                // the part of the vertex's weight that is on the sidewall bones; a vertex without weights follows its first bone
                let mut f = 1.0;
                if bead != 1.0 && i < g.joints.len() {
                    let (j, w) = (&g.joints[i], g.weights.get(i).copied().unwrap_or([0; 8]));
                    let on = |k: usize| side.get(j[k] as usize).copied().unwrap_or(false);
                    let all: f32 = w.iter().map(|&w| w as f32).sum();
                    let part = if all > 0.0 { (0..8).filter(|&k| on(k)).map(|k| w[k] as f32).sum::<f32>() / all } else if on(0) { 1.0 } else { 0.0 };
                    f = 1.0 + part * (bead - 1.0);
                }
                let v = [p[0] * scale[0] * if mirror { -1.0 } else { 1.0 }, p[1] * f * scale[1], p[2] * f * scale[2]];
                let v = turned(v, turn);
                // out of the bone's space: the matrix's three columns are a rotation, the fourth its translation
                let t = [v[0] - bone[12], v[1] - bone[13], v[2] - bone[14]];
                positions.push([0, 1, 2].map(|k| bone[4 * k] * t[0] + bone[4 * k + 1] * t[1] + bone[4 * k + 2] * t[2]));
                // a normal takes the inverse of the vertex's scale (and its mirror), then the same turn and rotation
                if let Some(n) = g.normals.get(i) {
                    let m = turned([n[0] / (scale[0] * if mirror { -1.0 } else { 1.0 }), n[1] / (f * scale[1]), n[2] / (f * scale[2])], turn);
                    let m = [0, 1, 2].map(|k| bone[4 * k] * m[0] + bone[4 * k + 1] * m[1] + bone[4 * k + 2] * m[2]);
                    let len = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
                    normals.push(if len > 0.0 { m.map(|c| c / len) } else { m });
                }
            }
            let mut indices = g.indices.clone();
            if mirror {
                indices.chunks_exact_mut(3).for_each(|t| t.swap(1, 2)); // a mirror turns the faces inside out; this turns them back
            }
            geometries.push(Geometry { positions, uvs: g.uvs.clone(), more_uvs: g.more_uvs.clone(), normals, indices, shader: g.shader, joints: Vec::new(), weights: Vec::new() });
        }
        out.push(Drawable { geometries, diffuse: d.diffuse.clone(), bump: d.bump.clone(), bones: Vec::new(), name: d.name.clone() });
    }
    out
}

/// The rim and the tyre of every wheel of a vehicle, as drawables in the vehicle's space. `frag` is
/// the decoded fragment (for the wheels' bounds), `bones` its skeleton, `rim` and `tyre` the two
/// models. A wheel is written at a bone when the rim's and the tyre's part both attach there, the
/// executable's table of wheels has the bone and the fragment has a bound for it.
///
/// A rim is scaled as 0x140EEB470 does: twice the rim's width along the axle, the rim's radius over
/// the model's radius across it. A tyre as 0x140AFEF10 does, with the tyre's width and radius; and
/// 0x140AFF260 then scales two of the tyre's bones across the axle so that they follow the rim's
/// scale and not the tyre's. Which two it reads from an object vicerpf did not find; they are taken
/// to be the two sidewall bones (`SIDEWALL`), the pair whose vertices reach the tyre's inner edge, so
/// that this edge sits on the rim.
///
/// shortcut: an attachment's four floats are read as an axis and an angle (each of the 7,723 of the
/// rims and tyres is a unit axis with 0 or pi), and a rim is mirrored across the wheel's plane where
/// its attachment has flag bit 0 clear (the right wheels) and the member 0x54603423 clear. That is
/// from the data and a picture, not from the code: 502 of 562 rims are turned at the front right
/// wheel about the axle only, which leaves a rim's face inwards, and the game shows right rims facing
/// out; the 46 rims that are turned about the upright there are the ones with that member set; and
/// with this rule every rim faces the same way left and right. A tyre is never mirrored: in every
/// first recipe its attachments turn it about the upright at each right wheel and at no left one, so
/// all face alike, while its flag bit 0 is set at the left front wheel alone (the rims' rule would
/// turn the left rear tyre inside out). How the game builds the instance's matrix was not followed;
/// read it there before changing this.
pub fn wheels(frag: &[u8], virt: usize, bones: &[Bone], r: &Recipe, rim: &[Drawable], tyre: &[Drawable]) -> Vec<Drawable> {
    let (Some(rp), Some(tp)) = (&r.rim, &r.tyre) else { return Vec::new() };
    let (rim_radius, tyre_radius) = (model_radius(rim), model_radius(tyre));
    let mut out = Vec::new();
    for a in &rp.at {
        let Some(&(_, front, middle)) = WHEEL_BONES.iter().find(|w| w.0 == a.bone) else { continue };
        let (Some(b), Some(t)) = (bones.iter().find(|b| b.hash == a.bone), tp.at.iter().find(|t| t.bone == a.bone)) else { continue };
        let Some((radius, half)) = wheel_bound(frag, virt, a.bone) else { continue };
        let base = if middle && r.base[2] > 0.0 { r.base[2] } else if front { r.base[0] } else { r.base[1] };
        let Some(w) = wheel_size(base, radius, half, &r.sizes, front, middle) else { continue };
        if rim_radius <= 0.0 || tyre_radius <= 0.0 {
            continue;
        }
        let (k, tk) = (w.rim / rim_radius, w.tyre / tyre_radius);
        out.extend(placed(rim, [2.0 * w.rim_width, k, k], 1.0, !a.left && !a.turned, a.turn, &b.inverse_bind));
        out.extend(placed(tyre, [2.0 * w.width, tk, tk], k / tk, false, t.turn, &b.inverse_bind));
    }
    out
}

/// vehicle_metadata.rpf, opened once a process (None when the package has none).
static METADATA: Mutex<Option<Option<Archive>>> = Mutex::new(None);

fn open_metadata(exe: &Exe, game: &Path) -> Result<Option<Archive>> {
    let packs = Archive::open(exe, &game.join("packs.rpf"))?;
    let name = hash::name64("packs/base/data/vehicles/vehicle_metadata");
    packs.entries.iter().find(|e| e.name == name && packs.is_archive(e)).map(|e| packs.nested(exe, e, "vehicle_metadata.rpf")).transpose()
}

/// A decoded entry of vehicle_metadata.rpf by its path without the extension, when the package has it.
fn metadata(exe: &Exe, game: &Path, path: &str) -> Result<Option<Vec<u8>>> {
    let mut m = METADATA.lock().unwrap();
    if m.is_none() {
        *m = Some(open_metadata(exe, game).map_err(|err| eprintln!("vehicle metadata: {err:#}")).ok().flatten());
    }
    let Some(Some(a)) = m.as_ref() else { return Ok(None) };
    let name = hash::name64(path);
    a.entries.iter().find(|e| e.name == name).map(|e| a.read(exe, e)).transpose()
}

/// The archive's `common_vehicle.zmt` (16 MB: every part, feature and element the vehicles share, the
/// 375 files of `_common/` in one), read once a process.
static COMMON: Mutex<Option<Option<Arc<Pso>>>> = Mutex::new(None);
/// vehicles_wheels.rpf, opened once a process.
static WHEELS: Mutex<Option<Option<Arc<Archive>>>> = Mutex::new(None);

fn common(exe: &Exe, game: &Path) -> Option<Arc<Pso>> {
    let mut c = COMMON.lock().unwrap();
    c.get_or_insert_with(|| {
        let got = metadata(exe, game, "common_vehicle").and_then(|d| d.map(Pso::parse).transpose());
        got.map_err(|err| eprintln!("vehicle metadata: {err:#}")).ok().flatten().map(Arc::new)
    })
    .clone()
}

fn wheel_models(exe: &Exe, game: &Path) -> Option<Arc<Archive>> {
    let mut w = WHEELS.lock().unwrap();
    w.get_or_insert_with(|| {
        let open = || -> Result<Option<Archive>> {
            let levels = Archive::open(exe, &game.join("levels.rpf"))?;
            let name = hash::name64("levels/americas/vehicles/vehicles_wheels");
            levels.entries.iter().find(|e| e.name == name && levels.is_archive(e)).map(|e| levels.nested(exe, e, "vehicles_wheels.rpf")).transpose()
        };
        open().map_err(|err| eprintln!("vehicle wheels: {err:#}")).ok().flatten().map(Arc::new)
    })
    .clone()
}

/// For `convert`: the rims and tyres of the vehicle that the fragment entry `name` (its decoded bytes
/// `frag`, its drawables `ds`) is a model of, to be written into the same glTF; none when the
/// package's metadata names none for it. A part's element names the model of the lowest detail; the
/// `_hi` or `_mid` one is taken for such a fragment when the name list has the model's name to build
/// that entry's name from (the wheel models have these twins as the vehicles do).
pub fn wheels_of(exe: &Exe, game: &Path, name: &str, frag: &[u8], virt: usize, ds: &[Drawable], names: &Names) -> Vec<Drawable> {
    let Some(vehicle) = vehicle_of(exe.platform, name) else { return Vec::new() };
    let Some(bones) = ds.iter().map(|d| &d.bones).find(|b| b.iter().any(|b| WHEEL_BONES.iter().any(|w| w.0 == b.hash))) else { return Vec::new() };
    let got = (|| -> Result<Vec<Drawable>> {
        let Some(local) = metadata(exe, game, &format!("{vehicle}/vehicleinfo"))? else { return Ok(Vec::new()) };
        let (Some(common), Some(models)) = (common(exe, game), wheel_models(exe, game)) else { return Ok(Vec::new()) };
        let Some(r) = recipe(&Pso::parse(local)?, &common, hash::joaat(vehicle))? else { return Ok(Vec::new()) };
        let (Some(rim), Some(tyre)) = (&r.rim, &r.tyre) else { return Ok(Vec::new()) };
        let level = name.strip_suffix(exe.platform.ext("ft").as_str()).and_then(|s| ["_hi", "_mid"].into_iter().find(|x| s.ends_with(x)));
        let model = |p: &Part| -> Result<Vec<Drawable>> {
            let twin = level.and_then(|l| names.get(p.model).map(|n| hash::name64(&format!("{n}{l}"))));
            let e = twin.and_then(|t| models.entries.iter().find(|e| e.name == t)).or_else(|| models.entries.iter().find(|e| e.name == p.model));
            let e = e.with_context(|| format!("no wheel model {:016x}", p.model))?;
            crate::model::drawables(&models.read(exe, e)?, e.virt as usize)
        };
        Ok(wheels(frag, virt, bones, &r, &model(rim)?, &model(tyre)?))
    })();
    got.unwrap_or_else(|err| {
        eprintln!("{name}: wheels: {err:#}");
        Vec::new()
    })
}

/// For `convert`: the glTF binary of a fragment entry `name` (its decoded bytes `data`, its own
/// drawables `ds`) with its glass marked to blend and with the paint colour of its vehicle, when the
/// package's vehicle metadata has one; else `glb` as it is.
pub fn painted(exe: &Exe, game: &Path, name: &str, data: &[u8], virt: usize, ds: &[Drawable], mut glb: Vec<u8>) -> Vec<u8> {
    let Some(vehicle) = vehicle_of(exe.platform, name) else { return glb };
    let names = match crate::model::shader_names(data, virt) {
        Ok(names) => names,
        Err(err) => {
            eprintln!("{name}: shaders: {err:#}: painted without telling the paint shader");
            Vec::new()
        }
    };
    if names.iter().flatten().any(|&h| h == GLASS) {
        match glaze(&glb, &names) {
            Ok(g) => glb = g,
            Err(err) => eprintln!("{name}: glass: {err:#}"),
        }
    }
    if !ds.iter().any(|d| d.diffuse.contains(&Some(NO_TEXTURE))) {
        return glb;
    }
    let got = metadata(exe, game, &format!("{vehicle}/vehicleinfo")).and_then(|d| d.map_or(Ok(None), |d| colour(&d, hash::joaat(vehicle))));
    match got.and_then(|c| c.map(|c| paint(&glb, ds, &names, c)).transpose()) {
        Ok(Some(painted)) => painted,
        Ok(None) => glb,
        Err(err) => {
            eprintln!("{name}: vehicle colour: {err:#}");
            glb
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use vicerpf_core::platform::XBOX_SERIES;

    fn put(d: &mut [u8], o: usize, b: &[u8]) {
        d[o..o + b.len()].copy_from_slice(b);
    }

    /// A PSO resource built by hand: a recipe structure (size 0x10: vehicle at +4, colour at +8) and
    /// a structure without a colour; two regions of recipes. The vehicle's first recipe gives the
    /// colour, none when it is magenta (not the next recipe's); another vehicle's recipe and the other
    /// structure's objects are not read; a vehicle without a recipe has none.
    #[test]
    fn a_recipe_gives_the_vehicle_colour() {
        let v = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        let mut d = vec![0u8; 0x200];
        put(&mut d, 0x10, b"0DRP");
        put(&mut d, 0x28, &v(0x60)); // schemas
        put(&mut d, 0x48, &2u16.to_le_bytes());
        put(&mut d, 0x38, &v(0xA0)); // regions
        put(&mut d, 0x4C, &3u16.to_le_bytes());
        put(&mut d, 0x60, &0x1111_2222_AAAA_0001u64.to_le_bytes()); // the recipe structure
        put(&mut d, 0x70, &v(0xE0));
        put(&mut d, 0x78, &0x10u32.to_le_bytes());
        put(&mut d, 0x7E, &2u16.to_le_bytes());
        put(&mut d, 0x80, &0x3333_4444_BBBB_0002u64.to_le_bytes()); // another, with a colour of another type
        put(&mut d, 0x90, &v(0x100));
        put(&mut d, 0x98, &0x10u32.to_le_bytes());
        put(&mut d, 0x9E, &2u16.to_le_bytes());
        for (m, name, off, ty) in [(0xE0, VEHICLE, 4u32, 74u8), (0xF0, COLOUR, 8, 21), (0x100, VEHICLE, 4, 74), (0x110, COLOUR, 8, 74)] {
            put(&mut d, m, &name.to_le_bytes());
            put(&mut d, m + 4, &off.to_le_bytes());
            d[m + 8] = ty;
        }
        let car = hash::joaat("car");
        for (r, kind, at, objects) in [(0xA0, 0xBBBB_0002u32, 0x120, vec![(car, 0xFF00_00FF)]), (0xB0, 0xAAAA_0001, 0x140, vec![(7, 0xFF11_2233), (car, 0xFF44_5566), (car, UNSET)]), (0xC0, 0xAAAA_0001, 0x180, vec![(car, 0xFF77_8899), (9, UNSET), (9, 0xFF00_00AA)])] {
            put(&mut d, r, &kind.to_le_bytes());
            put(&mut d, r + 4, &(0x10 * objects.len() as u32).to_le_bytes());
            put(&mut d, r + 8, &v(at));
            for (i, (veh, col)) in objects.iter().enumerate() {
                put(&mut d, at + 0x10 * i + 4, &veh.to_le_bytes());
                put(&mut d, at + 0x10 * i + 8, &col.to_le_bytes());
            }
        }
        assert_eq!(colour(&d, car).unwrap(), Some([0x66, 0x55, 0x44, 0xFF]));
        assert_eq!(colour(&d, 7).unwrap(), Some([0x33, 0x22, 0x11, 0xFF]));
        assert_eq!(colour(&d, 8).unwrap(), None);
        assert_eq!(colour(&d, 9).unwrap(), None); // a magenta first recipe: not painted
        put(&mut d, 0x38, &v(0x1000)); // a pointer out of the resource
        assert!(colour(&d, car).is_err());
        assert!(colour(&d[..0x10], car).is_err());
    }

    /// The paint goes on the materials whose shader names no texture, and the glTF binary stays whole.
    #[test]
    fn paint_colours_the_paint_shaders_without_a_texture() {
        let geometry = |shader| crate::model::Geometry { positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], uvs: None, more_uvs: Vec::new(), normals: Vec::new(), indices: vec![0, 1, 2], shader, joints: Vec::new(), weights: Vec::new() };
        let ds = [Drawable { geometries: vec![geometry(0), geometry(1), geometry(2), geometry(3)], diffuse: vec![Some(NO_TEXTURE), Some(5), None, Some(NO_TEXTURE), Some(NO_TEXTURE)], bump: Vec::new(), bones: Vec::new(), name: String::new() }];
        // shader 3 names no texture either but is not the paint shader (a lamp's); shader 4 is the paint shader's and no primitive uses it
        let names = [vec![PAINT, PAINT, PAINT, 0x4D2B_05E7, PAINT]];
        let glb = crate::model::glb("car", &ds, &mut |_| None).unwrap();
        let out = paint(&glb, &ds, &names, [51, 102, 0, 255]).unwrap();
        assert_eq!(u32::from_le_bytes(out[8..12].try_into().unwrap()) as usize, out.len());
        let n = u32::from_le_bytes(out[12..16].try_into().unwrap()) as usize;
        assert_eq!(n % 4, 0);
        let doc: Value = serde_json::from_slice(&out[20..20 + n]).unwrap();
        let factors: Vec<&Value> = doc["materials"].as_array().unwrap().iter().map(|m| &m["pbrMetallicRoughness"]["baseColorFactor"]).collect();
        assert_eq!(factors, [&serde_json::json!([0.2, 0.4, 0.0, 1.0]), &Value::Null, &Value::Null, &Value::Null]);
        // a model without the paint shader: every material that names no texture
        let out = paint(&glb, &ds, &[vec![0x4D2B_05E7; 5]], [51, 102, 0, 255]).unwrap();
        let n = u32::from_le_bytes(out[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&out[20..20 + n]).unwrap();
        let painted: Vec<bool> = doc["materials"].as_array().unwrap().iter().map(|m| !m["pbrMetallicRoughness"]["baseColorFactor"].is_null()).collect();
        assert_eq!(painted, [true, false, false, true]);
        // the paint shader on textured materials only is no paint shader to go by
        let out = paint(&glb, &ds, &[vec![0x4D2B_05E7, PAINT, PAINT, 0x4D2B_05E7, 0x4D2B_05E7]], [51, 102, 0, 255]).unwrap();
        assert_eq!(out.windows(14).filter(|w| w == b"baseColorFacto").count(), 2);
        let old = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        assert_eq!(&out[20 + n..], &glb[20 + old..]); // the binary chunk as it was
        let text = String::from_utf8(out[20..20 + n].to_vec()).unwrap().replace("\"baseColorFactor\":[0.2,0.4,0.0,1.0],", "");
        assert_eq!(text.trim_end(), String::from_utf8(glb[20..20 + old].to_vec()).unwrap().trim_end()); // and nothing else changed
    }

    #[test]
    fn a_fragment_names_its_vehicle() {
        assert_eq!(vehicle_of(&XBOX_SERIES, "picador_hi.zft"), Some("picador"));
        assert_eq!(vehicle_of(&XBOX_SERIES, "a/b/picador.zft"), Some("picador"));
        assert_eq!(vehicle_of(&XBOX_SERIES, "picador_mid.zft"), Some("picador"));
        assert_eq!(vehicle_of(&XBOX_SERIES, "picador_hi.zdr"), None);
    }

    /// A PSO resource built by hand: structures (name, size, members (name, offset)) and regions
    /// (kind, bytes), laid out as the game's are (the root, the schemas, the regions).
    fn pso(structs: &[(u32, usize, &[(u32, usize)])], regions: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let v = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        let members: usize = structs.iter().map(|s| 16 * s.2.len()).sum();
        let (schemas, table) = (0x50, 0x50 + 32 * structs.len() + members);
        let mut d = vec![0u8; table + 16 * regions.len()];
        put(&mut d, 0x10, b"0DRP");
        put(&mut d, 0x28, &v(schemas));
        put(&mut d, 0x38, &v(table));
        put(&mut d, 0x48, &(structs.len() as u16).to_le_bytes());
        put(&mut d, 0x4C, &(regions.len() as u16).to_le_bytes());
        let mut m = schemas + 32 * structs.len();
        for (i, (name, size, mems)) in structs.iter().enumerate() {
            let s = schemas + 32 * i;
            put(&mut d, s, &name.to_le_bytes());
            put(&mut d, s + 16, &v(m));
            put(&mut d, s + 24, &(*size as u32).to_le_bytes());
            put(&mut d, s + 30, &(mems.len() as u16).to_le_bytes());
            for (name, off) in *mems {
                put(&mut d, m, &name.to_le_bytes());
                put(&mut d, m + 4, &(*off as u32).to_le_bytes());
                m += 16;
            }
        }
        for (i, (kind, bytes)) in regions.iter().enumerate() {
            put(&mut d, table + 16 * i, &kind.to_le_bytes());
            put(&mut d, table + 16 * i + 4, &(bytes.len() as u32).to_le_bytes());
            let at = d.len();
            put(&mut d, table + 16 * i + 8, &v(at));
            d.extend_from_slice(bytes);
        }
        d
    }

    const RECIPE: u32 = 0xAAAA_0001;
    const LF: u32 = 0xC563_2281;
    const RF: u32 = 0x07F7_A965;
    const LR: u32 = 0x6512_E1D6;

    /// The structures of the test files, and an object of `size` bytes with `fields` (offset, bytes).
    fn layouts() -> Vec<(u32, usize, &'static [(u32, usize)])> {
        vec![
            (RECIPE, 0x20, &[(VEHICLE, 4), (MODS, 8)]),
            (INFO, 0x10, &[(RIM_FRONT, 0), (RIM_REAR, 4), (RIM_MIDDLE, 8)]),
            (PART, 0x30, &[(NAME, 0), (SLOT, 4), (ELEMENTS, 8), (FEATURES, 0x18)]),
            (SET, 0x18, &[(NAME, 0), (ITEMS, 8)]),
            (SIZE, 0x24, &[(NAME, 0), (0xBA43_4B0E, 4), (0xA12D_16C3, 8), (0xAF61_C6DA, 0xC), (0x3D37_E0DF, 0x10), (0x50A7_6E0E, 0x14), (0x96BE_ECA0, 0x18), (0x0341_FF8F, 0x1C)]),
            (ATTACH, 0x30, &[(NAME, 0), (ATTACH_AT, 8), (FLAGS, 0x28), (TURNED, 0x29)]),
            (SPOT, 0x20, &[(SPOT_TURN, 0), (SPOT_BONE, 0x1C)]), // not the game's order: the offsets are read from the schema
            (ELEMENT, 0x10, &[(NAME, 0), (MODEL, 8)]),
        ]
    }
    fn object(size: usize, fields: &[(usize, Vec<u8>)]) -> Vec<u8> {
        let mut o = vec![0u8; size];
        for (at, b) in fields {
            put(&mut o, *at, b);
        }
        o
    }
    /// An array member's 16 bytes for `names`, which are added to the arrays' region (region 1).
    fn list(arrays: &mut Vec<u8>, names: &[u32]) -> Vec<u8> {
        let reference = 1u64 | (arrays.len() as u64) << 20;
        arrays.extend(names.iter().flat_map(|n| n.to_le_bytes()));
        [&(names.len() as u32).to_le_bytes()[..], &[0; 4], &reference.to_le_bytes()].concat()
    }
    fn size_object(name: u32, s: Size) -> Vec<u8> {
        object(0x24, &[(0, name.to_le_bytes().to_vec()), (4, s.target.to_le_bytes().to_vec()), (8, s.axle.to_le_bytes().to_vec()), (0xC, s.base.to_le_bytes().to_vec()),
            (0x10, s.rim.to_le_bytes().to_vec()), (0x14, s.wheel.to_le_bytes().to_vec()), (0x18, s.width.to_le_bytes().to_vec()), (0x1C, vec![s.add as u8])])
    }
    fn attach_object(name: u32, a: Attach) -> Vec<u8> {
        object(0x30, &[(0, name.to_le_bytes().to_vec()), (8, a.turn.iter().flat_map(|f| f.to_le_bytes()).collect()), (0x24, a.bone.to_le_bytes().to_vec()), (0x28, vec![a.left as u8, a.turned as u8])])
    }

    /// A vehicle's file and a common file built by hand. The first recipe of the vehicle is read, not
    /// another vehicle's; its rim and tyre are the first parts of those slots, each with its model and
    /// its attachments; size features come in the order of the parts, through sets; a name the
    /// vehicle's own file has wins over the common file's; a name neither has is passed over.
    #[test]
    fn a_recipe_names_its_wheels() {
        let car = hash::joaat("car");
        let pi = std::f32::consts::PI;
        let ratio = Size { axle: 3, rim: 0.7, ..Size::default() };
        let rear = Size { axle: 2, width: 0.06, add: true, ..Size::default() };
        let grow = Size { axle: 3, wheel: 0.0125, add: true, ..Size::default() };
        let (rim_lf, rim_rf) = (Attach { bone: LF, turn: [0.0, 0.0, 1.0, 0.0], left: true, turned: false }, Attach { bone: RF, turn: [1.0, 0.0, 0.0, pi], left: false, turned: false });
        let tyre_rf = Attach { bone: RF, turn: [0.0, 0.0, 1.0, pi], left: false, turned: true };

        let mut arrays = Vec::new();
        let recipes = [object(0x20, &[(4, 7u32.to_le_bytes().to_vec()), (8, list(&mut arrays, &[40]))]),
            object(0x20, &[(4, car.to_le_bytes().to_vec()), (8, list(&mut arrays, &[10, 99, 20, 30, 11, 10]))]),
            object(0x20, &[(4, car.to_le_bytes().to_vec()), (8, list(&mut arrays, &[40]))])].concat();
        let info = object(0x10, &[(0, 0.26f32.to_le_bytes().to_vec()), (4, 0.25f32.to_le_bytes().to_vec()), (8, (-1.0f32).to_le_bytes().to_vec())]);
        let local = pso(&layouts(), &[(0, arrays), (RECIPE, recipes), (INFO, info), (SIZE, size_object(41, grow))]);

        let mut arrays = Vec::new();
        let part = |arrays: &mut Vec<u8>, name: u32, slot: u32, elements: &[u32], features: &[u32]| {
            object(0x30, &[(0, name.to_le_bytes().to_vec()), (4, slot.to_le_bytes().to_vec()), (8, list(arrays, elements)), (0x18, list(arrays, features))])
        };
        let parts = [part(&mut arrays, 10, RIMS, &[50], &[60, 61, 42]), part(&mut arrays, 20, TYRES, &[51], &[62]), part(&mut arrays, 11, RIMS, &[51], &[43]), part(&mut arrays, 40, 5, &[], &[])].concat();
        let sets = object(0x18, &[(0, 30u32.to_le_bytes().to_vec()), (8, list(&mut arrays, &[41, 98]))]);
        let sizes = [size_object(41, Size { wheel: 0.5, ..grow }), size_object(42, ratio), size_object(43, rear)].concat();
        let attaches = [attach_object(60, rim_lf), attach_object(61, rim_rf), attach_object(62, tyre_rf)].concat();
        let elements = [object(0x10, &[(0, 50u32.to_le_bytes().to_vec()), (8, 0x1111u64.to_le_bytes().to_vec())]), object(0x10, &[(0, 51u32.to_le_bytes().to_vec()), (8, 0x2222u64.to_le_bytes().to_vec())])].concat();
        let common = pso(&layouts(), &[(0, arrays), (PART, parts), (SET, sets), (SIZE, sizes), (ATTACH, attaches), (ELEMENT, elements)]);

        let (local, common) = (Pso::parse(local).unwrap(), Pso::parse(common).unwrap());
        let r = recipe(&local, &common, car).unwrap().unwrap();
        assert_eq!(r.rim, Some(Part { name: 10, model: 0x1111, at: vec![rim_lf, rim_rf] }));
        assert_eq!(r.tyre, Some(Part { name: 20, model: 0x2222, at: vec![tyre_rf] }));
        assert_eq!(r.sizes, [ratio, grow, rear]);
        assert_eq!(r.base, [0.26, 0.25, -1.0]);
        assert_eq!(recipe(&local, &common, 7).unwrap().unwrap(), Recipe { base: [0.26, 0.25, -1.0], ..Recipe::default() });
        assert!(recipe(&local, &common, 8).unwrap().is_none());
        assert!(recipe(&common, &common, car).unwrap().is_none()); // a file without recipes
        assert!(Pso::parse(vec![0; 0x60]).is_err());
        let mut cut = pso(&layouts(), &[(RECIPE, vec![0; 0x20])]);
        let end = cut.len() - 8;
        cut.truncate(end); // a region past the end
        assert!(Pso::parse(cut).is_err());
    }

    /// The game's arithmetic: features add to or replace the tyre's radius and width, the rim's part
    /// of the tyre becomes a radius at the end, a feature is for its axle only.
    #[test]
    fn a_wheel_takes_its_size_from_its_bound_and_the_features() {
        let part = |rim: f32, add: bool| Size { axle: 3, rim, add, ..Size::default() };
        let grow = Size { axle: 3, wheel: 0.0125, add: true, ..Size::default() };
        let wide = Size { axle: 3, width: 0.03, add: true, ..Size::default() };
        let near = |a: f32, b: f32| (a - b).abs() < 1e-6;
        let w = wheel_size(0.261, 0.3, 0.0975, &[part(0.7, false), grow, wide], true, false).unwrap();
        assert!(near(w.tyre, 0.3125) && near(w.rim, 0.21875) && near(w.width, 0.225) && near(w.rim_width, 0.225), "{w:?}");
        // no part of the tyre given: the vehicle's own rim radius, kept under 0.99 of the tyre
        assert_eq!(wheel_size(0.261, 0.3, 0.1, &[], true, false), Some(Wheel { rim: 0.261, tyre: 0.3, width: 0.2, rim_width: 0.2 }));
        assert!(near(wheel_size(0.4, 0.3, 0.1, &[], true, false).unwrap().rim, 0.297));
        // the 0.99 is taken of the tyre before it is held under 5 m, as the game does
        assert_eq!(wheel_size(5.5, 6.0, 0.1, &[], true, false).map(|w| (w.rim, w.tyre)), Some((4.99, 5.0)));
        // a part that adds: 0.76 - 0.1 of the tyre
        assert!(near(wheel_size(0.2, 0.32, 0.07, &[part(0.76, false), part(-0.1, true)], false, false).unwrap().rim, 0.66 * 0.32));
        // the rear axle's feature leaves a front wheel alone; a middle wheel takes 1 and 3
        let rear = Size { axle: 2, width: 0.06, add: true, ..Size::default() };
        let middle = Size { axle: 1, wheel: 0.4, ..Size::default() };
        assert!(near(wheel_size(0.2, 0.3, 0.1, &[rear, middle], true, false).unwrap().width, 0.2));
        assert!(near(wheel_size(0.2, 0.3, 0.1, &[rear, middle], false, false).unwrap().width, 0.26));
        assert_eq!(wheel_size(0.2, 0.3, 0.1, &[rear, middle], false, true).map(|w| (w.tyre, w.width)), Some((0.4, 0.2)));
        // a value that replaces, and an absolute rim radius
        let fixed = Size { axle: 0, base: 0.15, wheel: 0.5, width: 0.4, ..Size::default() };
        let w = wheel_size(0.2, 0.3, 0.1, &[fixed], true, false).unwrap();
        assert!(w.rim == 0.15 && w.tyre == 0.5 && w.width == 0.4 && near(w.rim_width, 0.4), "{w:?}");
        // a feature for one wheel alone, or no rim radius at all: no size
        assert_eq!(wheel_size(0.2, 0.3, 0.1, &[Size { target: 9, axle: 3, ..Size::default() }], true, false), None);
        assert_eq!(wheel_size(0.0, 0.3, 0.1, &[], true, false), None);
    }

    /// A fragment's root, groups, children and bounds built by hand: two wheels with a bound each.
    fn fragment() -> Vec<u8> {
        let v = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        let mut d = vec![0u8; 0x400];
        put(&mut d, 0x10, &v(0x100));
        put(&mut d, 0x120, &v(0x140));
        put(&mut d, 0x1B0, &v(0x1C0)); // the bounds' pointers
        put(&mut d, 0x1C0, &v(0x1E0));
        put(&mut d, 0x1C8, &v(0x210));
        for (b, half, radius) in [(0x1E0, 0.1f32, 0.3f32), (0x210, 0.15, 0.4)] {
            put(&mut d, b + 0x20, &half.to_le_bytes());
            put(&mut d, b + 0x28, &radius.to_le_bytes());
        }
        put(&mut d, 0x20, &v(0x240)); // three groups; the wheels' are the second and third
        put(&mut d, 0x34, &3u16.to_le_bytes());
        for (g, bone, child) in [(1, LF, 2u16), (2, RF, 1)] {
            put(&mut d, 0x240 + 0x70 * g + 8, &bone.to_le_bytes());
            put(&mut d, 0x240 + 0x70 * g + 0x1A, &child.to_le_bytes());
        }
        put(&mut d, 0x28, &v(0x3A0 - 0x50)); // children 1 and 2 name bounds 1 and 0
        put(&mut d, 0x3A0 + 0x4A, &1u16.to_le_bytes());
        d.resize(0x440, 0);
        d
    }

    #[test]
    fn a_wheel_bone_leads_to_its_bound() {
        let d = fragment();
        assert_eq!(wheel_bound(&d, d.len(), LF), Some((0.3, 0.1)));
        assert_eq!(wheel_bound(&d, d.len(), RF), Some((0.4, 0.15)));
        assert_eq!(wheel_bound(&d, d.len(), LR), None); // no group of that bone
        assert_eq!(wheel_bound(&d[..0x200], 0x200, LF), None); // cut short
        assert_eq!(wheel_bound(&d, 0x100, LF), None); // pointers out of the virtual block
    }

    /// A rim and a tyre built by hand on a fragment with two wheel bones. The rim gets the rim's
    /// radius and twice the width, the tyre the tyre's; the tyre's vertices on a sidewall bone follow
    /// the rim's scale across the axle, by their weight; a right rim is mirrored (its triangles wound the
    /// other way), a tyre never; both are turned as their attachments say; all end at the wheel bone.
    #[test]
    fn wheels_are_sized_turned_and_placed() {
        let pi = std::f32::consts::PI;
        let geometry = |positions: Vec<[f32; 3]>, joints: Vec<[u16; 8]>, weights: Vec<[u8; 8]>| Geometry { positions, uvs: None, more_uvs: Vec::new(), normals: Vec::new(), indices: vec![0, 1, 2], shader: 0, joints, weights };
        let bone = |hash: u32, at: [f32; 3]| {
            let mut inverse_bind = [0.0; 16];
            (inverse_bind[0], inverse_bind[5], inverse_bind[10]) = (1.0, 1.0, 1.0);
            (inverse_bind[12], inverse_bind[13], inverse_bind[14]) = (-at[0], -at[1], -at[2]);
            Bone { name: String::new(), hash, parent: None, on: 0, translation: at, rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3], inverse_bind }
        };
        let mut rim = [Drawable { geometries: vec![geometry(vec![[-0.25, 0.0, 0.5], [0.25, 0.5, 0.0], [0.0, 0.0, -0.5]], Vec::new(), Vec::new())], diffuse: vec![Some(7)], bump: Vec::new(), bones: Vec::new(), name: String::new() }];
        rim[0].geometries[0].normals = vec![[1.0, 0.0, 0.0], [0.6, 0.8, 0.0], [0.0, 0.0, 1.0]];
        let on = |a: u8, b: u8| [a, b, 0, 0, 0, 0, 0, 0];
        let tyre = [Drawable {
            geometries: vec![geometry(vec![[0.25, 0.0, 0.5], [0.0, 0.0, 0.75], [0.0, 0.0, -0.75]], vec![[0; 8], [1, 0, 0, 0, 0, 0, 0, 0], [0, 1, 0, 0, 0, 0, 0, 0]], vec![on(255, 0), on(255, 0), on(128, 128)])],
            diffuse: vec![None],
            bump: Vec::new(),
            bones: vec![bone(SIDEWALL[0], [0.0; 3]), bone(5, [0.0; 3])],
            name: String::new(),
        }];
        let bones = [bone(1, [0.0; 3]), bone(LF, [-1.0, 2.0, 0.5]), bone(RF, [1.0, 2.0, 0.5])];
        let at = |bone: u32, x: f32, z: f32, angle: f32, left: bool, turned: bool| Attach { bone, turn: [x, 0.0, z, angle], left, turned };
        let r = Recipe {
            rim: Some(Part { name: 1, model: 1, at: vec![at(LF, 0.0, 1.0, 0.0, true, false), at(RF, 1.0, 0.0, pi, false, false), at(LR, 0.0, 1.0, 0.0, true, false)] }),
            tyre: Some(Part { name: 2, model: 2, at: vec![at(LF, 0.0, 1.0, 0.0, true, false), at(RF, 0.0, 1.0, pi, false, false)] }),
            sizes: vec![Size { axle: 3, rim: 0.5, ..Size::default() }],
            base: [0.2, 0.2, -1.0],
        };
        let frag = fragment();
        let out = wheels(&frag, frag.len(), &bones, &r, &rim, &tyre);
        // two wheels (the fragment has no bone and no bound for the third attachment), a rim and a tyre each
        assert_eq!(out.len(), 4);
        assert!(out.iter().all(|d| d.bones.is_empty() && d.geometries[0].joints.is_empty()));
        assert_eq!(out.iter().map(|d| d.geometries[0].indices.clone()).collect::<Vec<_>>(), [[0, 1, 2], [0, 1, 2], [0, 2, 1], [0, 1, 2]]);
        assert_eq!((&out[0].diffuse, &out[1].diffuse), (&vec![Some(7)], &vec![None]));
        let near = |got: [f32; 3], want: [f32; 3]| assert!((0..3).all(|k| (got[k] - want[k]).abs() < 1e-5), "{got:?} is not {want:?}");
        // left front: tyre radius 0.3 and width 0.2 from the bound, rim radius 0.15
        near(out[0].geometries[0].positions[0], [-1.0 - 0.1, 2.0, 0.5 + 0.15]);
        near(out[0].geometries[0].positions[1], [-1.0 + 0.1, 2.0 + 0.15, 0.5]);
        near(out[1].geometries[0].positions[0], [-1.0 + 0.1, 2.0, 0.5 + 0.15]); // on the sidewall bone: at the rim's radius
        near(out[1].geometries[0].positions[1], [-1.0, 2.0, 0.5 + 0.3]); // on another bone: at the tyre's
        near(out[1].geometries[0].positions[2], [-1.0, 2.0, 0.5 - 0.2625]); // half and half
        // right front: radius 0.4, width 0.3, rim radius 0.2; the rim mirrored and turned about the axle, the tyre (with
        // flag bit 0 and the bool clear, which would mirror a rim) turned about the upright alone
        near(out[2].geometries[0].positions[0], [1.0 + 0.15, 2.0, 0.5 - 0.2]);
        near(out[3].geometries[0].positions[0], [1.0 - 0.15, 2.0, 0.5 + 0.2]);
        // normals: the left rim's scaled (0.4 along the axle, 0.3 across) as a surface is, the right one's mirrored; the tyre has none
        let s = (1.5f32.powi(2) + (0.8f32 / 0.3).powi(2)).sqrt();
        near(out[0].geometries[0].normals[0], [1.0, 0.0, 0.0]);
        near(out[0].geometries[0].normals[1], [1.5 / s, 0.8 / 0.3 / s, 0.0]);
        near(out[2].geometries[0].normals[0], [-1.0, 0.0, 0.0]);
        assert!(out[1].geometries[0].normals.is_empty());
        // without a rim or a tyre in the recipe: nothing
        assert!(wheels(&frag, frag.len(), &bones, &Recipe { tyre: None, ..r }, &rim, &tyre).is_empty());
    }

    /// The glass shader's materials are marked to blend, the others and the binary chunk stay; and
    /// the model reader gives a drawable's shader names.
    #[test]
    fn glass_materials_blend() {
        let geometry = |shader| Geometry { positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], uvs: None, more_uvs: Vec::new(), normals: Vec::new(), indices: vec![0, 1, 2], shader, joints: Vec::new(), weights: Vec::new() };
        let ds = [Drawable { geometries: vec![geometry(0), geometry(1)], diffuse: vec![Some(5), Some(5)], bump: Vec::new(), bones: Vec::new(), name: String::new() }];
        let glb = crate::model::glb("car", &ds, &mut |_| None).unwrap();
        let out = glaze(&glb, &[vec![3, GLASS], vec![GLASS]]).unwrap();
        let n = u32::from_le_bytes(out[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&out[20..20 + n]).unwrap();
        let modes: Vec<&Value> = doc["materials"].as_array().unwrap().iter().map(|m| &m["alphaMode"]).collect();
        assert_eq!(modes, [&Value::Null, &serde_json::json!("BLEND")]);
        let old = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        assert_eq!((&out[20 + n..], u32::from_le_bytes(out[8..12].try_into().unwrap()) as usize), (&glb[20 + old..], out.len()));

        // a drawable (a model list of one model of one geometry, as the reader wants it) with a shader group of two shaders
        const VIRT: usize = 0x380;
        let v = |o: u64| (0x5000_0000 + o).to_le_bytes();
        let mut d = vec![0u8; VIRT + 0x10];
        for (at, to) in [(0x50, 0x100), (0x100, 0x110), (0x110, 0x120), (0x128, 0x158), (0x158, 0x160), (0x168, 0x1C0), (0x1A0, 0x210), (0x200, 0x240), (0x210, 0x220)] {
            put(&mut d, at, &v(to));
        }
        put(&mut d, 0x108, &1u16.to_le_bytes());
        put(&mut d, 0x130, &1u16.to_le_bytes()); // the model's geometry count, at +0x10 and +0x36
        put(&mut d, 0x156, &1u16.to_le_bytes());
        put(&mut d, 0x1D8, &0x6000_0008u64.to_le_bytes());
        put(&mut d, 0x238, &0x6000_0008u64.to_le_bytes());
        put(&mut d, 0x10, &v(0x300)); // the shader group: two shaders
        put(&mut d, 0x310, &v(0x320));
        put(&mut d, 0x318, &2u16.to_le_bytes());
        put(&mut d, 0x320, &v(0x340));
        put(&mut d, 0x328, &v(0x350));
        put(&mut d, 0x340, &7u32.to_le_bytes());
        put(&mut d, 0x350, &GLASS.to_le_bytes());
        assert_eq!(crate::model::shader_names(&d, VIRT).unwrap(), [vec![7, GLASS]]);
    }
}
