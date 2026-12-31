//! Puts the wheels of a stock car of the game at other places, in other sizes. Each of a car's three files holds the
//! place of a wheel in its bone, in the inverse binds, in the collision and in a point on the ground. The far file
//! holds it once more in a table, in its crash cage and in its low wheels. All of them change together. The bones the game
//! hangs its number plates on move the same way, and so do the hinges of its doors, bonnet and boot, and its lamps. The
//! list of how large each lamp is changes here too.

use crate::carbody::WHEELS;
use crate::carplates::Hook;
use crate::carwrite::{half_up, put_bounds, tilted_boxes, Grid, Place};
use crate::model::{self, R};
use crate::modeledit::{field_axes, fields, pack, FIELD_MAX};
use anyhow::{bail, ensure, Context, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use vicerpf_core::hash::joaat;

/// Rows, as the game has them: a point is a row, and the place is the last row.
type Matrix = [[f64; 4]; 4];
/// The low corner and the high one.
type Span = ([f64; 3], [f64; 3]);

/// How far the middle of a collision part that moves with a wheel or a number plate may be from it, in metres.
const REACH: f64 = 0.5;
/// The same for a door, bonnet or boot, whose hinge is at its end.
const LONG: f64 = 1.5;
/// The kinds of collision: a list of parts, and a wheel.
const LIST: u8 = 6;
const DISC: u8 = 8;
/// How far out of a box a point may be, in metres.
const SLACK: f64 = 1e-5;
/// How far a bone's place in the crash cage may be from its own place, in metres.
pub(crate) const LOOSE: f64 = 3e-3;
/// The bones the game hangs its number plates on, in the order of `carplates::ENDS`. After each one come the bones of the
/// lamps that light it.
const PLATES: [&[&str]; 2] = [&["plate_r", "platelight", "platelight1"], &["plate_f"]];
/// The two halves of a skeleton's list of its lamps, by hash and kind: the numbers of their bones, and how large the
/// reflector on each of them is, in square metres.
const LAMP_BONES: (u32, u8) = (0xDB82_B1CC, 0x18);
const LAMP_AREAS: (u32, u8) = (0xFAE1_878F, 0x17);
/// How far a lamp may be from the plate it lights, in metres.
const LIT: f64 = 0.6;

/// What to do with the four wheels, in the order of `WHEELS`.
pub(crate) struct Job {
    /// How far each one goes, in metres.
    pub moves: [[f64; 3]; 4],
    /// The radius and half the width of each one. None keeps the size it has.
    pub sizes: [Option<[f64; 2]>; 4],
}

/// Moves the wheels of a car, whose files are given as their blocks and the size of the virtual one. After an error the
/// files are no good any more. Says how far the crash cage is from the new place of a bone at most, in metres.
pub(crate) fn place(files: &mut [(Vec<u8>, usize)], job: &Job) -> Result<f64> {
    ensure!(job.moves.iter().flatten().all(|c| c.is_finite()), "a wheel's new place is not a number");
    ensure!(job.sizes.iter().flatten().flatten().all(|c| c.is_finite() && *c > 0.0), "a wheel's new size is not a number over 0");
    let (mut first, mut off) = (None, 0.0f64);
    for (d, virt) in files {
        let mut file = File::new(d, *virt)?;
        let wheels = WHEELS.iter().map(|w| Ok(place_of(&file.bones[file.bone(w)?].world))).collect::<Result<Vec<_>>>()?;
        ensure!(first.get_or_insert_with(|| wheels.clone()).iter().zip(&wheels).all(|(a, b)| far(*a, *b) < 1e-5), "the donor's files do not have their wheels at the same places");
        off = off.max(file.place(job)?);
    }
    Ok(off)
}

/// The bones of a file that the game hangs its number plates on, in the order of `carplates::ENDS`.
pub(crate) fn hooks(d: &[u8], virt: usize) -> Result<[Option<Hook>; 2]> {
    let r = R { d, virt };
    let skeleton = r.v(0x18).and_then(|drawable| r.v(drawable + 0x18)).context("the donor's file has no bones")?;
    let bones = bones(&r, skeleton)?;
    Ok(PLATES.map(|names| {
        let b = bones.iter().find(|b| b.name == names[0])?;
        Some(Hook { at: place_of(&b.world), axes: std::array::from_fn(|k| [b.world[k][0], b.world[k][1], b.world[k][2]]) })
    }))
}

/// Moves the bones the game hangs its number plates on, and the lamps next to them, in every file of a car. `by` says how
/// far, in the order of `carplates::ENDS`, and None leaves that end alone. After an error the files are no good any more.
/// Says how far the crash cage is from the new place of a bone at most, in metres.
pub(crate) fn plates(files: &mut [(Vec<u8>, usize)], by: [Option<[f64; 3]>; 2]) -> Result<f64> {
    ensure!(by.iter().flatten().flatten().all(|c| c.is_finite()), "a number plate's new place is not a number");
    let (mut first, mut off) = (None, 0.0f64);
    for (d, virt) in files {
        let own = hooks(d, *virt)?.map(|h| h.map(|h| h.at));
        let same = first.get_or_insert(own).iter().zip(&own).zip(&by).all(|((a, b), by)| match (a, b) {
            (Some(a), Some(b)) => far(*a, *b) < 1e-5,
            _ => by.is_none(),
        });
        ensure!(same, "the donor's files do not have their number plates at the same places");
        off = off.max(File::new(d, *virt)?.plates(by)?);
    }
    Ok(off)
}

/// The parts of a car that open. A door can hang on a bone of its own that lets it sag (`door_droop_dside_f`).
pub(crate) const OPENS: [&str; 6] = ["door_dside_f", "door_pside_f", "door_dside_r", "door_pside_r", "bonnet", "boot"];

/// A door, bonnet or boot that gets its hinge at another place.
pub(crate) struct Hinge<'a> {
    pub name: &'a str,
    /// How far the hinge goes, in metres.
    pub by: [f64; 3],
    /// The middle of what the car has there, from its own hinge.
    pub part: [f64; 3],
}

/// Moves the hinge of a door, bonnet or boot in every file of a car. All that hangs on it stays where it is, and turns around
/// the new place when it opens. After an error the files are no good any more. Says how far the crash cage is from the new
/// place of the hinge at most, in metres.
pub(crate) fn hinge(files: &mut [(Vec<u8>, usize)], hinge: &Hinge) -> Result<f64> {
    ensure!(hinge.by.iter().chain(&hinge.part).all(|c| c.is_finite()), "its new hinge is not a number");
    let (mut first, mut off) = (None, 0.0f64);
    for (d, virt) in files {
        let mut file = File::new(d, *virt)?;
        let own = place_of(&file.bones[file.bone(hinge.name)?].world);
        ensure!(far(*first.get_or_insert(own), own) < 1e-5, "the donor's files do not have it at the same place");
        off = off.max(file.hinge(hinge)?);
    }
    Ok(off)
}

/// Moves the bones of lamps to other places in every file of a car, as the game has the light of a lamp at its bone. The
/// `_glass` bone of a lamp goes with it, and all else that hangs on it stays. A file without one of the bones is left as it is
/// there. After an error the files are no good any more. Says how far the crash cage is from the new place of a bone at most,
/// in metres.
pub(crate) fn lamps(files: &mut [(Vec<u8>, usize)], to: &[(String, [f64; 3])]) -> Result<f64> {
    ensure!(to.iter().flat_map(|t| t.1).all(f64::is_finite), "a lamp's new place is not a number");
    let mut off = 0.0f64;
    for (d, virt) in files {
        let mut file = File::new(d, *virt)?;
        for (name, to) in to {
            off = off.max(file.lamp(name, *to)?);
        }
    }
    Ok(off)
}

/// Writes how large lamps are into the list a file has of them, by the names of their bones and in square metres. A bone that
/// is not in the list is passed over, and a lamp in the list without a new size keeps the one it has. Says which bones it wrote.
/// After an error the file is as it was.
pub(crate) fn lamp_areas(d: &mut [u8], virt: usize, areas: &BTreeMap<String, f64>) -> Result<BTreeSet<String>> {
    let (mut to, mut names) = (Vec::new(), BTreeSet::new());
    {
        let r = R { d: &*d, virt };
        let skeleton = r.v(0x18).and_then(|drawable| r.v(drawable + 0x18)).context("the donor's file has no bones")?;
        let list = r.v(skeleton + 0x50).context("the donor has no list of its lamps")?;
        // a place in the list is counted from where it is written
        let next = |at: usize| {
            let to = usize::try_from(r.u64(at)?).ok().and_then(|o| o.checked_add(at));
            to.filter(|&to| to < virt).context("the donor's list of its lamps ends past the file")
        };
        ensure!(r.u32(list + 0x18)? == 1, "the donor's list of its lamps has another shape");
        let group = next(list + 0x20)?;
        let (count, first) = (r.u32(group + 0x20)? as usize, next(group + 0x28)?);
        ensure!(count <= 16, "the donor's list of its lamps has another shape");
        // where the values of a half are, and how many
        let half = |(hash, kind): (u32, u8)| {
            let mut at = (0..count).map(|k| first + 0x20 * k);
            let at = at.find(|&at| r.u32(at).is_ok_and(|h| h == hash) && r.d.get(at + 4) == Some(&kind)).context("the donor's list of its lamps has no bones or no sizes")?;
            let (n, from) = ((r.u32(at + 0x10)? & 0x7FFF_FFFF) as usize, next(at + 0x18)?);
            ensure!(n <= (virt - from) / 4, "the donor's list of its lamps ends past the file");
            Ok((from, n))
        };
        let ((numbers, n), (sizes, m)) = (half(LAMP_BONES)?, half(LAMP_AREAS)?);
        ensure!(n == m, "the donor's list of its lamps has {n} bones and {m} sizes");
        let bones = bones(&r, skeleton)?;
        for i in 0..n {
            let bone = bones.get(r.u32(numbers + 4 * i)? as usize).context("the donor's list of its lamps has a bone that is not there")?;
            if let Some(&area) = areas.get(&bone.name) {
                ensure!(area.is_finite() && area > 0.0, "the size of {} is not a number above 0", bone.name);
                to.push((sizes + 4 * i, area as f32));
                names.insert(bone.name.clone());
            }
        }
    }
    for &(at, area) in &to {
        d[at..at + 4].copy_from_slice(&area.to_le_bytes());
    }
    Ok(names)
}

struct Bone {
    /// Where its record is.
    at: usize,
    name: String,
    hash: u32,
    parent: Option<usize>,
    translation: [f64; 3],
    world: Matrix,
}

struct File<'a> {
    d: &'a mut Vec<u8>,
    virt: usize,
    bones: Vec<Bone>,
    /// Where the bones' own matrices and their inverse binds are.
    own: usize,
    inverse: usize,
    /// The list of collision parts.
    parts: usize,
    /// The bone of each collision part.
    on: Vec<Option<usize>>,
}

/// A wheel whose vertices move: its bone, how far, its old place and how much larger it gets on each axis.
struct Moved {
    bone: usize,
    by: [f64; 3],
    from: [f64; 3],
    size: [f64; 3],
}

impl<'a> File<'a> {
    fn new(d: &'a mut Vec<u8>, virt: usize) -> Result<Self> {
        let r = R { d, virt };
        let skeleton = r.v(0x18).and_then(|drawable| r.v(drawable + 0x18)).context("the donor's file has no bones")?;
        let bones = bones(&r, skeleton)?;
        let own = r.v(skeleton + 0x38).context("the donor's bones have no matrices")?;
        let inverse = r.v(skeleton + 0x30).context("the donor's bones have no inverse binds")?;
        let parts = r.v(0x10).and_then(|p| r.v(p + 0x20)).context("the donor's file has no collision")?;
        ensure!(r.d.get(parts + 0x10) == Some(&LIST), "the donor's collision is not a list of parts");
        // a group has the hash of its bone, its first child and the end of its children, and a child has its part
        let mut on = vec![None; r.u16(parts + 0x98)? as usize];
        let (groups, children) = r.v(0x20).zip(r.v(0x28)).context("the groups of the donor's collision are missing")?;
        for g in (0..r.u16(0x34)? as usize).map(|g| groups + 0x70 * g) {
            let hash = r.u32(g + 8)?;
            let bone = bones.iter().position(|b| b.hash == hash);
            for child in r.u16(g + 0x1A)?..r.u16(g + 0x20)? {
                let k = r.u16(children + 0x50 * child as usize + 0x4A)?;
                *on.get_mut(k as usize).context("a group has collision parts that are not there")? = bone;
            }
        }
        Ok(File { d, virt, bones, own, inverse, parts, on })
    }

    fn r(&self) -> R<'_> {
        R { d: self.d, virt: self.virt }
    }

    fn at(&self, pointer: usize) -> Result<usize> {
        self.r().v(pointer).with_context(|| format!("the pointer at 0x{pointer:X} leads nowhere"))
    }

    fn floats<const N: usize>(&self, at: usize) -> Result<[f64; N]> {
        floats(&self.r(), at)
    }

    fn put(&mut self, at: usize, bytes: &[u8]) -> Result<()> {
        self.d.get_mut(at..at + bytes.len()).context("a place to write is past the end of the file")?.copy_from_slice(bytes);
        Ok(())
    }

    fn put_floats(&mut self, at: usize, floats: &[f64]) -> Result<()> {
        self.put(at, &floats.iter().flat_map(|&c| (c as f32).to_le_bytes()).collect::<Vec<u8>>())
    }

    /// Adds `by` to the place at `at`.
    fn shift(&mut self, at: usize, by: [f64; 3]) -> Result<()> {
        let old: [f64; 3] = self.floats(at)?;
        self.put_floats(at, &add(old, by))
    }

    /// Says how far the crash cage is from the new place of a bone at most.
    fn place(&mut self, job: &Job) -> Result<f64> {
        let wheels = self.carried()?;
        let all = wheels.concat();
        let before = self.gap(&all)?;
        let (mut changed, mut moved) = (BTreeSet::new(), Vec::new());
        for (name, &by) in WHEELS.iter().zip(&job.moves) {
            self.shift_wheel(name, by, &mut changed)?;
        }
        let off = self.recage(&wheels.into_iter().zip(job.moves).collect::<Vec<_>>())?;
        for (i, name) in WHEELS.iter().enumerate() {
            let bone = self.bone(name)?;
            let (by, from) = (job.moves[i], place_of(&self.bones[bone].world));
            let size = match job.sizes[i] {
                Some(size) => self.resize(bone, size, add(from, by), &mut changed)?,
                None => [1.0; 3],
            };
            moved.push(Moved { bone, by, from, size });
        }
        self.refit(&changed)?;
        self.meshes(&moved)?;
        self.reread()?;
        for m in &moved {
            let off = far(place_of(&self.bones[m.bone].world), add(m.from, m.by));
            ensure!(off < 1e-5, "{} is {off:.6} m from its new place", self.bones[m.bone].name);
        }
        ensure!(self.gap(&all)? < before + 1e-5, "the bones and their inverse binds do not agree any more");
        Ok(off)
    }

    /// Reads the bones again, from what is written now.
    fn reread(&mut self) -> Result<()> {
        let skeleton = self.at(self.at(0x18)? + 0x18)?;
        self.bones = bones(&self.r(), skeleton)?;
        Ok(())
    }

    /// Moves the bones of the number plates, and the thin box each one has in the collision. A vertex on one of them stays
    /// where it is drawn, as the bone's inverse bind changes with it. Says how far the crash cage is from the new place of a
    /// bone at most.
    fn plates(&mut self, by: [Option<[f64; 3]>; 2]) -> Result<f64> {
        let mut moved = Vec::<(Vec<usize>, [f64; 3])>::new();
        let mut tops = Vec::<(usize, [f64; 3], [f64; 3])>::new();
        for (names, by) in PLATES.iter().zip(by) {
            let Some(by) = by else { continue };
            let plate = place_of(&self.bones[self.bone(names[0])?].world);
            for name in *names {
                let Some(top) = self.bones.iter().position(|b| b.name == *name) else { continue };
                let from = place_of(&self.bones[top].world);
                // some lamps hang on their plate, and go with it
                if far(from, plate) > LIT || moved.iter().any(|(on, _)| on.contains(&top)) {
                    continue;
                }
                let under = self.under(top);
                ensure!(self.bones[top].parent.is_some() && !tops.iter().any(|(t, ..)| under.contains(t)), "{name} holds more than a number plate");
                tops.push((top, from, by));
                moved.push((under, by));
            }
        }
        self.carry(&tops, &moved, REACH)
    }

    /// Moves the hinge of a door, bonnet or boot, and the collision that is on it. The mirror, the latch and the like stay, as
    /// their cells of the crash cage are often too small for the move. Says how far the cage is from its new place at most.
    fn hinge(&mut self, hinge: &Hinge) -> Result<f64> {
        let own = self.bone(hinge.name)?;
        let from = place_of(&self.bones[own].world);
        // the bone it sags on goes with it. The zion2 has one 2 mm from the hinge
        let sag = hinge.name.strip_prefix("door_").map(|end| format!("door_droop_{end}"));
        let top = self.bones[own].parent.filter(|&p| Some(&self.bones[p].name) == sag.as_ref()).unwrap_or(own);
        let under = self.under(top);
        let more = |i: &usize| *i != own && (OPENS.contains(&self.bones[*i].name.as_str()) || WHEELS.contains(&self.bones[*i].name.as_str()));
        ensure!(self.bones[top].parent.is_some() && !under.iter().any(more), "the donor's {} holds more than that", hinge.name);
        let boxes = (0..self.on.len()).filter(|&k| self.on[k] == Some(own)).map(|k| self.part_box(k)).collect::<Result<Vec<_>>>()?;
        ensure!(!boxes.is_empty(), "the donor's {} has no collision", hinge.name);
        let (low, high) = span(boxes.into_iter().flat_map(|(low, high)| [low, high]));
        let part = sub(std::array::from_fn(|k| (low[k] + high[k]) / 2.0), from);
        // the donor says which way it turns, so with its hinge at the other end it would open into the car
        ensure!(part.iter().zip(hinge.part).map(|(a, b)| a * b).sum::<f64>() > 0.0, "the original has its hinge at the other end");
        self.carry(&[(top, place_of(&self.bones[top].world), hinge.by)], &[(BTreeSet::from([top, own]).into_iter().collect(), hinge.by)], LONG)
    }

    /// Moves the bone of a lamp to `to`. On one of the game's cars a turn signal hangs on its glass, and not the other way round.
    fn lamp(&mut self, name: &str, to: [f64; 3]) -> Result<f64> {
        let Some(own) = self.bones.iter().position(|b| b.name == name) else { return Ok(0.0) };
        let glass = |i: usize| self.bones[i].name.contains("glass");
        let top = self.bones[own].parent.filter(|&p| glass(p)).unwrap_or(own);
        ensure!(self.bones[top].parent.is_some(), "the donor's {name} is the whole car");
        let by = sub(to, place_of(&self.bones[own].world));
        if far(by, [0.0; 3]) < 1e-5 {
            return Ok(0.0);
        }
        let with = |i: usize| i == top || i == own || glass(i) && self.bones[i].parent.is_some_and(|p| p == top || p == own);
        let moved: Vec<usize> = (top..self.bones.len()).filter(|&i| with(i)).collect();
        self.carry(&[(top, place_of(&self.bones[top].world), by)], &[(moved, by)], REACH)
    }

    /// Moves bones. Each of `tops` is a bone, its place and how far it goes, and `moved` has that bone and those under it that
    /// go with it. The others under it stay where they are. A vertex stays where it is drawn, whatever bone it is on. The
    /// middle of a collision part can be `reach` from its bone. Says how far the crash cage is from the new place of a bone at
    /// most.
    fn carry(&mut self, tops: &[(usize, [f64; 3], [f64; 3])], moved: &[(Vec<usize>, [f64; 3])], reach: f64) -> Result<f64> {
        let all: Vec<usize> = tops.iter().flat_map(|t| self.under(t.0)).collect();
        let before = self.gap(&all)?;
        let mut changed = BTreeSet::new();
        for (&(top, from, by), (under, _)) in tops.iter().zip(moved) {
            self.shift_bone(top, under, by)?;
            for i in (top + 1..self.bones.len()).filter(|i| !under.contains(i)) {
                if self.bones[i].parent.is_some_and(|p| under.contains(&p)) {
                    self.shift_bone(i, &[], by.map(|c| -c))?;
                }
            }
            let name = self.bones[top].name.clone();
            self.shift_parts(under, by, (&name, from, reach), &mut changed)?;
        }
        if !changed.is_empty() {
            self.refit(&changed)?;
        }
        let off = self.recage(moved)?;
        self.reread()?;
        for &(top, from, by) in tops {
            let off = far(place_of(&self.bones[top].world), add(from, by));
            ensure!(off < 1e-5, "{} is {off:.6} m from its new place", self.bones[top].name);
        }
        ensure!(self.gap(&all)? < before + 1e-5, "the bones and their inverse binds do not agree any more");
        Ok(off)
    }

    fn bone(&self, name: &str) -> Result<usize> {
        self.bones.iter().position(|b| b.name == name).with_context(|| format!("the donor has no bone {name}"))
    }

    /// The bone that carries a wheel, and moves with it: the highest one over it that has none of the other wheels under
    /// it. It is never the first bone, which is the whole car. An axle that two wheels share stays where it is.
    fn carrier(&self, wheel: &str) -> Result<usize> {
        let own = self.bone(wheel)?;
        let wheels = WHEELS.iter().map(|w| self.bone(w)).collect::<Result<Vec<_>>>()?;
        let (mut top, mut at) = (None, self.bones[own].parent);
        while let Some(i) = at.filter(|&i| self.bones[i].parent.is_some()) {
            if self.under(i).iter().any(|b| *b != own && wheels.contains(b)) {
                break;
            }
            top = Some(i);
            at = self.bones[i].parent;
        }
        top.with_context(|| format!("the donor has no bone over {wheel} that is only that wheel's"))
    }

    /// The bone `top` and every bone under it.
    fn under(&self, top: usize) -> Vec<usize> {
        let mut on = vec![false; self.bones.len()];
        on[top] = true;
        // a parent comes before its bones
        for i in top + 1..on.len() {
            on[i] = self.bones[i].parent.is_some_and(|p| on[p]);
        }
        (top..on.len()).filter(|&i| on[i]).collect()
    }

    /// The bones that move with each wheel, in the order of `WHEELS`.
    fn carried(&self) -> Result<Vec<Vec<usize>>> {
        WHEELS.iter().map(|w| Ok(self.under(self.carrier(w)?))).collect()
    }

    /// The largest distance between the place of one of `bones` and what its inverse bind says.
    fn gap(&self, bones: &[usize]) -> Result<f64> {
        let mut worst = 0.0f64;
        for &i in bones {
            let bind = inverse(&matrix(&self.r(), self.inverse + 64 * i)?);
            worst = worst.max(far(place_of(&bind), place_of(&self.bones[i].world)));
        }
        Ok(worst)
    }

    /// Moves the bone `top` on the one it hangs on. `under` are the bones that get another place by it.
    fn shift_bone(&mut self, top: usize, under: &[usize], by: [f64; 3]) -> Result<()> {
        let b = &self.bones[top];
        // the move on the axes of the bone it hangs on
        let own: [f64; 3] = match b.parent {
            Some(p) => {
                let up = inverse(&self.bones[p].world);
                std::array::from_fn(|j| (0..3).map(|k| by[k] * up[k][j]).sum())
            }
            None => by,
        };
        let (record, translation) = (b.at + 0x10, add(b.translation, own));
        self.put_floats(record, &translation)?;
        self.shift(self.own + 64 * top + 48, own)?;
        for &i in under {
            let at = self.inverse + 64 * i;
            let m = matrix(&self.r(), at)?;
            let place: [f64; 3] = std::array::from_fn(|j| m[3][j] - (0..3).map(|k| by[k] * m[k][j]).sum::<f64>());
            self.put_floats(at + 48, &place)?;
        }
        // only the far file has this table
        if let Some(table) = self.r().v(0xA0) {
            ensure!(self.r().u16(table + 0x28)? as usize == self.bones.len(), "the far file's table is not one of the bones");
            let list = self.at(table + 0x20)?;
            for &i in under {
                self.shift(list + 0x30 * i + 0x10, by)?;
            }
        }
        Ok(())
    }

    /// Moves the bone that carries `wheel`, and all that is on it.
    fn shift_wheel(&mut self, wheel: &str, by: [f64; 3], changed: &mut BTreeSet<usize>) -> Result<()> {
        let (carrier, from) = (self.carrier(wheel)?, place_of(&self.bones[self.bone(wheel)?].world));
        let under = self.under(carrier);
        self.shift_bone(carrier, &under, by)?;
        self.shift_parts(&under, by, (wheel, from, REACH), changed)?;
        let ground = self.ground(from)?;
        self.shift(ground, by)
    }

    /// Moves the collision parts of the bones `under`, which are `what`, at `from`, and get as far as `reach` from there.
    /// Adds them to `changed`.
    fn shift_parts(&mut self, under: &[usize], by: [f64; 3], (what, from, reach): (&str, [f64; 3], f64), changed: &mut BTreeSet<usize>) -> Result<()> {
        // the parts have two lists of matrices, which can be one and the same
        let lists = BTreeSet::from([self.at(self.parts + 0x78)?, self.at(self.parts + 0x80)?]);
        for k in 0..self.on.len() {
            if let Some(b) = self.on[k].filter(|b| under.contains(b)) {
                let (low, high) = self.part_box(k)?;
                let off = far(std::array::from_fn(|a| (low[a] + high[a]) / 2.0), from);
                ensure!(off < reach, "the collision of {} is {off:.2} m from {what}, so it does not belong to it", self.bones[b].name);
                for list in &lists {
                    self.shift(list + 64 * k + 48, by)?;
                }
                changed.insert(k);
            }
        }
        Ok(())
    }

    /// Gives the bones that moved, each list with how far it went, their new places in the crash cage. After a hit a car's
    /// wheels are where the cage has them. A bone stays in the cells of its group. When these end before its place, it gets
    /// the closest one found in them.
    fn recage(&mut self, moved: &[(Vec<usize>, [f64; 3])]) -> Result<f64> {
        let Some(cage) = Cage::read(&self.r(), self.bones.len())? else { return Ok(0.0) };
        let list = self.at(self.at(0xA0)? + 0x20)?;
        let mut worst = 0.0f64;
        for (bones, by) in moved {
            if *by == [0.0; 3] {
                continue;
            }
            for &i in bones {
                let at = list + 0x30 * i;
                let Some((cell, was)) = spot(&self.r(), at)? else { continue };
                let new: [f64; 3] = self.floats(at + 0x10)?;
                let old = cage.place(cell, was)?;
                ensure!(far(add(old, *by), new) < LOOSE, "the donor's crash cage has {} at another place than its bones", self.bones[i].name);
                let (cell, to) = cage.find(cell, new)?.unwrap_or((cell, was));
                let steps = to.map(|c| (c * u16::MAX as f64).round_ties_even() as u16);
                self.put(at + 8, &[cell as u16, steps[2], steps[1], steps[0]].map(u16::to_le_bytes).concat())?;
                worst = worst.max(far(cage.place(cell, to)?, new));
            }
        }
        Ok(worst)
    }

    /// The point on the ground under a wheel at `wheel`. The feroci has its points 4 cm further out than the wheels.
    fn ground(&self, wheel: [f64; 3]) -> Result<usize> {
        let head = self.at(0x38)?;
        let (list, chassis) = (self.at(head)?, joaat("chassis"));
        let mut hits = Vec::new();
        for at in (0..self.r().u32(head + 0x10)? as usize).map(|k| list + 0x40 * k) {
            if self.r().u32(at + 0x38)? == chassis {
                let [x, y, z] = sub(self.floats(at + 0x10)?, wheel);
                if x.abs() < 0.06 && y.abs() < 0.02 && z < -0.2 {
                    hits.push(at + 0x10);
                }
            }
        }
        ensure!(hits.len() == 1, "{} points on the ground are under a wheel of the donor, not 1", hits.len());
        Ok(hits[0])
    }

    /// Gives the collision of the wheel on `bone` a new radius and half width, and puts the ground under it. Says how
    /// much larger the wheel is on each axis.
    fn resize(&mut self, bone: usize, [radius, half]: [f64; 2], wheel: [f64; 3], changed: &mut BTreeSet<usize>) -> Result<[f64; 3]> {
        let name = &self.bones[bone].name;
        let own: Vec<usize> = (0..self.on.len()).filter(|&k| self.on[k] == Some(bone)).collect();
        ensure!(own.len() == 1, "{name} has {} collision parts, not 1", own.len());
        let part = self.at(self.at(self.parts + 0x70)? + 8 * own[0])?;
        ensure!(self.d.get(part + 0x10) == Some(&DISC), "the collision of {name} is not a wheel's");
        // box, inertia for a mass of 1, and volume
        let disc = |radius: f64, half: f64| {
            let wide = 2.0 * half;
            let flat = (3.0 * radius * radius + wide * wide) / 12.0;
            ([half, radius, radius, half], [flat, radius * radius / 2.0, flat, std::f64::consts::PI * radius * radius * wide])
        };
        let ([old], [was, ..]): ([f64; 1], [f64; 1]) = (self.floats(part + 0x14)?, self.floats(part + 0x20)?);
        let (size, mass) = disc(old, was);
        let mut is = self.floats::<4>(part + 0x20)?.to_vec();
        is.extend(self.floats::<3>(part + 0x30)?.map(|c| -c));
        is.extend(self.floats::<4>(part + 0x60)?);
        let wanted = size.into_iter().chain([was, old, old]).chain(mass);
        ensure!(old > 0.0 && was > 0.0 && is.iter().zip(wanted).all(|(a, b)| (a - b).abs() <= 2e-5 * b.abs().max(1.0)), "the collision of {name} is not laid out like a wheel's");
        let (size, mass) = disc(radius, half);
        self.put_floats(part + 0x14, &[radius])?;
        self.put_floats(part + 0x20, &size)?;
        self.put_floats(part + 0x30, &[-half, -radius, -radius])?;
        self.put_floats(part + 0x60, &mass)?;
        let ground = self.ground(wheel)?;
        self.shift(ground, [0.0, 0.0, old - radius])?;
        changed.insert(own[0]);
        Ok([half / was, radius / old, radius / old])
    }

    /// The box of collision part `k` on the car.
    fn part_box(&self, k: usize) -> Result<Span> {
        let part = self.at(self.at(self.parts + 0x70)? + 8 * k)?;
        let (high, low): ([f64; 3], [f64; 3]) = (self.floats(part + 0x20)?, self.floats(part + 0x30)?);
        let m = matrix(&self.r(), self.at(self.parts + 0x78)? + 64 * k)?;
        Ok(span((0..8).map(|i| {
            let p: [f64; 3] = std::array::from_fn(|j| if i >> j & 1 == 1 { high[j] } else { low[j] });
            std::array::from_fn(|j| p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j])
        })))
    }

    /// Fits the collision's tree of boxes to the parts in `changed`. The boxes count steps from the tree's middle.
    fn refit(&mut self, changed: &BTreeSet<usize>) -> Result<()> {
        let tree = self.at(self.parts + 0xA0)?;
        let (list, n) = (self.at(tree + 0x50)?, self.r().u32(tree + 0x58)? as usize);
        let bytes = self.d.get(list..list + 16 * n).context("the collision's tree is past the end of the file")?;
        let mut nodes: Vec<Node> = bytes
            .chunks_exact(16)
            .map(|b| {
                let word = |k: usize| [b[2 * k], b[2 * k + 1]];
                Node { sides: std::array::from_fn(|k| i16::from_le_bytes(word(k))), number: u16::from_le_bytes(word(6)) as usize, part: b[14] != 0 }
            })
            .collect();
        let boxes = changed.iter().map(|&k| Ok((k, self.part_box(k)?))).collect::<Result<Vec<_>>>()?;
        let (mut middle, mut per): ([f64; 3], [f64; 3]) = (self.floats(tree + 0x20)?, self.floats(tree + 0x30)?);
        if !boxes.iter().all(|(_, b)| steps(b, middle, per).iter().all(|c| (i16::MIN as f64..=i16::MAX as f64).contains(c))) {
            let (old, step): ([f64; 3], [f64; 3]) = (middle, self.floats(tree + 0x40)?);
            (middle, per) = self.grow(tree, &boxes)?;
            for node in nodes.iter_mut().filter(|n| n.part) {
                let side = |k: usize| node.sides[k] as f64 * step[k % 3] + old[k % 3];
                node.sides = steps(&([side(0), side(1), side(2)], [side(3), side(4), side(5)]), middle, per).map(|c| c as i16);
            }
        }
        for node in nodes.iter_mut().filter(|n| n.part) {
            if let Some((_, b)) = boxes.iter().find(|(k, _)| *k == node.number) {
                node.sides = steps(b, middle, per).map(|c| c as i16);
            }
        }
        // a box holds the next one, and the one after all that is under that
        for i in (0..n).rev() {
            if nodes[i].part {
                continue;
            }
            let short = "the collision's tree stops too early";
            let a = nodes.get(i + 1).context(short)?;
            let b = nodes.get(i + 1 + if a.part { 1 } else { a.number }).context(short)?;
            let sides = std::array::from_fn(|k| if k < 3 { a.sides[k].min(b.sides[k]) } else { a.sides[k].max(b.sides[k]) });
            nodes[i].sides = sides;
        }
        for (i, node) in nodes.iter().enumerate() {
            self.put(list + 16 * i, &node.sides.map(i16::to_le_bytes).concat())?;
        }
        Ok(())
    }

    /// Makes the box of the whole collision hold `boxes` too, and says the tree's new middle and its steps a metre.
    /// The box is there twice, in the list of parts and in the tree.
    fn grow(&mut self, tree: usize, boxes: &[(usize, Span)]) -> Result<([f64; 3], [f64; 3])> {
        let parts = self.parts;
        let shape = |low: [f64; 3], high: [f64; 3]| {
            let (middle, half): ([f64; 3], [f64; 3]) = (std::array::from_fn(|k| (low[k] + high[k]) / 2.0), std::array::from_fn(|k| (high[k] - low[k]) / 2.0));
            let step = half.map(|h| h / i16::MAX as f64);
            let places = [(tree, low), (tree + 0x10, high), (tree + 0x20, middle), (tree + 0x30, step.map(|s| 1.0 / s)), (tree + 0x40, step), (parts + 0x20, high), (parts + 0x30, low), (parts + 0x40, middle)];
            (places, far(low, high) / 2.0)
        };
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-5 * b.abs().max(1e-3);
        let (low, high): ([f64; 3], [f64; 3]) = (self.floats(tree)?, self.floats(tree + 0x10)?);
        let (places, radius) = shape(low, high);
        let mut same = close(self.floats::<1>(parts + 0x14)?[0], radius);
        for (at, three) in places {
            same &= self.floats::<3>(at)?.into_iter().zip(three).all(|(a, b)| close(a, b));
        }
        ensure!(same, "a part leaves the box of the donor's collision, which is not laid out as expected");
        let (low, high) = span(boxes.iter().flat_map(|(_, b)| [b.0, b.1]).chain([low, high]));
        let (places, radius) = shape(low, high);
        for (at, three) in places {
            self.put_floats(at, &three)?;
        }
        self.put_floats(parts + 0x14, &[radius])?;
        Ok((self.floats(tree + 0x20)?, self.floats(tree + 0x30)?))
    }

    /// Moves the vertices that are on the wheels' bones, in every level.
    fn meshes(&mut self, moved: &[Moved]) -> Result<()> {
        let drawable = self.at(0x18)?;
        let mut seen = HashMap::new();
        for level in 0..4 {
            let Some(list) = self.r().v(drawable + 0x50 + 8 * level) else { continue };
            for model in 0..self.r().u16(list + 8)? as usize {
                let m = self.at(self.at(list)? + 8 * model)?;
                for geometry in 0..self.r().u16(m + 0x36)? as usize {
                    self.mesh(drawable, m, Place { level, model, geometry }, moved, &mut seen).with_context(|| format!("geometry {level}-{model}-{geometry}"))?;
                }
            }
        }
        Ok(())
    }

    /// `seen` has the vertices of the geometries before this one, and whether a wheel was in them.
    fn mesh(&mut self, drawable: usize, model: usize, place: Place, moved: &[Moved], seen: &mut HashMap<usize, bool>) -> Result<()> {
        let r = self.r();
        let count = r.u16(model + 0x36)? as usize;
        let g = self.at(self.at(model + 8)? + 8 * place.geometry)?;
        let vb = self.at(g + 8)?;
        let decl = self.at(vb + 0x40)?;
        let vd = r.p(vb + 0x18).context("the vertices are missing")?;
        let n = (r.u32(decl + 0x138)? >> 10) as usize;
        let row = r.v(model + 0x28).map(|rows| rows + 144 * place.geometry);
        let wheel = on_wheels(&r, decl, vd, n, row, moved)?;
        let any = wheel.iter().any(Option::is_some);
        let before = seen.insert(vd, any);
        ensure!(before.is_none() || before == Some(false) && !any, "a wheel's vertices are in two geometries");
        if !any {
            return Ok(());
        }
        ensure!(r.d.get(decl + 0xD0) == Some(&8), "the places of its vertices are not 8 bytes each");
        let three = |at: usize| -> Result<[f32; 3]> { Ok([r.f32(at)?, r.f32(at + 4)?, r.f32(at + 8)?]) };
        let mut grid = Grid { offset: three(vd + 0x60)?, scale: three(vd + 0x70)?, axes: field_axes(r.u32(vd + 0x6C)?)? };
        let data = vd + r.u32(decl)? as usize;
        let stored = (0..n).map(|v| r.u64(data + 8 * v)).collect::<Result<Vec<u64>>>()?;
        let old: Vec<[f64; 3]> = stored.iter().map(|&q| grid.unpack(q)).collect();
        // where each vertex goes, on the grid it has
        let (mut new, mut wanted, mut fits) = (stored.clone(), old.clone(), true);
        for v in 0..n {
            let Some(m) = wheel[v].map(|w| &moved[w]) else { continue };
            wanted[v] = std::array::from_fn(|j| m.from[j] + m.by[j] + (old[v][j] - m.from[j]) * m.size[j]);
            let was = fields(stored[v]);
            let to: [f64; 3] = std::array::from_fn(|k| match m.size {
                // a wheel that keeps its size keeps its shape to the last step
                [1.0, 1.0, 1.0] => was[k] as f64 + (m.by[grid.axes[k]] / grid.scale[k] as f64).round_ties_even(),
                _ => grid.cell(k, wanted[v]),
            });
            fits &= to.iter().zip(FIELD_MAX).all(|(s, most)| (0.0..=most).contains(s));
            new[v] = pack(to.map(|s| s.max(0.0) as u64));
        }
        if !fits {
            grid.refit(&wanted);
            new = wanted.iter().map(|&p| grid.pack(p)).collect();
        } else if new == stored {
            return Ok(());
        }
        let places: Vec<[f64; 3]> = new.iter().map(|&q| grid.unpack(q)).collect();

        // each group of triangles has a ball that holds it
        let md = r.p(self.at(self.at(g + 0x40)?)? + 0x18).context("the triangles are missing")?;
        let groups = r.u16(md)? as usize;
        let list = md + 12 + 16 * groups + 4 * r.u32(md + 4)? as usize;
        let (mut first, mut used, mut balls) = (0, BTreeSet::new(), Vec::new());
        for at in (0..groups).map(|k| md + 12 + 16 * k) {
            let size = (r.u16(at)? & 127) as usize + 1;
            let own = (first..first + size).map(|i| Ok(r.u16(list + 2 * i)? as usize)).collect::<Result<Vec<usize>>>()?;
            first += size;
            ensure!(own.iter().all(|&v| v < n), "a triangle has a vertex that is not there");
            used.extend(own.iter().copied());
            if fits && own.iter().all(|&v| wheel[v].is_none()) {
                continue;
            }
            let (xy, z) = (r.u32(at + 8)?, r.u16(at + 12)?);
            let middle = |c: [u32; 3]| c.map(|c| (c as f64 - 2048.0 + 0.5) / 16.0);
            let widest = |middle: [f64; 3]| own.iter().map(|&v| far(middle, places[v])).fold(0.0, f64::max);
            let radius = half::f16::from_bits(r.u16(at + 2)?).to_f64();
            if widest(middle([xy & 0xFFF, xy >> 12 & 0xFFF, z as u32 & 0xFFF])) - radius <= 1e-6 {
                continue;
            }
            let (lo, hi) = span(own.iter().map(|&v| places[v]));
            let c: [u32; 3] = std::array::from_fn(|j| ((lo[j] + hi[j]) * 8.0 + 2048.0 - 0.5).round_ties_even().clamp(0.0, 4095.0) as u32);
            balls.push((at, half_up(widest(middle(c)) + 1e-4), xy & 0xFF00_0000 | c[0] | c[1] << 12, z & 0xF000 | c[2] as u16));
        }

        // the boxes that a vertex is out of now
        let used: Vec<[f64; 3]> = used.into_iter().filter(|&v| !fits || wheel[v].is_some()).map(|v| places[v]).collect();
        let boxes = self.at(model + 0x18)?;
        let read = |at: usize| -> Result<Span> { Ok((floats(&r, at)?, floats(&r, at + 16)?)) };
        let holds = |b: &Span, p: &[f64; 3]| (0..3).all(|k| p[k] >= b.0[k] - SLACK && p[k] <= b.1[k] + SLACK);
        let own = read(boxes + if count > 1 { 32 * (place.geometry + 1) } else { 0 })?;
        let all = [own, read(boxes)?, read(drawable + 0x30)?];
        let grown = (!used.iter().all(|p| all.iter().all(|b| holds(b, p)))).then(|| span(used.iter().copied().chain([own.0, own.1])));
        let mut tilted = Vec::new();
        for at in tilted_boxes(&r, drawable, place)? {
            let axes: [[f64; 3]; 3] = [floats(&r, at + 0x20)?, floats(&r, at + 0x30)?, floats(&r, at + 0x40)?];
            let on: Vec<[f64; 3]> = used.iter().map(|p| axes.map(|a| a[0] * p[0] + a[1] * p[1] + a[2] * p[2])).collect();
            let b = read(at)?;
            if !on.iter().all(|p| holds(&b, p)) {
                tilted.push((at, span(on.into_iter().chain([b.0, b.1]))));
            }
        }

        for (v, q) in new.iter().enumerate().filter(|(v, q)| stored[*v] != **q) {
            self.put(data + 8 * v, &q.to_le_bytes())?;
        }
        if !fits {
            self.put(vd + 0x60, &grid.offset.map(f32::to_le_bytes).concat())?;
            self.put(vd + 0x70, &grid.scale.map(f32::to_le_bytes).concat())?;
        }
        for (at, radius, xy, z) in balls {
            self.put(at + 2, &radius.to_le_bytes())?;
            self.put(at + 8, &xy.to_le_bytes())?;
            self.put(at + 12, &z.to_le_bytes())?;
        }
        if let Some((lo, hi)) = grown {
            let was = self.d.clone();
            put_bounds(self.d, &R { d: &was, virt: self.virt }, drawable, model, count, place.geometry, lo.map(|c| c as f32), hi.map(|c| c as f32))?;
        }
        for (at, (lo, hi)) in tilted {
            self.put_floats(at, &lo)?;
            self.put_floats(at + 16, &hi)?;
        }
        Ok(())
    }
}

/// The crash cage of the far file: cells of eight points each. A bone in it has a cell, and says how far it is along the
/// cell's three axes, from 0 to 1.
pub(crate) struct Cage {
    points: Vec<[f64; 3]>,
    /// Bit 0 of a corner's number says which end of the first axis it is on, bit 1 of the second one, bit 2 of the third.
    cells: Vec<[usize; 8]>,
    /// The first cell of each group, and the one after its last.
    groups: Vec<(usize, usize)>,
}

impl Cage {
    /// None for a file without one.
    pub(crate) fn read(r: &R, bones: usize) -> Result<Option<Cage>> {
        if r.u64(0xE8)? == 0 {
            return Ok(None);
        }
        let head = r.v(0xE8).context("the donor's crash cage is not whole")?;
        let (at, list) = r.v(head + 0x10).zip(r.v(head + 0x30)).context("the donor's crash cage is not whole")?;
        let count = |k: usize| -> Result<usize> { Ok(r.u32(at + 4 * k)? as usize) };
        let (groups, points, cells) = (count(1)?, count(2)?, count(3)?);
        let own = [r.u16(head + 0x18)?, r.u16(head + 0x28)?, r.u16(head + 0x38)?].map(usize::from);
        ensure!(count(0)? == bones && own == [2 + points + cells, bones, groups], "the donor's crash cage is not laid out as expected");
        let first = at + 0x20 + 16 * points;
        let cage = Cage {
            points: (0..points).map(|k| floats(r, at + 0x20 + 16 * k)).collect::<Result<_>>()?,
            cells: (0..cells)
                .map(|c| {
                    let mut corners = [0; 8];
                    for (k, corner) in corners.iter_mut().enumerate() {
                        *corner = r.u16(first + 16 * c + 2 * k)? as usize;
                        ensure!(*corner < points, "a cell of the donor's crash cage has a point that is not there");
                    }
                    Ok(corners)
                })
                .collect::<Result<_>>()?,
            groups: (0..groups)
                .map(|g| {
                    let (size, first) = (r.u16(list + 8 * g + 4)? as usize, r.u16(list + 8 * g + 6)? as usize);
                    ensure!(first + size <= cells, "a group of the donor's crash cage has cells that are not there");
                    Ok((first, first + size))
                })
                .collect::<Result<_>>()?,
        };
        Ok(Some(cage))
    }

    /// The place `on` its axes in a cell.
    fn place(&self, cell: usize, on: [f64; 3]) -> Result<[f64; 3]> {
        let cell = self.cells.get(cell).context("a bone is in a cell of the crash cage that is not there")?;
        let mut out = [0.0; 3];
        for (k, &corner) in cell.iter().enumerate() {
            let share: f64 = (0..3).map(|i| if k >> i & 1 == 1 { on[i] } else { 1.0 - on[i] }).product();
            out = add(out, self.points[corner].map(|c| share * c));
        }
        Ok(out)
    }

    /// How far a place is from the one `on` the axes of a cell, in metres.
    pub(crate) fn off(&self, cell: usize, on: [f64; 3], place: [f64; 3]) -> Result<f64> {
        Ok(far(self.place(cell, on)?, place))
    }

    /// The first cell of the group that has a cell, and the one after its last.
    pub(crate) fn group(&self, cell: usize) -> Option<(usize, usize)> {
        self.groups.iter().find(|(first, end)| (*first..*end).contains(&cell)).copied()
    }

    /// How far a place is out of the box around a cell. The cell is as far from it or further.
    fn gap(&self, cell: usize, place: [f64; 3]) -> f64 {
        let (low, high) = span(self.cells[cell].iter().map(|&k| self.points[k]));
        far(std::array::from_fn(|k| place[k].clamp(low[k], high[k])), place)
    }

    /// Where a place is on the axes of a cell. Past 0 and 1 it is out of it.
    fn solve(&self, cell: usize, place: [f64; 3]) -> Result<Option<[f64; 3]>> {
        let mut on = [0.5; 3];
        for _ in 0..50 {
            let mut m = [[0.0, 0.0, 0.0, 0.0], [0.0; 4], [0.0; 4], [0.0, 0.0, 0.0, 1.0]];
            for (i, row) in m.iter_mut().take(3).enumerate() {
                let end = |c: f64| self.place(cell, std::array::from_fn(|k| if k == i { c } else { on[k] }));
                row[..3].copy_from_slice(&sub(end(1.0)?, end(0.0)?));
            }
            let (back, off) = (inverse(&m), sub(self.place(cell, on)?, place));
            let next: [f64; 3] = std::array::from_fn(|j| on[j] - (0..3).map(|k| off[k] * back[k][j]).sum::<f64>());
            let step = far(next, on);
            on = next;
            // a cell that is flat there, or a place far out of it
            if !on.iter().all(|c| c.abs() <= 50.0) {
                return Ok(None);
            }
            if step < 1e-13 {
                break;
            }
        }
        Ok((far(self.place(cell, on)?, place) < 1e-4).then_some(on))
    }

    /// The cell that has a place, out of the group of `cell`, and where it is on that one's axes. `cell` itself comes
    /// first when more than one has it. When none has it, the one that gets the closest to it.
    pub(crate) fn find(&self, cell: usize, place: [f64; 3]) -> Result<Option<(usize, [f64; 3])>> {
        let (first, end) = self.group(cell).context("a bone's cell is in no group of the crash cage")?;
        let mut best: Option<(f64, usize, [f64; 3])> = None;
        for c in std::iter::once(cell).chain((first..end).filter(|&c| c != cell)) {
            // all of a cell is between its corners
            if best.is_some_and(|b| self.gap(c, place) >= b.0) {
                continue;
            }
            let Some(on) = self.solve(c, place)? else { continue };
            let on = on.map(|a| a.clamp(0.0, 1.0));
            let off = far(self.place(c, on)?, place);
            if best.is_none_or(|b| off < b.0) {
                best = Some((off, c, on));
            }
            // it is in this one
            if off < 1e-9 {
                break;
            }
        }
        Ok(best.map(|(_, c, on)| (c, on)))
    }
}

/// The cell of the crash cage a bone is in, and where it is on the cell's axes. `at` is its record in the far file's
/// table, which has the axes from the last to the first. None for a bone that is not in the cage.
fn spot(r: &R, at: usize) -> Result<Option<(usize, [f64; 3])>> {
    let cell = r.u16(at + 8)?;
    let on = [r.u16(at + 14)?, r.u16(at + 12)?, r.u16(at + 10)?].map(|c| c as f64 / u16::MAX as f64);
    Ok((cell != u16::MAX).then_some((cell as usize, on)))
}

/// A box of the collision's tree.
struct Node {
    /// The low sides and the high ones.
    sides: [i16; 6],
    /// The part it holds, or how many boxes it is with all that are under it.
    number: usize,
    /// Whether it holds one part.
    part: bool,
}

/// The sides of a box in steps from `middle`, `per` of them a metre, rounded outwards.
fn steps(b: &Span, middle: [f64; 3], per: [f64; 3]) -> [f64; 6] {
    std::array::from_fn(|k| match k {
        0..3 => ((b.0[k] - middle[k]) * per[k]).floor(),
        _ => ((b.1[k - 3] - middle[k - 3]) * per[k - 3]).ceil(),
    })
}

/// The wheel each vertex of a geometry is on, a place in `moved`.
fn on_wheels(r: &R, decl: usize, vd: usize, n: usize, row: Option<usize>, moved: &[Moved]) -> Result<Vec<Option<usize>>> {
    let wheel = |bone: usize| moved.iter().position(|m| m.bone == bone);
    let byte = |at: usize| r.d.get(at).map(|&b| b as usize).context("the vertices are cut short");
    let stream = |slot: usize| -> Result<(usize, usize)> { Ok((vd + r.u32(decl + 4 * slot)? as usize, byte(decl + 0xD0 + slot)?)) };
    let (at, size) = stream(20)?;
    match size {
        // all of it is on the one bone its row names besides bone 0
        0 => {
            let Some(row) = row else { return Ok(vec![None; n]) };
            let bits = r.d.get(row..row + 144).context("the model's rows of bones are cut short")?;
            let on: Vec<usize> = (1..8 * bits.len()).filter(|b| bits[b / 8] >> (b % 8) & 1 == 1).collect();
            if let [bone] = on[..] {
                return Ok(vec![wheel(bone); n]);
            }
            ensure!(on.iter().all(|&b| wheel(b).is_none()), "it has a wheel and more, and does not say which vertex is on which");
            Ok(vec![None; n])
        }
        1 => (0..n).map(|v| Ok(wheel(byte(at + v)?))).collect(),
        2 => (0..n).map(|v| Ok(wheel(r.u16(at + 2 * v)? as usize))).collect(),
        4 | 8 | 16 => {
            ensure!(size != 4 || byte(decl + 0x104 + 20)? == 0x1E, "bone numbers of 4 bytes that are not four of 1 byte are not known");
            let (weights, four) = stream(16)?;
            ensure!(four == 4, "its vertices are on four bones each, without weights");
            (0..n)
                .map(|v| {
                    let mut on = Vec::new();
                    for k in 0..4 {
                        if byte(weights + 4 * v + k)? > 0 {
                            on.push(wheel(match size {
                                4 => byte(at + 4 * v + k)?,
                                8 => r.u16(at + 8 * v + 2 * k)? as usize,
                                _ => r.u32(at + 16 * v + 4 * k)? as usize,
                            }));
                        }
                    }
                    on.dedup();
                    ensure!(on.len() < 2, "a vertex is on a wheel and on another bone");
                    Ok(on.first().copied().flatten())
                })
                .collect()
        }
        s => bail!("bone numbers of {s} bytes are not known"),
    }
}

fn floats<const N: usize>(r: &R, at: usize) -> Result<[f64; N]> {
    let mut out = [0.0; N];
    for (k, c) in out.iter_mut().enumerate() {
        *c = r.f32(at + 4 * k)? as f64;
    }
    Ok(out)
}

/// The matrix at `at`. Its last column can hold something else, so that one is not read.
fn matrix(r: &R, at: usize) -> Result<Matrix> {
    let mut m = [[0.0; 4]; 4];
    for (k, row) in m.iter_mut().enumerate() {
        let [x, y, z] = floats(r, at + 16 * k)?;
        *row = [x, y, z, if k == 3 { 1.0 } else { 0.0 }];
    }
    Ok(m)
}

fn bones(r: &R, skeleton: usize) -> Result<Vec<Bone>> {
    let first = r.v(skeleton + 0x28).context("the donor's file has no bones")?;
    let mut out = Vec::<Bone>::new();
    for (i, b) in model::skeleton(r, skeleton)?.into_iter().enumerate() {
        let ([x, y, z, w], translation) = (b.rotation.map(f64::from), b.translation.map(f64::from));
        let turn = [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w)],
            [2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w)],
            [2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y)],
        ];
        let own: Matrix = std::array::from_fn(|k| match k {
            3 => [translation[0], translation[1], translation[2], 1.0],
            _ => {
                let s = b.scale[k] as f64;
                [turn[k][0] * s, turn[k][1] * s, turn[k][2] * s, 0.0]
            }
        });
        let world = b.parent.map_or(own, |p| then(&own, &out[p].world));
        out.push(Bone { at: first + 0x50 * i, name: b.name, hash: b.hash, parent: b.parent, translation, world });
    }
    Ok(out)
}

fn then(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}

/// What takes a point that went through `m` back.
fn inverse(m: &Matrix) -> Matrix {
    let [a, b, c, t] = m;
    let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    let r = [
        [(b[1] * c[2] - b[2] * c[1]) / det, (a[2] * c[1] - a[1] * c[2]) / det, (a[1] * b[2] - a[2] * b[1]) / det],
        [(b[2] * c[0] - b[0] * c[2]) / det, (a[0] * c[2] - a[2] * c[0]) / det, (a[2] * b[0] - a[0] * b[2]) / det],
        [(b[0] * c[1] - b[1] * c[0]) / det, (a[1] * c[0] - a[0] * c[1]) / det, (a[0] * b[1] - a[1] * b[0]) / det],
    ];
    let back = |j: usize| -(t[0] * r[0][j] + t[1] * r[1][j] + t[2] * r[2][j]);
    [[r[0][0], r[0][1], r[0][2], 0.0], [r[1][0], r[1][1], r[1][2], 0.0], [r[2][0], r[2][1], r[2][2], 0.0], [back(0), back(1), back(2), 1.0]]
}

fn place_of(m: &Matrix) -> [f64; 3] {
    [m[3][0], m[3][1], m[3][2]]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| a[k] + b[k])
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}

fn far(a: [f64; 3], b: [f64; 3]) -> f64 {
    sub(a, b).iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn span(points: impl IntoIterator<Item = [f64; 3]>) -> Span {
    points.into_iter().fold(([f64::MAX; 3], [f64::MIN; 3]), |(lo, hi), p| (std::array::from_fn(|k| lo[k].min(p[k])), std::array::from_fn(|k| hi[k].max(p[k]))))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::carwrite::tests::{fixture, jointed, DRAWABLE, JOINTED};

    /// The bones of a made car: the chassis, and each wheel under the bone that carries it.
    const BONES: [&str; 9] = ["chassis", "sus_dw_lf", "wheel_lf", "sus_dw_rf", "wheel_rf", "sus_dw_lr", "wheel_lr", "sus_dw_rr", "wheel_rr"];
    /// The same car with one bone over both rear wheels, and another name on the bones that carry them.
    const AXLE: [&str; 10] = ["chassis", "axle", "sus_dw_lf", "wheel_lf", "sus_dw_rf", "wheel_rf", "camber_lr", "wheel_lr", "camber_rr", "wheel_rr"];
    const PLACES: [[f64; 3]; 4] = [[0.25, 0.5, 0.0], [0.75, 0.5, 0.0], [0.25, -0.5, 0.0], [0.75, -0.5, 0.0]];
    /// As a file holds it.
    const RADIUS: f64 = 0.4f32 as f64;
    const HALF: f64 = 0.125;
    const INVERSE: usize = 0x1800;
    const CHILDREN: usize = 0x1B00;
    const OWN: usize = 0x2000;
    const PARTS: usize = 0x3100;
    const BOUNDS: usize = 0x3600;
    const MATRICES: usize = 0x3C00;
    const TREE: usize = 0x4000;
    const NODES: usize = 0x4100;
    const GROUND: usize = 0x4240;
    const TABLE: usize = 0x4500;
    const CAGE: usize = 0x4800;
    /// The sides of the cells of the crash cage.
    const ENDS: [f64; 4] = [0.0, 2.98, 5.98, 9.0];
    /// The vertices of the two geometries: the first one is on the right front wheel as a whole, and of the second one
    /// the first three are on the left front wheel and the last one is on the chassis.
    const DATA: [usize; 2] = [JOINTED, JOINTED + 0x200];

    fn put(d: &mut [u8], at: usize, bytes: &[u8]) {
        d[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn words(d: &mut [u8], at: usize, list: &[f64]) {
        put(d, at, &list.iter().flat_map(|&c| (c as f32).to_le_bytes()).collect::<Vec<u8>>());
    }

    fn pointer(d: &mut [u8], at: usize, to: usize) {
        put(d, at, &(0x5000_0000 + to as u64).to_le_bytes());
    }

    /// A car with four wheels, as its blocks: what `carwrite` makes for its tests, with bones, collision, the points on
    /// the ground, the far file's table and its crash cage.
    pub(crate) fn car() -> (Vec<u8>, usize) {
        made(&BONES)
    }

    fn made(names: &[&str]) -> (Vec<u8>, usize) {
        // the axle comes before all the other bones on the chassis
        let axle = names.len() - BONES.len();
        let count = (names.len() as u16).to_le_bytes();
        assert_eq!(fixture().len(), 0x1400);
        let mut d = jointed(1, 3);
        let turned = std::f64::consts::FRAC_1_SQRT_2;
        d[0x1000..JOINTED].fill(0);
        for (at, to) in [(0xB30, INVERSE), (0xB38, OWN), (0x10, 0x3000), (0x3020, PARTS), (0x20, 0x3200), (0x28, CHILDREN), (0x38, 0x4200), (0x4200, GROUND), (0xA0, 0x4480), (0x44A0, TABLE), (0xE8, CAGE), (CAGE + 0x10, CAGE + 0x80), (CAGE + 0x30, CAGE + 0x60)] {
            pointer(&mut d, at, to);
        }
        put(&mut d, 0xB6C, &count);
        put(&mut d, 0x44A8, &count);
        for (i, name) in names.iter().enumerate() {
            let (at, text) = (0x1000 + 0x50 * i, 0x2800 + 0x20 * i);
            put(&mut d, text, name.as_bytes());
            pointer(&mut d, at + 0x30, text);
            put(&mut d, at + 0x1C, &joaat(name).to_le_bytes());
            // the chassis is turned a quarter round, so a move on the car is another one on its bones
            // and the axle another quarter
            let on = i.saturating_sub(axle);
            let (parent, turn, place) = match i {
                0 => (-1, [0.0, 0.0, turned, turned], [0.0; 3]),
                _ if on == 0 => (0, [0.0, 0.0, turned, turned], [-0.5, -0.5, -0.25]),
                _ if on % 2 == 1 && axle == 1 && on > 4 => (1, [0.0, 0.0, 0.0, 1.0], [0.5 - PLACES[on / 2][0], 0.0, 0.0]),
                _ if on % 2 == 1 => (0, [0.0, 0.0, 0.0, 1.0], [PLACES[on / 2][1], -PLACES[on / 2][0], -0.25]),
                _ => (i as i16 - 1, [0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.25]),
            };
            put(&mut d, at + 0x46, &(parent as i16).to_le_bytes());
            words(&mut d, at, &turn);
            words(&mut d, at + 0x10, &place);
            words(&mut d, at + 0x20, &[1.0; 3]);
            words(&mut d, OWN + 64 * i + 48, &place);
            words(&mut d, TABLE + 0x30 * i + 0x10, &[along(i, axle), 0.0, 0.0]);
        }
        // Cell 0 has all the places of the table, but it is in a group with no bone. The three others are in a row and
        // share their sides. The last side is three times as wide as the others.
        for (at, n) in [(0x18, 22u16), (0x28, names.len() as u16), (0x38, 2)] {
            put(&mut d, CAGE + at, &n.to_le_bytes());
        }
        put(&mut d, CAGE + 0x60, &[0u16, 0, 1, 0, 0, 0, 3, 1].map(u16::to_le_bytes).concat());
        put(&mut d, CAGE + 0x80, &[names.len() as u32, 2, 16, 4].map(u32::to_le_bytes).concat());
        for (p, (x, wide)) in ENDS.into_iter().zip([1.0, 1.0, 1.0, 3.0]).enumerate() {
            for (k, (y, z)) in [(-2.0, -1.0), (2.0, -1.0), (-2.0, 3.0), (2.0, 3.0)].into_iter().enumerate() {
                words(&mut d, CAGE + 0xA0 + 16 * (4 * p + k), &[x, y * wide, z]);
            }
        }
        for (c, [a, b]) in [[0u16, 12], [0, 4], [4, 8], [8, 12]].into_iter().enumerate() {
            put(&mut d, CAGE + 0x1A0 + 16 * c, &[a, b, a + 1, b + 1, a + 2, b + 2, a + 3, b + 3].map(u16::to_le_bytes).concat());
        }
        for i in 0..names.len() {
            // the chassis is not in the cage
            let (cell, x) = (if i == 0 { u16::MAX } else { [1, 1, 1, 2, 2, 2, 3, 3, 3][i - axle] }, along(i, axle));
            let along = if i > 0 { (x - ENDS[cell as usize - 1]) / (ENDS[cell as usize] - ENDS[cell as usize - 1]) } else { 0.0 };
            put(&mut d, TABLE + 0x30 * i + 8, &[cell, 16384, 32768, (along * 65535.0).round() as u16].map(u16::to_le_bytes).concat());
        }
        let all = bones(&R { d: &d, virt: JOINTED }, 0xB00).unwrap();
        for (i, b) in all.iter().enumerate() {
            words(&mut d, INVERSE + 64 * i, &inverse(&b.world).concat());
        }
        // the box of the chassis, and a disc for each wheel
        (d[PARTS + 0x10], d[BOUNDS + 0x10]) = (LIST, 3);
        put(&mut d, PARTS + 0x98, &5u16.to_le_bytes());
        put(&mut d, 0x34, &5u16.to_le_bytes());
        put(&mut d, 0x4210, &5u32.to_le_bytes());
        for (at, to) in [(0x70, 0x3500), (0x78, MATRICES), (0x80, MATRICES), (0xA0, TREE)] {
            pointer(&mut d, PARTS + at, to);
        }
        words(&mut d, BOUNDS + 0x20, &[1.0, 1.0, 0.5]);
        words(&mut d, BOUNDS + 0x30, &[-1.0, -1.0, -0.25]);
        for k in 0..5 {
            let (part, group, matrix, ground) = (BOUNDS + 0x80 * k, 0x3200 + 0x70 * k, MATRICES + 64 * k, GROUND + 0x40 * k);
            let place = if k == 0 { [0.0; 3] } else { PLACES[k - 1] };
            pointer(&mut d, 0x3500 + 8 * k, part);
            put(&mut d, group + 8, &joaat(names[if k == 0 { 0 } else { 2 * k + axle }]).to_le_bytes());
            // the children are in another order than the parts
            let child = 4 - k;
            put(&mut d, group + 0x1A, &(child as u16).to_le_bytes());
            put(&mut d, group + 0x20, &(child as u16 + 1).to_le_bytes());
            put(&mut d, CHILDREN + 0x50 * child + 0x4A, &(k as u16).to_le_bytes());
            words(&mut d, matrix, &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
            words(&mut d, matrix + 48, &place);
            words(&mut d, ground + 0x10, &[place[0], place[1], place[2] - RADIUS]);
            // the first one is on another bone
            put(&mut d, ground + 0x38, &joaat(if k == 0 { "bodyshell" } else { "chassis" }).to_le_bytes());
            if k > 0 {
                let flat = (3.0 * RADIUS * RADIUS + 4.0 * HALF * HALF) / 12.0;
                d[part + 0x10] = DISC;
                words(&mut d, part + 0x14, &[RADIUS]);
                words(&mut d, part + 0x20, &[HALF, RADIUS, RADIUS, HALF, -HALF, -RADIUS, -RADIUS]);
                words(&mut d, part + 0x60, &[flat, RADIUS * RADIUS / 2.0, flat, std::f64::consts::PI * RADIUS * RADIUS * 2.0 * HALF]);
            }
        }
        // the tree: a box holds a part and the next box
        for (i, (number, part)) in [(9, 0), (0, 1), (7, 0), (1, 1), (5, 0), (2, 1), (3, 0), (3, 1), (4, 1)].into_iter().enumerate() {
            put(&mut d, NODES + 16 * i + 12, &[number, 0, part, 0]);
        }
        pointer(&mut d, TREE + 0x50, NODES);
        put(&mut d, TREE + 0x58, &9u32.to_le_bytes());
        let (low, high) = ([-1.0, -1.0, -0.4], [1.0, 1.0, 0.5]);
        let (middle, half) = ([0, 1, 2].map(|k| (low[k] + high[k]) / 2.0), [0, 1, 2].map(|k| (high[k] - low[k]) / 2.0));
        for (at, three) in [(TREE, low), (TREE + 0x10, high), (TREE + 0x20, middle), (TREE + 0x30, half.map(|h| 32767.0 / h)), (TREE + 0x40, half.map(|h| h / 32767.0)), (PARTS + 0x20, high), (PARTS + 0x30, low), (PARTS + 0x40, middle)] {
            words(&mut d, at, &three);
        }
        words(&mut d, PARTS + 0x14, &[far(low, high) / 2.0]);
        File::new(&mut d, JOINTED).unwrap().refit(&(0..5).collect()).unwrap();
        // the first geometry is on one bone as a whole, the second one says it for each vertex
        d[0xC00..0xC00 + 144].fill(0);
        d[0xC00] = 1 | 1 << (4 + axle);
        d[0xC00 + 144] = 1 | 1 << (2 + axle);
        put(&mut d, DATA[1] + 0xE8, &[2 + axle as u8, 2 + axle as u8, 2 + axle as u8, 0]);
        for i in 0..2 {
            words(&mut d, 0x280 + 0x50 * i, &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        }
        (d, JOINTED)
    }

    /// How far along the table has a bone.
    fn along(bone: usize, axle: usize) -> f64 {
        if bone == 1 && axle == 1 { 0.5 } else { bone.saturating_sub(axle) as f64 }
    }

    /// Puts the left front wheel right on the chassis, at the same place.
    pub(crate) fn loose(d: &mut [u8]) {
        put(d, 0x1000 + 0x50 * 2 + 0x46, &[0; 2]);
        for at in [0x1000 + 0x50 * 2 + 0x10, OWN + 64 * 2 + 48] {
            words(d, at, &[PLACES[0][1], -PLACES[0][0], 0.0]);
        }
    }

    fn vertices(d: &[u8], geometry: usize) -> Vec<[f64; 3]> {
        let (r, at) = (R { d, virt: JOINTED }, DATA[geometry]);
        let three = |at: usize| [0, 4, 8].map(|k| r.f32(at + k).unwrap());
        let grid = Grid { offset: three(at + 0x60), scale: three(at + 0x70), axes: field_axes(r.u32(at + 0x6C).unwrap()).unwrap() };
        (0..4).map(|v| grid.unpack(r.u64(at + 0x80 + 8 * v).unwrap())).collect()
    }

    fn close(a: [f64; 3], b: [f64; 3]) {
        assert!(far(a, b) < 1e-4, "{a:?} is not {b:?}");
    }

    /// Checks all that holds a wheel's place or its size.
    fn checked(d: &mut Vec<u8>, places: [[f64; 3]; 4], sizes: [[f64; 2]; 4]) {
        let file = File::new(d, JOINTED).unwrap();
        assert!(file.gap(&file.carried().unwrap().concat()).unwrap() < 1e-5);
        let axle = file.bones.len() - BONES.len();
        let three = |at: usize| file.floats::<3>(at).unwrap();
        for (w, (place, [radius, half])) in places.into_iter().zip(sizes).enumerate() {
            let k = w + 1;
            let wheel = 2 * k + axle;
            close(place_of(&file.bones[wheel].world), place);
            close(three(OWN + 64 * (wheel - 1) + 48), file.bones[wheel - 1].translation);
            close(three(OWN + 64 * wheel + 48), [0.0, 0.0, 0.25]);
            close(three(MATRICES + 64 * k + 48), place);
            close(three(GROUND + 0x40 * k + 0x10), add(place, [0.0, 0.0, -radius]));
            for i in [wheel - 1, wheel] {
                close(three(TABLE + 0x30 * i + 0x10), add([along(i, axle), 0.0, 0.0], sub(place, PLACES[w])));
            }
            let part = BOUNDS + 0x80 * k;
            close(three(part + 0x20), [half, radius, radius]);
            close(three(part + 0x30), [-half, -radius, -radius]);
            assert!((file.floats::<1>(part + 0x14).unwrap()[0] - radius).abs() < 1e-6);
            let volume = std::f64::consts::PI * radius * radius * 2.0 * half;
            assert!((file.floats::<1>(part + 0x6C).unwrap()[0] - volume).abs() < 1e-5);
        }
        // every bone in the crash cage is at the place the table says, and in its own group
        let cage = Cage::read(&file.r(), file.bones.len()).unwrap().unwrap();
        assert!(spot(&file.r(), TABLE).unwrap().is_none());
        for i in 1..file.bones.len() {
            let (cell, on) = spot(&file.r(), TABLE + 0x30 * i).unwrap().unwrap();
            assert!((1..4).contains(&cell), "bone {i} is in cell {cell}");
            close(cage.place(cell, on).unwrap(), three(TABLE + 0x30 * i + 0x10));
        }
        // the chassis and its point stay, and so does an axle
        close(place_of(&file.bones[0].world), [0.0; 3]);
        if axle == 1 {
            close(place_of(&file.bones[1].world), [0.5, -0.5, -0.25]);
            close(place_of(&inverse(&matrix(&file.r(), INVERSE + 64).unwrap())), [0.5, -0.5, -0.25]);
            close(three(OWN + 64 + 48), [-0.5, -0.5, -0.25]);
            close(three(TABLE + 0x30 + 0x10), [0.5, 0.0, 0.0]);
        }
        close(three(GROUND + 0x10), [0.0, 0.0, -RADIUS]);
        boxed(&file);
        // the balls of the triangles, and the boxes of the geometry, the model and the car, hold the vertices
        for g in 0..2 {
            let (r, points) = (file.r(), vertices(file.d, g));
            let md = DATA[g] + 0x180;
            let groups = r.u16(md).unwrap() as usize;
            let (list, mut first) = (md + 12 + 16 * groups + 4 * r.u32(md + 4).unwrap() as usize, 0);
            for at in (0..groups).map(|k| md + 12 + 16 * k) {
                let (xy, z, radius) = (r.u32(at + 8).unwrap(), r.u16(at + 12).unwrap(), half::f16::from_bits(r.u16(at + 2).unwrap()).to_f64());
                let ball = [xy & 0xFFF, xy >> 12 & 0xFFF, z as u32 & 0xFFF].map(|c| (c as f64 - 2047.5) / 16.0);
                for _ in 0..(r.u16(at).unwrap() & 127) + 1 {
                    let p = points[r.u16(list + 2 * first).unwrap() as usize];
                    assert!(far(ball, p) <= radius + 1e-6, "{p:?} is out of its ball");
                    first += 1;
                }
            }
            for at in [0x180, 0x180 + 32 * (g + 1), DRAWABLE + 0x30, 0x280 + 0x50 * g] {
                let (lo, hi) = (three(at), three(at + 16));
                assert!(points.iter().all(|p| (0..3).all(|k| p[k] >= lo[k] - 2e-5 && p[k] <= hi[k] + 2e-5)), "a vertex is out of the box at {at:X}");
            }
        }
    }

    /// Checks that each box of the collision's tree holds its part and is no more than a step larger, and that the first
    /// one holds all.
    fn boxed(file: &File) {
        let three = |at: usize| file.floats::<3>(at).unwrap();
        let (middle, step, low, high) = (three(TREE + 0x20), three(TREE + 0x40), three(TREE), three(TREE + 0x10));
        let node = |i: usize| -> Span {
            let side = |k: usize| i16::from_le_bytes([file.d[NODES + 16 * i + 2 * k], file.d[NODES + 16 * i + 2 * k + 1]]) as f64 * step[k % 3] + middle[k % 3];
            ([side(0), side(1), side(2)], [side(3), side(4), side(5)])
        };
        for (i, k) in [(1, 0), (3, 1), (5, 2), (7, 3), (8, 4)] {
            let (part, own, all) = (file.part_box(k).unwrap(), node(i), node(0));
            for a in 0..3 {
                let small = 2.0 * step[a] + 1e-6;
                assert!(own.0[a] <= part.0[a] + 1e-6 && own.0[a] >= part.0[a] - small, "part {k}: {own:?} is not {part:?}");
                assert!(own.1[a] >= part.1[a] - 1e-6 && own.1[a] <= part.1[a] + small, "part {k}: {own:?} is not {part:?}");
                assert!(all.0[a] <= own.0[a] && all.1[a] >= own.1[a]);
                assert!(low[a] <= part.0[a] + 1e-6 && high[a] >= part.1[a] - 1e-6);
            }
        }
        for (at, three) in [(PARTS + 0x20, high), (PARTS + 0x30, low), (PARTS + 0x40, middle)] {
            close(file.floats(at).unwrap(), three);
        }
    }

    const STAY: Job = Job { moves: [[0.0; 3]; 4], sizes: [None; 4] };
    const SAME: [[f64; 2]; 4] = [[RADIUS, HALF]; 4];

    fn placed(job: &Job) -> Vec<u8> {
        let mut files = [car()];
        place(&mut files, job).unwrap();
        std::mem::take(&mut files[0].0)
    }

    #[test]
    fn wheels_that_stay_change_nothing() {
        checked(&mut car().0, PLACES, SAME);
        // nor does the size they have
        for sizes in [[None; 4], [Some([RADIUS, HALF]); 4]] {
            let (old, new) = (car().0, placed(&Job { sizes, ..STAY }));
            assert_eq!((0..old.len()).filter(|&i| old[i] != new[i]).map(|i| format!("{i:X}: {:X} {:X}", old[i], new[i])).collect::<Vec<_>>(), [""; 0]);
        }
    }

    #[test]
    fn wheels_move_with_all_that_holds_them() {
        let moves = [[0.05, -0.1, 0.02], [-0.05, 0.1, 0.0], [0.0, 0.0, -0.03], [0.0; 3]];
        let mut d = placed(&Job { moves, ..STAY });
        checked(&mut d, std::array::from_fn(|i| add(PLACES[i], moves[i])), SAME);
        let (old, own) = (car().0, vertices(&d, 1));
        for v in 0..4 {
            close(vertices(&d, 0)[v], add(vertices(&old, 0)[v], moves[1]));
            close(own[v], if v < 3 { add(vertices(&old, 1)[v], moves[0]) } else { vertices(&old, 1)[v] });
        }
        assert_eq!(d.len(), old.len());
    }

    /// The point on the ground can be a bit further out than the wheel. It moves along and stays that far out.
    #[test]
    fn the_ground_can_be_beside_the_wheel() {
        let at = GROUND + 0x40 + 0x10;
        let beside = |out: f64| {
            let mut files = [car()];
            words(&mut files[0].0, at, &[PLACES[0][0] - out]);
            place(&mut files, &Job { moves: [[0.05, -0.1, 0.02], [0.0; 3], [0.0; 3], [0.0; 3]], ..STAY }).map(|_| std::mem::take(&mut files[0].0))
        };
        let d = beside(0.045).unwrap();
        let r = R { d: &d, virt: JOINTED };
        close([0, 4, 8].map(|k| r.f32(at + k).unwrap() as f64), add(PLACES[0], [0.005, -0.1, 0.02 - RADIUS]));
        let e = format!("{:#}", beside(0.07).unwrap_err());
        assert!(e.contains("0 points on the ground"), "{e}");
    }

    /// Both rear wheels hang on one bone. Each one goes its own way and that bone stays.
    #[test]
    fn wheels_on_one_axle_move_one_by_one() {
        let moves = [[0.05, -0.1, 0.02], [-0.05, 0.1, 0.0], [0.03, 0.04, -0.03], [-0.02, 0.06, 0.05]];
        let sizes = [[0.3, 0.1], [0.2, 0.0625], [0.45, 0.15], [0.35, 0.15]];
        let mut files = [made(&AXLE)];
        checked(&mut files[0].0, PLACES, SAME);
        assert!(place(&mut files, &Job { moves, sizes: sizes.map(Some) }).unwrap() < 1e-4);
        checked(&mut files[0].0, std::array::from_fn(|i| add(PLACES[i], moves[i])), sizes);
        let file = File::new(&mut files[0].0, JOINTED).unwrap();
        assert_eq!(WHEELS.map(|w| file.bones[file.carrier(w).unwrap()].name.clone()), ["sus_dw_lf", "sus_dw_rf", "camber_lr", "camber_rr"]);
        // the vertices are where they go on the other car
        let other = placed(&Job { moves, sizes: sizes.map(Some) });
        for g in 0..2 {
            assert_eq!(vertices(&files[0].0, g), vertices(&other, g));
        }
        // the box in the middle of the car is on the bone of one wheel, and must not go with it
        let mut files = [made(&AXLE)];
        put(&mut files[0].0, 0x3208, &joaat("camber_lr").to_le_bytes());
        let e = format!("{:#}", place(&mut files, &STAY).unwrap_err());
        assert!(e.contains("the collision of camber_lr is 0.57 m from wheel_lr"), "{e}");
    }

    /// The made car with four bone numbers and four weights of a byte each for a vertex of its second geometry.
    fn weighted(numbers: [[u8; 4]; 4], weights: [[u8; 4]; 4], format: u8) -> [(Vec<u8>, usize); 1] {
        let (mut d, virt) = car();
        let decl = 0x900;
        for (slot, format, bytes) in [(20, format, numbers), (16, 0x1C, weights)] {
            let at = (d.len() - DATA[1]) as u32;
            put(&mut d, decl + 4 * slot, &at.to_le_bytes());
            (d[decl + 0xD0 + slot], d[decl + 0x104 + slot]) = (4, format);
            d.extend(bytes.concat());
        }
        [(d, virt)]
    }

    #[test]
    fn bone_numbers_of_a_byte_with_weights_are_read() {
        let job = Job { moves: [[0.05, -0.1, 0.02]; 4], sizes: [Some([0.3, 0.1]); 4] };
        let (numbers, weights) = ([[2, 0, 0, 0], [7, 2, 7, 7], [2, 2, 0, 0], [0, 2, 0, 0]], [[255, 0, 0, 0], [0, 255, 0, 0], [128, 127, 0, 0], [255, 0, 0, 0]]);
        let mut files = weighted(numbers, weights, 0x1E);
        place(&mut files, &job).unwrap();
        assert_eq!(vertices(&files[0].0, 1), vertices(&placed(&job), 1));
        // half of the third vertex is on the chassis
        let mut half = numbers;
        half[2][1] = 0;
        for (numbers, format, says) in [(half, 0x1E, "a vertex is on a wheel and on another bone"), (numbers, 0x1C, "bone numbers of 4 bytes")] {
            let e = format!("{:#}", place(&mut weighted(numbers, weights, format), &job).unwrap_err());
            assert!(e.contains(says), "{e}");
        }
    }

    #[test]
    fn a_bone_gets_its_new_place_in_the_crash_cage() {
        let cell = |d: &[u8], i: usize| -> [u16; 4] { std::array::from_fn(|k| R { d, virt: JOINTED }.u16(TABLE + 0x30 * i + 8 + 2 * k).unwrap()) };
        // the right front wheel's first bone goes from x 3 to x 2.95, over the side of its cell
        let mut files = [car()];
        let off = place(&mut files, &Job { moves: [[0.0; 3], [-0.05, 0.5, 0.9], [0.0; 3], [0.0; 3]], ..STAY }).unwrap();
        assert!(off < 1e-4, "{off}");
        let (old, new) = (car().0, &files[0].0);
        assert_eq!((cell(&old, 3)[0], cell(new, 3)[0]), (2, 1));
        // the third axis, the second one and the first one
        assert_eq!(cell(new, 3)[1..], [1.9 / 4.0, 2.5 / 4.0, 2.95 / 2.98].map(|c| (c * 65535.0f64).round_ties_even() as u16));
        for i in [0, 1, 2, 5, 6, 7, 8] {
            assert_eq!(cell(new, i), cell(&old, i));
        }
        // the right rear one leaves the cage at x 9, and gets the closest place that is in it
        let mut files = [car()];
        let off = place(&mut files, &Job { moves: [[0.0; 3], [0.0; 3], [0.0; 3], [1.5, 0.0, 0.0]], ..STAY }).unwrap();
        assert!((off - 0.5).abs() < 1e-3, "{off}");
        assert_eq!((cell(&files[0].0, 8)[0], cell(&files[0].0, 8)[3]), (3, u16::MAX));
        // a file without a cage
        let mut files = [car()];
        put(&mut files[0].0, 0xE8, &[0; 8]);
        assert_eq!(place(&mut files, &Job { moves: [[0.05; 3]; 4], ..STAY }).unwrap(), 0.0);
        assert_eq!(cell(&files[0].0, 3), cell(&old, 3));
    }

    #[test]
    fn a_place_outside_the_crash_cage_gets_the_closest_one_in_it() {
        // two boxes side by side with a gap of 1 m: one is 10 m long, the other one 0.5 m
        let cell = |from: f64, to: f64| (0..8).map(move |k| [if k & 1 == 1 { to } else { from }, (k >> 1 & 1) as f64, (k >> 2) as f64]);
        let corners = |n: usize| std::array::from_fn(|k| 8 * n + k);
        let mut cage = Cage { points: cell(0.0, 10.0).chain(cell(11.0, 11.5)).collect(), cells: vec![corners(0), corners(1)], groups: vec![(0, 2)] };
        // the short one is closer in metres, the long one in parts of its length
        let (c, on) = cage.find(0, [10.6, 0.5, 0.25]).unwrap().unwrap();
        assert_eq!(c, 1);
        close(on, [0.0, 0.5, 0.25]);
        close(cage.place(c, on).unwrap(), [11.0, 0.5, 0.25]);
        // a flat cell has no place in it, and the next one is asked
        cage.points[..8].fill([0.0; 3]);
        assert!(cage.solve(0, [1.0, 0.0, 0.0]).unwrap().is_none());
        assert_eq!(cage.find(0, [11.25, 0.5, 0.25]).unwrap().unwrap().0, 1);
        cage.groups = vec![(0, 1)];
        assert!(cage.find(0, [11.25, 0.5, 0.25]).unwrap().is_none());
    }

    #[test]
    fn a_wheel_gets_another_size_around_its_middle() {
        let sizes = [[0.3, 0.1], [0.2, 0.0625], [RADIUS, HALF], [0.35, 0.15]];
        let job = Job { moves: [[0.0; 3]; 4], sizes: [Some(sizes[0]), Some(sizes[1]), None, Some(sizes[3])] };
        let mut d = placed(&job);
        checked(&mut d, PLACES, sizes);
        // half as wide and half as high, around the wheel's place
        let (old, new) = (vertices(&car().0, 0), vertices(&d, 0));
        for (a, b) in old.into_iter().zip(new) {
            close(b, std::array::from_fn(|k| PLACES[1][k] + (a[k] - PLACES[1][k]) / 2.0));
        }
        close(vertices(&d, 1)[3], vertices(&car().0, 1)[3]);
    }

    /// Its vertices leave the grid they are on, and the wheel leaves every box.
    #[test]
    fn a_larger_wheel_makes_its_grid_and_boxes_larger() {
        let moves = [[-0.5, 0.75, -0.5], [0.5, 0.75, -0.5], [-0.5, -0.75, -0.5], [0.5, -0.75, -0.5]];
        let sizes = [[1.2, 0.5]; 4];
        let mut d = placed(&Job { moves, sizes: sizes.map(Some) });
        let places: [[f64; 3]; 4] = std::array::from_fn(|i| add(PLACES[i], moves[i]));
        checked(&mut d, places, sizes);
        let old = vertices(&car().0, 0);
        for g in 0..2 {
            let w = 1 - g;
            for v in 0..4 {
                let (a, on) = (sub(old[v], PLACES[w]), g == 0 || v < 3);
                close(vertices(&d, g)[v], if on { add(places[w], [a[0] * 4.0, a[1] * 3.0, a[2] * 3.0]) } else { old[v] });
            }
        }
    }

    #[test]
    fn a_car_laid_out_another_way_is_refused() {
        let refused = |change: &dyn Fn(&mut Vec<u8>), job: &Job| {
            let mut files = [car()];
            change(&mut files[0].0);
            format!("{:#}", place(&mut files, job).unwrap_err())
        };
        let size = Job { sizes: [Some([0.3, 0.1]); 4], ..STAY };
        let large = Job { sizes: [Some([1.5, 0.1]); 4], ..STAY };
        let e = refused(&|d| loose(d), &STAY);
        assert!(e.contains("no bone over wheel_lf that is only that wheel's"), "{e}");
        let e = refused(&|d| put(d, GROUND + 0x78, &[0; 4]), &STAY);
        assert!(e.contains("0 points on the ground"), "{e}");
        let e = refused(&|d| d[BOUNDS + 0x90] = 3, &size);
        assert!(e.contains("the collision of wheel_lf is not a wheel's"), "{e}");
        let e = refused(&|d| words(d, BOUNDS + 0x80 + 0x60, &[7.0]), &size);
        assert!(e.contains("wheel_lf is not laid out like a wheel's"), "{e}");
        let e = refused(&|d| words(d, PARTS + 0x40, &[7.0]), &large);
        assert!(e.contains("not laid out as expected"), "{e}");
        let e = refused(&|d| put(d, CHILDREN + 0x4A, &[5]), &STAY);
        assert!(e.contains("parts that are not there"), "{e}");
        let step = Job { moves: [[0.05; 3]; 4], ..STAY };
        let e = refused(&|d| put(d, 0xE8, &[1; 8]), &step);
        assert!(e.contains("crash cage is not whole"), "{e}");
        let e = refused(&|d| d[CAGE + 0x80] = 8, &step);
        assert!(e.contains("crash cage is not laid out as expected"), "{e}");
        let e = refused(&|d| d[CAGE + 0x1A0] = 16, &step);
        assert!(e.contains("a point that is not there"), "{e}");
        let e = refused(&|d| d[CAGE + 0x6E] = 2, &step);
        assert!(e.contains("cells that are not there"), "{e}");
        let e = refused(&|d| d[TABLE + 0x38] = 9, &step);
        assert!(e.contains("in a cell of the crash cage that is not there"), "{e}");
        let e = refused(&|d| put(d, TABLE + 0x3C, &[0; 2]), &step);
        assert!(e.contains("crash cage has sus_dw_lf at another place"), "{e}");
        // both geometries get the vertices of the first one
        let shared = |d: &mut Vec<u8>| {
            let r = R { d, virt: JOINTED };
            let model = r.v(r.v(r.v(DRAWABLE + 0x50).unwrap()).unwrap()).unwrap();
            let list = r.v(model + 8).unwrap();
            let [a, b] = [0, 8].map(|k| r.v(r.v(list + k).unwrap() + 8).unwrap() + 0x18);
            d.copy_within(a..a + 8, b);
        };
        let e = refused(&shared, &size);
        assert!(e.contains("a wheel's vertices are in two geometries"), "{e}");
        for bad in [f64::NAN, 0.0, -1.0] {
            let e = refused(&|_| (), &Job { sizes: [Some([bad, 0.1]), None, None, None], ..STAY });
            assert!(e.contains("not a number over 0"), "{e}");
        }
        assert!(refused(&|_| (), &Job { moves: [[f64::INFINITY; 3]; 4], ..STAY }).contains("not a number"));
        // a file that is cut short stops with an error too
        let whole = car().0;
        for n in (0..whole.len()).step_by(61) {
            let _ = place(&mut [(whole[..n].to_vec(), n.min(JOINTED))], &Job { moves: step.moves, ..large });
        }
    }

    /// A car with plates in place of some of its wheels. One lamp hangs on the rear plate. The other one hangs on the chassis
    /// half a metre from it, or a whole one with `apart`. Each plate has a thin box in the collision, as in the game.
    pub(crate) fn plated(apart: bool) -> (Vec<u8>, usize) {
        let (near, off) = if apart { ("plate_f", "platelight1") } else { ("platelight1", "plate_f") };
        let mut car = made(&["chassis", "plate_r", "platelight", near, "glass", off, "x", "y", "z"]);
        for (k, name) in [(1, "plate_r"), (2, "plate_f"), (3, "chassis"), (4, "chassis")] {
            put(&mut car.0, 0x3200 + 0x70 * k + 8, &joaat(name).to_le_bytes());
        }
        plate_boxes(&mut car.0);
        car
    }

    /// Puts the box of each plate where its bone is.
    fn plate_boxes(d: &mut Vec<u8>) {
        for (k, hook) in hooks(d, JOINTED).unwrap().into_iter().enumerate() {
            let part = BOUNDS + 0x80 * (k + 1);
            d[part + 0x10] = 4;
            words(d, part + 0x20, &[0.15, 0.01, 0.07]);
            words(d, part + 0x30, &[-0.15, -0.01, -0.07]);
            words(d, MATRICES + 64 * (k + 1) + 48, &hook.unwrap().at);
        }
        File::new(d, JOINTED).unwrap().refit(&[1, 2].into()).unwrap();
    }

    /// Turns the chassis of such a car back, with the rear plate half a metre behind its middle and the front one in front.
    pub(crate) fn straight(d: &mut Vec<u8>) {
        for (i, turn, place) in [(0, [0.0, 0.0, 0.0, 1.0], [0.0; 3]), (1, [0.0, 0.0, 1.0, 0.0], [0.0, -0.5, 0.0]), (5, [0.0, 0.0, 0.0, 1.0], [0.0, 0.5, 0.0])] {
            words(d, 0x1000 + 0x50 * i, &turn);
            words(d, 0x1000 + 0x50 * i + 0x10, &place);
        }
        plate_boxes(d);
    }

    #[test]
    fn plates_move_with_their_lamps() {
        let [rear, front] = hooks(&plated(false).0, JOINTED).unwrap().map(Option::unwrap);
        close(rear.at, [0.25, 0.5, -0.25]);
        close(front.at, [0.25, -0.5, -0.25]);
        // the chassis is turned a quarter round
        for (axis, to) in rear.axes.into_iter().zip([[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]) {
            close(axis, to);
        }
        assert!(hooks(&car().0, JOINTED).unwrap().iter().all(Option::is_none));
        let (a, b, stay) = ([0.05, -0.1, 0.2], [-0.05, 0.3, 0.1], [0.0; 3]);
        for (apart, by, went) in [
            (false, [Some(a), Some(b)], [stay, a, a, a, a, b, b, stay, stay]),
            (false, [Some(a), None], [stay, a, a, a, a, stay, stay, stay, stay]),
            (true, [Some(a), Some(b)], [stay, a, a, b, b, stay, stay, stay, stay]),
            (true, [None, None], [stay; 9]),
        ] {
            let (mut old, mut files) = (plated(apart).0, [plated(apart), plated(apart)]);
            assert!(plates(&mut files, by).unwrap() < 1e-4);
            assert!(files[0].0 == files[1].0);
            let new = &mut files[0].0;
            // what is drawn stays, whatever bone it is on
            assert!((0..2).all(|g| vertices(&old, g) == vertices(new, g)));
            let (old, new) = (File::new(&mut old, JOINTED).unwrap(), File::new(new, JOINTED).unwrap());
            assert!(new.gap(&(0..9).collect::<Vec<_>>()).unwrap() < 1e-5);
            boxed(&new);
            // the boxes of the plates go with them, and the other parts stay
            for (k, went) in [stay, by[0].unwrap_or(stay), by[1].unwrap_or(stay), stay, stay].into_iter().enumerate() {
                let at = MATRICES + 64 * k + 48;
                close(new.floats(at).unwrap(), add(old.floats(at).unwrap(), went));
            }
            for (k, hook) in hooks(new.d, JOINTED).unwrap().into_iter().enumerate() {
                close(new.floats(MATRICES + 64 * (k + 1) + 48).unwrap(), hook.unwrap().at);
            }
            let cage = Cage::read(&new.r(), 9).unwrap().unwrap();
            for (i, went) in went.into_iter().enumerate() {
                close(place_of(&new.bones[i].world), add(place_of(&old.bones[i].world), went));
                close(new.floats(OWN + 64 * i + 48).unwrap(), new.bones[i].translation);
                let place = new.floats(TABLE + 0x30 * i + 0x10).unwrap();
                close(place, add(old.floats(TABLE + 0x30 * i + 0x10).unwrap(), went));
                if let Some((cell, on)) = spot(&new.r(), TABLE + 0x30 * i).unwrap() {
                    close(cage.place(cell, on).unwrap(), place);
                }
            }
        }
    }

    #[test]
    fn plates_that_hold_more_stay() {
        let refused = |change: &dyn Fn(&mut Vec<u8>), by: [Option<[f64; 3]>; 2]| {
            let mut files = [plated(false), plated(false)];
            change(&mut files[1].0);
            format!("{:#}", plates(&mut files, by).unwrap_err())
        };
        let by = [Some([0.1; 3]), None];
        // a part that is far from the plate is not its own
        let e = refused(&|d| words(d, MATRICES + 64 + 48, &[0.25, -0.1, -0.25]), by);
        assert!(e.contains("the collision of plate_r is 0.60 m from plate_r"), "{e}");
        // the plate is at another place in the second file, or it is not there
        let e = refused(&|d| words(d, 0x1000 + 0x50 + 0x10, &[0.6]), by);
        assert!(e.contains("do not have their number plates at the same places"), "{e}");
        let e = refused(&|d| put(d, 0x2800 + 0x20, b"plate_x"), by);
        assert!(e.contains("do not have their number plates at the same places"), "{e}");
        let e = format!("{:#}", plates(&mut [car()], by).unwrap_err());
        assert!(e.contains("number plates"), "{e}");
        assert!(refused(&|_| (), [Some([f64::NAN; 3]), None]).contains("not a number"));
        // one plate hangs on the other one
        let mut files = [made(&["chassis", "plate_f", "plate_r", "a", "b", "c", "d", "e", "f"])];
        let e = format!("{:#}", plates(&mut files, [by[0]; 2]).unwrap_err());
        assert!(e.contains("plate_f holds more than a number plate"), "{e}");
        // a file that is cut short stops with an error
        let whole = plated(false).0;
        for n in (0..whole.len()).step_by(61) {
            let _ = plates(&mut [(whole[..n].to_vec(), n.min(JOINTED))], [by[0]; 2]);
        }
    }

    /// A car with lamps in place of its wheels. The turn signal hangs on its glass, and a plate on the brake lamp.
    pub(crate) fn lit() -> (Vec<u8>, usize) {
        made(&["chassis", "taillight_l", "taillight_l_glass", "indicator_rf_glass", "indicator_rf", "brakelight_l", "plate_r", "x", "y"])
    }

    /// Where the made list of lamps is, and its two halves.
    const LIST_AT: usize = 0x5000;
    const NUMBERS: usize = LIST_AT + 0xB8;
    const SIZES: usize = LIST_AT + 0xC4;

    /// The same car with a list of three lamps, in another order than its bones.
    pub(crate) fn listed() -> (Vec<u8>, usize) {
        let mut car = lit();
        let d = &mut car.0;
        assert!(d[LIST_AT..LIST_AT + 0x100].iter().all(|&b| b == 0));
        pointer(d, 0xB50, LIST_AT);
        for (at, n) in [(0x18, 1u32), (0x1C, 1), (0x20, 8), (0x48, 2), (0x4C, 2), (0x50, 0x28)] {
            put(d, LIST_AT + at, &n.to_le_bytes());
        }
        for (at, (hash, kind), to) in [(LIST_AT + 0x78, LAMP_BONES, NUMBERS), (LIST_AT + 0x98, LAMP_AREAS, SIZES)] {
            put(d, at, &hash.to_le_bytes());
            put(d, at + 4, &[kind, 0, 0xFF, 0xFF]);
            // the top bit of the room is not part of it
            put(d, at + 0x10, &[3u32, 0x8000_0003].map(u32::to_le_bytes).concat());
            put(d, at + 0x18, &(to as u64 - at as u64 - 0x18).to_le_bytes());
        }
        put(d, NUMBERS, &[5u32, 1, 4].map(u32::to_le_bytes).concat());
        words(d, SIZES, &[0.5, 0.25, 0.125]);
        car
    }

    #[test]
    fn a_lamp_gets_its_own_size() {
        let areas = |list: &[(&str, f64)]| list.iter().map(|(n, a)| (n.to_string(), *a)).collect::<BTreeMap<_, _>>();
        let sizes = |d: &[u8]| floats::<3>(&R { d, virt: JOINTED }, SIZES).unwrap();
        let (old, virt) = listed();
        let mut new = old.clone();
        // the glass and the chassis are not in the list
        let to = areas(&[("taillight_l", 2.0), ("brakelight_l", 0.75), ("taillight_l_glass", 9.0), ("chassis", 9.0), ("no such lamp", 9.0)]);
        assert_eq!(lamp_areas(&mut new, virt, &to).unwrap(), ["brakelight_l", "taillight_l"].map(str::to_string).into());
        assert_eq!(sizes(&new), [0.75, 2.0, 0.125]);
        assert!((0..old.len()).all(|i| old[i] == new[i] || (SIZES..SIZES + 8).contains(&i)));
        assert!(lamp_areas(&mut new, virt, &areas(&[])).unwrap().is_empty());

        // what is wrong with it is said, and nothing is written
        let fails = |at: usize, bytes: &[u8], why: &str| {
            let mut bad = old.clone();
            put(&mut bad, at, bytes);
            let before = bad.clone();
            let said = format!("{:#}", lamp_areas(&mut bad, virt, &to).unwrap_err());
            assert!(said.contains(why) && bad == before, "{at:X}: {said}");
        };
        fails(0xB50, &[0; 8], "no list");
        fails(LIST_AT + 0x18, &[2], "another shape");
        fails(LIST_AT + 0x48, &[17], "another shape");
        fails(LIST_AT + 0x48, &[1], "no sizes");
        fails(LIST_AT + 0x98 + 4, &[0x18], "no sizes");
        fails(LIST_AT + 0x98 + 0x10, &[2], "3 bones and 2 sizes");
        fails(LIST_AT + 0x98 + 0x10, &[0xFF; 4], "past the file");
        fails(LIST_AT + 0x98 + 0x18, &[0xFF; 8], "past the file");
        fails(NUMBERS + 8, &[200], "not there");
        for size in [0.0, -1.0, f64::NAN] {
            let mut same = old.clone();
            assert!(format!("{:#}", lamp_areas(&mut same, virt, &areas(&[("brakelight_l", 1.0), ("taillight_l", size)])).unwrap_err()).contains("above 0"));
            assert!(same == old);
        }
    }

    #[test]
    fn a_lamp_moves_with_its_glass_alone() {
        let place = |d: &mut Vec<u8>, name: &str| {
            let file = File::new(d, JOINTED).unwrap();
            place_of(&file.bones[file.bone(name).unwrap()].world)
        };
        for (name, with) in [("taillight_l", &[1, 2][..]), ("indicator_rf", &[3, 4]), ("brakelight_l", &[5])] {
            let (mut old, mut files) = (lit().0, [lit(), lit()]);
            let by = [0.05, -0.1, 0.2];
            let to = add(place(&mut old, name), by);
            assert!(lamps(&mut files, &[(name.to_string(), to), ("no such lamp".to_string(), to)]).unwrap() < 1e-4);
            assert!(files[0].0 == files[1].0);
            let new = &mut files[0].0;
            close(place(new, name), to);
            assert!((0..2).all(|g| vertices(&old, g) == vertices(new, g)));
            let (old, new) = (File::new(&mut old, JOINTED).unwrap(), File::new(new, JOINTED).unwrap());
            assert!(new.gap(&(0..9).collect::<Vec<_>>()).unwrap() < 1e-5);
            for i in 0..9 {
                let went = if with.contains(&i) { by } else { [0.0; 3] };
                close(place_of(&new.bones[i].world), add(place_of(&old.bones[i].world), went));
                close(new.floats(TABLE + 0x30 * i + 0x10).unwrap(), add(old.floats(TABLE + 0x30 * i + 0x10).unwrap(), went));
            }
        }
        // one that is there already changes nothing
        let mut files = [lit()];
        let own = place(&mut files[0].0, "taillight_l");
        assert_eq!(lamps(&mut files, &[("taillight_l".to_string(), own)]).unwrap(), 0.0);
        assert!(files[0].0 == lit().0);
        assert!(format!("{:#}", lamps(&mut files, &[("taillight_l".to_string(), [f64::NAN; 3])]).unwrap_err()).contains("not a number"));
        assert!(format!("{:#}", lamps(&mut files, &[("chassis".to_string(), [1.0; 3])]).unwrap_err()).contains("the whole car"));
    }

    /// A car with a door in place of its left front wheel, on the bone `sag`, and a bonnet in place of the right front one. A
    /// handle with a bone of its own hangs on the door.
    pub(crate) fn opened(sag: &str) -> (Vec<u8>, usize) {
        let mut car = made(&["chassis", sag, "door_dside_f", "bonnet", "bonnet_mesh", "handle", "knob", "x", "y"]);
        let d = &mut car.0;
        put(d, 0x1000 + 0x50 * 5 + 0x46, &2u16.to_le_bytes());
        for at in [0x1000 + 0x50 * 5 + 0x10, OWN + 64 * 5 + 48] {
            words(d, at, &[-1.0, 0.0, -0.25]);
        }
        // the door goes back from its hinge, and the bonnet to the front
        for (k, name, half, place) in [(1, "door_dside_f", [0.05, 0.4, 0.3], [0.25, 0.1, 0.0]), (2, "bonnet", [0.2, 0.3, 0.05], [0.75, 0.8, -0.25])] {
            let part = BOUNDS + 0x80 * k;
            put(d, 0x3200 + 0x70 * k + 8, &joaat(name).to_le_bytes());
            d[part + 0x10] = 4;
            words(d, part + 0x20, &half);
            words(d, part + 0x30, &half.map(|c| -c));
            words(d, MATRICES + 64 * k + 48, &place);
        }
        // all of them, as the car gets longer and each box is rounded once more
        File::new(d, JOINTED).unwrap().refit(&(0..5).collect()).unwrap();
        car
    }

    const DOOR: Hinge = Hinge { name: "door_dside_f", by: [0.05, -0.1, 0.2], part: [0.0, -0.5, 0.1] };
    const BONNET: Hinge = Hinge { name: "bonnet", by: [-0.05, 0.12, 0.1], part: [0.0, 0.2, 0.0] };

    #[test]
    fn a_hinge_moves_alone() {
        // the door on the bone it sags on, and right on one that is not its own; and a bonnet
        for (sag, by, bones, part) in [("door_droop_dside_f", DOOR, &[1, 2][..], 1), ("other", DOOR, &[2], 1), ("other", BONNET, &[3], 2)] {
            let (mut old, mut files) = (opened(sag).0, [opened(sag), opened(sag)]);
            assert!(File::new(&mut old, JOINTED).unwrap().gap(&(0..9).collect::<Vec<_>>()).unwrap() < 1e-5);
            assert!(hinge(&mut files, &by).unwrap() < 1e-4);
            assert!(files[0].0 == files[1].0);
            let new = &mut files[0].0;
            assert!((0..2).all(|g| vertices(&old, g) == vertices(new, g)));
            let (old, new) = (File::new(&mut old, JOINTED).unwrap(), File::new(new, JOINTED).unwrap());
            assert!(new.gap(&(0..9).collect::<Vec<_>>()).unwrap() < 1e-5);
            boxed(&new);
            for k in 0..5 {
                let at = MATRICES + 64 * k + 48;
                close(new.floats(at).unwrap(), add(old.floats(at).unwrap(), if k == part { by.by } else { [0.0; 3] }));
            }
            let cage = Cage::read(&new.r(), 9).unwrap().unwrap();
            for i in 0..9 {
                let went = if bones.contains(&i) { by.by } else { [0.0; 3] };
                close(place_of(&new.bones[i].world), add(place_of(&old.bones[i].world), went));
                close(new.floats(OWN + 64 * i + 48).unwrap(), new.bones[i].translation);
                let at = TABLE + 0x30 * i;
                let place = new.floats(at + 0x10).unwrap();
                close(place, add(old.floats(at + 0x10).unwrap(), went));
                if let Some((cell, on)) = spot(&new.r(), at).unwrap() {
                    close(cage.place(cell, on).unwrap(), place);
                }
            }
        }
    }

    #[test]
    fn a_hinge_that_can_not_move_says_why() {
        let refused = |change: &dyn Fn(&mut Vec<u8>), by: Hinge| {
            let mut files = [opened("door_droop_dside_f"), opened("door_droop_dside_f")];
            change(&mut files[1].0);
            format!("{:#}", hinge(&mut files, &by).unwrap_err())
        };
        let e = refused(&|_| (), Hinge { part: [0.0, 0.5, 0.0], ..DOOR });
        assert_eq!(e, "the original has its hinge at the other end");
        for by in [Hinge { by: [f64::NAN, 0.0, 0.0], ..DOOR }, Hinge { part: [f64::INFINITY; 3], ..DOOR }] {
            assert_eq!(refused(&|_| (), by), "its new hinge is not a number");
        }
        assert!(refused(&|_| (), Hinge { name: "boot", ..DOOR }).contains("boot"));
        // the second file has it at another place, holds a wheel or the boot on it, or has no collision for it
        let e = refused(&|d| words(d, 0x1000 + 0x50 + 0x10, &[0.6]), DOOR);
        assert_eq!(e, "the donor's files do not have it at the same place");
        for name in ["boot", "wheel_lf"] {
            let e = refused(&|d| put(d, 0x2800 + 0x20 * 6, format!("{name}\0").as_bytes()), DOOR);
            assert_eq!(e, "the donor's door_dside_f holds more than that");
        }
        let e = refused(&|d| put(d, 0x3200 + 0x70 + 8, &joaat("chassis").to_le_bytes()), DOOR);
        assert_eq!(e, "the donor's door_dside_f has no collision");
        // a part that is far from the hinge is not its own
        let e = refused(&|d| words(d, MATRICES + 64 + 48, &[0.25, -1.1, -0.25]), DOOR);
        assert!(e.contains("the collision of door_dside_f is 1.60 m from door_droop_dside_f"), "{e}");
        // a file that is cut short stops with an error
        let whole = opened("door_droop_dside_f").0;
        for n in (0..whole.len()).step_by(61) {
            let _ = hinge(&mut [(whole[..n].to_vec(), n.min(JOINTED))], &DOOR);
        }
    }

    /// Moves the hinge of each door, bonnet and boot of a stock car of the game by `by`, and checks every bone, matrix and
    /// collision part of its files, and that what is drawn is the same. Says how far the crash cage is from each one.
    pub(crate) fn hinges_on_a_stock_car(stock: &[(Vec<u8>, usize)], by: [f64; 3]) -> Vec<(&'static str, f64)> {
        let mut out = Vec::new();
        for name in OPENS {
            let mut stock = stock.to_vec();
            let part = {
                let (d, virt) = &mut stock[0];
                let file = File::new(d, *virt).unwrap();
                let Ok(own) = file.bone(name) else { continue };
                let boxes = (0..file.on.len()).filter(|&k| file.on[k] == Some(own)).map(|k| file.part_box(k).unwrap());
                let (low, high) = span(boxes.flat_map(|(low, high)| [low, high]));
                sub(std::array::from_fn(|k| (low[k] + high[k]) / 2.0), place_of(&file.bones[own].world))
            };
            let mut new = stock.clone();
            let cage = hinge(&mut new, &Hinge { name, by, part }).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            for ((old, virt), (new, _)) in stock.iter_mut().zip(&mut new) {
                assert!(old.len() == new.len() && old[*virt..] == new[*virt..], "{name}");
                let (a, b) = (File::new(old, *virt).unwrap(), File::new(new, *virt).unwrap());
                let sag = name.strip_prefix("door_").map(|end| format!("door_droop_{end}"));
                let went = |i: usize| if a.bones[i].name == name || Some(&a.bones[i].name) == sag.as_ref() { by } else { [0.0; 3] };
                let same = |at: usize, by: [f64; 3]| far(b.floats(at).unwrap(), add(a.floats(at).unwrap(), by)) < 1e-5;
                let table = a.r().v(0xA0).map(|t| a.at(t + 0x20).unwrap());
                let cells = Cage::read(&b.r(), b.bones.len()).unwrap();
                for (i, bone) in a.bones.iter().enumerate() {
                    let bind = |f: &File| place_of(&inverse(&matrix(&f.r(), f.inverse + 64 * i).unwrap()));
                    let what = format!("{name}: {}", bone.name);
                    assert!(far(place_of(&b.bones[i].world), add(place_of(&bone.world), went(i))) < 1e-5, "{what}");
                    assert!(far(bind(&b), add(bind(&a), went(i))) < 1e-5, "{what}");
                    assert!(same(a.own + 64 * i + 48, sub(b.bones[i].translation, bone.translation)), "{what}");
                    let Some(at) = table.map(|t| t + 0x30 * i) else { continue };
                    assert!(same(at + 0x10, went(i)), "{what}");
                    let (was, is) = (spot(&a.r(), at).unwrap(), spot(&b.r(), at).unwrap());
                    if went(i) == [0.0; 3] {
                        assert_eq!(was, is, "{what}");
                    } else if let (Some(cells), Some((cell, on))) = (&cells, is) {
                        assert!(far(cells.place(cell, on).unwrap(), b.floats(at + 0x10).unwrap()) < cage + 1e-4, "{what}");
                    }
                }
                for list in [0x78, 0x80].map(|p| a.at(a.parts + p).unwrap()) {
                    for (k, bone) in a.on.iter().enumerate() {
                        assert!(same(list + 64 * k + 48, bone.map_or([0.0; 3], went)), "{name}: part {k}");
                    }
                }
            }
            out.push((name, cage));
        }
        out
    }

    /// Moves the wheels of a stock car of the game, each one its own way and to a size of its own, and checks every bone,
    /// matrix, collision part and vertex of its files. Says for each wheel which bone moved and how far off it is at most.
    pub(crate) fn on_a_stock_car(stock: &[(Vec<u8>, usize)], moves: [[f64; 3]; 4]) -> [(String, f64); 4] {
        let (mut stock, mut out) = (stock.to_vec(), std::array::from_fn(|_| (String::new(), 0.0f64)));
        let sizes: [[f64; 2]; 4] = {
            let (d, virt) = &mut stock[0];
            let file = File::new(d, *virt).unwrap();
            WHEELS.map(|w| {
                let part = disc(&file, w);
                [file.floats::<1>(part + 0x14).unwrap()[0], file.floats::<1>(part + 0x20).unwrap()[0]]
            })
        };
        // how much wider and higher each wheel gets
        let ratio = |i: usize| [0.9, 1.0 + 0.02 * (i + 1) as f64];
        let job = Job { moves, sizes: std::array::from_fn(|i| Some([sizes[i][0] * ratio(i)[1], sizes[i][1] * ratio(i)[0]])) };
        let mut new = stock.clone();
        let cage = place(&mut new, &job).unwrap();
        let (mut on_wheel, mut in_cage, mut spots, mut worst) = ([0; 4], [0; 4], 0.0f64, 0.0f64);
        for (f, ((old, virt), (new, _))) in stock.iter_mut().zip(&mut new).enumerate() {
            assert_eq!(old.len(), new.len());
            let (a, b) = (File::new(old, *virt).unwrap(), File::new(new, *virt).unwrap());
            let mut by = vec![[0.0; 3]; a.bones.len()];
            for (i, name) in WHEELS.iter().enumerate() {
                let (wheel, top) = (a.bone(name).unwrap(), a.carrier(name).unwrap());
                for k in a.under(top) {
                    assert_eq!(by[k], [0.0; 3], "{} is under two wheels' bones", a.bones[k].name);
                    by[k] = moves[i];
                }
                assert!(f == 0 || out[i].0 == a.bones[top].name);
                let off = far(place_of(&b.bones[wheel].world), add(place_of(&a.bones[wheel].world), moves[i]));
                out[i] = (a.bones[top].name.clone(), out[i].1.max(off));
                // the size, and the ground under the wheel
                let [radius]: [f64; 1] = b.floats(disc(&b, name) + 0x14).unwrap();
                assert!((radius - sizes[i][0] * ratio(i)[1]).abs() < 1e-6);
                let ground = |f: &File, bone: usize| f.floats::<3>(f.ground(place_of(&f.bones[bone].world)).unwrap()).unwrap();
                assert!(far(ground(&b, wheel), add(ground(&a, wheel), add(moves[i], [0.0, 0.0, sizes[i][0] - radius]))) < 1e-5);
            }
            let same = |at: usize, by: [f64; 3]| far(b.floats(at).unwrap(), add(a.floats(at).unwrap(), by)) < 1e-5;
            for (k, by) in by.iter().enumerate() {
                let bind = |f: &File| place_of(&inverse(&matrix(&f.r(), f.inverse + 64 * k).unwrap()));
                let name = &a.bones[k].name;
                assert!(far(place_of(&b.bones[k].world), add(place_of(&a.bones[k].world), *by)) < 1e-5, "{name}");
                assert!(far(bind(&b), add(bind(&a), *by)) < 1e-5, "{name}");
                assert!(same(a.own + 64 * k + 48, sub(b.bones[k].translation, a.bones[k].translation)), "{name}");
            }
            for list in [0x78, 0x80].map(|p| a.at(a.parts + p).unwrap()) {
                for (k, bone) in a.on.iter().enumerate() {
                    assert!(same(list + 64 * k + 48, bone.map_or([0.0; 3], |i| by[i])), "part {k}");
                }
            }
            for (k, i) in a.on.iter().enumerate().filter_map(|(k, i)| Some((k, (*i)?))) {
                if let Some(w) = moves.iter().position(|m| *m == by[i]) {
                    let (low, high) = a.part_box(k).unwrap();
                    let wheel = place_of(&a.bones[a.bone(WHEELS[w]).unwrap()].world);
                    println!("  file {f}: the collision of {} is {:.3} m from {}", a.bones[i].name, far(std::array::from_fn(|c| (low[c] + high[c]) / 2.0), wheel), WHEELS[w]);
                }
            }
            if let Some(table) = a.r().v(0xA0) {
                let list = a.at(table + 0x20).unwrap();
                let cells = Cage::read(&b.r(), by.len()).unwrap().unwrap();
                for (k, by) in by.iter().enumerate() {
                    let at = list + 0x30 * k;
                    assert!(same(at + 0x10, *by), "{}", a.bones[k].name);
                    if *by == [0.0; 3] {
                        assert_eq!(spot(&a.r(), at).unwrap(), spot(&b.r(), at).unwrap());
                        continue;
                    }
                    let (was, is) = (spot(&a.r(), at).unwrap(), spot(&b.r(), at).unwrap());
                    assert_eq!(was.is_some(), is.is_some(), "{}", a.bones[k].name);
                    if let Some((cell, on)) = is {
                        in_cage[moves.iter().position(|m| m == by).unwrap()] += 1;
                        // a spot has 16 bits an axis
                        let off = far(cells.place(cell, on).unwrap(), b.floats(at + 0x10).unwrap());
                        spots = spots.max(off);
                        assert!(off < cage + 1e-4, "{}: {off}", a.bones[k].name);
                    }
                }
            }
            // a wheel's vertices go with it and get its size, and all the others stay
            let wheels: [Moved; 4] = std::array::from_fn(|i| {
                let bone = a.bone(WHEELS[i]).unwrap();
                let [wide, high] = ratio(i);
                Moved { bone, by: moves[i], from: place_of(&a.bones[bone].world), size: [wide, high, high] }
            });
            let drawable = a.at(0x18).unwrap();
            for list in (0..4).filter_map(|l| a.r().v(drawable + 0x50 + 8 * l)) {
                for model in (0..a.r().u16(list + 8).unwrap() as usize).map(|m| a.at(a.at(list).unwrap() + 8 * m).unwrap()) {
                    for g in 0..a.r().u16(model + 0x36).unwrap() as usize {
                        let vb = a.at(a.at(a.at(model + 8).unwrap() + 8 * g).unwrap() + 8).unwrap();
                        let (decl, vd) = (a.at(vb + 0x40).unwrap(), a.r().p(vb + 0x18).unwrap());
                        let n = (a.r().u32(decl + 0x138).unwrap() >> 10) as usize;
                        let on = on_wheels(&a.r(), decl, vd, n, a.r().v(model + 0x28).map(|rows| rows + 144 * g), &wheels).unwrap();
                        let (was, is) = (points(&a.r(), decl, vd, n), points(&b.r(), decl, vd, n));
                        for (v, w) in on.iter().enumerate() {
                            let Some(i) = *w else {
                                worst = worst.max(far(was[v], is[v]));
                                continue;
                            };
                            let (m, from) = (&wheels[i], sub(was[v], wheels[i].from));
                            on_wheel[i] += 1;
                            worst = worst.max(far(is[v], add(add(m.from, m.by), std::array::from_fn(|k| from[k] * m.size[k]))));
                        }
                    }
                }
            }
        }
        println!("  {on_wheel:?} vertices on the wheels, off by {worst:.6} m at most; {in_cage:?} bones in the crash cage, off by {spots:.6} m at most");
        assert!(on_wheel.iter().all(|&n| n > 0) && in_cage.iter().all(|&n| n > 0) && worst < 1e-3);
        out
    }

    /// Where the collision of a wheel is.
    fn disc(file: &File, wheel: &str) -> usize {
        let bone = file.bone(wheel).unwrap();
        let k = file.on.iter().position(|b| *b == Some(bone)).unwrap();
        file.at(file.at(file.parts + 0x70).unwrap() + 8 * k).unwrap()
    }

    /// The places of a geometry's vertices, when they are 8 bytes each.
    fn points(r: &R, decl: usize, vd: usize, n: usize) -> Vec<[f64; 3]> {
        if r.d[decl + 0xD0] != 8 {
            return vec![[0.0; 3]; n];
        }
        let three = |at: usize| [0, 4, 8].map(|k| r.f32(at + k).unwrap());
        let grid = Grid { offset: three(vd + 0x60), scale: three(vd + 0x70), axes: field_axes(r.u32(vd + 0x6C).unwrap()).unwrap() };
        let data = vd + r.u32(decl).unwrap() as usize;
        (0..n).map(|v| grid.unpack(r.u64(data + 8 * v).unwrap())).collect()
    }

    /// Checks the wheels against files made by the script this came from. `VICERPF_WHEELS` is a folder with `before` and
    /// `after`, and `wheels.txt`: a line for each wheel, with how far it goes, its radius and half its width. The far file in
    /// `after` has to have the bones' new places in the crash cage too.
    #[test]
    #[ignore]
    fn wheels_are_where_the_script_puts_them() {
        let folder = std::path::PathBuf::from(std::env::var("VICERPF_WHEELS").unwrap());
        let text = std::fs::read_to_string(folder.join("wheels.txt")).unwrap();
        let lines: Vec<Vec<f64>> = text.lines().map(|l| l.split_whitespace().map(|c| c.parse().unwrap()).collect()).collect();
        let job = Job { moves: std::array::from_fn(|i| [lines[i][0], lines[i][1], lines[i][2]]), sizes: std::array::from_fn(|i| Some([lines[i][3], lines[i][4]])) };
        let mut wrong = 0;
        for e in std::fs::read_dir(folder.join("before")).unwrap() {
            let from = e.unwrap().path();
            let (d, want) = (std::fs::read(&from).unwrap(), std::fs::read(folder.join("after").join(from.file_name().unwrap())).unwrap());
            let virt = u32::from_le_bytes(d[8..12].try_into().unwrap()) as usize & 0x7FFF_FFF0;
            let mut files = [(d[16..].to_vec(), virt)];
            let cage = place(&mut files, &job).unwrap();
            println!("the crash cage is off by {cage:.6} m at most");
            let off: Vec<usize> = (0..files[0].0.len()).filter(|&i| files[0].0[i] != want[16 + i]).collect();
            println!("{}: {} bytes, {} differ, first at {:X?}", from.display(), files[0].0.len(), off.len(), &off[..off.len().min(12)]);
            assert_eq!(files[0].0.len() + 16, want.len());
            wrong += off.len();
        }
        assert_eq!(wrong, 0);
    }
}
