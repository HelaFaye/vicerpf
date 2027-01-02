//! `.zsm` (resource type 88): what moves on a model, as cloth, ropes, strands of hair, the shapes they bump into and small
//! rigs of bodies. `.zsmam` (type 110) says which of them go with which model.
//! docs/FORMAT.md, "Moving cloth and hair (type 88)" and "Type 110".

use std::collections::BTreeSet;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use crate::clip::{f32_at, u16_at, u32_at};
use crate::raytrace::Once;

pub struct Asset {
    pub tag: u32,
    pub kind: Kind,
}

pub enum Kind {
    Rig(Rig),
    Cloth(Box<Cloth>),
    Hair(Hair),
    Solid(Solid),
    Shapes(Shapes),
}

/// Points and the lines between some of them that keep their length.
#[derive(Default)]
pub struct Particles {
    /// x, y, z and one over the mass: 0 for a point that does not move by itself.
    pub points: Vec<[f32; 4]>,
    /// The two points and the length at rest.
    pub links: Vec<(u16, u16, f32)>,
}

pub struct Mesh {
    pub particles: Particles,
    /// Four corners each. A triangle has one of them twice.
    pub faces: Vec<[u16; 4]>,
    pub bones: BTreeSet<u32>,
    /// A value for each vertex, by the hash of its name.
    pub maps: Vec<(u32, Vec<u8>)>,
    pub lists: Vec<(u32, Vec<u16>)>,
}

pub struct Cloth {
    /// The full mesh, then a coarser one.
    pub meshes: [Mesh; 2],
    pub ropes: Particles,
    pub rope_bones: BTreeSet<u32>,
}

pub struct Hair {
    /// Points of a strand. `points` has them strand after strand, from the root to the tip.
    pub each: usize,
    pub points: Vec<[f32; 3]>,
    /// Three strands each: the hairs that are drawn lie between them.
    pub triangles: Vec<[u16; 3]>,
    pub parts: Vec<Part>,
    pub bones: Vec<u32>,
    /// By where the root has them: +78, +80 and +88.
    pub textures: [u64; 3],
    /// How many of the last strands follow others, or of the last points.
    pub follow: Option<(usize, &'static str)>,
    /// Whether it says what triangle of the head each strand stands on.
    pub on_head: bool,
}

pub struct Part {
    pub number: u32,
    pub triangles: u32,
    pub strands: u32,
    pub counts: [u32; 2],
}

pub struct Solid {
    pub half: [f32; 3],
    pub mass: f32,
}

pub struct Shapes {
    pub shapes: Vec<Shape>,
    pub groups: Vec<(u32, Vec<u16>)>,
}

pub struct Shape {
    pub kind: u32,
    pub flags: u8,
    pub centre: [f32; 3],
    pub rotation: [f32; 4],
    pub sizes: [f32; 3],
    /// Half the size of the box around it, before the rotation.
    pub half: [f32; 3],
    pub bones: Vec<(u32, f32)>,
}

pub struct Rig {
    pub bodies: Vec<[f32; 4]>,
    /// One a body in all but one file.
    pub bones: Vec<u32>,
    pub joints: Vec<Joint>,
    /// The tables whose records are not worked out: where the root has them and how many records.
    pub others: Vec<(usize, usize)>,
}

pub struct Joint {
    pub bodies: [u16; 2],
    pub min: [f32; 3],
    pub max: [f32; 3],
}

fn u16s(d: &[u8]) -> Vec<u16> {
    d.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect()
}
fn u32s(d: &[u8]) -> Vec<u32> {
    d.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}
fn f32s(d: &[u8]) -> Vec<f32> {
    u32s(d).into_iter().map(f32::from_bits).collect()
}
fn halves(d: &[u8]) -> Vec<f32> {
    u16s(d).into_iter().map(|h| half::f16::from_bits(h).to_f32()).collect()
}
fn u64_at(d: &[u8], o: usize) -> Result<u64> {
    Ok(u32_at(d, o)? as u64 | (u32_at(d, o + 4)? as u64) << 32)
}
fn three(d: &[u8], o: usize) -> Result<[f32; 3]> {
    Ok([f32_at(d, o)?, f32_at(d, o + 4)?, f32_at(d, o + 8)?])
}
fn finite(v: &[f32], what: &str) -> Result<()> {
    ensure!(v.iter().all(|x| x.is_finite()), "the {what} have something that is no number");
    Ok(())
}
fn near(a: f32, b: f32, share: f32, least: f32) -> bool {
    (a - b).abs() <= share * b.abs() + least
}

/// The file, of which each byte may be read once.
struct File<'a> {
    d: &'a [u8],
    virt: usize,
    once: Once<'a>,
}

impl<'a> File<'a> {
    fn new(d: &'a [u8], virt: usize) -> Result<Self> {
        ensure!(virt <= d.len(), "shorter than its virtual block");
        Ok(File { d, virt, once: Once::new(d) })
    }
    /// The pointer at `o`, into the virtual block. None when it is 0.
    fn ptr(&self, o: usize) -> Result<Option<usize>> {
        let p = u64_at(self.d, o)?;
        if p == 0 {
            return Ok(None);
        }
        let at = p.checked_sub(0x5000_0000).filter(|&a| a < self.virt as u64).with_context(|| format!("no pointer at {o:#x}"))?;
        Ok(Some(at as usize))
    }
    fn object(&mut self, o: usize, len: usize, what: &str) -> Result<Option<&'a [u8]>> {
        self.ptr(o)?.map(|at| self.once.take(at, len, what)).transpose()
    }
    fn room(&mut self, at: Option<usize>, room: usize, n: usize, size: usize, what: &str) -> Result<(usize, &'a [u8])> {
        let Some(at) = at else {
            ensure!(room == 0 && n == 0, "{n} {what} and no pointer to them");
            return Ok((0, &[]));
        };
        ensure!(n <= room && room > 0, "{n} {what} in room for {room}");
        let len = room.checked_mul(size).with_context(|| format!("{room} {what}"))?;
        Ok((at, &self.once.take(at, len, what)?[..n * size]))
    }
    /// u32 room, u32 count and a pointer. Gives where it is too.
    fn array_at(&mut self, o: usize, size: usize, what: &str) -> Result<(usize, &'a [u8])> {
        let (room, n) = (u32_at(self.d, o)? as usize, u32_at(self.d, o + 4)? as usize);
        let at = self.ptr(o + 8)?;
        self.room(at, room, n, size, what)
    }
    fn array(&mut self, o: usize, size: usize, what: &str) -> Result<&'a [u8]> {
        Ok(self.array_at(o, size, what)?.1)
    }
    /// The other kind of array: a pointer, u16 room, u16 count.
    fn small(&mut self, o: usize, size: usize, what: &str) -> Result<&'a [u8]> {
        let (room, n) = (u16_at(self.d, o + 8)? as usize, u16_at(self.d, o + 10)? as usize);
        ensure!(u32_at(self.d, o + 12)? == 0 && (n > 0) == (room > 0), "{n} {what} in room for {room}");
        let at = self.ptr(o)?;
        Ok(self.room(at, room, n, size, what)?.1)
    }
    /// Where the used slots of a hash map are: u32 groups, u32 count and a pointer. A group is 16 bytes that say which of
    /// its 16 slots are used, then the slots.
    fn slots(&mut self, o: usize, size: usize, what: &str) -> Result<Vec<usize>> {
        let (groups, n) = (u32_at(self.d, o)? as usize, u32_at(self.d, o + 4)? as usize);
        let Some(at) = self.ptr(o + 8)? else {
            ensure!(groups == 0 && n == 0, "{n} {what} and no pointer to them");
            return Ok(vec![]);
        };
        let each = 16 + 16 * size;
        let map = self.once.take(at, groups.checked_mul(each).context("too many groups")?, what)?;
        let used = |g: usize| (0..16).filter(move |&j| map[g * each + j] < 0x80).map(move |j| at + g * each + 16 + j * size);
        let out: Vec<usize> = (0..groups).flat_map(used).collect();
        ensure!(out.len() == n, "{} {what}, and it says {n}", out.len());
        Ok(out)
    }
    /// A map from a hash to numbers below `top`.
    fn lists(&mut self, o: usize, top: usize, what: &str) -> Result<Vec<(u32, Vec<u16>)>> {
        let mut out = vec![];
        for s in self.slots(o, 24, what)? {
            let list = u16s(self.array(s + 8, 2, what)?);
            ensure!(u32_at(self.d, s + 4)? == 0 && list.iter().all(|&x| (x as usize) < top), "one of the {what} has a number past {top}");
            out.push((u32_at(self.d, s)?, list));
        }
        out.sort();
        Ok(out)
    }
    /// A map from the hash of a bone to its number, counted from 0.
    fn numbered(&mut self, o: usize, what: &str) -> Result<BTreeSet<u32>> {
        let (mut keys, mut numbers) = (BTreeSet::new(), BTreeSet::new());
        for s in self.slots(o, 8, what)? {
            keys.insert(u32_at(self.d, s)?);
            numbers.insert(u32_at(self.d, s + 4)? as usize);
        }
        ensure!(keys.len() == numbers.len() && numbers.iter().copied().eq(0..keys.len()), "the {what} are not numbered from 0");
        Ok(keys)
    }
    /// Values by name, one a vertex.
    fn maps(&mut self, o: usize, n: usize) -> Result<Vec<(u32, Vec<u8>)>> {
        let (at, list) = self.array_at(o, 24, "vertex maps")?;
        let mut out = vec![];
        for i in 0..list.len() / 24 {
            let s = at + 24 * i;
            let values = self.array(s + 8, 1, "vertex maps")?;
            ensure!(u32_at(self.d, s + 4)? == 0 && values.len() == n, "a vertex map of {} values for {n}", values.len());
            out.push((u32_at(self.d, s)?, values.to_vec()));
        }
        Ok(out)
    }
}

pub fn read(d: &[u8], virt: usize) -> Result<Asset> {
    let mut f = File::new(d, virt)?;
    let layout = *d.get(0x1A).context("no root")?;
    let size = match layout {
        1 => 0x240,
        2 => 0x7A0,
        3 => 0x140,
        4 => 0xC0,
        5 => 0x50,
        _ => bail!("the unknown layout {layout}"),
    };
    let root = f.once.take(0, size, "root")?;
    ensure!(u64_at(root, 0)? == 0 && size <= virt && (layout == 3 || virt == d.len()), "its root has something unknown");
    let map = f.ptr(8)?.context("no page map")?;
    let blocks = d.get(map + 8..map + 10).context("no page map")?;
    f.once.take(map, 16 + 8 * (blocks[0] as usize + blocks[1] as usize), "page map")?;
    f.object(0x10, 16, "object at +10")?;
    let kind = match layout {
        1 => Kind::Rig(rig(&mut f)?),
        2 => Kind::Cloth(Box::new(cloth(&mut f)?)),
        3 => Kind::Hair(hair(&mut f)?),
        4 => Kind::Solid(solid(&mut f)?),
        _ => Kind::Shapes(shapes(&mut f)?),
    };
    f.once.rest()?;
    Ok(Asset { tag: u32_at(d, 0x1C)?, kind })
}

/// The first 0x120 bytes of a mesh, of the ropes and of a small rig. Gives the rotations of the links too, which only the ropes have.
fn particles(f: &mut File, o: usize) -> Result<(Particles, usize)> {
    let mut rows = vec![];
    for k in 0..10 {
        rows.push(f.small(o + 16 * k, 16, "points")?);
    }
    ensure!(rows[2..9].iter().all(|r| r.is_empty()) && [0xA0, 0xB0, 0xD8].iter().all(|&k| u64_at(f.d, o + k).is_ok_and(|p| p == 0)), "an array of points that no file has");
    let points = f32s(rows[0]);
    finite(&points, "points")?;
    let points: Vec<[f32; 4]> = points.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect();
    ensure!(rows[1].len() % 128 == 0, "links that are not in eights");
    let mut links = vec![];
    for eight in rows[1].chunks_exact(128) {
        // the eight are worked out at once, so no two of them have a point in common
        let mut seen = vec![];
        for l in eight.chunks_exact(16) {
            let (a, b, rest) = (u16_at(l, 0)?, u16_at(l, 2)?, f32_at(l, 4)?);
            if a == b {
                ensure!(a == 0 && rest == 1.0, "a link from {a} to itself");
                continue;
            }
            ensure!((a.max(b) as usize) < points.len() && rest.is_finite(), "a link from {a} to {b} of {} points", points.len());
            ensure!(!seen.contains(&a) && !seen.contains(&b), "two links of one eight share a point");
            seen.extend([a, b]);
            links.push((a, b, rest));
        }
    }
    let turns = f32s(rows[9]);
    ensure!(turns.chunks_exact(4).all(|q| (q.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 0.02), "a link's rotation is none");
    Ok((Particles { points, links }, turns.len() / 4))
}

/// Up to eight bones and weights for each point, or a u16 for each, with the bones there are.
fn skin(f: &mut File, o: usize, n: usize) -> Result<BTreeSet<u32>> {
    let rows = f.array(o, 40, "bones")?;
    let short = f.array(o + 16, 2, "bones")?.len() / 2;
    let bones = f.numbered(o + 32, "bones")?;
    if rows.is_empty() {
        ensure!(short == 0 && bones.is_empty(), "bones for no vertex");
        return Ok(bones);
    }
    ensure!(rows.len() == 40 * n && (short == 0 || short == n && bones.is_empty()), "bones for {} vertices of {n}", rows.len() / 40);
    if short == 0 {
        for r in rows.chunks_exact(40) {
            let sum: u32 = r[32..].iter().map(|&w| w as u32).sum();
            ensure!((251..=259).contains(&sum), "weights that add up to {sum} of 255");
            ensure!((0..8).all(|k| r[32 + k] == 0 || u32_at(r, 4 * k).is_ok_and(|b| bones.contains(&b))), "a bone that is not in the list");
        }
    }
    Ok(bones)
}

/// `n` rounded up to a whole number of eights.
fn eights(n: usize) -> usize {
    n.next_multiple_of(8)
}

fn mesh(f: &mut File, o: usize) -> Result<Mesh> {
    let (particles, turns) = particles(f, o)?;
    let n = particles.points.len();
    ensure!(n > 0 && turns == 0, "a mesh of {n} vertices");
    let around = f.array(o + 0x130, 22, "neighbours")?;
    ensure!(around.len() == 22 * n, "neighbours for {} vertices of {n}", around.len() / 22);
    for r in around.chunks_exact(22) {
        let r: Vec<usize> = u16s(r).into_iter().map(usize::from).collect();
        let count = r[5] & 255;
        ensure!(r[3] < n && r[5] >> 8 == count && count <= 4 && r[6..6 + count].iter().all(|&x| x < n) && (r[10] < n || r[10] == 0xFFFF), "neighbours past the {n} vertices");
    }
    for k in 0..4 {
        let row = u16s(f.array(o + 0x140 + 16 * k, 2, "neighbours")?);
        ensure!(row.len() == eights(n) && row.iter().all(|&x| (x as usize) < n), "neighbours past the {n} vertices");
    }
    let mut bones = BTreeSet::new();
    for k in 0..3 {
        bones.append(&mut skin(f, o + 0x180 + 0x38 * k, n)?);
    }
    let maps = f.maps(o + 0x228, n)?;
    let corners = u16s(f.array(o + 0x238, 2, "faces")?);
    ensure!(corners.len() % 4 == 0 && corners.iter().all(|&x| (x as usize) < n), "faces past the {n} vertices");
    let faces: Vec<[u16; 4]> = corners.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
    // the same points again, by rows, with a rotation and an area
    let rows = f32s(f.array(o + 0x258, 4, "rows")?);
    ensure!(rows.len() == 9 * eights(n), "{} numbers for {n} vertices", rows.len());
    let row = |k: usize, i: usize| rows[k * eights(n) + i];
    for (i, p) in particles.points.iter().enumerate() {
        ensure!((0..9).all(|k| row(k, i).is_finite()) && (0..3).all(|k| near(row(k, i), p[k], 1e-5, 1e-6)) && near(row(7, i), p[3], 1e-5, 1e-7), "vertex {i} is in two places");
        ensure!(((3..7).map(|k| row(k, i) * row(k, i)).sum::<f32>() - 1.0).abs() < 0.01, "the rotation of vertex {i} is none");
    }
    let lists = f.lists(o + 0x268, n, "lists of vertices")?;
    let last = f.array(o + 0x278, 2, "values")?.len() / 2;
    ensure!(last == 0 || last == n, "{last} values for {n} vertices");
    let edge = |a: u16, b: u16| (a.min(b), a.max(b));
    let edges: BTreeSet<(u16, u16)> = faces.iter().flat_map(|c| (0..4).map(move |i| edge(c[i], c[(i + 1) % 4]))).filter(|e| e.0 != e.1).collect();
    let links: BTreeSet<(u16, u16)> = particles.links.iter().map(|l| edge(l.0, l.1)).collect();
    ensure!(edges.len() == u16_at(f.d, o + 0x290)? as usize && edges.is_subset(&links), "an edge without a link");
    Ok(Mesh { particles, faces, bones, maps, lists })
}

fn cloth(f: &mut File) -> Result<Cloth> {
    let meshes = [mesh(f, 0x28)?, mesh(f, 0x2C8)?];
    let count = [0, 1].map(|k: usize| meshes[k].particles.points.len());
    // each vertex of one mesh as a place on a triangle of the other
    let mut onto = [0; 2];
    for (at, from, to) in [(0x568, 1, 0), (0x578, 0, 1)] {
        let rows = f.array(at, 32, "vertices on the other mesh")?;
        for r in rows.chunks_exact(32) {
            let w = three(r, 0)?;
            ensure!((w.iter().sum::<f32>() - 1.0).abs() < 0.02 && u32_at(r, 28)? as usize == to, "a vertex that is not on the other mesh");
            ensure!((4..7).all(|k| u32_at(r, 4 * k).is_ok_and(|v| (v as usize) < count[to])), "a vertex past the other mesh");
        }
        onto[from] = rows.len() / 32;
    }
    ensure!(onto == [0, 0] || onto == count, "{onto:?} vertices of {count:?} on the other mesh");
    let (ropes, turns) = particles(f, 0x588)?;
    let n = ropes.points.len();
    ensure!(turns == ropes.links.len(), "{turns} rotations for {} links of a rope", ropes.links.len());
    ensure!(f.array(0x6B8, 6, "ropes")?.len() == 6 * n, "a rope of another length than {n}");
    for at in [0x6C8, 0x6D8] {
        let next = u16s(f.array(at, 2, "ropes")?);
        ensure!(next.len() == eights(n) && (n == 0 || next.iter().all(|&x| (x as usize) < n)), "a rope past its {n} points");
    }
    let rope_bones = skin(f, 0x6E8, n)?;
    for r in f.array(0x720, 16, "ties")?.chunks_exact(16) {
        let ends = (u16_at(r, 0)?.max(u16_at(r, 2)?) as usize) < n && (u32_at(r, 12)? as usize) < count[0];
        ensure!(ends && near(f32_at(r, 4)? + f32_at(r, 8)?, 1.0, 0.0, 0.01), "a tie between a rope and nothing");
    }
    f.maps(0x730, n)?;
    let rows = f32s(f.array(0x740, 4, "ropes")?);
    ensure!(rows.len() == 7 * eights(n), "{} numbers for the {n} points of a rope", rows.len());
    for (i, p) in ropes.points.iter().enumerate() {
        ensure!([0, 1, 2, 6].iter().zip(p).all(|(k, &x)| near(rows[k * eights(n) + i], x, 1e-5, 1e-6)), "point {i} of a rope is in two places");
    }
    Ok(Cloth { meshes, ropes, rope_bones })
}

/// What the sections of the physical block have one of, by where its header has their offsets, and the bytes of each.
const STRAND: u8 = 0;
const POINT: u8 = 1;
const SEGMENT: u8 = 2;
const TRIANGLE: u8 = 3;
const ONE: u8 = 4;
const FREE: u8 = 5;
const SECTIONS: [(usize, u8, usize); 24] = [
    (0x00, STRAND, 4), (0x04, STRAND, 4), (0x08, STRAND, 4), (0x0C, STRAND, 4), (0x10, STRAND, 8), (0x14, STRAND, 8), (0x18, STRAND, 12), (0x1C, STRAND, 8),
    (0x20, FREE, 8), (0x24, STRAND, 4), (0x28, STRAND, 4), (0x30, STRAND, 2), (0x34, POINT, 4), (0x38, POINT, 2), (0x3C, SEGMENT, 4), (0x40, TRIANGLE, 6),
    (0x44, POINT, 8), (0x48, TRIANGLE, 4), (0x4C, TRIANGLE, 1), (0xAC, FREE, 12), (0xB0, STRAND, 4), (0xB4, ONE, 4), (0xB8, STRAND, 4), (0xBC, STRAND, 4),
];

fn hair(f: &mut File) -> Result<Hair> {
    let d = f.d;
    let bones = u32s(f.array(0x98, 4, "bones")?);
    let records = f.array(0xA8, 12, "parts")?;
    let buffer = f.object(0x70, 0x40, "buffer")?.context("no buffer")?;
    let at = f.ptr(0x70)?.context("no buffer")?;
    f.object(at + 0x28, 0x20, "buffer")?;
    ensure!(u32_at(buffer, 0xC)? == 0x8_0004 && u32_at(buffer, 0x10)? == 0x1380 && u64_at(buffer, 0x18)? == 0x6000_0000, "its buffer has something unknown");
    let size = (u32_at(buffer, 8)? as usize) * 4;
    let block = d.get(f.virt..f.virt + size).context("the buffer runs past the end")?;
    let h = f.once.take(f.virt, 0xC0, "header")?;
    let (n, g, each) = (u16_at(h, 0x58)? as usize, u16_at(h, 0x5A)? as usize, u32_at(h, 0x5C)? as usize);
    ensure!(n > 0 && g > 0 && (2..1 << 16).contains(&each) && u16_at(d, 0xDC)? as usize == g && u16_at(d, 0xDE)? as usize == n, "{n} strands of {each} points and {g} triangles, or another count");
    let word = u32_at(h, 0x54)?;
    ensure!((word >> 8) as usize == n * each && word & 255 < 3 && u32_at(h, 0xA0)? == 0 && u32_at(h, 0xA4)? == 0 && u32_at(h, 0xA8)? == 3 && u32_at(h, 0x74)? == u32_at(d, 0x20)?, "its header has something unknown");

    // the sections follow each other, each to a whole number of 4 bytes
    let mut order: Vec<(usize, usize, u8, usize)> = vec![];
    for (o, of, len) in SECTIONS {
        let start = u32_at(h, o)? as usize;
        if start != 0 {
            order.push((start, o, of, len));
        }
    }
    order.sort();
    ensure!(order.first().is_some_and(|s| s.0 == 0xC0), "nothing after the header");
    let mut sections = std::collections::HashMap::new();
    for (i, &(start, o, of, len)) in order.iter().enumerate() {
        let room = order.get(i + 1).map_or(size, |s| s.0).checked_sub(start).context("the sections run past the end")?;
        let count = match of {
            STRAND => n,
            POINT => n * each,
            SEGMENT => n * (each - 1),
            TRIANGLE => g,
            ONE => 1,
            _ => room / len,
        };
        ensure!(room > 0 && room == (count * len).next_multiple_of(4), "the section at +{o:X} has {room} bytes for {count} of {len}");
        f.once.take(f.virt + start, room, "sections")?;
        sections.insert(o, &block[start..start + count * len]);
    }
    let has = |o: usize| sections.contains_key(&o);
    let section = |o: usize| sections.get(&o).copied().with_context(|| format!("no section at +{o:X}"));
    ensure!([0x00, 0x04, 0x08, 0x0C, 0x10, 0x14, 0x48, 0x4C].iter().all(|&o| has(o)) && has(0x18) == has(0x1C) && has(0x34) == has(0x38), "a section is not there");

    let all = halves(section(0x44)?);
    finite(&all, "points")?;
    let points: Vec<[f32; 3]> = all.chunks_exact(4).map(|p| [p[0], p[1], p[2]]).collect();
    let (lo, hi) = (three(d, 0x30)?, three(d, 0x40)?);
    let slack = lo.iter().chain(&hi).fold(0.0f32, |a, x| a.max(x.abs())).mul_add(0.002, 0.0).max(1e-3);
    ensure!(points.iter().step_by(each).all(|p| (0..3).all(|k| p[k] >= lo[k] - slack && p[k] <= hi[k] + slack)), "a strand starts outside the bounds");
    let triangles: Vec<[u16; 3]> = u16s(section(0x40)?).chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    ensure!(triangles.iter().flatten().all(|&s| (s as usize) < n), "a triangle past the {n} strands");
    // the triangle each strand says it is in
    let mut free = vec![true; n];
    triangles.iter().flatten().for_each(|&s| free[s as usize] = false);
    for (i, &t) in u32s(section(0x04)?).iter().enumerate() {
        let there = triangles.get(t as usize).with_context(|| format!("strand {i} is in triangle {t} of {g}"))?.contains(&(i as u16));
        ensure!(if free[i] { t == 0 } else { there }, "strand {i} is not in triangle {t}");
    }
    finite(&halves(section(0x08)?), "texture places")?;
    for (b, w) in section(0x10)?.chunks_exact(8).zip(section(0x14)?.chunks_exact(8)) {
        let sum: u32 = w.iter().map(|&w| w as u32).sum();
        ensure!((251..=259).contains(&sum) && b.iter().zip(w).all(|(&b, &w)| w == 0 || (b as usize) < bones.len()), "a strand on a bone past the {}, or weights of {sum}", bones.len());
    }
    let lengths = halves(section(0x30)?);
    finite(&lengths, "lengths")?;
    if has(0x38) {
        let rest = halves(section(0x38)?);
        ensure!(lengths.iter().zip(rest.iter().step_by(each)).all(|(&l, &r)| near(r, l, 0.02, 1e-3)), "a strand has two lengths");
    }
    let mut follow = None;
    if has(0xAC) {
        let rows = section(0xAC)?;
        let k = rows.len() / 12;
        let points = u32_at(h, 0x50)? & 0x400 != 0;
        let of = if points { n * each } else { n };
        ensure!(k < of, "{k} of {of} follow others");
        for r in rows.chunks_exact(12) {
            // only those that follow none
            let ok = if points {
                let r = u32s(r);
                r.iter().all(|x| ((x & 0xFF_FFFF) as usize) < of - k) && r.iter().map(|x| x >> 24).sum::<u32>().abs_diff(255) <= 3
            } else {
                [0, 4, 8].iter().all(|&o| u16_at(r, o).is_ok_and(|s| (s as usize) < of - k)) && near([1, 3, 5].iter().map(|&k| halves(r)[k]).sum(), 1.0, 0.0, 0.01)
            };
            ensure!(ok, "one follows another that is not there");
        }
        follow = Some((k, if points { "points" } else { "strands" }));
    }
    let mut parts: Vec<Part> = vec![];
    for r in records.chunks_exact(12) {
        let word = u32_at(r, 4)?;
        let p = Part { number: word >> 24, triangles: u16_at(r, 0)? as u32, strands: u16_at(r, 2)? as u32, counts: [word & 0xFF_FFFF, u32_at(r, 8)?] };
        ensure!(parts.last().is_none_or(|l| l.number < p.number), "the parts are not in order");
        parts.push(p);
    }
    let sum = |f: &dyn Fn(&Part) -> u32| parts.iter().map(|p| f(p) as usize).sum::<usize>();
    ensure!(!parts.is_empty() && sum(&|p| p.triangles) <= g && sum(&|p| p.strands) <= n, "parts of more than there is");
    ensure!(sum(&|p| p.counts[0]) == u32_at(d, 0xD0)? as usize && sum(&|p| p.counts[1]) == u32_at(d, 0xD4)? as usize, "the parts do not add up");
    Ok(Hair { each, points, triangles, parts, bones, textures: [u64_at(d, 0x78)?, u64_at(d, 0x80)?, u64_at(d, 0x88)?], follow, on_head: has(0x18) })
}

/// By the number the game has for each: its name, and the low bits of the byte at +5C that go with it.
const SHAPES: [(u32, u8, &str); 14] = [
    (1, 6, "box"), (2, 0, "sphere"), (3, 1, "capsule"), (4, 2, "capsule with two radii"), (5, 3, ""), (6, 4, ""), (7, 5, ""),
    (15, 0x0F, ""), (16, 0x10, ""), (17, 0x11, ""), (18, 0x12, ""), (19, 0x13, ""), (20, 0x14, ""), (21, 0x15, ""),
];

fn shapes(f: &mut File) -> Result<Shapes> {
    let rows = f.array(0x28, 0x90, "shapes")?;
    let mut shapes = vec![];
    for (i, r) in rows.chunks_exact(0x90).enumerate() {
        let (kind, code, count) = (u32_at(r, 0x80)?, r[0x5C], u32_at(r, 0x48)? as usize);
        ensure!(SHAPES.iter().any(|s| s.0 == kind && s.1 == code & 31), "shape {i} has the kind {kind} and the code {code:#x}");
        ensure!(count <= 4 && u32_at(r, 0x4C)? == 0 && r[0x84..].iter().all(|&b| b == 0), "shape {i} is on {count} bones");
        let mut bones = vec![];
        for k in 0..4 {
            let bone = (u32_at(r, 0x28 + 8 * k)?, f32_at(r, 0x2C + 8 * k)?);
            if k < count {
                bones.push(bone);
            } else {
                ensure!(bone.0 == 0, "shape {i} has a bone past its {count}");
            }
        }
        let (min, half) = (three(r, 0x60)?, three(r, 0x70)?);
        ensure!((0..3).all(|k| near(min[k], -half[k], 0.0, 1e-5)), "the box of shape {i} is not around its centre");
        let (centre, sizes) = (three(r, 0)?, three(r, 0x50)?);
        let rotation = [f32_at(r, 0x10)?, f32_at(r, 0x14)?, f32_at(r, 0x18)?, f32_at(r, 0x1C)?];
        finite(&[&centre[..], &rotation, &half].concat(), "shapes")?;
        // the box that its sizes give is the one the file has
        let ([a, b, c], m) = (sizes, sizes[0].max(sizes[1]));
        let given = match kind {
            1 | 16 => Some([a, b, c]),
            2 | 15 => Some([a; 3]),
            3 => Some([a, a + b, a]),
            5 | 6 => Some([a, b, a]),
            4 | 7 | 17 => Some([m, m + c, m]),
            18 | 19 => Some([m, c, m]),
            _ => None,
        };
        ensure!(given.is_none_or(|g| (0..3).all(|k| near(g[k].abs(), half[k].abs(), 1e-3, 1e-5))), "shape {i} is not as big as its box");
        shapes.push(Shape { kind, flags: code & 0xE0, centre, rotation, sizes: if given.is_some() { sizes } else { [0.0; 3] }, half, bones });
    }
    let groups = f.lists(0x38, shapes.len(), "groups")?;
    Ok(Shapes { shapes, groups })
}

/// The tables of a small rig: where the root has them, the bytes of a record, and of what it points at in turn.
const TABLES: [(usize, usize, Option<(usize, usize)>); 11] = [
    (0x148, 12, None), (0x158, 64, None), (0x168, 32, None), (0x178, 0x70, Some((0x40, 64))), (0x188, 0x28, Some((0, 80))), (0x198, 0x80, Some((0x50, 80))),
    (0x1A8, 0xD0, Some((0x90, 64))), (0x1B8, 56, None), (0x1C8, 56, None), (0x1D8, 80, None), (0x208, 4, None),
];

fn rig(f: &mut File) -> Result<Rig> {
    let (particles, _) = particles(f, 0x28)?;
    let bodies = particles.points;
    let n = bodies.len();
    ensure!(n > 0 && bodies.iter().all(|b| b[3] >= 0.0), "{n} bodies, or one of no mass");
    let (mut bones, mut joints, mut others) = (vec![], vec![], vec![]);
    for (o, size, inner) in TABLES {
        let (at, rows) = f.array_at(o, size, "tables")?;
        let count = rows.len() / size;
        if let Some((inside, each)) = inner {
            for i in 0..count {
                f.array(at + i * size + inside, each, "tables")?;
            }
        }
        match o {
            0x148 => {}
            0x158 => bones = rows.chunks_exact(size).map(|r| u32_at(r, 0x24)).collect::<Result<_>>()?,
            0x178 => {
                for r in rows.chunks_exact(size) {
                    let j = Joint { bodies: [u16_at(r, 0x5C)?, u16_at(r, 0x5E)?], min: three(r, 0)?, max: three(r, 0x10)? };
                    let turn = |k: usize| j.min[k] <= j.max[k] && j.min[k] > -6.3 && j.max[k] < 6.3;
                    ensure!((0..3).all(turn) && j.bodies.iter().all(|&b| (b as usize) < n), "a joint between {:?} of {n} bodies", j.bodies);
                    joints.push(j);
                }
            }
            _ if count > 0 => others.push((o, count)),
            _ => {}
        }
    }
    f.lists(0x1E8, 1 << 16, "lists")?;
    f.lists(0x1F8, 1 << 16, "lists")?;
    if let Some(at) = f.ptr(0x218)? {
        let r = f.once.take(at, 16, "last table")?;
        let to = |o: usize| u32_at(r, o).map(|v| (at + o).wrapping_add_signed(v as i32 as isize));
        f.once.take(to(0)?, 16 * r[8] as usize, "last table")?;
        f.once.take(to(4)?, 8 * r[9] as usize, "last table")?;
        others.push((0x218, r[8] as usize));
    }
    Ok(Rig { bodies, bones, joints, others })
}

fn solid(f: &mut File) -> Result<Solid> {
    // room for 16, and one in it
    ensure!([0x30, 0x40].iter().all(|&o| u64_at(f.d, o).is_ok_and(|n| n == 0x10_0001)), "not one body");
    let body = f.object(0x28, 16 * 64, "bodies")?.context("no body")?;
    let shape = f.object(0x38, 16 * 16, "shapes")?.context("no shape")?;
    let last = [f.array(0x70, 0x70, "records")?.len() / 0x70, f.array(0x80, 0x80, "records")?.len() / 0x80];
    ensure!(last == [1, 0] || last == [0, 1], "{last:?} records");
    let (half, inverse) = (three(shape, 0)?, f32_at(body, 44)?);
    ensure!(u32_at(shape, 12)? == 6 && half == three(f.d, 0xA0)? && inverse > 0.0, "its body is no box");
    Ok(Solid { half, mass: 1.0 / inverse })
}

fn number(x: f32) -> Value {
    crate::movenet::float(x.to_bits()).map_or(Value::Null, Value::Number)
}
fn numbers(v: &[f32]) -> Value {
    v.iter().map(|&x| number(x)).collect()
}

pub fn to_json(a: &Asset, dict: &crate::psin::Dict) -> String {
    let name = |h: u32| (dict.0)(h).unwrap_or_else(|| format!("0x{h:08X}"));
    let names = |b: &mut dyn Iterator<Item = u32>| -> Value { b.map(&name).collect() };
    let of = |m: &Mesh| {
        let p = &m.particles;
        let lists: Vec<Value> = m.lists.iter().map(|(h, l)| json!({ "name": name(*h), "vertices": l })).collect();
        json!({ "vertices": p.points.len(), "fixed": p.points.iter().filter(|x| x[3] == 0.0).count(), "faces": m.faces.len(), "links": p.links.len(),
            "bones": names(&mut m.bones.iter().copied()), "maps": names(&mut m.maps.iter().map(|x| x.0)), "lists": lists })
    };
    let mut v = match &a.kind {
        Kind::Cloth(c) => {
            let mut v = json!({ "kind": "cloth", "mesh": of(&c.meshes[0]), "coarse": of(&c.meshes[1]) });
            if !c.ropes.points.is_empty() {
                let (points, links) = (c.ropes.points.len(), c.ropes.links.len());
                v["ropes"] = json!({ "count": points - links, "points": points, "bones": names(&mut c.rope_bones.iter().copied()) });
            }
            v
        }
        Kind::Hair(h) => {
            let parts: Vec<Value> = h.parts.iter().map(|p| json!({ "number": p.number, "triangles": p.triangles, "strands": p.strands, "+4": p.counts[0], "+8": p.counts[1] })).collect();
            let mut v = json!({ "kind": "hair", "strands": h.points.len() / h.each, "points_per_strand": h.each, "triangles": h.triangles.len(), "parts": parts, "on_head": h.on_head,
                "bones": names(&mut h.bones.iter().copied()) });
            if let Some((k, what)) = h.follow {
                v["follow"] = json!({ what: k });
            }
            for (key, t) in ["+78", "+80", "+88"].iter().zip(h.textures).filter(|t| t.1 != 0) {
                v["textures"][key] = format!("{t:016x}").into();
            }
            v
        }
        Kind::Shapes(s) => {
            let shape = |x: &Shape| {
                let kind = SHAPES.iter().find(|s| s.0 == x.kind).map_or("", |s| s.2);
                let mut v = json!({ "shape": if kind.is_empty() { x.kind.to_string() } else { kind.to_string() }, "centre": numbers(&x.centre), "rotation": numbers(&x.rotation), "half": numbers(&x.half) });
                if x.sizes != [0.0; 3] {
                    v["sizes"] = numbers(&x.sizes);
                }
                if x.flags != 0 {
                    v["flags"] = x.flags.into();
                }
                if !x.bones.is_empty() {
                    v["bones"] = x.bones.iter().map(|b| json!([name(b.0), number(b.1)])).collect();
                }
                v
            };
            let groups: Vec<Value> = s.groups.iter().map(|(h, l)| json!({ "name": name(*h), "shapes": l })).collect();
            json!({ "kind": "shapes", "shapes": s.shapes.iter().map(shape).collect::<Vec<_>>(), "groups": groups })
        }
        Kind::Rig(r) => {
            let mass = |i: f32| if i > 0.0 { number(1.0 / i) } else { Value::Null };
            let bodies: Vec<Value> = r.bodies.iter().enumerate().map(|(i, b)| {
                let mut v = json!({ "place": numbers(&b[..3]), "mass": mass(b[3]) });
                if r.bones.len() == r.bodies.len() {
                    v["bone"] = name(r.bones[i]).into();
                }
                v
            }).collect();
            let joints: Vec<Value> = r.joints.iter().map(|j| json!({ "bodies": j.bodies, "min": numbers(&j.min), "max": numbers(&j.max) })).collect();
            let mut v = json!({ "kind": "rig", "bodies": bodies, "joints": joints });
            for (o, n) in &r.others {
                v["not_read"][format!("+{o:X}")] = (*n).into();
            }
            v
        }
        Kind::Solid(s) => json!({ "kind": "box", "half": numbers(&s.half), "mass": number(s.mass) }),
    };
    v["+1C"] = format!("0x{:08X}", a.tag).into();
    let mut out = String::new();
    crate::movenet::print(&v, 0, &mut out);
    out.push('\n');
    out
}

/// A mesh of the glTF: triangles, or lines from point to point.
struct Drawn {
    name: &'static str,
    lines: bool,
    points: Vec<[f32; 3]>,
    indices: Vec<u32>,
    /// More values for each point, by the name of their attribute.
    more: Vec<(String, Vec<f32>)>,
}

/// A ball, or one drawn out along y by `long` each way.
fn capsule(radius: f32, long: f32, points: &mut Vec<[f32; 3]>, indices: &mut Vec<u32>) {
    const ROUND: u32 = 12;
    let first = points.len() as u32;
    // rings from pole to pole, the middle one twice
    let rings: Vec<(f32, f32)> = (0..=3).map(|i| (i, -long)).chain((3..=6).map(|i| (i, long))).map(|(i, y)| (i as f32 * std::f32::consts::PI / 6.0, y)).collect();
    for &(a, y) in &rings {
        for k in 0..ROUND {
            let b = k as f32 * std::f32::consts::TAU / ROUND as f32;
            points.push([radius * a.sin() * b.cos(), y - radius * a.cos(), radius * a.sin() * b.sin()]);
        }
    }
    for r in 0..rings.len() as u32 - 1 {
        for k in 0..ROUND {
            let (a, b) = (first + r * ROUND + k, first + r * ROUND + (k + 1) % ROUND);
            indices.extend([a, a + ROUND, b, b, a + ROUND, b + ROUND]);
        }
    }
}

fn drawn(a: &Asset) -> Vec<Drawn> {
    let place = |p: &[f32; 4]| [p[0], p[1], p[2]];
    match &a.kind {
        Kind::Cloth(c) => {
            let mut out: Vec<Drawn> = c.meshes.iter().zip(["cloth", "coarse"]).map(|(m, name)| {
                let mut indices = vec![];
                for f in &m.faces {
                    let mut c = f.to_vec();
                    c.dedup();
                    if c.len() > 1 && c.first() == c.last() {
                        c.pop();
                    }
                    indices.extend((2..c.len()).flat_map(|k| [c[0], c[k - 1], c[k]]).map(u32::from));
                }
                let mut more = vec![("_INVERSE_MASS".to_string(), m.particles.points.iter().map(|p| p[3]).collect())];
                for (i, (h, v)) in m.maps.iter().enumerate() {
                    // seven of the game's files have two maps of one name
                    let before = m.maps[..i].iter().filter(|x| x.0 == *h).count();
                    let name = if before == 0 { format!("_{h:08X}") } else { format!("_{h:08X}_{}", before + 1) };
                    more.push((name, v.iter().map(|&x| x as f32).collect()));
                }
                Drawn { name, lines: false, points: m.particles.points.iter().map(place).collect(), indices, more }
            }).collect();
            let r = &c.ropes;
            let mass = ("_INVERSE_MASS".to_string(), r.points.iter().map(|p| p[3]).collect());
            out.push(Drawn { name: "ropes", lines: true, points: r.points.iter().map(place).collect(), indices: r.links.iter().flat_map(|l| [l.0 as u32, l.1 as u32]).collect(), more: vec![mass] });
            out
        }
        Kind::Hair(h) => {
            let last = |i: &u32| !(*i as usize + 1).is_multiple_of(h.each);
            let indices = (0..h.points.len() as u32).filter(last).flat_map(|i| [i, i + 1]).collect();
            vec![Drawn { name: "hair", lines: true, points: h.points.clone(), indices, more: vec![] }]
        }
        Kind::Shapes(s) => {
            let (mut points, mut indices) = (vec![], vec![]);
            for x in &s.shapes {
                let first = points.len();
                match x.kind {
                    2 => capsule(x.sizes[0], 0.0, &mut points, &mut indices),
                    3 => capsule(x.sizes[0], x.sizes[1], &mut points, &mut indices),
                    _ => {
                        points.extend((0..8).map(|c: usize| std::array::from_fn(|k| if c >> k & 1 == 1 { x.half[k] } else { -x.half[k] })));
                        for [a, b, c, d] in [[0u32, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
                            indices.extend([a, b, c, a, c, d].map(|i| first as u32 + i));
                        }
                    }
                }
                let [qx, qy, qz, w] = x.rotation;
                let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
                for p in &mut points[first..] {
                    let q = [qx, qy, qz];
                    let t = cross(q, *p);
                    let u = cross(q, [t[0] + w * p[0], t[1] + w * p[1], t[2] + w * p[2]]);
                    *p = std::array::from_fn(|k| x.centre[k] + p[k] + 2.0 * u[k]);
                }
            }
            vec![Drawn { name: "shapes", lines: false, points, indices, more: vec![] }]
        }
        Kind::Rig(_) | Kind::Solid(_) => vec![],
    }
}

/// What there is to see of it as glTF binary, None for the kinds that are only numbers.
pub fn glb(a: &Asset) -> Result<Option<Vec<u8>>> {
    let (mut bin, mut views, mut accessors, mut meshes, mut nodes) = (Vec::new(), vec![], vec![], vec![], vec![]);
    let mut add = |bytes: Vec<u8>, target: u32, mut accessor: Value| {
        views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len(), "target": target }));
        accessor["bufferView"] = (views.len() - 1).into();
        accessors.push(accessor);
        bin.extend(bytes);
        accessors.len() - 1
    };
    let floats = |v: &mut dyn Iterator<Item = f32>| v.flat_map(f32::to_le_bytes).collect::<Vec<u8>>();
    for m in drawn(a).into_iter().filter(|m| !m.indices.is_empty()) {
        // z up becomes y up
        let points: Vec<[f32; 3]> = m.points.iter().map(|p| [p[0], p[2], -p[1]]).collect();
        let side = |f: fn(f32, f32) -> f32| points.iter().copied().reduce(|a, b| std::array::from_fn(|k| f(a[k], b[k])));
        let n = points.len();
        ensure!(points.iter().flatten().all(|v| v.is_finite()), "{} has a place that is not a number", m.name);
        let place = add(floats(&mut points.iter().flatten().copied()), 34962, json!({ "componentType": 5126, "count": n, "type": "VEC3", "min": side(f32::min), "max": side(f32::max) }));
        let mut attributes = json!({ "POSITION": place });
        for (name, v) in &m.more {
            attributes[name] = add(floats(&mut v.iter().copied()), 34962, json!({ "componentType": 5126, "count": n, "type": "SCALAR" })).into();
        }
        let indices = add(m.indices.iter().flat_map(|i| i.to_le_bytes()).collect(), 34963, json!({ "componentType": 5125, "count": m.indices.len(), "type": "SCALAR" }));
        meshes.push(json!({ "name": m.name, "primitives": [{ "attributes": attributes, "indices": indices, "mode": if m.lines { 1 } else { 4 }, "material": 0 }] }));
        nodes.push(json!({ "name": m.name, "mesh": meshes.len() - 1 }));
    }
    if meshes.is_empty() {
        return Ok(None);
    }
    let doc = json!({
        "asset": { "version": "2.0", "generator": concat!("vicerpf ", env!("CARGO_PKG_VERSION")) },
        "scene": 0, "scenes": [{ "nodes": (0..nodes.len()).collect::<Vec<_>>() }], "nodes": nodes, "meshes": meshes, "accessors": accessors, "bufferViews": views,
        "materials": [{ "doubleSided": true, "pbrMetallicRoughness": { "metallicFactor": 0.0, "roughnessFactor": 0.8 } }],
        "buffers": [{ "byteLength": bin.len() }],
    });
    crate::catalog::glb_bytes(&doc, bin).map(Some)
}

/// What a model has that moves: the name64 of the model, of its cloth, and of its hair, shapes and rigs.
pub struct Used {
    pub model: u64,
    pub cloth: Vec<u64>,
    pub others: Vec<u64>,
}

/// A `.zsmam`. The maps after the first, which one file has, are not worked out.
pub fn read_models(d: &[u8]) -> Result<Vec<Used>> {
    let mut f = File::new(d, d.len())?;
    f.once.take(0, 0x60, "root")?;
    ensure!(u64_at(d, 0)? == 0, "its root has something unknown");
    let mut out = vec![];
    for s in f.slots(0x10, 32, "models")? {
        let at = f.ptr(s + 24)?.context("a model with no list")?;
        let word = u32_at(d, at)?;
        let (cloth, n) = ((word & 7) as usize, (word & 7) as usize + (word >> 3) as usize);
        let names = f.once.take(at + 4, n.checked_mul(8).context("too many names")?, "names")?;
        f.once.take(at, 4, "names")?;
        let mut cloth_and_others: Vec<u64> = names.chunks_exact(8).map(|b| u64::from_le_bytes(b.try_into().expect("8 bytes"))).collect();
        let others = cloth_and_others.split_off(cloth);
        out.push(Used { model: u64_at(d, s)?, cloth: cloth_and_others, others });
    }
    out.sort_by_key(|u| u.model);
    Ok(out)
}

pub fn models_json(models: &[Used]) -> String {
    let list = |v: &[u64]| -> Value { v.iter().map(|x| format!("{x:016x}")).collect() };
    let row = |u: &Used| format!("    {{ \"model\": \"{:016x}\", \"cloth\": {}, \"others\": {} }}", u.model, list(&u.cloth), list(&u.others));
    format!("{{\n  \"models\": [\n{}\n  ]\n}}\n", models.iter().map(row).collect::<Vec<_>>().join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that starts with its root. Everything else goes after it.
    struct Made(Vec<u8>);

    impl Made {
        fn new(layout: u8, root: usize) -> Self {
            let mut m = Made(vec![0; root]);
            m.0[0x1A] = layout;
            m.pointer(8, &[0; 16]);
            m
        }
        fn put(&mut self, o: usize, bytes: &[u8]) {
            self.0[o..o + bytes.len()].copy_from_slice(bytes);
        }
        fn pointer(&mut self, o: usize, bytes: &[u8]) -> usize {
            let at = self.0.len();
            self.put(o, &(0x5000_0000 + at as u64).to_le_bytes());
            self.0.extend(bytes);
            at
        }
        fn array(&mut self, o: usize, n: u32, bytes: &[u8]) -> usize {
            self.put(o, &words(&[n, n]));
            self.pointer(o + 8, bytes)
        }
        fn small(&mut self, o: usize, n: u16, bytes: &[u8]) {
            self.pointer(o, bytes);
            self.put(o + 8, &shorts(&[n, n]));
        }
        /// A hash map of one group with one slot.
        fn map(&mut self, o: usize, slot: &[u8]) -> usize {
            let mut group = vec![0x80; 16];
            group[3] = 1;
            group.resize(16 + 16 * slot.len(), 0);
            let at = self.pointer(o + 8, &group) + 16 + 3 * slot.len();
            self.put(o, &words(&[1, 1]));
            self.put(at, slot);
            at
        }
    }

    fn words(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    fn shorts(v: &[u16]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    fn floats(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    fn half_floats(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|&x| half::f16::from_f32(x).to_le_bytes()).collect()
    }
    fn json_of(a: &Asset) -> Value {
        serde_json::from_str(&to_json(a, &crate::psin::Dict(&|h| (h == 7).then(|| "tail".into())))).unwrap()
    }
    /// The JSON of a glTF and the numbers in its buffer.
    fn open(glb: &[u8]) -> (Value, Vec<u8>) {
        let n = u32_at(glb, 12).unwrap() as usize;
        (serde_json::from_slice(&glb[20..20 + n]).unwrap(), glb[28 + n..].to_vec())
    }

    fn made_shapes() -> Vec<u8> {
        let mut m = Made::new(5, 0x50);
        let mut shapes = vec![];
        // a box a quarter turn around z, and a capsule on a bone
        for (kind, code, sizes, half, bones) in [(1, 6, [1.0, 2.0, 3.0], [1.0, 2.0, 3.0], 0), (3, 0x41, [0.5, 1.0, 0.0], [0.5, 1.5, 0.5], 1)] {
            let turn = std::f32::consts::FRAC_1_SQRT_2;
            let mut r = floats(&[10.0, 0.0, 0.0, 0.0, 0.0, 0.0, turn, turn, 0.0, 0.0]);
            r.extend(if bones > 0 { [words(&[7]), floats(&[1.0])].concat() } else { vec![0; 8] });
            r.resize(0x48, 0);
            r.extend(words(&[bones, 0]));
            r.extend(floats(&sizes));
            r.extend(words(&[code]));
            r.extend(floats(&[-half[0], -half[1], -half[2], 0.0, half[0], half[1], half[2], 0.0]));
            r.extend(words(&[kind, 0, 0, 0]));
            shapes.extend(r);
        }
        m.array(0x28, 2, &shapes);
        let slot = m.map(0x38, &[words(&[9]), vec![0; 20]].concat());
        m.array(slot + 8, 2, &shorts(&[1, 0]));
        m.0
    }

    #[test]
    fn shapes_are_drawn_where_they_are() {
        let d = made_shapes();
        let a = read(&d, d.len()).unwrap();
        let v = json_of(&a);
        assert_eq!((&v["shapes"][0]["shape"], &v["shapes"][1]["shape"], &v["shapes"][1]["flags"]), (&json!("box"), &json!("capsule"), &json!(64)));
        assert_eq!(v["shapes"][1]["bones"], json!([["tail", 1.0]]));
        assert_eq!(v["groups"], json!([{ "name": "0x00000009", "shapes": [1, 0] }]));
        let Kind::Shapes(s) = a.kind else { panic!() };
        // the box is 2 wide in y and is turned, so 2 wide in x. z up becomes y up
        let only = |shapes| glb(&Asset { tag: 0, kind: Kind::Shapes(Shapes { shapes, groups: vec![] }) }).unwrap().unwrap();
        for (shape, half) in s.shapes.into_iter().zip([[2.0, 3.0, 1.0], [1.5, 0.5, 0.5]]) {
            let (doc, _) = open(&only(vec![shape]));
            for (side, sign) in [("min", -1.0), ("max", 1.0)] {
                for k in 0..3 {
                    let want = if k == 0 { 10.0 } else { 0.0 } + sign * half[k];
                    assert!((doc["accessors"][0][side][k].as_f64().unwrap() - want).abs() < 1e-5, "{side} {k}: {doc}");
                }
            }
        }
    }

    #[test]
    fn what_is_wrong_is_refused() {
        let good = made_shapes();
        let refused = |o: usize, bytes: &[u8]| {
            let mut d = good.clone();
            d[o..o + bytes.len()].copy_from_slice(bytes);
            read(&d, d.len()).err().map(|e| e.to_string()).unwrap_or_default()
        };
        assert_eq!(refused(0x1A, &[6]), "the unknown layout 6");
        assert_eq!(refused(0x2C, &words(&[3])), "3 shapes in room for 2");
        assert_eq!(refused(0x30, &words(&[0x5001_0000])), "no pointer at 0x30");
        assert!(refused(0x60 + 0x80, &words(&[2])).contains("the kind 2"));
        assert!(refused(0x60 + 0x70, &floats(&[4.0])).contains("not around its centre"));
        let mut longer = good.clone();
        longer.extend([0, 0, 0, 1]);
        assert!(read(&longer, longer.len()).is_err());
        assert!((0..good.len()).all(|n| read(&good[..n], n).is_err()));
    }

    #[test]
    fn a_sheet_of_cloth_gives_a_mesh() {
        let mut m = Made::new(2, 0x7A0);
        for o in [0x28, 0x2C8] {
            // a square that hangs from two corners
            let points = [[0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 2.0], [0.0, 0.0, 0.0, 2.0]];
            m.small(o, 4, &floats(&points.concat()));
            let mut links = vec![];
            for two in [[0u16, 1, 2, 3], [1, 2, 3, 0]] {
                for k in 0..8 {
                    links.extend(shorts(if k < 2 { &two[2 * k..2 * k + 2] } else { &[0, 0] }));
                    links.extend([floats(&[1.0]), vec![0; 8]].concat());
                }
            }
            m.small(o + 0x10, 16, &links);
            m.array(o + 0x130, 4, &[0; 88]);
            for k in 0..4 {
                m.array(o + 0x140 + 16 * k, 8, &[0; 16]);
            }
            let map = [words(&[0xE4DF_46D5]), vec![0; 20]].concat();
            let maps = m.array(o + 0x228, 2, &[map.clone(), map].concat());
            m.array(maps + 8, 4, &[0, 0, 128, 255]);
            m.array(maps + 24 + 8, 4, &[1, 2, 3, 4]);
            m.array(o + 0x238, 4, &shorts(&[0, 1, 2, 3]));
            let row = |k: usize| (0..8).map(move |i: usize| if i >= 4 { 0.0 } else { [0, 1, 2, 9, 9, 9, 8, 3, 9].get(k).map_or(0.0, |&c| match c { 8 => 1.0, 9 => 0.0, c => points[i][c] }) });
            m.array(o + 0x258, 72, &floats(&(0..9).flat_map(row).collect::<Vec<f32>>()));
            m.put(o + 0x290, &shorts(&[4]));
        }
        let read_it = |d: &[u8]| read(d, d.len());
        let a = read_it(&m.0).unwrap();
        let v = json_of(&a);
        assert_eq!((&v["mesh"]["vertices"], &v["mesh"]["fixed"], &v["mesh"]["faces"], &v["mesh"]["links"]), (&json!(4), &json!(2), &json!(1), &json!(4)));
        assert!(v.get("ropes").is_none());
        let (doc, bin) = open(&glb(&a).unwrap().unwrap());
        assert_eq!(doc["meshes"].as_array().unwrap().len(), 2);
        let mesh = &doc["meshes"][0]["primitives"][0];
        let at = |v: &Value| doc["bufferViews"][v.as_u64().unwrap() as usize]["byteOffset"].as_u64().unwrap() as usize;
        assert_eq!(bin[at(&mesh["indices"])..][..24], words(&[0, 1, 2, 0, 2, 3]));
        assert_eq!(bin[at(&mesh["attributes"]["_E4DF46D5"])..][..16], floats(&[0.0, 0.0, 128.0, 255.0]));
        assert_eq!(bin[at(&mesh["attributes"]["_E4DF46D5_2"])..][..16], floats(&[1.0, 2.0, 3.0, 4.0]));
        assert_eq!(bin[at(&mesh["attributes"]["POSITION"])..][..12], floats(&[0.0, 1.0, -0.0]));
        // an edge that no link holds
        let mut loose = m.0.clone();
        let link = u32_at(&loose, 0x38).unwrap() as usize - 0x5000_0000;
        loose[link..link + 4].copy_from_slice(&shorts(&[0, 2]));
        assert!(read_it(&loose).is_err());
    }

    #[test]
    fn strands_of_hair_give_lines() {
        // three strands of two points each, one unit long, and one triangle
        let mut m = Made::new(3, 0x140);
        m.put(0x30, &floats(&[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]));
        m.array(0x98, 1, &words(&[7]));
        m.array(0xA8, 1, &[shorts(&[1, 3]), words(&[5, 6])].concat());
        m.put(0xD0, &words(&[5, 6]));
        m.put(0xDC, &shorts(&[1, 3]));
        let buffer = m.pointer(0x70, &[0; 0x40]);
        m.pointer(buffer + 0x28, &[0; 0x20]);
        let points: Vec<f32> = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]].iter().flat_map(|p| [p[0], p[1], 0.0, 0.0, p[0], p[1], 1.0, 0.0]).collect();
        let mut block = vec![0; 0xC0];
        for (o, bytes) in [(0x00, vec![0; 12]), (0x04, vec![0; 12]), (0x08, vec![0; 12]), (0x0C, vec![0; 12]), (0x10, vec![0; 24]), (0x14, [[255u8, 0, 0, 0, 0, 0, 0, 0]; 3].concat()),
            (0x20, vec![0; 8]), (0x24, vec![0; 12]), (0x28, vec![0; 12]), (0x30, half_floats(&[1.0; 3])), (0x3C, vec![0; 12]), (0x40, shorts(&[0, 1, 2])), (0x44, half_floats(&points)),
            (0x48, vec![0; 4]), (0x4C, vec![0; 1])] {
            let at = block.len() as u32;
            block[o..o + 4].copy_from_slice(&at.to_le_bytes());
            block.extend(bytes);
            block.resize(block.len().next_multiple_of(4), 0);
        }
        block[0x54..0x60].copy_from_slice(&[words(&[6 << 8]), shorts(&[3, 1]), words(&[2])].concat());
        block[0xA8..0xAC].copy_from_slice(&words(&[3]));
        m.put(buffer + 8, &words(&[block.len() as u32 / 4, 0x8_0004, 0x1380, 0, 0x6000_0000]));
        let virt = m.0.len();
        m.0.extend(block);
        let a = read(&m.0, virt).unwrap();
        let v = json_of(&a);
        assert_eq!((&v["strands"], &v["points_per_strand"], &v["bones"], &v["on_head"]), (&json!(3), &json!(2), &json!(["tail"]), &json!(false)));
        assert_eq!(v["parts"], json!([{ "number": 0, "triangles": 1, "strands": 3, "+4": 5, "+8": 6 }]));
        let (doc, bin) = open(&glb(&a).unwrap().unwrap());
        assert_eq!(doc["meshes"][0]["primitives"][0]["mode"], 1);
        assert_eq!(bin[bin.len() - 24..], words(&[0, 1, 2, 3, 4, 5]));
        // a strand in a triangle that is not there
        m.0[virt + 0xC0 + 12] = 1;
        assert!(read(&m.0, virt).is_err());
    }

    #[test]
    fn a_model_has_its_cloth_and_the_rest() {
        let mut m = Made(vec![0; 0x60]);
        let slot = m.map(0x10, &[0x11u64.to_le_bytes().to_vec(), vec![0; 24]].concat());
        let names: Vec<u8> = [0xAAu64, 0xBB, 0xCC].iter().flat_map(|n| n.to_le_bytes()).collect();
        m.pointer(slot + 24, &[words(&[1 | 2 << 3]), names].concat());
        let v: Value = serde_json::from_str(&models_json(&read_models(&m.0).unwrap())).unwrap();
        assert_eq!(v, json!({ "models": [{ "model": "0000000000000011", "cloth": ["00000000000000aa"], "others": ["00000000000000bb", "00000000000000cc"] }] }));
        m.put(0x14, &words(&[2]));
        assert!(read_models(&m.0).is_err());
    }

    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_cloth_and_hair_file() {
        let counts = std::sync::Mutex::new(std::collections::BTreeMap::<&str, u64>::new());
        crate::tests::every(&["sm"], |_, d, virt| {
            let a = read(d, virt)?;
            let mut mine = vec![];
            match &a.kind {
                Kind::Rig(r) => mine.extend([("rigs", 1), ("rigs, bodies", r.bodies.len())]),
                Kind::Cloth(c) => mine.extend([("cloth", 1), ("cloth, faces", c.meshes[0].faces.len()), ("cloth, with ropes", !c.ropes.points.is_empty() as usize)]),
                Kind::Hair(h) => mine.extend([("hair", 1), ("hair, strands", h.points.len() / h.each), ("hair, points", h.points.len())]),
                Kind::Solid(_) => mine.push(("box", 1)),
                Kind::Shapes(s) => mine.extend([("shapes", 1), ("shapes, shapes", s.shapes.len())]),
            }
            serde_json::from_str::<Value>(&to_json(&a, &crate::psin::Dict(&|_| None)))?;
            match glb(&a)? {
                Some(g) => {
                    // every place in the glTF is a number, and every index has its point
                    let doc: Value = serde_json::from_slice(&g[20..20 + u32_at(&g, 12)? as usize])?;
                    ensure!(doc["accessors"].as_array().is_some_and(|a| a.iter().all(|x| x["count"].as_u64() > Some(0) && x["min"][0] != Value::Null || x["type"] == "SCALAR")), "an accessor of nothing");
                    if let Kind::Cloth(c) = &a.kind {
                        // a place, a mass and each of its vertex maps
                        ensure!(c.meshes.iter().zip(doc["meshes"].as_array().context("no meshes")?).all(|(m, x)| m.faces.is_empty() || x["primitives"][0]["attributes"].as_object().is_some_and(|o| o.len() == 2 + m.maps.len())), "a vertex map is lost");
                    }
                    mine.extend([("glb", 1), ("glb, bytes", g.len())]);
                }
                None => mine.push(("only JSON", 1)),
            }
            let mut all = counts.lock().unwrap();
            for (k, n) in mine {
                *all.entry(k).or_default() += n as u64;
            }
            Ok(())
        });
        println!("PASS {:?}", counts.into_inner().unwrap());
        crate::tests::every(&["smam"], |name, d, _| {
            let m = read_models(d)?;
            serde_json::from_str::<Value>(&models_json(&m))?;
            println!("PASS {name}: {} models, {} names", m.len(), m.iter().map(|u| u.cloth.len() + u.others.len()).sum::<usize>());
            Ok(())
        });
    }
}
