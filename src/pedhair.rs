//! Hair of a GTA V ped. Its shaders draw strips with a picture of strands, and leave out what is see-through in it. The
//! one picture of a GTA VI ped is solid, so here the strips themselves are cut along the edge of what can be seen.
//!
//! shortcut: a single strand is thinner than the pixels asked here, so the ends of hair come out as locks.

use crate::model::Geometry;
use crate::pedpicture::is_bad;
use crate::texture::Image;
use std::collections::HashMap;

/// The picture is asked in so many squares along its longer side, each the middle of its pixels.
const SQUARES: usize = 64;
/// How solid the hair is at the edge, from 0 to 1.
const EDGE: f64 = 0.5;
/// A triangle is asked at so many steps along each side.
const STEPS: usize = 8;
/// A triangle this small, in squares, is not divided further.
const SMALL: f64 = 1.5;
/// How often a triangle is divided into four at most.
const DEEP: u32 = 6;
/// How long a side can stay across the edge, in metres. The finest that keeps to `MOST` triangles is taken.
const LENGTHS: [f32; 7] = [0.08, 0.056, 0.04, 0.028, 0.02, 0.014, 0.01];
/// The most triangles a geometry gets, or twice what it had if that is more. Close to 3,000 is usual in GTA V.
const MOST: usize = 12_000;
/// A geometry with more triangles than this stays as it is. It is more than a whole body can have.
const MOST_BEFORE: usize = 65_535;
/// How many triangles are looked at for each one of the most.
const LOOKS: usize = 32;

/// How solid a picture is, in squares.
struct Solid {
    size: [usize; 2],
    at: Vec<f64>,
}

impl Solid {
    /// `None`: all of the picture is solid.
    fn new(image: &Image) -> Option<Solid> {
        if image.px.chunks_exact(4).all(|p| p[3] == 255) {
            return None;
        }
        let from = [image.width as usize, image.height as usize];
        let side = (from[0].max(from[1]) / SQUARES).max(1);
        let size = from.map(|n| n.div_ceil(side));
        let mut sums = vec![(0u64, 0u64); size[0] * size[1]];
        for (i, p) in image.px.chunks_exact(4).enumerate() {
            let s = &mut sums[i / from[0] / side * size[0] + i % from[0] / side];
            *s = (s.0 + p[3] as u64, s.1 + 255);
        }
        Some(Solid { size, at: sums.into_iter().map(|(a, all)| a as f64 / all.max(1) as f64).collect() })
    }

    /// Between the squares, with the picture repeated.
    fn look(&self, uv: [f64; 2]) -> f64 {
        let at: [f64; 2] = std::array::from_fn(|k| uv[k].rem_euclid(1.0) * self.size[k] as f64 - 0.5);
        let (low, part) = (at.map(f64::floor), at.map(|c| c - c.floor()));
        let one = |dx: i64, dy: i64| {
            let [x, y]: [usize; 2] = std::array::from_fn(|k| (low[k] as i64 + [dx, dy][k]).rem_euclid(self.size[k] as i64) as usize);
            self.at[y * self.size[0] + x]
        };
        (one(0, 0) * (1.0 - part[0]) + one(1, 0) * part[0]) * (1.0 - part[1]) + (one(0, 1) * (1.0 - part[0]) + one(1, 1) * part[0]) * part[1]
    }

    /// The least and the most solid place of a triangle.
    fn range(&self, uvs: [[f64; 2]; 3]) -> (f64, f64) {
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        for (a, b) in (0..=STEPS).flat_map(|a| (0..=STEPS - a).map(move |b| (a, b))) {
            let share = [a, b, STEPS - a - b].map(|s| s as f64 / STEPS as f64);
            let s = self.look(std::array::from_fn(|k| (0..3).map(|c| uvs[c][k] * share[c]).sum()));
            (low, high) = (low.min(s), high.max(s));
        }
        (low, high)
    }
}

/// The bones of a place `t` of the way from one vertex to another, the 8 with the most weight, 255 together.
fn bones(a: ([u16; 8], [u8; 8]), b: ([u16; 8], [u8; 8]), t: f64) -> ([u16; 8], [u8; 8]) {
    let mut all: Vec<(u16, f64)> = Vec::with_capacity(16);
    for ((joints, weights), share) in [(a, 1.0 - t), (b, t)] {
        for (j, w) in joints.into_iter().zip(weights).filter(|w| w.1 > 0) {
            let w = w as f64 * share;
            match all.iter_mut().find(|o| o.0 == j) {
                Some(o) => o.1 += w,
                None => all.push((j, w)),
            }
        }
    }
    all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    all.truncate(8);
    let sum: f64 = all.iter().map(|o| o.1).sum();
    let (mut joints, mut weights) = ([0; 8], [0; 8]);
    if sum > 0.0 {
        let mut left = 255;
        // from the least on, so that what rounding leaves goes to the most
        for (k, &(j, w)) in all.iter().enumerate().rev() {
            let w = if k == 0 { left } else { ((w / sum * 255.0).round() as i32).min(left) };
            (joints[k], weights[k], left) = (j, w as u8, left - w);
        }
    }
    (joints, weights)
}

/// Adds the vertex `t` of the way from `a` to `b`.
fn add(g: &mut Geometry, a: u32, b: u32, t: f64) -> u32 {
    let (i, j) = (a as usize, b as usize);
    let mix = |a: f32, b: f32| (a as f64 * (1.0 - t) + b as f64 * t) as f32;
    let p = std::array::from_fn(|k| mix(g.positions[i][k], g.positions[j][k]));
    g.positions.push(p);
    for uvs in g.uvs.iter_mut().chain(g.more_uvs.iter_mut().flatten()) {
        let uv = std::array::from_fn(|k| mix(uvs[i][k], uvs[j][k]));
        uvs.push(uv);
    }
    if !g.normals.is_empty() {
        let n: [f32; 3] = std::array::from_fn(|k| mix(g.normals[i][k], g.normals[j][k]));
        let long = n.iter().map(|c| c * c).sum::<f32>().sqrt();
        let n = if long > 1e-3 { n.map(|c| c / long) } else { g.normals[i] };
        g.normals.push(n);
    }
    if !g.joints.is_empty() {
        let (j, w) = bones((g.joints[i], g.weights[i]), (g.joints[j], g.weights[j]), t);
        g.joints.push(j);
        g.weights.push(w);
    }
    (g.positions.len() - 1) as u32
}

/// `g` with no side across the edge longer than `length`. `None`: that takes more than `most` triangles.
fn cut_at(g: &Geometry, solid: &Solid, length: f32, most: usize) -> Option<Geometry> {
    let mut out = Geometry { indices: Vec::new(), ..g.clone() };
    // the same place for both triangles of a side: the middle of it, and where the edge crosses it
    let (mut middles, mut crossings) = (HashMap::<(u32, u32), u32>::new(), HashMap::<(u32, u32), u32>::new());
    let mut left = most.saturating_mul(LOOKS);
    let mut todo: Vec<([u32; 3], u32)> = g.indices.chunks_exact(3).rev().map(|t| ([t[0], t[1], t[2]], 0)).collect();
    while let Some((t, deep)) = todo.pop() {
        left = left.checked_sub(1)?;
        let uvs = t.map(|v| out.uvs.as_ref().map_or([0.0; 2], |u| u[v as usize]));
        let (low, high) = if uvs.iter().any(is_bad) { (1.0, 1.0) } else { solid.range(uvs.map(|uv| uv.map(f64::from))) };
        if high < EDGE {
            continue;
        }
        let sides = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])];
        if low >= EDGE {
            out.indices.extend(t);
        } else {
            let far = |a: &[f32], b: &[f32], by: [f32; 3]| a.iter().zip(b).zip(by).map(|((a, b), by)| ((a - b) * by).powi(2)).sum::<f32>().sqrt();
            let long = sides.iter().any(|&(a, b)| far(&out.positions[a as usize], &out.positions[b as usize], [1.0; 3]) > length);
            let squares = [solid.size[0] as f32, solid.size[1] as f32, 0.0];
            let wide = (0..3).any(|k| far(&uvs[k], &uvs[(k + 1) % 3], squares) as f64 > SMALL);
            if deep < DEEP && long && wide {
                let [ab, bc, ca] = sides.map(|(a, b)| *middles.entry((a.min(b), a.max(b))).or_insert_with(|| add(&mut out, a.min(b), a.max(b), 0.5)));
                let [a, b, c] = t;
                todo.extend([[ab, bc, ca], [ca, bc, c], [ab, b, bc], [a, ab, ca]].map(|t| (t, deep + 1)));
                continue;
            }
            let at = uvs.map(|uv| solid.look(uv.map(f64::from)));
            let mut round: Vec<u32> = Vec::with_capacity(4);
            for (k, &(a, b)) in sides.iter().enumerate() {
                let (from, to) = (at[k], at[(k + 1) % 3]);
                if from >= EDGE {
                    round.push(a);
                }
                if (from >= EDGE) != (to >= EDGE) {
                    round.push(*crossings.entry((a.min(b), a.max(b))).or_insert_with(|| {
                        let (from, to) = if a < b { (from, to) } else { (to, from) };
                        add(&mut out, a.min(b), a.max(b), (EDGE - from) / (to - from))
                    }));
                }
            }
            (2..round.len()).for_each(|k| out.indices.extend([round[0], round[k - 1], round[k]]));
        }
        if out.indices.len() / 3 > most {
            return None;
        }
    }
    Some(used(&out))
}

/// `g` with only the vertices its triangles use.
fn used(g: &Geometry) -> Geometry {
    let (mut number, mut from) = (HashMap::<u32, u32>::new(), Vec::<usize>::new());
    let indices = g.indices.iter().map(|&v| {
        *number.entry(v).or_insert_with(|| {
            from.push(v as usize);
            (from.len() - 1) as u32
        })
    });
    let indices = indices.collect();
    fn take<T: Copy>(all: &[T], from: &[usize]) -> Vec<T> {
        if all.is_empty() { Vec::new() } else { from.iter().map(|&v| all[v]).collect() }
    }
    Geometry {
        positions: take(&g.positions, &from),
        uvs: g.uvs.as_ref().map(|u| take(u, &from)),
        more_uvs: g.more_uvs.iter().map(|u| u.as_ref().map(|u| take(u, &from))).collect(),
        normals: take(&g.normals, &from),
        indices,
        shader: g.shader,
        joints: take(&g.joints, &from),
        weights: take(&g.weights, &from),
    }
}

/// `g` without what is see-through in its picture. `None`: there is nothing to cut, or nothing would be left.
pub(crate) fn cut(g: &Geometry, image: &Image) -> Option<Geometry> {
    let n = g.positions.len();
    let fits = |len: usize| len == n;
    let whole = g.indices.iter().all(|&v| (v as usize) < n) && g.uvs.iter().chain(g.more_uvs.iter().flatten()).all(|u| fits(u.len()));
    if !whole || g.uvs.is_none() || !(g.normals.is_empty() || fits(g.normals.len())) || g.joints.len() != g.weights.len() || !(g.joints.is_empty() || fits(g.joints.len())) {
        return None;
    }
    if g.indices.len() / 3 > MOST_BEFORE {
        return None;
    }
    let solid = Solid::new(image)?;
    let most = MOST.max(g.indices.len() / 3 * 2);
    LENGTHS.iter().map_while(|&l| cut_at(g, &solid, l, most)).last().filter(|g| !g.indices.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texture::Px;

    /// A strip of `n` by `n` squares, 20 cm a side, with the whole picture on it.
    fn strip(n: usize) -> Geometry {
        let places: Vec<[f32; 2]> = (0..(n + 1) * (n + 1)).map(|i| [(i % (n + 1)) as f32 / n as f32, (i / (n + 1)) as f32 / n as f32]).collect();
        let row = n as u32 + 1;
        let indices = (0..n as u32).flat_map(|y| (0..n as u32).map(move |x| y * row + x)).flat_map(|v| [v, v + 1, v + row, v + 1, v + row + 1, v + row]).collect();
        Geometry {
            positions: places.iter().map(|p| [p[0] * 0.2, p[1] * 0.2, 0.0]).collect(),
            more_uvs: vec![None, Some(places.clone())],
            normals: vec![[0.0, 0.0, 1.0]; places.len()],
            joints: places.iter().map(|p| if p[1] < 0.5 { [3, 0, 0, 0, 0, 0, 0, 0] } else { [5, 3, 0, 0, 0, 0, 0, 0] }).collect(),
            weights: places.iter().map(|p| if p[1] < 0.5 { [255, 0, 0, 0, 0, 0, 0, 0] } else { [200, 55, 0, 0, 0, 0, 0, 0] }).collect(),
            uvs: Some(places),
            indices,
            shader: 2,
        }
    }

    /// 256 x 256 pixels, solid where `solid` says so.
    fn picture(solid: impl Fn(f32, f32) -> bool) -> Image {
        let px = (0..256 * 256).flat_map(|i| [90, 60, 30, if solid((i % 256) as f32 / 256.0, (i / 256) as f32 / 256.0) { 255 } else { 0 }]).collect();
        Image { width: 256, height: 256, kind: Px::Rgba8, px }
    }

    /// The area, which is below 0 for a triangle that is turned over.
    fn area(g: &Geometry) -> f32 {
        let one = |t: &[u32]| {
            let [a, b, c] = [0, 1, 2].map(|k| g.positions[t[k] as usize]);
            let area = ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])) / 2.0;
            assert!(area > -1e-9, "{a:?} {b:?} {c:?}");
            area
        };
        g.indices.chunks_exact(3).map(one).sum()
    }

    #[test]
    fn hair_ends_where_its_picture_does() {
        // a lock that gets narrower to the bottom, and ends before the picture does
        let inside = |u: f32, v: f32| (u - 0.5).abs() < 0.4 * (1.0 - v) && v > 0.05 && v < 0.9;
        for n in [1, 6] {
            let g = strip(n);
            let done = cut(&g, &picture(inside)).unwrap();
            assert!((area(&done) / area(&g) - 0.357).abs() < 0.01, "{n}: {}", area(&done) / area(&g));
            assert!(done.indices.len() / 3 <= MOST && done.indices.iter().collect::<std::collections::BTreeSet<_>>().len() == done.positions.len());
            for (v, p) in done.positions.iter().enumerate() {
                let uv = done.uvs.as_ref().unwrap()[v];
                assert!((uv[0] - 0.5).abs() < 0.4 * (1.0 - uv[1]) + 0.02, "{n}: {uv:?}");
                assert!((p[0] - uv[0] * 0.2).abs() < 1e-5 && (p[1] - uv[1] * 0.2).abs() < 1e-5);
                assert_eq!((done.more_uvs[1].as_ref().unwrap()[v], done.normals[v]), (uv, [0.0, 0.0, 1.0]));
                assert_eq!(done.weights[v].iter().map(|&w| w as u32).sum::<u32>(), 255);
                assert!(done.joints[v].iter().zip(done.weights[v]).all(|(&j, w)| w == 0 || j == 3 || j == 5));
            }
            assert_eq!((done.shader, done.more_uvs[0].is_none()), (2, true));
        }
    }

    #[test]
    fn hair_stays_when_there_is_nothing_to_cut() {
        let g = strip(2);
        assert!(cut(&g, &picture(|_, _| true)).is_none());
        assert!(cut(&g, &picture(|_, _| false)).is_none());
        let bad = Geometry { uvs: Some(vec![[f32::NAN; 2]; g.positions.len()]), ..g.clone() };
        assert_eq!(cut(&bad, &picture(|u, _| u < 0.5)).unwrap().indices.len(), g.indices.len());
        assert!(cut(&Geometry { normals: vec![[0.0; 3]], ..g }, &picture(|u, _| u < 0.5)).is_none());
        // too much for a ped before anything is cut
        assert!(cut(&strip(182), &picture(|u, _| u < 0.5)).is_none());
    }

    /// A picture with many holes is cut less finely, so that the hair does not get more triangles than a ped can have.
    #[test]
    fn hair_with_many_ends_keeps_to_its_triangles() {
        let holes = picture(|u, v| ((u * 24.0) as u32 + (v * 24.0) as u32).is_multiple_of(2));
        let g = strip(12);
        let done = cut(&g, &holes).unwrap();
        assert!(done.indices.len() / 3 <= MOST);
        assert!((area(&done) / area(&g) - 0.5).abs() < 0.25, "{}", area(&done) / area(&g));
    }

    #[test]
    fn a_place_between_two_has_the_bones_of_both() {
        let one = |j: u16| (std::array::from_fn(|k| j + k as u16), [32, 32, 32, 32, 32, 32, 32, 31]);
        let (joints, weights) = bones(one(0), one(100), 0.25);
        assert_eq!(weights.iter().map(|&w| w as u32).sum::<u32>(), 255);
        assert!(joints.iter().all(|&j| j < 8));
        assert_eq!(bones(([4; 8], [255, 0, 0, 0, 0, 0, 0, 0]), ([4; 8], [255, 0, 0, 0, 0, 0, 0, 0]), 0.5).1[0], 255);
    }
}
