//! Takes triangles out of a body that has more of them than a geometry can hold. A step moves one place of the mesh onto a
//! place next to it, and the steps that change the shape, the picture on it and what the bones do with it the least come
//! first. No vertex is made up: the ones that are left keep their normals, texture coordinates and bones.

use crate::carbody::{cross, dot, long, sub, unit};
use crate::pedwrite::Mesh;
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// The most triangles around a place, so no place becomes the middle of a fan.
const AROUND: usize = 32;
/// How much more a rim counts than the inside, so holes and hems keep their shape.
const RIM: f64 = 10.0;
/// What moving the picture by a length counts, next to moving the surface by it.
const SLIDE: f64 = 0.1;
/// What a vertex that goes with other bones counts.
const BONES: f64 = 0.05;
/// What the length of a step counts, so flat places get even triangles.
const STEP: f64 = 0.001;

/// The sum of the squared distances to planes, each with a weight.
#[derive(Clone, Copy, Default)]
struct Planes([f64; 10]);

impl Planes {
    fn add(&mut self, n: [f64; 3], at: [f64; 3], weight: f64) {
        let d = -dot(n, at);
        let all = [n[0] * n[0], n[0] * n[1], n[0] * n[2], n[1] * n[1], n[1] * n[2], n[2] * n[2], n[0] * d, n[1] * d, n[2] * d, d * d];
        self.0.iter_mut().zip(all).for_each(|(s, a)| *s += weight * a);
    }

    fn join(&mut self, other: Planes) {
        self.0.iter_mut().zip(other.0).for_each(|(s, a)| *s += a);
    }

    fn at(&self, [x, y, z]: [f64; 3]) -> f64 {
        let q = &self.0;
        let square = q[0] * x * x + q[3] * y * y + q[5] * z * z + 2.0 * (q[1] * x * y + q[2] * x * z + q[4] * y * z);
        (square + 2.0 * (q[6] * x + q[7] * y + q[8] * z) + q[9]).max(0.0)
    }
}

/// The vertices of a place with the ones they become in another, and the places the two have between them, sorted.
type Moved = (Vec<(u32, u32)>, Vec<u32>);

/// The mesh while it is worked on. A place is a position, and all vertices there belong to it.
struct Work<'a> {
    mesh: &'a Mesh,
    /// The place of each vertex.
    place: Vec<u32>,
    at: Vec<[f64; 3]>,
    /// Emptied when they are taken out.
    triangles: Vec<Option<[u32; 3]>>,
    /// The triangles at each place.
    around: Vec<Vec<u32>>,
    planes: Vec<Planes>,
    areas: Vec<f64>,
    /// How many triangles name each vertex.
    uses: Vec<u32>,
    count: usize,
    vertices: usize,
}

impl<'a> Work<'a> {
    fn new(mesh: &'a Mesh) -> Self {
        let (first, place, at) = same(mesh);
        let mut triangles: Vec<Option<[u32; 3]>> = Vec::new();
        for t in &mesh.shape.triangles {
            let t = t.map(|v| first[v as usize]);
            let [a, b, c] = t.map(|v| place[v as usize]);
            // one with two corners in a place draws nothing
            if a != b && b != c && c != a {
                triangles.push(Some(t));
            }
        }
        let (mut around, mut uses) = (vec![Vec::new(); at.len()], vec![0; place.len()]);
        for (i, t) in triangles.iter().enumerate() {
            for v in t.iter().flatten() {
                around[place[*v as usize] as usize].push(i as u32);
                uses[*v as usize] += 1;
            }
        }
        let (count, vertices) = (triangles.len(), uses.iter().filter(|u| **u > 0).count());
        let mut w = Work { mesh, planes: vec![Planes::default(); at.len()], areas: vec![0.0; at.len()], place, at, triangles, around, uses, count, vertices };
        w.measure();
        w
    }

    /// The planes and the area of each place.
    fn measure(&mut self) {
        let mut edges: HashMap<(u32, u32), Vec<[f64; 3]>> = HashMap::new();
        let mut sides = Vec::new();
        for t in self.triangles.iter().flatten() {
            let c = t.map(|v| self.place[v as usize]);
            let p = c.map(|c| self.at[c as usize]);
            let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
            let Some(up) = unit(n) else { continue };
            let area = long(n) / 2.0;
            for k in c {
                self.planes[k as usize].add(up, p[0], area);
                self.areas[k as usize] += area / 3.0;
            }
            for i in 0..3 {
                let (a, b) = (i, (i + 1) % 3);
                // the way from the edge into the triangle
                let along = sub(p[b], p[a]);
                if let Some(inward) = unit(cross(up, along)) {
                    edges.entry((c[a].min(c[b]), c[a].max(c[b]))).or_default().push(inward);
                    sides.push((c[a], c[b], inward, dot(along, along)));
                }
            }
        }
        for (a, b, inward, square) in sides {
            // a rim: the surface doesn't go on behind the edge. The two sides of a sheet are on the same side of it
            if edges[&(a.min(b), a.max(b))].iter().all(|o| dot(*o, inward) > 0.5) {
                for k in [a, b] {
                    self.planes[k as usize].add(inward, self.at[a as usize], RIM * square);
                }
            }
        }
    }

    /// The triangles at a place, with the corner that is there.
    fn at_place(&self, a: u32) -> impl Iterator<Item = (u32, [u32; 3], usize)> + '_ {
        self.around[a as usize].iter().filter_map(move |&t| {
            let c = self.triangles[t as usize]?;
            Some((t, c, c.iter().position(|v| self.place[*v as usize] == a)?))
        })
    }

    /// The places next to one, each once and sorted.
    fn neighbours(&self, a: u32) -> Vec<u32> {
        once(self.at_place(a).flat_map(|(_, c, i)| [c[(i + 1) % 3], c[(i + 2) % 3]]).map(|v| self.place[v as usize]).collect())
    }

    /// The vertex at `b` that takes the place of each vertex at `a`, when each has one that is on the same piece of the
    /// surface and of the picture, and the places the two have between them.
    fn onto(&self, a: u32, b: u32) -> Option<Moved> {
        let (mut to, mut between): (Vec<(u32, u32)>, _) = (Vec::new(), Vec::new());
        for (_, c, i) in self.at_place(a) {
            let Some(j) = c.iter().position(|v| self.place[*v as usize] == b) else { continue };
            between.push(self.place[c[3 - i - j] as usize]);
            match to.iter().find(|t| t.0 == c[i]) {
                Some(t) if t.1 != c[j] => return None,
                Some(_) => {}
                None => to.push((c[i], c[j])),
            }
        }
        self.at_place(a).all(|(_, c, i)| to.iter().any(|t| t.0 == c[i])).then(|| (to, once(between)))
    }

    /// What moving place `a`, which has the places `next` next to it, onto `b` costs, if it can be done for less than `most`.
    fn cost(&self, a: u32, next: &[u32], b: u32, most: f64) -> Option<f64> {
        let (from, p) = (self.at[a as usize], self.at[b as usize]);
        let (step, area) = (sub(p, from), self.areas[a as usize]);
        let square = dot(step, step);
        let mut cost = self.planes[a as usize].at(p) + STEP * square * area;
        if cost >= most {
            return None;
        }
        let (to, between) = self.onto(a, b)?;
        let other = to.iter().map(|t| unlike(&self.mesh.bones[t.0 as usize], &self.mesh.bones[t.1 as usize])).fold(0.0, f64::max);
        cost += BONES * other * other * square * area;
        let mut left = 0;
        for (_, c, i) in self.at_place(a) {
            let (q, r) = (c[(i + 1) % 3], c[(i + 2) % 3]);
            if [q, r].iter().any(|v| self.place[*v as usize] == b) {
                continue;
            }
            left += 1;
            let [pq, pr] = [q, r].map(|v| self.at[self.place[v as usize] as usize]);
            let (old, new) = (cross(sub(pq, from), sub(pr, from)), cross(sub(pq, p), sub(pr, p)));
            let (was, is) = (long(old), long(new));
            // no triangle without area, and none that turns over
            if is < 1e-14 || dot(old, new) < 0.2 * was * is {
                return None;
            }
            if was < 1e-14 {
                continue;
            }
            // where the triangle's picture would be at the new corner, and where it is
            let uv = |v: u32| self.mesh.shape.vertices[v as usize].uv[0].unwrap_or_default();
            let with = to.iter().find(|t| t.0 == c[i])?.1;
            let (u, e, f) = (uv(c[i]), uv(q), uv(r));
            let (e, f) = ([e[0] - u[0], e[1] - u[1]], [f[0] - u[0], f[1] - u[1]]);
            let (s, t) = (dot(cross(step, sub(pr, from)), old) / (was * was), dot(cross(sub(pq, from), step), old) / (was * was));
            let off = [0, 1].map(|k| uv(with)[k] - u[k] - s * e[k] - t * f[k]);
            let pictured = (e[0] * f[1] - e[1] * f[0]).abs();
            if pictured > 1e-14 {
                let slide = (off[0] * off[0] + off[1] * off[1]) * was / pictured;
                cost += SLIDE * slide.min(4.0 * square) * is / 2.0;
            }
        }
        // a piece keeps a triangle, and the two places have only the neighbours of their edge in common
        let fits = left > 0 && left + self.around[b as usize].len() <= AROUND;
        if cost.is_nan() || cost >= most || !fits {
            return None;
        }
        let near = self.neighbours(b);
        next.iter().filter(|p| near.binary_search(p).is_ok()).eq(&between).then_some(cost)
    }

    /// The best step from place `a`; of two as good, onto the lower number.
    fn best(&self, a: u32) -> Option<(f64, u32)> {
        let mut best: Option<(f64, u32)> = None;
        let next = self.neighbours(a);
        for &b in &next {
            if let Some(cost) = self.cost(a, &next, b, best.map_or(f64::INFINITY, |b| b.0)) {
                best = Some((cost, b));
            }
        }
        best
    }

    /// Moves `a` onto `b` and gives the places whose triangles changed.
    fn step(&mut self, a: u32, b: u32) -> Vec<u32> {
        let Some((to, mut changed)) = self.onto(a, b) else { return Vec::new() };
        for t in std::mem::take(&mut self.around[a as usize]) {
            let Some(c) = self.triangles[t as usize] else { continue };
            for v in c {
                self.uses[v as usize] -= 1;
                self.vertices -= (self.uses[v as usize] == 0) as usize;
            }
            if c.iter().any(|v| self.place[*v as usize] == b) {
                self.triangles[t as usize] = None;
                self.count -= 1;
                for v in c {
                    self.around[self.place[v as usize] as usize].retain(|o| *o != t);
                }
                continue;
            }
            let c = c.map(|v| to.iter().find(|t| t.0 == v).map_or(v, |t| t.1));
            for v in c {
                self.vertices += (self.uses[v as usize] == 0) as usize;
                self.uses[v as usize] += 1;
            }
            self.triangles[t as usize] = Some(c);
            self.around[b as usize].push(t);
        }
        let (planes, area) = (self.planes[a as usize], self.areas[a as usize]);
        self.planes[b as usize].join(planes);
        self.areas[b as usize] += area;
        changed.extend(self.neighbours(b));
        changed.push(b);
        once(changed)
    }

    /// What is left, with only the vertices it uses, in their old order.
    fn done(self) -> Mesh {
        let mut out = Mesh::default();
        let mut new = vec![0; self.uses.len()];
        for (i, _) in self.uses.iter().enumerate().filter(|u| *u.1 > 0) {
            new[i] = out.bones.len() as u32;
            out.shape.vertices.push(self.mesh.shape.vertices[i].clone());
            out.bones.push(self.mesh.bones[i].clone());
        }
        out.shape.triangles = self.triangles.into_iter().flatten().map(|t| t.map(|v| new[v as usize])).collect();
        out
    }
}

/// The list sorted, with each number once.
fn once(mut list: Vec<u32>) -> Vec<u32> {
    list.sort_unstable();
    list.dedup();
    list
}

/// How much of the weight of two vertices is on other bones, from 0 to 1.
fn unlike(a: &[(u32, f64)], b: &[(u32, f64)]) -> f64 {
    let sum = |l: &[(u32, f64)]| l.iter().map(|w| w.1).sum::<f64>().max(1e-12);
    let of = |l: &[(u32, f64)], bone: u32| l.iter().filter(|w| w.0 == bone).map(|w| w.1).sum::<f64>();
    let (all_a, all_b) = (sum(a), sum(b));
    let shared: f64 = a.iter().enumerate().filter(|(i, w)| a[..*i].iter().all(|o| o.0 != w.0)).map(|(_, w)| (of(a, w.0) / all_a).min(of(b, w.0) / all_b)).sum();
    (1.0 - shared).clamp(0.0, 1.0)
}

/// A number as something to compare. 0 and -0 are one.
fn bits(c: f64) -> u64 {
    (c + 0.0).to_bits()
}

/// For each vertex the first one that is the same in all it has, then the place of each vertex, and where the places are.
fn same(mesh: &Mesh) -> (Vec<u32>, Vec<u32>, Vec<[f64; 3]>) {
    let (mut vertices, mut places) = (HashMap::new(), HashMap::new());
    let (mut first, mut place, mut at) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (v, bones)) in mesh.shape.vertices.iter().zip(&mesh.bones).enumerate() {
        let mut key: Vec<u64> = v.position.iter().chain(&v.normal).chain(&v.tangent).map(|c| bits(*c)).collect();
        for uv in v.uv {
            key.extend(uv.map_or([1, 0, 0], |[a, b]| [0, bits(a), bits(b)]));
        }
        key.extend(bones.iter().flat_map(|b| [b.0 as u64, bits(b.1)]));
        first.push(*vertices.entry((key, v.bone.as_deref())).or_insert(i as u32));
        place.push(*places.entry(v.position.map(bits)).or_insert_with(|| {
            at.push(v.position);
            at.len() as u32 - 1
        }));
    }
    (first, place, at)
}

/// How many pieces the mesh is in that have no position in common. `thin` leaves at least a triangle of each, with its corners
/// at three positions.
pub fn pieces(mesh: &Mesh) -> usize {
    let mut ids = HashMap::new();
    let place: Vec<u32> = mesh.shape.vertices.iter().map(|v| {
        let next = ids.len() as u32;
        *ids.entry(v.position.map(bits)).or_insert(next)
    }).collect();
    let mut to: Vec<u32> = (0..ids.len() as u32).collect();
    let end = |to: &mut [u32], mut p: u32| {
        while to[p as usize] != p {
            to[p as usize] = to[to[p as usize] as usize];
            p = to[p as usize];
        }
        p
    };
    let mut count = 0;
    let mut drawn = vec![false; ids.len()];
    for t in &mesh.shape.triangles {
        let c = t.map(|v| place[v as usize]);
        if c[0] == c[1] || c[1] == c[2] || c[2] == c[0] {
            continue;
        }
        for p in c {
            count += !std::mem::replace(&mut drawn[p as usize], true) as usize;
        }
        for (a, b) in [(c[0], c[1]), (c[1], c[2])] {
            let (a, b) = (end(&mut to, a), end(&mut to, b));
            count -= (a != b) as usize;
            to[a as usize] = b;
        }
    }
    count
}

/// The mesh with at most so many triangles and vertices, or as few as it comes to. The same mesh always gives the same.
pub fn thin(mesh: &Mesh, triangles: usize, vertices: usize) -> Mesh {
    let mut w = Work::new(mesh);
    if w.count > triangles || w.vertices > vertices {
        // the steps, the cheapest first. A place whose triangles changed gets a new number, and its old steps are no good
        let mut turn = vec![0u32; w.at.len()];
        let step = |w: &Work, a: u32, turn: u32| w.best(a).map(|(cost, _)| Reverse((cost.to_bits(), a, turn)));
        // no two are the same, so the order they are put in says nothing
        let mut steps = BinaryHeap::from((0..w.at.len() as u32).into_par_iter().filter_map(|a| step(&w, a, 0)).collect::<Vec<_>>());
        while w.count > triangles || w.vertices > vertices {
            let Some(Reverse((cost, a, of))) = steps.pop() else { break };
            if turn[a as usize] != of {
                continue;
            }
            // the places around may have changed what can be done
            let Some((now, b)) = w.best(a) else { continue };
            if now.to_bits() > cost {
                steps.push(Reverse((now.to_bits(), a, of)));
                continue;
            }
            turn[a as usize] += 1;
            for c in w.step(a, b) {
                turn[c as usize] += 1;
                steps.extend(step(&w, c, turn[c as usize]));
            }
        }
    }
    w.done()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::carwrite;

    /// A sheet of `n` by `n` squares, 1 m wide and with waves of 2 cm. The right half has its picture somewhere else, so there is
    /// a seam in the middle, and the weights go from one bone to the other.
    pub(crate) fn sheet(n: usize) -> Mesh {
        let mut mesh = Mesh::default();
        for half in 0..2 {
            let first = mesh.bones.len() as u32;
            for (i, j) in (0..=n).flat_map(|j| (0..=n / 2).map(move |i| (i + half * (n / 2), j))) {
                let (x, y) = (i as f64 / n as f64, j as f64 / n as f64);
                let uv = [x * 0.4 + 0.2 * half as f64, y];
                mesh.shape.vertices.push(carwrite::Vertex { position: [x, y, wave(x, y)], normal: [0.0, 0.0, 1.0], tangent: [1.0, 0.0, 0.0, 1.0], uv: [Some(uv), None, None, None], colours: [None; 2], like: None, bone: None });
                mesh.bones.push(vec![(100, 1.0 - y), (200, y)]);
            }
            let row = (n / 2 + 1) as u32;
            for (i, j) in (0..n as u32).flat_map(|j| (0..row - 1).map(move |i| (i, j))) {
                let v = first + j * row + i;
                mesh.shape.triangles.extend([[v, v + 1, v + row], [v + 1, v + row + 1, v + row]]);
            }
        }
        mesh
    }

    fn wave(x: f64, y: f64) -> f64 {
        0.02 * (6.0 * x).sin() * (5.0 * y).cos()
    }

    #[test]
    fn a_body_with_fewer_triangles_keeps_its_shape_and_its_picture() {
        let mesh = sheet(80);
        assert_eq!(mesh.shape.triangles.len(), 12_800);
        let thinned = thin(&mesh, 3_000, usize::MAX);
        assert!((2_990..=3_000).contains(&thinned.shape.triangles.len()), "{}", thinned.shape.triangles.len());
        let v = &thinned.shape.vertices;
        let mut area = 0.0;
        for t in &thinned.shape.triangles {
            let p = t.map(|i| v[i as usize].position);
            let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
            assert!(n[2] > 0.0, "a triangle turned over");
            area += n[2] / 2.0;
            let [x, y, z] = [0, 1, 2].map(|k| p.iter().map(|p| p[k]).sum::<f64>() / 3.0);
            assert!((z - wave(x, y)).abs() < 0.001, "{} off at {x} {y}", z - wave(x, y));
            // the picture is where it was: no triangle has corners in both halves of it
            let half = t.map(|i| v[i as usize].uv[0].unwrap()[0] - v[i as usize].position[0] * 0.4 > 0.1);
            assert!(half[0] == half[1] && half[1] == half[2]);
        }
        // the rim and the seam have no holes
        assert!((area - 1.0).abs() < 1e-9, "{area}");
        // every vertex is one the mesh had, with its own bones
        for (v, b) in v.iter().zip(&thinned.bones) {
            let i = mesh.shape.vertices.iter().position(|o| o.position == v.position && o.uv == v.uv).unwrap();
            assert_eq!(&mesh.bones[i], b);
        }
        let again = thin(&mesh, 3_000, usize::MAX);
        assert_eq!(again.shape.triangles, thinned.shape.triangles);
        assert!(thin(&mesh, usize::MAX, 2_000).bones.len() <= 2_000);
    }

    /// However light it gets, a mesh keeps a triangle of each piece.
    #[test]
    fn a_mesh_never_gets_smaller_than_its_pieces() {
        let whole = sheet(6);
        // the two halves have the positions of the seam in common, so they are one piece
        assert_eq!((pieces(&whole), pieces(&Mesh::default())), (1, 0));
        let mut many = Mesh::default();
        for i in 0..7 {
            let first = many.bones.len() as u32;
            many.shape.vertices.extend(whole.shape.vertices.iter().cloned().map(|mut v| {
                v.position[0] += 2.0 * i as f64;
                v
            }));
            many.bones.extend(whole.bones.iter().cloned());
            many.shape.triangles.extend(whole.shape.triangles.iter().map(|t| t.map(|v| v + first)));
        }
        assert_eq!(pieces(&many), 7);
        let least = thin(&many, 0, 0);
        assert_eq!(pieces(&least), 7);
        assert!(least.bones.len() >= 3 * 7);
        // one that draws nothing is no piece, and doesn't join two
        many.shape.triangles.push([0, 0, whole.bones.len() as u32]);
        many.shape.vertices.push(carwrite::Vertex { position: [99.0; 3], ..whole.shape.vertices[0].clone() });
        many.bones.push(whole.bones[0].clone());
        let last = many.bones.len() as u32 - 1;
        many.shape.triangles.push([last; 3]);
        assert_eq!(pieces(&many), 7);
        many.shape.triangles.push([0, 1, whole.bones.len() as u32]);
        assert_eq!(pieces(&many), 6);
    }

    #[test]
    fn a_body_that_is_small_enough_only_loses_what_is_there_twice() {
        let mut mesh = sheet(4);
        assert_eq!(thin(&mesh, 100, 100).shape.triangles, mesh.shape.triangles);
        // each triangle with vertices of its own, and one that draws nothing
        let shape = &mesh.shape;
        let all: Vec<u32> = shape.triangles.iter().flatten().copied().chain([0, 0, 1]).collect();
        let split = Mesh {
            shape: carwrite::Mesh { vertices: all.iter().map(|&v| shape.vertices[v as usize].clone()).collect(), triangles: (0..all.len() as u32 / 3).map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect() },
            bones: all.iter().map(|&v| mesh.bones[v as usize].clone()).collect(),
        };
        let joined = thin(&split, 100, 100);
        assert_eq!((joined.bones.len(), joined.shape.triangles.len()), (mesh.bones.len(), mesh.shape.triangles.len()));
        // however few are asked for, both sides of a sheet are kept and something of it is left
        mesh.shape.triangles.extend(shape.triangles.clone().iter().map(|t| [t[0], t[2], t[1]]));
        let least = thin(&mesh, 0, 0);
        assert!(!least.shape.triangles.is_empty() && least.shape.triangles.len() < 32);
        assert!(thin(&Mesh::default(), 0, 0).bones.is_empty());
    }
}
