//! Named motions (`.zpm`, type 70) to JSON: which clips a motion blends, by which parameters, and where on them each
//! clip has its full weight. The format is in docs/FORMAT.md, "Motions (type 70)". Reading only.

use crate::clip::{f32_at, ptr, u16_at, u32_at};
use crate::psin::Dict;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use vicerpf_core::hash::joaat;

/// The places of the items of a list: a pointer, then its count as a u16 (and once more as the room it has).
fn list(d: &[u8], o: usize, size: usize) -> Result<Vec<usize>> {
    let (n, room) = (u16_at(d, o + 8)? as usize, u16_at(d, o + 10)? as usize);
    ensure!(n <= room, "a list of {n} with room for {room}");
    if n == 0 {
        return Ok(Vec::new());
    }
    let at = ptr(d, o).context("a list that points nowhere")?;
    ensure!(at + n * size <= d.len(), "a list runs past the end");
    Ok((0..n).map(|i| at + i * size).collect())
}

/// A number as JSON has it: the shortest that reads back the same, null when it is not finite.
fn num(v: f32) -> Value {
    if v.is_finite() { format!("{v}").parse::<f64>().map_or(Value::Null, Value::from) } else { Value::Null }
}

fn floats(d: &[u8], o: usize, n: usize) -> Result<Vec<Value>> {
    (0..n).map(|i| f32_at(d, o + 4 * i).map(num)).collect()
}

fn text(d: &[u8], o: usize) -> Result<&str> {
    let at = ptr(d, o).context("a name that points nowhere")?;
    let n = d[at..].iter().position(|&b| b == 0).context("a name runs past the end")?;
    std::str::from_utf8(&d[at..at + n]).context("a name that is not text")
}

/// A curve: pairs of numbers.
fn curve(d: &[u8], o: usize) -> Result<Vec<Value>> {
    list(d, o, 8)?.into_iter().map(|a| Ok(Value::from(floats(d, a, 2)?))).collect()
}

/// How a part turns its phase, 0 to 1, into each clip's time.
fn time(d: &[u8], o: usize, clips: usize) -> Result<Value> {
    let rows: Vec<Value> = match u32_at(d, o + 8)? {
        1 => list(d, o + 0x10, 4)?.into_iter().map(|a| f32_at(d, a).map(num)).collect::<Result<_>>()?,
        2 => list(d, o + 0x10, 0x20)?.into_iter().map(|a| Ok(json!({"curve": curve(d, a)?, "from": num(f32_at(d, a + 0x10)?), "to": num(f32_at(d, a + 0x14)?), "seconds": num(f32_at(d, a + 0x18)?)}))).collect::<Result<_>>()?,
        k => bail!("a time of kind {k}"),
    };
    ensure!(rows.len() == clips, "times for {} of {clips} clips", rows.len());
    Ok(rows.into())
}

/// The corners of the cells: `[point, weight of 127]` for each point with a weight. A cell of a flat grid has 4
/// corners of 3, one of a grid with layers has 8 corners of 4, and its list counts halves and has one cell to spare.
fn cells(d: &[u8], o: usize, layers: bool, points: usize) -> Result<Vec<Value>> {
    let (corners, each) = if layers { (8, 4) } else { (4, 3) };
    let mut at = list(d, o, if layers { 32 } else { 24 })?;
    if layers {
        ensure!(at.len() >= 2 && at.len() % 2 == 0, "{} halves of cells", at.len());
        at.truncate(at.len() - 2);
        at = at.into_iter().step_by(2).collect();
    }
    at.into_iter().map(|a| {
        (0..corners).map(|c| {
            let mut out = Vec::new();
            for i in 0..each {
                let v = u16_at(d, a + 2 * (c * each + i))?;
                if v & 0x7F != 0 {
                    ensure!(((v >> 7) as usize) < points, "a cell names point {} of {points}", v >> 7);
                    out.push(json!([v >> 7, v & 0x7F]));
                }
            }
            Ok(Value::from(out))
        }).collect::<Result<Vec<_>>>().map(Value::from)
    }).collect()
}

/// The grid at `o` and its cells: the number of the first and the last line of each side, and the size of a cell.
fn grid(d: &[u8], o: usize, sides: usize, cells: Vec<Value>) -> Result<Value> {
    let g: Vec<i64> = (2..8).map(|i| u32_at(d, o + 4 * i).map(|v| v as i32 as i64)).collect::<Result<_>>()?;
    let n = |i: usize| g[2 * i + 1] - g[2 * i];
    ensure!((0..3).all(|i| (1..=0xFFFF).contains(&n(i))) && n(0) * n(1) * n(2) == cells.len() as i64, "a grid of {g:?} with {} cells", cells.len());
    ensure!(u32_at(d, o)? as usize == cells.len() && u32_at(d, o + 4)? as i64 == n(0) * n(1), "a grid whose counts differ");
    let lines: Vec<Value> = (0..sides).map(|i| json!([g[2 * i], g[2 * i + 1]])).collect();
    Ok(json!({"lines": lines, "cell_size": floats(d, o + 0x38, sides)?, "cells": cells}))
}

/// How much each point weighs for the values of the parameters.
fn weights(d: &[u8], o: usize, points: usize, named: &dyn Fn(u32) -> String) -> Result<Value> {
    let kind = u32_at(d, o + 8)?;
    let params: Vec<Value> = list(d, o + 0x10, 8)?.into_iter().map(|a| {
        let (slot, part) = (u16_at(d, a + 4)?, u16_at(d, a + 6)?);
        Ok(json!({"name": named(u32_at(d, a)?), "slot": slot, "part": part}))
    }).collect::<Result<_>>()?;
    let want = match kind { 1 => 0, 3 => 1, 4 => 2, 5 => 3, 6 => 4, 8 => 5, k => bail!("weights of kind {k}") };
    ensure!(params.len() == want, "weights of kind {kind} with {} parameters", params.len());
    let ranges = |at: usize, n: usize| -> Result<Vec<Value>> { (0..n).map(|i| floats(d, at + 8 * i, 2).map(Value::from)).collect() };
    let grids = || -> Result<Vec<Value>> {
        let (c, g) = (list(d, o + 0x20, 16)?, list(d, o + 0x30, 0x50)?);
        ensure!(c.len() == g.len(), "{} grids with the cells of {}", g.len(), c.len());
        c.into_iter().zip(g).map(|(c, g)| grid(d, g, 3, cells(d, c, true, points)?)).collect()
    };
    let same = |at: usize| -> Result<()> {
        let n = u32_at(d, o + at)? as usize;
        ensure!(n == points, "weights for {n} of {points} points");
        Ok(())
    };
    Ok(match kind {
        1 => json!({"parameters": params}),
        3 => {
            let at: Vec<Value> = list(d, o + 0x20, 8)?.into_iter().map(|a| {
                let p = u32_at(d, a)?;
                ensure!((p as usize) < points, "a place for point {p} of {points}");
                Ok(json!([p, num(f32_at(d, a + 4)?)]))
            }).collect::<Result<_>>()?;
            json!({"parameters": params, "ranges": ranges(o + 0x30, 1)?, "places": at})
        }
        4 | 5 => {
            same(0x90)?;
            let sides = kind as usize - 2;
            json!({"parameters": params, "ranges": ranges(o + 0x94, sides)?, "grid": grid(d, o + 0x40, sides, cells(d, o + 0x30, kind == 5, points)?)?})
        }
        6 => {
            same(0x50)?;
            let at = list(d, o + 0x40, 4)?.into_iter().map(|a| f32_at(d, a).map(num)).collect::<Result<Vec<_>>>()?;
            let grids = grids()?;
            ensure!(at.len() == grids.len(), "{} places for {} grids", at.len(), grids.len());
            json!({"parameters": params, "grid_places": at, "grids": grids})
        }
        _ => {
            let grids = grids()?;
            let of = grid(d, o + 0x50, 2, cells(d, o + 0x40, false, grids.len())?)?;
            json!({"parameters": params, "grid_of_grids": of, "grids": grids})
        }
    })
}

/// One motion, a line for each of its parts.
fn motion(d: &[u8], o: usize, named: &dyn Fn(u32) -> String) -> Result<String> {
    let q = |s: &str| Value::from(s).to_string();
    let (kind, at) = (u32_at(d, o + 0x58)?, |i: usize| ptr(d, i).context("a part that points nowhere"));
    let refs = list(d, o + 0x60, 16)?;
    let info = list(d, o + 0x70, 0x28)?;
    ensure!(refs.len() == info.len(), "{} clips with the lengths of {}", refs.len(), info.len());
    let clips: Vec<String> = refs.iter().zip(&info).map(|(&r, &i)| {
        Ok(format!("          {}", json!({"clip": named(u32_at(d, r + 8)?), "dictionary": named(u32_at(d, r + 12)?), "seconds": num(f32_at(d, i)?), "times": curve(d, i + 8)?})))
    }).collect::<Result<_>>()?;
    let mut all = 0;
    let points: Vec<Value> = list(d, o + 0x90, 16)?.into_iter().map(|p| {
        let clips = list(d, p, 12)?;
        all += clips.len();
        ensure!(all <= 1 << 18, "a motion whose points name more than {all} clips");
        clips.into_iter().map(|a| {
            let c = u32_at(d, a)?;
            ensure!((c as usize) < refs.len(), "a point names clip {c} of {}", refs.len());
            Ok(json!([c, num(f32_at(d, a + 4)?), num(f32_at(d, a + 8)?)]))
        }).collect::<Result<Vec<_>>>().map(Value::from)
    }).collect::<Result<_>>()?;
    let part = |t: usize, w: usize, clip: usize, clips: usize, point: usize, n: usize| -> Result<String> {
        ensure!(clip + clips <= refs.len() && point + n <= points.len(), "a part of clips and points that are not there");
        Ok(format!("          {}", json!({"first_clip": clip, "clips": clips, "first_point": point, "points": n, "times": time(d, at(t)?, clips)?, "weights": weights(d, at(w)?, n, named)?})))
    };
    let (parts, layers) = match kind {
        1 => (vec![part(o + 0x130, o + 0x138, 0, refs.len(), 0, points.len())?], Vec::new()),
        2 => {
            let parts = list(d, o + 0x120, 0x38)?.into_iter().map(|e| {
                let v: Vec<usize> = (0..4).map(|i| u32_at(d, e + 0x20 + 4 * i).map(|x| x as usize)).collect::<Result<_>>()?;
                part(e + 0x10, e + 0x18, v[0], v[1], v[2], v[3])
            }).collect::<Result<_>>()?;
            let layers = list(d, o + 0x130, 8)?.into_iter().map(|l| u32_at(d, at(l)? + 8)).collect::<Result<_>>()?;
            (parts, layers)
        }
        k => bail!("a motion of kind {k}"),
    };
    let points: Vec<String> = points.iter().map(|p| p.to_string()).collect();
    Ok(format!("      {{\"name\": {}, \"kind\": {kind}, \"layer_kinds\": {},\n        \"clips\": [\n{}\n        ],\n        \"points\": [{}],\n        \"parts\": [\n{}\n        ]}}",
        q(text(d, o + 0x30)?), json!(layers), clips.join(",\n"), points.join(", "), parts.join(",\n")))
}

/// The motions of a `.zpm` as JSON. `d` is its virtual block.
pub fn to_json(d: &[u8], names: &Dict) -> Result<String> {
    let named = |h: u32| (names.0)(h).unwrap_or_else(|| format!("0x{h:08X}"));
    let name = crate::animdict::text(d, 0x38)?;
    ensure!(u32_at(d, 0x68)? == joaat(&name), "{name} has another name's hash");
    let dicts: Vec<String> = list(d, 0x70, 16)?.into_iter().map(|a| u32_at(d, a + 8).map(named)).collect::<Result<_>>()?;
    let (buckets, count) = (u32_at(d, 0x50)? as usize, u32_at(d, 0x58)? as usize);
    ensure!(buckets <= d.len() / 8 && count <= d.len() / 24, "{name}: {buckets} buckets, {count} motions");
    let (mut motions, mut size) = (Vec::new(), 0);
    if buckets > 0 {
        let pb = ptr(d, 0x48).context("motions without their buckets")?;
        for b in 0..buckets {
            let mut next = ptr(d, pb + 8 * b);
            while let Some(n) = next {
                ensure!(motions.len() < count, "{name} has more motions than its count, {count}");
                let o = ptr(d, n + 8).context("a motion that points nowhere")?;
                let m = motion(d, o, &named).with_context(|| format!("{name}: {}", text(d, o + 0x30).unwrap_or("a motion")))?;
                size += m.len();
                ensure!(size <= 1 << 28, "{name}: more than {size} bytes of JSON");
                motions.push(m);
                next = ptr(d, n + 16);
            }
        }
    }
    ensure!(motions.len() == count, "{name} has {} motions, its count says {count}", motions.len());
    Ok(format!("{{\n  \"name\": {},\n  \"dictionaries\": {},\n  \"motions\": [\n{}\n  ]\n}}\n", Value::from(name), json!(dicts), motions.join(",\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: u64 = 0x5000_0000;

    /// A block that grows: each piece goes to the next multiple of 16.
    struct Block(Vec<u8>);

    impl Block {
        fn add(&mut self, b: &[u8]) -> usize {
            self.0.resize(self.0.len().next_multiple_of(16), 0);
            let at = self.0.len();
            self.0.extend(b);
            at
        }
        fn put(&mut self, o: usize, b: &[u8]) {
            self.0[o..o + b.len()].copy_from_slice(b);
        }
        fn point(&mut self, o: usize, to: usize) {
            self.put(o, &(B + to as u64).to_le_bytes());
        }
        fn list(&mut self, o: usize, items: &[Vec<u8>]) {
            let at = self.add(&items.concat());
            self.point(o, at);
            self.put(o + 8, &[items.len() as u16, items.len() as u16].map(u16::to_le_bytes).concat());
        }
        fn floats(&mut self, o: usize, v: &[f32]) {
            self.put(o, &floats_of(v));
        }
        fn grid(&mut self, o: usize, n: [u32; 3]) {
            let head = [n[0] * n[1] * n[2], n[0] * n[1], 0, n[0], 0, n[1], 0, n[2]];
            self.put(o, &head.map(u32::to_le_bytes).concat());
            self.floats(o + 0x38, &[0.5, 0.25, 2.0]);
        }
    }

    fn floats_of(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn param(name: &str) -> Vec<u8> {
        [&joaat(name).to_le_bytes()[..], &1u16.to_le_bytes(), &0xFFFFu16.to_le_bytes()].concat()
    }

    /// A corner whose weight is all on one point.
    fn corner(point: u16, each: usize) -> Vec<u8> {
        (0..each).flat_map(|i| if i == 0 { point << 7 | 127 } else { 0 }.to_le_bytes()).collect()
    }

    /// A cell of a grid with layers, as its two halves.
    fn deep(points: [u16; 8]) -> Vec<Vec<u8>> {
        points.chunks(4).map(|h| h.iter().flat_map(|&p| corner(p, 4)).collect()).collect()
    }

    /// Weights of `kind` over two points, and where their object is.
    fn made_up_weights(b: &mut Block, kind: u32) -> usize {
        let o = b.add(&[0; 0xC0]);
        b.put(o + 8, &kind.to_le_bytes());
        let names = ["speed", "slope", "turn", "lean", "height"];
        let n = match kind { 1 => 0, 3 => 1, 4 => 2, 5 => 3, 6 => 4, _ => 5 };
        if n > 0 {
            b.list(o + 0x10, &names[..n].iter().map(|x| param(x)).collect::<Vec<_>>());
        }
        let spare = || vec![vec![0u8; 32]; 2];
        let flat = |p: [u16; 4]| p.iter().flat_map(|&p| corner(p, 3)).collect::<Vec<u8>>();
        match kind {
            3 => {
                b.list(o + 0x20, &[(0u32, 0.0f32), (1, 2.5)].map(|(p, x)| [p.to_le_bytes(), x.to_le_bytes()].concat()));
                b.floats(o + 0x30, &[0.0, 2.5]);
            }
            4 => {
                b.list(o + 0x30, &[flat([0, 1, 0, 1])]);
                b.grid(o + 0x40, [1, 1, 1]);
                b.put(o + 0x90, &2u32.to_le_bytes());
                b.floats(o + 0x94, &[0.0, 1.0, -1.0, 1.0]);
            }
            5 => {
                b.list(o + 0x30, &[deep([0, 1, 0, 1, 1, 1, 1, 1]), deep([1; 8]), spare()].concat());
                b.grid(o + 0x40, [1, 2, 1]);
                b.put(o + 0x90, &2u32.to_le_bytes());
            }
            6 | 8 => {
                let cells: Vec<Vec<u8>> = [0u16, 1].map(|p| {
                    let at = b.add(&[0; 16]);
                    b.list(at, &[deep([p; 8]), spare()].concat());
                    b.0[at..at + 16].to_vec()
                }).to_vec();
                b.list(o + 0x20, &cells);
                let grids = b.add(&[0; 0xA0]);
                b.grid(grids, [1, 1, 1]);
                b.grid(grids + 0x50, [1, 1, 1]);
                b.point(o + 0x30, grids);
                b.put(o + 0x38, &[2, 0, 2, 0]);
                if kind == 6 {
                    b.list(o + 0x40, &[floats_of(&[0.0]), floats_of(&[1.5])]);
                    b.put(o + 0x50, &2u32.to_le_bytes());
                } else {
                    b.list(o + 0x40, &[flat([0, 1, 1, 0])]);
                    b.grid(o + 0x50, [1, 1, 1]);
                }
            }
            _ => {}
        }
        o
    }

    /// A made-up file of one motion over two clips: of one part, or (`parts`) of two parts and a layer.
    fn made_up(kind: u32, parts: bool) -> Vec<u8> {
        let mut b = Block(vec![0; 0xB0]);
        let name = "move_made_up";
        let at = b.add(name.as_bytes());
        b.point(0x38, at);
        b.put(0x40, &(name.len() as u16).to_le_bytes());
        b.put(0x50, &1u32.to_le_bytes());
        b.put(0x58, &1u32.to_le_bytes());
        b.put(0x68, &joaat(name).to_le_bytes());
        b.list(0x70, &[[&[0u8; 8][..], &joaat("clip_made_up").to_le_bytes(), &[0; 4]].concat()]);
        let o = b.add(&[0; 0x140]);
        let node = b.add(&[0; 0x18]);
        b.point(node + 8, o);
        let buckets = b.add(&[0; 8]);
        b.point(buckets, node);
        b.point(0x48, buckets);
        let path = b.add(b"pack:/walk.motion\0");
        b.point(o + 0x30, path);
        b.put(o + 0x58, &if parts { 2u32 } else { 1 }.to_le_bytes());
        b.list(o + 0x60, &["walk", "run"].map(|c| [&[0u8; 8][..], &joaat(c).to_le_bytes(), &joaat("clip_made_up").to_le_bytes()].concat()));
        b.list(o + 0x70, &[1.0f32, 0.5].map(|s| [floats_of(&[s, s]), vec![0; 0x20]].concat()));
        let info = ptr(&b.0, o + 0x70).unwrap();
        b.list(info + 8, &[floats_of(&[0.0, 0.0]), floats_of(&[1.0, 1.0])]);
        let points: Vec<Vec<u8>> = [0u32, 1].map(|c| {
            let at = b.add(&[0; 16]);
            b.list(at, &[[&c.to_le_bytes()[..], &floats_of(&[1.0, 1.0])].concat()]);
            b.0[at..at + 16].to_vec()
        }).to_vec();
        b.list(o + 0x90, &points);
        let time = b.add(&[0; 0x20]);
        b.put(time + 8, &1u32.to_le_bytes());
        b.list(time + 0x10, &[floats_of(&[1.0]), floats_of(&[0.5])]);
        let w = made_up_weights(&mut b, kind);
        if parts {
            let time2 = b.add(&[0; 0x20]);
            b.put(time2 + 8, &2u32.to_le_bytes());
            b.list(time2 + 0x10, &[[vec![0; 0x10], floats_of(&[0.0, 0.25, 0.25]), vec![0; 4]].concat()]);
            let w2 = b.add(&[0; 0x20]);
            b.put(w2 + 8, &1u32.to_le_bytes());
            let e = b.add(&[0; 0x70]);
            for (e, t, w, r) in [(e, time, w, [0u32, 2, 0, 2]), (e + 0x38, time2, w2, [1, 1, 1, 1])] {
                b.point(e + 0x10, t);
                b.point(e + 0x18, w);
                b.put(e + 0x20, &r.map(u32::to_le_bytes).concat());
            }
            b.point(o + 0x120, e);
            b.put(o + 0x128, &[2, 0, 2, 0]);
            let layer = b.add(&[0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0]);
            b.list(o + 0x130, &[(B + layer as u64).to_le_bytes().to_vec()]);
        } else {
            b.point(o + 0x130, time);
            b.point(o + 0x138, w);
        }
        b.0
    }

    fn read(d: &[u8]) -> Result<Value> {
        let names = |h: u32| ["speed", "slope", "walk", "run", "clip_made_up"].iter().find(|n| joaat(n) == h).map(|n| n.to_string());
        Ok(serde_json::from_str(&to_json(d, &Dict(&names))?)?)
    }

    #[test]
    fn a_motion_goes_to_json() {
        let v = read(&made_up(3, false)).unwrap();
        assert_eq!((&v["name"], &v["dictionaries"]), (&json!("move_made_up"), &json!(["clip_made_up"])));
        let m = &v["motions"][0];
        assert_eq!((&m["name"], &m["kind"], &m["layer_kinds"]), (&json!("pack:/walk.motion"), &json!(1), &json!([])));
        assert_eq!(m["clips"][0], json!({"clip": "walk", "dictionary": "clip_made_up", "seconds": 1.0, "times": [[0.0, 0.0], [1.0, 1.0]]}));
        assert_eq!((&m["clips"][1]["clip"], &m["points"]), (&json!("run"), &json!([[[0, 1.0, 1.0]], [[1, 1.0, 1.0]]])));
        let p = &m["parts"][0];
        assert_eq!((&p["clips"], &p["points"], &p["times"]), (&json!(2), &json!(2), &json!([1.0, 0.5])));
        assert_eq!(p["weights"], json!({"parameters": [{"name": "speed", "slot": 1, "part": 65535}], "ranges": [[0.0, 2.5]], "places": [[0, 0.0], [1, 2.5]]}));
    }

    #[test]
    fn every_kind_of_weights_reads() {
        let w = |kind| read(&made_up(kind, false)).unwrap()["motions"][0]["parts"][0]["weights"].clone();
        let all = |p: u16, n: usize| json!(vec![json!([[p, 127]]); n]);
        assert_eq!(w(1), json!({"parameters": []}));
        let v = w(4);
        assert_eq!(v["ranges"], json!([[0.0, 1.0], [-1.0, 1.0]]));
        assert_eq!(v["grid"], json!({"lines": [[0, 1], [0, 1]], "cell_size": [0.5, 0.25], "cells": [[[[0, 127]], [[1, 127]], [[0, 127]], [[1, 127]]]]}));
        let v = w(5);
        assert_eq!((&v["grid"]["lines"], v["grid"]["cells"].as_array().unwrap().len()), (&json!([[0, 1], [0, 2], [0, 1]]), 2));
        assert_eq!((&v["grid"]["cells"][0][0], &v["grid"]["cells"][1]), (&json!([[0, 127]]), &all(1, 8)));
        let v = w(6);
        assert_eq!((&v["grid_places"], &v["grids"][1]["cells"][0]), (&json!([0.0, 1.5]), &all(1, 8)));
        let v = w(8);
        assert_eq!((&v["grid_of_grids"]["cells"][0][1], v["grids"].as_array().unwrap().len(), v["parameters"].as_array().unwrap().len()), (&json!([[1, 127]]), 2, 5));
    }

    #[test]
    fn a_motion_of_parts_has_its_layers() {
        let v = read(&made_up(4, true)).unwrap();
        let m = &v["motions"][0];
        assert_eq!((&m["kind"], &m["layer_kinds"], m["parts"].as_array().unwrap().len()), (&json!(2), &json!([4]), 2));
        let p = &m["parts"][1];
        assert_eq!((&p["first_clip"], &p["first_point"]), (&json!(1), &json!(1)));
        assert_eq!(p["times"], json!([{"curve": [], "from": 0.0, "to": 0.25, "seconds": 0.25}]));
    }

    #[test]
    fn a_broken_file_is_an_error() {
        // a cut file, a wrong count, a cell of a point that is not there, a chain that comes back to itself: an
        // error, no panic and no loop
        for kind in [1, 3, 4, 5, 6, 8] {
            let good = made_up(kind, true);
            for n in 0..good.len() {
                let _ = read(&good[..n]);
            }
            for o in (0..good.len()).step_by(4) {
                for v in [0u32, 1, 0x5000_0010, u32::MAX] {
                    let mut d = good.clone();
                    let end = (o + 4).min(d.len());
                    d[o..end].copy_from_slice(&v.to_le_bytes()[..end - o]);
                    let _ = read(&d);
                }
            }
        }
        let mut d = made_up(3, false);
        d[0x58] = 2;
        assert!(read(&d).is_err());
        let mut d = made_up(4, false);
        let at = d.windows(6).position(|w| w == corner(1, 3)).unwrap();
        d[at + 1] = 0x7F;
        assert!(read(&d).is_err());
    }

    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_motion_file() {
        crate::tests::every(&["pm"], |_, d, virt| {
            ensure!(d.len() == virt, "a physical block of {}", d.len() - virt);
            serde_json::from_str::<Value>(&to_json(d, &Dict(&|_| None))?)?;
            Ok(())
        });
    }
}
