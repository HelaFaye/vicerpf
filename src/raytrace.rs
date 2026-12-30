//! `.zbdr` and `.zbft` (resource types 15 and 17): the ray tracing trees of a drawable or a fragment, one for each of
//! its models. A tree has the numbers of the triangles and how the boxes around them are nested, no positions: the game
//! takes those from the model. `.zbdd` (type 16) says which trees go with the drawables of a dictionary.
//! docs/FORMAT.md, "Ray tracing trees (types 15 and 17)".

use std::fmt::Write;

use anyhow::{Context, Result, ensure};

use crate::clip::{f32_at, ptr, u16_at, u32_at};

const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
/// The number of a pair's second triangle when there is none.
const NONE: u32 = 0xFF_FFFF;
/// The two kinds of box node, as in the low bits of a pointer to one.
const HALF: u8 = 4;
const FULL: u8 = 5;

pub struct Trees {
    /// The hash of the drawable's geometries the trees are for.
    pub hash: u64,
    pub models: Vec<Model>,
}

pub struct Model {
    pub lod: u32,
    /// Its place in the drawable's list of models of that level of detail.
    pub model: u32,
    pub geometries: usize,
    /// The rotation its tree is built under, by rows. The bounds are in the turned space.
    pub rotation: Option<[[f32; 3]; 3]>,
    /// Bits 38 and 39, and 56 to 63, of its record. What they are for is not known.
    pub bits_38: u32,
    pub bits_56: u32,
    /// None for a model with no tree.
    pub tree: Option<Tree>,
}

pub struct Tree {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub leaves: Vec<Leaf>,
    pub boxes: usize,
    pub levels: usize,
}

/// One triangle, or two that share an edge.
#[derive(Debug, PartialEq)]
pub struct Leaf {
    pub geometry: u32,
    pub opaque: bool,
    pub first: u32,
    pub second: Option<u32>,
}

/// Bytes of which each may be read once, so that what nothing read is known at the end.
pub(crate) struct Once<'a> {
    d: &'a [u8],
    seen: Vec<bool>,
}

impl<'a> Once<'a> {
    pub(crate) fn new(d: &'a [u8]) -> Self {
        Once { d, seen: vec![false; d.len()] }
    }
    pub(crate) fn take(&mut self, at: usize, len: usize, what: &str) -> Result<&'a [u8]> {
        let end = at.checked_add(len).filter(|&e| e <= self.d.len()).with_context(|| format!("the {what} run past the end"))?;
        ensure!(!self.seen[at..end].contains(&true), "the {what} at {at:#x} overlap something else");
        self.seen[at..end].fill(true);
        Ok(&self.d[at..end])
    }
    /// Everything that was not read has to be 0.
    pub(crate) fn rest(&self) -> Result<()> {
        match self.d.iter().zip(&self.seen).position(|(&b, &s)| b != 0 && !s) {
            Some(o) => anyhow::bail!("a byte at {o:#x} that belongs to nothing"),
            None => Ok(()),
        }
    }
}

fn u64_at(d: &[u8], o: usize) -> Result<u64> {
    Ok(u32_at(d, o)? as u64 | (u32_at(d, o + 4)? as u64) << 32)
}
fn u24s(d: &[u8]) -> impl Iterator<Item = u32> + '_ {
    d.chunks_exact(3).map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0]))
}
fn zero(d: &[u8]) -> bool {
    d.iter().all(|&b| b == 0)
}

/// The pairs of triangles: groups of up to 2048, whose fields each lie together, 128 KiB apart.
fn leaves(h: &mut Once, at: usize, n: usize) -> Result<Vec<Leaf>> {
    let mut out = Vec::new();
    for from in (0..n).step_by(2048) {
        let m = (n - from).min(2048);
        let g = h.take(at + from * 64, 11 * m, "leaves")?;
        let (flags, order) = (&g[3 * m..4 * m], &g[10 * m..]);
        for (i, ((geometry, first), second)) in u24s(&g[..3 * m]).zip(u24s(&g[4 * m..7 * m])).zip(u24s(&g[7 * m..10 * m])).enumerate() {
            let pair = second != NONE;
            ensure!(flags[i] & 0x7E == 0 && (flags[i] & 0x80 != 0) == pair && first != NONE, "leaf {} has the flags {:#x}", from + i, flags[i]);
            // where two of a triangle's corners go, two bits each: never the same place
            let corners = |o: u8| o & 3 < 3 && o >> 2 < 3 && o & 3 != o >> 2;
            let (a, b) = (order[i] & 15, order[i] >> 4);
            ensure!(corners(a) && if pair { corners(b) } else { b == 0 }, "leaf {} has the corners {:#x}", from + i, order[i]);
            out.push(Leaf { geometry, opaque: flags[i] & 1 != 0, first, second: pair.then_some(second) });
        }
    }
    Ok(out)
}

/// The tree in a blob: a header of 0x100 bytes, then the tree itself, whose offsets count from the header's end.
fn tree(blob: &[u8]) -> Result<Tree> {
    ensure!(blob.len() >= 0x200 && blob.len() % 256 == 0, "a tree of {} bytes", blob.len());
    let (stored, len) = (u64_at(blob, 0x20)? as usize, u64_at(blob, 0x28)? as usize);
    ensure!(stored.checked_next_multiple_of(256) == Some(blob.len()) && len == stored - 0x100, "a tree of {stored} and {len} bytes in {}", blob.len());
    ensure!(zero(&blob[..0x20]) && zero(&blob[0x30..0x100]) && zero(&blob[stored..]), "its header has something unknown");
    let d = &blob[0x100..stored];
    ensure!(u32_at(d, 0)? & !0x4_0000 == 0x8102_0006, "a tree of the kind {:#x}", u32_at(d, 0)?);
    let end = (u32_at(d, 4)? as usize) * 64;
    ensure!(len == end + 0x40, "a tree of {end} bytes in {len}");
    let n = u32_at(d, 0xC)? as usize;
    let bound = |o| -> Result<[f32; 3]> { Ok([f32_at(d, o)?, f32_at(d, o + 4)?, f32_at(d, o + 8)?]) };
    let (min, max) = (bound(0x10)?, bound(0x1C)?);
    ensure!((0..3).all(|i| min[i].is_finite() && max[i].is_finite() && min[i] <= max[i]), "bounds from {min:?} to {max:?}");
    let (boxes, root, first) = (u32_at(d, 0x28)? as usize, u32_at(d, 0x30)?, u32_at(d, 0x34)? as usize);
    let (parents, scale) = (u32_at(d, 0x38)? as i32 as i64, u32_at(d, 0x3C)?);
    ensure!(u32_at(d, 0x2C)? == 0 && (scale == 0x7F_7F7F || scale >> 31 == 1), "its header has something unknown");
    ensure!(n > 0 && n < 1 << 26 && first >= 0x80 && first % 128 == 0 && boxes == (first + 64 * n).next_multiple_of(128), "{n} leaves at {first:#x} and boxes at {boxes:#x}");

    let mut h = Once::new(d);
    h.take(0, 0x40, "header")?;
    let leaves = leaves(&mut h, first, n)?;

    // the boxes by level, the lowest first: of each those with whole floats, then those with half ones
    let levels = u32_at(d, end + 0x3C)? as usize;
    if levels == 0 {
        // one leaf needs no box: it is the root itself
        ensure!(n == 1 && root as usize == first / 64 << 3 && end == first + 64 && parents == 0x40, "a tree of {n} leaves with no boxes");
        h.rest()?;
        return Ok(Tree { min, max, leaves, boxes: 0, levels });
    }
    ensure!(levels <= 64, "{levels} levels of boxes");
    let table = (end + 0x3C).checked_sub(8 * levels).filter(|&t| t >= boxes).context("no room for the levels")?;
    h.take(table, len - table, "levels")?;
    // by place / 64: the kind of the box that starts there, its level, and whether a box above has it as a child
    let mut nodes = vec![(0u8, 0u8, false); end / 64];
    let mut used = vec![false; n];
    let (mut count, mut from) = (0, 0);
    for level in 0..levels {
        for (kind, size, at) in [(FULL, 128, table + 8 * level), (HALF, 64, table + 8 * level + 4)] {
            let to = u32_at(d, at)? as usize;
            ensure!(to >= from && (to - from) % size == 0 && boxes + to <= end, "level {level} ends at {to:#x}");
            let m = (to - from) / size;
            for g in (0..m).step_by(64) {
                let (start, m) = (boxes + from + g * size, (m - g).min(64));
                let words: Vec<u32> = h.take(start, 4 * m, "boxes")?.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes"))).collect();
                // how many children each has, and six bits for each: which of its bounds are given
                ensure!(words.iter().all(|w| matches!(w >> 24, 1..=4) && (w & 0xFF_FFFF) >> (6 * (w >> 24)) == 0), "a box at {start:#x} has no children, or too many");
                let children: usize = words.iter().map(|w| (w >> 24) as usize).sum();
                let given: usize = words.iter().map(|w| (w & 0xFF_FFFF).count_ones() as usize).sum();
                let wide = if kind == FULL { 4 } else { 2 };
                ensure!(4 * m + 4 * children + wide * given <= m * size, "the boxes at {start:#x} are too long");
                for p in h.take(start + 4 * m, 4 * children, "boxes")?.chunks_exact(4) {
                    let p = u32::from_le_bytes(p.try_into()?);
                    let place = (p >> 3) as usize;
                    if p & 7 == 0 {
                        let leaf = place.checked_sub(first / 64).and_then(|i| used.get_mut(i)).with_context(|| format!("no leaf at {p:#x}"))?;
                        *leaf = true;
                    } else {
                        let node = nodes.get_mut(place).filter(|b| b.0 != 0 && b.0 == (p & 7) as u8 && (b.1 as usize) < level).with_context(|| format!("no lower box at {p:#x}"))?;
                        ensure!(!std::mem::replace(&mut node.2, true), "the box at {p:#x} is in two others");
                    }
                }
                let bounds = h.take(start + 4 * m + 4 * children, wide * given, "bounds")?;
                let finite = |b: &[u8]| if wide == 4 { b[3] & 0x7F != 0x7F || b[2] & 0x80 == 0 } else { b[1] & 0x7C != 0x7C };
                ensure!(bounds.chunks_exact(wide).all(finite), "a bound at {start:#x} is no number");
                for i in 0..m {
                    nodes[(start + i * size) / 64] = (kind, level as u8, false);
                }
            }
            (count, from) = (count + m, to);
        }
    }
    ensure!(boxes + from + (8 * levels + 4).next_multiple_of(64) - 64 == end, "the boxes end at {:#x} of {end:#x}", boxes + from);
    let top = nodes.get((root >> 3) as usize).is_some_and(|b| b.0 != 0 && b.0 == (root & 7) as u8 && b.1 as usize == levels - 1 && !b.2);
    ensure!(top && nodes.iter().filter(|b| b.0 != 0 && !b.2).count() == 1, "the boxes are not one tree under {root:#x}");
    ensure!(!used.contains(&false), "a leaf is in no box");
    // the game fills in what is above each node when it has loaded the tree: here it is only the room for it
    // (4 bytes for each 64 of the tree; what the leaves would take may lie before the tree's start, as it is not used)
    let above = |bytes: usize| 4 * (bytes as i64 / 64);
    let own = if u32_at(d, 0)? & 0x4_0000 == 0 { above(boxes - first) } else { 0 };
    let fits = parents % 64 == 0 && parents + own >= 0x40 && first as i64 - parents >= above(boxes + from - first);
    ensure!(fits, "no room for the parents at {parents:#x}");
    h.rest()?;
    Ok(Tree { min, max, leaves, boxes: count, levels })
}

/// `virt` is the length of the virtual block. The trees come after it.
pub fn read(d: &[u8], virt: usize) -> Result<Trees> {
    let (v, mut at) = (d.get(..virt).context("shorter than its virtual block")?, virt);
    let n = u16_at(v, 0x10)? as usize;
    ensure!(n > 0 && virt == 0x50 + 48 * n + 3 * (8 * n).next_multiple_of(16) + 32, "{n} models in {virt} bytes");
    let mut once = Once::new(v);
    let root = once.take(0, 0x50, "root")?;
    ensure!(zero(&root[..8]) && zero(&root[0x12..0x18]) && zero(&root[0x48..]) && u64_at(root, 0x20)? == 0x6000_0000, "its root has something unknown");
    let place = |o| ptr(v, o).with_context(|| format!("no pointer at {o:#x}"));
    let map = once.take(place(8)?, 32, "page map")?;
    ensure!(map[8] == 1 && map[9] > 0 && zero(&map[..8]) && zero(&map[10..16]), "its page map has something unknown");
    let records = once.take(place(0x18)?, 8 * n, "records")?;
    ensure!(zero(once.take(place(0x28)?, 8 * n, "slots")?) && zero(once.take(place(0x30)?, 8 * n, "slots")?), "its slots are not empty");
    let turns = once.take(place(0x38)?, 48 * n, "rotations")?;
    once.rest()?;
    let mut models = vec![];
    for i in 0..n {
        let r = u64_at(records, 8 * i)?;
        let bits = |from: u32, count: u32| (r >> from) as u32 & ((1 << count) - 1);
        let (size, geometries) = ((r & ((1 << 38) - 1)) as usize, bits(40, 10) as usize);
        let mut m = [0.0; 12];
        for (k, x) in m.iter_mut().enumerate() {
            *x = f32_at(turns, 48 * i + 4 * k)?;
        }
        let row = |k: usize| [m[4 * k], m[4 * k + 1], m[4 * k + 2]];
        let rows = [row(0), row(1), row(2)];
        let tree = if size == 0 {
            ensure!(m == IDENTITY || m == [0.0; 12], "model {i} has no tree but a rotation");
            None
        } else {
            let square = (0..3).all(|a| (0..3).all(|b| {
                let dot: f32 = (0..3).map(|k| rows[a][k] * rows[b][k]).sum();
                (dot - (a == b) as u32 as f32).abs() < 2.1e-3
            }));
            ensure!(square && m[3] == 0.0 && m[7] == 0.0 && m[11] == 0.0, "model {i} has no rotation but {m:?}");
            let blob = at.checked_add(size).and_then(|end| d.get(at..end)).with_context(|| format!("the tree of model {i} runs past the end"))?;
            at += size;
            let t = tree(blob).with_context(|| format!("model {i}"))?;
            ensure!(t.leaves.iter().all(|l| (l.geometry as usize) < geometries), "model {i} has a triangle of a geometry past its {geometries}");
            Some(t)
        };
        let rotation = (size > 0 && m != IDENTITY).then_some(rows);
        models.push(Model { lod: bits(54, 2), model: bits(50, 4), geometries, rotation, bits_38: bits(38, 2), bits_56: bits(56, 8), tree });
    }
    ensure!(zero(&d[at..]), "something after the last tree");
    Ok(Trees { hash: u64_at(v, 0x40)?, models })
}

/// One line a geometry.
pub fn to_json(t: &Trees) -> String {
    let list = |v: &[f32]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ");
    let mut s = format!("{{\n  \"geometry_hash\": \"{:016x}\",\n  \"models\": [", t.hash);
    for (i, m) in t.models.iter().enumerate() {
        let _ = write!(s, "{}\n    {{\"lod\": {}, \"model\": {}, \"+38\": {}, \"+56\": {}", if i > 0 { "," } else { "" }, m.lod, m.model, m.bits_38, m.bits_56);
        if let Some(r) = &m.rotation {
            let _ = write!(s, ", \"rotation\": [[{}], [{}], [{}]]", list(&r[0]), list(&r[1]), list(&r[2]));
        }
        let Some(t) = &m.tree else {
            s.push('}');
            continue;
        };
        // triangles, and whether all of them stop every ray
        let mut geometries = vec![(0, true); m.geometries];
        for l in &t.leaves {
            let g = &mut geometries[l.geometry as usize];
            *g = (g.0 + 1 + l.second.is_some() as usize, g.1 && l.opaque);
        }
        let _ = write!(s, ",\n     \"min\": [{}], \"max\": [{}],\n     \"triangles\": {}, \"boxes\": {}, \"levels\": {}, \"geometries\": [",
            list(&t.min), list(&t.max), geometries.iter().map(|g| g.0).sum::<usize>(), t.boxes, t.levels);
        for (k, (n, opaque)) in geometries.iter().enumerate() {
            let _ = write!(s, "{}\n      {{\"triangles\": {n}, \"opaque\": {opaque}}}", if k > 0 { "," } else { "" });
        }
        s.push_str("\n     ]}");
    }
    s.push_str("\n  ]\n}\n");
    s
}

/// A `.zbdd`: the hash of each drawable's name in the dictionary, and the name64 of the entry with its trees.
pub fn dictionary(d: &[u8]) -> Result<Vec<(u32, u64)>> {
    let mut once = Once::new(d);
    let root = once.take(0, 0x40, "root")?;
    let n = u16_at(root, 0x28)? as usize;
    ensure!(n > 0 && [0x2A, 0x38, 0x3A].iter().all(|&o| u16_at(root, o).is_ok_and(|m| m as usize == n)), "{n} drawables, or another count");
    ensure!(zero(&root[..8]) && zero(&root[0x2C..0x30]) && zero(&root[0x3C..]) && u64_at(root, 0x10)? == 0 && u64_at(root, 0x18)? == 1, "its root has something unknown");
    let place = |o| ptr(d, o).with_context(|| format!("no pointer at {o:#x}"));
    let map = place(8)?;
    let blocks = *d.get(map + 8).context("no page map")? as usize;
    let map = once.take(map, 16 + 8 * blocks, "page map")?;
    ensure!(blocks > 0 && zero(&map[..8]) && zero(&map[9..]), "its page map has something unknown");
    let hashes = once.take(place(0x20)?, 4 * n, "hashes")?;
    let at = place(0x30)?;
    once.take(at, 8 * n, "pointers")?;
    let mut out: Vec<(u32, u64)> = Vec::with_capacity(n);
    for i in 0..n {
        let e = once.take(place(at + 8 * i)?, 32, "elements")?;
        let (hash, name) = (u32_at(hashes, 4 * i)?, u64_at(e, 0x10)?);
        ensure!(zero(&e[..0x10]) && zero(&e[0x18..]) && name != 0, "element {i} has something unknown");
        ensure!(out.last().is_none_or(|l| l.0 < hash), "the hashes are not in order");
        out.push((hash, name));
    }
    once.rest()?;
    Ok(out)
}

pub fn dictionary_json(d: &[(u32, u64)], dict: &crate::psin::Dict) -> String {
    let line = |&(hash, name): &(u32, u64)| {
        let drawable = (dict.0)(hash).unwrap_or_else(|| format!("0x{hash:08X}"));
        format!("    {{\"drawable\": {}, \"trees\": \"{name:016x}\"}}", serde_json::Value::from(drawable))
    };
    format!("{{\n  \"drawables\": [\n{}\n  ]\n}}\n", d.iter().map(line).collect::<Vec<_>>().join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(d: &mut [u8], o: usize, b: &[u8]) {
        d[o..o + b.len()].copy_from_slice(b);
    }
    fn words(w: &[u32]) -> Vec<u8> {
        w.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    /// A tree of three leaves (a pair and a triangle of geometry 0, a triangle of geometry 1 that is not opaque), a box with
    /// half floats around the first two, and one with whole floats around that and the third.
    fn made_up_tree() -> Vec<u8> {
        let (first, boxes) = (0x80, 0x180);
        let end = boxes + 64 + 128;
        let mut d = vec![0; 0x100 + end + 0x40];
        let len = d.len();
        put(&mut d, 0x20, &words(&[len as u32, 0, len as u32 - 0x100, 0]));
        d.resize(len.next_multiple_of(256), 0);
        let h = &mut d[0x100..];
        put(h, 0, &words(&[0x8102_0006, end as u32 / 64, 0x1234, 3]));
        put(h, 0x10, &words(&[-1.0f32, -2.0, 0.0, 1.0, 2.0, 3.5].map(f32::to_bits)));
        put(h, 0x28, &words(&[boxes as u32, 0, (boxes as u32 + 64) / 64 << 3 | 5, first as u32, 0x40, 0x7F_7F7F]));
        put(h, first, &[0, 0, 0, 0, 0, 0, 1, 0, 0, 0x81, 1, 0]);
        put(h, first + 12, &[0, 0, 0, 2, 0, 0, 0, 0, 0, 1, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x14, 0x04, 0x04]);
        // the lower box gives one bound of its second child, the upper none
        put(h, boxes, &words(&[2 << 24 | 1 << 6, 2 << 3, 3 << 3, 0x3C00]));
        put(h, boxes + 64, &words(&[2 << 24, 4 << 3, (boxes as u32 / 64) << 3 | 4]));
        put(h, end + 0x3C - 16, &words(&[0, 64, 192, 192, 2]));
        d
    }

    /// A file with these models: the record's bits from 38 on, the rotation and the tree of each.
    fn made_up(models: &[(u64, [f32; 12], Vec<u8>)]) -> (Vec<u8>, usize) {
        let n = models.len();
        let (turns, slots) = (0x50, (8 * n).next_multiple_of(16));
        let (map, records) = (turns + 48 * n, turns + 48 * n + 32);
        let virt = records + 3 * slots;
        let mut d = vec![0; virt];
        let at = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        put(&mut d, 8, &at(map));
        put(&mut d, 0x10, &[n as u8]);
        put(&mut d, 0x18, &at(records));
        put(&mut d, 0x20, &0x6000_0000u64.to_le_bytes());
        put(&mut d, 0x28, &at(records + slots));
        put(&mut d, 0x30, &at(records + 2 * slots));
        put(&mut d, 0x38, &at(turns));
        put(&mut d, 0x40, &0x0123_4567_89AB_CDEFu64.to_le_bytes());
        put(&mut d, map + 8, &[1, 1]);
        for (i, (bits, turn, tree)) in models.iter().enumerate() {
            put(&mut d, records + 8 * i, &(bits << 38 | tree.len() as u64).to_le_bytes());
            put(&mut d, turns + 48 * i, &words(&turn.map(f32::to_bits)));
            d.extend(tree);
        }
        d.resize(d.len() + 512, 0);
        (d, virt)
    }

    /// Two geometries of model 3 in lod 1, with 2 in bits 38 and 39 and 7 in bits 56 to 63.
    const BITS: u64 = 2 | 2 << 2 | 3 << 12 | 1 << 16 | 7 << 18;
    const TURNED: [f32; 12] = [0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

    #[test]
    fn a_tree_says_what_it_is_for() {
        let (d, virt) = made_up(&[(BITS, TURNED, made_up_tree()), (0, IDENTITY, vec![]), (2 << 2, IDENTITY, made_up_tree())]);
        let t = read(&d, virt).unwrap();
        let first = t.models[0].tree.as_ref().unwrap();
        let leaf = |geometry, opaque, first, second| Leaf { geometry, opaque, first, second };
        assert_eq!(first.leaves, [leaf(0, true, 0, Some(1)), leaf(0, true, 2, None), leaf(1, false, 0, None)]);
        assert!(t.models[1].tree.is_none() && t.models[2].tree.is_some());
        let v: serde_json::Value = serde_json::from_str(&to_json(&t)).unwrap();
        assert_eq!(v["geometry_hash"], "0123456789abcdef");
        assert_eq!(v["models"][0], serde_json::json!({
            "lod": 1, "model": 3, "+38": 2, "+56": 7, "rotation": [[0, 1, 0], [-1, 0, 0], [0, 0, 1]],
            "min": [-1, -2, 0], "max": [1, 2, 3.5], "triangles": 4, "boxes": 2, "levels": 2,
            "geometries": [{"triangles": 3, "opaque": true}, {"triangles": 1, "opaque": false}],
        }));
        assert_eq!(v["models"][1], serde_json::json!({"lod": 0, "model": 0, "+38": 0, "+56": 0}));
        assert_eq!(v["models"][2]["rotation"], serde_json::Value::Null);
    }

    #[test]
    fn one_leaf_needs_no_box() {
        let mut d = vec![0; 0x200];
        put(&mut d, 0x20, &words(&[0x200, 0, 0x100]));
        put(&mut d, 0x100, &words(&[0x8102_0006, 3, 0x1234, 1]));
        put(&mut d, 0x128, &words(&[0x100, 0, 0x80 / 64 << 3, 0x80, 0x40, 0x7F_7F7F]));
        put(&mut d, 0x180, &[0, 0, 0, 1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 9]);
        let t = tree(&d).unwrap();
        assert_eq!((t.leaves, t.boxes, t.levels), (vec![Leaf { geometry: 0, opaque: true, first: 0, second: None }], 0, 0));
        put(&mut d, 0x130, &words(&[0x80 / 64 << 3 | 5]));
        assert!(tree(&d).is_err(), "a root that is no leaf");
    }

    #[test]
    fn a_broken_tree_is_an_error() {
        let good = made_up_tree();
        assert!(tree(&good).is_ok());
        let bad = |o: usize, w: u32| {
            let mut d = good.clone();
            put(&mut d, 0x100 + o, &w.to_le_bytes());
            assert!(tree(&d).is_err(), "{w:#x} at {o:#x}");
        };
        bad(0, 0x8102_0007);
        bad(0x0C, 4);
        bad(0x10, f32::NAN.to_bits());
        bad(0x10, 2.0f32.to_bits());
        bad(0x30, 6 << 3 | 4); // the lower box as the root
        bad(0x40, 1); // the room for the parents has something in it
        bad(0x80 + 9, 0x0000_0101); // a pair without its flag
        bad(0x80 + 30, 0x0404_05FF); // two corners in one place
        bad(0x180, 5 << 24);
        bad(0x180, 1 << 24 | 1 << 6); // a bound of a child it does not have
        bad(0x184, 5 << 3); // no such leaf
        bad(0x184, 3 << 3); // the first leaf in no box
        bad(0x18C, 0x7C00); // a bound that is no number
        bad(0x1C8, 7 << 3 | 5); // the upper box in itself
        let (d, virt) = made_up(&[(BITS, IDENTITY, made_up_tree())]);
        assert!(read(&d, virt).is_ok());
        assert!(read(&made_up(&[(1 << 2, IDENTITY, made_up_tree())]).0, virt).is_err(), "a triangle of geometry 1 of 1");
        assert!(read(&made_up(&[(BITS, [2.0; 12], made_up_tree())]).0, virt).is_err(), "no rotation");
        for n in 0..d.len() - 512 {
            assert!(read(&d[..n], virt).is_err(), "cut at {n}");
        }
        for o in (0..d.len() - 512).step_by(4) {
            for v in [1u32, 0x40, 0x5000_0010, 0x8000_0000, u32::MAX] {
                let mut d = d.clone();
                put(&mut d, o, &v.to_le_bytes());
                let _ = read(&d, virt).map(|t| to_json(&t));
            }
        }
    }

    #[test]
    fn a_dictionary_names_the_trees() {
        let mut d = vec![0; 0xB8];
        let at = |o: u64| (0x5000_0000 + o).to_le_bytes();
        for (o, b) in [(8, at(0x40)), (0x18, 1u64.to_le_bytes()), (0x20, at(0x58)), (0x30, at(0x60)), (0x60, at(0x70)), (0x68, at(0x90))] {
            put(&mut d, o, &b);
        }
        for o in [0x28, 0x2A, 0x38, 0x3A] {
            d[o] = 2;
        }
        d[0x48] = 1;
        put(&mut d, 0x58, &words(&[0x10, 0x20]));
        put(&mut d, 0x80, &5u64.to_le_bytes());
        put(&mut d, 0xA0, &6u64.to_le_bytes());
        let list = dictionary(&d).unwrap();
        assert_eq!(list, [(0x10, 5), (0x20, 6)]);
        let names = |h: u32| (h == 0x10).then(|| "a_door".to_string());
        let v: serde_json::Value = serde_json::from_str(&dictionary_json(&list, &crate::psin::Dict(&names))).unwrap();
        assert_eq!(v["drawables"][0], serde_json::json!({"drawable": "a_door", "trees": "0000000000000005"}));
        assert_eq!(v["drawables"][1]["drawable"], "0x00000020");
        for (o, v) in [(0x28, 3u32), (0x58, 0x30), (0x70, 1), (0x80, 0), (0xB4, 1), (0x68, 0x5000_0070)] {
            let mut d = d.clone();
            put(&mut d, o, &v.to_le_bytes());
            assert!(dictionary(&d).is_err(), "{v:#x} at {o:#x}");
        }
        for n in 0..0xB0 {
            assert!(dictionary(&d[..n]).is_err(), "cut at {n}");
        }
    }

    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_ray_tracing_file() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        let n: [AtomicU64; 9] = Default::default();
        crate::tests::every(&["bdr", "bft"], |_, d, virt| {
            let t = read(d, virt)?;
            serde_json::from_str::<serde_json::Value>(&to_json(&t))?;
            n[0].fetch_add(t.models.len() as u64, Relaxed);
            for m in &t.models {
                let Some(t) = &m.tree else {
                    n[1].fetch_add(1, Relaxed);
                    continue;
                };
                let mut triangles: Vec<_> = t.leaves.iter().flat_map(|l| [Some(l.first), l.second].into_iter().flatten().map(|i| (l.geometry, i))).collect();
                n[2].fetch_add(triangles.len() as u64, Relaxed);
                triangles.sort_unstable();
                let all = triangles.len();
                triangles.dedup();
                n[3].fetch_add((all - triangles.len()) as u64, Relaxed);
                n[4].fetch_add(t.boxes as u64, Relaxed);
                n[8].fetch_add((t.boxes == 0) as u64, Relaxed);
                n[5].fetch_add(m.rotation.is_some() as u64, Relaxed);
                let mut kinds = vec![0u8; m.geometries];
                t.leaves.iter().for_each(|l| kinds[l.geometry as usize] |= 1 << l.opaque as u8);
                n[6].fetch_add(kinds.iter().filter(|&&k| k == 0).count() as u64, Relaxed);
                n[7].fetch_add(kinds.iter().filter(|&&k| k == 3).count() as u64, Relaxed);
            }
            Ok(())
        });
        println!("PASS models, those with no tree, triangles, triangles there twice, boxes, rotations, geometries with no triangle, geometries partly opaque, trees with no box: {n:?}");
        let drawables = AtomicU64::new(0);
        crate::tests::every(&["bdd"], |_, d, virt| {
            ensure!(d.len() == virt, "a physical block");
            let list = dictionary(d)?;
            serde_json::from_str::<serde_json::Value>(&dictionary_json(&list, &crate::psin::Dict(&|_| None)))?;
            drawables.fetch_add(list.len() as u64, Relaxed);
            Ok(())
        });
        println!("PASS drawables in dictionaries: {drawables:?}");
    }
}
