//! Finds where a GTA V car has its number plates, for a body on a stock GTA VI car. The game draws its own plate there and
//! hangs it on a bone, which the donor has at its own bumper. Here the car's own plates and its body say how far that bone
//! has to go. `carwheels.rs` moves it.

use crate::carbody::{cross, dot, long, sub, unit};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(crate) type Triangle = [[f64; 3]; 3];

/// What the ends of a car are called, in the order used here.
pub(crate) const ENDS: [&str; 2] = ["rear", "front"];
/// Which way each end looks.
const WAYS: [f64; 2] = [-1.0, 1.0];

/// Half the width and half the height of the game's plate, in metres.
const HALF: [f64; 2] = [0.1525, 0.0765];
/// What is left between the plate and what is behind it, in metres.
const GAP: f64 = 0.002;
/// What stands out further than this in front of the car's own plate is not behind the plate, in metres.
const OVER: f64 = 0.03;
/// The width and the height a plate of the car can have, in metres.
const WIDE: [f64; 2] = [0.12, 0.65];
const HIGH: [f64; 2] = [0.05, 0.4];
/// How far a plate may look to the side, compared with the game's. It keeps the turn of its bone.
const ASKEW: f64 = 15.0;
/// How far a plate can go on a car without one of its own at that end, and on one with it, in metres.
const NEAR: f64 = 0.6;
const FAR: f64 = 1.5;
/// On a bike without a plate, one that goes further in than this from the donor's place would sit in the rear wheel: it
/// goes under the tail. That is looked for this far up from there, in metres.
const TUCKED: f64 = 0.1;
const TAIL: f64 = 0.45;
/// Half the width and half the height of the strips the tail is looked for in, and what counts as its end, in metres.
const STRIP: [f64; 2] = [0.1, 0.005];
const TIP: f64 = 0.04;
/// How far in from the tail's end and how far under it a lamp is still a tail lamp, which the plate must not cover.
const LAMP: [f64; 2] = [0.25, 0.15];

/// A part no larger than this that has a plate's place in it is a plate or a plate holder. As it lies in the car: its width,
/// how far it reaches along the car, and its height, in metres.
const HOLDER: [f64; 3] = [0.65, 0.4, 0.4];
/// How far outside such a part the middle of the plate can be, in metres.
const BESIDE: f64 = 0.05;

/// A bone the game hangs a plate on: its place, and its axes along the plate, out of it and up.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hook {
    pub at: [f64; 3],
    pub axes: [[f64; 3]; 3],
}

impl Hook {
    /// The point as seen from the plate at `middle`: along it, out of it and up.
    fn see(&self, middle: [f64; 3], p: [f64; 3]) -> [f64; 3] {
        self.axes.map(|a| dot(a, sub(p, middle)))
    }

    /// How far out each of `triangles` comes in front of a plate at `middle`, for those that are behind or in front of it.
    fn depths<'a>(&'a self, middle: [f64; 3], triangles: &'a [Triangle]) -> impl Iterator<Item = f64> + 'a {
        self.within(middle, HALF, triangles)
    }

    /// `depths` for a plate of another size, given as half its width and half its height.
    fn within<'a>(&'a self, middle: [f64; 3], size: [f64; 2], triangles: &'a [Triangle]) -> impl Iterator<Item = f64> + 'a {
        triangles.iter().filter_map(move |t| {
            let mut points = t.map(|p| self.see(middle, p)).to_vec();
            for (axis, half) in [(0, size[0]), (2, size[1])] {
                for way in [1.0, -1.0] {
                    points = clip(&points, |p| half - way * p[axis]);
                }
            }
            points.iter().map(|p| p[1]).reduce(f64::max)
        })
    }
}

/// The part of a polygon where `inside` is 0 or more.
fn clip(points: &[[f64; 3]], inside: impl Fn(&[f64; 3]) -> f64) -> Vec<[f64; 3]> {
    let mut out = Vec::with_capacity(points.len() + 1);
    for (i, p) in points.iter().enumerate() {
        let q = &points[(i + 1) % points.len()];
        let (a, b) = (inside(p), inside(q));
        if a >= 0.0 {
            out.push(*p);
        }
        if (a >= 0.0) != (b >= 0.0) {
            let part = a / (a - b);
            out.push(std::array::from_fn(|k| p[k] + part * (q[k] - p[k])));
        }
    }
    out
}

/// For every triangle a number of the piece it is in: those that hang together have the same one. Corners at one place
/// are one corner, whatever else they have.
pub(crate) fn joined(triangles: impl Iterator<Item = Triangle>) -> Vec<usize> {
    fn top(of: &mut [usize], mut i: usize) -> usize {
        while of[i] != i {
            of[i] = of[of[i]];
            i = of[i];
        }
        i
    }
    let (mut known, mut of) = (HashMap::new(), Vec::new());
    let mut first = Vec::new();
    for t in triangles {
        let corners = t.map(|p| {
            *known.entry(p.map(|c| (c * 1e4).round() as i64)).or_insert_with(|| {
                of.push(of.len());
                of.len() - 1
            })
        });
        let to = top(&mut of, corners[0]);
        for c in &corners[1..] {
            let from = top(&mut of, *c);
            of[from] = to;
        }
        first.push(corners[0]);
    }
    first.into_iter().map(|c| top(&mut of, c)).collect()
}

/// The triangles in pieces that hang together.
fn pieces(triangles: &[Triangle]) -> Vec<Vec<Triangle>> {
    let (mut place, mut out) = (HashMap::new(), Vec::<Vec<Triangle>>::new());
    for (t, piece) in triangles.iter().zip(joined(triangles.iter().copied())) {
        let k = *place.entry(piece).or_insert_with(|| {
            out.push(Vec::new());
            out.len() - 1
        });
        out[k].push(*t);
    }
    out
}

/// The middle of a plate of the car at the end that looks `way`, when the game's plate can take its place.
fn middle(piece: &[Triangle], way: f64, hook: &Hook) -> Option<[f64; 3]> {
    // some plates have their triangles the wrong way round, and some have a back too
    let mut face = [0.0; 3];
    for [a, b, c] in piece {
        let n = cross(sub(*b, *a), sub(*c, *a));
        let sign = if n[1] * way < 0.0 { -1.0 } else { 1.0 };
        face = std::array::from_fn(|k| face[k] + sign * n[k]);
    }
    let out = unit(face)?;
    let along = unit(cross(out, [0.0, 0.0, 1.0]))?;
    let up = cross(along, out);
    let [x, y, z] = [along, out, up].map(|axis| {
        let list = || piece.iter().flatten().map(|p| dot(axis, *p));
        (list().fold(f64::MAX, f64::min), list().fold(f64::MIN, f64::max))
    });
    let side = |n: [f64; 3]| n[0].atan2(n[1] * way).to_degrees();
    let fits = |(low, high): (f64, f64), [least, most]: [f64; 2]| (least..=most).contains(&(high - low));
    if !fits(x, WIDE) || !fits(z, HIGH) || (side(out) - side(hook.axes[1])).abs() > ASKEW {
        return None;
    }
    let (x, z) = ((x.0 + x.1) / 2.0, (z.0 + z.1) / 2.0);
    // on its outer face
    let at: [f64; 3] = std::array::from_fn(|k| x * along[k] + y.1 * out[k] + z * up[k]);
    (at[1] * way > 0.0 && long(sub(at, hook.at)) < FAR).then_some(at)
}

/// The place right under the tail of a bike and its lamps, and how far out its tip is from there. None when it has no tail
/// there.
fn tail(body: &[Triangle], lamps: &[Triangle], hook: &Hook) -> Option<([f64; 3], f64)> {
    let up = |by: f64| -> [f64; 3] { std::array::from_fn(|k| hook.at[k] + by * hook.axes[2][k]) };
    let strips: Vec<_> = (0..(TAIL / (2.0 * STRIP[1])) as usize)
        .map(|i| i as f64 * 2.0 * STRIP[1])
        .filter_map(|by| Some((by, hook.within(up(by), STRIP, body).filter(|d| d.abs() < NEAR).reduce(f64::max)?)))
        .collect();
    let tip = strips.iter().map(|s| s.1).reduce(f64::max)?;
    let low = strips.iter().find(|s| s.1 > tip - TIP)?.0;
    let low = low - STRIP[1];
    // the lowest point of the tail lamps, seen from right behind
    let lamp = lamps.iter().flat_map(|t| {
        let mut points = t.map(|p| hook.see(hook.at, p)).to_vec();
        for side in [1.0, -1.0] {
            points = clip(&points, |p| HALF[0] - side * p[0]);
        }
        points = clip(&points, |p| p[1] - (tip - LAMP[0]));
        clip(&points, |p| p[2] - (low - LAMP[1]))
    });
    let lamp = lamp.map(|p| (0..3).map(|k| p[k] * hook.axes[k][2]).sum::<f64>()).reduce(f64::min);
    // the plate's upper edge stays under that, and it can lean
    let clear = lamp.map_or(low, |z| (z - (tip + GAP) * hook.axes[1][2]) / hook.axes[2][2]);
    Some((up(low.min(clear) - GAP - HALF[1]), tip))
}

/// How far the plate on `hook` has to go at the end that looks `way`. None when the car has nothing there.
fn step(plates: &[Vec<Triangle>], body: &[Triangle], way: f64, hook: &Hook, bike: Option<&[Triangle]>) -> Option<[f64; 3]> {
    let own = plates.iter().filter_map(|p| Some((middle(p, way, hook)?, p))).max_by(|a, b| (a.0[1] * way).total_cmp(&(b.0[1] * way)));
    let (at, depth) = match own {
        Some((at, piece)) => {
            let face = hook.depths(at, piece).fold(0.0, f64::max);
            (at, hook.depths(at, body).filter(|d| *d < face + OVER).fold(face, f64::max))
        }
        // the donor's place, on the outside of the body
        None => {
            let there = hook.depths(hook.at, body).filter(|d| d.abs() < NEAR).reduce(f64::max).map(|d| (hook.at, d));
            let tucked = |t: &([f64; 3], f64)| there.is_none_or(|(_, d)| d < -TUCKED && t.1 > d);
            bike.and_then(|lamps| tail(body, lamps, hook)).filter(tucked).or(there)?
        }
    };
    Some(std::array::from_fn(|k| at[k] + (depth + GAP) * hook.axes[1][k] - hook.at[k]))
}

/// How far each of the donor's plates has to go, in the order of `ENDS`. `plates` are the triangles of the car's own ones,
/// and `body` is all that is drawn of it, both in the donor's place. None is for an end without a bone for a plate, and
/// for one where the car has nothing to put it on. A bike comes with the triangles of its lamps.
pub(crate) fn steps(plates: &[Triangle], body: &[Triangle], hooks: &[Option<Hook>; 2], bike: Option<&[Triangle]>) -> [Option<[f64; 3]>; 2] {
    let plates = pieces(plates);
    std::array::from_fn(|i| step(&plates, body, WAYS[i], hooks[i].as_ref()?, bike))
}

/// The extra parts that are number plates or plate holders, without the ones the game's plates go on. GTA V only shows one of
/// them at each end. `plates` are the car's own plates by the extra part they are on, and `parts` is all of each extra part.
pub(crate) fn spare<'a>(plates: &BTreeMap<Option<&'a str>, Vec<Triangle>>, parts: &BTreeMap<&'a str, Vec<Triangle>>, hooks: &[Option<Hook>; 2]) -> BTreeSet<&'a str> {
    let all: Vec<(Option<&str>, Vec<Triangle>)> = plates.iter().flat_map(|(&on, p)| pieces(p).into_iter().map(move |p| (on, p))).collect();
    let taken = [0, 1].map(|i| {
        let ends = all.iter().filter_map(|(on, p)| Some((*on, middle(p, WAYS[i], hooks[i].as_ref()?)?[1] * WAYS[i])));
        ends.max_by(|a, b| a.1.total_cmp(&b.1)).and_then(|e| e.0)
    });
    let around = |t: &[Triangle]| -> [(f64, f64); 3] {
        std::array::from_fn(|k| t.iter().flatten().fold((f64::MAX, f64::MIN), |(low, high), p| (low.min(p[k]), high.max(p[k]))))
    };
    let places: Vec<[f64; 3]> = all.iter().filter(|p| p.0.is_some()).map(|p| around(&p.1).map(|(low, high)| (low + high) / 2.0)).collect();
    let holds = |t: &[Triangle]| {
        let size = around(t);
        (0..3).all(|k| size[k].1 - size[k].0 <= HOLDER[k]) && places.iter().any(|p| (0..3).all(|k| (size[k].0 - BESIDE..=size[k].1 + BESIDE).contains(&p[k])))
    };
    parts.iter().filter(|(name, t)| !taken.contains(&Some(**name)) && holds(t)).map(|(name, _)| *name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(plates: &[Triangle], body: &[Triangle], hooks: &[Option<Hook>; 2]) -> [Option<[f64; 3]>; 2] {
        super::steps(plates, body, hooks, None)
    }

    /// A rectangle in front of or behind the car, its lower edge at `low` and its upper one at `high`, each as y and z.
    fn sheet(x: [f64; 2], low: [f64; 2], high: [f64; 2]) -> [Triangle; 2] {
        let [a, b, c, d] = [(x[0], low), (x[1], low), (x[1], high), (x[0], high)].map(|(x, [y, z])| [x, y, z]);
        [[a, b, c], [a, c, d]]
    }

    fn hook(y: f64, z: f64, tilt: f64) -> Hook {
        let (s, c) = tilt.to_radians().sin_cos();
        let way = y.signum();
        Hook { at: [0.0, y, z], axes: [[-way, 0.0, 0.0], [0.0, way * c, s], [0.0, -way * s, c]] }
    }

    fn close(a: Option<[f64; 3]>, b: [f64; 3]) {
        let a = a.unwrap();
        assert!(long(sub(a, b)) < 1e-6, "{a:?} is not {b:?}");
    }

    #[test]
    fn a_plate_goes_where_the_car_has_its_own() {
        let hooks = [Some(hook(-2.4, 0.1, 0.0)), Some(hook(2.25, -0.1, 0.0))];
        let mut plates = sheet([-0.16, 0.18], [-2.2, -0.1], [-2.2, 0.06]).to_vec();
        plates.extend(sheet([-0.15, 0.15], [2.1, -0.2], [2.1, -0.05]));
        let [rear, front] = steps(&plates, &[], &hooks);
        close(rear, [0.01, 0.2 - GAP, -0.12]);
        close(front, [0.0, -0.15 + GAP, -0.025]);
        // the other way round and with a back, it is the same plate
        let mut both = plates.clone();
        both.extend(plates.iter().map(|&[a, b, c]| [a, c, b]));
        assert_eq!(steps(&both, &[], &hooks), [rear, front]);
        // a car with a bone at one end only
        assert_eq!(steps(&plates, &[], &[hooks[0], None]), [rear, None]);
        // of two plates at one end the outer one counts
        plates.extend(sheet([-0.16, 0.16], [-2.3, 0.2], [-2.3, 0.36]));
        close(steps(&plates, &[], &hooks)[0], [0.0, 0.1 - GAP, 0.18]);
    }

    #[test]
    fn only_the_holder_with_the_plate_on_it_stays() {
        let hooks = [Some(hook(-2.4, 0.1, 0.0)), Some(hook(2.25, -0.1, 0.0))];
        let flat = |x: [f64; 2], y: f64, z: [f64; 2]| sheet(x, [y, z[0]], [y, z[1]]).to_vec();
        // two at the back, the outer one counts. At the front one is on the side and looks away too far for the game's plate
        let (inner, outer) = (flat([-0.15, 0.15], -2.2, [0.0, 0.15]), flat([-0.15, 0.15], -2.25, [0.05, 0.2]));
        let turned: Vec<Triangle> = flat([-0.76, -0.47], 0.0, [0.03, 0.19]).iter().map(|t| t.map(|[x, _, z]| [x, 2.4 + 0.48 * x, z])).collect();
        let plates: BTreeMap<_, _> = [(Some("extra_1"), inner.clone()), (Some("extra_2"), outer.clone()), (Some("extra_3"), turned.clone())].into();
        let mut held = turned.clone();
        held.extend(flat([-0.77, -0.45], 2.02, [0.01, 0.21]));
        let parts: BTreeMap<_, _> = [
            ("extra_1", inner), ("extra_2", outer.clone()), ("extra_3", held),
            // a wider holder without a plate for each of them
            ("extra_4", flat([-0.84, -0.36], 2.1, [0.04, 0.18])), ("extra_5", flat([-0.26, 0.26], -2.22, [0.06, 0.17])),
            // a badge, and a bumper
            ("extra_6", flat([-0.49, -0.3], -2.16, [0.28, 0.33])), ("extra_7", flat([-0.9, 0.9], -2.2, [-0.2, 0.3])),
        ].into();
        assert!(spare(&plates, &parts, &hooks).into_iter().eq(["extra_1", "extra_3", "extra_4", "extra_5"]));
        // a stock car without a place for plates has the game's on none of them
        assert!(spare(&plates, &parts, &[None; 2]).contains("extra_2"));
        // the car's plate is not on an extra part, so nothing says what these are
        assert!(spare(&[(None, outer)].into(), &parts, &hooks).is_empty());
        assert!(spare(&BTreeMap::new(), &[("extra_1", Vec::new())].into(), &hooks).is_empty());
    }

    #[test]
    fn the_body_does_not_cover_the_plate() {
        let hooks = [Some(hook(-2.4, 0.0, 0.0)), None];
        let plates = sheet([-0.15, 0.15], [-2.2, -0.075], [-2.2, 0.075]);
        let rear = |body: &[Triangle]| steps(&plates, body, &hooks)[0];
        // 1 cm in front of it
        close(rear(&sheet([-1.0, 1.0], [-2.21, -1.0], [-2.21, 1.0])), [0.0, 0.19 - GAP, 0.0]);
        // behind it, next to it, and a tow bar far in front of it
        for (x, y) in [([-1.0, 1.0], -2.1), ([0.2, 1.0], -2.21), ([-0.1, 0.1], -2.4)] {
            close(rear(&sheet(x, [y, -1.0], [y, 1.0])), [0.0, 0.2 - GAP, 0.0]);
        }
        // a sheet that leans out counts up to the edge of the plate
        close(rear(&sheet([-1.0, 1.0], [-2.1, -1.0], [-2.3, 1.0])), [0.0, 0.2 - GAP - 0.1 * HALF[1], 0.0]);
    }

    /// The plate keeps the turn of its bone, so one that leans more than the car's stands off by what its edge needs.
    #[test]
    fn a_leaning_plate_stays_out_of_the_body() {
        let lean = hook(-2.4, 0.0, 12.0);
        let plates = sheet([-0.1525, 0.1525], [-2.2, -0.1], [-2.2, 0.1]);
        let by = steps(&plates, &sheet([-1.0, 1.0], [-2.2, -1.0], [-2.2, 1.0]), &[Some(lean), None])[0].unwrap();
        let at: [f64; 3] = std::array::from_fn(|k| lean.at[k] + by[k]);
        let edges = [-HALF[1], HALF[1]].map(|h| at[1] + h * lean.axes[2][1]);
        // the edge that is further in is just out of the body
        let inner = edges.into_iter().fold(f64::MIN, f64::max);
        assert!((-2.2 - 1.1 * GAP..-2.2 - 0.9 * GAP).contains(&inner), "{edges:?}");
    }

    #[test]
    fn a_car_without_a_plate_gets_it_on_its_body() {
        let hooks = [None, Some(hook(2.25, -0.1, 0.0))];
        let front = |plates: &[Triangle], body: &[Triangle]| steps(plates, body, &hooks)[1];
        let mut body = sheet([-1.0, 1.0], [2.05, -1.0], [2.05, 1.0]).to_vec();
        body.extend(sheet([-1.0, 1.0], [1.8, -1.0], [1.8, 1.0]));
        close(front(&[], &body), [0.0, -0.2 + GAP, 0.0]);
        // nothing is there, or only the other end of the car
        assert_eq!(front(&[], &[]), None);
        assert_eq!(front(&[], &sheet([-1.0, 1.0], [-2.0, -1.0], [-2.0, 1.0])), None);
        // one that looks to the side, a badge and a whole bumper are no plates
        let turned = [[[-0.7, 2.0, -0.1], [-0.45, 2.12, -0.1], [-0.45, 2.12, 0.05]], [[-0.7, 2.0, -0.1], [-0.45, 2.12, 0.05], [-0.7, 2.0, 0.05]]];
        let badge = sheet([-0.04, 0.04], [2.2, -0.04], [2.2, 0.04]);
        let bumper = sheet([-0.9, 0.9], [2.2, -0.1], [2.2, 0.1]);
        for plates in [turned, badge, bumper] {
            close(front(&plates, &body), [0.0, -0.2 + GAP, 0.0]);
        }
    }

    /// The rear wheel is not in `body`, so what is behind the donor's place on a bike can be deep in it.
    #[test]
    fn a_bike_without_a_plate_gets_it_under_its_tail() {
        let hooks = [Some(hook(-0.9, 0.1, 0.0)), None];
        let rear = |body: &[Triangle], bike: bool| super::steps(&[], body, &hooks, bike.then_some(&[]))[0];
        // a sheet in front of the wheel, and a tail above it that ends at 0.35
        let frame = sheet([-0.1, 0.1], [-0.6, -0.3], [-0.6, 0.3]).to_vec();
        let mut body = frame.clone();
        body.extend(sheet([-0.1, 0.1], [-0.85, 0.35], [-0.8, 0.45]));
        let by = rear(&body, true).unwrap();
        // just under the tail and as far out as its tip
        assert!((0.35 - 0.1 - HALF[1] - 0.02..=0.35 - 0.1 - HALF[1]).contains(&by[2]), "{by:?}");
        assert!((0.05 - 2.0 * GAP..0.06).contains(&by[1]), "{by:?}");
        // a tail lamp further in stays free, and lamps lower down, further in or on the side don't matter
        let lit = |lamps: &[Triangle], hook: Hook| super::steps(&[], &body, &[Some(hook), None], Some(lamps))[0].unwrap();
        let lamp = sheet([-0.03, 0.03], [-0.72, 0.27], [-0.75, 0.35]);
        close(Some(lit(&lamp, hooks[0].unwrap())), [0.0, by[1], 0.27 - 0.1 - HALF[1] - GAP]);
        let mut others = sheet([-0.03, 0.03], [-0.8, -0.1], [-0.8, 0.0]).to_vec();
        others.extend(sheet([-0.03, 0.03], [0.7, 0.27], [0.7, 0.3]));
        others.extend(sheet([0.2, 0.3], [-0.75, 0.27], [-0.75, 0.3]));
        close(Some(lit(&others, hooks[0].unwrap())), by);
        // the upper edge of a leaning one is under the lamp too
        let lean = hook(-0.9, 0.1, 20.0);
        let new = lit(&lamp, lean);
        let edge = lean.at[2] + new[2] + HALF[1] * lean.axes[2][2];
        assert!((0.26..0.27).contains(&edge), "{edge}");
        // a car keeps the height of its donor's, and so does a bike with its body right there or nothing further out
        close(rear(&body, false), [0.0, 0.3 - GAP, 0.0]);
        close(rear(&frame, true), [0.0, 0.3 - GAP, 0.0]);
        body.extend(sheet([-0.1, 0.1], [-0.82, 0.0], [-0.82, 0.2]));
        close(rear(&body, true), [0.0, 0.08 - GAP, 0.0]);
        // a tail is enough, and without anything the plate stays
        assert!(rear(&sheet([-0.1, 0.1], [-0.85, 0.35], [-0.8, 0.45]), true).is_some());
        assert_eq!(rear(&[], true), None);
    }

    #[test]
    fn pieces_hang_together_by_their_corners() {
        let (a, b) = (sheet([0.0, 1.0], [0.0, 0.0], [0.0, 1.0]), sheet([2.0, 3.0], [0.0, 0.0], [0.0, 1.0]));
        let list = [a[0], b[0], a[1], b[1]];
        assert_eq!(pieces(&list), [a.to_vec(), b.to_vec()]);
        // a third one between them makes them one
        let bridge = [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 0.0, 1.0]];
        assert_eq!(pieces(&[&list[..], &[bridge]].concat()).len(), 1);
        assert!(pieces(&[]).is_empty());
    }
}
