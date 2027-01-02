//! Gives every vertex of a finished car its place in the donor's crash cage. A stock car names it in stream 33 of each vertex:
//! a cell of the cage and where the vertex is in it, or only the vertex's bone when the part can't bend. All of a stock part
//! is in one group of cells. The writer copies these numbers from the closest vertex of the donor, which can be on another part.

use crate::carbody::{bones, geometry, heaviest, models};
use crate::carwheels::Cage;
use crate::carwrite;
use crate::model::{self, R};
use anyhow::{Context, Result};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};

/// The stream, its bytes a vertex and its DXGI format: four numbers of 16 bits.
const STREAM: (usize, u8, u8) = (33, 8, 0x10);
/// Set in the first number of a vertex that only follows its bone. The other bits are the bone's number.
const RIGID: u16 = 0x8000;
/// The place of such a vertex on the car goes from -4 m to 4 m.
const SIDE: f64 = 8.0;
/// How far out of its part's cells a vertex may be, in metres. It gets the closest place in them, and moves as that does. The
/// stock cars have up to 5 cm on what opens. One further out would come apart from a door that opens.
const OUT: f64 = 0.05;
/// A place this much closer is worth a change, in metres.
const CLOSER: f64 = 1e-3;

/// What a stock car has its parts in.
pub(crate) struct Home {
    cage: Cage,
    /// By the hash of the bone: a cell of the part's group and how far a vertex of the donor is out of the group at most. Not in
    /// here is what can't bend, and what the donor has nothing on.
    parts: HashMap<u32, (usize, f64)>,
    /// The body's own group. Nothing of it opens, so it can have any place.
    body: Option<usize>,
}

/// A geometry with places in the cage.
struct Placed {
    /// Where the first vertex has its four numbers.
    at: usize,
    /// The number of each vertex's bone.
    on: Vec<usize>,
    places: Vec<[f64; 3]>,
}

/// All geometries of a file that have places in the cage.
fn placed(r: &R) -> Result<Vec<Placed>> {
    let mut out = Vec::new();
    for level in 0..4 {
        let Ok(models) = models(r, level) else { continue };
        for (m, model) in models.into_iter().enumerate() {
            for at in 0..r.u16(model + 0x36)? as usize {
                let g = geometry(r, level, (m, at))?;
                let vb = r.v(g + 8).context("a geometry of the donor has no vertices")?;
                let (decl, data) = r.v(vb + 0x40).zip(r.p(vb + 0x18)).context("a geometry of the donor has no vertices")?;
                let (stream, size, format) = STREAM;
                if (r.d.get(decl + 0xD0 + stream), r.d.get(decl + 0x104 + stream)) != (Some(&size), Some(&format)) {
                    continue;
                }
                let read = model::geometry(r, g, 0)?;
                let whole = carwrite::whole_bone(r, g).map(usize::from);
                let on = (0..read.positions.len()).map(|v| whole.filter(|_| read.joints.is_empty()).unwrap_or_else(|| heaviest(&read, v))).collect();
                let places = read.positions.iter().map(|p| p.map(f64::from)).collect();
                out.push(Placed { at: data + r.u32(decl + 4 * stream)? as usize, on, places });
            }
        }
    }
    Ok(out)
}

fn numbers(r: &R, at: usize) -> Result<[u16; 4]> {
    Ok([r.u16(at)?, r.u16(at + 2)?, r.u16(at + 4)?, r.u16(at + 6)?])
}

/// Where the numbers say a vertex is on the axes of its cell. They have the axes from the last to the first.
fn on_axes(n: [u16; 4]) -> [f64; 3] {
    [n[3], n[2], n[1]].map(|c| c as f64 / u16::MAX as f64)
}

/// The numbers of a vertex that only follows its bone.
fn rigid(bone: usize, place: [f64; 3]) -> [u16; 4] {
    let [x, y, z] = place.map(|c| ((c / SIDE + 0.5) * u16::MAX as f64).round().clamp(0.0, u16::MAX as f64) as u16);
    [RIGID | bone as u16, x, y, z]
}

impl Home {
    /// Reads where the stock car has its parts. `files` are its three files before anything is written, the far one last. None
    /// for one without a crash cage, as a bike.
    pub(crate) fn read(files: &[(Vec<u8>, usize)]) -> Result<Option<Home>> {
        let Some((d, virt)) = files.last() else { return Ok(None) };
        let far = R { d, virt: *virt };
        let Some(cage) = Cage::read(&far, bones(&far)?.len())? else { return Ok(None) };
        // for each bone how often it has each group. A stock bone has one, or none at all
        let mut seen: HashMap<u32, BTreeMap<Option<usize>, (usize, f64)>> = HashMap::new();
        for (d, virt) in files {
            let r = R { d, virt: *virt };
            let bones = bones(&r)?;
            for p in placed(&r)? {
                for (v, (&bone, &place)) in p.on.iter().zip(&p.places).enumerate() {
                    let n = numbers(&r, p.at + 8 * v)?;
                    let group = if n[0] & RIGID == 0 { cage.group(n[0] as usize).map(|g| g.0) } else { None };
                    let off = if group.is_some() { cage.off(n[0] as usize, on_axes(n), place)? } else { 0.0 };
                    let hash = bones.get(bone).context("a vertex of the donor is on a bone that is not there")?.hash;
                    let has = seen.entry(hash).or_default().entry(group).or_default();
                    *has = (has.0 + 1, has.1.max(off));
                }
            }
        }
        let parts: HashMap<u32, (usize, f64)> = seen
            .into_iter()
            .filter_map(|(hash, groups)| {
                let (group, (_, off)) = groups.into_iter().max_by_key(|(_, (n, _))| *n)?;
                Some((hash, (group?, off)))
            })
            .collect();
        let body = parts.get(&vicerpf_core::hash::joaat("bodyshell")).map(|p| p.0);
        Ok(Some(Home { cage, parts, body }))
    }

    /// Gives every vertex of the finished files a place in the cells of its own part, or its own bone where the stock part can't
    /// bend or its cells end too far away. What is right already stays as it is.
    pub(crate) fn place(&self, files: &mut [(Vec<u8>, usize)]) -> Result<()> {
        let one = |(d, virt): &mut (Vec<u8>, usize)| -> Result<()> {
            let mut new = Vec::new();
            {
                let r = R { d, virt: *virt };
                let bones = bones(&r)?;
                for p in placed(&r)? {
                    let to = |(v, (&bone, &place)): (usize, (&usize, &[f64; 3]))| -> Result<Option<(usize, [u16; 4])>> {
                        let at = p.at + 8 * v;
                        let was = numbers(&r, at)?;
                        let part = bones.get(bone).and_then(|b| self.parts.get(&b.hash));
                        let own = match part {
                            Some(&(group, off)) => self.bent(group, off.max(OUT), was, place)?,
                            None => None,
                        };
                        let to = own.unwrap_or_else(|| rigid(bone, place));
                        // one step is what reading the place again can make
                        let other = to[0] != was[0] || own.is_some() && to != was || (1..4).any(|k| to[k].abs_diff(was[k]) > 1);
                        Ok(other.then_some((at, to)))
                    };
                    let all: Vec<Result<_>> = p.on.par_iter().zip(&p.places).enumerate().map(to).collect();
                    for n in all {
                        new.extend(n?);
                    }
                }
            }
            for (at, to) in new {
                d.get_mut(at..at + 8).context("a vertex is past the end of the file")?.copy_from_slice(&to.map(u16::to_le_bytes).concat());
            }
            Ok(())
        };
        // the first one that failed says why, whichever was done first
        files.par_iter_mut().map(one).collect::<Vec<_>>().into_iter().collect()
    }

    /// The numbers of a vertex in the cells of a group, or None when these end more than `most` away.
    fn bent(&self, group: usize, most: f64, was: [u16; 4], place: [f64; 3]) -> Result<Option<[u16; 4]>> {
        let own = was[0] & RIGID == 0 && self.cage.group(was[0] as usize).is_some_and(|g| g.0 == group);
        let old = if own { self.cage.off(was[0] as usize, on_axes(was), place)? } else { f64::MAX };
        if old < CLOSER {
            return Ok(Some(was));
        }
        let Some((cell, on)) = self.cage.find(if own { was[0] as usize } else { group }, place)? else { return Ok(own.then_some(was)) };
        let off = self.cage.off(cell, on, place)?;
        if off > most && self.body != Some(group) {
            return Ok(None);
        }
        let [a, b, c] = on.map(|c| (c * u16::MAX as f64).round() as u16);
        Ok(Some(if old < off + CLOSER { was } else { [cell as u16, c, b, a] }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carwheels::tests::car;

    const DECL: usize = 0x900;
    /// Where the made car's crash cage is.
    const CAGE: usize = 0xE8;

    /// The made car, where the second geometry has places in the cage: three vertices on the left front wheel's bone and one on
    /// the chassis.
    fn caged(format: u8, all: [[u16; 4]; 4]) -> (Vec<u8>, usize, usize) {
        let (mut d, virt) = car();
        let r = R { d: &d, virt };
        let data = r.p(r.v(geometry(&r, 0, (0, 1)).unwrap() + 8).unwrap() + 0x18).unwrap();
        d.resize(d.len().next_multiple_of(8), 0);
        let at = d.len();
        d[DECL + 4 * 33..][..4].copy_from_slice(&((at - data) as u32).to_le_bytes());
        (d[DECL + 0xD0 + 33], d[DECL + 0x104 + 33]) = (8, format);
        d.extend(all.concat().into_iter().flat_map(u16::to_le_bytes));
        (d, virt, at)
    }

    fn places() -> Vec<[f64; 3]> {
        let (d, virt, _) = caged(0x10, [[0; 4]; 4]);
        let all = placed(&R { d: &d, virt }).unwrap();
        assert_eq!(all.iter().map(|p| p.on.clone()).collect::<Vec<_>>(), [[2, 2, 2, 0]]);
        all[0].places.clone()
    }

    /// The numbers of the made car as a stock one has them: the wheel's vertices in cell 1, which goes from 0 to 2.98 m, and
    /// the chassis with its bone.
    fn right() -> [[u16; 4]; 4] {
        let p = places();
        let bent = |v: usize| {
            let [x, y, z] = p[v];
            let step = |c: f64| (c * 65535.0).round() as u16;
            [1, step((z + 1.0) / 4.0), step((y + 2.0) / 4.0), step(x / 2.98)]
        };
        [bent(0), bent(1), bent(2), rigid(0, p[3])]
    }

    #[test]
    fn a_vertex_gets_a_place_in_the_cells_of_its_own_part() {
        let (stock, virt, at) = caged(0x10, right());
        let home = Home::read(&[(stock.clone(), virt)]).unwrap().unwrap();
        // the wheel's group has the cells 1 to 3, and nothing here is the body
        assert_eq!(home.parts.keys().copied().collect::<Vec<_>>(), [vicerpf_core::hash::joaat("wheel_lf")]);
        let (group, off) = home.parts[&vicerpf_core::hash::joaat("wheel_lf")];
        assert!(group == 1 && off < 1e-4 && home.body.is_none(), "{group} {off}");
        // a stock car stays as it is
        let mut files = [(stock.clone(), virt)];
        home.place(&mut files).unwrap();
        assert!(files[0].0 == stock);
        // cell 0 has the place too, but it is another part's. Then another bone, and a wrong place in the right cell
        let [a, _, c, _] = right();
        let mut files = [(caged(0x10, [[0, a[1], a[2], 5], rigid(4, [1.0, 0.0, 0.0]), [1, c[1], c[2], c[3] / 2], [2, 1, 2, 3]]).0, virt)];
        home.place(&mut files).unwrap();
        assert!(files[0].0 == stock, "{:?}", (0..4).map(|v| numbers(&R { d: &files[0].0, virt }, at + 8 * v).unwrap()).collect::<Vec<_>>());
        // four numbers of another kind are left alone
        let other = caged(0x0E, [[7; 4]; 4]).0;
        let mut files = [(other.clone(), virt)];
        home.place(&mut files).unwrap();
        assert!(files[0].0 == other);
    }

    #[test]
    fn a_part_that_can_not_bend_has_its_bone() {
        let p = places();
        // this stock car has the wheel's vertices on their bone alone
        let on_bones = [rigid(2, p[0]), rigid(2, p[1]), rigid(2, p[2]), rigid(0, p[3])];
        let (stock, virt, _) = caged(0x10, on_bones);
        let home = Home::read(&[(stock.clone(), virt)]).unwrap().unwrap();
        assert!(home.parts.is_empty());
        let mut files = [(caged(0x10, right()).0, virt)];
        home.place(&mut files).unwrap();
        assert!(files[0].0 == stock);
        assert_eq!(rigid(300, [-4.0, 0.0, 9.0]), [0x812C, 0, 32768, 65535]);
    }

    /// The first geometry of the made car follows one bone as a whole, by its meshlets the bone 5, and its vertices have no
    /// numbers of bones.
    #[test]
    fn a_geometry_on_one_bone_has_places_too() {
        let (mut d, virt, _) = caged(0x10, right());
        let home = Home::read(&[(d.clone(), virt)]).unwrap().unwrap();
        let r = R { d: &d, virt };
        let vb = r.v(geometry(&r, 0, (0, 0)).unwrap() + 8).unwrap();
        let (decl, data, at) = (r.v(vb + 0x40).unwrap(), r.p(vb + 0x18).unwrap(), d.len());
        d[decl + 4 * 33..][..4].copy_from_slice(&((at - data) as u32).to_le_bytes());
        (d[decl + 0xD0 + 33], d[decl + 0x104 + 33]) = (8, 0x10);
        d.extend([1u16; 16].into_iter().flat_map(u16::to_le_bytes));
        let mut files = [(d, virt)];
        home.place(&mut files).unwrap();
        let r = R { d: &files[0].0, virt };
        let first = &placed(&r).unwrap()[0];
        assert_eq!((first.at, &first.on), (at, &vec![5; 4]));
        for (v, &place) in first.places.iter().enumerate() {
            assert_eq!(numbers(&r, at + 8 * v).unwrap(), rigid(5, place));
        }
    }

    #[test]
    fn what_is_too_far_out_of_its_cells_goes_with_its_bone() {
        let (stock, virt, _) = caged(0x10, right());
        let mut home = Home::read(&[(stock, virt)]).unwrap().unwrap();
        let other = [0, 1, 2, 3];
        // the cells end at x 9
        let near = home.bent(1, OUT, other, [9.04, 0.0, 0.0]).unwrap().unwrap();
        assert_eq!((near[0], near[3]), (3, u16::MAX));
        assert!(home.bent(1, OUT, other, [9.06, 0.0, 0.0]).unwrap().is_none());
        assert!(home.bent(1, 0.1, other, [9.06, 0.0, 0.0]).unwrap().is_some());
        // the body doesn't open, so all of it can bend
        home.body = Some(1);
        assert_eq!(home.bent(1, OUT, other, [9.5, 0.0, 0.0]).unwrap(), Some(near));
    }

    #[test]
    fn a_car_without_a_cage_has_no_places_in_it() {
        let (mut d, virt, _) = caged(0x10, right());
        d[CAGE..CAGE + 8].fill(0);
        assert!(Home::read(&[(d, virt)]).unwrap().is_none());
        assert!(Home::read(&[]).unwrap().is_none());
    }
}
