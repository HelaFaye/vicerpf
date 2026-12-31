//! Puts the meshes of a GTA V ped on the skeleton of a GTA VI ped. Code of our own.
//!
//! The two stand differently: GTA V's arms go straight out and GTA VI's hang lower, and the limbs are not as long. So each
//! bone of GTA V gets a map from where it rests there to where it rests here, and a vertex goes through the maps of
//! its bones by its weights:
//! - the trunk, from the pelvis to the neck, has one map: as tall as the GTA VI ped's, and leaning as it does.
//! - a limb is turned the way the GTA VI limb goes and stretched along itself to its length.
//! - a hand is turned as its knuckles are and gets the size of the other hand, and its fingers are limbs.
//! - a foot is turned and stretched only along the ground, so its sole stays flat.
//! - the head stays as it is.
//!
//! The weights then go to the bones of the same names. GTA VI has more bones in the back and the neck: what is on
//! `SKEL_Spine2`, `SKEL_Spine3` and `SKEL_Neck_1` is shared by height. Its fingers have one more joint, in the palm, so
//! `SKEL_L_Finger10` is its `SKEL_L_Finger11`. A thumb's names are the same.
//!
//! shortcut: the bones that only help a skin look good in GTA VI (rolls, knees, elbows) and those of the face get no weight.

use crate::carbody::{across, cross, dot, long, sub, unit};
use crate::carwrite::Vertex;
use crate::model::{Bone, Geometry};
use crate::pedwrite::Mesh;
use crate::yft;
use anyhow::{ensure, Context, Result};
use std::collections::HashMap;
use vicerpf_core::hash::joaat;

type P = [f64; 3];
/// Rows; a direction is a column on its right.
type M = [P; 3];

const SAME: M = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

const TRUNK: [&str; 7] = ["SKEL_ROOT", "SKEL_Pelvis", "SKEL_Spine_Root", "SKEL_Spine0", "SKEL_Spine1", "SKEL_Spine2", "SKEL_Spine3"];

/// A bone of GTA V whose weight GTA VI's bones on the right share.
const SHARED: [(&str, &[&str]); 3] = [("SKEL_Spine2", &["SKEL_Spine2", "SKEL_Spine3"]), ("SKEL_Spine3", &["SKEL_Spine4", "SKEL_Spine5", "SKEL_Spine6"]),
    ("SKEL_Neck_1", &["SKEL_Neck0", "SKEL_Neck1", "SKEL_Neck2"])];
/// The chains the shares are taken along, each from the bottom up.
const CHAINS: [&[&str]; 2] = [&["SKEL_Spine2", "SKEL_Spine3", "SKEL_Spine4", "SKEL_Spine5", "SKEL_Spine6"], &["SKEL_Neck0", "SKEL_Neck1", "SKEL_Neck2"]];

/// How far apart, in metres, two joints have to be for their direction to say something.
const APART: f64 = 1e-4;

fn apply(m: &M, v: P) -> P {
    m.map(|row| dot(row, v))
}

fn times(a: &M, b: &M) -> M {
    a.map(|row| std::array::from_fn(|k| (0..3).map(|i| row[i] * b[i][k]).sum()))
}

/// What turns the normals of a surface that `m` moves, None when `m` makes it flat.
fn for_normals(m: &M) -> Option<M> {
    let det = dot(m[0], cross(m[1], m[2]));
    (det.is_finite() && det > 1e-9).then(|| std::array::from_fn(|i| cross(m[(i + 1) % 3], m[(i + 2) % 3]).map(|c| c / det)))
}

/// The shortest turn from the way `a` goes to the way `b` goes. Nothing is turned when they are opposite.
fn swing(a: P, b: P) -> M {
    let (Some(a), Some(b)) = (unit(a), unit(b)) else { return SAME };
    let (v, c) = (cross(a, b), dot(a, b));
    if c < -0.9999 {
        return SAME;
    }
    let k: M = [[0.0, -v[2], v[1]], [v[2], 0.0, -v[0]], [-v[1], v[0], 0.0]];
    let kk = times(&k, &k);
    std::array::from_fn(|i| std::array::from_fn(|j| SAME[i][j] + k[i][j] + kk[i][j] / (1.0 + c)))
}

/// Stretches along `a` to the length of `b`, then turns with `turn`.
fn stretch(turn: &M, a: P, b: P) -> M {
    let (la, lb) = (long(a), long(b));
    if la < APART || lb < APART {
        return *turn;
    }
    times(turn, &std::array::from_fn(|i| std::array::from_fn(|j| SAME[i][j] + (lb / la - 1.0) * a[i] * a[j] / (la * la))))
}

/// The GTA VI bone that has the joint of a GTA V bone.
fn moved(name: &str) -> String {
    match name.split_once("_Finger") {
        Some((side, number)) if number.len() == 2 && !number.starts_with('0') && number.is_ascii() => {
            let joint = number.as_bytes()[1];
            format!("{side}_Finger{}{}", &number[..1], (joint + 1) as char)
        }
        _ if name == "SKEL_Neck_1" => "SKEL_Neck0".to_string(),
        _ => name.to_string(),
    }
}

/// Where each bone rests, by the joaat of its name.
fn places(bones: &[Bone]) -> Result<HashMap<u32, P>> {
    bones.iter().map(|b| {
        let at = yft::inverse(&b.inverse_bind).with_context(|| format!("bone {} has no usable place", b.name))?;
        Ok((b.hash, [at[12] as f64, at[13] as f64, at[14] as f64]))
    }).collect()
}

/// Where the weight on a bone of GTA V goes.
enum To {
    Bone(u32),
    /// Bones one above the other, each with the height at which it has all of it, and which of them it goes to.
    Shared(Vec<(f64, u32)>, std::ops::Range<usize>),
}

struct Map {
    m: M,
    o: P,
    normals: M,
    to: To,
}

/// How the bones of one GTA V ped go to those of one GTA VI ped.
pub(crate) struct Fit {
    maps: Vec<Map>,
    /// Per bone of GTA V, the maps it goes through, in equal shares.
    homes: Vec<Vec<usize>>,
}

/// What `Fit::new` works with: the places of both and the maps so far.
struct Making {
    from: HashMap<u32, P>,
    to: HashMap<u32, P>,
    maps: Vec<Map>,
    /// joaat of the bone, its place in `maps`
    at: HashMap<u32, usize>,
}

impl Making {
    fn v(&self, name: &str) -> Result<P> {
        self.from.get(&joaat(name)).copied().with_context(|| format!("the GTA V ped has no bone {name}, and vicerpf can only fit people"))
    }

    fn vi(&self, name: &str) -> Result<P> {
        self.to.get(&joaat(name)).copied().with_context(|| format!("the GTA VI ped has no bone {name}, so nothing can be fitted on it"))
    }

    fn both(&self, name: &str) -> bool {
        self.v(name).is_ok() && self.vi(&moved(name)).is_ok()
    }

    /// Gives a bone the map `m` around its joint, which goes on `joint`.
    fn place(&mut self, name: &str, m: M, joint: P) -> Result<()> {
        let o = sub(joint, apply(&m, self.v(name)?));
        let normals = for_normals(&m).with_context(|| format!("bone {name} would be made flat"))?;
        let to = match SHARED.iter().find(|s| s.0 == name) {
            Some((_, bones)) => self.shared(bones)?,
            None => {
                let to = joaat(&moved(name));
                To::Bone(if self.to.contains_key(&to) { to } else { joaat("SKEL_Pelvis") })
            }
        };
        self.at.insert(joaat(name), self.maps.len());
        self.maps.push(Map { m, o, normals, to });
        Ok(())
    }

    /// Each bone has all of the weight halfway to the next one.
    fn shared(&self, bones: &[&str]) -> Result<To> {
        let chain = CHAINS.iter().find(|c| c.contains(&bones[0])).context("the bones are of no chain")?;
        // a part of a chain shares inside itself only
        let mut joints = chain.iter().map(|n| Ok(self.vi(n)?[2])).collect::<Result<Vec<f64>>>()?;
        let n = joints.len();
        joints.push(joints[n - 1] + (joints[n - 1] - joints[0]) / (n - 1) as f64);
        let middles: Vec<(f64, u32)> = (0..n).map(|i| ((joints[i] + joints[i + 1]) / 2.0, joaat(chain[i]))).collect();
        ensure!(middles.windows(2).all(|w| w[1].0 - w[0].0 > APART), "the bones {} to {} of the GTA VI ped do not go up", chain[0], chain[n - 1]);
        let first = chain.iter().position(|n| *n == bones[0]).unwrap_or(0);
        Ok(To::Shared(middles, first..first + bones.len()))
    }

    /// A bone that goes from its joint to that of `next`, turned from how the bone before it was. Returns its own turn.
    fn limb(&mut self, name: &str, next: &str, before: &M) -> Result<M> {
        let joint = self.vi(&moved(name))?;
        let (a, b) = (sub(self.v(next)?, self.v(name)?), sub(self.vi(&moved(next))?, joint));
        let turn = times(&swing(apply(before, a), b), before);
        self.place(name, stretch(&turn, a, b), joint)?;
        Ok(turn)
    }

    fn trunk(&mut self) -> Result<()> {
        let (hips, there) = (self.v("SKEL_Pelvis")?, self.vi("SKEL_Pelvis")?);
        let (a, b) = (sub(self.v("SKEL_Neck_1")?, hips), sub(self.vi("SKEL_Neck0")?, there));
        ensure!(a[2] > 0.1 && b[2] > 0.1, "the neck is not above the pelvis, and vicerpf can only fit people who stand");
        let m = [[1.0, 0.0, (b[0] - a[0]) / a[2]], [0.0, 1.0, (b[1] - a[1]) / a[2]], [0.0, 0.0, b[2] / a[2]]];
        for name in TRUNK.iter().filter(|n| self.from.contains_key(&joaat(n))).copied().collect::<Vec<_>>() {
            let at = self.v(name)?;
            let moved: P = std::array::from_fn(|i| there[i] + apply(&m, sub(at, hips))[i]);
            self.place(name, m, moved)?;
        }
        Ok(())
    }

    fn hand(&mut self, side: &str, before: &M) -> Result<()> {
        let bone = |end: &str| format!("SKEL_{side}_{end}");
        let hand = bone("Hand");
        let (at, joint) = (self.v(&hand)?, self.vi(&hand)?);
        let whole: Vec<bool> = (0..5).map(|i| (0..3).all(|j| self.both(&bone(&format!("Finger{i}{j}"))))).collect();
        let (mut turn, mut size) = (*before, 1.0);
        if whole[1..].iter().all(|&w| w) {
            let mut knuckles = Vec::new();
            for i in 1..5 {
                let n = bone(&format!("Finger{i}0"));
                knuckles.push((sub(self.v(&n)?, at), sub(self.vi(&moved(&n))?, joint)));
            }
            let (from, to): (Vec<P>, Vec<P>) = knuckles.into_iter().unzip();
            // forward, up from the palm, and across it, as columns turned to rows
            let frame = |k: &[P]| -> Option<M> {
                let forward = unit(std::array::from_fn(|i| k.iter().map(|k| k[i]).sum()))?;
                let up = unit(cross(forward, sub(k[0], k[3])))?;
                Some([forward, up, cross(forward, up)])
            };
            if let (Some(a), Some(b)) = (frame(&from), frame(&to)) {
                turn = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| b[k][i] * a[k][j]).sum()));
                size = to.iter().map(|&k| long(k)).sum::<f64>() / from.iter().map(|&k| long(k)).sum::<f64>();
            }
        }
        self.place(&hand, turn.map(|r| r.map(|c| c * size)), joint)?;
        // a finger with a joint missing stays on the hand
        for i in (0..5).filter(|&i| whole[i]) {
            let f: [String; 3] = std::array::from_fn(|j| bone(&format!("Finger{i}{j}")));
            let first = self.limb(&f[0], &f[1], &turn)?;
            let second = self.limb(&f[1], &f[2], &first)?;
            self.place(&f[2], second, self.vi(&moved(&f[2]))?)?;
        }
        Ok(())
    }

    fn foot(&mut self, side: &str) -> Result<()> {
        let (foot, toe) = (format!("SKEL_{side}_Foot"), format!("SKEL_{side}_Toe0"));
        let (at, joint) = (self.v(&foot)?, self.vi(&foot)?);
        let flat = |v: P| [v[0], v[1], 0.0];
        let (a, b) = (flat(sub(self.v(&toe)?, at)), flat(sub(self.vi(&toe)?, joint)));
        let turn = swing(a, b);
        let m = stretch(&turn, a, b);
        self.place(&foot, m, joint)?;
        // where the foot puts the toes: the sole has to stay flat, whatever height the joint has here
        let ball = apply(&m, sub(self.v(&toe)?, at));
        self.place(&toe, turn, std::array::from_fn(|i| joint[i] + ball[i]))
    }
}

impl Fit {
    /// From the bones of the GTA V ped to those of the GTA VI ped it goes on.
    pub(crate) fn new(from: &[Bone], to: &[Bone]) -> Result<Fit> {
        let mut making = Making { from: places(from)?, to: places(to)?, maps: Vec::new(), at: HashMap::new() };
        making.trunk()?;
        making.limb("SKEL_Neck_1", "SKEL_Head", &SAME)?;
        making.place("SKEL_Head", SAME, making.vi("SKEL_Head")?)?;
        for side in ["L", "R"] {
            let bone = |end: &str| format!("SKEL_{side}_{end}");
            let mut turn = SAME;
            for (name, next) in [("Clavicle", "UpperArm"), ("UpperArm", "Forearm"), ("Forearm", "Hand")] {
                turn = making.limb(&bone(name), &bone(next), &turn)?;
            }
            making.hand(side, &turn)?;
            let thigh = making.limb(&bone("Thigh"), &bone("Calf"), &SAME)?;
            making.limb(&bone("Calf"), &bone("Foot"), &thigh)?;
            making.foot(side)?;
        }
        let homes = (0..from.len()).map(|i| home(from, i, &making.at)).collect::<Result<_>>()?;
        Ok(Fit { maps: making.maps, homes })
    }

    /// Where a vertex goes, its normal there, and its bones and their weights in GTA VI.
    fn vertex(&self, position: P, normal: P, weights: impl Iterator<Item = (usize, f64)>) -> Result<(P, P, Vec<(u32, f64)>)> {
        let mut shares: Vec<(usize, f64)> = Vec::new();
        for (bone, w) in weights {
            let homes = self.homes.get(bone).with_context(|| format!("a vertex follows bone {bone}, of {}", self.homes.len()))?;
            shares.extend(homes.iter().map(|&h| (h, w / homes.len() as f64)));
        }
        let total: f64 = shares.iter().map(|s| s.1).sum();
        ensure!(total > 0.0, "a vertex follows no bone");
        let (mut at, mut n) = ([0.0; 3], [0.0; 3]);
        for (h, w) in &mut shares {
            *w /= total;
            let map = &self.maps[*h];
            let (p, q) = (apply(&map.m, position), apply(&map.normals, normal));
            for i in 0..3 {
                at[i] += *w * (p[i] + map.o[i]);
                n[i] += *w * q[i];
            }
        }
        let mut bones: Vec<(u32, f64)> = Vec::new();
        let mut give = |bone: u32, w: f64| match bones.iter_mut().find(|b| b.0 == bone) {
            Some(b) => b.1 += w,
            None if w > 0.0 => bones.push((bone, w)),
            None => {}
        };
        for (h, w) in shares {
            match &self.maps[h].to {
                To::Bone(bone) => give(*bone, w),
                To::Shared(chain, mine) => {
                    let part = &chain[mine.clone()];
                    let z = at[2].clamp(part[0].0, part[part.len() - 1].0);
                    let k = part.windows(2).position(|p| z <= p[1].0).unwrap_or(part.len() - 2);
                    let f = (z - part[k].0) / (part[k + 1].0 - part[k].0);
                    give(part[k].1, w * (1.0 - f));
                    give(part[k + 1].1, w * f);
                }
            }
        }
        Ok((at, unit(n).unwrap_or([0.0, 0.0, 1.0]), bones))
    }

    /// One mesh of all the `geometries`, on the GTA VI ped. Vertices that are the same become one, and a triangle that
    /// has two of them goes.
    pub(crate) fn mesh(&self, geometries: &[&Geometry]) -> Result<Mesh> {
        #[derive(PartialEq, Eq, Hash)]
        struct Key([u32; 3], [i32; 3], [u32; 2], [u16; 8], [u8; 8]);
        /// A vertex before it is known which way its texture runs.
        struct Fitted {
            at: P,
            normal: P,
            uv: [f64; 2],
            bones: Vec<(u32, f64)>,
        }
        let (mut all, mut seen, mut triangles) = (Vec::<Fitted>::new(), HashMap::<Key, usize>::new(), Vec::<[usize; 3]>::new());
        for g in geometries {
            let n = g.positions.len();
            ensure!(g.normals.len() == n, "a part has no normals");
            ensure!(g.joints.len() == n && g.weights.len() == n, "a part follows no bones");
            let mut number = Vec::with_capacity(n);
            for v in 0..n {
                let (uv, weights) = (g.uvs.as_ref().map_or([0.0; 2], |u| u[v]), g.weights[v]);
                ensure!(uv.iter().chain(&g.normals[v]).all(|c| c.is_finite()), "a texture coordinate or a normal is not a number");
                let joints = std::array::from_fn(|k| if weights[k] > 0 { g.joints[v][k] } else { 0 });
                // adding 0 makes -0 the same as 0
                let key = Key(g.positions[v].map(|c| (c + 0.0).to_bits()), g.normals[v].map(|c| (c * 511.0).round() as i32), uv.map(|c| (c + 0.0).to_bits()), joints, weights);
                number.push(match seen.get(&key) {
                    Some(&at) => at,
                    None => {
                        let of = (0..8).filter(|&k| weights[k] > 0).map(|k| (joints[k] as usize, weights[k] as f64));
                        let (at, normal, bones) = self.vertex(g.positions[v].map(f64::from), g.normals[v].map(f64::from), of)?;
                        all.push(Fitted { at, normal, uv: uv.map(f64::from), bones });
                        seen.insert(key, all.len() - 1);
                        all.len() - 1
                    }
                });
            }
            for t in g.indices.chunks_exact(3) {
                let t = [0, 1, 2].map(|c| number[t[c] as usize]);
                if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                    triangles.push(t);
                }
            }
        }
        let shift = Shift::of(&triangles.iter().flatten().map(|&v| all[v].uv).collect::<Vec<_>>());
        let (mut out, mut done, mut sums) = (Mesh::default(), HashMap::<(usize, bool, [i64; 2]), u32>::new(), Vec::<P>::new());
        for t in triangles {
            let (p, uv) = (t.map(|v| all[v].at), t.map(|v| all[v].uv));
            let (e1, e2) = (sub(p[1], p[0]), sub(p[2], p[0]));
            let ([u1, v1], [u2, v2]) = ([uv[1][0] - uv[0][0], uv[1][1] - uv[0][1]], [uv[2][0] - uv[0][0], uv[2][1] - uv[0][1]]);
            let turned = u1 * v2 - u2 * v1 > 0.0;
            let sign = if turned { 1.0 } else { -1.0 };
            let tangent = unit(std::array::from_fn(|i| (v2 * e1[i] - v1 * e2[i]) * sign)).unwrap_or_default();
            let (tiles, area) = (shift.tiles(uv), long(cross(e1, e2)));
            out.shape.triangles.push(t.map(|v| {
                let at = *done.entry((v, turned, tiles)).or_insert_with(|| {
                    let f = &all[v];
                    let uv = std::array::from_fn(|i| f.uv[i] - tiles[i] as f64);
                    out.shape.vertices.push(Vertex { position: f.at, normal: f.normal, tangent: [0.0, 0.0, 0.0, -sign], uv: [Some(uv), None, None, None], colours: [None; 2], like: None, bone: None });
                    out.bones.push(f.bones.clone());
                    sums.push([0.0; 3]);
                    sums.len() as u32 - 1
                });
                for i in 0..3 {
                    sums[at as usize][i] += tangent[i] * area;
                }
                at
            }));
        }
        for (v, sum) in out.shape.vertices.iter_mut().zip(sums) {
            let n = v.normal;
            let t = unit(sub(sum, n.map(|c| c * dot(n, sum)))).unwrap_or_else(|| across(n));
            v.tangent = [t[0], t[1], t[2], v.tangent[3]];
        }
        Ok(out)
    }
}

/// By how many whole textures the coordinates are moved, as a part of GTA VI takes only those from -4 to 4.
enum Shift {
    /// All of them by the same.
    All([i64; 2]),
    /// Each triangle by its own: they go too far for one to do.
    Each,
}

impl Shift {
    fn of(uvs: &[[f64; 2]]) -> Shift {
        let ends = [0, 1].map(|i| uvs.iter().fold((f64::MAX, f64::MIN), |e, uv| (e.0.min(uv[i]), e.1.max(uv[i]))));
        if uvs.is_empty() || ends.iter().all(|e| e.0 >= -3.9 && e.1 <= 3.9) {
            return Shift::All([0, 0]);
        }
        if ends.iter().all(|e| e.1 - e.0 <= 6.0) {
            return Shift::All(ends.map(|e| ((e.0 + e.1) / 2.0).floor() as i64));
        }
        Shift::Each
    }

    fn tiles(&self, uv: [[f64; 2]; 3]) -> [i64; 2] {
        match self {
            Shift::All(tiles) => *tiles,
            Shift::Each => [0, 1].map(|i| ((uv[0][i] + uv[1][i] + uv[2][i]) / 3.0).floor() as i64),
        }
    }
}

/// The maps the weight on the bone `i` goes through: its own, or those of the nearest bone above it that has one.
fn home(bones: &[Bone], mut i: usize, at: &HashMap<u32, usize>) -> Result<Vec<usize>> {
    let find = |name: &str| at.get(&joaat(name)).copied();
    for _ in 0..bones.len() {
        let name = bones[i].name.as_str();
        let side = name.split('_').nth(1).unwrap_or_default();
        let limb = |ends: &[&str]| ends.iter().map(|end| find(&format!("SKEL_{side}_{end}"))).collect::<Option<Vec<_>>>();
        let found = match name.split_once('_') {
            Some(("SKEL", _)) => find(name).map(|m| vec![m]),
            Some(("MH", rest)) if rest.ends_with("_Knee") => limb(&["Thigh", "Calf"]),
            Some(("MH", rest)) if rest.ends_with("_Elbow") => limb(&["UpperArm", "Forearm"]),
            Some(("RB", rest)) if rest.ends_with("_ForeArmRoll") => limb(&["Forearm"]),
            Some(("RB", rest)) if rest.ends_with("_ArmRoll") => limb(&["UpperArm"]),
            Some(("RB", rest)) if rest.ends_with("_ThighRoll") => limb(&["Thigh"]),
            _ => None,
        };
        if let Some(found) = found {
            return Ok(found);
        }
        match bones[i].parent {
            Some(p) => i = p,
            None => break,
        }
    }
    Ok(vec![find("SKEL_Pelvis").context("the pelvis has no map")?])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Bones that rest without a turn, each at its place.
    pub(crate) fn bones(list: &[(String, P)]) -> Vec<Bone> {
        let bone = |(name, p): &(String, P)| {
            let mut inverse_bind = [0.0f32; 16];
            (0..4).for_each(|i| inverse_bind[5 * i] = 1.0);
            (0..3).for_each(|i| inverse_bind[12 + i] = -p[i] as f32);
            Bone { name: name.clone(), hash: joaat(name), parent: None, on: 0, translation: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3], inverse_bind }
        };
        list.iter().map(bone).collect()
    }

    /// A person of our own making. The arms fall by `drop` for each metre they go out, and `arm` is how long each half is.
    /// `theirs` gives the neck and the fingers GTA VI's names.
    pub(crate) fn person(theirs: bool, tall: f64, arm: f64, drop: f64) -> Vec<(String, P)> {
        let mut out: Vec<(String, P)> = Vec::new();
        let mut put = |n: String, p: P| out.push((n, p));
        put("SKEL_ROOT".into(), [0.0; 3]);
        put("SKEL_Pelvis".into(), [0.0; 3]);
        let (backs, neck): (usize, &[&str]) = if theirs { (7, &["SKEL_Neck0", "SKEL_Neck1", "SKEL_Neck2"]) } else { (4, &["SKEL_Neck_1"]) };
        (0..backs).for_each(|i| put(format!("SKEL_Spine{i}"), [0.0, 0.0, tall * (0.1 + 0.4 * i as f64 / backs as f64)]));
        neck.iter().enumerate().for_each(|(i, n)| put(n.to_string(), [0.0, 0.0, tall * (0.5 + 0.03 * i as f64)]));
        put("SKEL_Head".into(), [0.0, 0.0, tall * 0.6]);
        for (side, s) in [("L", -1.0), ("R", 1.0)] {
            let along = |d: f64, y: f64| [s * (0.2 + d), y, tall * 0.45 - drop * d];
            put(format!("SKEL_{side}_Clavicle"), [s * 0.05, 0.0, tall * 0.45]);
            put(format!("SKEL_{side}_UpperArm"), along(0.0, 0.0));
            put(format!("SKEL_{side}_Forearm"), along(arm, 0.0));
            put(format!("SKEL_{side}_Hand"), along(2.0 * arm, 0.0));
            for f in 0..5 {
                let y = 0.03 - 0.02 * f as f64;
                let first = if theirs && f > 0 { 1 } else { 0 };
                (0..3).for_each(|j| put(format!("SKEL_{side}_Finger{f}{}", j + first), along(2.0 * arm + 0.08 + 0.03 * j as f64, y)));
            }
            put(format!("SKEL_{side}_Thigh"), [s * 0.1, 0.0, -0.05]);
            put(format!("SKEL_{side}_Calf"), [s * 0.1, 0.0, -0.45 * tall]);
            put(format!("SKEL_{side}_Foot"), [s * 0.1, 0.0, -0.85 * tall]);
            put(format!("SKEL_{side}_Toe0"), [s * 0.1, 0.12, -0.92 * tall]);
        }
        out
    }

    fn at(list: &[(String, P)], name: &str) -> (usize, P) {
        let i = list.iter().position(|b| b.0 == name).unwrap();
        (i, list[i].1)
    }

    fn near(a: P, b: P) {
        assert!(long(sub(a, b)) < 1e-5, "{a:?} is not {b:?}");
    }

    #[test]
    fn a_joint_goes_to_the_joint_and_its_weight_to_the_bone_of_that_name() {
        let (v, vi) = (person(false, 1.0, 0.3, 0.0), person(true, 1.1, 0.25, 0.9));
        let fit = Fit::new(&bones(&v), &bones(&vi)).unwrap();
        for (from, to) in [("L_UpperArm", "L_UpperArm"), ("R_Forearm", "R_Forearm"), ("L_Hand", "L_Hand"), ("R_Finger10", "R_Finger11"),
            ("L_Finger42", "L_Finger43"), ("L_Finger01", "L_Finger01"), ("R_Calf", "R_Calf"), ("L_Foot", "L_Foot"), ("Head", "Head")] {
            let ((i, p), (_, q)) = (at(&v, &format!("SKEL_{from}")), at(&vi, &format!("SKEL_{to}")));
            let (now, normal, bones) = fit.vertex(p, [0.0, 0.0, 1.0], [(i, 255.0)].into_iter()).unwrap();
            near(now, q);
            assert!((long(normal) - 1.0).abs() < 1e-6);
            assert_eq!(bones, [(joaat(&format!("SKEL_{to}")), 1.0)], "{from}");
        }
    }

    #[test]
    fn the_back_is_shared_by_height_and_no_weight_is_lost() {
        let (v, vi) = (person(false, 1.0, 0.3, 0.0), person(true, 1.1, 0.25, 0.9));
        let fit = Fit::new(&bones(&v), &bones(&vi)).unwrap();
        let (spine, _) = at(&v, "SKEL_Spine3");
        let (arm, _) = at(&v, "SKEL_L_UpperArm");
        let top = |z: f64| {
            let (_, _, bones) = fit.vertex([0.05, 0.0, z], [1.0, 0.0, 0.0], [(spine, 200.0), (arm, 55.0)].into_iter()).unwrap();
            assert!((bones.iter().map(|b| b.1).sum::<f64>() - 1.0).abs() < 1e-9 && bones.iter().all(|b| b.1 > 0.0));
            bones[0].0
        };
        assert_eq!(top(0.2), joaat("SKEL_Spine4"));
        assert_eq!(fit.vertex([0.0, 0.0, 0.6], [1.0, 0.0, 0.0], [(spine, 1.0)].into_iter()).unwrap().2, [(joaat("SKEL_Spine6"), 1.0)]);
        assert!(fit.vertex([0.0; 3], [0.0; 3], std::iter::empty()).is_err() && fit.vertex([0.0; 3], [0.0; 3], [(9999, 1.0)].into_iter()).is_err());
    }

    #[test]
    fn a_sole_stays_flat() {
        let (v, vi) = (person(false, 1.0, 0.3, 0.0), person(true, 1.2, 0.3, 0.5));
        let fit = Fit::new(&bones(&v), &bones(&vi)).unwrap();
        let ((foot, _), (toe, _)) = (at(&v, "SKEL_L_Foot"), at(&v, "SKEL_L_Toe0"));
        let down = |y: f64, bone: usize| fit.vertex([-0.1, y, -0.97], [0.0, 0.0, -1.0], [(bone, 1.0)].into_iter()).unwrap().0[2];
        assert!((down(-0.05, foot) - down(0.18, toe)).abs() < 1e-6);
    }

    #[test]
    fn a_ped_with_no_arm_is_refused() {
        let vi = bones(&person(true, 1.0, 0.3, 0.5));
        let mut v = person(false, 1.0, 0.3, 0.0);
        v.retain(|b| b.0 != "SKEL_L_Forearm");
        assert!(format!("{:#}", Fit::new(&bones(&v), &vi).err().unwrap()).contains("SKEL_L_Forearm"));
    }

    #[test]
    fn the_same_vertex_twice_becomes_one() {
        let (v, vi) = (person(false, 1.0, 0.3, 0.0), person(true, 1.0, 0.3, 0.0));
        let fit = Fit::new(&bones(&v), &bones(&vi)).unwrap();
        let (head, p) = at(&v, "SKEL_Head");
        let corner = |x: f64, z: f64| [(p[0] + x) as f32, p[1] as f32, (p[2] + z) as f32];
        let positions = vec![corner(0.0, 0.0), corner(0.1, 0.0), corner(0.1, 0.1), corner(0.0, 0.0), corner(0.1, 0.1), corner(0.0, 0.1)];
        let uvs = vec![[0.0, 9.0], [1.0, 9.0], [1.0, 10.0], [0.0, 9.0], [1.0, 10.0], [0.0, 10.0]];
        let g = Geometry { positions, uvs: Some(uvs), more_uvs: Vec::new(), normals: vec![[0.0, -1.0, 0.0]; 6], indices: vec![0, 1, 2, 3, 4, 5], shader: 0,
            joints: vec![[head as u16, 0, 0, 0, 0, 0, 0, 0]; 6], weights: vec![[255, 0, 0, 0, 0, 0, 0, 0]; 6] };
        let mesh = fit.mesh(&[&g]).unwrap();
        assert_eq!((mesh.shape.vertices.len(), mesh.shape.triangles.len(), mesh.bones.len()), (4, 2, 4));
        assert!(mesh.shape.vertices.iter().all(|v| v.uv[0].unwrap().iter().all(|c| c.abs() <= 4.0)));
        let v = &mesh.shape.vertices[0];
        assert!((v.tangent[0] - 1.0).abs() < 1e-6, "the texture runs along x: {:?}", v.tangent);
    }
}
