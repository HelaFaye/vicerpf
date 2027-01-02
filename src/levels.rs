//! An edit of a model's nearest level of detail, carried over to its lower levels. The lower levels are other meshes with
//! fewer triangles, so nothing says which of their vertices is which of the nearest level's. Every vertex of a lower level
//! goes along with the spot of the old nearest level that is closest to it.
//!
//! That fits an edit that bends, scales or moves the model. It can't fit one that gives the triangles to another shape, as
//! `fit` does: there what lay side by side goes anywhere, and the lower level comes out as a tangle (`fitlevels` is for
//! those). So the result is measured: whether the middle of a lower triangle goes where its corners go, and how far the two
//! levels are apart.

use crate::model::Geometry;
use std::collections::HashMap;

type V = [f64; 3];

fn sub(a: V, b: V) -> V {
    std::array::from_fn(|k| a[k] - b[k])
}

fn add(a: V, b: V) -> V {
    std::array::from_fn(|k| a[k] + b[k])
}

fn times(a: V, s: f64) -> V {
    a.map(|v| v * s)
}

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: V) -> Option<V> {
    let l = dot(a, a).sqrt();
    (l > 1e-12).then(|| times(a, 1.0 / l))
}

fn wide(p: [f32; 3]) -> V {
    p.map(f64::from)
}

/// How much of each corner of a triangle its point closest to `p` has.
fn closest(p: V, [a, b, c]: [V; 3]) -> V {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let t = if d1 > d3 { d1 / (d1 - d3) } else { 0.0 };
        return [1.0 - t, t, 0.0];
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let t = if d2 > d6 { d2 / (d2 - d6) } else { 0.0 };
        return [1.0 - t, 0.0, t];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 >= d3 && d5 >= d6 {
        let both = (d4 - d3) + (d5 - d6);
        let t = if both > 0.0 { (d4 - d3) / both } else { 0.0 };
        return [0.0, 1.0 - t, t];
    }
    let all = va + vb + vc;
    if all <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    [va / all, vb / all, vc / all]
}

/// The point of three corners with these shares.
fn mix<const N: usize>(share: V, of: [[f32; N]; 3]) -> [f64; N] {
    std::array::from_fn(|k| (0..3).map(|i| share[i] * of[i][k] as f64).sum())
}

/// Boxes in boxes around triangles, to find the closest without a look at each.
struct Tree {
    nodes: Vec<Node>,
    /// the numbers of the triangles, those of a node side by side
    order: Vec<u32>,
}

struct Node {
    low: V,
    high: V,
    /// the first child (the second is behind it), or the first place in `order`
    at: u32,
    /// how many triangles are in it; 0 for a node with children
    n: u32,
    /// what its triangles have, one bit for each thing: `Tree::new`'s `has`
    has: [u64; 2],
}

impl Tree {
    /// `has` says what a triangle has, for a search that wants to pass by a node without it.
    fn new(triangles: &[[V; 3]], has: impl Fn(usize) -> [u64; 2]) -> Tree {
        let mut t = Tree { nodes: Vec::new(), order: (0..triangles.len() as u32).collect() };
        let middle: Vec<V> = triangles.iter().map(|t| times(add(add(t[0], t[1]), t[2]), 1.0 / 3.0)).collect();
        t.nodes.push(Node { low: [0.0; 3], high: [0.0; 3], at: 0, n: triangles.len() as u32, has: [0; 2] });
        let mut open = vec![0usize];
        while let Some(i) = open.pop() {
            let (from, n) = (t.nodes[i].at as usize, t.nodes[i].n as usize);
            let own = &mut t.order[from..from + n];
            let (mut low, mut high) = ([f64::MAX; 3], [f64::MIN; 3]);
            let (mut ml, mut mh) = (low, high);
            let mut all = [0; 2];
            for &k in own.iter() {
                for p in triangles[k as usize] {
                    (low, high) = (std::array::from_fn(|a| low[a].min(p[a])), std::array::from_fn(|a| high[a].max(p[a])));
                }
                let h = has(k as usize);
                all = [all[0] | h[0], all[1] | h[1]];
                let m = middle[k as usize];
                (ml, mh) = (std::array::from_fn(|a| ml[a].min(m[a])), std::array::from_fn(|a| mh[a].max(m[a])));
            }
            (t.nodes[i].low, t.nodes[i].high, t.nodes[i].has) = (low, high, all);
            if n <= 4 {
                continue;
            }
            let axis = (0..3).max_by(|&a, &b| (mh[a] - ml[a]).total_cmp(&(mh[b] - ml[b]))).unwrap();
            own.select_nth_unstable_by(n / 2, |&a, &b| middle[a as usize][axis].total_cmp(&middle[b as usize][axis]));
            let child = t.nodes.len();
            for (at, n) in [(from, n / 2), (from + n / 2, n - n / 2)] {
                t.nodes.push(Node { low: [0.0; 3], high: [0.0; 3], at: at as u32, n: n as u32, has: [0; 2] });
            }
            (t.nodes[i].at, t.nodes[i].n) = (child as u32, 0);
            open.extend([child, child + 1]);
        }
        t
    }

    /// The triangle with the least distance to `p` plus what `more` puts on it, and the shares of its corners there.
    /// `least`: what `more` puts at least on every triangle of a node.
    fn find(&self, p: V, triangles: &[[V; 3]], least: impl Fn(&Node) -> f64, more: impl Fn(usize, V) -> f64) -> Option<(f64, usize, V)> {
        let away = |n: &Node| (0..3).map(|k| (n.low[k] - p[k]).max(p[k] - n.high[k]).max(0.0).powi(2)).sum::<f64>().sqrt();
        let mut best: Option<(f64, usize, V)> = None;
        let mut open = vec![(away(&self.nodes[0]), 0usize)];
        while let Some((far, i)) = open.pop() {
            let node = &self.nodes[i];
            if best.is_some_and(|b| far + least(node) >= b.0) {
                continue;
            }
            if node.n == 0 && !self.order.is_empty() {
                let c = node.at as usize;
                let (a, b) = (away(&self.nodes[c]), away(&self.nodes[c + 1]));
                // the nearer one is looked at first
                open.extend(if a < b { [(b, c + 1), (a, c)] } else { [(a, c), (b, c + 1)] });
                continue;
            }
            for &k in &self.order[node.at as usize..(node.at + node.n) as usize] {
                let t = triangles[k as usize];
                let share = closest(p, t);
                let to = sub(p, add(add(times(t[0], share[0]), times(t[1], share[1])), times(t[2], share[2])));
                let cost = dot(to, to).sqrt();
                if best.is_none_or(|b| cost < b.0) {
                    let cost = cost + more(k as usize, share);
                    if best.is_none_or(|b| cost < b.0) {
                        best = Some((cost, k as usize, share));
                    }
                }
            }
        }
        best
    }
}

/// The triangles of some geometries: the number of each one's geometry and its corners.
fn corners(of: &[Geometry]) -> Vec<(usize, [usize; 3])> {
    let one = |(g, geo): (usize, &Geometry)| geo.indices.chunks_exact(3).map(move |t| (g, [t[0] as usize, t[1] as usize, t[2] as usize])).collect::<Vec<_>>();
    of.iter().enumerate().flat_map(one).collect()
}

fn places(of: &[Geometry], list: &[(usize, [usize; 3])]) -> Vec<[V; 3]> {
    list.iter().map(|(g, t)| t.map(|i| wide(of[*g].positions[i]))).collect()
}

/// Whether two lists hold the same values. Some UV sets are packed bits that read as NaN, and a NaN is never equal to itself.
pub(crate) fn same<const N: usize>(a: &[[f32; N]], b: &[[f32; N]]) -> bool {
    a.len() == b.len() && a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| a == b || a.is_nan() && b.is_nan())
}

/// The bone a vertex follows most, None for one that follows none.
fn bone(g: &Geometry, i: usize) -> Option<u16> {
    let (j, w) = (g.joints.get(i)?, g.weights.get(i)?);
    (0..8).filter(|&k| w[k] != 0).max_by_key(|&k| (w[k], std::cmp::Reverse(k))).map(|k| j[k])
}

/// The bit that stands for a bone in a node. Two bones may have the same one: then the node is looked into for nothing.
fn bone_bit(b: Option<u16>) -> u64 {
    1 << b.map_or(63, |b| b % 63)
}

fn shader_bit(s: usize) -> u64 {
    1 << (s % 64)
}

/// The normal of a geometry at a spot of its triangle `t`.
fn normal(g: &Geometry, t: [usize; 3], share: V) -> Option<V> {
    let n = &g.normals;
    unit(mix(share, [*n.get(t[0])?, *n.get(t[1])?, *n.get(t[2])?]))
}

/// The turn that takes the direction `a` to `b`, done to `v`.
fn turn(v: V, a: V, b: V) -> V {
    let (axis, cos) = (cross(a, b), dot(a, b));
    if cos < -0.9999 {
        return times(v, -1.0);
    }
    add(add(times(v, cos), cross(axis, v)), times(axis, dot(axis, v) / (1.0 + cos)))
}

/// How well a carried level fits, in metres.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fit {
    /// how far the middle of a triangle ends up from the middle of its moved corners
    pub torn: f64,
    /// the same for the worst triangle: one that is pulled between two parts that went apart
    pub worst: f64,
    /// how far the two levels' surfaces are apart, before and after (0 where `torn` says enough)
    pub before: f64,
    pub after: f64,
    /// the size of the model after the edit, corner to corner
    pub size: f64,
}

impl Fit {
    /// Whether the lower level still looks like the nearest one, about as much as it did.
    pub(crate) fn good(&self) -> bool {
        self.whole() && self.after <= 2.0 * self.before + 0.01 * self.size
    }

    /// 5% of the size, and 15% for the worst triangle. Tried on 2,054 lower levels of the game
    /// (`modeledit::tests::the_lower_levels_follow_an_edit`): a stretch, a bend and a dent stay under both in 97% of the
    /// levels or more, and of the levels whose nearest one had its triangles put somewhere else, under 1% did. The worst
    /// one counts as one long triangle between two parts is too small to be seen in the mean.
    fn whole(&self) -> bool {
        self.torn <= 0.05 * self.size && self.worst <= 0.15 * self.size
    }
}

/// The nearest level before and after the edit, ready to be looked through.
pub(crate) struct Edit<'a> {
    old: &'a [Geometry],
    new: &'a [Geometry],
    list: Vec<(usize, [usize; 3])>,
    was: Vec<[V; 3]>,
    now: Vec<[V; 3]>,
    tree: Tree,
    /// corner to corner, before
    size: f64,
}

/// Corner to corner of the triangles' box.
fn size(t: &[[V; 3]]) -> f64 {
    let (low, high) = t.iter().flatten().fold(([f64::MAX; 3], [f64::MIN; 3]), |(l, h), p| (std::array::from_fn(|k| l[k].min(p[k])), std::array::from_fn(|k| h[k].max(p[k]))));
    let d = sub(high, low);
    dot(d, d).sqrt()
}

impl<'a> Edit<'a> {
    /// None without a triangle. `old` and `new` have the same triangles.
    pub(crate) fn new(old: &'a [Geometry], new: &'a [Geometry]) -> Option<Edit<'a>> {
        let list = corners(old);
        if list.is_empty() || list.len() != corners(new).len() {
            return None;
        }
        let (was, now) = (places(old, &list), places(new, &list));
        let has = |k: usize| {
            let (g, t) = list[k];
            [t.iter().fold(0, |all, &i| all | bone_bit(bone(&old[g], i))), shader_bit(old[g].shader)]
        };
        let (tree, size) = (Tree::new(&was, has), size(&was));
        Some(Edit { old, new, list, was, now, tree, size })
    }

    /// The geometries of a lower level after the edit, and how well they fit the edited model. `given`: those that are known
    /// already, as they share the nearest level's vertices.
    pub(crate) fn carry(&self, level: &[Geometry], given: &[Option<Geometry>]) -> (Vec<Geometry>, Fit) {
        let mut out = level.to_vec();
        // vertices at one place stay at one place, whatever else is different about them
        let mut at_place: HashMap<([u32; 3], Option<u16>), (V, f64)> = HashMap::new();
        let place = |g: &Geometry, i: usize| (g.positions[i].map(|c| (c + 0.0).to_bits()), bone(g, i));
        for (gi, g) in level.iter().enumerate() {
            let used = used(g);
            for i in (0..g.positions.len()).filter(|&i| used[i]) {
                let n = g.normals.get(i).map(|n| wide(*n));
                let Some((k, share)) = self.spot(wide(g.positions[i]), bone(g, i), g.shader, n) else { continue };
                let (og, t) = self.list[k];
                let e = at_place.entry(place(g, i)).or_insert(([0.0; 3], 0.0));
                *e = (add(e.0, self.moved(k, share)), e.1 + 1.0);
                if let (Some(n), Some(a), Some(b)) = (n, normal(&self.old[og], t, share), normal(&self.new[og], t, share)) {
                    if dot(a, b) < 0.99999 {
                        out[gi].normals[i] = unit(turn(n, a, b)).unwrap_or(n).map(|v| v as f32);
                    }
                }
            }
            self.carry_uvs(g, &used, &mut out[gi]);
        }
        for (g, o) in level.iter().zip(&mut out) {
            for (i, p) in o.positions.iter_mut().enumerate() {
                if let Some((sum, n)) = at_place.get(&place(g, i)).filter(|m| m.0 != [0.0; 3]) {
                    *p = add(wide(*p), times(*sum, 1.0 / n)).map(|v| v as f32);
                }
            }
        }
        for (o, g) in out.iter_mut().zip(given) {
            if let Some(g) = g {
                *o = g.clone();
            }
        }
        let (torn, worst) = self.torn(level, &out);
        let mut fit = Fit { torn, worst, before: 0.0, after: 0.0, size: size(&self.now) };
        if fit.whole() {
            (fit.before, fit.after) = self.apart(level, &out);
        }
        (out, fit)
    }

    /// How far the middles of a level's triangles are from where the edit has them: the root of the mean square, and the most.
    fn torn(&self, was: &[Geometry], now: &[Geometry]) -> (f64, f64) {
        let (mut sum, mut all, mut worst) = (0.0, 0.0, 0.0f64);
        let list = corners(was);
        let step = list.len().div_ceil(6000).max(1);
        for (nth, &(g, t)) in list.iter().enumerate() {
            // not every triangle of a large level, but each one whose corners go apart
            let went = t.map(|i| sub(wide(now[g].positions[i]), wide(was[g].positions[i])));
            let apart = (0..3).any(|k| { let d = sub(went[k], went[(k + 1) % 3]); dot(d, d).sqrt() > 0.05 * self.size });
            if nth % step != 0 && !apart {
                continue;
            }
            let middle = |of: &Geometry| t.iter().fold([0.0; 3], |m, &i| add(m, times(wide(of.positions[i]), 1.0 / 3.0)));
            let c = t.map(|i| wide(was[g].positions[i]));
            let n = cross(sub(c[1], c[0]), sub(c[2], c[0]));
            let (from, area) = (middle(&was[g]), dot(n, n).sqrt());
            let Some((k, share)) = self.spot(from, bone(&was[g], t[0]), was[g].shader, normal(&was[g], t, [1.0; 3])) else { continue };
            let d = sub(sub(middle(&now[g]), from), self.moved(k, share));
            worst = worst.max(dot(d, d).sqrt());
            if nth % step == 0 {
                (sum, all) = (sum + dot(d, d) * area, all + area);
            }
        }
        (if all > 0.0 { (sum / all).sqrt() } else { 0.0 }, worst)
    }

    /// The triangle of the old nearest level that `p` goes along with, and the shares of its corners. A triangle that
    /// follows another bone, has another material or looks elsewhere has to be closer by some.
    fn spot(&self, p: V, own: Option<u16>, shader: usize, n: Option<V>) -> Option<(usize, V)> {
        let more = |k: usize, share: V| {
            let (og, t) = self.list[k];
            let o = &self.old[og];
            let most = (0..3).max_by(|&a, &b| share[a].total_cmp(&share[b])).unwrap();
            let faces = n.zip(normal(o, t, share)).map_or(0.0, |(a, b)| (1.0 - dot(a, b)) / 2.0);
            ((bone(o, t[most]) != own) as u8 as f64 * 0.05 + (o.shader != shader) as u8 as f64 * 0.02 + faces * 0.01) * self.size
        };
        let (b, s) = (bone_bit(own), shader_bit(shader));
        let least = |n: &Node| ((n.has[0] & b == 0) as u8 as f64 * 0.05 + (n.has[1] & s == 0) as u8 as f64 * 0.02) * self.size;
        self.tree.find(p, &self.was, least, more).map(|(_, k, share)| (k, share))
    }

    /// What the edit moved this spot by.
    fn moved(&self, k: usize, share: V) -> V {
        let d: [V; 3] = std::array::from_fn(|i| times(sub(self.now[k][i], self.was[k][i]), share[i]));
        add(add(d[0], d[1]), d[2])
    }

    /// The texture coordinates of a geometry, from the triangles of its own material that had the same picture there.
    fn carry_uvs(&self, g: &Geometry, used: &[bool], out: &mut Geometry) {
        fn set(g: &Geometry, k: usize) -> Option<&Vec<[f32; 2]>> {
            if k == 0 { g.uvs.as_ref() } else { g.more_uvs.get(k - 1)?.as_ref() }
        }
        for k in 0..=g.more_uvs.len() {
            let changed = |(a, b): (&Geometry, &Geometry)| a.shader == g.shader && !same(set(a, k).map_or(&[], |s| s), set(b, k).map_or(&[], |s| s));
            let (Some(own), true) = (set(g, k), self.old.iter().zip(self.new).any(changed)) else { continue };
            let mut new = own.clone();
            // packed bits that read as NaN are near nothing
            for i in (0..own.len().min(used.len())).filter(|&i| used[i] && own[i].iter().all(|v| v.is_finite())) {
                let at = |of: &[Geometry], t: usize, share: V| -> Option<[f64; 2]> {
                    let (og, c) = self.list[t];
                    let uv = set(&of[og], k)?;
                    Some(mix(share, [*uv.get(c[0])?, *uv.get(c[1])?, *uv.get(c[2])?])).filter(|uv| uv.iter().all(|v| v.is_finite()))
                };
                let far = |a: [f64; 2]| ((a[0] - own[i][0] as f64).powi(2) + (a[1] - own[i][1] as f64).powi(2)).sqrt();
                // another material can't say anything here
                let more = |t: usize, share: V| if self.old[self.list[t].0].shader == g.shader { at(self.old, t, share).map_or(1e30, |a| far(a) * self.size) } else { 1e30 };
                let least = |n: &Node| if n.has[1] & shader_bit(g.shader) == 0 { 1e30 } else { 0.0 };
                let Some((cost, t, share)) = self.tree.find(wide(g.positions[i]), &self.was, least, more) else { continue };
                if let (true, Some(a), Some(b)) = (cost < 1e29, at(self.old, t, share), at(self.new, t, share)) {
                    new[i] = std::array::from_fn(|c| (own[i][c] as f64 + b[c] - a[c]) as f32);
                }
            }
            if k == 0 { out.uvs = Some(new) } else { out.more_uvs[k - 1] = Some(new) }
        }
    }

    /// How far the nearest level is from a lower one, before and after.
    fn apart(&self, was: &[Geometry], now: &[Geometry]) -> (f64, f64) {
        let list = corners(was);
        let apart = |near: &[[V; 3]], near_tree: &Tree, of: &[Geometry]| {
            let low = places(of, &list);
            let tree = Tree::new(&low, |_| [0; 2]);
            // from the nearest level to the lower one, and back: a part that is missing shows in one of the two
            far(near, &low, &tree).max(far(&low, near, near_tree))
        };
        (apart(&self.was, &self.tree, was), apart(&self.now, &Tree::new(&self.now, |_| [0; 2]), now))
    }
}

/// How far two surfaces are apart: what one has and the other doesn't shows, whichever of the two it is.
pub(crate) fn between(a: &[[V; 3]], b: &[[V; 3]]) -> f64 {
    far(a, b, &Tree::new(b, |_| [0; 2])).max(far(b, a, &Tree::new(a, |_| [0; 2])))
}

/// The vertices that a triangle uses.
pub(crate) fn used(g: &Geometry) -> Vec<bool> {
    let mut l = vec![false; g.positions.len()];
    g.indices.iter().for_each(|&i| l[i as usize] = true);
    l
}

/// How far the surface `from` is from the surface `to`: the root of the mean square, by the size of the triangles.
fn far(from: &[[V; 3]], to: &[[V; 3]], tree: &Tree) -> f64 {
    let (mut sum, mut all) = (0.0, 0.0);
    // so many that a small part counts, and not every triangle of a large model
    for t in from.iter().step_by(from.len().div_ceil(3000).max(1)) {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let area = dot(n, n).sqrt();
        let spots = [[1.0, 1.0, 1.0], [4.0, 1.0, 1.0], [1.0, 4.0, 1.0], [1.0, 1.0, 4.0]];
        for s in spots {
            let p = times(add(add(times(t[0], s[0]), times(t[1], s[1])), times(t[2], s[2])), 1.0 / (s[0] + s[1] + s[2]));
            if let Some((d, _, _)) = tree.find(p, to, |_| 0.0, |_, _| 0.0) {
                (sum, all) = (sum + d * d * area, all + area);
            }
        }
    }
    if all > 0.0 { (sum / all).sqrt() } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet of `n` by `n` squares over (0, 0) to (1, 1), bent up by `height`.
    fn sheet(n: usize, height: impl Fn(f32, f32) -> f32) -> Geometry {
        let at = |i: usize| i as f32 / n as f32;
        let positions: Vec<[f32; 3]> = (0..(n + 1) * (n + 1)).map(|i| (at(i % (n + 1)), at(i / (n + 1)))).map(|(x, y)| [x, y, height(x, y)]).collect();
        let square = |i: usize| {
            let a = (i / n * (n + 1) + i % n) as u32;
            let (b, c, d) = (a + 1, a + n as u32 + 1, a + n as u32 + 2);
            [a, b, d, a, d, c]
        };
        let uvs = Some(positions.iter().map(|p| [p[0], p[1]]).collect());
        Geometry { normals: vec![[0.0, 0.0, 1.0]; positions.len()], indices: (0..n * n).flat_map(square).collect(), positions, uvs, more_uvs: Vec::new(), shader: 0, joints: Vec::new(), weights: Vec::new() }
    }

    #[test]
    fn a_bend_is_carried_and_a_scramble_is_seen() {
        let (old, low) = ([sheet(16, |_, _| 0.0)], [sheet(5, |_, _| 0.0)]);
        let bend = |x: f32, y: f32| 0.3 * x * x + 0.1 * y;
        let new = [sheet(16, bend)];
        let (out, fit) = Edit::new(&old, &new).unwrap().carry(&low, &[]);
        assert!(fit.good(), "{fit:?}");
        for p in &out[0].positions {
            assert!((p[2] - bend(p[0], p[1])).abs() < 0.002, "{p:?}");
        }
        assert_eq!(out[0].uvs, low[0].uvs);
        // the same triangles thrown about: what a lower vertex follows says nothing about its neighbours
        let mut other = old.clone();
        for (i, p) in other[0].positions.iter_mut().enumerate() {
            *p = [(i * 7 % 17) as f32 / 16.0, (i * 5 % 13) as f32 / 12.0, (i * 11 % 19) as f32 / 18.0];
        }
        let (_, fit) = Edit::new(&old, &other).unwrap().carry(&low, &[]);
        assert!(!fit.good(), "{fit:?}");
    }

    /// Two parts go apart, and one thin triangle of the lower level has corners on both.
    #[test]
    fn one_long_triangle_is_seen() {
        let part = |n: usize, x: f32, z: f32| {
            let mut g = sheet(n, |_, _| z);
            g.positions.iter_mut().for_each(|p| p[0] += x);
            g
        };
        let low = |bridge: bool| {
            let (mut a, b) = (part(5, 0.0, 0.0), part(5, 1.1, 0.0));
            let n = a.positions.len() as u32;
            a.indices.extend(b.indices.iter().map(|i| i + n));
            a.positions.extend(&b.positions);
            if bridge {
                a.indices.extend([5, n, 2 * n]);
                a.positions.push([1.0, 0.002, 0.0]);
            }
            a.normals = vec![[0.0, 0.0, 1.0]; a.positions.len()];
            a.uvs = Some(vec![[0.0; 2]; a.positions.len()]);
            [a]
        };
        let (old, new) = ([part(16, 0.0, 0.0), part(16, 1.1, 0.0)], [part(16, 0.0, 0.0), part(16, 1.1, 2.0)]);
        let edit = Edit::new(&old, &new).unwrap();
        for bridge in [false, true] {
            let (_, fit) = edit.carry(&low(bridge), &[]);
            assert!(fit.torn <= 0.05 * fit.size && fit.good() != bridge, "{bridge}: {fit:?}");
        }
    }

    /// The search passes by what can't win. It has to find what a look at every triangle finds.
    #[test]
    fn a_spot_is_the_best_of_all_triangles() {
        // sheets close together, each with its own material, the bones in stripes
        let old: Vec<Geometry> = (0..5usize).map(|k| {
            let mut g = sheet(8, |x, y| 0.02 * k as f32 + 0.1 * (5.0 * x).sin() * y);
            g.shader = 63 + k;
            g.joints = (0..g.positions.len()).map(|i| [(i / 20 + 62 * k) as u16; 8]).collect();
            g.weights = vec![[255, 0, 0, 0, 0, 0, 0, 0]; g.positions.len()];
            g
        }).collect();
        let edit = Edit::new(&old, &old).unwrap();
        for i in 0..300usize {
            let p = [(i * 37 % 101) as f64 / 100.0, (i * 53 % 97) as f64 / 100.0, (i * 29 % 89) as f64 / 400.0];
            let (own, shader, n) = ((i % 7 != 0).then_some((i % 70) as u16), 62 + i % 7, unit([0.1, (i % 5) as f64 - 2.0, 1.0]));
            let cost = |k: usize, s: V| {
                let ((g, t), c) = (edit.list[k], edit.was[k]);
                let d = sub(p, add(add(times(c[0], s[0]), times(c[1], s[1])), times(c[2], s[2])));
                let most = (0..3).max_by(|&a, &b| s[a].total_cmp(&s[b])).unwrap();
                let faces = (1.0 - dot(n.unwrap(), normal(&old[g], t, s).unwrap())) / 2.0;
                dot(d, d).sqrt() + ((bone(&old[g], t[most]) != own) as u8 as f64 * 0.05 + (old[g].shader != shader) as u8 as f64 * 0.02 + faces * 0.01) * edit.size
            };
            let least = (0..edit.list.len()).map(|k| cost(k, closest(p, edit.was[k]))).fold(f64::MAX, f64::min);
            let (k, share) = edit.spot(p, own, shader, n).unwrap();
            assert!((cost(k, share) - least).abs() < 1e-9, "{i}: {} {least}", cost(k, share));
        }
    }

    #[test]
    fn the_tree_finds_the_closest_triangle() {
        let g = [sheet(9, |x, y| (7.0 * x).sin() * 0.2 + y * y)];
        let t = places(&g, &corners(&g));
        let tree = Tree::new(&t, |_| [0; 2]);
        for i in 0..200u32 {
            let p = [(i * 37 % 101) as f64 / 80.0, (i * 53 % 97) as f64 / 80.0, (i * 29 % 89) as f64 / 80.0 - 0.2];
            let away = |k: usize| {
                let s = closest(p, t[k]);
                let d = sub(p, add(add(times(t[k][0], s[0]), times(t[k][1], s[1])), times(t[k][2], s[2])));
                dot(d, d).sqrt()
            };
            let least = (0..t.len()).map(away).fold(f64::MAX, f64::min);
            assert!((tree.find(p, &t, |_| 0.0, |_, _| 0.0).unwrap().0 - least).abs() < 1e-12);
        }
    }
}
