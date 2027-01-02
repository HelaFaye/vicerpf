//! How much of a GTA V map mod's ground goes with it: the part near what the mod shows. And which of its floors have
//! nothing to stand on.

use crate::bound::{Mesh, Prim};
use crate::place::{self, Box3};
use anyhow::{Result, ensure};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A triangle.
pub type Face = [[f32; 3]; 3];

/// Ground stays when it is in a cell with something the mod shows, or in one next to that. So all of it stays up to about
/// this many metres away, and what is twice as far along an axis goes, but for the rest of a small triangle.
const CELL: f32 = 1.0;
/// Triangles are looked at in parts of this size.
const STEP: f32 = 0.5;
/// A triangle of ground that is only partly near is halved until its longest side is this long.
const SMALLEST: f32 = 2.0;
/// Longer ones are halved before they are looked at.
const LONGEST: f32 = 64.0;
/// A thin one with more parts of a side than this is looked at in slices.
const FEW: usize = 8;
/// The most parts to look at for the cut, and for the floors. A normal map has a few million, and one with 20 square
/// kilometres of ground about 1,700 million.
const MOST_NEAR: usize = 1_000_000_000;
const MOST_FLOOR: usize = 3_000_000_000;
/// The most blocks of cells to keep, which is about a gigabyte. That large map has 9 million.
const MOST_BLOCKS: usize = 20_000_000;
/// A side with more parts than this is too long for halves to be of use.
const WIDEST: usize = 40_000;

/// Ground that is not near goes in all the same when ground that stays is around it, up to this many square metres: a
/// yard with nothing in its middle would be a pit. A larger one, like the land inside a race track, is GTA VI's.
const PIT: usize = 2500;

/// The cells the floors are looked up in, across and up.
pub const COLUMN: f32 = 0.5;
pub const LAYER: f32 = 0.25;
/// Collision holds a floor from this far above it to this far below.
const ABOVE: f32 = 0.3;
const BELOW: f32 = 1.0;
/// Counted too, but nothing goes by it: collision that is no further below than this.
const CLOSE: f32 = 0.3;
/// Steeper than this is no floor (the height of a normal of length 1), and steeper than this holds nothing.
pub const FLOOR: f32 = 0.7;
pub const HOLDS: f32 = 0.5;

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}

/// The longest side of a triangle: which, and how long.
fn longest(f: &Face) -> (usize, f32) {
    let long = |i: usize| sub(f[(i + 1) % 3], f[i]).iter().map(|c| c * c).sum::<f32>().sqrt();
    (0..3).map(|i| (i, long(i))).fold((0, 0.0), |a, b| if b.1 > a.1 || b.1.is_nan() { b } else { a })
}

/// The area of a triangle, and the height of its normal of length 1.
pub fn area(f: &Face) -> (f32, f32) {
    let (a, b) = (sub(f[1], f[0]), sub(f[2], f[0]));
    let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let l = n.iter().map(|c| c * c).sum::<f32>().sqrt();
    (l / 2.0, if l > 0.0 { n[2] / l } else { 1.0 })
}

/// How many parts a side of `f` has, when none is longer than `step`.
fn parts(f: &Face, step: f32) -> usize {
    (longest(f).1 / step).ceil().max(1.0) as usize
}

/// The middle of each of the `n` * `n` equal parts of a triangle.
fn middles(f: Face, n: usize) -> impl Iterator<Item = [f32; 3]> {
    let (a, u, v) = (f[0], sub(f[1], f[0]), sub(f[2], f[0]));
    let at = move |i: f32, j: f32| std::array::from_fn(|k| a[k] + (u[k] * i + v[k] * j) / n as f32);
    (0..n).flat_map(move |i| {
        (0..n - i).flat_map(move |j| {
            let (x, y) = (i as f32, j as f32);
            let other = (i + j + 1 < n).then(|| at(x + 2.0 / 3.0, y + 2.0 / 3.0));
            std::iter::once(at(x + 1.0 / 3.0, y + 1.0 / 3.0)).chain(other)
        })
    })
}

/// The middles of the parts of a long, thin triangle, each with its share of the whole. It's cut into `n` slices across its
/// longest side, and each slice into parts no wider than `step`. The second number is the most parts there can be.
fn slices(f: Face, n: usize, step: f32) -> (impl Iterator<Item = ([f32; 3], f64)>, usize) {
    let [a, b, c] = [0, 1, 2].map(|k| f[(longest(&f).0 + k) % 3]);
    let (u, v) = (sub(b, a), sub(c, a));
    let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f32>();
    // how far along the longest side the third corner is, and the way to it from there
    let s = (dot(u, v) / dot(u, u)).clamp(0.0, 1.0);
    let high: [f32; 3] = std::array::from_fn(|k| v[k] - u[k] * s);
    let across = move |part: f32| ((dot(high, high).sqrt() * part / step).ceil() as usize).max(1);
    // the share of the triangle before `t`
    let before = move |t: f64| {
        let s = f64::from(s);
        if t < s {
            t * t / s
        } else if t < 1.0 {
            1.0 - (1.0 - t).powi(2) / (1.0 - s)
        } else {
            1.0
        }
    };
    let all = (0..n).flat_map(move |i| {
        let t = (i as f32 + 0.5) / n as f32;
        let wide = if t < s { t / s } else { (1.0 - t) / (1.0 - s) };
        let m = across(wide);
        let share = (before((i + 1) as f64 / n as f64) - before(i as f64 / n as f64)) / m as f64;
        (0..m).map(move |j| {
            let by = wide * (j as f32 + 0.5) / m as f32;
            let p: [f32; 3] = std::array::from_fn(|k| a[k] + u[k] * t + high[k] * by);
            (p, share)
        })
    });
    (all, n.saturating_mul(across(1.0)))
}

/// Counts what is looked at, up to `most`.
pub struct Budget {
    used: usize,
    most: usize,
}

impl Budget {
    pub fn new(most: usize) -> Self {
        Budget { used: 0, most }
    }

    fn take(&mut self, n: usize) -> Result<()> {
        self.used = self.used.saturating_add(n);
        ensure!(self.used <= self.most, large());
        Ok(())
    }
}

/// The map is over one of the limits.
#[derive(Debug)]
pub struct TooLarge(pub String);

impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TooLarge {}

pub fn large() -> TooLarge {
    TooLarge("the map is too large to look for its floors".into())
}

/// Gives `see` the middles of the parts of `f`, about `step` in size, each with its share of the whole. A long triangle is
/// halved first, and halves that `skip` says are not looked at.
pub fn look(f: &Face, step: f32, budget: &mut Budget, skip: impl Fn(&Face) -> bool, mut see: impl FnMut([f32; 3], f64)) -> Result<()> {
    let mut todo = vec![(*f, 1.0)];
    while let Some((f, share)) = todo.pop() {
        if skip(&f) {
            continue;
        }
        let (n, (side, long)) = (parts(&f, step), longest(&f));
        if n <= WIDEST && long > LONGEST {
            budget.take(1)?;
            let [a, b, c] = [0, 1, 2].map(|k| f[(side + k) % 3]);
            let m = std::array::from_fn(|k| (a[k] + b[k]) / 2.0);
            todo.extend([([a, m, c], share / 2.0), ([m, b, c], share / 2.0)]);
        } else if n > FEW && n <= WIDEST && long * long > 6.0 * area(&f).0 {
            // of a square cut in two it is 4 times the area
            let (all, most) = slices(f, n, step);
            budget.take(most)?;
            all.for_each(|(p, part)| see(p, share * part));
        } else {
            budget.take(n.saturating_mul(n))?;
            middles(f, n).for_each(|p| see(p, share / (n * n) as f64));
        }
    }
    Ok(())
}

/// A quick hash for the numbers of a cell. A large map has tens of millions of them.
#[derive(Default)]
pub struct Quick(u64);

impl Hasher for Quick {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes.chunks(4) {
            let mut n = [0; 4];
            n[..b.len()].copy_from_slice(b);
            self.0 = (self.0.rotate_left(5) ^ u64::from(u32::from_le_bytes(n))).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
    }

    /// The high bits are the well mixed ones, and a map looks at the low ones first.
    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }
}

pub type CellMap<K, V> = HashMap<K, V, BuildHasherDefault<Quick>>;
pub type CellSet<K> = HashSet<K, BuildHasherDefault<Quick>>;

/// A set of cells that takes little memory: a bit for each cell, in blocks of 4 by 4 by 4.
#[derive(Default)]
pub struct Cells {
    /// where the bits of a block are
    blocks: CellMap<[i32; 3], u32>,
    bits: Vec<u64>,
    /// the last block something went in, as the next cell is mostly in it too
    last: Option<([i32; 3], u32)>,
}

/// The block of a cell, and its bit there.
fn block(c: [i32; 3]) -> ([i32; 3], u64) {
    (c.map(|c| c >> 2), 1 << (c[0] & 3 | (c[1] & 3) << 2 | (c[2] & 3) << 4))
}

impl Extend<[i32; 3]> for Cells {
    fn extend<T: IntoIterator<Item = [i32; 3]>>(&mut self, l: T) {
        l.into_iter().for_each(|c| {
            self.insert(c);
        });
    }
}

impl FromIterator<[i32; 3]> for Cells {
    fn from_iter<T: IntoIterator<Item = [i32; 3]>>(l: T) -> Cells {
        let mut out = Cells::default();
        out.extend(l);
        out
    }
}

impl Cells {
    /// True when it was not there yet.
    pub fn insert(&mut self, c: [i32; 3]) -> bool {
        let (key, bit) = block(c);
        let at = match self.last {
            Some((k, at)) if k == key => at,
            _ => *self.blocks.entry(key).or_insert(self.bits.len() as u32),
        };
        self.last = Some((key, at));
        if at as usize == self.bits.len() {
            self.bits.push(0);
        }
        let bits = &mut self.bits[at as usize];
        let new = *bits & bit == 0;
        *bits |= bit;
        new
    }

    pub fn remove(&mut self, c: &[i32; 3]) {
        let (key, bit) = block(*c);
        if let Some(at) = self.blocks.get(&key) {
            self.bits[*at as usize] &= !bit;
        }
    }

    fn bits(&self, block: &[i32; 3]) -> u64 {
        self.blocks.get(block).map_or(0, |at| self.bits[*at as usize])
    }

    pub fn contains(&self, c: &[i32; 3]) -> bool {
        let (key, bit) = block(*c);
        self.bits(&key) & bit != 0
    }

    pub fn iter(&self) -> impl Iterator<Item = [i32; 3]> + '_ {
        self.blocks.iter().flat_map(move |(key, at)| {
            let bits = self.bits[*at as usize];
            (0..64).filter(move |i| bits >> i & 1 == 1).map(move |i| std::array::from_fn(|k| key[k] * 4 + (i >> (2 * k) & 3)))
        })
    }

    pub fn blocks(&self) -> usize {
        self.bits.len()
    }

    /// The highest one in the column of `top`, from there down to `low`.
    fn highest(&self, top: [i32; 3], low: i32) -> Option<i32> {
        let (mut key, _) = block(top);
        let mut bits = self.bits(&key);
        (low..=top[2]).rev().find(|z| {
            let (k, bit) = block([top[0], top[1], *z]);
            if k != key {
                (key, bits) = (k, self.bits(&k));
            }
            bits & bit != 0
        })
    }

    /// Is one of them from `low` to `high`?
    fn any(&self, low: [i32; 3], high: [i32; 3]) -> bool {
        let inside = |key: &[i32; 3], bits: u64| {
            (0..64).any(|i| bits >> i & 1 == 1 && (0..3).all(|k| (low[k]..=high[k]).contains(&(key[k] * 4 + (i >> (2 * k) & 3)))))
        };
        let (a, b) = (low.map(|c| c >> 2), high.map(|c| c >> 2));
        // the shorter way: the blocks of the box, or all there are
        if (0..3).map(|k| (f64::from(b[k]) - f64::from(a[k]) + 1.0).max(0.0)).product::<f64>() > self.blocks.len() as f64 {
            return self.blocks.iter().any(|(key, at)| inside(key, self.bits[*at as usize]));
        }
        (a[0]..=b[0]).any(|x| (a[1]..=b[1]).any(|y| (a[2]..=b[2]).any(|z| inside(&[x, y, z], self.bits(&[x, y, z])))))
    }
}

/// Where the mod shows something.
pub struct Near {
    cells: Cells,
    /// those and the ones next to them
    close: Cells,
    around: Box3,
    /// the boxes of the ground: what is away from all of them does not count
    of: Vec<Box3>,
    budget: Budget,
}

fn cell(p: [f32; 3]) -> [i32; 3] {
    p.map(|c| (c / CELL).floor() as i32)
}

/// Is `b` more than two cells away from `a`?
fn away(a: &Box3, b: &Box3) -> bool {
    (0..3).any(|k| b.1[k] < a.0[k] - 2.0 * CELL || b.0[k] > a.1[k] + 2.0 * CELL)
}

/// Adds `c` and the cells next to it, and `c` to the box.
fn close_by(close: &mut Cells, around: &mut Box3, c: [i32; 3]) {
    close.extend((0..27).map(|i| [c[0].saturating_add(i % 3 - 1), c[1].saturating_add(i / 3 % 3 - 1), c[2].saturating_add(i / 9 - 1)]));
    *around = place::join(*around, (c.map(|c| c as f32 * CELL), c.map(|c| (c as f32 + 1.0) * CELL)));
}

pub fn box_of(f: &Face) -> Box3 {
    f.iter().fold(place::NOTHING, |b, p| place::join(b, (*p, *p)))
}

/// The mod's ground, by whether it is near what the mod shows.
pub struct Pits {
    far: Cells,
    near: Cells,
    budget: Budget,
}

impl Default for Pits {
    fn default() -> Self {
        Pits { far: Cells::default(), near: Cells::default(), budget: Budget::new(MOST_NEAR) }
    }
}

impl Pits {
    /// The cells of the pits: pieces of far ground of up to `PIT` columns, with ground that stays along more than half of
    /// their edge. A cellar or a floor over the yard is a piece of its own.
    fn find(&self) -> Cells {
        let (mut pits, mut large) = (Cells::default(), Cells::default());
        for c in self.far.iter() {
            if pits.contains(&c) || large.contains(&c) {
                continue;
            }
            let (mut seen, mut columns, mut l, mut i, mut size) = (Cells::from_iter([c]), Cells::default(), vec![c], 0, 0);
            // the sides of its columns, and if ground that stays is beside them
            let mut edge: HashMap<[i32; 3], bool> = HashMap::new();
            // one that gets to where another did not end does not end either
            let ends = loop {
                let Some(&c) = l.get(i) else { break true };
                i += 1;
                size += usize::from(columns.insert([c[0], c[1], 0]));
                if size > PIT {
                    break false;
                }
                let mut meets = false;
                for (side, by) in (0..).zip(sides(c)) {
                    let mut on = false;
                    for n in by {
                        meets |= large.contains(&n);
                        if self.far.contains(&n) {
                            on = true;
                            if seen.insert(n) {
                                l.push(n);
                            }
                        }
                    }
                    if !on {
                        *edge.entry([c[0], c[1], side]).or_default() |= by.iter().any(|n| self.near.contains(n));
                    }
                }
                if meets {
                    break false;
                }
            };
            // a high wall has cells over the ground beside it, so the sides count once each and not where the piece goes on
            edge.retain(|c, near| *near || !columns.contains(&[c[0].saturating_add([1, -1, 0, 0][c[2] as usize]), c[1].saturating_add([0, 0, 1, -1][c[2] as usize]), 0]));
            if ends && edge.values().filter(|near| **near).count() * 2 > edge.len() { &mut pits } else { &mut large }.extend(l);
        }
        pits
    }
}

/// The cells next to `c` on each of its four sides, up to 2 over and under it.
fn sides(c: [i32; 3]) -> [[[i32; 3]; 5]; 4] {
    [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(x, y)| [0, 1, -1, 2, -2].map(|z| [c[0].saturating_add(x), c[1].saturating_add(y), c[2].saturating_add(z)]))
}

impl Near {
    /// For ground in the boxes `of`.
    pub fn new(of: Vec<Box3>) -> Self {
        Near { cells: Cells::default(), close: Cells::default(), around: place::NOTHING, of, budget: Budget::new(MOST_NEAR) }
    }

    /// Adds something the mod shows.
    pub fn add(&mut self, f: &Face) -> Result<()> {
        self.add_in(f, &([f32::MIN; 3], [f32::MAX; 3]))
    }

    /// Adds what of `f` is over or under the box `b`, or in it.
    pub fn add_in(&mut self, f: &Face, b: &Box3) -> Result<()> {
        let Near { cells, close, around, of, budget } = self;
        look(f, STEP, budget, |f| of.iter().all(|b| away(b, &box_of(f))), |p, _| {
            let c = cell(p);
            if (0..2).all(|k| (b.0[k]..=b.1[k]).contains(&p[k])) && cells.insert(c) {
                close_by(close, around, c);
            }
        })?;
        ensure!(self.close.blocks() <= MOST_BLOCKS, large());
        Ok(())
    }

    /// Adds what you can stand on of the mod's ground to `pits`.
    pub fn sort(&self, l: &[Face], pits: &mut Pits) -> Result<()> {
        let Pits { far, near, budget } = pits;
        // what is outside in x or y has nothing on one side of it
        let outside = |f: &Face| {
            let b = box_of(f);
            away(&self.around, &([b.0[0], b.0[1], self.around.0[2]], [b.1[0], b.1[1], self.around.1[2]]))
        };
        for f in l {
            look(f, STEP, budget, outside, |p, _| {
                let c = cell(p);
                if self.close.contains(&c) { &mut *near } else { &mut *far }.insert(c);
            })?;
        }
        ensure!(far.blocks() + near.blocks() <= MOST_BLOCKS, large());
        Ok(())
    }

    /// The ground in the pits counts as near from here on.
    pub fn fill(&mut self, pits: &Pits) {
        for c in pits.find().iter() {
            close_by(&mut self.close, &mut self.around, c);
        }
    }

    fn has(&self, p: [f32; 3]) -> bool {
        self.close.contains(&cell(p))
    }

    /// Is `b` away from all of it?
    fn outside(&self, b: &Box3) -> bool {
        away(&self.around, b)
    }

    /// Is some of the box `b` near?
    pub fn touches(&self, b: &Box3) -> bool {
        if self.outside(b) {
            return false;
        }
        self.close.any(cell(b.0), cell(b.1))
    }

    /// Puts what stays of the triangle `t` in `out`, and new corners in `positions`. True when it stays whole.
    pub fn cut(&self, positions: &mut Vec<[f32; 3]>, t: [u32; 3], out: &mut Vec<[u32; 3]>) -> bool {
        self.halve(positions, t, out, 0)
    }

    fn halve(&self, positions: &mut Vec<[f32; 3]>, t: [u32; 3], out: &mut Vec<[u32; 3]>, depth: usize) -> bool {
        let f = t.map(|v| positions[v as usize]);
        if self.outside(&box_of(&f)) {
            return false;
        }
        let (side, long) = longest(&f);
        // so far out that halves are no smaller
        let last = !long.is_finite() || depth > 60;
        if long <= LONGEST || last {
            let (mut any, mut all) = (false, true);
            for p in middles(f, if last { 1 } else { parts(&f, STEP) }) {
                if self.has(p) { any = true } else { all = false }
                if any && !all {
                    break;
                }
            }
            if !any {
                return false;
            }
            if all || long <= SMALLEST || last {
                out.push(t);
                return true;
            }
        }
        let [a, b, c] = [0, 1, 2].map(|k| t[(side + k) % 3]);
        let (x, y) = (positions[a as usize], positions[b as usize]);
        let (had, corners) = (out.len(), positions.len());
        positions.push(std::array::from_fn(|k| (x[k] + y[k]) / 2.0));
        let m = corners as u32;
        let first = self.halve(positions, [a, m, c], out, depth + 1);
        if self.halve(positions, [m, b, c], out, depth + 1) && first {
            out.truncate(had);
            positions.truncate(corners);
            out.push(t);
            return true;
        }
        if out.len() == had {
            positions.truncate(corners);
        }
        false
    }
}

/// What you can stand on of some collision, as triangles. Of a sphere, a capsule and a cylinder it's a line along the top,
/// and of a cylinder its two ends too.
pub fn tops(meshes: &[Mesh]) -> Vec<Face> {
    tops_of(meshes.iter().map(|m| (&m.prims[..], &m.positions[..])))
}

/// The same of the shapes and corners of each mesh.
pub fn tops_of<'a>(meshes: impl Iterator<Item = (&'a [Prim], &'a [[f32; 3]])>) -> Vec<Face> {
    let mut out = Vec::new();
    for (prims, positions) in meshes {
        for p in prims {
            top(p, positions, &mut out);
        }
    }
    out.retain(|f| area(f).1.abs() >= HOLDS);
    out
}

fn top(p: &Prim, positions: &[[f32; 3]], out: &mut Vec<Face>) {
    let c = crate::zbn::reach(p, positions);
    match p.kind {
        0 => out.push([c[0], c[1], c[2]]),
        3 => {
            // two of the corners it names are across a side from each other, with the ones opposite the other two
            for (a, b, x, y) in [(0, 1, 2, 3), (0, 2, 1, 3), (0, 3, 1, 2), (1, 2, 0, 3), (1, 3, 0, 2), (2, 3, 0, 1)] {
                out.extend([[c[a], c[x + 4], c[b]], [c[a], c[b], c[y + 4]]]);
            }
        }
        _ => {
            let (a, b) = (c[0], c[c.len() - 1]);
            let up = |p: [f32; 3], r: f32| [p[0], p[1], p[2] + r];
            out.push([up(a, p.radius), up(b, p.radius), up(b, p.radius)]);
            let d = sub(b, a);
            let l = d.iter().map(|c| c * c).sum::<f32>().sqrt();
            // its ends, when it stands
            if p.kind == 4 && l > 0.0 && d[2].abs() / l >= HOLDS {
                let rim = |e: [f32; 3], i: usize| {
                    let (s, c) = (i as f32 * std::f32::consts::TAU / 12.0).sin_cos();
                    let (x, y) = (e[0] + p.radius * c, e[1] + p.radius * s);
                    [x, y, e[2] - ((x - e[0]) * d[0] + (y - e[1]) * d[1]) / d[2]]
                };
                out.extend([a, b].into_iter().flat_map(|e| (0..12).map(move |i| (e, i))).map(|(e, i)| [e, rim(e, i), rim(e, i + 1)]));
            }
        }
    }
}

/// Where there is something to stand on.
pub struct Ground {
    cells: Cells,
    budget: Budget,
}

impl Default for Ground {
    fn default() -> Self {
        Ground { cells: Cells::default(), budget: Budget::new(MOST_FLOOR) }
    }
}

pub fn slot(p: [f32; 3]) -> [i32; 3] {
    [p[0] / COLUMN, p[1] / COLUMN, p[2] / LAYER].map(|c| c.floor() as i32)
}

impl Ground {
    pub fn add(&mut self, f: &Face) -> Result<()> {
        let Ground { cells, budget } = self;
        look(f, COLUMN / 2.0, budget, |_| false, |p, _| {
            cells.insert(slot(p));
        })?;
        ensure!(self.cells.blocks() <= MOST_BLOCKS, large());
        Ok(())
    }

    /// Is something right under `p`? And is it no more than `CLOSE` below?
    fn holds(&self, p: [f32; 3]) -> [bool; 2] {
        let level = |by: f32| slot([p[0], p[1], p[2] + by]);
        let first = self.cells.highest(level(ABOVE), level(-BELOW)[2]);
        [first.is_some(), first.is_some_and(|z| z >= level(-CLOSE)[2])]
    }

    /// For each of `l`, a list of what the mod shows: its square metres of floor, how many of them have nothing under
    /// them, and how many have nothing close under them.
    pub fn under<I: Iterator<Item = Face> + Send>(&mut self, l: Vec<I>) -> Result<Vec<[f32; 3]>> {
        let (used, most) = (AtomicUsize::new(self.budget.used), self.budget.most);
        let out = l.into_par_iter().map(|faces| {
            let mut size = [0.0; 3];
            for f in faces {
                let mut budget = Budget::new(most);
                let more = self.bare(&f, &mut budget)?;
                size = std::array::from_fn(|k| size[k] + more[k]);
                // the one count of all threads, so that they stop together
                ensure!(used.fetch_add(budget.used, Ordering::Relaxed).saturating_add(budget.used) <= most, large());
            }
            Ok(size)
        });
        let out = out.collect::<Result<Vec<_>>>()?;
        self.budget.used = used.into_inner();
        Ok(out)
    }

    fn bare(&self, f: &Face, budget: &mut Budget) -> Result<[f32; 3]> {
        let (size, up) = area(f);
        if size == 0.0 || up < FLOOR {
            return Ok([0.0; 3]);
        }
        let mut bare = [0.0_f64; 2];
        look(f, COLUMN, budget, |_| false, |p, share| {
            for (bare, held) in bare.iter_mut().zip(self.holds(p)) {
                *bare += if held { 0.0 } else { share };
            }
        })?;
        Ok([size, size * bare[0] as f32, size * bare[1] as f32])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is under one triangle.
    fn under(g: &mut Ground, f: &Face) -> Result<[f32; 3]> {
        Ok(g.under(vec![std::iter::once(*f)])?[0])
    }

    #[test]
    fn floors_are_added_up_in_their_order() {
        let f = |x: f32, z: f32| [[x, 0.0, z], [x + 4.0, 0.0, z], [x, 4.0, z]];
        let mut g = Ground::default();
        g.add(&f(0.0, 0.0)).unwrap();
        // two over the ground, one of them twice, and then one beside it
        let l = || vec![vec![f(0.0, 0.1), f(0.0, 0.1)].into_iter(), vec![f(50.0, 0.1)].into_iter(), Vec::new().into_iter()];
        assert_eq!(g.under(l()).unwrap(), [[16.0, 0.0, 0.0], [8.0; 3], [0.0; 3]]);
        // the most there can be is for all of them
        let used = g.budget.used;
        g.under(l()).unwrap();
        let one = g.budget.used - used;
        g.budget = Budget::new(one);
        g.under(l()).unwrap();
        g.budget = Budget::new(one - 1);
        assert!(g.under(l()).unwrap_err().is::<TooLarge>());
    }

    /// A floor of 4 m by 4 m from the origin on, at `z`.
    fn floor(z: f32) -> [Face; 2] {
        [[[0.0, 0.0, z], [4.0, 0.0, z], [4.0, 4.0, z]], [[0.0, 0.0, z], [4.0, 4.0, z], [0.0, 4.0, z]]]
    }

    fn near() -> Near {
        let mut n = Near::new(vec![([-1e6; 3], [1e6; 3])]);
        floor(10.0).iter().for_each(|f| n.add(f).unwrap());
        n
    }

    fn cut(f: Face) -> (Vec<Face>, bool) {
        let (mut positions, mut out) = (f.to_vec(), Vec::new());
        let whole = near().cut(&mut positions, [0, 1, 2], &mut out);
        (out.into_iter().map(|t| t.map(|v| positions[v as usize])).collect(), whole)
    }

    fn sum(l: &[Face]) -> f32 {
        l.iter().map(|f| area(f).0).sum()
    }

    #[test]
    fn the_parts_of_a_triangle_cover_it() {
        let f = floor(0.0)[0];
        for n in [1, 2, 5] {
            let l: Vec<_> = middles(f, n).collect();
            assert_eq!(l.len(), n * n);
            assert!(l.iter().all(|p| p[0] > p[1] && p[0] < 4.0 && p[1] > 0.0), "{l:?}");
            let mid: f32 = l.iter().map(|p| p[0]).sum::<f32>() / l.len() as f32;
            assert!((mid - 8.0 / 3.0).abs() < 1e-4, "{mid}");
        }
    }

    #[test]
    fn the_slices_of_a_thin_triangle_cover_it() {
        // the third corner over the start, the middle and the end of the longest side
        for x in [0.0, 13.0, 40.0] {
            let f = [[0.0, 0.0, 1.0], [40.0, 0.0, 1.0], [x, 3.0, 1.0]];
            let (all, most) = slices(f, 80, 0.5);
            let l: Vec<_> = all.collect();
            assert!(l.len() <= most && (240..=480).contains(&l.len()), "{} {most}", l.len());
            assert!(l.iter().all(|(p, share)| *share > 0.0 && p[1] > 0.0 && p[1] < 3.0 && p[2] == 1.0), "{l:?}");
            assert!((l.iter().map(|x| x.1).sum::<f64>() - 1.0).abs() < 1e-9);
            // the middle of them all is the middle of the triangle
            let mid = [0, 1].map(|k| l.iter().map(|(p, share)| f64::from(p[k]) * share).sum::<f64>());
            assert!((mid[0] - f64::from(40.0 + x) / 3.0).abs() < 0.05 && (mid[1] - 1.0).abs() < 0.05, "{mid:?}");
        }
    }

    #[test]
    fn ground_near_the_mod_stays_whole() {
        for z in [10.0, 9.1, 10.9] {
            let f = floor(z)[0];
            assert_eq!(cut(f), (vec![f], true));
        }
    }

    #[test]
    fn ground_away_from_it_goes() {
        // under it, over it, and beside it
        for f in [floor(6.0)[0], floor(14.0)[0], floor(10.0)[0].map(|p| [p[0] + 50.0, p[1], p[2]])] {
            assert_eq!(cut(f), (Vec::new(), false));
        }
    }

    /// A flat piece between the corners `a` and `b`.
    fn slab(a: [f32; 2], b: [f32; 2]) -> [Face; 2] {
        let at = |x: f32, y: f32| [x, y, 0.5];
        [[at(a[0], a[1]), at(b[0], a[1]), at(b[0], b[1])], [at(a[0], a[1]), at(b[0], b[1]), at(a[0], b[1])]]
    }

    /// Does ground at `at` stay, of a floor of 200 m by 200 m under a frame of 1 m wide that is `wide` across inside? With
    /// a `gate`, 6 m of the frame are left out.
    fn in_a_frame(wide: f32, gate: bool, at: [f32; 2]) -> bool {
        let (r, o) = (wide / 2.0, wide / 2.0 + 1.0);
        let mut n = Near::new(vec![([-1e6; 3], [1e6; 3])]);
        let last = if gate { r - 6.0 } else { r };
        for f in [slab([-o, -o], [o, -r]), slab([-o, r], [o, o]), slab([-o, -r], [-r, r]), slab([r, -r], [o, last])].concat() {
            n.add(&f).unwrap();
        }
        let ground = [[[-100.0, -100.0, 0.5], [100.0, -100.0, 0.5], [100.0, 100.0, 0.5]], [[-100.0, -100.0, 0.5], [100.0, 100.0, 0.5], [-100.0, 100.0, 0.5]]];
        // a cellar under all of it and a floor over it are no pits
        let level = |z: f32| ground.map(|f| f.map(|p| [p[0], p[1], z]));
        let mut pits = Pits::default();
        n.sort(&ground, &mut pits).unwrap();
        n.sort(&level(-9.5), &mut pits).unwrap();
        n.sort(&level(10.5), &mut pits).unwrap();
        n.fill(&pits);
        assert!(n.has([r + 0.5, 0.0, 0.5]) && !n.has([o + 3.0, 0.0, 0.5]));
        assert!([-9.5, 10.5].into_iter().all(|z| !n.has([r + 0.5, 0.0, z]) && !n.has([at[0], at[1], z])));
        n.has([at[0], at[1], 0.5])
    }

    #[test]
    fn a_yard_with_nothing_in_its_middle_is_no_pit() {
        assert!([[0.0; 2], [9.0, 9.0], [-9.5, 3.0]].into_iter().all(|p| in_a_frame(20.0, false, p)));
        // open on one side to ground that goes on, and too large
        assert!(!in_a_frame(20.0, true, [0.0; 2]) && !in_a_frame(60.0, false, [0.0; 2]));
    }

    #[test]
    fn a_yard_at_the_end_of_the_ground_is_no_pit() {
        // a yard of 20 m whose fourth side is the end of the ground, or a wall that is `high`
        let stays = |high: f32, fences: &[[[f32; 2]; 2]]| {
            let mut n = Near::new(vec![([-1e6; 3], [1e6; 3])]);
            fences.iter().flat_map(|f| slab(f[0], f[1])).for_each(|f| n.add(&f).unwrap());
            let mut pits = Pits::default();
            n.sort(&slab([0.0, 0.0], [20.0, 20.0]), &mut pits).unwrap();
            n.sort(&[[[0.0, 19.5, 0.5], [20.0, 19.5, 0.5], [20.0, 19.5, 0.5 + high]], [[0.0, 19.5, 0.5], [20.0, 19.5, 0.5 + high], [0.0, 19.5, 0.5 + high]]], &mut pits).unwrap();
            n.fill(&pits);
            n.has([10.5, 19.5, 0.5])
        };
        let (left, right, back) = ([[-1.0, 0.0], [0.0, 20.0]], [[20.0, 0.0], [21.0, 20.0]], [[0.0, -1.0], [20.0, 0.0]]);
        assert!([0.0, 30.0].into_iter().all(|high| stays(high, &[left, right, back])));
        // half of its edge or less is not enough
        assert!([0.0, 30.0].into_iter().all(|high| !stays(high, &[left]) && !stays(high, &[back])));
    }

    #[test]
    fn a_yard_that_is_not_flat_is_no_pit() {
        let c = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
        // down to a hollow in its middle, with a cellar under that
        let stays = |deep: f32| {
            let mut n = Near::new(vec![([-1e6; 3], [1e6; 3])]);
            for i in 0..4 {
                let ([ax, ay], [bx, by]) = (c[i], c[(i + 1) % 4]);
                n.add(&[[ax, ay, 0.5], [bx, by, 0.5], [bx, by, 1.5]]).unwrap();
            }
            let mut pits = Pits::default();
            let hollow: Vec<Face> = (0..4).map(|i| [[c[i][0], c[i][1], 0.5], [c[(i + 1) % 4][0], c[(i + 1) % 4][1], 0.5], [10.0, 10.0, 0.5 - deep]]).collect();
            n.sort(&hollow, &mut pits).unwrap();
            n.sort(&[[[0.0, 0.0, -9.5], [20.0, 0.0, -9.5], [10.0, 20.0, -9.5]]], &mut pits).unwrap();
            n.fill(&pits);
            assert!(!n.has([10.5, 10.5, -9.5]));
            n.has([10.5, 10.5, 0.8 - deep])
        };
        assert!(stays(0.0) && stays(3.0));
    }

    #[test]
    fn a_large_triangle_keeps_only_what_is_near() {
        let f = [[-300.0, -300.0, 10.0], [500.0, -300.0, 10.0], [-300.0, 500.0, 10.0]];
        let (l, whole) = cut(f);
        assert!(!whole);
        // the floor and 1 m around it at least, and no more than 2 m and a part of the smallest size
        assert!((36.0..100.0).contains(&sum(&l)), "{}", sum(&l));
        assert!(l.iter().flatten().all(|p| p[0] > -5.0 && p[0] < 9.0 && p[1] > -5.0 && p[1] < 9.0));
        assert!(l.iter().all(|f| area(f).1 > 0.99), "all of it still faces up");
        let mut g = Ground::default();
        l.iter().for_each(|f| g.add(f).unwrap());
        assert_eq!(floor(10.0).map(|f| under(&mut g, &f).unwrap()), [[8.0, 0.0, 0.0]; 2]);
    }

    #[test]
    fn numbers_that_are_none_do_not_hang_it() {
        for v in [f32::NAN, f32::INFINITY, 1e30] {
            cut([[0.0, 0.0, 10.0], [v, 0.0, 10.0], [0.0, 4.0, 10.0]]);
            assert!(near().add(&[[0.0, 0.0, 0.0], [1e7, 0.0, 0.0], [0.0, 1e7, 0.0]]).is_err());
        }
    }

    #[test]
    fn a_box_is_near_when_part_of_it_is() {
        let n = near();
        assert!(n.touches(&([3.0, 3.0, 0.0], [90.0, 90.0, 9.5])));
        assert!(!n.touches(&([3.0, 3.0, 0.0], [90.0, 90.0, 7.0])) && !n.touches(&([8.0, 0.0, 9.0], [9.0, 1.0, 10.0])));
        assert!(!Near::new(Vec::new()).touches(&([0.0; 3], [1.0; 3])));
    }

    #[test]
    fn a_floor_needs_something_right_under_it() {
        let bare = |z: f32| {
            let mut g = Ground::default();
            floor(z).iter().for_each(|f| g.add(f).unwrap());
            let [a, b] = floor(10.0).map(|f| under(&mut g, &f).unwrap());
            [0, 1, 2].map(|k| a[k] + b[k])
        };
        for z in [10.0, 10.2, 9.8] {
            assert_eq!(bare(z), [16.0, 0.0, 0.0], "at {z}");
        }
        for z in [9.4, 9.1] {
            assert_eq!(bare(z), [16.0, 0.0, 16.0], "at {z}");
        }
        for z in [10.6, 8.5, 0.0] {
            assert_eq!(bare(z), [16.0; 3], "at {z}");
        }
        // a ceiling and a wall are no floors
        let [f, _] = floor(10.0);
        assert_eq!(under(&mut Ground::default(), &[f[0], f[2], f[1]]).unwrap(), [0.0; 3]);
        assert_eq!(under(&mut Ground::default(), &[[0.0; 3], [4.0, 0.0, 0.0], [4.0, 0.0, 4.0]]).unwrap(), [0.0; 3]);
    }

    #[test]
    fn a_long_thin_floor_takes_little_work() {
        // 400 m long and 10 cm wide
        let f = [[0.1, 0.1, 5.0], [400.1, 0.1, 5.0], [400.1, 0.2, 5.0]];
        let mut g = Ground::default();
        g.add(&f).unwrap();
        assert!(g.budget.used < 40_000, "{}", g.budget.used);
        let [all, bare, _] = under(&mut g, &f).unwrap();
        assert!((all - 20.0).abs() < 0.01 && bare == 0.0, "{all} {bare}");
        // the half of it that has nothing under it
        let mut g = Ground::default();
        g.add(&[[200.1, 0.0, 5.0], [400.1, 0.0, 5.0], [400.1, 0.4, 5.0]]).unwrap();
        g.add(&[[200.1, 0.0, 5.0], [400.1, 0.4, 5.0], [200.1, 0.4, 5.0]]).unwrap();
        let [_, bare, _] = under(&mut g, &f).unwrap();
        assert!((bare - 5.0).abs() < 0.1, "{bare}");
    }

    #[test]
    fn what_is_away_from_the_ground_takes_no_room() {
        let mut n = Near::new(vec![([0.0; 3], [10.0, 10.0, 1.0])]);
        n.add(&[[-3000.0, -3000.0, 0.5], [5000.0, -3000.0, 0.5], [-3000.0, 5000.0, 0.5]]).unwrap();
        assert!((10..3_000).contains(&n.cells.blocks()), "{}", n.cells.blocks());
        assert!((0..100).all(|i| n.has([i as f32 / 10.0, 5.0, 0.5])));
        n.add(&[[0.0, 0.0, 90.0], [9.0, 0.0, 90.0], [0.0, 9.0, 90.0]]).unwrap();
        assert!(!n.has([1.0, 1.0, 90.0]));
    }

    #[test]
    fn cells_are_a_set() {
        let (mut c, mut all) = (Cells::default(), std::collections::HashSet::new());
        // spread over both sides of zero, some of them twice
        for i in 0..4_000_i32 {
            let p = [i * 7 % 23 - 11, i * 5 % 19 - 9, i * 3 % 13 - 6];
            assert_eq!(c.insert(p), all.insert(p));
        }
        let mut l: Vec<_> = c.iter().collect();
        l.sort_unstable();
        let mut want: Vec<_> = all.iter().copied().collect();
        want.sort_unstable();
        assert_eq!(l, want);
        for x in -13..14 {
            for y in -11..12 {
                assert!((-8..9).all(|z| c.contains(&[x, y, z]) == all.contains(&[x, y, z])));
                let first = (-5..=4).rev().find(|z| all.contains(&[x, y, *z]));
                assert_eq!(c.highest([x, y, 4], -5), first, "{x} {y}");
            }
        }
        let mut one = Cells::default();
        one.insert([-5, 6, 7]);
        for (low, high, is) in [([-5, 6, 7], [-5, 6, 7], true), ([-900; 3], [900; 3], true), ([-4, 6, 7], [90, 90, 90], false), ([-9, 7, 0], [0, 9, 9], false), ([0; 3], [-1; 3], false)] {
            assert_eq!(one.any(low, high), is, "{low:?} {high:?}");
        }
        for end in [[i32::MAX; 3], [i32::MIN; 3]] {
            one.insert(end);
            assert!(one.contains(&end) && one.any(end, end));
        }
    }

    #[test]
    fn only_what_is_over_or_under_the_box_is_added() {
        let mut n = Near::new(vec![([-1e6; 3], [1e6; 3])]);
        // 40 m of glass, and the mod shows something in the first 10 m
        n.add_in(&[[0.0, 0.0, 9.0], [40.0, 0.0, 9.0], [0.0, 40.0, 9.0]], &([0.0; 3], [10.0, 10.0, 3.0])).unwrap();
        assert!(n.has([5.0, 5.0, 9.0]) && !n.has([13.0, 5.0, 9.0]) && !n.has([5.0, 13.0, 9.0]));
    }

    #[test]
    fn a_large_map_fits() {
        // a floor and its ground, a 250th of 20 square kilometres
        let f = |z: f32| [[0.0, 0.0, z], [400.0, 0.0, z], [0.0, 400.0, z]];
        let (mut n, mut g) = (Near::new(vec![([0.0; 3], [400.0, 400.0, 1.0])]), Ground::default());
        n.add(&f(0.5)).unwrap();
        g.add(&f(0.0)).unwrap();
        let [all, bare, _] = under(&mut g, &f(0.1)).unwrap();
        assert!((all - 80_000.0).abs() < 1.0 && bare == 0.0, "{all} {bare}");
        assert!(n.budget.used * 250 < MOST_NEAR && g.budget.used * 250 < MOST_FLOOR, "{} {}", n.budget.used, g.budget.used);
        assert!(n.close.blocks() * 250 < MOST_BLOCKS && g.cells.blocks() * 250 < MOST_BLOCKS, "{} {}", n.close.blocks(), g.cells.blocks());
    }

    #[test]
    fn you_can_stand_on_any_shape() {
        let of = |kind: u8, positions: &[[f32; 3]], radius: f32| {
            let mut at = [0; 4];
            (0..positions.len()).for_each(|i| at[i] = i as u32);
            tops(&[Mesh { positions: positions.to_vec(), triangles: Vec::new(), prims: vec![Prim { kind, at, radius, material: 0 }] }])
        };
        let holds = |l: &[Face], p: [f32; 3]| {
            let mut g = Ground::default();
            l.iter().for_each(|f| g.add(f).unwrap());
            g.holds(p)[0]
        };
        // a box from 0 to 4, 4 and 2: its top and its bottom, no sides
        let b = of(3, &[[0.0, 0.0, 0.0], [4.0, 4.0, 0.0], [4.0, 0.0, 2.0], [0.0, 4.0, 2.0]], 0.0);
        assert_eq!((b.len(), sum(&b)), (4, 32.0));
        assert!([[0.3, 0.3, 2.0], [3.7, 0.3, 2.0], [3.7, 3.7, 2.0], [0.3, 3.7, 2.0]].iter().all(|p| holds(&b, *p)));
        assert!(!holds(&b, [5.0, 1.0, 2.0]));
        assert!(holds(&of(1, &[[1.1, 1.1, 1.0]], 0.5), [1.1, 1.1, 1.5]));
        assert!(holds(&of(2, &[[0.1, 0.1, 1.0], [6.0, 0.1, 1.0]], 0.5), [3.1, 0.1, 1.5]));
        // a pillar 2 m thick
        let c = of(4, &[[0.1, 0.1, 0.0], [0.1, 0.1, 5.0]], 1.0);
        assert!(holds(&c, [0.6, 0.6, 5.0]) && !holds(&c, [0.6, 0.6, 3.0]));
    }

    #[test]
    fn a_wall_holds_nothing() {
        let wall = Mesh { positions: vec![[0.0; 3], [4.0, 0.0, 0.0], [4.0, 0.0, 4.0]], triangles: Vec::new(), prims: vec![Prim { kind: 0, at: [0, 1, 2, 2], radius: 0.0, material: 0 }] };
        assert!(tops(&[wall]).is_empty());
    }
}
