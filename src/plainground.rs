//! A plain surface where a map mod has ground to stand on and shows nothing. Many mods change the buildings and leave the
//! models of the ground to GTA V.

use crate::groundcut::{Budget, COLUMN, CellMap, CellSet, Cells, Face, HOLDS, area, box_of, large, look, slot};
use crate::model::Geometry;
use crate::place::{self, Box3};
use anyhow::{Result, ensure};
use std::collections::{HashMap, HashSet};

type Cell = [i32; 3];

/// Ground is drawn when the mod shows something from this many cells under it to this many over it.
const DRAWN: std::ops::RangeInclusive<i32> = -12..=2;
/// Cells next to each other are one piece of ground when they are at most this many apart in height.
const STEP: i32 = 2;
/// A piece has at least this many columns, 4 square metres, and is 3 wide everywhere. The top of a wall is not.
const SMALLEST: usize = 16;
/// Something this many cells up leaves no room to stand.
const HEAD: std::ops::RangeInclusive<i32> = 3..=7;
/// Ground is still there this many cells in under something low, like a bench. The bottom of a floor is not.
const UNDER: u8 = 4;
/// Under a roof and over its edge, the ground is this many cells down.
const DOWN: std::ops::RangeInclusive<i32> = 5..=60;
/// With less than this many cells between them, two layers are one hill. Nobody stands in there.
const ROOM: i32 = 7;
/// The ground this many cells down over one side is enough for a roof. A terrace is lower.
const HIGH: i32 = 10;
/// Longer triangles are halved before they are looked at, and those partly in at most to this size, in metres.
const LONGEST: f32 = 32.0;
const SMALL: f32 = 0.5;
/// The surface is this far under the collision, so that it doesn't flicker through what the mod shows at the same height.
const LOWER: f32 = 0.03;
/// Its edges go down this far, so that you don't look under it.
const EDGE: f32 = 0.5;
/// A part is about this wide at most, and has at most this many triangles.
const WIDE: f32 = 80.0;
const MOST_FACES: usize = 20_000;
/// The most parts of triangles to look at, and the most triangles to make.
const MOST: usize = 400_000_000;
const MOST_MADE: usize = 1_000_000;

/// The cells next to `c`, up to `STEP` over and under it.
fn beside(c: Cell) -> impl Iterator<Item = Cell> {
    (-1..=1).flat_map(move |x| (-1..=1).flat_map(move |y| (-STEP..=STEP).map(move |z| [c[0] + x, c[1] + y, c[2] + z])))
}

/// The cells of `held` that you can get to from where nothing is over you, and a little way in under what is low.
fn open(held: &Cells, drawn: &Cells) -> Cells {
    let mut top: CellMap<[i32; 2], i32> = CellMap::default();
    for c in held.iter().chain(drawn.iter()) {
        let z = top.entry([c[0], c[1]]).or_insert(c[2]);
        *z = (*z).max(c[2]);
    }
    let low = |c: &Cell| HEAD.map(|k| [c[0], c[1], c[2] + k]).any(|n| held.contains(&n) || drawn.contains(&n));
    // what is not in the open so far, and how far in under something low the ones of it are that are reached
    let (mut rest, mut out, mut far) = (Cells::default(), Cells::default(), CellMap::<Cell, u8>::default());
    // the ones to go on from, by how far in they are: the least first, so that none comes up more than a few times
    let mut now: [Vec<Cell>; UNDER as usize + 1] = Default::default();
    for c in held.iter() {
        if top[&[c[0], c[1]]] <= c[2] + STEP {
            out.insert(c);
            now[0].push(c);
        } else {
            rest.insert(c);
        }
    }
    while let Some((from, c)) = now.iter_mut().enumerate().find_map(|(i, l)| Some((i as u8, l.pop()?))) {
        for n in beside(c) {
            if !rest.contains(&n) {
                continue;
            }
            if !low(&n) {
                rest.remove(&n);
                out.insert(n);
                now[0].push(n);
            } else if from < UNDER && far.get(&n).is_none_or(|had| from + 1 < *had) {
                far.insert(n, from + 1);
                now[from as usize + 1].push(n);
            }
        }
    }
    out.extend(far.into_keys());
    out
}

/// The cells of ground in `held` over which nothing is `drawn`, and the ones right next to them. `cut` is the ground that
/// did not go in: a roof is still one when the ground under it is gone.
pub fn bare(held: &CellMap<Cell, f32>, cut: &Cells, drawn: &Cells) -> Cells {
    let up = |c: &Cell, by: i32| [c[0], c[1], c[2] + by];
    let held: Cells = held.keys().copied().collect();
    let left: Cells = open(&held, drawn).iter().filter(|c| !DRAWN.into_iter().any(|k| drawn.contains(&up(c, k)))).collect();
    // only what is part of a square of 3 by 3
    let near = |c: Cell, x: i32, y: i32| (-STEP..=STEP).map(move |z| [c[0] + x, c[1] + y, c[2] + z]);
    let mut all = Cells::default();
    for c in left.iter() {
        if (0..9).all(|i| near(c, i % 3 - 1, i / 3 - 1).any(|n| left.contains(&n))) {
            all.extend(beside(c).filter(|n| left.contains(n)));
        }
    }
    let (mut seen, mut kept) = (Cells::default(), Cells::default());
    for c in all.iter() {
        if !seen.insert(c) {
            continue;
        }
        let (mut piece, mut i) = (vec![c], 0);
        while let Some(&c) = piece.get(i) {
            i += 1;
            piece.extend(beside(c).filter(|n| all.contains(n) && seen.insert(*n)));
        }
        let columns: CellSet<[i32; 2]> = piece.iter().map(|c| [c[0], c[1]]).collect();
        // what has ground under it is a roof or a ceiling, but a hill under the sky can have some too
        let there = |c: Cell| held.contains(&c) || cut.contains(&c) || drawn.contains(&c);
        let over = |from: i32| piece.iter().filter(|c| (from..=*DOWN.end()).any(|z| there(up(c, -z)))).count();
        let sky = piece.iter().filter(|c| !(*HEAD.start()..=*DOWN.end()).any(|z| drawn.contains(&up(c, z)))).count();
        let hill = sky * 2 > piece.len() && over(ROOM) * 2 <= piece.len();
        let roof = !hill && over(*DOWN.start()) * 4 > piece.len();
        // the top of a wall has the ground further down over most of its edge, a roof over more than goes on
        let (mut edge, mut on, mut down, mut far) = (0, 0, 0, 0);
        for c in &piece {
            for (x, y) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                if columns.contains(&[c[0] + x, c[1] + y]) {
                    continue;
                }
                edge += 1;
                let below = DOWN.into_iter().find(|z| (1..=3).any(|k| there([c[0] + k * x, c[1] + k * y, c[2] - z])));
                // the gutter of a roof is next to it too, and then it's over
                let past = || (-3 * STEP..=3 * STEP).any(|z| there([c[0] + 3 * x, c[1] + 3 * y, c[2] + z]));
                if near(*c, x, y).any(there) && (below.is_none() || past()) {
                    on += 1;
                } else if let Some(z) = below {
                    down += 1;
                    far += usize::from(z >= HIGH);
                }
            }
        }
        if columns.len() >= SMALLEST && down * 2 <= edge && far <= on && !roof {
            kept.extend(piece);
        }
    }
    let mut out = Cells::default();
    for c in kept.iter() {
        out.extend(beside(c).filter(|n| held.contains(n)));
    }
    out
}

/// The triangles of `held` in the cells `bare`, with their front up and a little lower. One that is partly in is cut up.
pub fn surface(held: &[Face], bare: &Cells) -> Result<Vec<Face>> {
    let around: Box3 = bare.iter().fold(place::NOTHING, |b, c| {
        let at = |by: i32| [0, 1, 2].map(|k| (c[k] + by) as f32 * if k == 2 { crate::groundcut::LAYER } else { COLUMN });
        place::join(b, (at(-1), at(2)))
    });
    let mut budget = Budget::new(MOST);
    let (mut out, mut had) = (Vec::new(), HashSet::new());
    for f in held {
        let (size, n) = area(f);
        if size == 0.0 || !size.is_finite() || n.abs() < HOLDS {
            continue;
        }
        let mut todo = vec![if n < 0.0 { [f[0], f[2], f[1]] } else { *f }];
        while let Some(f) = todo.pop() {
            let b = box_of(&f);
            if (0..3).any(|k| b.1[k] < around.0[k] || b.0[k] > around.1[k]) {
                continue;
            }
            let long = |i: usize| (0..3).map(|k| (f[(i + 1) % 3][k] - f[i][k]).powi(2)).sum::<f32>().sqrt();
            let side = (0..3).max_by(|a, b| long(*a).total_cmp(&long(*b))).unwrap_or(0);
            if long(side) <= LONGEST {
                let (mut all, mut inside) = (0, 0);
                look(&f, COLUMN / 2.0, &mut budget, |_| false, |p, _| {
                    let c = slot(p);
                    all += 1;
                    inside += usize::from((-1..=1).any(|k| bare.contains(&[c[0], c[1], c[2] + k])));
                })?;
                if inside == 0 {
                    continue;
                }
                if inside == all || long(side) <= SMALL {
                    if inside * 2 >= all {
                        let mut key = f.map(|p| p.map(f32::to_bits));
                        key.sort_unstable();
                        if had.insert(key) {
                            out.push(f.map(|p| [p[0], p[1], p[2] - LOWER]));
                            ensure!(out.len() <= MOST_MADE, large());
                        }
                    }
                    continue;
                }
            }
            let [a, b, c] = [0, 1, 2].map(|k| f[(side + k) % 3]);
            let m = [0, 1, 2].map(|k| (a[k] + b[k]) / 2.0);
            todo.extend([[a, m, c], [m, b, c]]);
        }
    }
    Ok(out)
}

/// The sides that the triangles don't share, each with two triangles down from it that face out.
fn edges(surface: &[Face]) -> Vec<[Face; 2]> {
    let key = |p: [f32; 3]| p.map(f32::to_bits);
    let mut times: HashMap<[[u32; 3]; 2], usize> = HashMap::new();
    let both = |a, b| {
        let mut k = [key(a), key(b)];
        k.sort_unstable();
        k
    };
    let sides = || surface.iter().flat_map(|f| (0..3).map(move |i| (f[i], f[(i + 1) % 3])));
    sides().for_each(|(a, b)| *times.entry(both(a, b)).or_default() += 1);
    let low = |p: [f32; 3]| [p[0], p[1], p[2] - EDGE];
    sides().filter(|(a, b)| times[&both(*a, *b)] == 1).map(|(a, b)| [[b, a, low(a)], [b, low(a), low(b)]]).collect()
}

/// `surface` and its edges in parts that each fit in a prop, and where the zero point of each goes.
pub fn parts(surface: &[Face]) -> Vec<([f32; 3], Geometry)> {
    let all: Vec<Face> = surface.iter().copied().chain(edges(surface).into_iter().flatten()).collect();
    let middle = |f: &Face| [0, 1, 2].map(|k| (f[0][k] + f[1][k] + f[2][k]) / 3.0);
    let (mut todo, mut out) = (vec![all], Vec::new());
    while let Some(l) = todo.pop() {
        let (low, high) = l.iter().map(middle).fold(place::NOTHING, |b, p| place::join(b, (p, p)));
        let wide = |k: usize| high[k] - low[k];
        let side = (0..3).max_by(|a, b| wide(*a).total_cmp(&wide(*b))).unwrap_or(0);
        if wide(side) > WIDE || l.len() > MOST_FACES && wide(side) > 1.0 {
            let half = low[side] + wide(side) / 2.0;
            let (a, b): (Vec<_>, Vec<_>) = l.into_iter().partition(|f| middle(f)[side] < half);
            todo.extend([a, b]);
        } else if !l.is_empty() {
            let zero = [0, 1, 2].map(|k| ((low[k] + high[k]) / 2.0).round());
            out.push((zero, geometry(&l, zero)));
        }
    }
    out
}

/// Triangles around `zero`. The upright ones share no corners with the others, or the light would run over the edge.
fn geometry(l: &[Face], zero: [f32; 3]) -> Geometry {
    let (mut had, mut positions, mut indices) = (HashMap::new(), Vec::new(), Vec::new());
    for f in l {
        let upright = area(f).1.abs() < HOLDS;
        for p in f {
            indices.push(*had.entry((p.map(f32::to_bits), upright)).or_insert_with(|| {
                positions.push([0, 1, 2].map(|k| p[k] - zero[k]));
                positions.len() as u32 - 1
            }));
        }
    }
    let uvs = positions.iter().map(|p: &[f32; 3]| [p[0] * 0.25, p[1] * 0.25]).collect();
    Geometry { positions, uvs: Some(uvs), more_uvs: Vec::new(), normals: Vec::new(), indices, shader: 0, joints: Vec::new(), weights: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two triangles between the corners `a` and `b`, flat.
    fn sheet(a: [f32; 2], b: [f32; 2], z: f32) -> [Face; 2] {
        let [a, b, c, d] = [[a[0], a[1], z], [b[0], b[1], z], [b[0], a[1], z], [a[0], b[1], z]];
        [[a, c, b], [a, b, d]]
    }

    fn cells(l: &[Face]) -> CellMap<Cell, f32> {
        let mut out = CellMap::default();
        for f in l {
            look(f, COLUMN / 2.0, &mut Budget::new(MOST), |_| false, |p, _| {
                out.insert(slot(p), p[2]);
            }).unwrap();
        }
        out
    }

    fn drawn(l: &[Face]) -> Cells {
        cells(l).into_keys().collect()
    }

    fn size(l: &[Face]) -> f32 {
        l.iter().map(|f| area(f).0).sum()
    }

    fn made(held: &[Face], shown: &[Face]) -> Vec<Face> {
        surface(held, &bare(&cells(held), &Cells::default(), &drawn(shown))).unwrap()
    }

    #[test]
    fn only_what_shows_nothing_gets_a_surface() {
        let ground = sheet([0.0, 0.0], [20.0, 10.0], 0.1);
        assert!(made(&ground, &ground).is_empty());
        // the half that is not drawn, and a little under the edge of the other
        let half = made(&ground, &sheet([0.0, 0.0], [10.0, 10.0], 0.1));
        assert!((100.0..=112.0).contains(&size(&half)), "{}", size(&half));
        assert!(half.iter().flatten().all(|p| p[0] >= 9.0 && (p[2] - 0.07).abs() < 1e-4), "{half:?}");
        // all of it, in no more triangles than it had, and it faces up when the collision faces down
        let down = ground.map(|[a, b, c]| [a, c, b]);
        for held in [ground, down] {
            let all = made(&held, &[]);
            assert_eq!((all.len(), size(&all)), (2, 200.0));
            assert!(all.iter().all(|f| area(f).1 > 0.99));
        }
        // the same ground twice is one
        assert_eq!(made(&[ground, down].concat(), &[]).len(), 2);
    }

    #[test]
    fn ground_drawn_a_little_higher_or_lower_is_drawn() {
        let ground = sheet([0.0, 0.0], [10.0, 10.0], 0.1);
        for z in [0.6, -2.8] {
            assert!(made(&ground, &sheet([0.0, 0.0], [10.0, 10.0], z)).is_empty(), "{z}");
        }
        // a cellar is not the ground over it
        assert_eq!(size(&made(&ground, &sheet([0.0, 0.0], [10.0, 2.0], -3.4))), 100.0);
        // what is drawn over your head is not the ground
        let long = sheet([0.0, 0.0], [30.0, 10.0], 0.1);
        assert_eq!(size(&made(&long, &sheet([10.0, 0.0], [20.0, 10.0], 3.1))), 300.0);
    }

    #[test]
    fn the_top_of_a_wall_nobody_sees_is_no_ground() {
        assert!(made(&sheet([0.0, 0.0], [30.0, 0.6], 3.1), &[]).is_empty());
        assert!(made(&sheet([0.0, 0.0], [1.5, 1.5], 3.1), &[]).is_empty());
        assert!(!made(&sheet([0.0, 0.0], [3.0, 3.0], 3.1), &[]).is_empty());
        // and neither is the underside of the ground
        let both = [sheet([0.0, 0.0], [10.0, 10.0], 0.1), sheet([0.0, 0.0], [10.0, 10.0], -1.9)].concat();
        assert!(made(&both, &[]).iter().flatten().all(|p| p[2] > 0.0));
    }

    #[test]
    fn roofs_and_ceilings_are_no_ground() {
        let yard = sheet([0.0, 0.0], [30.0, 30.0], 0.1);
        // a roof whose house is not in the mod, 4 m up, and one half over the end of the ground
        for x in [10.0, 26.0] {
            let both = [yard, sheet([x, 10.0], [x + 8.0, 18.0], 4.1)].concat();
            let l = made(&both, &[]);
            assert!(!l.is_empty() && l.iter().flatten().all(|p| p[2] < 1.0), "{x}");
        }
        // and one next to the end of it
        let both = [yard, sheet([30.5, 10.0], [38.0, 18.0], 4.1)].concat();
        assert!(made(&both, &[]).iter().flatten().all(|p| p[2] < 1.0));
        // the ceiling of a house that is drawn, with the floor under it, and no way in from the yard
        let house = |z| sheet([10.0, 10.0], [20.0, 20.0], z);
        let held = [house(0.1), house(2.6), house(3.0)].concat();
        assert!(made(&held, &[house(0.1), house(3.0)].concat()).is_empty());
        // a roof over ground that did not go in
        let (yard, roof) = (sheet([0.0, 0.0], [30.0, 30.0], 0.1), sheet([10.0, 10.0], [18.0, 18.0], 2.9));
        let with = |cut: &[Face]| bare(&cells(&roof), &drawn(cut), &Cells::default()).iter().count();
        assert!(with(&[]) > 0 && with(&yard) == 0);
        // one with a gutter around it that did not go in either, where the ground has a hole under it
        let around = |z| [sheet([8.0, 8.0], [10.0, 20.0], z), sheet([18.0, 8.0], [20.0, 20.0], z), sheet([10.0, 8.0], [18.0, 10.0], z), sheet([10.0, 18.0], [18.0, 20.0], z)].concat();
        let gutter = [[9.6, 9.6, 10.0, 18.4], [18.0, 9.6, 18.4, 18.4], [10.0, 9.6, 18.0, 10.0], [10.0, 18.0, 18.0, 18.4]].map(|[a, b, c, d]| sheet([a, b], [c, d], 3.3)).concat();
        assert_eq!(with(&[around(0.1), gutter].concat()), 0);
        // a terrace is ground
        let high = [sheet([0.0, 0.0], [30.0, 10.0], 0.1), sheet([0.0, 10.0], [30.0, 30.0], 2.1)].concat();
        assert!(made(&high, &[]).iter().flatten().any(|p| p[2] > 2.0));
    }

    #[test]
    fn a_hill_with_something_under_a_part_of_it_is_ground() {
        let hill = sheet([0.0, 0.0], [40.0, 40.0], 3.1);
        let part = |z| sheet([2.0, 2.0], [38.0, 20.0], z);
        let left = |cut: &[Face], drawn_: &[Face]| bare(&cells(&hill), &drawn(cut), &drawn(drawn_)).iter().count();
        let all = left(&[], &[]);
        assert!(all > 0);
        // a second layer close under it, all over or not, and a tunnel
        for cut in [part(1.85), part(-0.9), sheet([2.0, 2.0], [38.0, 38.0], 1.85)] {
            assert_eq!(left(&cut, &[]), all);
        }
        // under a roof that is drawn it's a ceiling
        assert_eq!(left(&part(-0.9), &sheet([0.0, 0.0], [40.0, 40.0], 6.1)), 0);
        // and with ground under all of it, it's a roof
        assert_eq!(left(&sheet([-2.0, -2.0], [42.0, 42.0], -0.9), &[]), 0);
    }

    #[test]
    fn its_edges_go_down_and_face_out() {
        let ground = sheet([100.0, 0.0], [104.0, 4.0], 0.0);
        let l = edges(&ground);
        assert_eq!(l.len(), 4);
        for f in l.iter().flatten() {
            let [a, b, c] = *f;
            let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2]];
            // from the middle of the ground out
            assert!(n[0] * (a[0] - 102.0) + n[1] * (a[1] - 2.0) > 0.0 && f.iter().any(|p| p[2] == -EDGE), "{f:?}");
        }
    }

    #[test]
    fn large_ground_goes_in_parts() {
        let ground = made(&sheet([1000.0, 0.0], [1200.0, 90.0], 0.1), &[]);
        let l = parts(&ground);
        assert!(l.len() > 2);
        let mut all = 0.0;
        for (zero, g) in &l {
            assert!(g.positions.iter().flatten().all(|c| c.abs() < 90.0) && g.uvs.as_ref().unwrap().len() == g.positions.len());
            let at = |i: u32| [0, 1, 2].map(|k| g.positions[i as usize][k] + zero[k]);
            all += g.indices.chunks_exact(3).map(|t| [at(t[0]), at(t[1]), at(t[2])]).filter(|f| area(f).1 > 0.9).map(|f| area(&f).0).sum::<f32>();
        }
        assert!((all - 18000.0).abs() < 2.0, "{all}");
        assert!(parts(&[]).is_empty());
    }
}
