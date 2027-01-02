//! Takes places out of a job of a converted car until few are left, for the far file. `thin.rs` keeps every piece of the
//! surface and of the picture apart, so a car of many small pieces stays large there. Here the corners at a place are one,
//! so a normal or a coordinate can move a little. It isn't meant for the files up close.

use crate::carbody::{cross, dot, long, sub, turned, unit, Side, Soup};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};

/// How close two corners are to be one place when a part is thinned, in metres.
const ONE_PLACE: f64 = 0.002;

/// The size of the triangle's face times two, in the direction it looks to.
fn face(p: [[f64; 3]; 3]) -> [f64; 3] {
    cross(sub(p[1], p[0]), sub(p[2], p[0]))
}

/// The squared distance to a plane, times `weight`, as the ten numbers that can be added up.
fn plane(n: [f64; 3], on: [f64; 3], weight: f64) -> [f64; 10] {
    let [a, b, c] = n;
    let d = -dot(n, on);
    [a * a, a * b, a * c, a * d, b * b, b * c, b * d, c * c, c * d, d * d].map(|v| v * weight)
}

/// The sum of such distances at a place.
fn off(q: &[f64; 10], [x, y, z]: [f64; 3]) -> f64 {
    let v = q[0] * x * x + q[4] * y * y + q[7] * z * z + 2.0 * (q[1] * x * y + q[2] * x * z + q[5] * y * z + q[3] * x + q[6] * y + q[8] * z) + q[9];
    v.max(0.0)
}

/// Takes places out of a part, first those that change its shape the least. A place goes to the other end of an edge and
/// takes its triangles along, so no gaps open. It never goes to another bone.
pub(crate) struct Thinner<'a> {
    soup: &'a Soup,
    /// The place of every corner: the number of the first corner there.
    place: Vec<u32>,
    /// The places of the soup's triangles, None for one that is gone.
    triangles: Vec<Option<[u32; 3]>>,
    /// The triangles at each place.
    around: Vec<Vec<u32>>,
    /// How far a place is from the planes that met there and at the places that came to it.
    planes: Vec<[f64; 10]>,
    /// How often a place has changed.
    changes: Vec<u32>,
    /// The places that still have triangles.
    left: usize,
}

impl<'a> Thinner<'a> {
    pub(crate) fn new(soup: &'a Soup) -> Self {
        let mut first = HashMap::new();
        let place: Vec<u32> = (0..soup.positions.len()).map(|v| {
            let at = soup.positions[v].map(|c| (c / ONE_PLACE).round() as i64);
            *first.entry((at, soup.bones[v])).or_insert(v as u32)
        }).collect();
        let n = place.len();
        let mut t = Thinner { soup, place, triangles: Vec::new(), around: vec![Vec::new(); n], planes: vec![[0.0; 10]; n], changes: vec![0; n], left: 0 };
        // the third corners of the triangles at each edge, with one of the triangles
        let mut edges = BTreeMap::<(u32, u32), (u32, bool, [f64; 3])>::new();
        for (i, c) in soup.triangles.iter().enumerate() {
            let c = c.map(|v| t.place[v as usize]);
            let whole = c[0] != c[1] && c[1] != c[2] && c[2] != c[0];
            t.triangles.push(whole.then_some(c));
            if !whole {
                continue;
            }
            let n = face(t.at(c));
            for k in 0..3 {
                t.around[c[k] as usize].push(i as u32);
                if let Some(u) = unit(n) {
                    t.add(c[k], plane(u, t.at(c)[0], long(n) / 2.0));
                }
                let (a, b, third) = (c[k], c[(k + 1) % 3], c[(k + 2) % 3]);
                edges.entry((a.min(b), a.max(b))).and_modify(|e| e.1 &= e.0 == third).or_insert((third, true, n));
            }
        }
        // an open edge has a triangle on one side only, or that one and its back: a plane across it keeps it in place
        for ((a, b), (_, _, n)) in edges.into_iter().filter(|e| e.1 .1) {
            let (from, to) = (soup.positions[a as usize], soup.positions[b as usize]);
            let along = sub(to, from);
            if let Some(u) = unit(cross(along, n)) {
                let wall = plane(u, from, 0.1 * dot(along, along));
                t.add(a, wall);
                t.add(b, wall);
            }
        }
        t.left = t.around.iter().filter(|a| !a.is_empty()).count();
        t
    }

    fn at(&self, c: [u32; 3]) -> [[f64; 3]; 3] {
        c.map(|v| self.soup.positions[v as usize])
    }

    fn add(&mut self, place: u32, planes: [f64; 10]) {
        self.planes[place as usize].iter_mut().zip(planes).for_each(|(a, b)| *a += b);
    }

    /// The better way to make one place of two: what it costs, the place that goes and the one that stays. The number is the
    /// bits of a float that is never below 0, so that it can be sorted.
    fn cost(&self, a: u32, b: u32) -> Option<(u64, u32, u32)> {
        let (i, j) = (a as usize, b as usize);
        if self.soup.bones[i] != self.soup.bones[j] {
            return None;
        }
        let (p, q) = (self.soup.positions[i], self.soup.positions[j]);
        let sum: [f64; 10] = std::array::from_fn(|k| self.planes[i][k] + self.planes[j][k]);
        let (to_a, to_b) = (off(&sum, p), off(&sum, q));
        // of edges that cost nothing the shortest goes first
        let far = 1e-9 * dot(sub(p, q), sub(p, q));
        Some(if to_b <= to_a { ((to_b + far).to_bits(), a, b) } else { ((to_a + far).to_bits(), b, a) })
    }

    /// Whether a triangle would turn over, or nearly, when `from` goes to `to`.
    fn turns(&self, from: u32, to: u32) -> bool {
        self.around[from as usize].iter().filter_map(|&i| self.triangles[i as usize]).filter(|c| !c.contains(&to)).any(|c| {
            let (old, new) = (face(self.at(c)), face(self.at(c.map(|v| if v == from { to } else { v }))));
            long(old) > 0.0 && dot(old, new) <= 0.2 * long(old) * long(new)
        })
    }

    /// Moves a place to another one.
    fn go(&mut self, from: u32, to: u32) {
        for i in std::mem::take(&mut self.around[from as usize]) {
            let Some(c) = self.triangles[i as usize] else { continue };
            if c.contains(&to) {
                self.triangles[i as usize] = None;
                for v in c.into_iter().filter(|&v| v != from) {
                    let around = &mut self.around[v as usize];
                    around.retain(|&t| t != i);
                    self.left -= (v != to && around.is_empty()) as usize;
                }
            } else {
                self.triangles[i as usize] = Some(c.map(|v| if v == from { to } else { v }));
                self.around[to as usize].push(i);
            }
        }
        // the place left may still have got triangles after its last one went
        self.left -= 1 + self.around[to as usize].is_empty() as usize;
        self.add(to, self.planes[from as usize]);
        self.changes[from as usize] += 1;
        self.changes[to as usize] += 1;
    }

    /// The places next to one.
    fn next_to(&self, place: u32) -> BTreeSet<u32> {
        self.around[place as usize].iter().filter_map(|&i| self.triangles[i as usize]).flatten().filter(|&v| v != place).collect()
    }

    /// Goes on until there are at most `room` places, or until no two can become one.
    pub(crate) fn thin(&mut self, room: usize) {
        // triangles only turn over when it can't be done without
        for careful in [true, false] {
            loop {
                let before = self.left;
                let entry = |t: &Self, a: u32, b: u32| t.cost(a, b).map(|(cost, from, to)| Reverse((cost, from, to, t.changes[from as usize], t.changes[to as usize])));
                let edges: BTreeSet<(u32, u32)> = self.triangles.iter().flatten().flat_map(|c| [(c[0], c[1]), (c[1], c[2]), (c[2], c[0])]).map(|(a, b)| (a.min(b), a.max(b))).collect();
                let mut heap: BinaryHeap<_> = edges.into_iter().filter_map(|(a, b)| entry(self, a, b)).collect();
                while self.left > room {
                    let Some(Reverse((_, from, to, a, b))) = heap.pop() else { break };
                    let old = self.changes[from as usize] != a || self.changes[to as usize] != b;
                    if old || [from, to].iter().any(|&v| self.around[v as usize].is_empty()) || careful && self.turns(from, to) {
                        continue;
                    }
                    self.go(from, to);
                    heap.extend(self.next_to(to).into_iter().filter_map(|v| entry(self, to, v)));
                }
                if self.left <= room {
                    return;
                }
                // an edge that would have turned a triangle over may be fine now
                if self.left + before / 100 >= before {
                    break;
                }
            }
        }
    }

    /// The part as it is now. Each side of a place keeps its own normal, and so do the two sides of a thin part.
    pub(crate) fn soup(&self) -> Soup {
        let side = |n: [f64; 3]| -> Side {
            let axis = (0..3).fold(0, |m, i| if n[i].abs() > n[m].abs() { i } else { m });
            (axis, n[axis] > 0.0)
        };
        let add = |a: &mut [f64; 3], b: [f64; 3]| (0..3).for_each(|i| a[i] += b[i]);
        // what the corners of a place had from the start, by side
        let mut own = HashMap::<(u32, Side), [f64; 3]>::new();
        for (&place, &n) in self.place.iter().zip(&self.soup.normals) {
            add(own.entry((place, side(n))).or_default(), n);
        }
        let mut out = Soup { names: self.soup.names.clone(), ..Soup::default() };
        let (mut known, mut there) = (HashMap::<(u32, Side), u32>::new(), BTreeSet::new());
        for (t, c) in self.soup.triangles.iter().zip(&self.triangles) {
            let Some(c) = *c else { continue };
            if long(face(self.at(c))) <= 0.0 || !there.insert(turned(c)) {
                continue;
            }
            out.triangles.push(std::array::from_fn(|k| {
                let (n, place) = (self.soup.normals[t[k] as usize], c[k] as usize);
                let key = (c[k], side(n));
                let at = *known.entry(key).or_insert_with(|| {
                    out.positions.push(self.soup.positions[place]);
                    out.normals.push(own.get(&key).copied().unwrap_or_default());
                    out.uvs.push(self.soup.uvs[place]);
                    out.bones.push(self.soup.bones[place]);
                    out.positions.len() as u32 - 1
                });
                if !own.contains_key(&key) {
                    add(&mut out.normals[at as usize], n);
                }
                at
            }));
        }
        // all in a sum have the same main axis and sign, so it is never 0
        out.normals.iter_mut().for_each(|n| *n = unit(*n).unwrap_or([0.0, 0.0, 1.0]));
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A flat square of `n` by `n` places, `step` metres apart, on one bone.
    pub(crate) fn sheet(n: u32, step: f64) -> Soup {
        let at = |x: u32, y: u32| y * n + x;
        let places: Vec<[f64; 3]> = (0..n * n).map(|i| [f64::from(i % n) * step, f64::from(i / n) * step, 0.0]).collect();
        let triangles = (0..(n - 1) * (n - 1)).map(|i| (i % (n - 1), i / (n - 1))).flat_map(|(x, y)| [[at(x, y), at(x + 1, y), at(x + 1, y + 1)], [at(x, y), at(x + 1, y + 1), at(x, y + 1)]]).collect();
        let n = places.len();
        Soup { uvs: places.iter().map(|p| [p[0], p[1]]).collect(), positions: places, normals: vec![[0.0, 0.0, 1.0]; n], bones: vec![0; n], names: vec!["bodyshell".to_string()], triangles }
    }

    pub(crate) fn area(s: &Soup) -> f64 {
        s.triangles.iter().map(|t| t.map(|v| s.positions[v as usize])).map(|p| 0.5 * long(cross(sub(p[1], p[0]), sub(p[2], p[0])))).sum()
    }

    fn thinned(s: &Soup, places: usize) -> Soup {
        let mut t = Thinner::new(s);
        t.thin(places);
        assert!(t.left <= places && t.left == t.around.iter().filter(|a| !a.is_empty()).count());
        t.soup()
    }

    /// How many triangles each edge has.
    fn edges(s: &Soup) -> BTreeMap<(u32, u32), usize> {
        let mut edges = BTreeMap::new();
        for e in s.triangles.iter().flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]) {
            *edges.entry((e.0.min(e.1), e.0.max(e.1))).or_default() += 1;
        }
        edges
    }

    #[test]
    fn a_thinned_part_has_no_gaps() {
        let s = sheet(41, 0.01);
        let t = thinned(&s, 121);
        assert!(t.positions.len() <= 121 && t.triangles.len() > 100, "{} {}", t.positions.len(), t.triangles.len());
        // the sheet is as large as before, and only edges at its border are on one triangle
        assert!((area(&t) - 0.16).abs() < 1e-9, "{}", area(&t));
        let border = |v: u32| t.positions[v as usize][..2].iter().any(|c| !(0.001..=0.399).contains(c));
        for (e, n) in edges(&t) {
            assert!(n == 2 || n == 1 && border(e.0) && border(e.1), "{e:?} {n}");
        }
        assert!(t.triangles.iter().all(|c| face(c.map(|v| t.positions[v as usize]))[2] > 0.0));
        // the places are ones the part had, with their own coordinates
        assert!(t.positions.iter().zip(&t.uvs).all(|(p, uv)| s.positions.contains(p) && uv[..] == p[..2]));
    }

    #[test]
    fn a_thinned_part_keeps_its_shape() {
        // half a pipe, 0.5 m wide and 1 m long: a tenth of its places are still on it, and the middles of the triangles near it
        let mut s = sheet(61, 1.0 / 60.0);
        for i in 0..s.positions.len() {
            let [x, y, _] = s.positions[i];
            let (sin, cos) = (x * std::f64::consts::PI).sin_cos();
            s.positions[i] = [-0.25 * cos, y, 0.25 * sin];
            s.normals[i] = [-cos, 0.0, sin];
        }
        let t = thinned(&s, 372);
        assert!((area(&t) / area(&s) - 1.0).abs() < 0.02, "{} {}", area(&t), area(&s));
        for c in &t.triangles {
            let p = c.map(|v| t.positions[v as usize]);
            let middle: [f64; 3] = std::array::from_fn(|i| p.iter().map(|p| p[i]).sum::<f64>() / 3.0);
            assert!((middle[0].hypot(middle[2]) - 0.25).abs() < 0.015, "{middle:?}");
            assert!(dot(face(p), [middle[0], 0.0, middle[2]]) > 0.0);
        }
        // both ends and both sides are where they were
        for (i, end) in [(0, -0.25), (0, 0.25), (1, 0.0), (1, 1.0)] {
            assert!(t.positions.iter().filter(|p| (p[i] - end).abs() < 1e-9).count() >= 2);
        }
    }

    #[test]
    fn a_thinned_part_keeps_bones_and_sides_apart() {
        // the right half is on a door, and the sheet has a back
        let mut s = sheet(41, 0.01);
        s.names.push("door_dside_f".to_string());
        (0..s.bones.len()).filter(|i| i % 41 >= 20).for_each(|i| s.bones[i] = 1);
        let n = s.positions.len() as u32;
        for i in 0..n as usize {
            s.positions.push(s.positions[i]);
            s.normals.push([0.0, 0.0, -1.0]);
            s.uvs.push(s.uvs[i]);
            s.bones.push(s.bones[i]);
        }
        let back: Vec<[u32; 3]> = s.triangles.iter().map(|t| [t[0] + n, t[2] + n, t[1] + n]).collect();
        s.triangles.extend(back);
        let t = thinned(&s, 121);
        for (p, &b) in t.positions.iter().zip(&t.bones) {
            assert_eq!(b == 1, p[0] > 0.195, "{p:?}");
        }
        let up = t.triangles.iter().filter(|c| c.iter().all(|&v| t.normals[v as usize] == [0.0, 0.0, 1.0])).count();
        let down = t.triangles.iter().filter(|c| c.iter().all(|&v| t.normals[v as usize] == [0.0, 0.0, -1.0])).count();
        assert!(up > 100 && up == down && up + down == t.triangles.len(), "{up} {down} {}", t.triangles.len());
        // the border stays where it is, also with a back
        assert!((area(&t) - 0.32).abs() < 1e-9, "{}", area(&t));
    }
}
