//! The rooms of a map mod, where their lamps hang, and a spot on its floor to go to.

use crate::groundcut::{Budget, COLUMN, CellMap, CellSet, Cells, FLOOR, Face, HOLDS, LAYER, area, box_of, large, look, slot};
use crate::place::Box3;
use anyhow::{Result, ensure};
use std::collections::VecDeque;

/// Collision this far past what the mod shows still counts.
const PAST: f32 = 3.0;
/// The cells above a floor that have no wall in them where you can stand, and the ones with nothing flat in them.
const BODY: std::ops::Range<i32> = 4..8;
const HEAD: std::ops::Range<i32> = 3..8;
/// A ceiling is 2 to 8 m above the floor.
const CEILINGS: std::ops::Range<i32> = 8..33;
/// The steps up and down that you can walk, the nearest first: half a metre at most.
const STEPS: [i32; 5] = [0, 1, -1, 2, -2];
const SIDES: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];
/// A room has at least this many cells, 4 square metres. At most this part of its edge has no wall, and the mod shows a
/// floor in at least this part of it. A hollow in a wall or under a house has none.
const SMALLEST: usize = 16;
const MOST_OPEN: f32 = 0.3;
const SHOWN: f32 = 0.5;
/// A lamp lights what is this many cells of walking away. It hangs this many from a wall when it can.
const LIT: i32 = 10;
const FROM_WALL: i32 = 2;
/// Up to this steep, what the mod shows is a bank and no wall. What holds you is less steep, and the two are never quite the
/// same.
const STEEP: f32 = 0.3;
/// The most parts of triangles to look at, and the most cells and blocks of cells to keep.
const MOST: usize = 400_000_000;
const MOST_SLOTS: usize = 30_000_000;

type Cell = [i32; 3];

fn middle<'a>(l: impl Iterator<Item = &'a Cell>) -> [f64; 3] {
    let (n, sum) = l.fold((0.0, [0.0; 3]), |(n, s): (f64, [f64; 3]), c| (n + 1.0, std::array::from_fn(|k| s[k] + f64::from(c[k]))));
    sum.map(|s| s / n)
}

fn up(c: Cell, by: i32) -> Cell {
    [c[0], c[1], c[2] + by]
}

/// What a map mod shows and what holds you, in cells.
pub struct Shape {
    /// of all it shows
    around: Box3,
    /// it is only a part of the map, and what the mod shows past `around` does not count
    part: bool,
    /// what holds you, with its highest point in the cell
    held: CellMap<Cell, f32>,
    /// The ground that did not go in.
    cut: Cells,
    /// what faces down, with its lowest point
    over: CellMap<Cell, f32>,
    /// what faces up, and all of it that is not see-through
    floors: Cells,
    flat: Cells,
    /// those and what is steeper, up to a wall: a bank holds you too
    drawn: Cells,
    walls: Cells,
    budget: Budget,
}

impl Shape {
    pub fn new(around: Box3) -> Self {
        Shape { around, part: false, held: CellMap::default(), cut: Cells::default(), over: CellMap::default(), floors: Cells::default(), flat: Cells::default(), drawn: Cells::default(), walls: Cells::default(), budget: Budget::new(MOST) }
    }

    /// For the part of a map in `around`.
    pub fn part(around: Box3) -> Self {
        Shape { part: true, ..Shape::new(around) }
    }

    /// Adds some collision.
    pub fn hold(&mut self, f: &Face) -> Result<()> {
        if area(f).1.abs() < HOLDS {
            return Ok(());
        }
        let Shape { around: (low, high), held, budget, .. } = self;
        let out = |b: &Box3| (0..3).any(|k| b.1[k] < low[k] - PAST || b.0[k] > high[k] + PAST);
        look(f, COLUMN / 2.0, budget, |f| out(&box_of(f)), |p, _| {
            if !out(&(p, p)) {
                let z = held.entry(slot(p)).or_insert(p[2]);
                *z = z.max(p[2]);
            }
        })?;
        self.fits()
    }

    /// Adds some collision that did not go in, or all of it. Only `bare` asks for it.
    pub fn leave_out(&mut self, f: &Face) -> Result<()> {
        if area(f).1.abs() < HOLDS {
            return Ok(());
        }
        let Shape { around: (low, high), cut, budget, .. } = self;
        let out = |b: &Box3| (0..3).any(|k| b.1[k] < low[k] - PAST || b.0[k] > high[k] + PAST);
        look(f, COLUMN / 2.0, budget, |f| out(&box_of(f)), |p, _| {
            if !out(&(p, p)) {
                cut.insert(slot(p));
            }
        })?;
        self.fits()
    }

    /// Adds something the mod shows. `clear` is for glass and what is left out: it can be a wall or a floor, but
    /// no ceiling.
    pub fn show(&mut self, f: &Face, clear: bool) -> Result<()> {
        let (size, n) = area(f);
        if size == 0.0 {
            return Ok(());
        }
        let Shape { around: (low, high), part, over, floors, flat, drawn, walls, budget, .. } = self;
        let out = |b: &Box3| *part && (0..3).any(|k| b.1[k] < low[k] - PAST || b.0[k] > high[k] + PAST);
        look(f, COLUMN / 2.0, budget, |f| out(&box_of(f)), |p, _| {
            if out(&(p, p)) {
                return;
            }
            let c = slot(p);
            if n > STEEP && !clear {
                drawn.insert(c);
            }
            if n.abs() <= FLOOR {
                walls.insert(c);
            } else if n > 0.0 {
                floors.insert(c);
                if !clear {
                    flat.insert(c);
                }
            } else if !clear {
                let z = over.entry(c).or_insert(p[2]);
                *z = z.min(p[2]);
            }
        })?;
        self.fits()
    }

    fn fits(&self) -> Result<()> {
        ensure!(self.held.len() + self.cut.blocks() + self.over.len() + self.floors.blocks() + self.flat.blocks() + self.drawn.blocks() + self.walls.blocks() <= MOST_SLOTS, large());
        Ok(())
    }

    /// Square metres of what holds you, seen from above, and how much of it shows nothing at that height or over it.
    pub fn unseen(&self) -> [f32; 2] {
        fn tops(l: impl Iterator<Item = Cell>) -> CellMap<[i32; 2], i32> {
            let mut out = CellMap::default();
            for c in l {
                let z = out.entry([c[0], c[1]]).or_insert(c[2]);
                *z = (*z).max(c[2]);
            }
            out
        }
        let shown = tops(self.drawn.iter());
        let held = tops(self.held.keys().copied());
        // the ground of a step or a kerb can be a little higher than what is drawn
        let unseen = held.iter().filter(|(c, z)| shown.get(*c).is_none_or(|s| *s < **z - 2)).count();
        [held.len(), unseen].map(|n| n as f32 * COLUMN * COLUMN)
    }

    /// The cells of ground that shows nothing.
    pub fn bare(&self) -> Cells {
        crate::plainground::bare(&self.held, &self.cut, &self.drawn)
    }

    /// Adds a plain surface over ground. It is no floor of the mod, so it makes no room of a hollow under a house.
    pub fn cover(&mut self, f: &Face) -> Result<()> {
        let Shape { flat, drawn, budget, .. } = self;
        look(f, COLUMN / 2.0, budget, |_| false, |p, _| {
            flat.insert(slot(p));
            drawn.insert(slot(p));
        })?;
        self.fits()
    }

    fn solid(&self, c: &Cell) -> bool {
        self.held.contains_key(c) || self.flat.contains(c) || self.over.contains_key(c)
    }

    /// Is a wall at the height of your body in the column of `c`?
    fn wall(&self, c: Cell) -> bool {
        BODY.clone().any(|k| self.walls.contains(&up(c, k)))
    }

    /// Finds the rooms.
    pub fn rooms(&self) -> Rooms<'_> {
        let stand = |c: &Cell| !self.held.contains_key(&up(*c, 1)) && !self.wall(*c) && !HEAD.clone().any(|k| self.solid(&up(*c, k)));
        let ceiling = |c: Cell| CEILINGS.clone().find_map(|k| self.over.get(&up(c, k)).copied());
        // a list first, so that the map has its size from the start: in the order of another map it fills up badly
        let walk: Vec<_> = self.held.keys().filter(|c| stand(c)).map(|c| (*c, ceiling(*c))).collect();
        let walk = walk.into_iter().collect();
        let mut out = Rooms { shape: self, walk, rooms: Vec::new() };
        let mut covered: Vec<Cell> = out.walk.iter().filter(|x| x.1.is_some()).map(|x| *x.0).collect();
        covered.sort_unstable();
        let mut seen = CellSet::default();
        for c in covered {
            if !seen.insert(c) {
                continue;
            }
            let (mut room, mut i, mut open, mut wall) = (vec![c], 0, 0, 0);
            while let Some(&c) = room.get(i) {
                i += 1;
                for n in out.beside(c) {
                    match n {
                        Beside::Wall => wall += 1,
                        Beside::Cell(n) if out.walk[&n].is_some() => {
                            if seen.insert(n) {
                                room.push(n);
                            }
                        }
                        _ => open += 1,
                    }
                }
            }
            let shown = room.iter().filter(|c| (-1..=1).any(|k| self.floors.contains(&up(**c, k)))).count();
            if room.len() >= SMALLEST && open as f32 <= MOST_OPEN * (open + wall) as f32 && shown as f32 >= SHOWN * room.len() as f32 {
                room.sort_unstable();
                out.rooms.push(room);
            }
        }
        // the largest first
        out.rooms.sort_by_key(|r| std::cmp::Reverse(r.len()));
        out
    }
}

/// What is next to a cell you can stand in.
enum Beside {
    Cell(Cell),
    Wall,
    Nothing,
}

pub struct Rooms<'s> {
    shape: &'s Shape,
    /// where you can stand, and the ceiling above it
    walk: CellMap<Cell, Option<f32>>,
    rooms: Vec<Vec<Cell>>,
}

impl Rooms<'_> {
    /// The cell you get to in the column of `c`.
    fn level(&self, c: Cell) -> Option<Cell> {
        STEPS.into_iter().map(|k| up(c, k)).find(|c| self.walk.contains_key(c))
    }

    fn beside(&self, c: Cell) -> [Beside; 4] {
        SIDES.map(|[x, y]| {
            let n = [c[0] + x, c[1] + y, c[2]];
            match self.level(n) {
                Some(n) => Beside::Cell(n),
                None if self.shape.wall(n) => Beside::Wall,
                None => Beside::Nothing,
            }
        })
    }

    /// The cells of `room` at most `most` steps from one of `from`, with how many.
    fn spread(&self, from: &[Cell], most: i32, room: &CellSet<Cell>) -> CellMap<Cell, i32> {
        let mut out: CellMap<Cell, i32> = from.iter().map(|c| (*c, 0)).collect();
        let mut todo: VecDeque<Cell> = from.iter().copied().collect();
        while let Some(c) = todo.pop_front() {
            let d = out[&c];
            if d == most {
                continue;
            }
            for n in self.beside(c) {
                match n {
                    Beside::Cell(n) if room.contains(&n) && !out.contains_key(&n) => {
                        out.insert(n, d + 1);
                        todo.push_back(n);
                    }
                    _ => {}
                }
            }
        }
        out
    }

    /// Where to hang a lamp in what the lamps at `had` don't light. The first one of each room comes first.
    pub fn lamps(&self, had: &[[f32; 3]]) -> Vec<[f32; 3]> {
        let mut out = Vec::new();
        for l in &self.rooms {
            let room: CellSet<Cell> = l.iter().copied().collect();
            // the floor under a lamp can have a table on it
            let under = |p: &[f32; 3]| {
                let c = slot(*p);
                let far = |r: &Cell| (r[0] - c[0]).abs().max((r[1] - c[1]).abs());
                l.iter().filter(|r| far(r) <= 2 && (1..=CEILINGS.end).contains(&(c[2] - r[2]))).min_by_key(|r| (far(r), c[2] - r[2])).copied()
            };
            let had: Vec<Cell> = had.iter().filter_map(under).collect();
            let mut lit: CellSet<Cell> = self.spread(&had, LIT, &room).into_keys().collect();
            let mut n = usize::from(!had.is_empty());
            let inside = |b: &Beside| matches!(b, Beside::Cell(c) if room.contains(c));
            let edge: Vec<Cell> = l.iter().filter(|c| !self.beside(**c).iter().all(inside)).copied().collect();
            let from_wall = self.spread(&edge, 2 * FROM_WALL, &room);
            let from_wall = |c: &Cell| from_wall.get(c).copied().unwrap_or(2 * FROM_WALL + 1);
            let mut best = l.clone();
            best.sort_by_key(|c| -from_wall(c));
            for c in best {
                if lit.contains(&c) || n > 0 && from_wall(&c) < FROM_WALL {
                    continue;
                }
                let Some(z) = self.walk[&c] else { continue };
                out.push((n, [(c[0] as f32 + 0.5) * COLUMN, (c[1] as f32 + 0.5) * COLUMN, z]));
                lit.extend(self.spread(&[c], LIT, &room).into_keys());
                n += 1;
            }
        }
        out.sort_by_key(|x| x.0);
        out.into_iter().map(|x| x.1).collect()
    }

    /// A spot on the map's floor with nothing of the map above it, near the middle of its largest room. A teleport that
    /// looks for the ground from above ends there too. It is in whole metres, a little above the floor. Floor that the
    /// mod shows comes before ground you can't see. A roof is only taken when there is nothing else.
    pub fn go(&self) -> Option<[f32; 3]> {
        let Shape { held, over, flat, walls, .. } = self.shape;
        let mut top: CellMap<[i32; 2], i32> = CellMap::default();
        for c in held.keys().chain(over.keys()).copied().chain(flat.iter()) {
            let z = top.entry([c[0], c[1]]).or_insert(c[2]);
            *z = (*z).max(c[2]);
        }
        let mut lowest: CellMap<[i32; 2], i32> = CellMap::default();
        for c in self.rooms.iter().flatten() {
            let z = lowest.entry([c[0], c[1]]).or_insert(c[2]);
            *z = (*z).min(c[2]);
        }
        // a map of signs and lights only has no room. The lowest 5 m of it come first there
        let ground = if self.rooms.is_empty() { self.walk.keys().map(|c| c[2]).min() } else { None };
        let open = |c: &Cell| self.walk[c].is_none() && top[&[c[0], c[1]]] <= c[2] + 1;
        let goal = match self.rooms.first() {
            Some(r) => middle(r.iter()),
            None => middle(self.walk.keys()),
        };
        // in metres, and a floor above or below counts more
        let far = |c: &Cell| {
            let [x, y, z] = std::array::from_fn(|k| (f64::from(c[k]) - goal[k]) * f64::from([COLUMN, COLUMN, LAYER][k]));
            x.hypot(y) + 4.0 * z.abs()
        };
        // the four cells around a corner in whole metres
        let whole = |c: &Cell| c[0].rem_euclid(2) == 0 && c[1].rem_euclid(2) == 0;
        let four = |c: &Cell| [[0, 0], [-1, 0], [0, -1], [-1, -1]].map(|[x, y]| self.level([c[0] + x, c[1] + y, c[2]]).filter(open));
        let mut spots: Vec<(f64, Cell, f32)> = Vec::new();
        for c in self.walk.keys().filter(|c| whole(c) && open(c)) {
            if let [Some(a), Some(b), Some(d), Some(e)] = four(c) {
                spots.push((far(c), *c, [a, b, d, e].iter().map(|c| held[c]).fold(f32::MIN, f32::max)));
            }
        }
        spots.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let bad = |c: &Cell| {
            let around = || (-3..=2).flat_map(move |x| (-3..=2).map(move |y| [c[0] + x, c[1] + y, c[2]]));
            let roof = match ground {
                Some(z) => (c[2] - z) / 20,
                None => i32::from(lowest.get(&[c[0], c[1]]).is_some_and(|z| *z < c[2] - 6)),
            };
            let unseen = [[0, 0], [-1, 0], [0, -1], [-1, -1]].iter().any(|[x, y]| !(-1..=1).any(|k| flat.contains(&[c[0] + x, c[1] + y, c[2] + k])));
            (roof, [unseen, around().any(|n| (1..BODY.end).any(|k| walls.contains(&up(n, k)))), around().any(|n| self.level(n).is_none())])
        };
        let mut best: Option<((i32, [bool; 3]), [f32; 3])> = None;
        for (_, c, z) in &spots {
            let bad = bad(c);
            if best.as_ref().is_none_or(|b| bad < b.0) {
                // + 0.0 so that it never says -0
                best = Some((bad, [c[0] as f32 * COLUMN, c[1] as f32 * COLUMN, (z + 1.0).ceil() + 0.0]));
            }
            if bad == (0, [false; 3]) {
                break;
            }
        }
        best.map(|b| b.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two triangles between the corners `a` and `b`, flat or upright.
    fn sheet(a: [f32; 3], b: [f32; 3]) -> [Face; 2] {
        let (c, d) = if a[2] == b[2] { ([b[0], a[1], a[2]], [a[0], b[1], a[2]]) } else { ([b[0], b[1], a[2]], [a[0], a[1], b[2]]) };
        [[a, c, b], [a, b, d]]
    }

    fn shape() -> Shape {
        Shape::new(([-20.0, -20.0, -5.0], [40.0, 40.0, 15.0]))
    }

    /// A floor from `a` to `b`, to see and to stand on.
    fn floor(s: &mut Shape, a: [f32; 2], b: [f32; 2], z: f32) {
        for f in sheet([a[0], a[1], z], [b[0], b[1], z]) {
            s.hold(&f).unwrap();
            s.show(&f, false).unwrap();
        }
    }

    /// The same facing down.
    fn ceiling(s: &mut Shape, a: [f32; 2], b: [f32; 2], z: f32) {
        for [a, b, c] in sheet([a[0], a[1], z], [b[0], b[1], z]) {
            s.show(&[a, c, b], false).unwrap();
        }
    }

    fn wall(s: &mut Shape, a: [f32; 2], b: [f32; 2], z: [f32; 2], clear: bool) {
        for f in sheet([a[0], a[1], z[0]], [b[0], b[1], z[1]]) {
            s.show(&f, clear).unwrap();
        }
    }

    /// A house from `a` to `b` with a ceiling at 3 m, and a roof on it that holds. `long` says what the two walls along x
    /// are: glass, or there at all.
    fn house(s: &mut Shape, a: [f32; 2], b: [f32; 2], long: Option<bool>) {
        floor(s, a, b, 0.0);
        ceiling(s, a, b, 3.0);
        floor(s, a, b, 3.4);
        for x in [a[0], b[0]] {
            wall(s, [x, a[1]], [x, b[1]], [0.0, 3.0], false);
        }
        for y in [a[1], b[1]] {
            if let Some(clear) = long {
                wall(s, [a[0], y], [b[0], y], [0.0, 3.0], clear);
            }
        }
    }

    #[test]
    fn a_room_gets_lamps_under_its_ceiling() {
        let mut s = shape();
        house(&mut s, [0.0, 0.0], [12.0, 6.0], Some(false));
        let r = s.rooms();
        let l = r.lamps(&[]);
        assert_eq!(r.rooms.len(), 1);
        assert!((2..=4).contains(&l.len()), "{l:?}");
        assert!(l.iter().all(|p| (1.0..11.0).contains(&p[0]) && (1.0..5.0).contains(&p[1]) && p[2] == 3.0), "{l:?}");
        // no spot of the floor is far from all of them
        for (x, y) in (1..12).flat_map(|x| (1..6).map(move |y| (x as f32, y as f32))) {
            assert!(l.iter().any(|p| (p[0] - x).abs() + (p[1] - y).abs() <= 6.6), "{x} {y} is dark: {l:?}");
        }
    }

    #[test]
    fn each_room_gets_one_before_any_gets_two() {
        let mut s = shape();
        house(&mut s, [0.0, 0.0], [20.0, 6.0], Some(false));
        wall(&mut s, [16.0, 0.0], [16.0, 6.0], [0.0, 3.0], false);
        let r = s.rooms();
        let l = r.lamps(&[]);
        assert_eq!(r.rooms.len(), 2);
        assert!(l.len() > 2 && l[0][0] < 16.0 && l[1][0] > 16.0, "{l:?}");
        // a lamp of the mod lights the small room
        let l = r.lamps(&[[18.0, 3.0, 2.9]]);
        assert!(!l.is_empty() && l.iter().all(|p| p[0] < 16.0), "{l:?}");
    }

    #[test]
    fn only_a_room_is_a_room() {
        // glass is a wall too, a roof on two walls is no room
        for (long, rooms) in [(Some(false), 1), (Some(true), 1), (None, 0)] {
            let mut s = shape();
            house(&mut s, [0.0, 0.0], [12.0, 6.0], long);
            assert_eq!(s.rooms().rooms.len(), rooms, "{long:?}");
        }
        // a hollow under a house: what holds you there is not shown as a floor
        let mut s = shape();
        for f in sheet([0.0, 0.0, 0.0], [12.0, 6.0, 0.0]) {
            s.hold(&f).unwrap();
        }
        ceiling(&mut s, [0.0, 0.0], [12.0, 6.0], 3.0);
        for (a, b) in [([0.0, 0.0], [12.0, 0.0]), ([0.0, 6.0], [12.0, 6.0]), ([0.0, 0.0], [0.0, 6.0]), ([12.0, 0.0], [12.0, 6.0])] {
            wall(&mut s, a, b, [0.0, 3.0], false);
        }
        assert!(s.rooms().rooms.is_empty());
        // and too low to stand in
        let mut s = shape();
        house(&mut s, [0.0, 0.0], [12.0, 6.0], Some(false));
        ceiling(&mut s, [0.0, 0.0], [12.0, 6.0], 1.4);
        assert!(s.rooms().rooms.is_empty());
    }

    #[test]
    fn you_go_to_open_floor_beside_the_room() {
        let mut s = shape();
        house(&mut s, [0.0, 0.0], [12.0, 6.0], Some(false));
        // the roof is all that is open
        let [_, _, z] = s.rooms().go().unwrap();
        assert_eq!(z, 5.0);
        floor(&mut s, [12.0, 0.0], [24.0, 6.0], -0.3);
        let [x, y, z] = s.rooms().go().unwrap();
        assert!((13.0..=16.0).contains(&x) && (1.0..=5.0).contains(&y), "{x} {y}");
        assert_eq!([x.fract(), y.fract(), z], [0.0, 0.0, 1.0]);
        // ground that nobody sees is nearer to the room, but it's only better than the roof
        let mut s = shape();
        house(&mut s, [0.0, 0.0], [12.0, 6.0], Some(false));
        for f in sheet([12.0, 0.0, -0.3], [18.0, 6.0, -0.3]) {
            s.hold(&f).unwrap();
        }
        let [x, _, z] = s.rooms().go().unwrap();
        assert!((13.0..=17.0).contains(&x) && z == 1.0, "{x} {z}");
        floor(&mut s, [18.0, 0.0], [30.0, 6.0], -0.3);
        let [x, _, z] = s.rooms().go().unwrap();
        assert!((18.0..=22.0).contains(&x) && z == 1.0, "{x} {z}");
        // nothing to stand on
        assert_eq!(shape().rooms().go(), None);
    }

    /// A map with no floor of its own, only things that stand about: the low one is taken, and not the mast.
    #[test]
    fn a_map_without_rooms_is_seen_from_its_low_things() {
        let mut s = shape();
        floor(&mut s, [0.0, 0.0], [4.0, 4.0], 1.0);
        // the high one is in the middle of the map
        floor(&mut s, [5.0, 0.0], [16.0, 10.0], 12.0);
        assert!(s.rooms().rooms.is_empty());
        let [x, _, z] = s.rooms().go().unwrap();
        assert!((0.0..=4.0).contains(&x) && z == 2.0, "{x} {z}");
    }

    /// A roof is over the whole metre in the middle of a floor, so the next open one is taken, a little above the floor.
    #[test]
    fn a_whole_metre_that_is_not_open_is_passed_over() {
        let mut s = shape();
        floor(&mut s, [0.0, 0.0], [10.0, 10.0], 0.3);
        assert_eq!(s.rooms().go(), Some([5.0, 5.0, 2.0]));
        ceiling(&mut s, [4.2, 4.2], [5.8, 5.8], 3.0);
        let [x, y, z] = s.rooms().go().unwrap();
        assert_eq!([x.fract(), y.fract(), z], [0.0, 0.0, 2.0]);
        let far = (x - 5.0).abs().max((y - 5.0).abs());
        assert!((1.0..=2.0).contains(&far), "{x} {y}");
    }

    #[test]
    fn ground_that_shows_nothing_is_counted() {
        let mut s = shape();
        house(&mut s, [0.0, 0.0], [12.0, 6.0], Some(false));
        assert_eq!(s.unseen(), [72.0, 0.0]);
        let ground = |s: &mut Shape, a: [f32; 3], b: [f32; 3]| sheet(a, b).iter().for_each(|f| s.hold(f).unwrap());
        // a kerb over what is drawn is no hole, and neither is ground under the house
        floor(&mut s, [12.0, 0.0], [18.0, 6.0], 0.0);
        ground(&mut s, [12.0, 0.0, 0.3], [18.0, 6.0, 0.3]);
        ground(&mut s, [0.0, 0.0, -1.1], [12.0, 6.0, -1.1]);
        assert_eq!(s.unseen(), [108.0, 0.0]);
        ground(&mut s, [18.0, 0.0, 0.1], [28.0, 6.0, 0.1]);
        assert_eq!(s.unseen(), [168.0, 60.0]);
        // you see through glass, and what is drawn far under the ground isn't the ground
        sheet([18.0, 0.0, 0.1], [28.0, 6.0, 0.1]).iter().for_each(|f| s.show(f, true).unwrap());
        sheet([18.0, 0.0, -2.0], [28.0, 6.0, -2.0]).iter().for_each(|f| s.show(f, false).unwrap());
        assert_eq!(s.unseen(), [168.0, 60.0]);
        // with a plain surface over it, it shows something, and that makes no room
        assert!(s.bare().iter().all(|c| c[0] >= 34));
        sheet([18.0, 0.0, 0.07], [28.0, 6.0, 0.07]).iter().for_each(|f| s.cover(f).unwrap());
        assert_eq!((s.unseen(), s.bare().iter().count()), ([168.0, 0.0], 0));
    }

    #[test]
    fn ground_far_from_the_models_does_not_count() {
        let mut s = Shape::new(([0.0; 3], [10.0, 10.0, 3.0]));
        for f in sheet([-500.0, -500.0, 0.0], [500.0, 500.0, 0.0]) {
            s.hold(&f).unwrap();
        }
        assert!(s.held.len() < 2000, "{}", s.held.len());
        let [x, y, _] = s.rooms().go().unwrap();
        assert!((3.0..=7.0).contains(&x) && (3.0..=7.0).contains(&y), "{x} {y}");
    }

    #[test]
    fn a_bank_that_is_drawn_is_no_bare_ground() {
        // 20 m long and 6 m wide, `rise` metres up over those
        let bank = |rise: f32| {
            let [a, b, c, d] = [[0.0, 0.0, 0.0], [6.0, 20.0, rise], [6.0, 0.0, rise], [0.0, 20.0, 0.0]];
            [[a, c, b], [a, b, d]]
        };
        // the mod's own can be a little steeper than what holds you
        for shown in [Some(8.0), Some(10.5), None] {
            let mut s = shape();
            bank(8.0).iter().for_each(|f| s.hold(f).unwrap());
            shown.iter().flat_map(|r| bank(*r)).for_each(|f| s.show(&f, false).unwrap());
            let [all, none] = s.unseen();
            assert_eq!((all, none == 0.0, s.bare().iter().count() == 0), (120.0, shown.is_some(), shown.is_some()), "{shown:?}");
        }
    }
}
