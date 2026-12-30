//! Finds where a GTA V car has its number plates, for a body on a stock GTA VI car. The game draws its own plate there and
//! hangs it on a bone, which the donor has at its own bumper. Here the car's own plates and its body say how far that bone
//! has to go. `carwheels.rs` moves it.

use crate::carbody::{cross, dot, long, sub, unit};
use std::collections::HashMap;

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
        triangles.iter().filter_map(move |t| {
            let mut points = t.map(|p| self.see(middle, p)).to_vec();
            for (axis, half) in [(0, HALF[0]), (2, HALF[1])] {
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

/// How far the plate on `hook` has to go at the end that looks `way`. None when the car has nothing there.
fn step(plates: &[Vec<Triangle>], body: &[Triangle], way: f64, hook: &Hook) -> Option<[f64; 3]> {
    let own = plates.iter().filter_map(|p| Some((middle(p, way, hook)?, p))).max_by(|a, b| (a.0[1] * way).total_cmp(&(b.0[1] * way)));
    let (at, depth) = match own {
        Some((at, piece)) => {
            let face = hook.depths(at, piece).fold(0.0, f64::max);
            (at, hook.depths(at, body).filter(|d| *d < face + OVER).fold(face, f64::max))
        }
        // the donor's place, on the outside of the body
        None => (hook.at, hook.depths(hook.at, body).filter(|d| d.abs() < NEAR).reduce(f64::max)?),
    };
    Some(std::array::from_fn(|k| at[k] + (depth + GAP) * hook.axes[1][k] - hook.at[k]))
}

/// How far each of the donor's plates has to go, in the order of `ENDS`. `plates` are the triangles of the car's own ones,
/// and `body` is all that is drawn of it, both in the donor's place. None is for an end without a bone for a plate, and
/// for one where the car has nothing to put it on.
pub(crate) fn steps(plates: &[Triangle], body: &[Triangle], hooks: &[Option<Hook>; 2]) -> [Option<[f64; 3]>; 2] {
    let plates = pieces(plates);
    std::array::from_fn(|i| step(&plates, body, WAYS[i], hooks[i].as_ref()?))
}

#[cfg(test)]
mod tests {
    use super::*;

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
