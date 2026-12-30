//! `vicerpf gta5 body`: puts the body of a GTA V car or motorbike on a stock GTA VI one, the donor.
//!
//! `yft.rs` reads the car and `carwrite.rs` writes the meshes. This file decides what goes where: the size and place of
//! the car, the donor's bone for each of its bones, and the donor's geometry for its paint, trim, glass and lamps. The
//! donor keeps its materials, its other bones and the collision of its body. Its geometries that got nothing are folded
//! away in place. `carwheels.rs` puts its wheels where the car has them, in the car's sizes.

use crate::carplates::{self, joined, Triangle};
use crate::carwrite::{self, Mesh, Nearest, Place, Vertex};
use crate::farthin::Thinner;
use crate::model::{self, Bone, Geometry, R};
use crate::{carwheels, modpack, pedwrite, thin, ydr, yft};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use vicerpf_core::exe::Exe;
use vicerpf_core::hash::name64;
use vicerpf_core::platform::Platform;
use vicerpf_core::rpf::Archive;

/// What the triangles of a car are sorted into, by their shaders.
const JOBS: [&str; 4] = ["paint", "trim", "glass", "lamps"];
const PAINT: usize = 0;
const TRIM: usize = 1;
const GLASS: usize = 2;
const LAMPS: usize = 3;

/// The shaders each job takes, by how their names start.
const TAKES: [&[&str]; 4] = [
    &["vehicle_paint"],
    &["vehicle_mesh", "vehicle_interior", "vehicle_shuts", "vehicle_basic", "vehicle_generic", "vehicle_cloth", "vehicle_detail", "vehicle_tire", "vehicle_track",
        // the solid middles of some rear lamps, and not the dials, which are "vehicle_dash_emissive" and are seen through
        "vehicle_dash_emissive_opaque"],
    &["vehicle_vehglass"],
    &["vehicle_lights"],
];

/// The most one geometry gets. The writer takes 65,536 vertices and 65,535 triangles.
const MOST_VERTICES: usize = 65_000;
const MOST_TRIANGLES: usize = 65_000;
/// A job with more triangles than this is not made lighter, as that takes too long. What doesn't fit is left out.
const MANY: usize = 1_000_000;
/// The most vertices the far file gets: for the paint, the trim and the wheels together, and for the glass and the lamps
/// each. Of the 160 largest far files of stock cars none has more than 14,828 in a level.
const FAR_BODY: usize = 12_000;
const FAR_SMALL: usize = 1_000;

/// The bones of the panes. Some cars draw these with a trim shader in their lower levels.
const PANES: [&str; 6] = ["windscreen", "windscreen_r", "window_lf", "window_rf", "window_lr", "window_rr"];

/// The left one of each axle, and the right one after it.
pub(crate) const WHEELS: [&str; 4] = ["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr"];
/// A bike's wheels are on the left ones' bones, in both games.
const TWO_WHEELS: [&str; 2] = ["wheel_lf", "wheel_lr"];

/// A geometry of one level: its model, and its number in the model.
type At = (usize, usize);

/// One level of one of the donor's files.
struct Slot {
    /// 0 `_hi`, 1 `_mid`, 2 the far one
    file: usize,
    level: usize,
    /// The geometries that can take each job, the best one first.
    jobs: [&'static [At]; 4],
    /// The shader each job's geometries have.
    shaders: [u32; 4],
}

/// A stock car or bike whose files can take a body. We looked at the geometries of these by hand.
struct Donor {
    name: &'static str,
    archive: &'static str,
    /// Its roof folds, so a new car can't be made from its record.
    folds: bool,
    /// It has two wheels, and takes only what has two.
    bike: bool,
    wheelbase: f64,
    /// Panel numbers of its trim that the game can give the colour of the body.
    tinted: &'static [u8],
    slots: [Slot; 4],
}

/// The panel numbers for which the double's vehicleinfostr has the colour 0xE5194973. The engine of a bike had 87 and
/// 88, and it came up in the colour of the body in the game. The others weren't seen on a part of any size.
const DOUBLE_TINTED: &[u8] = &[7, 13, 18, 38, 42, 65, 87, 88, 91, 94, 95, 105, 106, 143, 163, 164, 165, 166, 249, 250];

/// The shader of the clear covers over the lamps. The far files have no other one for lamps.
const COVERS: u32 = 0x3892_06D1;
const NEAR: [u32; 4] = [0x4AA3_8282, 0x4AA3_8282, 0xFA9C_C069, 0x03B2_7476];
const LOW: [u32; 4] = [0x476A_C73A, 0x476A_C73A, 0xFA9C_C069, 0x476A_C73A];
const FAR: [u32; 4] = [0x476A_C73A, 0x476A_C73A, 0xFA9C_C069, COVERS];

/// The far file has its paint, trim and wheels in one geometry.
const fn far(glass: &'static [At], lamps: &'static [At]) -> Slot {
    Slot { file: 2, level: 0, jobs: [&[(0, 0)], &[], glass, lamps], shaders: FAR }
}

static DONORS: [Donor; 6] = [
    Donor {
        name: "banshee",
        archive: "vehicles_cars_sport",
        folds: false,
        bike: false,
        wheelbase: 2.633,
        tinted: &[],
        slots: [
            Slot { file: 0, level: 0, jobs: [&[(1, 0)], &[(0, 1), (1, 1), (2, 0), (0, 2)], &[(0, 13)], &[(0, 5)]], shaders: NEAR },
            Slot { file: 1, level: 0, jobs: [&[(1, 0)], &[(1, 1), (0, 1), (2, 0), (0, 2)], &[(0, 13)], &[(0, 5)]], shaders: NEAR },
            Slot { file: 1, level: 1, jobs: [&[(1, 0)], &[(1, 1), (0, 1), (2, 0), (0, 2)], &[(0, 12)], &[(0, 5)]], shaders: LOW },
            far(&[(0, 3)], &[(0, 2)]),
        ],
    },
    Donor {
        name: "zion2",
        archive: "vehicles_cars_convertible",
        folds: true,
        bike: false,
        wheelbase: 2.768,
        tinted: &[],
        slots: [
            Slot { file: 0, level: 0, jobs: [&[(1, 0)], &[(0, 1), (2, 1), (2, 4), (0, 3), (2, 6)], &[(0, 13)], &[(0, 2)]], shaders: NEAR },
            Slot { file: 1, level: 0, jobs: [&[(1, 0)], &[(0, 1), (2, 4), (0, 2), (2, 6)], &[(0, 11)], &[(0, 3)]], shaders: NEAR },
            Slot { file: 1, level: 1, jobs: [&[(1, 0)], &[(1, 1), (0, 1), (2, 3), (0, 2)], &[(0, 10)], &[(0, 3)]], shaders: LOW },
            far(&[(0, 3)], &[(0, 2)]),
        ],
    },
    Donor {
        name: "feroci",
        archive: "vehicles_cars_sedan",
        folds: false,
        bike: false,
        wheelbase: 2.819,
        tinted: &[],
        slots: [
            Slot { file: 0, level: 0, jobs: [&[(1, 0)], &[(1, 1), (0, 1), (2, 1)], &[(0, 12)], &[(0, 2)]], shaders: NEAR },
            Slot { file: 1, level: 0, jobs: [&[(1, 0)], &[(1, 1), (0, 1), (2, 1)], &[(0, 9)], &[(0, 2)]], shaders: NEAR },
            Slot { file: 1, level: 1, jobs: [&[(1, 0)], &[(1, 1), (0, 1), (2, 0)], &[(0, 9)], &[(0, 2)]], shaders: LOW },
            far(&[(0, 3)], &[(0, 2)]),
        ],
    },
    Donor {
        name: "stanier",
        archive: "vehicles_cars_sedan",
        folds: false,
        bike: false,
        wheelbase: 2.880,
        tinted: &[],
        slots: [
            Slot { file: 0, level: 0, jobs: [&[(1, 0)], &[(1, 1), (0, 1), (2, 1), (0, 0)], &[(0, 10)], &[(0, 2)]], shaders: NEAR },
            Slot { file: 1, level: 0, jobs: [&[(1, 0)], &[(1, 1), (0, 1), (2, 1), (0, 0)], &[(0, 9)], &[(0, 2)]], shaders: NEAR },
            Slot { file: 1, level: 1, jobs: [&[(1, 0)], &[(1, 1), (0, 1), (2, 1), (0, 0)], &[(0, 8)], &[(0, 2)]], shaders: LOW },
            far(&[(0, 3)], &[(0, 2)]),
        ],
    },
    Donor {
        name: "boxville",
        archive: "vehicles_vans",
        folds: false,
        bike: false,
        wheelbase: 3.571,
        tinted: &[],
        slots: [
            Slot { file: 0, level: 0, jobs: [&[(0, 0)], &[(0, 1), (2, 1), (1, 1)], &[(0, 12)], &[(0, 3)]], shaders: NEAR },
            Slot { file: 1, level: 0, jobs: [&[(0, 0)], &[(0, 1), (2, 1), (1, 1)], &[(0, 11)], &[(0, 2)]], shaders: NEAR },
            Slot { file: 1, level: 1, jobs: [&[(0, 0)], &[(0, 1), (1, 1)], &[(0, 11)], &[(0, 2)]], shaders: LOW },
            far(&[(0, 6)], &[(0, 4)]),
        ],
    },
    // these files are the whole bike: its mudguards, exhausts and other parts for the shop are in files of their own.
    // (0, 4) of the first and (0, 3) of the second have bone weights in a form carwrite doesn't write, so they get no trim
    Donor {
        name: "double",
        archive: "vehicles_motorbikes",
        folds: false,
        bike: true,
        wheelbase: 1.399,
        tinted: DOUBLE_TINTED,
        slots: [
            Slot { file: 0, level: 0, jobs: [&[(0, 0)], &[(0, 1), (0, 2), (0, 3), (0, 6)], &[(0, 14)], &[(0, 5)]], shaders: NEAR },
            Slot { file: 1, level: 0, jobs: [&[(0, 0)], &[(0, 1), (0, 2), (0, 5)], &[(0, 12)], &[(0, 4)]], shaders: NEAR },
            Slot { file: 1, level: 1, jobs: [&[(0, 0)], &[(0, 1), (0, 2), (0, 5)], &[(0, 12)], &[(0, 4)]], shaders: LOW },
            Slot { file: 2, level: 0, jobs: [&[(0, 0)], &[], &[(0, 2)], &[(0, 1)]], shaders: FAR },
        ],
    },
];

const ENDS: [&str; 3] = ["_hi", "_mid", ""];

/// Which levels of the car each slot takes, the best one first: 0 to 3 are high to vlow of the `.yft`, 4 is high of the
/// `_hi.yft`.
const SOURCES: [&[usize]; 4] = [&[4, 0, 1, 2, 3], &[1, 0, 2, 3], &[2, 1, 3, 0], &[2, 3, 1, 0]];
const SOURCE_NAMES: [&str; 5] = ["high", "med", "low", "vlow", "high of the _hi.yft"];

pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub(crate) fn long(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

pub(crate) fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = long(a);
    (l > 1e-12 && l.is_finite()).then(|| a.map(|c| c / l))
}

/// A direction across `n`.
pub(crate) fn across(n: [f64; 3]) -> [f64; 3] {
    unit(cross(n, if n[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] })).unwrap_or([1.0, 0.0, 0.0])
}

/// Turns `v` by the quaternion (x, y, z, w).
fn turn(q: [f32; 4], v: [f64; 3]) -> [f64; 3] {
    let u = [q[0] as f64, q[1] as f64, q[2] as f64];
    let t = cross(u, v).map(|c| 2.0 * c);
    let c = cross(u, t);
    std::array::from_fn(|i| v[i] + q[3] as f64 * t[i] + c[i])
}

/// Where each bone is in the car, by name. Of two with one name it is the first, as in `numbers`.
fn places(bones: &[Bone]) -> HashMap<&str, [f64; 3]> {
    bones
        .iter()
        .rev()
        .map(|b| {
            let (mut at, mut up, mut steps) = (b.translation.map(f64::from), b.parent, 0);
            // a parent list that goes round would never end
            while let Some(p) = up.and_then(|p| bones.get(p)).filter(|_| steps < bones.len()) {
                let moved = turn(p.rotation, std::array::from_fn(|i| at[i] * p.scale[i] as f64));
                at = std::array::from_fn(|i| moved[i] + p.translation[i] as f64);
                (up, steps) = (p.parent, steps + 1);
            }
            (b.name.as_str(), at)
        })
        .collect()
}

/// How the car is sized and moved onto the donor's wheels.
struct Fit {
    scale: f64,
    shift: [f64; 3],
    /// How far each wheel of the donor is from where the car had it, in metres.
    wheels: Vec<(&'static str, [f64; 3])>,
}

impl Fit {
    fn put(&self, p: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| self.scale * p[i] + self.shift[i])
    }
}

/// Whether these are the bones of a bike. One wheel missing does not make a car a bike.
fn is_bike(of: &HashMap<&str, [f64; 3]>) -> bool {
    WHEELS.iter().all(|w| of.contains_key(w) == TWO_WHEELS.contains(w))
}

/// The wheels, the front ones first, and what is between the axles.
fn axles(of: &HashMap<&str, [f64; 3]>, whose: &str) -> Result<(Vec<(&'static str, [f64; 3])>, f64)> {
    let names: &[&'static str] = if is_bike(of) { &TWO_WHEELS } else { &WHEELS };
    let mut wheels = Vec::new();
    for &name in names {
        let at = of.get(name).with_context(|| format!("{whose} has no bone {name}: only cars with four wheels and bikes with two can be fitted"))?;
        wheels.push((name, *at));
    }
    let base = wheels[0].1[1] - wheels[wheels.len() / 2].1[1];
    ensure!(base.is_finite() && base > 0.5, "the front wheels of {whose} are {base:.2} m in front of the rear ones");
    Ok((wheels, base))
}

/// What a `.yft` is, by its wheels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Wheels {
    /// four wheels: what is between the axles in metres, and whether it has doors at the back
    Car { base: f64, rear: bool },
    Bike,
    /// a truck, a trailer, a quad, a bicycle, a plane: nothing here can take its body
    Other,
}

/// Whether these are the bones of a car with doors at the back, one on each side.
fn has_rear_doors<V>(of: &HashMap<&str, V>) -> bool {
    ["door_dside_r", "door_pside_r"].iter().all(|d| of.contains_key(d))
}

/// The names bones of a plane or helicopter have, and no car's.
const FLIES: [&str; 3] = ["rotor_main", "prop_1", "elevator_l"];

/// What the `.yft` in `d` is by its bones. None for one without wheels: a tuning part, a ped or an object.
pub(crate) fn by_wheels(d: &[u8]) -> Result<Option<Wheels>> {
    let bones = yft::bones(d)?;
    let at = places(&bones);
    let starts = |s: &str| at.keys().any(|n| n.starts_with(s));
    if !starts("wheel_") {
        return Ok(None);
    }
    let other = starts("wheel_lm") || starts("wheel_rm") || FLIES.iter().any(|b| at.contains_key(b));
    let bike = is_bike(&at);
    Ok(Some(match axles(&at, "it") {
        _ if other => Wheels::Other,
        Ok(_) if bike && !starts("pedal_") => Wheels::Bike,
        Ok((_, base)) if !bike && !at.contains_key("handlebars") => Wheels::Car { base, rear: has_rear_doors(&at) },
        _ => Wheels::Other,
    }))
}

/// `by_wheels` of a file.
pub(crate) fn wheels_of(p: &Path) -> Result<Option<Wheels>> {
    file(p).and_then(|d| by_wheels(&d)).with_context(|| p.display().to_string())
}

/// The one of `donors` whose axles are as far apart as `base`, or the nearest to it.
pub(crate) fn closest(base: f64, donors: &[&'static str]) -> Option<&'static str> {
    let off = |name: &str| named(name).map_or(f64::MAX, |d| (d.wheelbase - base).abs());
    donors.iter().copied().min_by(|a, b| off(a).total_cmp(&off(b)))
}

fn fit(car: &HashMap<&str, [f64; 3]>, donor: &HashMap<&str, [f64; 3]>) -> Result<Fit> {
    let ((from, a), (to, b)) = (axles(car, "the car")?, axles(donor, "the donor")?);
    ensure!(from.len() == to.len(), "the car has {} wheels, and the donor has {}", from.len(), to.len());
    let middle = |w: &[(&str, [f64; 3])]| -> [f64; 3] { std::array::from_fn(|i| w.iter().map(|w| w.1[i]).sum::<f64>() / w.len() as f64) };
    let (scale, m, n) = (b / a, middle(&from), middle(&to));
    let mut out = Fit { scale, shift: std::array::from_fn(|i| n[i] - scale * m[i]), wheels: Vec::new() };
    out.wheels = from.iter().zip(&to).map(|(a, b)| (a.0, sub(b.1, out.put(a.1)))).collect();
    Ok(out)
}

/// The donor's bone for bone `i` of the car: the same name, or that of the closest parent both cars have.
fn home(bones: &[Bone], i: usize, donor: &HashMap<&str, usize>) -> String {
    let (mut at, mut steps) = (Some(i), 0);
    while let Some(b) = at.and_then(|i| bones.get(i)).filter(|_| steps <= bones.len()) {
        // what moves with the bonnet, the boot, the handlebars or the swingarm follows these where the donor has them
        if matches!(b.name.as_str(), "bonnet" | "boot" | "engine" | "handlebars" | "swingarm") {
            let mesh = format!("{}_mesh", b.name);
            if donor.contains_key(mesh.as_str()) {
                return mesh;
            }
        }
        // on the donor the chassis holds up the whole car, and the body is on bodyshell
        if b.name != "chassis" && donor.contains_key(b.name.as_str()) {
            return b.name.clone();
        }
        // a stock bike has one lamp for both, and a car has a bone for each
        if b.name == "brakelight_l" && donor.contains_key("taillight_l") && !donor.contains_key("wheel_rf") {
            return "taillight_l".to_string();
        }
        (at, steps) = (b.parent, steps + 1);
    }
    "bodyshell".to_string()
}

/// The donor's `_glass` bone of a lamp where it has one, which its clear covers are on. Some of the game's cars have the
/// side last: `headlight_l_glass`, but `taillight_glass_l`.
fn lens(name: String, donor: &HashMap<&str, usize>) -> String {
    let side_last = name.rsplit_once('_').map(|(lamp, side)| format!("{lamp}_glass_{side}"));
    [Some(format!("{name}_glass")), side_last].into_iter().flatten().find(|n| donor.contains_key(n.as_str())).unwrap_or(name)
}

/// The triangles of one job, in the donor's place and on its bones.
#[derive(Default)]
pub(crate) struct Soup {
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) normals: Vec<[f64; 3]>,
    pub(crate) uvs: Vec<[f64; 2]>,
    /// A place in `names`.
    pub(crate) bones: Vec<u16>,
    pub(crate) names: Vec<String>,
    pub(crate) triangles: Vec<[u32; 3]>,
}

/// What one level of the car has: the four jobs, and what no job takes.
#[derive(Default)]
struct Sorted {
    jobs: [Soup; 4],
    /// Triangles by shader.
    others: BTreeMap<String, usize>,
    /// Triangles on the car's wheels.
    wheels: usize,
    /// Triangles with no area.
    flat: usize,
    /// The car's extra parts, by the job they are in.
    extras: [BTreeSet<String>; 4],
}

/// The extra part (`extra_1` and so on) that bone `i` belongs to.
fn extra(bones: &[Bone], i: usize) -> Option<&str> {
    let (mut at, mut steps) = (Some(i), 0);
    while let Some(b) = at.and_then(|i| bones.get(i)).filter(|_| steps <= bones.len()) {
        if b.name.strip_prefix("extra_").is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())) {
            return Some(&b.name);
        }
        (at, steps) = (b.parent, steps + 1);
    }
    None
}

fn job(shader: &str) -> Option<usize> {
    TAKES.iter().position(|t| t.iter().any(|s| shader.starts_with(s)))
}

/// The bone a vertex follows most.
fn heaviest(g: &Geometry, v: usize) -> usize {
    let (Some(joints), Some(weights)) = (g.joints.get(v), g.weights.get(v)) else { return 0 };
    let most = (0..8).fold(0, |m, k| if weights[k] > weights[m] { k } else { m });
    joints[most] as usize
}

/// With `covers` the lamps take the place of the donor's clear covers, and not that of the bulbs and reflectors.
fn sort(car: &yft::Body, level: &[yft::BodyPart], fit: &Fit, donor: &HashMap<&str, usize>, covers: bool) -> Sorted {
    let mut out = Sorted::default();
    let homes: Vec<String> = (0..car.bones.len()).map(|i| home(&car.bones, i, donor)).collect();
    // a part under a wheel's bone, like wheelmesh_lf or a bike's wheelmeshbk_lf, would go on the donor's wheel
    let wheel: Vec<bool> = car.bones.iter().zip(&homes).map(|(b, home)| [b.name.as_str(), home].iter().any(|n| n.starts_with("wheel_") || n.starts_with("wheelmesh"))).collect();
    let extras: Vec<Option<&str>> = (0..car.bones.len()).map(|i| extra(&car.bones, i)).collect();
    let pane: Vec<bool> = car.bones.iter().map(|b| PANES.contains(&b.name.as_str())).collect();
    let number = |c: f32| if c.is_finite() { c as f64 } else { 0.0 };
    // for each job the place of each bone of the car in its `names`; the last one is for a bone the car does not have
    let mut known: [Vec<Option<u16>>; 4] = std::array::from_fn(|_| vec![None; car.bones.len() + 1]);
    for part in level {
        let g = &part.geometry;
        let shader = car.shaders.get(g.shader).map_or("no shader", String::as_str);
        let bones: Vec<usize> = (0..g.positions.len()).map(|v| heaviest(g, v)).collect();
        let on_wheel = |t: &[u32]| t.iter().any(|&v| wheel.get(bones[v as usize]).is_some_and(|&w| w));
        let Some(j) = job(shader) else {
            let n = g.indices.chunks_exact(3).filter(|t| !on_wheel(t)).count();
            out.wheels += g.indices.len() / 3 - n;
            if n > 0 {
                *out.others.entry(shader.to_string()).or_default() += n;
            }
            continue;
        };
        let clear = |t: &[u32]| j == TRIM && t.iter().all(|&v| pane.get(bones[v as usize]).is_some_and(|&p| p));
        // the trim's panes go to the glass, and the rest of the part to its own job
        for (j, panes) in [(j, false), (GLASS, true)] {
            if panes && !g.indices.chunks_exact(3).any(clear) {
                continue;
            }
            let soup = &mut out.jobs[j];
            let first = soup.positions.len() as u32;
            // the paint's first set of coordinates repeats, and its second one covers the whole car once
            let own = if j == PAINT { part.second.as_ref() } else { g.uvs.as_ref() };
            for v in 0..g.positions.len() {
                soup.positions.push(fit.put(g.positions[v].map(f64::from)));
                soup.normals.push(g.normals.get(v).and_then(|n| unit(n.map(f64::from))).unwrap_or([0.0, 0.0, 1.0]));
                soup.uvs.push(own.and_then(|u| u.get(v)).map_or([0.0; 2], |u| u.map(number)));
                let place = &mut known[j][bones[v].min(homes.len())];
                soup.bones.push(*place.get_or_insert_with(|| {
                    let name = homes.get(bones[v]).map_or("bodyshell", String::as_str).to_string();
                    let name = if j == LAMPS && covers { lens(name, donor) } else { name };
                    let at = soup.names.iter().position(|n| *n == name).unwrap_or_else(|| {
                        soup.names.push(name);
                        soup.names.len() - 1
                    });
                    at as u16
                }));
            }
            for t in g.indices.chunks_exact(3) {
                if clear(t) != panes {
                    continue;
                }
                if on_wheel(t) {
                    out.wheels += 1;
                    continue;
                }
                let part = extras.get(bones[t[0] as usize]).copied().flatten();
                let t = [first + t[0], first + t[1], first + t[2]];
                let p = t.map(|v| soup.positions[v as usize]);
                // thousands of these in one place would keep the writer busy for hours
                if long(cross(sub(p[1], p[0]), sub(p[2], p[0]))) > 0.0 {
                    soup.triangles.push(t);
                    if let Some(name) = part.filter(|&n| !out.extras[j].contains(n)) {
                        out.extras[j].insert(name.to_string());
                    }
                } else {
                    out.flat += 1;
                }
            }
        }
    }
    out
}

/// The side of the car a triangle looks to: the axis, and whether it is the positive side.
pub(crate) type Side = (usize, bool);

/// Coordinates for a triangle that has none: the six sides of the car side by side, each seen straight on.
fn cell(p: [f64; 3], side: Side, lo: [f64; 3], hi: [f64; 3]) -> [f64; 2] {
    let (axis, up) = side;
    let part = |i: usize| (p[i] - lo[i]) / (hi[i] - lo[i]).max(1e-9);
    let (x, y) = match axis { 0 => (part(1), part(2)), 1 => (part(0), part(2)), _ => (part(0), part(1)) };
    [(axis as f64 + 0.02 + 0.96 * x) / 3.0, (up as u8 as f64 + 0.02 + 0.96 * y) / 2.0]
}

/// The meshes made for a job, and how many of its triangles there was no mesh for.
#[derive(Default)]
struct Cut {
    meshes: Vec<Mesh>,
    rest: usize,
}

impl Cut {
    fn vertices(&self) -> usize {
        self.meshes.iter().map(|m| m.vertices.len()).sum()
    }
}

/// Up to `most` meshes to write for a job, each small enough for one geometry. Triangles whose bones all have a number that
/// `small` says fits in a byte come last, because the last geometries of a job may only have room for those.
/// Only the car's own coordinates are set, those the tangents belong to.
fn cut(soup: &Soup, small: &dyn Fn(&str) -> bool, most: usize) -> Cut {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in soup.triangles.iter().flatten().map(|&v| soup.positions[v as usize]) {
        for i in 0..3 {
            (lo[i], hi[i]) = (lo[i].min(p[i]), hi[i].max(p[i]));
        }
    }
    let low: Vec<bool> = soup.names.iter().map(|n| small(n)).collect();
    let mut order: Vec<&[u32; 3]> = soup.triangles.iter().collect();
    order.sort_by_key(|t| t.iter().all(|&v| low[soup.bones[v as usize] as usize]));

    if most == 0 {
        return Cut { meshes: Vec::new(), rest: soup.triangles.len() };
    }
    let mut out = Cut::default();
    let (mut mesh, mut seen, mut sums) = (Mesh::default(), HashMap::<(u32, bool, Option<Side>), u32>::new(), Vec::<[f64; 3]>::new());
    let finish = |mesh: &mut Mesh, sums: &mut Vec<[f64; 3]>| {
        for (v, t) in mesh.vertices.iter_mut().zip(sums.drain(..)) {
            let n = v.normal;
            let t = unit(sub(t, n.map(|c| c * dot(n, t)))).unwrap_or_else(|| across(n));
            v.tangent = [t[0], t[1], t[2], v.tangent[3]];
        }
        std::mem::take(mesh)
    };
    for (i, t) in order.iter().enumerate() {
        if mesh.vertices.len() + 3 > MOST_VERTICES || mesh.triangles.len() == MOST_TRIANGLES {
            out.meshes.push(finish(&mut mesh, &mut sums));
            seen.clear();
            if out.meshes.len() == most {
                out.rest = order.len() - i;
                break;
            }
        }
        let p = t.map(|v| soup.positions[v as usize]);
        let (e1, e2) = (sub(p[1], p[0]), sub(p[2], p[0]));
        let face = cross(e1, e2);
        let mut uv = t.map(|v| soup.uvs[v as usize]);
        let area = |uv: &[[f64; 2]; 3]| {
            let (a, b) = ([uv[1][0] - uv[0][0], uv[1][1] - uv[0][1]], [uv[2][0] - uv[0][0], uv[2][1] - uv[0][1]]);
            (a[1], b[1], a[0] * b[1] - b[0] * a[1])
        };
        let mut side = None;
        let (mut v1, mut v2, mut r) = area(&uv);
        if r.abs() <= 1e-12 {
            let axis = (0..3).fold(0, |m, i| if face[i].abs() > face[m].abs() { i } else { m });
            let s = (axis, face[axis] > 0.0);
            side = Some(s);
            uv = p.map(|p| cell(p, s, lo, hi));
            (v1, v2, r) = area(&uv);
        }
        let sign = if r > 0.0 { 1.0 } else { -1.0 };
        let tangent = unit(std::array::from_fn(|i| (v2 * e1[i] - v1 * e2[i]) * sign)).unwrap_or_default();
        let corners = std::array::from_fn(|c| {
            let v = t[c] as usize;
            let at = *seen.entry((t[c], r > 0.0, side)).or_insert_with(|| {
                mesh.vertices.push(Vertex {
                    position: soup.positions[v],
                    normal: soup.normals[v],
                    tangent: [0.0, 0.0, 0.0, -sign],
                    uv: [None, Some(uv[c]), None, None],
                    colours: [None; 2],
                    bone: Some(soup.names[soup.bones[v] as usize].clone()),
                });
                sums.push([0.0; 3]);
                mesh.vertices.len() as u32 - 1
            });
            for i in 0..3 {
                sums[at as usize][i] += tangent[i] * long(face);
            }
            at
        });
        mesh.triangles.push(corners);
    }
    if !mesh.triangles.is_empty() {
        out.meshes.push(finish(&mut mesh, &mut sums));
    }
    out
}

/// The vertices of the paint and of the trim in the far file, when the paint has `paint` and the trim `trim` and there is
/// `room` for both. The trim gets at least a third, as without it one can look through the car.
fn far_shares(room: usize, paint: usize, trim: usize) -> [usize; 2] {
    let paint = paint.min(room - trim.min(room / 3));
    [paint, room - paint]
}

/// A job made lighter, so that all of it is in at most `most` meshes, with at most `room` triangles and vertices in all.
/// Its parts stay whole and closed, with fewer triangles each. None when it can't get that small.
fn lighter(soup: &Soup, small: &dyn Fn(&str) -> bool, most: usize, room: [usize; 2]) -> Option<Cut> {
    if most == 0 || room.contains(&0) || soup.triangles.len() > MANY {
        return None;
    }
    let vertex = |v: usize| Vertex { position: soup.positions[v], normal: soup.normals[v], tangent: [0.0; 4], uv: [Some(soup.uvs[v]), None, None, None], colours: [None; 2], bone: None };
    let mut mesh = pedwrite::Mesh {
        shape: Mesh { vertices: (0..soup.positions.len()).map(vertex).collect(), triangles: soup.triangles.clone() },
        bones: soup.bones.iter().map(|&b| vec![(b as u32, 1.0)]).collect(),
    };
    let (mut triangles, mut vertices) = (room[0].min(soup.triangles.len()), room[1]);
    loop {
        mesh = thin::thin(&mesh, triangles, vertices);
        let (has, corners) = (mesh.shape.triangles.len(), &mesh.shape.vertices);
        // nothing at all fits everywhere, but then the job would be gone without a word
        if has == 0 && !soup.triangles.is_empty() {
            return None;
        }
        let less = Soup {
            positions: corners.iter().map(|v| v.position).collect(),
            normals: corners.iter().map(|v| v.normal).collect(),
            uvs: corners.iter().map(|v| v.uv[0].unwrap_or_default()).collect(),
            bones: mesh.bones.iter().map(|b| b[0].0 as u16).collect(),
            names: soup.names.clone(),
            triangles: mesh.shape.triangles.clone(),
        };
        let cut = cut(&less, small, most);
        // a corner can become several vertices there, so what fits is known only now
        if cut.rest == 0 && has <= room[0] && cut.vertices() <= room[1] {
            return Some(cut);
        }
        if has > triangles || corners.len() > vertices {
            return None;
        }
        (triangles, vertices) = (has * 9 / 10, corners.len() * 9 / 10);
    }
}

/// The same for a job of the far file that `lighter` can't get small enough, as it has too many small pieces. Here they
/// don't stay apart. None when nothing would be left of it.
fn coarser(soup: &Soup, small: &dyn Fn(&str) -> bool, room: usize) -> Option<Cut> {
    if soup.triangles.len() > MANY {
        return None;
    }
    let mut thinner = Thinner::new(soup);
    // a place takes one vertex or more
    let mut places = room;
    while places > 0 {
        thinner.thin(places);
        let cut = cut(&thinner.soup(), small, 1);
        if cut.meshes.is_empty() {
            return None;
        }
        let has = if cut.rest == 0 { cut.vertices() } else { 2 * room };
        if has <= room {
            return Some(cut);
        }
        places = (places * room / has).min(places * 19 / 20);
    }
    None
}

/// The donor's drawable.
fn drawable(r: &R) -> Result<usize> {
    r.v(0x18).context("the donor's file has no model")
}

/// The models of a level.
fn models(r: &R, level: usize) -> Result<Vec<usize>> {
    r.v(drawable(r)? + 0x50 + 8 * level).and_then(|l| r.models(l)).with_context(|| format!("the donor's file has no level {level}"))
}

/// Where a geometry is.
fn geometry(r: &R, level: usize, at: At) -> Result<usize> {
    let name = || format!("the donor has no geometry {level}-{}-{}", at.0, at.1);
    let m = *models(r, level)?.get(at.0).with_context(name)?;
    ensure!(at.1 < r.u16(m + 0x36)? as usize, "{}", name());
    r.v(m + 8).and_then(|l| r.v(l + 8 * at.1)).with_context(name)
}

/// The shader of a geometry.
fn shader(r: &R, level: usize, at: At) -> Result<u32> {
    let missing = || format!("geometry {level}-{}-{} of the donor has no shader", at.0, at.1);
    geometry(r, level, at)?;
    let map = r.v(models(r, level)?[at.0] + 0x20).with_context(missing)?;
    let group = r.v(drawable(r)? + 0x10).with_context(missing)?;
    let i = r.u16(map + 2 * at.1)?;
    ensure!(i < r.u16(group + 0x18)?, "{}", missing());
    r.u32(r.v(group + 0x10).and_then(|l| r.v(l + 8 * i as usize)).with_context(missing)?)
}

/// Checks that a file of the donor is laid out the way the table says.
fn suits(r: &R, donor: &Donor, file: usize) -> Result<()> {
    for slot in donor.slots.iter().filter(|s| s.file == file) {
        for j in 0..4 {
            for &at in slot.jobs[j] {
                let is = shader(r, slot.level, at)?;
                ensure!(is == slot.shaders[j], "geometry {}-{}-{} of {}{} has shader {is:08X}, and {:08X} was expected: this game has another version of the car", slot.level, at.0, at.1, donor.name, ENDS[file], slot.shaders[j]);
            }
        }
    }
    Ok(())
}

/// The donor's bones by name, with their numbers.
fn numbers(bones: &[Bone]) -> HashMap<&str, usize> {
    bones.iter().enumerate().rev().map(|(i, b)| (b.name.as_str(), i)).collect()
}

fn bones(r: &R) -> Result<Vec<Bone>> {
    model::skeleton(r, r.v(drawable(r)? + 0x18).context("the donor's file has no bones")?)
}

/// The colours of a geometry's vertices in stream 24 or 25, or None when it has none of four bytes there.
fn colours(r: &R, g: usize, stream: usize) -> Option<Vec<[u8; 4]>> {
    let vb = r.v(g + 8)?;
    let (data, decl) = (r.p(vb + 0x18)?, r.v(vb + 0x40)?);
    let n = (r.u32(decl + 0x138).ok()? >> 10) as usize;
    (*r.d.get(decl + 0xD0 + stream)? == 4).then_some(())?;
    let from = data + r.u32(decl + 4 * stream).ok()? as usize;
    Some(r.d.get(from..from + 4 * n)?.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect())
}

/// The vertices of a geometry with the paint's plain colours: on the body, and in no paint zone.
fn plain(r: &R, g: usize) -> Option<Vec<usize>> {
    let (first, second) = (colours(r, g, 24)?, colours(r, g, 25)?);
    let is = |c: &[[u8; 4]], k: usize, v: usize| c[v][3] == PLAIN_COLOURS[k][3];
    Some((0..first.len()).filter(|&v| is(&first, 0, v) && is(&second, 1, v)).collect())
}

/// The texture coordinates most of a geometry's vertices are near, in one of its sets, and what part of them that is.
/// With `of`, only those vertices count.
fn spot(r: &R, g: usize, set: usize, of: Option<&[usize]>) -> Option<([f64; 2], f64)> {
    let vb = r.v(g + 8)?;
    let (data, decl) = (r.p(vb + 0x18)?, r.v(vb + 0x40)?);
    let n = (r.u32(decl + 0x138).ok()? >> 10) as usize;
    let from = data + r.u32(decl + 4 * set).ok()? as usize;
    let size = *r.d.get(decl + 0xD0 + set)? as usize;
    let mut cells = HashMap::<(i32, i32), (usize, usize)>::new();
    let read = |v: usize| -> Option<[f64; 2]> {
        let at = from + size * v;
        let uv = match size {
            4 => [r.u16(at).ok()? as i16 as f64 / 8192.0, r.u16(at + 2).ok()? as i16 as f64 / 8192.0],
            8 => [r.f32(at).ok()? as f64, r.f32(at + 4).ok()? as f64],
            _ => return None,
        };
        uv.iter().all(|c| c.is_finite()).then_some(uv)
    };
    let all: Vec<usize> = (0..n).collect();
    let of = of.unwrap_or(&all);
    for &v in of {
        let uv = read(v)?;
        cells.entry(((uv[0] * 64.0).floor() as i32, (uv[1] * 64.0).floor() as i32)).or_insert((0, v)).0 += 1;
    }
    // the first one of the fullest, so that the same car gives the same file
    let (count, first) = cells.into_values().max_by_key(|&(n, v)| (n, std::cmp::Reverse(v)))?;
    Some((read(first)?, count as f64 / of.len() as f64))
}

/// Where the paint's second set points on every car, a spot in the donor's body with one plain colour.
const PLAIN: [f64; 2] = [0.842, 0.83];
/// The two vertex colours of all paint. The last byte of the first is the number of the panel (0 is the body, others are
/// the bonnet, the bumpers, or dark parts that take no paint). The last byte of the second is the paint zone. A zone is
/// a place in the donor's own sheet of markings, and 63 is no zone, only the paint.
const PLAIN_COLOURS: [[u8; 4]; 2] = [[0, 0, 0, 0], [64, 128, 128, 63]];

/// The second vertex colour of clear glass. The last byte is the side of the pane, 0 or 1, or its edge, 2 and 3.
const CLEAR: [u8; 4] = [255, 255, 0, 0];

/// The vertex with the most area around it, among those at the spot of the first texture set that covers the most of a
/// geometry. By number of vertices the spot could be the edge of the panes, which has many small triangles.
fn widest(g: &Geometry) -> Option<usize> {
    let uvs = g.uvs.as_ref()?;
    let mut cells = BTreeMap::<(i32, i32), (f64, BTreeMap<u32, f64>)>::new();
    for t in g.indices.chunks_exact(3) {
        let p: [[f64; 3]; 3] = std::array::from_fn(|c| g.positions[t[c] as usize].map(f64::from));
        let area = long(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        for &v in t {
            let uv = uvs[v as usize];
            if area > 0.0 && uv.iter().all(|c| c.is_finite()) {
                let cell = cells.entry(((uv[0] * 32.0).floor() as i32, (uv[1] * 32.0).floor() as i32)).or_default();
                cell.0 += area;
                *cell.1.entry(v).or_default() += area;
            }
        }
    }
    // the first of two that are equal, so that the same car gives the same file
    let (_, on) = cells.into_values().reduce(|a, b| if b.0 > a.0 { b } else { a })?;
    on.into_iter().reduce(|a, b| if b.1 > a.1 { b } else { a }).map(|v| v.0 as usize)
}

/// Gives glass or lamps one vertex of the donor's for all, or None when the donor's geometry can't be read. Its sheet for
/// glass has clear and black places, and with the closest vertices a lamp's cover got those of the windscreen's black
/// edge. The first colour stays the closest one's: it has the number of the pane.
fn one_spot(r: &R, g: usize, job: usize, mesh: &Mesh) -> Option<Mesh> {
    let donor = model::geometry(r, g, 0).ok()?;
    let v = widest(&donor)?;
    let set = |k: usize| Some(donor.more_uvs.get(k - 1)?.as_ref()?[v].map(f64::from));
    let first = donor.uvs.as_ref()?[v].map(f64::from);
    let decl = r.v(r.v(g + 8)? + 0x40)?;
    let coloured = job == GLASS && r.d.get(decl + 0xD0 + 25) == Some(&4) && r.d.get(decl + 0x104 + 25) == Some(&0x1C);
    let mut out = mesh.clone();
    for v in &mut out.vertices {
        (v.uv[0], v.uv[2], v.uv[3]) = (Some(first), set(2), set(3));
        v.colours[1] = coloured.then_some(CLEAR);
    }
    Some(out)
}

/// Gives a mesh the donor's coordinates in the sets that are not the car's own. Glass and lamps take those of one vertex.
/// Paint and trim always take one for all: on paint the donor's own coordinates are those of its stickers, and would lay
/// pieces of them over the car. The one for paint is that of the donor's plain paint, where most of that agrees: a far
/// file has its wheels and trim in the same geometry. In a set the donor's vertices don't agree on, each new vertex of
/// the rest keeps that of the donor's nearest.
fn colour(r: &R, g: usize, job: usize, mesh: &Mesh) -> Mesh {
    if let Some(out) = [GLASS, LAMPS].contains(&job).then(|| one_spot(r, g, job, mesh)).flatten() {
        return out;
    }
    let plain = plain(r, g).filter(|p| job == PAINT && !p.is_empty());
    let pick = |set: usize, always: bool| {
        let agreed = plain.as_deref().and_then(|p| spot(r, g, set, Some(p))).filter(|s| s.1 > 0.5);
        agreed.or_else(|| spot(r, g, set, None).filter(|s| always || s.1 > 0.5)).map(|s| s.0)
    };
    let (base, second, third) = (pick(28, job == PAINT || job == TRIM), pick(30, job == PAINT), pick(31, job == PAINT));
    let mut out = mesh.clone();
    out.vertices.iter_mut().for_each(|v| (v.uv[0], v.uv[2], v.uv[3]) = (base, second, third));
    if job == PAINT {
        out.vertices.iter_mut().for_each(|v| (v.uv[1], v.colours) = (Some(PLAIN), PLAIN_COLOURS.map(Some)));
    }
    out
}

/// Gives each piece of trim that hangs together one panel number, and never one of the body's. With the numbers of the
/// donor's closest vertices, a corner can get 0 and the next one another number. Such a triangle has a patch in the
/// colour of the body. A piece takes the number that covers the most of it, among the closest vertices that aren't the
/// body's. The body's are 0, the donor's `tinted` ones, and those that `paint`, the first colours of the donor's paint,
/// has more of than the trim.
/// The mesh stays as it is when the donor's geometry has no such colours, or none that aren't the body's.
fn one_panel(r: &R, g: usize, tinted: &[u8], paint: &[[u8; 4]], mesh: &mut Mesh) -> Option<()> {
    let decl = r.v(r.v(g + 8)? + 0x40)?;
    let own = colours(r, g, 24).filter(|_| r.d.get(decl + 0x104 + 24) == Some(&0x1C))?;
    let share = |of: &[[u8; 4]]| {
        let mut n = [0usize; 256];
        of.iter().for_each(|c| n[c[3] as usize] += 1);
        n.map(|n| n as f64 / of.len().max(1) as f64)
    };
    let (on_paint, on_trim) = (share(paint), share(&own));
    let positions = model::geometry(r, g, 0).ok()?.positions;
    let free = |c: &[u8; 4]| c[3] != 0 && !tinted.contains(&c[3]) && on_paint[c[3] as usize] <= on_trim[c[3] as usize];
    let (points, theirs): (Vec<_>, Vec<_>) = positions.iter().zip(&own).filter(|(_, c)| free(c)).map(|(p, c)| (p.map(f64::from), *c)).unzip();
    if points.is_empty() {
        return None;
    }
    let near = Nearest::new(&points);
    let mut new: Vec<[u8; 4]> = mesh.vertices.iter().map(|v| theirs[near.find(v.position)]).collect();
    let corners = |t: &[u32; 3]| t.map(|v| mesh.vertices[v as usize].position);
    let pieces = joined(mesh.triangles.iter().map(corners));
    let mut areas = HashMap::<usize, BTreeMap<u8, f64>>::new();
    for (t, piece) in mesh.triangles.iter().zip(&pieces) {
        let [a, b, c] = corners(t);
        let area = long(cross(sub(b, a), sub(c, a)));
        t.iter().for_each(|&v| *areas.entry(*piece).or_default().entry(new[v as usize][3]).or_default() += area);
    }
    // the lowest of two that are equal, so that the same car gives the same file
    let most = |on: BTreeMap<u8, f64>| on.into_iter().reduce(|a, b| if b.1 > a.1 { b } else { a }).map_or(0, |n| n.0);
    let numbers: HashMap<usize, u8> = areas.into_iter().map(|(piece, on)| (piece, most(on))).collect();
    for (t, piece) in mesh.triangles.iter().zip(&pieces) {
        t.iter().for_each(|&v| new[v as usize][3] = numbers[piece]);
    }
    mesh.vertices.iter_mut().zip(new).for_each(|(v, c)| v.colours[0] = Some(c));
    Some(())
}

/// The donor's wheels in its far file, whose triangles are among those of the body.
fn wheels(r: &R, g: usize, bones: &[Bone]) -> Result<Mesh> {
    let g = model::geometry(r, g, 0)?;
    let on: Vec<Option<&str>> = (0..g.positions.len()).map(|v| (v < g.joints.len()).then(|| heaviest(&g, v)).and_then(|b| bones.get(b)).map(|b| b.name.as_str()).filter(|b| b.starts_with("wheel_"))).collect();
    let mut sums = vec![[0.0; 3]; g.positions.len()];
    let mut kept = Vec::new();
    for t in g.indices.chunks_exact(3) {
        let distinct = t[0] != t[1] && t[1] != t[2] && t[0] != t[2];
        if distinct && t.iter().all(|&v| on.get(v as usize).is_some_and(Option::is_some)) {
            let p: [[f64; 3]; 3] = std::array::from_fn(|c| g.positions[t[c] as usize].map(f64::from));
            let face = cross(sub(p[1], p[0]), sub(p[2], p[0]));
            t.iter().for_each(|&v| (0..3).for_each(|i| sums[v as usize][i] += face[i]));
            kept.push([t[0], t[1], t[2]]);
        }
    }
    let (mut out, mut seen) = (Mesh::default(), HashMap::new());
    for t in kept {
        let t = t.map(|v| {
            *seen.entry(v).or_insert_with(|| {
                let v = v as usize;
                let normal = unit(sums[v]).unwrap_or([1.0, 0.0, 0.0]);
                let t = across(normal);
                out.vertices.push(Vertex { position: g.positions[v].map(f64::from), normal, tangent: [t[0], t[1], t[2], 1.0], uv: [None; 4], colours: [None; 2], bone: on[v].map(str::to_string) });
                out.vertices.len() as u32 - 1
            })
        });
        out.triangles.push(t);
    }
    Ok(out)
}

/// Adds a mesh to another.
fn add(to: &mut Mesh, mesh: &Mesh) {
    let first = to.vertices.len() as u32;
    to.vertices.extend(mesh.vertices.iter().cloned());
    to.triangles.extend(mesh.triangles.iter().map(|t| t.map(|v| first + v)));
}

fn fits(meshes: &[&Mesh]) -> bool {
    meshes.iter().map(|m| m.vertices.len()).sum::<usize>() <= MOST_VERTICES && meshes.iter().map(|m| m.triangles.len()).sum::<usize>() <= MOST_TRIANGLES
}

/// What went into one geometry.
struct Put {
    job: usize,
    at: At,
    /// All it has now, with the donor's own wheels in the far file.
    mesh: Mesh,
}

/// What became of one level of the donor.
#[derive(Default)]
struct Level {
    /// The level of the car that is in it, None when the donor kept its own.
    from: Option<usize>,
    puts: Vec<Put>,
    /// Triangles of the car written, by job.
    written: [usize; 4],
    left: Vec<(String, String)>,
    /// Triangles there was no room for.
    lost: usize,
    /// The jobs that were made lighter, each with the triangles it has now and those it had.
    lighter: Vec<(usize, usize, usize)>,
    others: BTreeMap<String, usize>,
    wheels: usize,
    flat: usize,
    extras: [BTreeSet<String>; 4],
}

/// Writes one level: every job into the first of its geometries that takes it, and the rest of the level folded away.
/// `tinted` are the donor's. `blocks` stay as they are when the paint has no place, and `out.from` is None then.
fn fill(blocks: &mut Vec<u8>, virt: usize, slot: &Slot, tinted: &[u8], jobs: &[Cut; 4], out: &mut Level) -> Result<()> {
    let place = |at: At| Place { level: slot.level, model: at.0, geometry: at.1 };
    let mut new = blocks.clone();
    let mut start = 0;
    if slot.file == 2 {
        // one geometry has it all: the donor's wheels, then the paint, and the trim when there is room. The paint gets
        // its colours as in the near files. The trim gets its panel numbers, and here the paint's are among them, so only
        // 0 and the tinted ones are known to be the body's. The rest is from the donor's closest vertices
        start = 2;
        let at = slot.jobs[PAINT][0];
        let (own, body) = {
            let r = R { d: &new, virt };
            let g = geometry(&r, slot.level, at)?;
            let mut body = [PAINT, TRIM].map(|j| jobs[j].meshes.clone());
            body[PAINT].iter_mut().for_each(|m| *m = colour(&r, g, PAINT, m));
            body[TRIM].iter_mut().flat_map(|m| &mut m.vertices).for_each(|v| v.uv = [None; 4]);
            body[TRIM].iter_mut().for_each(|m| _ = one_panel(&r, g, tinted, &[], m));
            (wheels(&r, g, &bones(&r)?)?, body)
        };
        let join = |upto: usize| {
            let parts: Vec<&Mesh> = std::iter::once(&own).chain(body[..=upto].iter().flatten()).collect();
            (jobs[..=upto].iter().all(|c| c.rest == 0) && fits(&parts)).then(|| {
                let mut all = Mesh::default();
                parts.iter().for_each(|m| add(&mut all, m));
                all
            })
        };
        let mut why = "there are more triangles or vertices than fit in one geometry".to_string();
        let mut done = None;
        for upto in [TRIM, PAINT] {
            let Some(mesh) = join(upto) else { continue };
            match carwrite::write(&new, virt, place(at), &mesh, false) {
                Ok(b) => {
                    (new, done) = (b, Some(upto));
                    out.puts.push(Put { job: PAINT, at, mesh });
                    break;
                }
                Err(e) => why = format!("{e:#}"),
            }
        }
        for j in [PAINT, TRIM] {
            let n = jobs[j].rest + jobs[j].meshes.iter().map(|m| m.triangles.len()).sum::<usize>();
            if done.is_some_and(|d| j <= d) {
                out.written[j] = n;
            } else if n > 0 {
                out.lost += n;
                out.left.push((format!("{} ({n} triangles)", JOBS[j]), why.clone()));
            }
        }
    }
    // `new` has the car's paint by the time of the trim
    let paint: Vec<[u8; 4]> = {
        let r = R { d: blocks, virt };
        slot.jobs[PAINT].iter().filter_map(|&at| colours(&r, geometry(&r, slot.level, at).ok()?, 24)).flatten().collect()
    };
    for j in start..4 {
        let mut free = slot.jobs[j].to_vec();
        let (mut left, mut why) = (jobs[j].rest, "the donor has no more geometries for it".to_string());
        if j != PAINT && out.written[PAINT] == 0 && !jobs[PAINT].meshes.is_empty() {
            // this level will not be used, so the slow part can be skipped
            free.clear();
            why = "the paint has no place".to_string();
        }
        for mesh in &jobs[j].meshes {
            let (mut taken, mut failed) = (None, None);
            for (i, &at) in free.iter().enumerate() {
                let coloured = {
                    let r = R { d: &new, virt };
                    let g = geometry(&r, slot.level, at)?;
                    let mut out = colour(&r, g, j, mesh);
                    if j == TRIM {
                        one_panel(&r, g, tinted, &paint, &mut out);
                    }
                    out
                };
                match carwrite::write(&new, virt, place(at), &coloured, false) {
                    Ok(b) => {
                        new = b;
                        out.puts.push(Put { job: j, at, mesh: coloured });
                        taken = Some(i);
                        break;
                    }
                    Err(e) => {
                        failed = Some(format!("geometry {}-{}-{}: {e:#}", slot.level, at.0, at.1));
                        if e.is::<carwrite::TooLarge>() {
                            break;
                        }
                    }
                }
            }
            match taken {
                Some(i) => {
                    free.remove(i);
                    out.written[j] += mesh.triangles.len();
                }
                None => {
                    left += mesh.triangles.len();
                    why = failed.unwrap_or(why);
                }
            }
        }
        if left > 0 {
            out.lost += left;
            out.left.push((format!("{} ({left} triangles)", JOBS[j]), why));
        }
    }
    if out.puts.is_empty() || out.written[PAINT] == 0 && !jobs[PAINT].meshes.is_empty() {
        out.puts.clear();
        out.written = [0; 4];
        out.from = None;
        return Ok(());
    }
    let keep: Vec<At> = out.puts.iter().map(|p| p.at).collect();
    fold(&mut new, virt, slot.level, &keep)?;
    *blocks = new;
    Ok(())
}

/// Folds every triangle of the geometries that are not in `keep` onto one corner, so that they don't draw.
fn fold(blocks: &mut [u8], virt: usize, level: usize, keep: &[At]) -> Result<()> {
    let mut words = Vec::new();
    let r = R { d: blocks, virt };
    for (m, model) in models(&r, level)?.into_iter().enumerate() {
        for g in 0..r.u16(model + 0x36)? as usize {
            if keep.contains(&(m, g)) {
                continue;
            }
            let at = geometry(&r, level, (m, g))?;
            let data = r.v(at + 0x40).and_then(|o| r.v(o)).and_then(|o| r.p(o + 0x18)).with_context(|| format!("geometry {level}-{m}-{g} of the donor has no meshlets"))?;
            let (from, count) = (data + 12 + 16 * r.u16(data)? as usize, r.u32(data + 4)? as usize);
            ensure!(from + 4 * count <= r.d.len(), "the donor's triangles end past the file");
            words.extend((0..count).map(|i| from + 4 * i));
        }
    }
    for at in words {
        let w = blocks.get_mut(at..at + 4).context("the donor's triangles end past the file")?;
        let folded = u32::from_le_bytes([w[0], w[1], w[2], w[3]]) & !0x1F_FFFF;
        w.copy_from_slice(&folded.to_le_bytes());
    }
    Ok(())
}

/// Corners in the order that starts at the lowest number, so that lists of triangles can be compared.
pub(crate) fn turned(t: [u32; 3]) -> [u32; 3] {
    let low = (0..3).fold(0, |m, i| if t[i] < t[m] { i } else { m });
    std::array::from_fn(|i| t[(low + i) % 3])
}

/// Reads a finished file again: every triangle and vertex that was written has to be there, with its position, normal and
/// bone, and what was folded away has to be flat.
fn read_back(file: &[u8], slots: &[(&Slot, &Level)]) -> Result<()> {
    let (virt, d) = modpack::sized(file).context("it is not a sized resource")?;
    let r = R { d, virt: virt as usize };
    let bones = bones(&r)?;
    for (slot, level) in slots.iter().filter(|(_, l)| l.from.is_some()) {
        for (m, model) in models(&r, slot.level)?.into_iter().enumerate() {
            for g in 0..r.u16(model + 0x36)? as usize {
                let name = format!("geometry {}-{m}-{g}", slot.level);
                let read = model::geometry(&r, geometry(&r, slot.level, (m, g))?, 0).with_context(|| name.clone())?;
                let mut real: Vec<[u32; 3]> = read.indices.chunks_exact(3).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).map(|t| turned([t[0], t[1], t[2]])).collect();
                let Some(put) = level.puts.iter().find(|p| p.at == (m, g)) else {
                    ensure!(real.is_empty(), "{name} still has {} triangles of the donor", real.len());
                    continue;
                };
                let mut written: Vec<[u32; 3]> = put.mesh.triangles.iter().map(|&t| turned(t)).collect();
                real.sort_unstable();
                written.sort_unstable();
                ensure!(real.len() == written.len(), "{name} has {} triangles, and {} were written", real.len(), written.len());
                ensure!(real == written, "{name} has other triangles than were written");
                ensure!(read.positions.len() == put.mesh.vertices.len(), "{name} has {} vertices, and {} were written", read.positions.len(), put.mesh.vertices.len());
                for (i, v) in put.mesh.vertices.iter().enumerate() {
                    ensure!(long(sub(read.positions[i].map(f64::from), v.position)) < 0.005, "vertex {i} of {name} is not where it was put");
                    let normal = read.normals.get(i).and_then(|n| unit(n.map(f64::from))).zip(unit(v.normal));
                    ensure!(normal.is_none_or(|(a, b)| dot(a, b) > 0.99), "vertex {i} of {name} has another normal than was written");
                    // a geometry on one bone as a whole has no numbers
                    if let (Some(bone), true) = (&v.bone, i < read.joints.len()) {
                        ensure!(bones.get(heaviest(&read, i)).is_some_and(|b| b.name == *bone), "vertex {i} of {name} is not on {bone}");
                    }
                }
            }
        }
    }
    Ok(())
}

/// A finished car.
struct Done {
    /// In the order of `ENDS`.
    files: Vec<Vec<u8>>,
    /// In the order of the donor's slots.
    levels: Vec<Level>,
    fit: Fit,
    /// How far the donor's hinges are from where the car had them, in metres.
    hinges: Vec<(String, [f64; 3])>,
    /// The car's doors, bonnet and boot that the donor has none of, so they are part of the body.
    shut: Vec<String>,
    /// The radius and half the width each of the donor's wheels got, None where it keeps its own. Or why the wheels are
    /// still where the donor has them.
    wheels: Result<Sizes, String>,
    /// How far the donor's crash cage is from the new place of a wheel at most, in metres.
    cage: f64,
    plates: Plates,
}

/// The game's own number plates on the car.
struct Plates {
    /// How far each one went, None where the car has nothing to put it on. A donor without a bone for one does not have it
    /// here. Or why they are still where the donor has them.
    moved: Result<Vec<(&'static str, Option<[f64; 3]>)>, String>,
    /// How far the donor's crash cage is from the new place of one at most, in metres.
    cage: f64,
}

/// In the order of `WHEELS`.
type Sizes = [Option<[f64; 2]>; 4];

/// The sizes the donor's wheels get. A wheel of the car without collision has the size of the other one on its axle.
fn sizes(car: &yft::Body, fit: &Fit) -> Sizes {
    let own = WHEELS.map(|w| {
        let size = car.wheels.iter().find(|(n, _)| n == w)?.1.map(|c| c as f64 * fit.scale);
        // anything else is not the size of a wheel
        ((0.1..=2.0).contains(&size[0]) && (0.02..=1.0).contains(&size[1])).then_some(size)
    });
    std::array::from_fn(|i| own[i].or(own[i ^ 1]))
}

/// Puts the donor's wheels where the car has them. When one of the files does not take that, all of them stay as they are.
fn place_wheels(car: &yft::Body, fit: &Fit, files: Vec<(Vec<u8>, usize)>) -> (Vec<(Vec<u8>, usize)>, Result<Sizes, String>, f64) {
    if fit.wheels.len() != WHEELS.len() {
        return (files, Err("only a car with four wheels can have them moved".to_string()), 0.0);
    }
    let job = carwheels::Job { moves: std::array::from_fn(|i| fit.wheels[i].1.map(|c| -c)), sizes: sizes(car, fit) };
    let mut new = files.clone();
    match carwheels::place(&mut new, &job) {
        Ok(cage) => (new, Ok(job.sizes), cage),
        Err(e) => (files, Err(format!("{e:#}")), 0.0),
    }
}

/// The shader GTA V draws a number plate with.
const PLATE: &str = "vehicle_licenseplate";

/// The triangles of the car's own number plates in one of its levels, in the donor's place.
fn own_plates(car: &yft::Body, level: &[yft::BodyPart], fit: &Fit) -> Vec<Triangle> {
    let on = |p: &&yft::BodyPart| car.shaders.get(p.geometry.shader).is_some_and(|s| s.starts_with(PLATE));
    let mut out = Vec::new();
    for g in level.iter().filter(on).map(|p| &p.geometry) {
        let at = |v: u32| g.positions.get(v as usize).map(|p| fit.put(p.map(f64::from)));
        out.extend(g.indices.chunks_exact(3).filter_map(|t| Some([at(t[0])?, at(t[1])?, at(t[2])?])));
    }
    out
}

/// Puts the bones of the game's number plates where the car has its own, or on its body. When one of the files does not
/// take that, all of them stay as they are.
fn place_plates(own: &[Triangle], body: &[Triangle], files: Vec<(Vec<u8>, usize)>) -> (Vec<(Vec<u8>, usize)>, Plates) {
    let hooks = match files.first().map(|(d, virt)| carwheels::hooks(d, *virt)) {
        Some(Ok(hooks)) => hooks,
        Some(Err(e)) => return (files, Plates { moved: Err(format!("{e:#}")), cage: 0.0 }),
        None => [None; 2],
    };
    let by = carplates::steps(own, body, &hooks);
    let mut new = files.clone();
    match carwheels::plates(&mut new, by) {
        Ok(cage) => {
            let moved = (0..2).filter(|&i| hooks[i].is_some()).map(|i| (carplates::ENDS[i], by[i])).collect();
            (new, Plates { moved: Ok(moved), cage })
        }
        Err(e) => (files, Plates { moved: Err(format!("{e:#}")), cage: 0.0 }),
    }
}

/// The doors, bonnet and boot of the car that the donor has no bone for.
fn shut<V, W>(car: &HashMap<&str, V>, donor: &HashMap<&str, W>) -> Vec<String> {
    let names = ["door_dside_f", "door_pside_f", "door_dside_r", "door_pside_r", "bonnet", "boot"];
    names.into_iter().filter(|n| car.contains_key(n) && !donor.contains_key(n) && !donor.contains_key(format!("{n}_mesh").as_str())).map(str::to_string).collect()
}

/// Puts the car on the donor, whose three files are given as their blocks and the size of the virtual one.
fn convert(car: &yft::Body, hi: Option<&yft::Body>, donor: &Donor, stock: Vec<(Vec<u8>, usize)>) -> Result<Done> {
    ensure!(stock.len() == 3, "the donor has {} files, not 3", stock.len());
    let mut files = stock;
    for (f, (d, virt)) in files.iter().enumerate() {
        suits(&R { d, virt: *virt }, donor, f)?;
    }
    let all: Vec<Vec<Bone>> = files.iter().map(|(d, virt)| bones(&R { d, virt: *virt })).collect::<Result<_>>()?;
    let (from, to) = (places(&car.bones), places(&all[0]));
    let fit = fit(&from, &to)?;
    let source = |s: usize| if s == 4 { hi.map(|h| (h, &h.levels[0])) } else { Some((car, &car.levels[s])) };
    ensure!((0..5).filter_map(source).any(|(c, l)| l.iter().any(|p| c.shaders.get(p.geometry.shader).and_then(|s| job(s)) == Some(PAINT))), "none of its triangles have a paint shader");
    let mut levels = Vec::new();
    let mut used = BTreeSet::new();
    for (s, slot) in donor.slots.iter().enumerate() {
        let names = numbers(&all[slot.file]);
        let small = |n: &str| names.get(n).is_some_and(|&i| i < 256);
        let mut level = Level::default();
        // in the far file these are in the paint's geometry
        let wheels = if slot.file == 2 {
            let (d, virt) = &files[slot.file];
            let r = R { d, virt: *virt };
            Some(wheels(&r, geometry(&r, slot.level, slot.jobs[PAINT][0])?, &all[slot.file])?)
        } else {
            None
        };
        // whether these go into one geometry with the wheels. Only the far file asks for that
        let fits_with = |cuts: &[&Cut]| slot.file != 2 || fits(&wheels.iter().chain(cuts.iter().flat_map(|c| &c.meshes)).collect::<Vec<_>>());
        // the far file has the trim in the paint's geometry
        let most = |j: usize| if slot.file == 2 && j == TRIM { 1 } else { slot.jobs[j].len() };
        // the most vertices a job gets in the far file. Elsewhere it only has to fit
        let mut far = wheels.as_ref().map(|w| [0, FAR_BODY.saturating_sub(w.vertices.len()), FAR_SMALL, FAR_SMALL]);
        let room = |j: usize, far: Option<[usize; 4]>| far.map_or([most(j) * MOST_TRIANGLES.min(MOST_VERTICES); 2], |f| [MOST_TRIANGLES, f[j]]);
        let both = far.map_or(0, |f| f[TRIM]);
        // a level whose paint can't be written makes way for the next one. When none has a paint that fits, the first one
        // whose paint can be made lighter is used
        let mut order: VecDeque<(usize, bool)> = SOURCES[s].iter().map(|&k| (k, false)).collect();
        while let Some((k, less)) = order.pop_front() {
            let Some((body, parts)) = source(k).filter(|s| !s.1.is_empty()) else { continue };
            let sorted = sort(body, parts, &fit, &names, slot.shaders[LAMPS] == COVERS);
            let had = |j: usize| sorted.jobs[j].triangles.len();
            let has = |c: &Cut| c.meshes.iter().map(|m| m.triangles.len()).sum::<usize>();
            let light = |j: usize, far: Option<[usize; 4]>| lighter(&sorted.jobs[j], &small, most(j), room(j, far)).or_else(|| coarser(&sorted.jobs[j], &small, far?[j]));
            let mut made = Vec::new();
            let mut paint = cut(&sorted.jobs[PAINT], &small, most(PAINT));
            if let Some(far) = &mut far {
                let all = |c: &Cut| if c.rest == 0 { c.vertices() } else { usize::MAX };
                far[PAINT] = far_shares(both, all(&paint), all(&cut(&sorted.jobs[TRIM], &small, most(TRIM))))[0];
            }
            let heavy = far.is_some_and(|f| paint.rest > 0 || paint.vertices() > f[PAINT]);
            if less || heavy {
                match light(PAINT, far) {
                    Some(cut) => {
                        made.push((PAINT, has(&cut), had(PAINT)));
                        paint = cut;
                        // it was named as passed over the first time
                        level.left.retain(|l| l.0 != format!("level {}", SOURCE_NAMES[k]));
                    }
                    None if less => continue,
                    None => {}
                }
            }
            if let Some(far) = &mut far {
                far[TRIM] = both.saturating_sub(paint.vertices());
            }
            let full = paint.rest > 0 || !fits_with(&[&paint]);
            if full && !less {
                order.push_back((k, true));
            }
            let why = if sorted.jobs[PAINT].positions.is_empty() {
                Some("it has no paint".to_string())
            } else if paint.meshes.is_empty() {
                Some("all its paint is flat or on a wheel".to_string())
            } else if full {
                let wheels = if slot.file == 2 { ", with the donor's wheels" } else { "" };
                Some(format!("its paint has {} triangles. One geometry takes {MOST_TRIANGLES} triangles and {MOST_VERTICES} vertices{wheels}", had(PAINT)))
            } else {
                None
            };
            if let Some(why) = why {
                level.left.push((format!("level {}", SOURCE_NAMES[k]), why));
                continue;
            }
            let mut jobs: [Cut; 4] = std::array::from_fn(|j| if j == PAINT { Cut::default() } else { cut(&sorted.jobs[j], &small, most(j)) });
            jobs[PAINT] = paint;
            // what the donor has no room for would be holes, so all of it is made lighter
            for j in [TRIM, GLASS, LAMPS] {
                let whole = jobs[j].rest == 0 && far.is_none_or(|f| jobs[j].vertices() <= f[j]) && (j != TRIM || fits_with(&[&jobs[PAINT], &jobs[TRIM]]));
                if let Some(cut) = (!whole).then(|| light(j, far)).flatten() {
                    made.push((j, has(&cut), had(j)));
                    jobs[j] = cut;
                }
            }
            let mut tried = Level { from: Some(k), lighter: made, others: sorted.others, wheels: sorted.wheels, flat: sorted.flat, extras: sorted.extras, ..Level::default() };
            let (blocks, virt) = &mut files[slot.file];
            fill(blocks, *virt, slot, donor.tinted, &jobs, &mut tried).with_context(|| format!("{}{} level {}", donor.name, ENDS[slot.file], slot.level))?;
            if tried.from.is_none() {
                let why = tried.left.into_iter().find(|l| l.0.starts_with(JOBS[PAINT])).map(|l| l.1).unwrap_or_default();
                level.left.push((format!("level {}", SOURCE_NAMES[k]), format!("its paint could not be written: {why}")));
                continue;
            }
            level.left.append(&mut tried.left);
            tried.left = level.left;
            level = tried;
            break;
        }
        used.extend(level.puts.iter().flat_map(|p| &p.mesh.vertices).filter_map(|v| v.bone.clone()));
        levels.push(level);
    }
    ensure!(levels.iter().any(|l| l.from.is_some()), "nothing of it could be written: {}", levels.iter().flat_map(|l| &l.left).map(|(n, w)| format!("{n}: {w}")).collect::<Vec<_>>().join("; "));
    let shut = shut(&from, &to);
    let mut hinges = Vec::new();
    for name in &used {
        let plain = name.strip_suffix("_mesh").unwrap_or(name);
        let hinge = plain.starts_with("door_") || matches!(plain, "bonnet" | "boot" | "handlebars" | "swingarm");
        if let (true, Some(a), Some(b)) = (hinge, from.get(plain), to.get(plain).or(to.get(name.as_str()))) {
            hinges.push((plain.to_string(), sub(*b, fit.put(*a))));
        }
    }
    let sized = |files: &[(Vec<u8>, usize)]| -> Vec<Vec<u8>> { files.iter().map(|(d, virt)| carwrite::to_sized(d, *virt)).collect() };
    // the wheels move after this, as it looks for every vertex where it was put
    for (f, file) in sized(&files).iter().enumerate() {
        let slots: Vec<_> = donor.slots.iter().zip(&levels).filter(|(s, _)| s.file == f).collect();
        read_back(file, &slots).with_context(|| format!("{}{} does not read back", donor.name, ENDS[f]))?;
    }
    let (files, wheels, cage) = place_wheels(car, &fit, files);
    // the plates go on what is drawn from close by. A level can lack the plates that another one has
    let drawn = levels.iter().find_map(|l| l.from);
    let own = drawn.iter().chain(SOURCES[0]).filter_map(|&k| source(k)).map(|(c, l)| own_plates(c, l, &fit)).find(|p| !p.is_empty()).unwrap_or_default();
    let mut body = Vec::new();
    if let Some((c, l)) = drawn.and_then(source) {
        for soup in &sort(c, l, &fit, &numbers(&all[0]), false).jobs {
            body.extend(soup.triangles.iter().map(|t| t.map(|v| soup.positions[v as usize])));
        }
    }
    let (files, plates) = place_plates(&own, &body, files);
    Ok(Done { files: sized(&files), levels, fit, hinges, shut, wheels, cage, plates })
}

/// A car on this donor looks wrong for now. It still works when it is asked for, but no list offers it.
const ROUGH: &str = "stanier";
/// The one donor with doors at the back that open. A car goes on it when it has such doors, whatever its size.
pub(crate) const FOUR_DOORS: &str = "feroci";

/// The donor called `name`.
fn named(name: &str) -> Result<&'static Donor> {
    let names = || DONORS.iter().filter(|d| d.name != ROUGH).map(|d| d.name).collect::<Vec<_>>().join(", ");
    DONORS.iter().find(|d| d.name.eq_ignore_ascii_case(name)).with_context(|| format!("{name} can't be the donor. These can: {}", names()))
}

/// Stops when `name` is not a car or bike that can take a body and be the start of a new one, before anything slow is done.
pub fn check_donor(name: &str) -> Result<()> {
    let fit = || DONORS.iter().filter(|d| !d.folds);
    let names = |bike| {
        let all: Vec<_> = fit().filter(|d| d.bike == bike && d.name != ROUGH).map(|d| d.name).collect();
        let (last, rest) = all.split_last().unwrap();
        if rest.is_empty() { last.to_string() } else { format!("{} and {last}", rest.join(", ")) }
    };
    ensure!(fit().any(|d| d.name.eq_ignore_ascii_case(name)), "{name} can't be the donor of a new car. These can: {}, and {} for a motorbike", names(false), names(true));
    Ok(())
}

/// The donor to use, and why.
fn choose(car: &yft::Body, asked: Option<&str>) -> Result<(&'static Donor, String)> {
    let at = places(&car.bones);
    let bike = is_bike(&at);
    let double = named("double")?;
    if let Some(asked) = asked {
        let d = named(asked)?;
        ensure!(!bike || d.bike, "{} can't be the donor: it is a car, and this is a bike with two wheels. {} can take it", d.name, double.name);
        ensure!(bike || !d.bike, "{} can't be the donor: it is a bike, and this is not", d.name);
        return Ok((d, "you asked for it".to_string()));
    }
    let (_, base) = axles(&at, "the car")?;
    if bike {
        return Ok((double, "it is the one bike that can take a body".to_string()));
    }
    // a long car is no van, so the boxville has to be asked for
    let van = named("boxville")?;
    let off = |d: &Donor| (d.wheelbase - base).abs();
    let rear = has_rear_doors(&at);
    let d = DONORS.iter().filter(|d| !d.bike && d.name != ROUGH && d.name != van.name && rear == (d.name == FOUR_DOORS)).min_by(|a, b| off(a).total_cmp(&off(b))).unwrap();
    let mut why = if rear { "it has rear doors, and so does the car".to_string() } else { format!("its wheelbase of {:.2} m is the closest to the car's {base:.2} m", d.wheelbase) };
    if off(van) < off(d) {
        why += &format!(". If this is a van, use --donor {}", van.name);
    }
    Ok((d, why))
}

/// Reads the donor's three files out of the game.
fn stock(exe: &Exe, game: &Path, donor: &Donor) -> Result<Vec<(Vec<u8>, usize)>> {
    let levels = Archive::open(exe, &game.join("levels.rpf"))?;
    let name = name64(&format!("levels/americas/vehicles/{}", donor.archive));
    let file = format!("{}.rpf", donor.archive);
    let e = levels.entries.iter().find(|e| e.name == name && levels.is_archive(e)).with_context(|| format!("the game has no {file}"))?;
    let cars = levels.nested(exe, e, &file)?;
    (0..3)
        .map(|f| {
            let stem = format!("{}{}", donor.name, ENDS[f]);
            // files of other kinds can have the same name, so the one laid out like the car is the car
            let mut why = None;
            for e in cars.entries.iter().filter(|e| e.name == name64(&stem)) {
                let virt = e.virt as usize;
                match cars.read(exe, e).and_then(|d| {
                    ensure!(virt <= d.len(), "its virtual block is larger than the file");
                    suits(&R { d: &d, virt }, donor, f)?;
                    Ok(d)
                }) {
                    Ok(d) => return Ok((d, virt)),
                    Err(e) => why = Some(e),
                }
            }
            Err(why.unwrap_or_else(|| anyhow::anyhow!("it is not there"))).with_context(|| format!("{stem} in {file}"))
        })
        .collect()
}

/// Where the three files go, in the order of `ENDS`.
fn paths(out: &Path, name: &str, platform: &Platform) -> [PathBuf; 3] {
    ENDS.map(|end| out.join(format!("{name}{end}{}", platform.ext("ft"))))
}

fn cm(v: [f64; 3]) -> f64 {
    (long(v) * 1000.0).round() / 10.0
}

/// What will look wrong in the game, in plain words. `roof`: the car can have the donor's own roof on.
fn looks(donor: &Donor, done: &Done, roof: bool) -> Vec<String> {
    let mut out = vec![
        "the trim and the lamps each take one spot of the donor's textures, so they have no pictures of their own".to_string(),
        "badges, decals and dials are missing, and all paint has one colour".to_string(),
        match &done.wheels {
            Ok(sizes) if sizes.iter().all(Option::is_some) => "the wheels are the donor's, at the places and in the sizes of the car's own".to_string(),
            Ok(_) => "the wheels are the donor's, at the places of the car's own. The car's file has no size that fits for one or more of them, so these keep the donor's".to_string(),
            Err(_) => "the wheels are the donor's".to_string(),
        },
        format!("the collision {}is the donor's, so you can hit or walk through places where the two {} differ", if done.wheels.is_ok() { "of the body " } else { "" }, if donor.bike { "bikes" } else { "cars" }),
    ];
    if !donor.bike {
        out.push("the tail lamps stay dark or glow weakly at night. Turn signals, brake lights and reverse lights haven't been tested".to_string());
    }
    if donor.name == ROUGH {
        out.insert(0, "cars on the stanier are not right yet: on a test car in the game the windows couldn't be seen, and hits move the wheels more than on the stock car. The banshee looks better".to_string());
    }
    if (done.fit.scale - 1.0).abs() > 0.05 {
        let (what, better) = if donor.bike { ("bike", "") } else { ("car", ": a donor with a closer wheelbase keeps more of it") };
        out.push(format!("the {what} is {:.0}% of its own size, so that its wheels sit on the {}'s{better}", done.fit.scale * 100.0, donor.name));
    }
    if donor.bike {
        out.push("the rider's seat, hands and feet are in the donor's places".to_string());
    }
    let far = |list: &mut dyn Iterator<Item = (&str, [f64; 3])>| list.map(|(n, d)| format!("{n} {:.1} cm", cm(d))).collect::<Vec<_>>().join(", ");
    if let Err(why) = &done.wheels {
        let from = if donor.bike { "where the bike had them" } else { "the wheel arches" };
        out.push(format!("the wheels are off from {from}: {}. They could not be moved: {why}", far(&mut done.fit.wheels.iter().map(|w| (w.0, w.1)))));
    }
    if done.cage > carwheels::LOOSE {
        out.push(format!("after a hit a wheel can jump by up to {:.1} cm, as the donor's crash cage ends before its place", 100.0 * done.cage));
    }
    match &done.plates.moved {
        Ok(ends) if ends.is_empty() => out.push(format!("it has no number plates, as the {} has no place for one", donor.name)),
        Ok(ends) => {
            out.push("the number plates are the game's own, where the original has its plates. Where it has none they are on its body".to_string());
            for (end, _) in ends.iter().filter(|e| e.1.is_none()) {
                out.push(format!("the {end} number plate is where the {} has it, as nothing of the body is behind it", donor.name));
            }
        }
        Err(why) => out.push(format!("the number plates are where the {} has them, so they can float or be inside the body. They could not be moved: {why}", donor.name)),
    }
    if done.plates.cage > carwheels::LOOSE {
        out.push(format!("after a hit a number plate can jump by up to {:.1} cm, as the donor's crash cage ends before its place", 100.0 * done.plates.cage));
    }
    if !done.shut.is_empty() {
        out.push(format!("these stay shut, as the donor has none: {}", done.shut.join(", ")));
    }
    if !done.hinges.is_empty() {
        out.push(format!("these {} around the donor's hinges, off by: {}", if donor.bike { "turn" } else { "open" }, far(&mut done.hinges.iter().map(|h| (h.0.as_str(), h.1)))));
    }
    let drawn = |l: &Level| (0..4).filter(|&j| l.written[j] > 0).flat_map(|j| l.extras[j].iter().cloned()).collect::<Vec<_>>();
    let mut extras: Vec<String> = done.levels.iter().filter(|l| l.from.is_some()).flat_map(drawn).collect();
    extras.sort_by(|a, b| a.len().cmp(&b.len()).then(a.cmp(b)));
    extras.dedup();
    if !extras.is_empty() {
        out.push(format!("GTA V picks which extra parts a car has, and here these are always there, all at once: {}", extras.join(", ")));
    }
    if roof && donor.name == "banshee" {
        out.push("the banshee's hardtop is in files of its own (banshee_roof_stock), so a car with that roof on still shows it".to_string());
    }
    for (slot, level) in donor.slots.iter().zip(&done.levels) {
        let at = format!("level {} of {}{}", slot.level, donor.name, ENDS[slot.file]);
        let Some(from) = level.from else {
            out.push(format!("{at} still shows the donor's own body"));
            continue;
        };
        for &(j, has, had) in level.lighter.iter().filter(|l| level.written[l.0] > 0) {
            let why = if slot.file == 2 { "are too many for the far file" } else { "don't fit" };
            out.push(format!("{at}: {had} triangles of {} {why}, so it was made with {has}. That is a little rougher", JOBS[j]));
        }
        // a windscreen that goes away a few metres off is easy to see, and what could not be written is listed as left out
        for j in [GLASS, LAMPS] {
            let gone = level.written[j] == 0 && !level.left.iter().any(|l| l.0.starts_with(JOBS[j]));
            if gone && done.levels.iter().any(|l| l.written[j] > 0) {
                out.push(format!("{at} has no {}: {} of the original has none", JOBS[j], SOURCE_NAMES[from]));
            }
        }
    }
    out
}

/// What was left out of the car, each thing once.
fn left(car: &yft::Body, hi: Option<&yft::Body>, donor: &Donor, done: &Done) -> Vec<(String, String)> {
    let mut out = Vec::new();
    // the closest level has the most of these, and the others have the same kinds
    let closest = done.levels.iter().position(|l| l.from.is_some());
    for (s, (slot, level)) in donor.slots.iter().zip(&done.levels).enumerate() {
        let at = format!("{}{} level {}", donor.name, ENDS[slot.file], slot.level);
        out.extend(level.left.iter().map(|(n, w)| (format!("{at}: {n}"), w.clone())));
        if Some(s) == closest {
            let why = |s: &str| if s.starts_with(PLATE) { "the game puts its own number plates on" } else { "the donor has no place for it" };
            out.extend(level.others.iter().map(|(s, n)| (format!("{s} ({n} triangles)"), why(s).to_string())));
            if level.wheels > 0 {
                out.push((format!("the car's own wheels ({} triangles)", level.wheels), "the donor's are used".to_string()));
            }
            if level.flat > 0 {
                out.push((format!("flat triangles ({})", level.flat), "they have no area".to_string()));
            }
        }
    }
    if car.bones.iter().any(|b| b.name.starts_with("wheel_lm") || b.name.starts_with("wheel_rm")) {
        out.push(("the car's middle wheels".to_string(), "the donor has four wheels".to_string()));
    }
    let from: BTreeSet<usize> = done.levels.iter().filter_map(|l| l.from).collect();
    for k in 0..5 {
        let has = if k == 4 { hi.is_some_and(|h| !h.levels[0].is_empty()) } else { !car.levels[k].is_empty() };
        if has && !from.contains(&k) && !done.levels.iter().any(|l| l.left.iter().any(|(n, _)| *n == format!("level {}", SOURCE_NAMES[k]))) {
            out.push((format!("level {} of the car", SOURCE_NAMES[k]), "the donor has no level it is needed for".to_string()));
        }
    }
    if let Some(h) = hi {
        if h.levels[0].is_empty() {
            out.push(("the _hi.yft".to_string(), "it has no high level".to_string()));
        }
    }
    out
}

/// The largest `.yft` that is read. A car's is far smaller.
const LARGEST: u64 = 256 << 20;

fn file(p: &Path) -> Result<Vec<u8>> {
    ensure!(std::fs::metadata(p)?.len() <= LARGEST, "it is over {} MB, too large for a car", LARGEST >> 20);
    Ok(std::fs::read(p)?)
}

fn load(p: &Path) -> Result<yft::Body> {
    file(p).and_then(|d| yft::body(&d)).with_context(|| p.display().to_string())
}

/// A car's body on a donor, for a command that writes the files itself.
pub struct Made {
    /// each of the donor's files: what its name has after the car's (`_hi`, `_mid` or nothing), and the file with the new body
    pub files: Vec<(&'static str, Vec<u8>)>,
    pub looks: Vec<String>,
    pub left: Vec<(String, String)>,
    pub came: Came,
}

/// How a body came over.
#[derive(Clone, Copy, Debug)]
pub struct Came {
    /// how big it is now, 1.0 for its own size
    pub size: f64,
    /// the part of its triangles there was no room for, seen from close up: 0.0 for none
    pub lost: f64,
}

/// The part of the closest level's triangles there was no room for.
fn lost(levels: &[Level]) -> f64 {
    levels.iter().find(|l| l.from.is_some()).map_or(0.0, |l| l.lost as f64 / (l.lost + l.written.iter().sum::<usize>()).max(1) as f64)
}

/// What `vicerpf gta5 body` makes of `yft` and its `_hi.yft`, for a car that never has the donor's own roof on.
pub fn make(exe: &Exe, yft: &Path, hi: Option<&Path>, donor: &str, game: &Path) -> Result<Made> {
    let (car, more) = (load(yft)?, hi.map(load).transpose()?);
    let (donor, _) = choose(&car, Some(donor))?;
    let done = convert(&car, more.as_ref(), donor, stock(exe, game, donor)?).with_context(|| yft.display().to_string())?;
    let (looks, left) = (looks(donor, &done, false), left(&car, more.as_ref(), donor, &done));
    let came = Came { size: done.fit.scale, lost: lost(&done.levels) };
    Ok(Made { came, files: ENDS.into_iter().zip(done.files).collect(), looks, left })
}

/// `vicerpf gta5 body`: writes the three files, and says how well the car fits and what was left out.
#[allow(clippy::too_many_arguments)]
pub fn print(exe: &Exe, yft: &Path, hi: Option<&Path>, donor: Option<&str>, game: &Path, name: Option<&str>, out: &Path, json: bool) -> Result<()> {
    crate::mcp::out_allowed(game, out)?;
    let (car, more) = (load(yft)?, hi.map(load).transpose()?);
    let (donor, why) = choose(&car, donor).with_context(|| yft.display().to_string())?;
    let name = name.unwrap_or(donor.name);
    // Windows takes these for devices, with any ending
    let device = matches!(name, "con" | "prn" | "aux" | "nul") || name.len() == 4 && (name.starts_with("com") || name.starts_with("lpt")) && name.as_bytes()[3].is_ascii_digit();
    ensure!(!device, "{name} can't be the name of a car: Windows keeps it for a device");
    ensure!(!name.is_empty() && name.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_')), "{name} can't be the name of a car: use small letters, digits and _");
    let paths = paths(out, name, exe.platform);
    for p in &paths {
        ensure!(!p.exists(), "{} is there already: give another folder", p.display());
    }
    let done = convert(&car, more.as_ref(), donor, stock(exe, game, donor)?).with_context(|| yft.display().to_string())?;
    let (looks, left) = (looks(donor, &done, true), left(&car, more.as_ref(), donor, &done));
    let (sizes, to): (Vec<usize>, Vec<&Path>) = (done.files.iter().map(Vec::len).collect(), paths.iter().map(|p| p.as_path()).collect());
    let files: Vec<(&Path, Vec<u8>)> = to.into_iter().zip(done.files).collect();
    ydr::write_new(&files)?;

    let level = |slot: &Slot, l: &Level| -> Value {
        let far = if l.written[TRIM] > 0 { "paint, trim and the donor's wheels" } else { "paint and the donor's wheels" };
        let geometries: Vec<Value> = l.puts.iter().map(|p| json!({"job": if slot.file == 2 && p.job == PAINT { far } else { JOBS[p.job] }, "geometry": format!("{}-{}-{}", slot.level, p.at.0, p.at.1), "vertices": p.mesh.vertices.len(), "triangles": p.mesh.triangles.len()})).collect();
        json!({"level": slot.level, "from": l.from.map(|f| SOURCE_NAMES[f]), "triangles": JOBS.iter().zip(l.written).map(|(j, n)| (j.to_string(), json!(n))).collect::<serde_json::Map<_, _>>(), "geometries": geometries})
    };
    if json {
        let list: Vec<Value> = (0..3)
            .map(|f| {
                let levels: Vec<Value> = donor.slots.iter().zip(&done.levels).filter(|(s, _)| s.file == f).map(|(s, l)| level(s, l)).collect();
                json!({"path": paths[f].display().to_string(), "bytes": sizes[f], "levels": levels})
            })
            .collect();
        let off = |n: &str, d: [f64; 3]| json!({"name": n, "off_cm": cm(d), "off": d});
        // how far each wheel is from the car's own place now, and the size it got
        let wheel = |i: usize| -> Value {
            let (name, was) = done.fit.wheels[i];
            let mut out = off(name, if done.wheels.is_ok() { [0.0; 3] } else { was });
            if let Some([radius, half]) = done.wheels.as_ref().ok().and_then(|s| s[i]) {
                (out["radius"], out["width"]) = (json!(radius), json!(2.0 * half));
            }
            out
        };
        let value = json!({
            "donor": donor.name,
            "why": why,
            "scale": done.fit.scale,
            "moved": done.fit.shift,
            "wheels": (0..done.fit.wheels.len()).map(wheel).collect::<Vec<_>>(),
            "hinges": done.hinges.iter().map(|(n, d)| off(n, *d)).collect::<Vec<_>>(),
            // how far each number plate went from the donor's place, null where it stayed
            "plates": done.plates.moved.iter().flatten().map(|(n, by)| json!({"name": n, "moved": by})).collect::<Vec<_>>(),
            "files": list,
            "will_look_wrong": looks,
            "left_out": left.iter().map(|(n, w)| json!({"name": n, "why": w})).collect::<Vec<_>>(),
            "needs_metadata": name != donor.name,
        });
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    println!("donor: {} ({why})", donor.name);
    println!("size: {:.3} of the original, moved by {}", done.fit.scale, done.fit.shift.map(|c| format!("{c:.3}")).join(", "));
    for f in 0..3 {
        println!("{}  {} bytes", paths[f].display(), sizes[f]);
        for (s, l) in donor.slots.iter().zip(&done.levels).filter(|(s, _)| s.file == f) {
            match l.from {
                Some(from) => println!("  level {} from {}: {}", s.level, SOURCE_NAMES[from], JOBS.iter().zip(l.written).filter(|(_, n)| *n > 0).map(|(j, n)| format!("{j} {n} triangles")).collect::<Vec<_>>().join(", ")),
                None => println!("  level {} is still the donor's own", s.level),
            }
        }
    }
    looks.iter().for_each(|l| println!("will look wrong: {l}"));
    left.iter().for_each(|(n, w)| println!("left out: {n}: {w}"));
    if name != donor.name {
        println!("the files have a new name, so the game needs metadata for {name}: vicerpf did not write any");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carwrite::tests::{cuboid, jointed, DRAWABLE, JOINTED};
    use crate::farthin;

    fn bone(name: &str, parent: Option<usize>, translation: [f32; 3]) -> Bone {
        Bone { name: name.to_string(), hash: 0, parent, translation, rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3], inverse_bind: [0.0; 16] }
    }

    /// The bones of a car whose axles are at `front` and `rear`, `wide` apart from the middle.
    fn chassis(front: f32, rear: f32, wide: f32) -> Vec<Bone> {
        let mut out = vec![bone("chassis", None, [0.0; 3])];
        out.extend([("wheel_lf", -wide, front), ("wheel_rf", wide, front), ("wheel_lr", -wide, rear), ("wheel_rr", wide, rear)].map(|(n, x, y)| bone(n, Some(0), [x, y, 0.25])));
        out
    }

    fn part(shader: usize, joint: u16, positions: Vec<[f32; 3]>, indices: Vec<u32>, second: Option<Vec<[f32; 2]>>) -> yft::BodyPart {
        let n = positions.len();
        let geometry = Geometry { uvs: Some(vec![[0.5; 2]; n]), more_uvs: Vec::new(), normals: vec![[0.0, 0.0, 1.0]; n], indices, shader, joints: vec![[joint, 0, 0, 0, 0, 0, 0, 0]; n], weights: vec![[255, 0, 0, 0, 0, 0, 0, 0]; n], positions };
        yft::BodyPart { geometry, second }
    }

    fn bare() -> Plates {
        Plates { moved: Ok(Vec::new()), cage: 0.0 }
    }

    const SQUARE: [[f32; 3]; 4] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];

    #[test]
    fn the_files_have_the_games_names() {
        let names = paths(Path::new("stream"), "banshee", vicerpf_core::platform::by_letter(b'z').unwrap());
        assert_eq!(names, ["banshee_hi.zft", "banshee_mid.zft", "banshee.zft"].map(|n| Path::new("stream").join(n)));
    }

    #[test]
    fn a_car_lands_on_the_wheels() {
        let (a, b) = (chassis(2.0, -1.0, 0.8), chassis(1.5, -1.2, 0.9));
        let f = fit(&places(&a), &places(&b)).unwrap();
        assert!((f.scale - 0.9).abs() < 1e-6);
        // the axles are right, and the wheels are only off to the sides
        for (name, off) in &f.wheels {
            assert!((off[0].abs() - 0.18).abs() < 1e-6 && off[1].abs() < 1e-6 && off[2].abs() < 1e-6, "{name} {off:?}");
        }
        assert!(fit(&places(&a[..4]), &places(&b)).is_err());
        assert!(fit(&places(&chassis(-1.0, 2.0, 0.8)), &places(&b)).is_err());
    }

    /// The bones of a bike, whose front wheel is on the fork.
    fn frame(front: f32, rear: f32) -> Vec<Bone> {
        vec![
            bone("chassis", None, [0.0; 3]),
            bone("handlebars", Some(0), [0.0, front - 0.25, 0.5]),
            bone("forks_l", Some(1), [0.0, 0.125, -0.25]),
            bone("wheel_lf", Some(2), [0.0, 0.125, -0.25]),
            bone("swingarm", Some(0), [0.0, rear + 0.5, 0.0]),
            bone("wheel_lr", Some(4), [0.0, -0.5, 0.0]),
        ]
    }

    #[test]
    fn a_bike_lands_on_two_wheels() {
        let (a, b) = (frame(0.75, -0.5), frame(0.8, -0.7));
        let f = fit(&places(&a), &places(&b)).unwrap();
        assert!((f.scale - 1.2).abs() < 1e-6, "{}", f.scale);
        assert_eq!(f.wheels.iter().map(|w| w.0).collect::<Vec<_>>(), ["wheel_lf", "wheel_lr"]);
        assert!(f.wheels.iter().all(|w| long(w.1) < 1e-6), "{:?}", f.wheels);
        // a bike and a car don't go on each other
        let car = chassis(1.3, -1.3, 0.8);
        for (a, b) in [(&a, &car), (&car, &a)] {
            let e = format!("{:#}", fit(&places(a), &places(b)).err().unwrap());
            assert!(e.contains("2 wheels") || e.contains("has 2"), "{e}");
        }
        // and one wheel is not a bike
        assert!(fit(&places(&a[..5]), &places(&b)).is_err());
    }

    #[test]
    fn steering_parts_find_the_donors() {
        let mut bike = frame(0.75, -0.5);
        bike.extend([("extra_9", 1), ("engine", 0), ("bolt", 4), ("brakelight_l", 0)].map(|(n, p)| bone(n, Some(p), [0.0; 3])));
        let names = ["chassis", "bodyshell", "handlebars", "handlebars_mesh", "forks_l", "wheel_lf", "swingarm_mesh", "wheel_lr", "taillight_l"];
        let donor: HashMap<&str, usize> = names.iter().enumerate().map(|(i, n)| (*n, i)).collect();
        let homes: Vec<String> = (0..bike.len()).map(|i| home(&bike, i, &donor)).collect();
        assert_eq!(homes, ["bodyshell", "handlebars_mesh", "forks_l", "wheel_lf", "swingarm_mesh", "wheel_lr", "handlebars_mesh", "bodyshell", "swingarm_mesh", "taillight_l"]);
    }

    #[test]
    fn a_bone_is_moved_by_its_parents() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let mut bones = vec![bone("a", None, [1.0, 0.0, 0.0]), bone("b", Some(0), [1.0, 0.0, 0.0])];
        bones[0].rotation = [0.0, 0.0, half, half];
        let at = places(&bones)["b"];
        assert!(long(sub(at, [1.0, 1.0, 0.0])) < 1e-6, "{at:?}");
        // of two bones with one name the first counts
        bones.push(bone("b", None, [9.0; 3]));
        assert!(long(sub(places(&bones)["b"], [1.0, 1.0, 0.0])) < 1e-6);
        // a list of parents that goes round ends
        bones[0].parent = Some(1);
        places(&bones);
        home(&bones, 0, &HashMap::new());
    }

    #[test]
    fn bones_find_the_donors() {
        let car = [bone("chassis", None, [0.0; 3]), bone("bonnet", Some(0), [0.0; 3]), bone("misc_a", Some(1), [0.0; 3]), bone("boot", Some(0), [0.0; 3]), bone("extra_1", Some(0), [0.0; 3])];
        let names = ["chassis", "bodyshell", "bonnet", "bonnet_mesh", "boot", "headlight_l", "headlight_l_glass"];
        let donor: HashMap<&str, usize> = names.iter().enumerate().map(|(i, n)| (*n, i)).collect();
        let homes: Vec<String> = (0..5).map(|i| home(&car, i, &donor)).collect();
        assert_eq!(homes, ["bodyshell", "bonnet_mesh", "bonnet_mesh", "boot", "bodyshell"]);
        assert_eq!(lens("headlight_l".to_string(), &donor), "headlight_l_glass");
        assert_eq!(lens("boot".to_string(), &donor), "boot");
        let donor = HashMap::from([("taillight_l", 0), ("taillight_glass_l", 1), ("taillight_r", 2), ("glass", 3)]);
        for (name, bone) in [("taillight_l", "taillight_glass_l"), ("taillight_r", "taillight_r"), ("bodyshell", "bodyshell")] {
            assert_eq!(lens(name.to_string(), &donor), bone);
        }
    }

    #[test]
    fn the_donor_is_picked_by_doors_and_wheelbase() {
        let car = |bones| yft::Body { bones, shaders: Vec::new(), levels: Default::default(), wheels: Vec::new() };
        let pick = |bones, asked| choose(&car(bones), asked).map(|d| d.0.name);
        assert_eq!(pick(chassis(1.3, -1.3, 0.8), None).unwrap(), "banshee");
        assert_eq!(pick(chassis(1.4, -1.4, 0.8), None).unwrap(), "zion2");
        // one with a door at the back on each side goes on the feroci, whatever its size, and no other car does
        let doors = |half: f32, names: &[&str]| {
            let mut bones = chassis(half, -half, 0.8);
            bones.extend(names.iter().map(|n| bone(n, Some(0), [0.0; 3])));
            bones
        };
        let four = |half| doors(half, &["door_dside_r", "door_pside_r"]);
        assert_eq!([1.3, 1.41, 1.44].map(|half| pick(four(half), None).unwrap()), ["feroci"; 3]);
        assert_eq!(pick(doors(1.41, &["door_dside_r"]), None).unwrap(), "zion2");
        assert_eq!(pick(chassis(1.41, -1.41, 0.8), None).unwrap(), "zion2");
        assert_eq!(pick(four(1.3), Some("banshee")).unwrap(), "banshee");
        // the stanier only when it is asked for, also for a car with its wheelbase
        assert_eq!(pick(four(1.44), Some("stanier")).unwrap(), "stanier");
        // a long car may be a van, and only its owner knows
        let (d, why) = choose(&car(chassis(1.8, -1.8, 0.8)), None).unwrap();
        assert!(d.name == "zion2" && why.ends_with("If this is a van, use --donor boxville"), "{why}");
        assert_eq!(pick(four(1.8), Some("boxville")).unwrap(), "boxville");
        assert_eq!(pick(chassis(1.4, -1.4, 0.8), Some("banshee")).unwrap(), "banshee");
        let e = format!("{:#}", pick(chassis(1.4, -1.4, 0.8), Some("cheetah")).unwrap_err());
        assert!(e.ends_with("These can: banshee, zion2, feroci, boxville, double"), "{e}");
        // two wheels go on the bike, and nothing else does
        assert_eq!(pick(frame(0.75, -0.5), None).unwrap(), "double");
        assert_eq!(pick(frame(0.75, -0.5), Some("Double")).unwrap(), "double");
        let e = format!("{:#}", pick(frame(0.75, -0.5), Some("banshee")).unwrap_err());
        assert!(e.contains("banshee can't be the donor: it is a car") && e.ends_with("double can take it"), "{e}");
        let e = format!("{:#}", pick(chassis(1.4, -1.4, 0.8), Some("double")).unwrap_err());
        assert!(e.contains("double can't be the donor: it is a bike"), "{e}");
        // a new car takes no donor with a folding roof
        for name in ["cheetah", "zion2"] {
            let e = format!("{:#}", check_donor(name).unwrap_err());
            assert!(e.contains(name) && e.ends_with("These can: banshee, feroci and boxville, and double for a motorbike"), "{e}");
        }
        assert!(["banshee", "Feroci", "Stanier", "boxville", "double"].iter().all(|d| check_donor(d).is_ok()));
    }

    #[test]
    fn the_wheels_say_what_it_is() {
        let of = |names: &[&str]| {
            let at = |n: &str| if n.starts_with("wheel_") { [if n.contains("_l") { -0.75 } else { 0.75 }, if n.ends_with('f') { 1.5 } else { -1.25 }, 0.25] } else { [0.0; 3] };
            let mut bones = vec![("chassis", -1, [0.0; 3])];
            bones.extend(names.iter().map(|n| (*n, 0, at(n))));
            by_wheels(&yft::tests::only_bones(&bones)).unwrap()
        };
        let and = |more: &[&'static str]| of(&[&WHEELS[..], more].concat());
        let car = |rear| Some(Wheels::Car { base: 2.75, rear });
        assert_eq!(and(&["bonnet"]), car(false));
        assert_eq!(and(&["door_dside_r", "door_pside_r"]), car(true));
        assert_eq!(and(&["door_dside_r"]), car(false));
        assert_eq!(of(&TWO_WHEELS), Some(Wheels::Bike));
        assert_eq!(of(&["wheel_lf", "wheel_lr", "handlebars"]), Some(Wheels::Bike));
        assert_eq!(of(&["wheel_lf", "wheel_lr", "pedal_l"]), Some(Wheels::Other));
        for more in ["wheel_lm1", "wheel_rm", "handlebars", "rotor_main", "prop_1", "elevator_l"] {
            assert_eq!(and(&[more]), Some(Wheels::Other), "{more}");
        }
        // a trailer, and three wheels
        assert_eq!(of(&["wheel_lr", "wheel_rr"]), Some(Wheels::Other));
        assert_eq!(of(&["wheel_lf", "wheel_lr", "wheel_rr"]), Some(Wheels::Other));
        // a tuning part has the car's name for its own bone at most
        assert_eq!(of(&["bumper_f"]), None);
        assert!(by_wheels(b"RSC7").is_err());
    }

    #[test]
    fn the_nearest_of_the_donors_is_picked() {
        let pick = |base| closest(base, &["banshee", "boxville"]);
        assert_eq!([1.9, 2.75, 3.0, 3.25, 4.5].map(pick), [Some("banshee"), Some("banshee"), Some("banshee"), Some("boxville"), Some("boxville")]);
        assert_eq!(closest(2.75, &[]), None);
    }

    /// The size is looked at first: the whole file would go into memory.
    #[test]
    fn a_huge_yft_is_not_read() {
        let p = std::env::temp_dir().join(format!("vicerpf-carbody-huge-{}.yft", std::process::id()));
        let f = std::fs::File::create(&p).unwrap();
        f.set_len(LARGEST + 1).unwrap();
        drop(f);
        let e = format!("{:#}", load(&p).err().unwrap());
        std::fs::write(&p, b"x").unwrap();
        let small = format!("{:#}", load(&p).err().unwrap());
        let _ = std::fs::remove_file(&p);
        assert!(e.contains("over 256 MB") && e.contains("carbody-huge"), "{e}");
        assert!(!small.contains("over 256 MB"), "{small}");
    }

    #[test]
    fn triangles_go_to_their_jobs() {
        let mut bones = chassis(1.3, -1.3, 0.8);
        bones.push(bone("door_dside_f", Some(0), [0.0; 3]));
        let shaders = ["vehicle_paint1", "vehicle_mesh", "vehicle_badges", "vehicle_vehglass"].map(str::to_string).to_vec();
        let square = || SQUARE.to_vec();
        // the last corner is on the line of the first two
        let line = || SQUARE.into_iter().chain([[0.5, 0.0, 0.0]]).collect();
        let level = vec![
            part(0, 5, line(), vec![0, 1, 2, 0, 2, 3, 1, 1, 2, 0, 1, 4], None),
            part(1, 1, square(), vec![0, 1, 2], None),
            part(1, 0, square(), vec![0, 1, 2], None),
            part(2, 0, square(), vec![0, 1, 2, 0, 2, 3], None),
            part(9, 0, square(), vec![0, 1, 2], None),
        ];
        let car = yft::Body { bones, shaders, levels: Default::default(), wheels: Vec::new() };
        let donor: HashMap<&str, usize> = [("bodyshell", 0), ("door_dside_f", 1)].into();
        let still = Fit { scale: 2.0, shift: [1.0, 0.0, 0.0], wheels: Vec::new() };
        let s = sort(&car, &level, &still, &donor, false);
        assert_eq!(s.jobs.iter().map(|j| j.triangles.len()).collect::<Vec<_>>(), [2, 1, 0, 0]);
        assert_eq!((s.wheels, s.flat), (1, 2));
        assert_eq!(s.others.into_iter().collect::<Vec<_>>(), [("no shader".to_string(), 1), ("vehicle_badges".to_string(), 2)]);
        assert_eq!(s.jobs[PAINT].names, ["door_dside_f"]);
        assert_eq!(s.jobs[PAINT].positions[2], [3.0, 2.0, 0.0]);
        assert!(s.extras.iter().all(BTreeSet::is_empty));
    }

    /// Without the solid middle of a rear lamp, one looks through the lamp into the car.
    #[test]
    fn solid_lamp_parts_go_to_the_trim_and_dials_dont() {
        let shaders = ["vehicle_dash_emissive_opaque", "vehicle_dash_emissive", "vehicle_lightsemissive"].map(str::to_string).to_vec();
        let level = vec![
            part(0, 0, SQUARE.to_vec(), vec![0, 1, 2, 0, 2, 3], None),
            part(1, 0, SQUARE.to_vec(), vec![0, 1, 2], None),
            part(2, 0, SQUARE.to_vec(), vec![0, 1, 2], None),
        ];
        let car = yft::Body { bones: chassis(1.3, -1.3, 0.8), shaders, levels: Default::default(), wheels: Vec::new() };
        let donor: HashMap<&str, usize> = [("bodyshell", 0)].into();
        let s = sort(&car, &level, &Fit { scale: 1.0, shift: [0.0; 3], wheels: Vec::new() }, &donor, false);
        assert_eq!(s.jobs.iter().map(|j| j.triangles.len()).collect::<Vec<_>>(), [0, 2, 0, 1]);
        assert_eq!(s.others.into_iter().collect::<Vec<_>>(), [("vehicle_dash_emissive".to_string(), 1)]);
    }

    /// Some cars draw their panes with vehicle_mesh from the second level on.
    #[test]
    fn panes_in_a_trim_shader_go_to_the_glass() {
        let mut bones = chassis(1.3, -1.3, 0.8);
        let at = bones.len() as u16;
        bones.push(bone("windscreen", Some(0), [0.0; 3]));
        let shaders = ["vehicle_paint1", "vehicle_mesh"].map(str::to_string).to_vec();
        // the first four corners are on the pane, the others on the chassis
        let mut mixed = part(1, at, [SQUARE, SQUARE].concat(), vec![0, 1, 2, 0, 2, 3, 4, 5, 6], None);
        mixed.geometry.joints[4..].fill([0; 8]);
        let level = vec![mixed, part(0, at, SQUARE.to_vec(), vec![0, 1, 2], None)];
        let car = yft::Body { bones, shaders, levels: Default::default(), wheels: Vec::new() };
        let donor: HashMap<&str, usize> = [("bodyshell", 0), ("windscreen", 1)].into();
        let s = sort(&car, &level, &Fit { scale: 1.0, shift: [0.0; 3], wheels: Vec::new() }, &donor, false);
        assert_eq!(s.jobs.iter().map(|j| j.triangles.len()).collect::<Vec<_>>(), [1, 1, 2, 0]);
        let on = |j: usize| s.jobs[j].triangles.iter().flatten().map(|&v| s.jobs[j].names[s.jobs[j].bones[v as usize] as usize].as_str()).collect::<Vec<_>>();
        assert!(on(GLASS).iter().all(|n| *n == "windscreen") && on(TRIM).iter().all(|n| *n == "bodyshell"));
    }

    /// A part under a wheel's bone is the wheel's, and the extra parts are named by the job they are in.
    #[test]
    fn wheel_parts_and_extras_are_known_by_their_parents() {
        let mut bones = chassis(1.3, -1.3, 0.8);
        bones.extend([("wheelmesh_lf", 1), ("caliper", 1), ("extra_2", 0), ("bolt", 7), ("extra_10", 0), ("extra_light", 0)].map(|(n, p)| bone(n, Some(p), [0.0; 3])));
        let shaders = ["vehicle_paint1", "vehicle_mesh"].map(str::to_string).to_vec();
        let one = |shader, joint| part(shader, joint, SQUARE.to_vec(), vec![0, 1, 2], None);
        let level = [one(0, 5), one(0, 6), one(0, 0), one(0, 8), one(1, 9), one(1, 10)];
        let car = yft::Body { bones, shaders, levels: Default::default(), wheels: Vec::new() };
        let donor: HashMap<&str, usize> = [("bodyshell", 0), ("wheel_lf", 1)].into();
        let s = sort(&car, &level, &Fit { scale: 1.0, shift: [0.0; 3], wheels: Vec::new() }, &donor, false);
        assert_eq!((s.wheels, s.jobs[PAINT].triangles.len(), s.jobs[TRIM].triangles.len()), (2, 2, 2));
        assert!(s.extras[PAINT].iter().eq(["extra_2"]) && s.extras[TRIM].iter().eq(["extra_10"]));
        // only the jobs that were written are drawn
        let line = |written| {
            let levels = vec![Level { from: Some(0), written, extras: s.extras.clone(), ..Level::default() }];
            let done = Done { files: Vec::new(), levels, fit: Fit { scale: 1.0, shift: [0.0; 3], wheels: Vec::new() }, hinges: Vec::new(), shut: Vec::new(), wheels: Ok([None; 4]), cage: 0.0, plates: bare() };
            looks(&DONORS[1], &done, true).into_iter().find(|l| l.contains("extra parts"))
        };
        let mut both = [0; 4];
        (both[PAINT], both[TRIM]) = (2, 2);
        assert!(line(both).unwrap().ends_with(": extra_2, extra_10"));
        both[TRIM] = 0;
        assert!(line(both).unwrap().ends_with(": extra_2"));
        assert!(line([0; 4]).is_none());
        // a car on the stanier says first that it looks wrong
        let first = |d| {
            let done = Done { files: Vec::new(), levels: Vec::new(), fit: Fit { scale: 1.0, shift: [0.0; 3], wheels: Vec::new() }, hinges: Vec::new(), shut: Vec::new(), wheels: Ok([None; 4]), cage: 0.0, plates: bare() };
            looks(d, &done, false).swap_remove(0)
        };
        assert!(first(named("stanier").unwrap()).starts_with("cars on the stanier are not right yet"));
        assert!(!first(&DONORS[0]).contains("stanier"));
        // doors the donor has none of are named, whoever picked it
        let shut = shut(&["door_dside_f", "door_dside_r", "bonnet", "boot"].map(|n| (n, 0)).into(), &["door_dside_f", "boot_mesh", "bonnet"].map(|n| (n, 0)).into());
        let done = Done { files: Vec::new(), levels: Vec::new(), fit: Fit { scale: 1.0, shift: [0.0; 3], wheels: Vec::new() }, hinges: Vec::new(), shut, wheels: Ok([None; 4]), cage: 0.0, plates: bare() };
        assert!(looks(&DONORS[0], &done, false).iter().any(|l| l == "these stay shut, as the donor has none: door_dside_r"));
        // a car made much smaller or larger says so
        let sized = |scale| {
            let done = Done { files: Vec::new(), levels: Vec::new(), fit: Fit { scale, shift: [0.0; 3], wheels: Vec::new() }, hinges: Vec::new(), shut: Vec::new(), wheels: Ok([None; 4]), cage: 0.0, plates: bare() };
            looks(&DONORS[0], &done, false).into_iter().find(|l| l.contains("its own size"))
        };
        assert!(sized(0.774).unwrap().starts_with("the car is 77% of its own size") && sized(1.04).is_none());
    }

    /// A lower level of the original can be without glass, and then the windscreen goes away farther off.
    #[test]
    fn a_level_without_glass_is_named() {
        let level = |from, glass, left: &[&str]| Level { from: Some(from), written: [9, 9, glass, 9], left: left.iter().map(|n| (n.to_string(), String::new())).collect(), ..Level::default() };
        let levels = vec![level(4, 5, &[]), level(1, 5, &[]), level(2, 0, &[]), level(2, 0, &["glass (5 triangles)"])];
        let done = Done { files: Vec::new(), levels, fit: Fit { scale: 1.0, shift: [0.0; 3], wheels: Vec::new() }, hinges: Vec::new(), shut: Vec::new(), wheels: Ok([None; 4]), cage: 0.0, plates: bare() };
        let gone: Vec<String> = looks(named("double").unwrap(), &done, true).into_iter().filter(|l| l.starts_with("level ") && l.contains("has no")).collect();
        assert_eq!(gone, ["level 1 of double_mid has no glass: low of the original has none"]);
    }

    #[test]
    fn wheels_get_the_cars_sizes() {
        let mut car = yft::Body { bones: Vec::new(), shaders: Vec::new(), levels: Default::default(), wheels: Vec::new() };
        let twice = Fit { scale: 2.0, shift: [0.0; 3], wheels: Vec::new() };
        assert_eq!(sizes(&car, &twice), [None; 4]);
        car.wheels = [("wheel_rf", [0.25, 0.125]), ("wheel_lr", [0.375, 0.25]), ("wheel_rr", [f32::NAN, 0.25])].map(|(n, s)| (n.to_string(), s)).to_vec();
        // the left front one has none, and the right rear one can't be a wheel's
        assert_eq!(sizes(&car, &twice), [[0.5, 0.25], [0.5, 0.25], [0.75, 0.5], [0.75, 0.5]].map(Some));
        car.wheels.truncate(1);
        assert_eq!(sizes(&car, &twice), [Some([0.5, 0.25]), Some([0.5, 0.25]), None, None]);
    }

    /// When one file does not take the new places, the others don't get them either.
    #[test]
    fn wheels_move_in_every_file_or_in_none() {
        let car = yft::Body { bones: Vec::new(), shaders: Vec::new(), levels: Default::default(), wheels: vec![("wheel_lf".to_string(), [0.3, 0.1])] };
        let fit = Fit { scale: 1.0, shift: [0.0; 3], wheels: WHEELS.map(|w| (w, [0.05, 0.0, 0.0])).to_vec() };
        let stock = || vec![carwheels::tests::car(); 2];
        let (new, got, cage) = place_wheels(&car, &fit, stock());
        assert!(cage < 1e-4);
        assert!(got.as_ref().unwrap()[..2].iter().all(Option::is_some) && got.as_ref().unwrap()[2..].iter().all(Option::is_none));
        assert!(new[0].0 == new[1].0 && new[0].0 != stock()[0].0);
        // the wheel was 5 cm to the right of the car's, so it goes to the left
        let x = |files: &[(Vec<u8>, usize)]| places(&bones(&R { d: &files[0].0, virt: files[0].1 }).unwrap())["wheel_lf"][0];
        assert!((x(&new) - x(&stock()) + 0.05).abs() < 1e-6);
        // 1.5 m to the right is half a metre past the end of the crash cage
        let long = Fit { scale: 1.0, shift: [0.0; 3], wheels: WHEELS.iter().zip([0.0, 0.0, 0.0, -1.5]).map(|(&w, x)| (w, [x, 0.0, 0.0])).collect() };
        let (_, _, cage) = place_wheels(&car, &long, stock());
        assert!((cage - 0.5).abs() < 1e-3, "{cage}");
        let mut bad = stock();
        // the second file has no bone that carries the left front wheel
        carwheels::tests::loose(&mut bad[1].0);
        let (new, why, _) = place_wheels(&car, &fit, bad.clone());
        assert!(new == bad);
        assert!(why.as_ref().unwrap_err().contains("no bone over wheel_lf that is only that wheel's"));
        let said = |wheels, cage| looks(&DONORS[1], &Done { files: Vec::new(), levels: Vec::new(), fit: Fit { scale: 1.0, shift: [0.0; 3], wheels: WHEELS.map(|w| (w, [0.05, 0.0, 0.0])).to_vec() }, hinges: Vec::new(), shut: Vec::new(), wheels, cage, plates: bare() }, true).join("\n");
        let text = said(why, 0.0);
        assert!(text.contains("wheel_lf 5.0 cm") && text.contains("could not be moved: the donor has no bone over wheel_lf"), "{text}");
        let text = said(got, 0.0);
        assert!(!text.contains("off from the wheel arches") && text.contains("these keep the donor's"), "{text}");
        let text = said(Ok([Some([0.3, 0.1]); 4]), 0.002);
        assert!(text.contains("in the sizes of the car's own") && !text.contains("after a hit"), "{text}");
        assert!(said(Ok([None; 4]), 0.05).contains("after a hit a wheel can jump by up to 5.0 cm"));
    }

    /// A bike has two wheels, and they stay the donor's.
    #[test]
    fn a_bikes_wheels_stay() {
        let bike = yft::Body { bones: Vec::new(), shaders: Vec::new(), levels: Default::default(), wheels: vec![("wheel_lf".to_string(), [0.3, 0.1])] };
        let two = || Fit { scale: 1.0, shift: [0.0; 3], wheels: TWO_WHEELS.map(|w| (w, [0.0, 0.0, 0.02])).to_vec() };
        let stock = vec![carwheels::tests::car()];
        let (files, wheels, cage) = place_wheels(&bike, &two(), stock.clone());
        assert!(files == stock && wheels.is_err());
        let text = looks(named("double").unwrap(), &Done { files: Vec::new(), levels: Vec::new(), fit: two(), hinges: Vec::new(), shut: Vec::new(), wheels, cage, plates: bare() }, true).join("\n");
        assert!(text.contains("off from where the bike had them: wheel_lf 2.0 cm, wheel_lr 2.0 cm. They could not be moved") && text.contains("two bikes differ"), "{text}");
    }

    /// The plates go where the car has its own, and what could not be done is said.
    #[test]
    fn plates_go_to_the_cars_own() {
        let mut stock = carwheels::tests::plated(false);
        carwheels::tests::straight(&mut stock.0);
        let hooks = carwheels::hooks(&stock.0, stock.1).unwrap().map(Option::unwrap);
        assert!(hooks[0].axes[1][1] < -0.99 && hooks[1].axes[1][1] > 0.99, "{hooks:?}");
        let files = || vec![stock.clone(), stock.clone()];
        // a plate of the car 10 cm outside each of the donor's
        let sheet = |h: &carplates::Hook| {
            let [x, y, z] = h.at;
            let y = y + 0.1 * h.axes[1][1];
            [[-0.15, -0.07], [0.15, -0.07], [0.15, 0.07], [-0.15, 0.07]].map(|[a, b]| [(x + a) as f32, y as f32, (z + b) as f32])
        };
        let shaders = ["vehicle_paint1", "vehicle_licenseplate"].map(str::to_string).to_vec();
        let car = yft::Body { bones: chassis(1.3, -1.3, 0.8), shaders, levels: Default::default(), wheels: Vec::new() };
        let still = Fit { scale: 1.0, shift: [0.0; 3], wheels: Vec::new() };
        let mut level: Vec<_> = hooks.iter().map(|h| part(1, 0, sheet(h).to_vec(), vec![0, 1, 2, 0, 2, 3], None)).collect();
        level.push(part(0, 0, SQUARE.to_vec(), vec![0, 1, 2], None));
        // a corner that is not there takes its triangle with it
        level.push(part(1, 0, SQUARE.to_vec(), vec![0, 1, 9], None));
        let own = own_plates(&car, &level, &still);
        assert_eq!(own.len(), 4);
        let (new, plates) = place_plates(&own, &[], files());
        let by = plates.moved.as_ref().unwrap();
        assert!(by.len() == 2 && by[0].0 == "rear" && by[1].0 == "front");
        for (i, (_, by)) in by.iter().enumerate() {
            let by = by.unwrap();
            assert!((by[1] - hooks[i].axes[1][1] * 0.102).abs() < 1e-6 && by[0].abs() < 1e-6 && by[2].abs() < 1e-6, "{by:?}");
            for (d, virt) in &new {
                assert!(long(sub(sub(carwheels::hooks(d, *virt).unwrap()[i].unwrap().at, hooks[i].at), by)) < 1e-6);
            }
        }
        // without a plate and without a body they stay
        let (same, none) = place_plates(&[], &[], files());
        assert!(same == files() && none.moved.as_ref().unwrap().iter().all(|e| e.1.is_none()));
        // when one file does not take it, the others don't get it either
        let bad = vec![stock.clone(), carwheels::tests::car()];
        let (same, why) = place_plates(&own, &[], bad.clone());
        assert!(same == bad && why.moved.is_err());
        let said = |plates| looks(&DONORS[0], &Done { files: Vec::new(), levels: Vec::new(), fit: Fit { scale: 1.0, shift: [0.0; 3], wheels: Vec::new() }, hinges: Vec::new(), shut: Vec::new(), wheels: Ok([None; 4]), cage: 0.0, plates }, false).join("\n");
        let text = said(why);
        assert!(text.contains("the number plates are where the banshee has them") && text.contains("could not be moved: the donor's files"), "{text}");
        let text = said(none);
        assert!(text.contains("the rear number plate is where the banshee has it") && text.contains("the front number plate is where"), "{text}");
        assert!(said(bare()).contains("it has no number plates, as the banshee has no place for one"));
        let text = said(plates);
        assert!(text.contains("the number plates are the game's own") && !text.contains("number plate is where") && !text.contains("can jump"), "{text}");
        assert!(said(Plates { moved: Ok(Vec::new()), cage: 0.05 }).contains("a number plate can jump by up to 5.0 cm"));
    }

    fn soup(uvs: Vec<[f64; 2]>) -> Soup {
        Soup { positions: SQUARE.map(|p| p.map(f64::from)).to_vec(), normals: vec![[0.0, 0.0, 1.0]; 4], uvs, bones: vec![0; 4], names: vec!["bodyshell".to_string()], triangles: vec![[0, 1, 2], [0, 2, 3]] }
    }

    #[test]
    fn tangents_follow_the_coordinates() {
        let cut = |uvs| super::cut(&soup(uvs), &|_| true, 1).meshes;
        let plain = cut(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        assert_eq!((plain.len(), plain[0].vertices.len(), plain[0].triangles.len()), (1, 4, 2));
        for v in &plain[0].vertices {
            assert!((v.tangent[0] - 1.0).abs() < 1e-9 && v.tangent[3] == -1.0, "{:?}", v.tangent);
        }
        let mirrored = cut(vec![[1.0, 0.0], [0.0, 0.0], [0.0, 1.0], [1.0, 1.0]]);
        assert!(mirrored[0].vertices.iter().all(|v| (v.tangent[0] + 1.0).abs() < 1e-9 && v.tangent[3] == 1.0));
        // with no coordinates each triangle gets a place by the side it looks to: this one looks up
        for v in &cut(vec![[0.0; 2]; 4])[0].vertices {
            let uv = v.uv[1].unwrap();
            assert!(uv[0] > 2.0 / 3.0 && uv[0] < 1.0 && uv[1] > 0.5 && uv[1] < 1.0, "{uv:?}");
            assert!((v.tangent[0] - 1.0).abs() < 1e-9);
        }
    }

    #[test]
    fn a_long_job_is_cut_and_loses_nothing() {
        let n = MOST_TRIANGLES + 10;
        let mut s = soup(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        s.triangles = vec![[0, 1, 2]; n];
        // a bone with a large number goes first
        s.names.push("far_bone".to_string());
        (0..3).for_each(|v| {
            s.positions.push(s.positions[v]);
            s.normals.push(s.normals[v]);
            s.uvs.push(s.uvs[v]);
            s.bones.push(1);
        });
        s.triangles.push([4, 5, 6]);
        let small = |name: &str| name != "far_bone";
        let Cut { meshes, rest } = cut(&s, &small, 2);
        assert_eq!(rest, 0);
        assert_eq!(meshes.iter().map(|m| m.triangles.len()).collect::<Vec<_>>(), [MOST_TRIANGLES, 11]);
        assert_eq!(meshes[0].vertices[0].bone.as_deref(), Some("far_bone"));
        assert!(meshes[1].vertices.iter().all(|v| v.bone.as_deref() == Some("bodyshell")));
        // with room for fewer meshes the rest is counted
        let one = cut(&s, &small, 1);
        assert_eq!((one.meshes.len(), one.meshes[0].triangles.len(), one.rest), (1, MOST_TRIANGLES, 11));
        let none = cut(&s, &small, 0);
        assert_eq!((none.meshes.len(), none.rest), (0, n + 1));
        let empty = cut(&Soup::default(), &|_| true, 1);
        assert_eq!((empty.meshes.len(), empty.rest), (0, 0));
    }

    /// What doesn't fit gets fewer triangles, and no holes.
    #[test]
    fn a_job_too_large_is_made_lighter_and_stays_closed() {
        let sheet = thin::tests::sheet(20).shape;
        let half = sheet.vertices.len() / 2;
        let s = Soup {
            positions: sheet.vertices.iter().map(|v| v.position).collect(),
            normals: sheet.vertices.iter().map(|v| v.normal).collect(),
            uvs: sheet.vertices.iter().map(|v| v.uv[0].unwrap()).collect(),
            bones: (0..sheet.vertices.len()).map(|v| (v >= half) as u16).collect(),
            names: ["bodyshell", "door_dside_f"].map(str::to_string).to_vec(),
            triangles: sheet.triangles,
        };
        assert_eq!(s.triangles.len(), 800);
        let Cut { meshes, rest } = lighter(&s, &|_| true, 1, [400; 2]).unwrap();
        let mesh = &meshes[0];
        assert!(rest == 0 && meshes.len() == 1 && mesh.triangles.len() <= 400 && mesh.vertices.len() <= 400);
        assert!(mesh.triangles.len() > 300, "{}", mesh.triangles.len());
        let mut area = 0.0;
        for t in &mesh.triangles {
            let v = t.map(|v| &mesh.vertices[v as usize]);
            let face = cross(sub(v[1].position, v[0].position), sub(v[2].position, v[0].position));
            assert!(face[2] > 0.0, "a triangle turned over");
            area += face[2] / 2.0;
            assert!(v[0].bone == v[1].bone && v[1].bone == v[2].bone);
        }
        assert!((area - 1.0).abs() < 1e-6, "{area}");
        // each half still has its own part of the picture
        for v in &mesh.vertices {
            let right = v.bone.as_deref() == Some("door_dside_f");
            let uv = v.uv[1].unwrap();
            assert!((uv[0] - v.position[0] * 0.4 - if right { 0.2 } else { 0.0 }).abs() < 1e-9 && (uv[1] - v.position[1]).abs() < 1e-9, "{uv:?}");
        }
        // there is no room at all, or too little for any shape
        assert!(lighter(&s, &|_| true, 0, [400; 2]).is_none() && lighter(&s, &|_| true, 1, [0; 2]).is_none() && lighter(&s, &|_| true, 1, [1; 2]).is_none());
        // and triangles that draw nothing don't become a job that fits
        let mut s = soup(vec![[0.0; 2]; 4]);
        s.triangles = vec![[0, 0, 1]; 500];
        assert!(lighter(&s, &|_| true, 1, [400; 2]).is_none());
    }

    /// A net of many small pieces, each with its own part of the picture, can only get small when they don't stay apart.
    #[test]
    fn a_far_job_of_small_pieces_gets_small_too() {
        let whole = farthin::tests::sheet(61, 0.01);
        let of = |v: &u32| *v as usize;
        let all = || whole.triangles.iter().flatten().map(of);
        let s = Soup {
            positions: all().map(|v| whole.positions[v]).collect(),
            normals: all().map(|v| whole.normals[v]).collect(),
            // no two triangles share a corner of the picture
            uvs: all().enumerate().map(|(i, v)| whole.uvs[v].map(|c| c + (i / 3) as f64)).collect(),
            bones: all().map(|v| (v % 61 >= 30) as u16).collect(),
            names: ["bodyshell", "door_dside_f"].map(str::to_string).to_vec(),
            triangles: (0..whole.triangles.len() as u32).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect(),
        };
        assert_eq!(s.positions.len(), 21_600);
        assert!(lighter(&s, &|_| true, 1, [MOST_TRIANGLES, 600]).is_none());
        let cut = coarser(&s, &|_| true, 600).unwrap();
        assert!(cut.rest == 0 && cut.meshes.len() == 1 && (300..=600).contains(&cut.vertices()), "{}", cut.vertices());
        let area: f64 = cut.meshes[0].triangles.iter().map(|t| t.map(|v| cut.meshes[0].vertices[v as usize].position)).map(|p| 0.5 * long(cross(sub(p[1], p[0]), sub(p[2], p[0])))).sum();
        assert!((area - 0.36).abs() < 1e-6, "{area}");
        // there is no room, or nothing would be left
        assert!(coarser(&s, &|_| true, 0).is_none() && coarser(&farthin::tests::sheet(40, 1e-6), &|_| true, 100).is_none());
    }

    #[test]
    fn the_far_file_shares_its_room() {
        // all fits, so nothing gets smaller
        assert_eq!(far_shares(9000, 5000, 3000), [5000, 4000]);
        // the trim keeps a third next to a heavy paint, and all it needs when that is less
        assert_eq!(far_shares(9000, 50_000, 40_000), [6000, 3000]);
        assert_eq!(far_shares(9000, usize::MAX, 1000), [8000, 1000]);
        // a heavy trim gets what a small paint leaves, as on a bike
        assert_eq!(far_shares(9000, 1000, usize::MAX), [1000, 8000]);
        assert_eq!(far_shares(0, 10, 10), [0, 0]);
    }

    /// A donor with one model of two geometries, whose second one takes the paint.
    const ONE: Slot = Slot { file: 0, level: 0, jobs: [&[(0, 1)], &[], &[], &[]], shaders: [7, 0, 0, 0] };

    /// The writer's small file, with a group of two shaders in a place nothing uses.
    fn donor() -> Vec<u8> {
        let mut d = jointed(2, 4);
        let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        let v = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        put(DRAWABLE + 0x10, &v(0xE00));
        put(0xE10, &v(0xE40));
        put(0xE18, &2u16.to_le_bytes());
        put(0xE40, &v(0xE60));
        put(0xE48, &v(0xE68));
        put(0xE60, &5u32.to_le_bytes());
        put(0xE68, &7u32.to_le_bytes());
        put(0x140, &v(0xE80));
        put(0xE82, &1u16.to_le_bytes());
        // and the second colour stream of paint, in the second geometry
        put(0x900 + 4 * 25, &0xF0u32.to_le_bytes());
        put(0x900 + 0xD0 + 25, &[4]);
        put(0x900 + 0x104 + 25, &[0x1C]);
        put(JOINTED + 0x200 + 4 * 9, &(0x78u32 << 8 | 0x26).to_le_bytes());
        d
    }

    fn on(mut mesh: Mesh, bone: &str) -> Mesh {
        mesh.vertices.iter_mut().for_each(|v| v.bone = Some(bone.to_string()));
        mesh
    }

    #[test]
    fn a_level_is_filled_and_the_rest_folded() {
        let stock = donor();
        let (mut blocks, mut level) = (stock.clone(), Level { from: Some(0), ..Level::default() });
        let mesh = on(cuboid([-0.5; 3], [0.5; 3]), "door_a");
        let n = mesh.triangles.len();
        let cut = |meshes: Vec<Mesh>, rest: usize| Cut { meshes, rest };
        fill(&mut blocks, JOINTED, &ONE, &[], &[cut(vec![mesh.clone()], 0), Cut::default(), Cut::default(), Cut::default()], &mut level).unwrap();
        assert_eq!((level.written, level.puts.len(), level.left.len()), ([n, 0, 0, 0], 1, 0));
        let file = carwrite::to_sized(&blocks, JOINTED);
        read_back(&file, &[(&ONE, &level)]).unwrap();
        // nor is it with a vertex in another place, on another bone or with another normal, or a triangle turned over
        let changes: [(fn(&mut Mesh), &str); 4] = [
            (|m| m.vertices[3].position[0] += 0.01, "not where it was put"),
            (|m| m.vertices[3].bone = Some("door_b".to_string()), "is not on door_b"),
            (|m| m.vertices[3].normal = m.vertices[3].normal.map(|c| -c), "another normal"),
            (|m| m.triangles[2].swap(0, 1), "other triangles"),
        ];
        for (change, says) in changes {
            let mut mesh = level.puts[0].mesh.clone();
            change(&mut mesh);
            let other = Level { from: Some(0), puts: vec![Put { job: PAINT, at: (0, 1), mesh }], ..Level::default() };
            let e = format!("{:#}", read_back(&file, &[(&ONE, &other)]).unwrap_err());
            assert!(e.contains(says), "{e}");
        }
        // the donor's own file is not what was written
        assert!(read_back(&carwrite::to_sized(&stock, JOINTED), &[(&ONE, &level)]).is_err());
        // a job with no place is named, and the donor's level stays when it is the paint
        let mut level = Level { from: Some(0), ..Level::default() };
        let mut same = stock.clone();
        fill(&mut same, JOINTED, &ONE, &[], &[cut(vec![on(mesh.clone(), "no such bone")], 0), Cut::default(), cut(vec![mesh], 5), Cut::default()], &mut level).unwrap();
        assert!(same == stock && level.from.is_none() && level.puts.is_empty());
        assert_eq!(level.left.iter().map(|l| l.0.clone()).collect::<Vec<_>>(), [format!("paint ({n} triangles)"), format!("glass ({} triangles)", n + 5)]);
    }

    /// The panel numbers of the donor's four vertices in the second geometry, which are the corners of a square.
    fn panels(numbers: [u8; 4]) -> Vec<u8> {
        let mut d = donor();
        let at = {
            let r = R { d: &d, virt: JOINTED };
            r.p(r.v(geometry(&r, 0, (0, 1)).unwrap() + 8).unwrap() + 0x18).unwrap() + r.u32(0x900 + 4 * 24).unwrap() as usize
        };
        numbers.into_iter().enumerate().for_each(|(i, n)| d[at + 4 * i..][..4].copy_from_slice(&[10 + i as u8, 20, 30, n]));
        d
    }

    /// Stock trim has 0 on some corners. With those of the closest vertices, a triangle had a patch of the body's colour.
    #[test]
    fn a_piece_of_trim_has_one_panel_number() {
        let with = |numbers: [u8; 4], tinted: &[u8], paint: &[u8], mesh: &Mesh| {
            let d = panels(numbers);
            let r = R { d: &d, virt: JOINTED };
            let paint: Vec<[u8; 4]> = paint.iter().map(|&n| [0, 0, 0, n]).collect();
            let mut out = mesh.clone();
            let done = one_panel(&r, geometry(&r, 0, (0, 1)).unwrap(), tinted, &paint, &mut out).is_some();
            assert!(out.vertices.iter().all(|v| v.colours[0].is_some() == done && v.colours[1].is_none()));
            out.vertices.iter().filter_map(|v| v.colours[0]).collect::<Vec<_>>()
        };
        let given = |numbers: [u8; 4], paint: &[u8], mesh: &Mesh| with(numbers, &[], paint, mesh);
        let last = |c: Vec<[u8; 4]>| c.iter().map(|c| c[3]).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>();
        // corners at 0,0 and 1,0 and 1,1 and 0,1. The box is over all of them
        let whole = cuboid([0.0; 3], [1.0, 1.0, 0.125]);
        assert_eq!(last(given([0, 9, 0, 0], &[], &whole)), [9]);
        // the first three bytes stay those of the closest vertex that counts
        let mut kinds: Vec<_> = given([0, 9, 9, 0], &[], &whole);
        kinds.sort();
        kinds.dedup();
        assert_eq!(kinds, [[11, 20, 30, 9], [12, 20, 30, 9]]);
        // the one with the most area, and the lowest of two that are equal
        assert_eq!(last(given([8, 9, 9, 9], &[], &whole)), [9]);
        assert_eq!(last(given([9, 8, 8, 9], &[], &whole)), [8]);
        // a number that the paint has more of is the body's too, and one that it has less of is not
        assert_eq!(last(given([3, 3, 3, 9], &[3], &whole)), [9]);
        assert_eq!(last(given([3, 3, 3, 9], &[3, 0], &whole)), [3]);
        // the donor's tinted ones are out, also where they have the most area
        assert_eq!(last(with([3, 3, 3, 9], &[], &[], &whole)), [3]);
        assert_eq!(last(with([3, 3, 3, 9], &[3, 4], &[], &whole)), [9]);
        assert!(with([3, 3, 4, 0], &[3, 4], &[], &whole).is_empty());
        // with nothing left, all stays as it was
        assert!(given([0; 4], &[], &whole).is_empty() && given([3, 3, 3, 0], &[3], &whole).is_empty());
        // two pieces that don't touch have their own. The sides of a box share no vertices, only places
        let mut two = cuboid([0.0; 3], [0.2; 3]);
        add(&mut two, &cuboid([0.8, 0.0, 0.0], [1.0, 0.2, 0.2]));
        let has = given([7, 9, 0, 0], &[], &two);
        assert!(has[..24].iter().all(|c| c[3] == 7) && has[24..].iter().all(|c| c[3] == 9), "{has:?}");
        // a donor with other bytes there is left alone
        let mut d = panels([0, 9, 9, 9]);
        d[0x900 + 0x104 + 24] = 0x1E;
        let r = R { d: &d, virt: JOINTED };
        assert!(one_panel(&r, geometry(&r, 0, (0, 1)).unwrap(), &[], &[], &mut whole.clone()).is_none());
    }

    /// The trim of a near file is compared with the donor's paint, not with that of the car. A tinted number is left out.
    #[test]
    fn the_trim_that_is_written_has_one_panel_number() {
        let slot = Slot { file: 0, level: 0, jobs: [&[], &[(0, 1)], &[], &[]], shaders: [0, 7, 0, 0] };
        let mesh = on(cuboid([0.0; 3], [1.0, 1.0, 0.1]), "door_a");
        let (mut blocks, mut level) = (panels([0, 9, 3, 3]), Level { from: Some(0), ..Level::default() });
        fill(&mut blocks, JOINTED, &slot, &[3], &[Cut::default(), Cut { meshes: vec![mesh], rest: 0 }, Cut::default(), Cut::default()], &mut level).unwrap();
        assert_eq!(level.written[TRIM], 12);
        let r = R { d: &blocks, virt: JOINTED };
        let has = colours(&r, geometry(&r, 0, (0, 1)).unwrap(), 24).unwrap();
        assert!(!has.is_empty() && has.iter().all(|c| *c == [11, 20, 30, 9]), "{has:?}");
    }

    /// The far file has one geometry for all of it. Its paint is as plain as in the near files, and the donor's wheels
    /// and the trim keep what the donor has, but the trim has no 0 for its panel, and no tinted number.
    #[test]
    fn the_paint_of_the_far_file_is_plain_too() {
        let far = Slot { file: 2, ..ONE };
        let mesh = on(cuboid([-0.5; 3], [0.5; 3]), "door_b");
        let one = || Cut { meshes: vec![mesh.clone()], rest: 0 };
        let mut stock = donor();
        // the second bone is a wheel, and the first triangle is on it
        stock[0xB90..][..9].copy_from_slice(b"wheel_lf\0");
        let numbered = panels([3, 9, 0, 0]);
        stock[JOINTED..].copy_from_slice(&numbered[JOINTED..]);
        let (mut blocks, mut level) = (stock, Level { from: Some(0), ..Level::default() });
        fill(&mut blocks, JOINTED, &far, &[3], &[one(), one(), Cut::default(), Cut::default()], &mut level).unwrap();
        assert!(level.left.is_empty() && level.puts.len() == 1, "{:?}", level.left);
        let (all, n) = (&level.puts[0].mesh.vertices, mesh.vertices.len());
        let (wheel, rest) = all.split_at(all.len() - 2 * n);
        let (paint, trim) = rest.split_at(n);
        assert!(wheel.len() == 3 && wheel.iter().all(|v| v.bone.as_deref() == Some("wheel_lf")));
        assert!(paint.iter().all(|v| v.uv[1] == Some(PLAIN) && v.colours == PLAIN_COLOURS.map(Some)));
        assert!(wheel.iter().chain(trim).all(|v| v.uv == [None; 4] && v.colours[1].is_none()));
        assert!(wheel.iter().all(|v| v.colours[0].is_none()) && trim.iter().all(|v| v.colours[0] == Some([11, 20, 30, 9])));
        // and that is what the file has
        let r = R { d: &blocks, virt: JOINTED };
        let g = geometry(&r, 0, (0, 1)).unwrap();
        let (vb, decl) = (r.v(g + 8).unwrap(), 0x900);
        for (k, plain) in PLAIN_COLOURS.into_iter().enumerate() {
            let at = r.p(vb + 0x18).unwrap() + r.u32(decl + 4 * (24 + k)).unwrap() as usize;
            for (i, v) in all.iter().enumerate() {
                let has = &blocks[at + 4 * i..][..4];
                assert!(v.colours[k].map_or(has != plain, |c| has == c), "{k} {i} {has:?}");
            }
        }
    }

    /// A bike with more paint than any geometry takes, and no lower level, is whole in every file.
    #[test]
    fn a_body_with_too_many_triangles_is_made_lighter() {
        let mut stock = donor();
        let mut put = |o: usize, b: &[u8]| stock[o..o + b.len()].copy_from_slice(b);
        for (i, (name, y)) in [("bodyshell", 0.0f32), ("wheel_lf", 1.0), ("wheel_lr", -1.0)].into_iter().enumerate() {
            put(0xB80 + 0x10 * i, format!("{name}\0").as_bytes());
            let bone = carwrite::tests::VIRT + 0x50 * i;
            for (k, c) in [0.0, 0.0, 0.0, 1.0, 0.0, y, 0.0, 0.0, 1.0, 1.0, 1.0].into_iter().enumerate() {
                put(bone + 4 * k, &f32::to_le_bytes(c));
            }
        }
        let slot = |file| Slot { file, ..ONE };
        let bike = Donor { name: "made_up", archive: "", folds: false, bike: true, wheelbase: 2.0, tinted: &[], slots: [slot(0), slot(1), slot(1), slot(2)] };
        let sheet = |shader, n| {
            let mesh = thin::tests::sheet(n).shape;
            part(shader, 0, mesh.vertices.iter().map(|v| v.position.map(|c| c as f32)).collect(), mesh.triangles.into_iter().flatten().collect(), None)
        };
        let mut car = yft::Body { bones: frame(1.0, -1.0), shaders: ["vehicle_paint1", "vehicle_mesh"].map(str::to_string).to_vec(), levels: Default::default(), wheels: Vec::new() };
        car.levels[0] = vec![sheet(0, 182), sheet(1, 152)];
        let done = convert(&car, None, &bike, vec![(stock, JOINTED); 3]).unwrap();
        assert_eq!(done.levels.len(), 4);
        for level in &done.levels {
            assert!(level.from == Some(0) && level.lighter[0] == (PAINT, level.written[PAINT], 66_248), "{:?}", level.lighter);
            // the level was passed over at first, and that is not said any more
            assert!(level.left.iter().all(|l| l.0.starts_with("trim")), "{:?}", level.left);
        }
        assert!(done.levels[..3].iter().all(|l| (MOST_TRIANGLES * 8 / 10..=MOST_TRIANGLES).contains(&l.written[PAINT])));
        // this donor has a place for the trim only in the far file, beside the paint
        let far = &done.levels[3];
        assert!(far.left.is_empty() && far.lost == 0 && far.lighter[1] == (TRIM, far.written[TRIM], 46_208), "{:?} {:?}", far.left, far.lighter);
        // the far file is as small as a stock one, and the trim has its third
        let vertices: usize = far.puts.iter().map(|p| p.mesh.vertices.len()).sum();
        assert!((FAR_BODY * 8 / 10..=FAR_BODY).contains(&vertices), "{vertices}");
        assert!(far.written[PAINT] > far.written[TRIM] && far.written[TRIM] > FAR_BODY / 4, "{:?}", far.written);
        let text = looks(&bike, &done, true).join("\n");
        assert!(text.contains(&format!("46208 triangles of trim are too many for the far file, so it was made with {}. That is a little rougher", far.written[TRIM])), "{text}");
    }

    /// The reason is that of the triangles left out, not of a geometry that was passed over on the way.
    #[test]
    fn the_reason_belongs_to_what_was_left_out() {
        let two = Slot { file: 0, level: 0, jobs: [&[(0, 0), (0, 1)], &[], &[], &[]], shaders: [5, 0, 0, 0] };
        let mesh = on(cuboid([-0.5; 3], [0.5; 3]), "door_a");
        let mut level = Level { from: Some(0), ..Level::default() };
        fill(&mut donor(), JOINTED, &two, &[], &[Cut { meshes: vec![mesh], rest: 5 }, Cut::default(), Cut::default(), Cut::default()], &mut level).unwrap();
        // the first geometry can't have it
        assert_eq!(level.puts[0].at, (0, 1));
        assert_eq!(level.left, [("paint (5 triangles)".to_string(), "the donor has no more geometries for it".to_string())]);
        // 12 of the box are in it. A level the donor kept doesn't count, nor do the ones after the closest
        assert_eq!((level.written[PAINT], level.lost), (12, 5));
        let far = Level { from: Some(1), lost: 9, ..Level::default() };
        assert_eq!(lost(&[Level { lost: 3, ..Level::default() }, level, far]), 5.0 / 17.0);
        assert_eq!((lost(&[]), lost(&[Level { from: Some(0), ..Level::default() }])), (0.0, 0.0));
    }

    /// A mesh too large for any geometry is tried once.
    #[test]
    fn a_mesh_too_large_is_not_tried_again() {
        let two = Slot { file: 0, level: 0, jobs: [&[(0, 1), (0, 0)], &[], &[], &[]], shaders: [7, 0, 0, 0] };
        let mut mesh = on(cuboid([-0.5; 3], [0.5; 3]), "door_a");
        mesh.triangles = mesh.triangles.iter().copied().cycle().take(65_536).collect();
        let e = carwrite::write(&donor(), JOINTED, Place { level: 0, model: 0, geometry: 1 }, &mesh, false).unwrap_err();
        assert!(e.is::<carwrite::TooLarge>(), "{e:#}");
        let mut level = Level { from: Some(0), ..Level::default() };
        fill(&mut donor(), JOINTED, &two, &[], &[Cut { meshes: vec![mesh], rest: 0 }, Cut::default(), Cut::default(), Cut::default()], &mut level).unwrap();
        assert!(level.from.is_none() && level.left[0].1.starts_with("geometry 0-0-1: 65536 triangles"), "{:?}", level.left);
    }

    #[test]
    fn another_shader_is_refused() {
        let d = donor();
        let r = R { d: &d, virt: JOINTED };
        assert_eq!((shader(&r, 0, (0, 0)).unwrap(), shader(&r, 0, (0, 1)).unwrap()), (5, 7));
        assert!(shader(&r, 0, (0, 2)).is_err() && shader(&r, 1, (0, 0)).is_err() && shader(&r, 0, (1, 0)).is_err());
        let e = format!("{:#}", suits(&r, &DONORS[0], 2).unwrap_err());
        assert!(e.contains("banshee") && e.contains("00000005"), "{e}");
    }

    /// Paint takes one point of each set even when the donor's vertices don't agree on any. With their own they would
    /// show pieces of the donor's stickers.
    #[test]
    fn paint_takes_one_point_of_every_set() {
        const VIRT: usize = 0x400;
        let (vb, decl) = (0x40, 0x80);
        let v = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        // four vertices with the sets 28, 30 and 31, all on other points but for the first `same`. With `plain` they also
        // have the two colours, and only those vertices have the ones of plain paint.
        let file = |same: usize, plain: Option<&[usize]>| {
            let mut d = vec![0u8; VIRT + 0x100];
            let mut put = |at: usize, b: &[u8]| d[at..at + b.len()].copy_from_slice(b);
            put(8, &v(vb));
            put(vb + 0x18, &0x6000_0000u64.to_le_bytes());
            put(vb + 0x40, &v(decl));
            put(decl + 0x138, &(4u32 << 10).to_le_bytes());
            for (k, set) in [28, 30, 31].into_iter().enumerate() {
                put(decl + 4 * set, &(16 * k as u32).to_le_bytes());
                put(decl + 0xD0 + set, &[4]);
                for i in 0..4 {
                    let at = if i < same { 1 } else { i as i16 + 2 };
                    put(VIRT + 16 * k + 4 * i, &[at * 1024, k as i16 * 1024].map(i16::to_le_bytes).concat());
                }
            }
            for (k, set) in [24, 25].into_iter().enumerate().filter(|_| plain.is_some()) {
                put(decl + 4 * set, &(48 + 16 * k as u32).to_le_bytes());
                put(decl + 0xD0 + set, &[4]);
                // the others are each plain in one of the two only
                (0..4).for_each(|i| put(VIRT + 48 + 16 * k + 4 * i, &if plain.is_some_and(|p| p.contains(&i)) || i % 2 == k { PLAIN_COLOURS[k] } else { [9; 4] }));
            }
            d
        };
        let mesh = Mesh { vertices: vec![Vertex { uv: [None, Some([0.3; 2]), None, None], ..cuboid([0.0; 3], [1.0; 3]).vertices[0].clone() }; 3], triangles: vec![[0, 1, 2]] };
        let sets = |d: &[u8], job: usize| {
            let out = colour(&R { d, virt: VIRT }, 0, job, &mesh);
            let paint = job == PAINT;
            let own = if paint { PLAIN } else { [0.3; 2] };
            assert!(out.vertices.iter().all(|v| v.uv == out.vertices[0].uv && v.uv[1] == Some(own)));
            assert!(out.vertices.iter().all(|v| v.colours == if paint { PLAIN_COLOURS.map(Some) } else { [None; 2] }));
            [0, 2, 3].map(|k| out.vertices[0].uv[k])
        };
        let (apart, agreed) = (file(0, None), file(3, None));
        let first = |x: f64| [0.0, 0.125, 0.25].map(|y| Some([x, y]));
        assert_eq!(sets(&apart, PAINT), first(0.25));
        assert_eq!(sets(&apart, TRIM), [Some([0.25, 0.0]), None, None]);
        assert_eq!(sets(&apart, GLASS), [None; 3]);
        // most of them agree: that is the point for every job
        (0..4).for_each(|job| assert_eq!(sets(&agreed, job), first(0.125), "{job}"));
        // paint takes the point of the plain paint, also when most of the others agree on another. With none it's as before.
        let (one, none) = (file(3, Some(&[3])), file(3, Some(&[])));
        assert_eq!((sets(&one, PAINT), sets(&one, TRIM)), (first(0.625), first(0.125)));
        assert_eq!(sets(&none, PAINT), first(0.125));
        // plain paint that doesn't agree on a point doesn't choose one
        assert_eq!(sets(&file(2, Some(&[2, 3])), PAINT), first(0.125));
    }

    /// The spot is the one with the most area, also when more vertices are at another.
    #[test]
    fn glass_takes_the_widest_spot() {
        let pane = |at: f32, size: f32, uv: [f32; 2]| ([[at, 0.0, 0.0], [at + size, 0.0, 0.0], [at, size, 0.0]], uv);
        // one large triangle, and an edge of many small ones on the black
        let mut parts = vec![pane(0.0, 1.0, [0.536, 0.135])];
        parts.extend((0..9).map(|i| pane(2.0 + i as f32, 0.1, [0.492, 0.362])));
        let mut g = part(0, 0, parts.iter().flat_map(|p| p.0).collect(), (0..30).collect(), None).geometry;
        g.uvs = Some(parts.iter().flat_map(|p| [p.1; 3]).collect());
        assert_eq!(widest(&g), Some(0));
        // the one of the spot with the most area around it, and the first when they are equal
        g.indices.extend([0, 2, 1]);
        g.indices.extend([1, 5, 2]);
        assert_eq!(widest(&g), Some(1));
        // folded triangles and geometries without coordinates choose nothing
        g.indices = vec![0, 0, 0, 3, 3, 4];
        assert_eq!(widest(&g), None);
        g.uvs = None;
        assert_eq!(widest(&g), None);
    }

    /// Glass and lamps get one place in every set the donor has, and only glass gets the colour of clear glass.
    #[test]
    fn glass_and_lamps_take_one_vertex_of_the_donors() {
        let d = donor();
        let r = R { d: &d, virt: JOINTED };
        let g = geometry(&r, 0, (0, 1)).unwrap();
        let read = model::geometry(&r, g, 0).unwrap();
        let v = widest(&read).unwrap();
        let mesh = on(cuboid([-0.5; 3], [0.5; 3]), "door_a");
        let set = |k: usize| read.more_uvs.get(k - 1).and_then(|s| s.as_ref()).map(|s| s[v].map(f64::from));
        for job in [GLASS, LAMPS] {
            let out = colour(&r, g, job, &mesh);
            let colour = (job == GLASS).then_some(CLEAR);
            assert_eq!(out.vertices.len(), mesh.vertices.len());
            for (new, old) in out.vertices.iter().zip(&mesh.vertices) {
                assert_eq!(new.uv, [Some(read.uvs.as_ref().unwrap()[v].map(f64::from)), old.uv[1], set(2), set(3)], "{job}");
                assert_eq!((new.colours, &new.bone), ([None, colour], &old.bone), "{job}");
            }
            carwrite::write(&d, JOINTED, Place { level: 0, model: 0, geometry: 1 }, &out, false).unwrap();
        }
    }

    /// The insides of the lamps follow the lamps, and where the donor only has covers they follow those.
    #[test]
    fn lamps_follow_the_covers_only_in_the_far_file() {
        let mut bones = chassis(1.3, -1.3, 0.8);
        let at = bones.len() as u16;
        bones.push(bone("headlight_l", Some(0), [0.0; 3]));
        let car = yft::Body { bones, shaders: vec!["vehicle_lightsemissive".to_string()], levels: Default::default(), wheels: Vec::new() };
        let level = [part(0, at, SQUARE.to_vec(), vec![0, 1, 2], None)];
        let donor: HashMap<&str, usize> = [("bodyshell", 0), ("headlight_l", 1), ("headlight_l_glass", 2)].into();
        for (covers, name) in [(false, "headlight_l"), (true, "headlight_l_glass")] {
            let s = sort(&car, &level, &Fit { scale: 1.0, shift: [0.0; 3], wheels: Vec::new() }, &donor, covers);
            assert_eq!((s.jobs[LAMPS].triangles.len(), &s.jobs[LAMPS].names[..]), (1, &[name.to_string()][..]));
        }
        assert!(DONORS.iter().flat_map(|d| &d.slots).all(|s| (s.file == 2) == (s.shaders[LAMPS] == COVERS)));
    }

    /// Needs the game (GTA6_DIR): every donor is laid out the way the table says, its number plates move, and so do the
    /// wheels of every car.
    #[test]
    #[ignore]
    fn the_donors_are_in_the_game() {
        let game = std::path::PathBuf::from(std::env::var("GTA6_DIR").unwrap());
        let exe = Exe::load(&Exe::find(&game).unwrap()).unwrap();
        for d in &DONORS {
            let files = stock(&exe, &game, d).unwrap();
            // all paint has the two colour streams
            for slot in &d.slots {
                let r = R { d: &files[slot.file].0, virt: files[slot.file].1 };
                for &at in slot.jobs[PAINT] {
                    let decl = r.v(r.v(geometry(&r, slot.level, at).unwrap() + 8).unwrap() + 0x40).unwrap();
                    assert!([24, 25].iter().all(|s| (r.d[decl + 0xD0 + s], r.d[decl + 0x104 + s]) == (4, 0x1C)), "{} {} {at:?}", d.name, slot.file);
                }
            }
            let bones = bones(&R { d: &files[0].0, virt: files[0].1 }).unwrap();
            let (_, base) = axles(&places(&bones), d.name).unwrap();
            assert!((base - d.wheelbase).abs() < 0.002, "{} {base}", d.name);
            // every donor has a rear plate, and only the bike has no front one
            let hooks = |files: &[(Vec<u8>, usize)]| files.iter().map(|(b, virt)| carwheels::hooks(b, *virt).unwrap()).collect::<Vec<_>>();
            let by = [Some([0.03, -0.05, 0.02]), (d.name != "double").then_some([-0.02, 0.04, -0.03])];
            let mut moved = files.clone();
            let off = carwheels::plates(&mut moved, by).unwrap_or_else(|e| panic!("{}: {e:#}", d.name));
            println!("{}: the crash cage is {off:.4} m from a plate that moved", d.name);
            for (old, new) in hooks(&files).into_iter().zip(hooks(&moved)) {
                for (((old, new), by), out) in old.into_iter().zip(new).zip(by).zip([-1.0, 1.0]) {
                    assert_eq!((old.is_some(), new.is_some()), (by.is_some(), by.is_some()), "{}", d.name);
                    let (Some(old), Some(new), Some(by)) = (old, new, by) else { continue };
                    // out of the car and up, and some lean back a little
                    assert!(old.axes[1][1] * out > 0.9 && old.axes[2][2] > 0.9, "{} {:?}", d.name, old.axes);
                    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-5);
                    assert!(near(new.at, std::array::from_fn(|k| old.at[k] + by[k])), "{} {:?} {:?}", d.name, old.at, new.at);
                    assert!((0..3).all(|k| near(new.axes[k], old.axes[k])), "{} {:?}", d.name, new.axes);
                }
            }
            let carriers = match d.name {
                "banshee" | "feroci" => ["sus_dw_modern_car_lf", "sus_dw_modern_car_rf", "sus_dw_modern_car_lr", "sus_dw_modern_car_rr"],
                "zion2" => ["sus_mp_car_lf", "sus_mp_car_rf", "sus_mp_car_lr", "sus_mp_car_rr"],
                "stanier" => ["sus_dw_classic_compact_lf", "sus_dw_classic_compact_rf", "spacer_sus_lr", "spacer_sus_rr"],
                "boxville" => ["wheel_turn_lf", "wheel_turn_rf", "camber_lr", "camber_rr"],
                bike => {
                    let car = yft::Body { bones: Vec::new(), shaders: Vec::new(), levels: Default::default(), wheels: Vec::new() };
                    let fit = Fit { scale: 1.0, shift: [0.0; 3], wheels: vec![(WHEELS[0], [0.05; 3]), (WHEELS[2], [0.05; 3])] };
                    let (new, why, _) = place_wheels(&car, &fit, files.clone());
                    assert!(new == files && why.unwrap_err().contains("only a car with four wheels"), "{bike}");
                    continue;
                }
            };
            for times in [1.0, 5.0] {
                println!("{}, {times} times the move:", d.name);
                let moves = [[0.03, 0.05, 0.01], [-0.03, 0.04, 0.01], [0.04, -0.06, -0.02], [-0.02, -0.05, 0.015]].map(|m| m.map(|c| c * times));
                for ((w, (bone, off)), carrier) in WHEELS.iter().zip(carwheels::tests::on_a_stock_car(&files, moves)).zip(carriers) {
                    println!("  {w} moved with {bone} and is {off:.7} m off");
                    assert!(bone == carrier && off < 1e-5, "{}: {w} is on {bone}", d.name);
                }
            }
        }
    }
}
