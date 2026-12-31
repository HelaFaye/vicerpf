//! A model that `fit` put into the nearest level of detail, put into the lower ones too. `fit` gives the nearest level's
//! triangles to another shape, so there is no way from the old spots to the new ones that a lower level could go along with
//! (`levels`). But the file says what the new model is: it is in the triangles `fit` takes, and all else is folded away
//! into one point. A lower level gets the same model the same way, with fewer triangles where it has no room for all.

use crate::levels::{between, used, Edit};
use crate::model::Geometry;
use crate::modeledit::Corner;
use crate::{carwrite, pedwrite, thin};
use anyhow::{bail, ensure, Context, Result};
use std::collections::HashSet;

/// The triangles of a mesh that share no corner with one taken before: first come, first taken. `fit` puts a model into
/// the first of them, so this is also how the model is found again.
pub(crate) fn free(indices: impl IntoIterator<Item = usize>) -> Vec<[usize; 3]> {
    let (mut taken, mut out, mut from) = (HashSet::new(), Vec::new(), indices.into_iter());
    while let (Some(a), Some(b), Some(c)) = (from.next(), from.next(), from.next()) {
        if a != b && b != c && a != c && [a, b, c].iter().all(|i| !taken.contains(i)) {
            taken.extend([a, b, c]);
            out.push([a, b, c]);
        }
    }
    out
}

fn free_of(g: &Geometry) -> Vec<[usize; 3]> {
    free(g.indices.iter().map(|&i| i as usize))
}

/// A model that `fit` placed.
pub(crate) struct Placed {
    /// the material of the geometry it is in
    shader: usize,
    /// where the rest of the donor is folded away
    centre: [f32; 3],
    /// corner to corner
    size: f64,
    /// how far two places are apart that are the same: each geometry rounds in its own way
    step: f64,
    /// empty when all of the drawable is folded away: the model is in another one of the file
    model: Vec<[Corner; 3]>,
    /// something of the donor is folded away. Without that, any edit of a geometry whose triangles share no corner looks
    /// like a placed model.
    pub(crate) sure: bool,
}

/// A lower level with the edit: a model that `fit` placed is put in, and any other edit is carried over. Where both can be
/// (`Placed::sure`), it is carried over if that comes out well.
pub(crate) fn carried(edit: &Edit, level: &[Geometry], given: &[Option<Geometry>], placed: Option<&Placed>) -> Result<Vec<Geometry>> {
    if placed.is_none_or(|p| !p.sure) {
        let (new, fit) = edit.carry(level, given);
        if fit.good() {
            return Ok(new);
        }
    }
    placed.context("the edit makes another shape of it")?.put_into(level, given)
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f64 {
    (0..3).map(|k| (a[k] as f64 - b[k] as f64).powi(2)).sum::<f64>().sqrt()
}

/// The middle of the box of places and its size, corner to corner.
fn extent(of: impl Iterator<Item = [f32; 3]>) -> ([f32; 3], f64) {
    let (lo, hi) = of.fold(([f32::MAX; 3], [f32::MIN; 3]), |(l, h), p| (std::array::from_fn(|k| l[k].min(p[k])), std::array::from_fn(|k| h[k].max(p[k]))));
    (std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0), apart(lo, hi))
}

/// The places of the vertices that a triangle uses.
fn drawn(g: &Geometry) -> impl Iterator<Item = [f32; 3]> + '_ {
    used(g).into_iter().zip(&g.positions).filter(|u| u.0).map(|u| *u.1)
}

/// Whether all that a geometry draws is in one point.
fn folded(g: &Geometry, step: f64) -> bool {
    g.indices.is_empty() || extent(drawn(g)).1 <= step
}

/// The triangles `fit` took in a geometry, if all the others are folded into one point.
fn taken(g: &Geometry, step: f64) -> Option<Vec<[usize; 3]>> {
    let (mut free, mut rest) = (free_of(g), used(g));
    free.iter().flatten().for_each(|&i| rest[i] = false);
    // with no vertex left over, it is one of the last triangle
    let centre = g.positions[rest.iter().position(|&r| r).or(free.last().map(|t| t[0]))?];
    let there = |i: usize| apart(g.positions[i], centre) <= step;
    let n = free.iter().rposition(|t| !t.iter().all(|&i| there(i)))? + 1;
    free.truncate(n);
    (0..rest.len()).all(|i| !rest[i] || there(i)).then_some(free)
}

impl Placed {
    /// The model in the edited nearest level, None where the edit is not one of `fit`'s: one geometry with the model, and
    /// everything else at the middle of its box.
    pub(crate) fn find(was: &[Geometry], now: &[Geometry]) -> Option<Placed> {
        Placed::find_near(was, now, 0.0)
    }

    /// `off`: how far the leftovers may be from the middle besides, by the size. The box of a thinned model is another one.
    pub(crate) fn find_near(was: &[Geometry], now: &[Geometry], off: f64) -> Option<Placed> {
        let (middle, size) = extent(now.iter().flat_map(drawn));
        let step = 0.002 * size + 1e-5 * extent(was.iter().flat_map(drawn)).1;
        let mut with = now.iter().filter(|g| !folded(g, step));
        let Some(g) = with.next() else {
            return (size <= step).then_some(Placed { shader: 0, centre: middle, size, step, model: Vec::new(), sure: true });
        };
        if with.next().is_some() {
            return None;
        }
        let corner = |i: usize| Corner { pos: g.positions[i], normal: g.normals.get(i).copied().unwrap_or_default(), uv: g.uvs.as_ref().map_or([0.0; 2], |u| u[i]) };
        let model: Vec<[Corner; 3]> = taken(g, step)?.into_iter().map(|t| t.map(corner)).collect();
        let (centre, size) = extent(model.iter().flatten().map(|c| c.pos));
        // the leftovers of all geometries are in the middle of the model
        let slots: HashSet<usize> = free_of(g).into_iter().take(model.len()).flatten().collect();
        let own = used(g).into_iter().enumerate().filter(|(i, u)| *u && !slots.contains(i)).map(|(i, _)| g.positions[i]);
        let others = now.iter().filter(|o| folded(o, step)).flat_map(drawn);
        let mut rest = own.chain(others).peekable();
        let sure = rest.peek().is_some();
        rest.all(|p| apart(p, centre) <= 2.0 * step + off * size).then_some(Placed { shader: g.shader, centre, size, step, model, sure })
    }

    /// The model in a lower level. `given`: its geometries that are the nearest level's own.
    pub(crate) fn put_into(&self, level: &[Geometry], given: &[Option<Geometry>]) -> Result<Vec<Geometry>> {
        ensure!(level.iter().all(|g| g.joints.is_empty()), "its parts follow bones");
        let known = |k: usize| given.get(k).and_then(Option::as_ref);
        let empty = |g: &Geometry| Geometry { positions: vec![self.centre; g.positions.len()], ..g.clone() };
        let mut out: Vec<Geometry> = level.iter().enumerate().map(|(k, g)| known(k).cloned().unwrap_or_else(|| empty(g))).collect();
        if self.model.is_empty() || given.iter().flatten().any(|g| !folded(g, self.step)) {
            return Ok(out); // it is in another drawable, or here already
        }
        let parts = level.iter().enumerate().filter(|(k, g)| known(*k).is_none() && g.shader == self.shader).map(|(k, g)| (free_of(g), k));
        let (slots, k) = parts.max_by_key(|(f, k)| (f.len(), std::cmp::Reverse(*k))).context("it has no part with the material your model is on")?;
        let model = if self.model.len() <= slots.len() { self.model.clone() } else { self.thinned(slots.len())? };
        let g = &mut out[k];
        for (c, &i) in model.iter().flatten().zip(slots.iter().flatten()) {
            g.positions[i] = c.pos;
            if let Some(n) = g.normals.get_mut(i) {
                *n = c.normal;
            }
            if let Some(uv) = g.uvs.as_mut().and_then(|u| u.get_mut(i)) {
                *uv = c.uv;
            }
        }
        Ok(out)
    }

    /// Whether it is `model` or a thinned one of it, or nothing.
    #[cfg(test)]
    pub(crate) fn is_like(&self, model: &[[Corner; 3]]) -> bool {
        let wide = |of: &[[Corner; 3]]| of.iter().map(|t| t.map(|c| c.pos.map(f64::from))).collect::<Vec<_>>();
        self.model.is_empty() || between(&wide(&self.model), &wide(model)) <= 0.031 * self.size
    }

    /// The model with at most so many triangles, if it still looks like itself: no more than 3% of its size away.
    fn thinned(&self, most: usize) -> Result<Vec<[Corner; 3]>> {
        let wide = |of: &[[Corner; 3]]| of.iter().map(|t| t.map(|c| c.pos.map(f64::from))).collect::<Vec<_>>();
        let was = wide(&self.model);
        // corners that are alike but for their normals can't move as one: the second try is without them
        for normals in [true, false] {
            let got = self.thin(most, normals);
            if !got.is_empty() && got.len() <= most && between(&was, &wide(&got)) <= 0.03 * self.size {
                return Ok(got);
            }
        }
        bail!("it has room for {most} of the {} triangles of your model, and with so few it would be another shape", self.model.len())
    }

    fn thin(&self, most: usize, normals: bool) -> Vec<[Corner; 3]> {
        let vertex = |c: &Corner| carwrite::Vertex {
            position: c.pos.map(f64::from),
            normal: if normals { c.normal.map(f64::from) } else { [0.0; 3] },
            tangent: [1.0, 0.0, 0.0, 1.0],
            uv: [Some(c.uv.map(f64::from)), None, None, None],
            colours: [None; 2],
            like: None,
            bone: None,
        };
        let vertices: Vec<_> = self.model.iter().flatten().map(vertex).collect();
        let (n, triangles) = (vertices.len(), (0..self.model.len() as u32).map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect());
        let got = thin::thin(&pedwrite::Mesh { shape: carwrite::Mesh { vertices, triangles }, bones: vec![Vec::new(); n] }, most, usize::MAX).shape;
        let corner = |i: u32| {
            let v = &got.vertices[i as usize];
            Corner { pos: v.position.map(|c| c as f32), normal: v.normal.map(|c| c as f32), uv: v.uv[0].unwrap_or_default().map(|c| c as f32) }
        };
        let mut out: Vec<[Corner; 3]> = got.triangles.iter().map(|t| t.map(corner)).collect();
        if !normals {
            crate::modeledit::face_normals(&mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` triangles of three vertices each, then a strip of `more` vertices, all over the place.
    fn mesh(n: usize, more: usize, shader: usize) -> Geometry {
        let all = 3 * n + more;
        let positions: Vec<[f32; 3]> = (0..all).map(|i| [(i * 7 % 11) as f32, (i * 5 % 13) as f32, (i * 3 % 17) as f32]).collect();
        let strip = (3 * n..all.max(2) - 2).flat_map(|i| [i as u32, 0, 1]);
        Geometry { normals: vec![[0.0, 0.0, 1.0]; all], indices: (0..3 * n as u32).chain(strip).collect(), uvs: Some(vec![[0.0; 2]; all]), more_uvs: Vec::new(), positions, shader, joints: Vec::new(), weights: Vec::new() }
    }

    /// A box from -1 to 1 with each side cut into `n` by `n` squares (2, 4 or 8, so that two sides give the same numbers).
    fn cube(n: usize) -> Vec<[Corner; 3]> {
        let mut out = Vec::new();
        for side in 0..6 {
            let (axis, sign) = (side / 2, if side % 2 == 0 { 1.0f32 } else { -1.0 });
            let at = |i: usize, j: usize| {
                let (u, v) = (2.0 * i as f32 / n as f32 - 1.0, 2.0 * j as f32 / n as f32 - 1.0);
                let (mut pos, mut normal) = ([0.0; 3], [0.0; 3]);
                (pos[axis], pos[(axis + 1) % 3], pos[(axis + 2) % 3], normal[axis]) = (sign, u * sign, v, sign);
                Corner { pos, normal, uv: [i as f32 / n as f32, j as f32 / n as f32] }
            };
            for (i, j) in (0..n * n).map(|k| (k / n, k % n)) {
                out.extend([[at(i, j), at(i + 1, j), at(i + 1, j + 1)], [at(i, j), at(i + 1, j + 1), at(i, j + 1)]]);
            }
        }
        out
    }

    /// The nearest level after `fit`: the model in the first triangles, all else in the middle.
    fn fitted(mut g: Geometry, model: &[[Corner; 3]]) -> Geometry {
        g.positions.fill([0.0; 3]);
        for (c, i) in model.iter().flatten().zip(free_of(&g).into_iter().flatten()) {
            (g.positions[i], g.normals[i], g.uvs.as_mut().unwrap()[i]) = (c.pos, c.normal, c.uv);
        }
        g
    }

    fn emptied(mut g: Geometry) -> Geometry {
        g.positions.fill([0.0; 3]);
        g
    }

    fn find(now: &[Geometry]) -> Option<Placed> {
        Placed::find(&[mesh(20, 9, 0)], now)
    }

    #[test]
    fn a_model_is_found_and_put_into_a_level_with_room() {
        let model = cube(1);
        let now = [emptied(mesh(3, 4, 0)), fitted(mesh(20, 9, 1), &model)];
        let placed = find(&now).unwrap();
        assert_eq!((placed.shader, placed.model.len()), (1, 12));
        let level = [mesh(30, 0, 0), mesh(13, 5, 1), mesh(12, 5, 1)];
        let out = placed.put_into(&level, &[]).unwrap();
        // the part with the model's material and the most room has it, corner for corner, and all else is in the middle
        for (c, i) in model.iter().flatten().zip(free_of(&level[1]).into_iter().flatten()) {
            assert_eq!((out[1].positions[i], out[1].normals[i], out[1].uvs.as_ref().unwrap()[i]), (c.pos, c.normal, c.uv));
        }
        assert!(out[1].positions[36..].iter().chain(&out[0].positions).chain(&out[2].positions).all(|p| *p == [0.0; 3]));
    }

    #[test]
    fn a_model_with_too_many_triangles_is_thinned() {
        let model = cube(8);
        let placed = find(&[fitted(mesh(800, 9, 0), &model)]).unwrap();
        assert_eq!(placed.model.len(), 768);
        let level = [mesh(40, 5, 0)];
        let out = placed.put_into(&level, &[]).unwrap();
        let visible = |g: &Geometry| free_of(g).iter().map(|t| t.map(|i| g.positions[i].map(f64::from))).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).collect::<Vec<_>>();
        let (few, all) = (visible(&out[0]), model.iter().map(|t| t.map(|c| c.pos.map(f64::from))).collect::<Vec<_>>());
        assert!((12..=40).contains(&few.len()), "{}", few.len());
        assert!(between(&all, &few) < 1e-6, "{} {few:?}", between(&all, &few));
        // a box can't be made of 11 triangles
        let e = placed.put_into(&[mesh(11, 5, 0)], &[]).err().unwrap().to_string();
        assert!(e.contains("room for 11 of the 768"), "{e}");
    }

    #[test]
    fn a_model_is_found_where_no_vertex_is_left_over_or_nothing_is_there() {
        // all vertices are in triangles that share no corner, and rounding put some of them a little aside
        let mut g = fitted(mesh(20, 0, 0), &cube(1));
        g.positions[50] = [1e-5, 0.0, -1e-5];
        assert_eq!(find(&[g]).unwrap().model.len(), 12);
        // the model is in another drawable of the file: this one has to be empty in its lower levels too
        let placed = find(&[emptied(mesh(20, 9, 0)), emptied(mesh(3, 4, 1))]).unwrap();
        let out = placed.put_into(&[mesh(9, 5, 4)], &[]).unwrap();
        assert!(out[0].positions.iter().all(|p| *p == [0.0; 3]));
    }

    /// Nothing is left over in a mesh whose triangles share no corner, so any edit of it looks like a placed model.
    #[test]
    fn an_edit_of_triangles_that_share_no_corner_is_carried_over() {
        let was = mesh(20, 0, 0);
        let mut now = was.clone();
        now.positions[4][2] += 0.25;
        let placed = find(std::slice::from_ref(&now)).unwrap();
        assert!(!placed.sure);
        // the lower level has room for 4 of the 20 triangles, and its own UVs
        let mut level = Geometry { positions: was.positions[..12].to_vec(), ..mesh(4, 0, 0) };
        level.uvs = Some(vec![[0.5; 2]; 12]);
        let (old, new) = ([was], [now]);
        let edit = Edit::new(&old, &new).unwrap();
        assert!(placed.put_into(std::slice::from_ref(&level), &[]).is_err());
        let out = carried(&edit, std::slice::from_ref(&level), &[], Some(&placed)).unwrap();
        assert_eq!((&out[0].uvs, out[0].positions[4]), (&level.uvs, new[0].positions[4]));
        // a model that takes every triangle of the donor makes another shape of the level, and goes in as a placed one
        let model = cube(1);
        let new = [fitted(mesh(12, 0, 0), &model)];
        let placed = Placed::find(&[mesh(12, 0, 0)], &new).unwrap();
        assert!(!placed.sure);
        let old = [mesh(12, 0, 0)];
        let edit = Edit::new(&old, &new).unwrap();
        let level = [mesh(13, 0, 0)];
        let out = carried(&edit, &level, &[], Some(&placed)).unwrap();
        assert!(model.iter().flatten().zip(&out[0].positions).all(|(c, p)| c.pos == *p));
        // with something folded away it is sure
        assert!(find(&[fitted(mesh(20, 9, 0), &model)]).unwrap().sure);
    }

    #[test]
    fn what_is_not_a_placed_model_is_left_alone() {
        let model = cube(1);
        // an ordinary mesh, a model with a part of the donor left, two parts with something in them, and one not in the middle
        assert!(find(&[mesh(20, 9, 0)]).is_none());
        let mut left = fitted(mesh(20, 9, 0), &model);
        left.positions[62] = [0.5; 3];
        assert!(find(&[left]).is_none());
        assert!(find(&[fitted(mesh(20, 9, 0), &model), mesh(3, 0, 0)]).is_none());
        let mut aside = fitted(mesh(20, 9, 0), &model);
        aside.positions.iter_mut().filter(|p| **p == [0.0; 3]).for_each(|p| *p = [0.9; 3]);
        assert!(find(&[aside]).is_none());
        // a level without the material, and one that follows bones
        let placed = find(&[fitted(mesh(20, 9, 0), &model)]).unwrap();
        assert!(placed.put_into(&[mesh(20, 9, 3)], &[]).err().unwrap().to_string().contains("no part with the material"));
        let mut bones = mesh(20, 9, 0);
        bones.joints = vec![[0; 8]; bones.positions.len()];
        assert!(placed.put_into(&[bones], &[]).err().unwrap().to_string().contains("follow bones"));
    }

    #[test]
    fn a_level_that_has_the_model_already_gets_no_second_one() {
        let model = cube(1);
        let near = fitted(mesh(20, 9, 0), &model);
        let placed = find(std::slice::from_ref(&near)).unwrap();
        let out = placed.put_into(&[mesh(20, 9, 0), mesh(20, 9, 0)], &[Some(near.clone()), None]).unwrap();
        assert_eq!(out[0].positions, near.positions);
        assert!(out[1].positions.iter().all(|p| *p == [0.0; 3]));
    }
}
