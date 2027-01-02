//! Navmeshes (type 79, `.znv`): where peds can walk, as polygons over a 128 m cell (docs/FORMAT.md,
//! "Type 79 (znv)").
//!
//! `navmesh[X][Y]` covers x `X * 128 - 32768` and y `Y * 128 - 32768`, 128 m each way; u32 +0xC8 is `Y * 512 + X`.
//! +0x70 (vertices, 6 bytes), +0x80 (indices, u16), +0x88 (adjacency, 12 bytes an index) and +0x98 (polygons, 44
//! bytes) are paged arrays. +0xA8 (links, 32 bytes) and +0xB8 (movable objects, 96 bytes) are plain ones. A vertex is
//! three u16 over the box at +0xA0 (minimum +0x00, maximum +0x10): `min + v / 65535 * (max - min)`.

use crate::audiosettings::{list as array, members};
use crate::world::R;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write;

pub struct Navmesh {
    /// The X and Y of its name; None for the navmesh of a vehicle, which is in the vehicle's own space.
    pub cell: Option<[u32; 2]>,
    pub positions: Vec<[f32; 3]>,
    pub polygons: Vec<Polygon>,
    pub links: Vec<Link>,
    pub objects: Vec<Object>,
}

pub struct Polygon {
    /// Its corners in order around it. A strip on the edge of the cell has 2.
    pub edges: Vec<Edge>,
    /// Its kinds, a bit for each of `KINDS`.
    pub kinds: u16,
    /// 0 for dry ground, 1 to 4 for water, 4 the deepest.
    pub depth: u32,
}

/// A corner and the edge from it to the next one.
#[derive(Debug, PartialEq)]
pub struct Edge {
    pub vertex: u32,
    /// The polygon on the other side.
    pub neighbour: Option<u32>,
    /// How far the corner is from the nearest edge with no neighbour and from the nearest movable object, in 1/32 m.
    pub clearance: [u8; 2],
}

/// What a polygon can be: the word of its 44 bytes and the bit.
pub const KINDS: [(&str, usize, u32); 12] = [
    ("water", 0x08, 7), ("road", 0x18, 13), ("main_road", 0x28, 17), ("highway", 0x28, 18), ("pavement", 0x18, 27), ("interior", 0x18, 9),
    ("foliage", 0x18, 25), ("shelter", 0x08, 3), ("isolated", 0x18, 10), ("escalator", 0x24, 17), ("object", 0x28, 0), ("cell_edge", 0x18, 11),
];

impl Polygon {
    pub fn is(&self, kind: &str) -> bool {
        KINDS.iter().position(|k| k.0 == kind).is_some_and(|i| self.kinds >> i & 1 != 0)
    }
}

/// A way to go from one polygon to another that is not a step: one way only.
pub struct Link {
    pub kind: &'static str,
    pub from: [f32; 3],
    pub from_polygon: u32,
    /// None when it leaves a vehicle: it ends on whatever is there. The height is not known when the link ends in another
    /// cell: it is packed over that cell's box.
    pub to: Option<([f32; 2], Option<f32>)>,
    pub to_polygon: Option<u32>,
    pub to_cell: Option<[u32; 2]>,
    /// How high to climb and how far to come down, in metres.
    pub climb: f32,
    pub drop: f32,
    /// In degrees, 0 is north and 90 is west.
    pub heading: f32,
}

const LINKS: [&str; 6] = ["ladder_up", "ladder_down", "climb_over", "climb_up", "drop_down", "jump"];

/// The place of something the game can move, as a flat outline with a bottom and a top.
pub struct Object {
    pub id: u64,
    pub position: [f32; 3],
    pub outline: Vec<[f32; 2]>,
    pub bottom: f32,
    pub top: f32,
    /// The outline is larger than the object, to leave room for a ped.
    pub grown: bool,
}

/// A paged array: u32 +0x08 its elements, +0x10 a table of { u64 pointer, u32 elements } a page, u32 +0x20 its pages.
fn paged<'a>(r: &R<'a>, o: usize, size: usize) -> Result<Vec<&'a [u8]>> {
    let Some(a) = r.ptr(o)? else { return Ok(Vec::new()) };
    let (n, pages) = (r.u32(a + 8)? as usize, r.u32(a + 0x20)? as usize);
    let Some(table) = r.ptr(a + 0x10)? else { return Ok(Vec::new()) };
    ensure!(n <= r.d.len() / size, "{n} elements of {size} bytes do not fit the data");
    let mut out = Vec::with_capacity(n);
    for p in 0..pages {
        let Some(at) = r.ptr(table + 16 * p)? else { continue };
        let k = r.u32(table + 16 * p + 8)? as usize;
        let page: &'a [u8] = r.d.get(at..at + k * size).with_context(|| format!("page {p} runs past the data"))?;
        ensure!(out.len() + k <= n, "the pages hold more than the {n} elements the array says");
        out.extend(page.chunks_exact(size));
    }
    ensure!(out.len() == n, "the pages hold {} elements, the array says {n}", out.len());
    Ok(out)
}

/// A plain array of `n` elements.
fn plain<'a>(r: &R<'a>, o: usize, n: usize, size: usize) -> Result<std::slice::ChunksExact<'a, u8>> {
    let at = if n == 0 { 0 } else { r.ptr(o)?.with_context(|| format!("no array at 0x{o:X}"))? };
    let bytes: &'a [u8] = r.d.get(at..at + n * size).with_context(|| format!("the array at 0x{o:X} runs past the data"))?;
    Ok(bytes.chunks_exact(size))
}

/// The numbers of an element. Its size is fixed, so they are always there.
fn u16_(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32_(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn cell_of(key: u32) -> [u32; 2] {
    [key % 512, key / 512]
}

fn corner_of(cell: [u32; 2]) -> [f32; 2] {
    cell.map(|v| v as f32 * CELL - 32768.0)
}

/// The side of a cell in metres.
const CELL: f32 = 128.0;

pub fn read(d: &[u8], virt: usize) -> Result<Navmesh> {
    let r = R { d, virt };
    let tree = r.ptr(0xA0)?.context("no box (+0xA0 is null)")?;
    let (lo, hi) = (r.f3(tree)?, r.f3(tree + 0x10)?);
    let place = |b: &[u8], o: usize| -> [f32; 3] { std::array::from_fn(|k| lo[k] + u16_(b, o + 2 * k) as f32 / 65535.0 * (hi[k] - lo[k])) };
    let (key, vehicle) = (r.u32(0xC8)?, r.u32(0x10)? & 4 != 0);
    let positions: Vec<[f32; 3]> = paged(&r, 0x70, 6)?.iter().map(|v| place(v, 0)).collect();
    let indices = paged(&r, 0x80, 2)?;
    let adjacency = paged(&r, 0x88, 12)?;
    ensure!(adjacency.len() == indices.len(), "{} edges for {} indices", adjacency.len(), indices.len());
    let mut polygons = Vec::new();
    for (i, p) in paged(&r, 0x98, 44)?.iter().enumerate() {
        let w = u32_(p, 4) as usize;
        let (first, n) = (w >> 4, w & 15);
        let corners = indices.get(first..first + n).with_context(|| format!("polygon {i} runs past the {} indices", indices.len()))?;
        let edges = corners.iter().zip(&adjacency[first..first + n]).map(|(v, a)| Edge {
            vertex: u16_(v, 0) as u32,
            neighbour: (u32_(a, 0) != u32::MAX).then(|| u16_(a, 4) as u32),
            clearance: [a[6], a[7]],
        });
        let edges: Vec<Edge> = edges.collect();
        ensure!(edges.iter().all(|e| (e.vertex as usize) < positions.len()), "polygon {i} names a vertex past the {}", positions.len());
        let kinds = KINDS.iter().enumerate().map(|(k, &(_, word, bit))| ((u32_(p, word) >> bit & 1) as u16) << k).sum();
        polygons.push(Polygon { edges, kinds, depth: u32_(p, 0x18) >> 17 & 7 });
    }
    // first the links that start in this cell, then those that end in it. One that does both is there twice, so only the
    // first part counts. A vehicle's navmesh has no second part
    let all = plain(&r, 0xA8, r.u32(0xD4)? as usize, 32)?;
    let here = |l: &&[u8], o: usize| u32_(l, o) == key;
    let inside = all.clone().filter(|l| here(l, 0x10) && here(l, 0x14)).count();
    let out = all.clone().filter(|l| here(l, 0x10)).count() - inside;
    let n = if vehicle { all.len() } else { inside / 2 + out };
    let mut links = Vec::with_capacity(n);
    for (i, l) in all.take(n).enumerate() {
        ensure!(here(&l, 0x10), "link {i} starts in navmesh {}, not in {key}", u32_(l, 0x10));
        let (flags, to_key) = (u32_(l, 0x18), u32_(l, 0x14));
        let kind = flags >> 20 & 15;
        let leaves = to_key == u32::MAX;
        let to_cell = (to_key != key && !leaves).then(|| cell_of(to_key));
        let to = match to_cell {
            _ if leaves => None,
            Some(cell) => {
                let corner = corner_of(cell);
                Some((std::array::from_fn(|k| corner[k] + u16_(l, 6 + 2 * k) as f32 / 65535.0 * CELL), None))
            }
            None => {
                let [x, y, z] = place(l, 6);
                Some(([x, y], Some(z)))
            }
        };
        links.push(Link {
            kind: (kind as usize).checked_sub(1).and_then(|k| LINKS.get(k)).with_context(|| format!("link {i} is of kind {kind}"))?,
            from: place(l, 0), from_polygon: u16_(l, 0x0C) as u32,
            to, to_polygon: (!leaves).then(|| u16_(l, 0x0E) as u32), to_cell,
            climb: (flags >> 3 & 63) as f32 / 16.0, drop: (flags >> 9 & 63) as f32 / 4.0,
            heading: l[0x1C] as f32 * 360.0 / 256.0,
        });
    }
    let mut objects = Vec::new();
    for (i, o) in plain(&r, 0xB8, r.u32(0xDC)? as usize, 96)?.enumerate() {
        let position: [f32; 3] = std::array::from_fn(|k| f32::from_bits(u32_(o, 8 + 4 * k)));
        let step = |at: usize| u16_(o, at) as i16 as f32 / 256.0;
        let n = o[0x15] as usize;
        ensure!(n == 4 || n == 8, "movable object {i} has {n} corners");
        objects.push(Object {
            id: u32_(o, 0) as u64 | (u32_(o, 4) as u64) << 32, position,
            outline: (0..n).map(|k| [position[0] + step(0x16 + 4 * k), position[1] + step(0x18 + 4 * k)]).collect(),
            bottom: position[2] - step(0x58), top: position[2] + step(0x56), grown: o[0x14] != 8,
        });
    }
    Ok(Navmesh { cell: (!vehicle).then(|| cell_of(key)), positions, polygons, links, objects })
}

/// A number to the centimetre. JSON has no word for one that is not finite: null.
fn num(v: f32) -> String {
    if v.is_finite() { ((v as f64 * 100.0).round() / 100.0 + 0.0).to_string() } else { "null".into() }
}

fn list(v: impl IntoIterator<Item = f32>) -> String {
    let v: Vec<String> = v.into_iter().map(num).collect();
    format!("[{}]", v.join(", "))
}

/// One line for each polygon, link and object: a cell has thousands of them.
pub fn to_json(n: &Navmesh) -> String {
    let mut s = String::from("{\n");
    if let Some([x, y]) = n.cell {
        let _ = write!(s, "  \"cell\": [{x}, {y}],\n  \"min\": {},\n  \"size\": {CELL},\n", list(corner_of([x, y])));
    }
    let lines = |s: &mut String, name: &str, lines: Vec<String>| {
        let _ = write!(s, "  \"{name}\": [");
        for (i, l) in lines.iter().enumerate() {
            let _ = write!(s, "{}\n    {{{l}}}", if i > 0 { "," } else { "" });
        }
        s.push_str(if lines.is_empty() { "]" } else { "\n  ]" });
    };
    lines(&mut s, "polygons", n.polygons.iter().map(|p| {
        let kinds: Vec<String> = KINDS.iter().filter(|k| p.is(k.0)).map(|k| format!("\"{}\"", k.0)).collect();
        let corners: Vec<String> = p.edges.iter().map(|e| list(n.positions[e.vertex as usize])).collect();
        let neighbours: Vec<String> = p.edges.iter().map(|e| e.neighbour.map_or("null".into(), |n| n.to_string())).collect();
        let mut l = format!("\"kinds\": [{}], \"corners\": [{}], \"neighbours\": [{}]", kinds.join(", "), corners.join(", "), neighbours.join(", "));
        if p.depth > 0 {
            let _ = write!(l, ", \"depth_class\": {}", p.depth);
        }
        // a strip on the edge of the cell has none
        if !p.is("cell_edge") {
            for (k, name) in ["clearance", "object_clearance"].iter().enumerate() {
                let _ = write!(l, ", \"{name}\": {}", list(p.edges.iter().map(|e| e.clearance[k] as f32 / 32.0)));
            }
        }
        l
    }).collect());
    s.push_str(",\n");
    lines(&mut s, "links", n.links.iter().map(|k| {
        let null = || "null".to_string();
        let to = k.to.map_or_else(null, |(xy, z)| list(xy.into_iter().chain(z)));
        let mut l = format!("\"kind\": \"{}\", \"from\": {}, \"to\": {to}, ", k.kind, list(k.from));
        let _ = write!(l, "\"from_polygon\": {}, \"to_polygon\": {}, ", k.from_polygon, k.to_polygon.map_or_else(null, |p| p.to_string()));
        if let Some([x, y]) = k.to_cell {
            let _ = write!(l, "\"to_cell\": [{x}, {y}], ");
        }
        let _ = write!(l, "\"climb\": {}, \"drop\": {}, \"heading\": {}", k.climb, k.drop, k.heading);
        l
    }).collect());
    s.push_str(",\n");
    lines(&mut s, "objects", n.objects.iter().map(|o| {
        let outline: Vec<String> = o.outline.iter().map(|&p| list(p)).collect();
        format!("\"id\": \"{:#x}\", \"position\": {}, \"outline\": [{}], \"bottom\": {}, \"top\": {}, \"grown\": {}", o.id, list(o.position), outline.join(", "), num(o.bottom), num(o.top), o.grown)
    }).collect());
    s.push_str("\n}\n");
    s
}

/// The bits of `mask` in the u32 at `at`, as they are in `to`.
pub struct Edit {
    at: usize,
    mask: u32,
    to: u32,
}

/// The kinds that go with something else in the file: the depth of the water, the objects, the shape.
const FIXED: [&str; 3] = ["water", "object", "cell_edge"];

/// What the JSON of a `.znv` changes in the file `d`: the kinds of polygons, the depth of their water, how far their corners are
/// from an edge and from an object, and the heights and the heading of links.
pub fn edits(d: &[u8], virt: usize, text: &str) -> Result<Vec<Edit>> {
    let new: Value = serde_json::from_str(text).context("not JSON")?;
    let n = read(d, virt)?;
    let old: Value = serde_json::from_str(&to_json(&n))?;
    let keys: Vec<&str> = old.as_object().context("not an object")?.keys().map(String::as_str).collect();
    let new = members(&new, &keys)?;
    for k in keys.iter().filter(|k| !["polygons", "links", "objects"].contains(k)) {
        ensure!(same(&old[k], &new[*k]), "{k:?} cannot be changed");
    }
    // the rows that are not the same: their number, the one of the file and the new one
    let rows = |k: &str| -> Result<Vec<(usize, &Value, &Value)>> {
        let (old, new) = (array(&old[k], k)?, array(&new[k], k)?);
        ensure!(old.len() == new.len(), "{k}: {} of them where the game's file has {}: none can be added or taken out", new.len(), old.len());
        Ok(old.iter().zip(new).enumerate().filter(|(_, (a, b))| !same(a, b)).map(|(i, (a, b))| (i, a, b)).collect())
    };
    if let Some((i, ..)) = rows("objects")?.first() {
        bail!("objects/{i}: the objects cannot be changed");
    }
    let r = R { d, virt };
    let at = |b: &[u8]| b.as_ptr() as usize - d.as_ptr() as usize;
    let mut out = Vec::new();
    let (polygons, adjacency) = (paged(&r, 0x98, 44)?, paged(&r, 0x88, 12)?);
    for (i, old, new) in rows("polygons")? {
        let first = (u32_(polygons[i], 4) >> 4) as usize;
        let edges: Vec<usize> = adjacency[first..first + n.polygons[i].edges.len()].iter().map(|a| at(a)).collect();
        polygon_edits(&n.polygons[i], at(polygons[i]), &edges, old, new, &mut out).with_context(|| format!("polygons/{i}"))?;
    }
    let links = rows("links")?;
    if links.is_empty() {
        return Ok(out);
    }
    // a link inside the cell is there twice, with the same bytes
    let all: Vec<&[u8]> = plain(&r, 0xA8, r.u32(0xD4)? as usize, 32)?.collect();
    let mut second: HashMap<&[u8], Vec<usize>> = HashMap::new();
    for l in all[n.links.len()..].iter().rev() {
        second.entry(l).or_default().push(at(l));
    }
    let mut places: Vec<Vec<usize>> = Vec::with_capacity(n.links.len());
    for (i, (l, link)) in all.iter().zip(&n.links).enumerate() {
        let mut of = vec![at(l)];
        if n.cell.is_some() && link.to_cell.is_none() {
            of.push(second.get_mut(l).and_then(Vec::pop).with_context(|| format!("links/{i} is not there a second time"))?);
        }
        places.push(of);
    }
    for (i, old, new) in links {
        link_edits(&n.links[i], &places[i], old, new, &mut out).with_context(|| format!("links/{i}"))?;
    }
    Ok(out)
}

/// The same JSON, where 1 is 1.0.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| same(a, b))),
        _ => a == b,
    }
}

/// The keys of a row that have changed. The others have to stay.
fn changed<'a>(old: &'a Value, new: &'a Value, may: &[&str]) -> Result<Vec<(&'a str, &'a Value, &'a Value)>> {
    let old = old.as_object().context("not an object")?;
    let new = members(new, &old.keys().map(String::as_str).collect::<Vec<_>>())?;
    let out: Vec<_> = old.iter().map(|(k, a)| (k.as_str(), a, &new[k])).filter(|(_, a, b)| !same(a, b)).collect();
    match out.iter().find(|c| !may.contains(&c.0)) {
        Some(c) => bail!("{:?} cannot be changed", c.0),
        None => Ok(out),
    }
}

/// A number in steps of 1 / `per`, `most` of them at most.
fn steps(v: &Value, per: f64, most: u32) -> Result<u32> {
    let n = v.as_f64().map(|v| (v * per).round()).filter(|n| (0.0..=most as f64).contains(n));
    n.map(|n| n as u32).with_context(|| format!("{v} is not a number from 0 to {}", num((most as f64 / per) as f32)))
}

fn polygon_edits(p: &Polygon, at: usize, edges: &[usize], old: &Value, new: &Value, out: &mut Vec<Edit>) -> Result<()> {
    for (key, old, new) in changed(old, new, &["kinds", "depth_class", "clearance", "object_clearance"])? {
        let new_list = || array(new, key);
        match key {
            "kinds" => {
                let mut kinds = 0u16;
                for k in new_list()? {
                    kinds |= 1 << KINDS.iter().position(|x| k == x.0).with_context(|| format!("{k} is not a kind of polygon"))?;
                }
                for (i, (name, word, bit)) in KINDS.iter().enumerate().filter(|(i, _)| (kinds ^ p.kinds) >> i & 1 != 0) {
                    ensure!(!FIXED.contains(name), "the kind {name:?} cannot be added or taken out");
                    out.push(Edit { at: at + word, mask: 1 << bit, to: ((kinds >> i & 1) as u32) << bit });
                }
            }
            "depth_class" => {
                let class = new.as_u64().filter(|c| (1..=4).contains(c)).with_context(|| format!("the depth class {new} is not 1, 2, 3 or 4"))?;
                out.push(Edit { at: at + 0x18, mask: 7 << 17, to: (class as u32) << 17 });
            }
            _ => {
                let (old, new, k) = (array(old, key)?, new_list()?, (key == "object_clearance") as usize);
                ensure!(new.len() == old.len(), "{key:?} has {} numbers and not {}", new.len(), old.len());
                for (i, (e, (_, new))) in p.edges.iter().zip(old.iter().zip(new)).enumerate().filter(|(_, (_, (a, b)))| !same(a, b)) {
                    ensure!(k == 1 || e.neighbour.is_some(), "{key:?} {i} stays 0: nothing is on the other side of that edge");
                    ensure!(k == 0 || e.neighbour.is_none() || !p.is("object"), "{key:?} {i} stays 0: an object stands on this polygon");
                    let shift = 16 + 8 * k;
                    out.push(Edit { at: edges[i] + 4, mask: 0xFF << shift, to: steps(new, 32.0, 255).with_context(|| format!("{key:?} {i}"))? << shift });
                }
            }
        }
    }
    Ok(())
}

fn link_edits(link: &Link, places: &[usize], old: &Value, new: &Value, out: &mut Vec<Edit>) -> Result<()> {
    let changed = changed(old, new, &["climb", "drop", "heading"])?;
    ensure!(link.to_cell.is_none(), "it ends in another cell, whose file has it too, so it cannot be changed");
    for (key, _, new) in changed {
        let (word, mask, to) = match key {
            "climb" => (0x18, 63 << 3, steps(new, 16.0, 63).context("climb")? << 3),
            "drop" => (0x18, 63 << 9, steps(new, 4.0, 63).context("drop")? << 9),
            // just under 360 is 0 again
            _ => (0x1C, 0xFF, new.as_f64().filter(|v| (0.0..360.0).contains(v)).map(|v| (v * 256.0 / 360.0).round() as u32 % 256).with_context(|| format!("the heading {new} is not a number from 0 to less than 360"))?),
        };
        out.extend(places.iter().map(|at| Edit { at: at + word, mask, to }));
    }
    Ok(())
}

/// The file `d` with `edits` written into it.
pub fn apply(d: &[u8], virt: usize, edits: &[Edit]) -> Result<Vec<u8>> {
    let mut out = d.to_vec();
    for e in edits {
        let v = u32_(&out, e.at) & !e.mask | e.to & e.mask;
        out[e.at..e.at + 4].copy_from_slice(&v.to_le_bytes());
    }
    if !edits.is_empty() {
        let n = read(&out, virt)?;
        let wrong = n.polygons.iter().position(|p| p.is("main_road") && !p.is("road") || p.is("highway") && !p.is("main_road"));
        if let Some(i) = wrong {
            bail!("polygons/{i}: a \"main_road\" has to be a \"road\" too, and a \"highway\" both of them");
        }
    }
    Ok(out)
}

/// The navmeshes over a box (x0, y0, x1, y1): their names, `navmesh[X][Y]`.
pub fn names(b: [f32; 4]) -> Vec<String> {
    let cell = |v: f32| ((v + 32768.0) / 128.0).floor() as i32;
    let mut out = Vec::new();
    for x in cell(b[0])..cell(b[2] - 0.01) + 1 {
        for y in cell(b[1])..cell(b[3] - 0.01) + 1 {
            out.push(format!("navmesh[{x}][{y}]"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_has_sixteen_navmeshes() {
        let n = names(crate::world::tile_box("n05_w12").unwrap());
        assert_eq!(n.len(), 16);
        assert_eq!((n[0].as_str(), n[15].as_str()), ("navmesh[208][272]", "navmesh[211][275]"));
    }

    /// The words of an element.
    fn words(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
    fn shorts(v: &[u16]) -> Vec<u8> {
        v.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// The cell [215][334] of one page each: a triangle of road and a strip of the cell's edge, a link inside the cell
    /// (twice) and one to the next cell, one movable object.
    fn made_up(vehicle: bool) -> Vec<u8> {
        let mut d = vec![0u8; 0x600];
        let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        let p = |o: usize| (0x5000_0000u64 + o as u64).to_le_bytes();
        // arrays at 0x100 (vertices), 0x140 (indices), 0x180 (adjacency), 0x1C0 (polygons); their page tables 0x30 after
        for (field, arr, n, data) in [(0x70, 0x100, 3u32, 0x200), (0x80, 0x140, 5, 0x220), (0x88, 0x180, 5, 0x240), (0x98, 0x1C0, 2, 0x280)] {
            put(field, &p(arr));
            put(arr + 8, &n.to_le_bytes());
            put(arr + 0x10, &p(arr + 0x30));
            put(arr + 0x20, &1u32.to_le_bytes());
            put(arr + 0x30, &p(data));
            put(arr + 0x38, &n.to_le_bytes());
        }
        let key: u32 = if vehicle { 0 } else { 334 * 512 + 215 };
        put(0x10, &(if vehicle { 7u32 } else { 3 }).to_le_bytes());
        put(0xC8, &key.to_le_bytes());
        put(0xA0, &p(0x300));
        put(0x300, &[-5248f32, 9984.0, 0.0, 0.0, -5120.0, 10112.0, 10.0].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
        put(0x200, &shorts(&[0, 0, 0, 65535, 0, 65535, 0, 65535, 0]));
        put(0x220, &shorts(&[2, 1, 0, 0, 2]));
        let none = [u32::MAX, 0xFFFF | 8 << 16, 2];
        put(0x240, &words(&[none, none, [key, 1 | 255 << 16 | 64 << 24, 0], [key, 0, 0xABCD_0000], none].concat()));
        put(0x280, &words(&[key, 3, 8, 0, 0, 0, 1 << 13, 0, 0, 0, 1 << 17]));
        put(0x280 + 44, &words(&[key, 3 << 4 | 2, 0, 0, 0, 0, 1 << 11 | 1 << 15, 0, 0, 0, 0]));
        let inside = [&shorts(&[0, 0, 65535, 65535, 0, 0, 0, 0])[..], &words(&[key, key, 4 << 20 | 9 << 9 | 24 << 3, 64])].concat();
        let out = [&shorts(&[65535, 0, 0, 65535, 0, 99, 0, 7])[..], &words(&[key, key + 1, 6 << 20, 192])].concat();
        let leaves = [&shorts(&[65535, 0, 0, 65535, 0, 0, 0, 65535])[..], &words(&[key, u32::MAX, 5 << 20 | 63 << 9, 0])].concat();
        let links = if vehicle { [&inside[..], &leaves].concat() } else { [&inside[..], &out, &inside].concat() };
        put(0xD4, &((links.len() / 32) as u32).to_le_bytes());
        put(0xA8, &p(0x400));
        put(0x400, &links);
        put(0xDC, &1u32.to_le_bytes());
        put(0xB8, &p(0x500));
        put(0x500, &words(&[0x89AB_CDEF, 0x0123_4567, (-5200f32).to_bits(), 10000f32.to_bits(), 5f32.to_bits()]));
        put(0x514, &[8, 4]);
        put(0x516, &shorts(&[256, 256, 0u16.wrapping_sub(256), 256, 0u16.wrapping_sub(256), 0u16.wrapping_sub(128), 256, 0u16.wrapping_sub(128)]));
        put(0x556, &shorts(&[512, 64]));
        d
    }

    #[test]
    fn a_navmesh_gives_its_polygons() {
        let d = made_up(false);
        let n = read(&d, d.len()).unwrap();
        assert_eq!(n.cell, Some([215, 334]));
        assert_eq!(n.positions, [[-5248.0, 9984.0, 0.0], [-5120.0, 9984.0, 10.0], [-5248.0, 10112.0, 0.0]]);
        let e = |vertex, neighbour, clearance| Edge { vertex, neighbour, clearance };
        assert_eq!(n.polygons[0].edges, [e(2, None, [8, 0]), e(1, None, [8, 0]), e(0, Some(1), [255, 64])]);
        assert_eq!(n.polygons[1].edges.iter().map(|e| (e.vertex, e.neighbour)).collect::<Vec<_>>(), [(0, Some(0)), (2, None)]);
        let v: serde_json::Value = serde_json::from_str(&to_json(&n)).unwrap();
        assert_eq!((&v["cell"], &v["min"], &v["size"]), (&serde_json::json!([215, 334]), &serde_json::json!([-5248, 9984]), &serde_json::json!(128)));
        assert_eq!(v["polygons"], serde_json::json!([
            {"kinds": ["road", "main_road", "shelter"], "corners": [[-5248, 10112, 0], [-5120, 9984, 10], [-5248, 9984, 0]], "neighbours": [null, null, 1],
             "clearance": [0.25, 0.25, 7.97], "object_clearance": [0, 0, 2]},
            {"kinds": ["cell_edge"], "corners": [[-5248, 9984, 0], [-5248, 10112, 0]], "neighbours": [0, null]},
        ]));
        // the second copy of the link inside the cell is left out
        assert_eq!(v["links"], serde_json::json!([
            {"kind": "climb_up", "from": [-5248, 9984, 10], "to": [-5120, 9984, 0], "from_polygon": 0, "to_polygon": 0, "climb": 1.5, "drop": 2.25, "heading": 90},
            {"kind": "jump", "from": [-5120, 9984, 0], "to": [-4992, 9984], "from_polygon": 0, "to_polygon": 7, "to_cell": [216, 334], "climb": 0, "drop": 0, "heading": 270},
        ]));
        assert_eq!(v["objects"], serde_json::json!([{"id": "0x123456789abcdef", "position": [-5200, 10000, 5],
            "outline": [[-5199, 10001], [-5201, 10001], [-5201, 9999.5], [-5199, 9999.5]], "bottom": 4.75, "top": 7, "grown": false}]));
    }

    #[test]
    fn a_vehicle_has_no_cell() {
        let d = made_up(true);
        let n = read(&d, d.len()).unwrap();
        assert_eq!((n.cell, n.links.len()), (None, 2));
        let v: serde_json::Value = serde_json::from_str(&to_json(&n)).unwrap();
        assert!(v.get("cell").is_none() && v["links"][0]["to"] == serde_json::json!([-5120, 9984, 0]));
        // the way off it has no end
        assert_eq!(v["links"][1], serde_json::json!({"kind": "drop_down", "from": [-5120, 9984, 0], "to": null, "from_polygon": 0, "to_polygon": null,
            "climb": 0, "drop": 15.75, "heading": 0}));
    }

    #[test]
    fn a_number_that_is_not_finite_is_null() {
        let mut n = read(&made_up(false), made_up(false).len()).unwrap();
        (n.objects[0].top, n.positions[0][2]) = (f32::NAN, f32::INFINITY);
        let v: serde_json::Value = serde_json::from_str(&to_json(&n)).unwrap();
        assert_eq!((&v["objects"][0]["top"], &v["polygons"][1]["corners"][0]), (&serde_json::Value::Null, &serde_json::json!([-5248, 9984, null])));
    }

    #[test]
    fn a_navmesh_cut_short_is_an_error() {
        let good = made_up(false);
        for n in 0..0x55A {
            // the page of an array that is not all there, or a table
            let _ = read(&good[..n], n);
        }
        assert!(read(&good[..0x500], 0x500).is_err());
        for o in (0..0x400).step_by(4) {
            for v in [0u32, 1, 0x5000_0010, 0x8000_0000, u32::MAX] {
                let mut d = good.clone();
                d[o..o + 4].copy_from_slice(&v.to_le_bytes());
                if let Ok(n) = read(&d, d.len()) {
                    to_json(&n);
                }
            }
        }
    }

    /// Everything that can change is another.
    fn change_all(n: &mut Navmesh) {
        let bit = |k: &str| 1 << KINDS.iter().position(|x| x.0 == k).unwrap();
        let roads: u16 = ["road", "main_road", "highway"].map(bit).iter().sum();
        let others: u16 = ["pavement", "interior", "foliage", "shelter", "isolated", "escalator"].map(bit).iter().sum();
        for p in &mut n.polygons {
            p.kinds = (p.kinds ^ others) & !roads | if p.is("highway") { 0 } else { roads };
            p.depth = if p.depth > 0 { 5 - p.depth } else { 0 };
            if !p.is("cell_edge") {
                let object = p.is("object");
                for e in &mut p.edges {
                    if e.neighbour.is_some() {
                        e.clearance[0] = !e.clearance[0];
                    }
                    if e.neighbour.is_none() || !object {
                        e.clearance[1] = !e.clearance[1];
                    }
                }
            }
        }
        for l in n.links.iter_mut().filter(|l| l.to_cell.is_none()) {
            (l.climb, l.drop, l.heading) = (63.0 / 16.0 - l.climb, 63.0 / 4.0 - l.drop, 255.0 * 360.0 / 256.0 - l.heading);
        }
    }

    #[test]
    fn a_navmesh_writes_back() {
        for vehicle in [false, true] {
            let d = made_up(vehicle);
            let mut n = read(&d, d.len()).unwrap();
            let text = to_json(&n);
            assert!(edits(&d, d.len(), &text).unwrap().is_empty());
            // the same numbers written another way
            assert!(edits(&d, d.len(), &text.replace("7.97", "7.970").replace("90}", "90.0}")).unwrap().is_empty());
            change_all(&mut n);
            let new = apply(&d, d.len(), &edits(&d, d.len(), &to_json(&n)).unwrap()).unwrap();
            assert!(to_json(&read(&new, new.len()).unwrap()) == to_json(&n) && to_json(&n) != text);
            assert_eq!(apply(&new, d.len(), &edits(&new, d.len(), &text).unwrap()).unwrap(), d);
            if !vehicle {
                assert!(new[0x400..0x420] == new[0x440..0x460] && new[0x400..0x420] != d[0x400..0x420], "both copies of the link");
                assert_eq!(new[0x420..0x440], d[0x420..0x440]);
            }
        }
    }

    #[test]
    fn two_mods_change_one_polygon() {
        let d = made_up(false);
        let text = to_json(&read(&d, d.len()).unwrap());
        let of = |from: &str, to: &str| {
            assert!(text.contains(from), "{from}");
            edits(&d, d.len(), &text.replacen(from, to, 1)).unwrap()
        };
        let mut all = of("\"shelter\"]", "\"shelter\", \"pavement\", \"foliage\"]");
        all.extend(of("\"main_road\", \"shelter\"]", "\"main_road\"]"));
        all.extend(of("\"clearance\": [0.25, 0.25, 7.97]", "\"clearance\": [0.25, 0.25, 1.01]"));
        let n = read(&apply(&d, d.len(), &all).unwrap(), d.len()).unwrap();
        let p = &n.polygons[0];
        assert_eq!(KINDS.iter().map(|k| k.0).filter(|k| p.is(k)).collect::<Vec<_>>(), ["road", "main_road", "pavement", "foliage"]);
        assert_eq!(p.edges[2].clearance, [32, 64]);
    }

    #[test]
    fn navmesh_changes_that_are_refused() {
        let d = made_up(false);
        let text = to_json(&read(&d, d.len()).unwrap());
        for (from, to, says) in [
            ("\"size\": 128", "\"size\": 64", "\"size\" cannot be changed"),
            ("\"objects\": [", "\"objects\": [{}, ", "objects: 2 of them where the game's file has 1: none can be added or taken out"),
            ("\"top\": 7", "\"top\": 8", "objects/0: the objects cannot be changed"),
            ("\"shelter\"]", "\"shelter\", \"lava\"]", "polygons/0: \"lava\" is not a kind of polygon"),
            ("\"shelter\"]", "\"shelter\", \"water\"]", "polygons/0: the kind \"water\" cannot be added or taken out"),
            ("[\"cell_edge\"]", "[]", "polygons/1: the kind \"cell_edge\" cannot be added or taken out"),
            ("[\"road\", ", "[", "polygons/0: a \"main_road\" has to be a \"road\" too, and a \"highway\" both of them"),
            ("[null, null, 1]", "[null, null, null]", "polygons/0: \"neighbours\" cannot be changed"),
            ("\"corners\": [[-5248, 10112, 0]", "\"corners\": [[-5248, 10112, 1]", "polygons/0: \"corners\" cannot be changed"),
            ("\"clearance\": [0.25, 0.25, 7.97]", "\"clearance\": [0.5, 0.25, 7.97]", "polygons/0: \"clearance\" 0 stays 0: nothing is on the other side of that edge"),
            ("\"clearance\": [0.25, 0.25, 7.97]", "\"clearance\": [0.25, 0.25, 8]", "polygons/0: \"clearance\" 2: 8 is not a number from 0 to 7.97"),
            ("\"clearance\": [0.25, 0.25, 7.97]", "\"clearance\": [0.25, 0.25]", "polygons/0: \"clearance\" has 2 numbers and not 3"),
            ("\"kind\": \"climb_up\"", "\"kind\": \"jump\"", "links/0: \"kind\" cannot be changed"),
            ("\"climb\": 1.5", "\"climb\": 4", "links/0: climb: 4 is not a number from 0 to 3.94"),
            ("\"drop\": 2.25", "\"drop\": -1", "links/0: drop: -1 is not a number from 0 to 15.75"),
            ("\"heading\": 90", "\"heading\": 360", "links/0: the heading 360 is not a number from 0 to less than 360"),
            ("\"heading\": 270", "\"heading\": 90", "links/1: it ends in another cell, whose file has it too, so it cannot be changed"),
        ] {
            assert!(text.contains(from), "{from}");
            let got = edits(&d, d.len(), &text.replacen(from, to, 1)).and_then(|e| apply(&d, d.len(), &e));
            assert_eq!(got.err().map(|e| format!("{e:#}")).as_deref(), Some(says), "{to}");
        }
    }

    /// Every navmesh (VICERPF_GAME_DIR): its own JSON changes nothing. With everything changed that can be, the new file reads
    /// as that, and the first JSON makes the first file of it again.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn game_navmeshes_write_back() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        let seen: [AtomicUsize; 4] = Default::default();
        crate::tests::every(&["nv"], |_, d, virt| {
            let mut n = read(d, virt)?;
            let text = to_json(&n);
            ensure!(edits(d, virt, &text)?.is_empty(), "its own JSON changes it");
            let strips = n.polygons.iter().filter(|p| p.is("cell_edge") && p.kinds.count_ones() > 1).count();
            change_all(&mut n);
            let to = to_json(&n);
            let new = apply(d, virt, &edits(d, virt, &to)?)?;
            ensure!(to_json(&read(&new, virt)?) == to, "the new file reads as something else");
            ensure!(apply(&new, virt, &edits(&new, virt, &text)?)? == d, "the first file does not come back");
            for (s, k) in seen.iter().zip([1, n.polygons.len(), n.links.iter().filter(|l| l.to_cell.is_none()).count(), strips]) {
                s.fetch_add(k, Relaxed);
            }
            Ok(())
        });
        println!("PASS files, polygons, links changed; strips on the edge of a cell with a kind: {seen:?}");
        assert!(seen.iter().take(3).all(|s| s.load(Relaxed) > 0));
    }

    /// Every navmesh (VICERPF_GAME_DIR): its box is the one its name gives, every corner of a polygon lies in the polygon's
    /// own box and what is known of the kinds holds.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_navmesh() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        let n: [AtomicU64; 17] = Default::default();
        let add = |i: usize, v: usize| n[i].fetch_add(v as u64, Relaxed);
        let kinds: [AtomicU64; KINDS.len()] = Default::default();
        let links: [AtomicU64; LINKS.len()] = Default::default();
        crate::tests::every(&["nv"], |name, d, virt| {
            let r = R { d, virt };
            let m = read(d, virt)?;
            let tree = r.ptr(0xA0)?.context("no box")?;
            let (lo, hi) = (r.f3(tree)?, r.f3(tree + 0x10)?);
            if let Some(cell) = m.cell {
                let c = corner_of(cell);
                ensure!([lo[0], lo[1]] == c && [hi[0], hi[1]] == c.map(|v| v + CELL), "cell {cell:?} is at {lo:?} to {hi:?}");
                let named = vicerpf_core::hash::name64(&format!("navmesh[{}][{}]", cell[0], cell[1]));
                add(5, (name == format!("{named:016x}.znv")) as usize);
            } else {
                add(6, 1);
            }
            ensure!(m.polygons.len() == r.u32(0xC4)? as usize && m.positions.len() == r.u32(0xC0)? as usize, "other counts in the header");
            let (mut outside, mut water) = (0, false);
            for (i, (p, raw)) in m.polygons.iter().zip(paged(&r, 0x98, 44)?).enumerate() {
                let b: [f32; 6] = std::array::from_fn(|k| u16_(raw, 12 + 2 * k) as i16 as f32);
                outside += p.edges.iter().map(|e| m.positions[e.vertex as usize]).any(|q| (0..3).any(|k| q[k] < b[2 * k] - 1.05 || q[k] > b[2 * k + 1] + 1.05)) as usize;
                for (k, c) in kinds.iter().enumerate() {
                    c.fetch_add((p.kinds >> k & 1) as u64, Relaxed);
                }
                water |= p.is("water");
                let strip = p.is("cell_edge");
                ensure!(p.edges.len() > 2 || (strip && p.edges.len() == 2), "a polygon of {} corners", p.edges.len());
                if strip {
                    // it stands on a side of the cell, so from above it is a line
                    let at = |e: &Edge, k: usize| m.positions[e.vertex as usize][k];
                    let line = (0..2).any(|k| p.edges.iter().all(|e| (at(e, k) - at(&p.edges[0], k)).abs() < 0.01));
                    add(9 + 2 * (p.edges.len() > 2) as usize + line as usize, 1);
                }
                ensure!(p.is("water") == (p.depth > 0) && p.depth <= 4, "water of depth class {}", p.depth);
                ensure!(p.is("main_road") <= p.is("road") && p.is("highway") <= p.is("main_road"), "a highway that is no road");
                for e in &p.edges {
                    if let Some(there) = e.neighbour.and_then(|n| m.polygons.get(n as usize)) {
                        add(14 + there.edges.iter().any(|b| b.neighbour == Some(i as u32)) as usize, 1);
                    }
                    ensure!(e.neighbour.is_none_or(|n| (n as usize) < m.polygons.len()), "a neighbour past the polygons");
                    if !strip && e.neighbour.is_none() {
                        ensure!(e.clearance[0] == 0, "clearance {} on an edge with no neighbour", e.clearance[0]);
                    }
                    if !strip && e.neighbour.is_some() && p.is("object") {
                        ensure!(e.clearance[1] == 0, "{} from an object that stands here", e.clearance[1]);
                    }
                }
            }
            ensure!(water == (r.u32(0x10)? & 8 != 0) && !m.links.is_empty() <= (r.u32(0x10)? & 2 != 0), "other flags in the header");
            if m.cell.is_some() {
                ensure!(outside == 0, "{outside} polygons are not in their own box");
            }
            add(7, outside);
            for l in &m.links {
                links[LINKS.iter().position(|k| *k == l.kind).context("a kind")?].fetch_add(1, Relaxed);
                ensure!((l.from_polygon as usize) < m.polygons.len(), "a link from no polygon");
                let Some((to, z)) = l.to else {
                    ensure!(m.cell.is_none(), "a {} link with no end", l.kind);
                    add(13, 1);
                    continue;
                };
                if let Some(z) = z {
                    ensure!(l.to_polygon.is_some_and(|p| (p as usize) < m.polygons.len()), "a link to no polygon");
                    // the two heights are cut to 1/16 m and 1/4 m, and stop at 63 steps
                    let most = l.climb < 3.9 && l.drop < 15.7;
                    add(3, most as usize);
                    add(4, (most && (z - l.from[2] - l.climb + l.drop).abs() < 0.4) as usize);
                } else {
                    let far = (0..2).map(|k| (lo[k] - to[k]).max(to[k] - hi[k]).max(0.0)).fold(0.0, f32::max);
                    // the longest is a sloping ladder of 27 m, 9.4 m out
                    ensure!(far < 32.0, "a link ends {far} m from its cell");
                    add(8, 1);
                    add(16, (far >= 1.5) as usize);
                }
            }
            add(0, m.polygons.len());
            add(1, m.links.len());
            add(2, m.objects.len());
            serde_json::from_str::<serde_json::Value>(&to_json(&m))?;
            Ok(())
        });
        println!("PASS polygons, links, objects; links with both heights, those that fit the ends; files named after their cell, of vehicles; polygons outside their box; links out of the cell; strips of 2 corners not on a line, on one, of more corners not on a line, on one; links off a vehicle; edges whose neighbour does not name them back, that do; links that end 1.5 m or more out of the cell: {n:?}");
        println!("{:?}\n{:?}", KINDS.iter().map(|k| k.0).zip(&kinds).collect::<Vec<_>>(), LINKS.iter().zip(&links).collect::<Vec<_>>());
    }
}
