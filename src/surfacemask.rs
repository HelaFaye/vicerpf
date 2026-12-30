//! `.zmsk` (type 104): which kinds of deep surface (sand, mud, snow and so on) one 512 m tile of the map has, for
//! each 4 m cell. A line of cells is stored as two runs of values with one value before and after them and another
//! between them. docs/FORMAT.md, "Surface mask (type 104)".

use anyhow::{Context, Result, ensure};
use serde_json::json;

use crate::clip::{f32_at, u16_at, u32_at};

pub struct Mask {
    pub width: usize,
    pub height: usize,
    /// One or more grids of `width` * `height` values, row by row, the north row first. Each bit is a kind of surface.
    pub parts: Vec<Vec<u16>>,
}

pub fn read(d: &[u8]) -> Result<Mask> {
    let head = d.get(..8).context("the data ends in the header")?;
    ensure!(head[0] == 1 && head[1] == 0 && (1..=4).contains(&head[2]), "a mask of kind {:02x?}", &head[..3]);
    let (height, width) = (u16_at(d, 4)? as usize, u16_at(d, 6)? as usize);
    ensure!(width > 0 && height > 0 && width * height <= 1 << 22, "a grid of {width} by {height}");
    let (mut at, mut parts) = (8, vec![]);
    for _ in 0..head[2] {
        let columns = u32_at(d, at)? & 1 != 0;
        let (first, end) = (u16_at(d, at + 8)? as usize, u16_at(d, at + 0xA)? as usize);
        let (outside, between, n) = (f32_at(d, at + 0xC)?, f32_at(d, at + 0x10)?, u32_at(d, at + 0x14)? as usize);
        let (lines, across) = if columns { (width, height) } else { (height, width) };
        ensure!(first <= end && end <= lines, "lines {first} to {end} of {lines}");
        ensure!([outside, between].iter().all(|x| (0.0..=1.0).contains(x)), "values from {outside} to {between}");
        let runs = at + 24;
        let values = runs + 16 * (end - first);
        at = n.checked_mul(2).and_then(|n| n.checked_add(values)).filter(|&e| e <= d.len()).context("the data ends in a part")?;
        // a stored value goes from the one outside the runs to the one between them; a cell is a whole number
        let cell = |q: f32| ((outside + (between - outside) * q) * 65535.0 + 0.5) as u16;
        let mut grid = vec![cell(0.0); width * height];
        let mut put = |line: usize, i: usize, v: u16| grid[if columns { i * width + line } else { line * width + i }] = v;
        let mut read = 0;
        for line in first..end {
            let r = runs + 16 * (line - first);
            let run = |o: usize| anyhow::Ok((u16_at(d, o)? as usize, u16_at(d, o + 2)? as usize, u32_at(d, o + 4)? as i32 as i64));
            let (a, b) = (run(r)?, run(r + 8)?);
            for (start, stop, base) in [a, b] {
                ensure!(start <= stop && stop <= across, "line {line} has a run from {start} to {stop} of {across}");
                for i in start..stop {
                    let v = usize::try_from(i as i64 + base).ok().filter(|&v| v < n).with_context(|| format!("line {line} runs past the values"))?;
                    put(line, i, cell(u16_at(d, values + 2 * v)? as f32 / 65535.0));
                }
                read += stop - start;
            }
            if b.1 > 0 {
                ensure!(a.1 <= b.0, "line {line} has runs that cross");
                (a.1..b.0).for_each(|i| put(line, i, cell(1.0)));
            }
        }
        ensure!(read == n, "{read} values in the lines, {n} in the part");
        parts.push(grid);
    }
    ensure!(at == d.len(), "{} bytes after the last part", d.len() - at);
    Ok(Mask { width, height, parts })
}

/// The map's corner with the lowest x and y of the tile an entry named `.../tile_A_B` is.
pub fn corner(name: &str) -> Option<[f32; 2]> {
    let (a, b) = name.rsplit('/').next()?.strip_prefix("tile_")?.split('.').next()?.split_once('_')?;
    Some([-13312.0 + (a.parse::<f32>().ok()? - 1.0) * 512.0, -9728.0 + (41.0 - b.parse::<f32>().ok()?) * 512.0])
}

/// The first part as a 16-bit grey PNG, its cells as they are, north at the top.
pub fn png(m: &Mask) -> Result<Vec<u8>> {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, m.width as u32, m.height as u32);
    e.set_color(png::ColorType::Grayscale);
    e.set_depth(png::BitDepth::Sixteen);
    let cells: Vec<u8> = m.parts[0].iter().flat_map(|v| v.to_be_bytes()).collect();
    e.write_header()?.write_image_data(&cells)?;
    Ok(out)
}

/// The grids' rows, and where the tile is when its name says so.
pub fn to_json(m: &Mask, name: &str) -> String {
    let mut s = format!("{{\n  \"width\": {},\n  \"height\": {},\n", m.width, m.height);
    if let Some(c) = corner(name) {
        s += &format!("  \"min\": {},\n  \"size\": 512,\n", json!(c));
    }
    let parts: Vec<String> = m.parts.iter().map(|p| {
        format!("[\n    {}\n  ]", p.chunks(m.width).map(|r| json!(r).to_string()).collect::<Vec<_>>().join(",\n    "))
    }).collect();
    s + &format!("  \"parts\": [{}]\n}}\n", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid 4 wide and 3 high of one part: `lines` from `first`, each two runs, and the values.
    fn made_up(columns: bool, first: u16, lines: &[[(u16, u16, i32); 2]], outside: u16, between: u16, values: &[u16]) -> Vec<u8> {
        let mut d = vec![1, 0, 1, 2, 3, 0, 4, 0];
        d.extend((columns as u32).to_le_bytes());
        d.extend([3, 4, first, first + lines.len() as u16].map(u16::to_le_bytes).concat());
        d.extend([outside, between].map(|v| (v as f32 / 65535.0).to_le_bytes()).concat());
        d.extend((values.len() as u32).to_le_bytes());
        for (a, b, base) in lines.iter().flatten() {
            d.extend([a.to_le_bytes(), b.to_le_bytes()].concat());
            d.extend(base.to_le_bytes());
        }
        d.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        d
    }

    #[test]
    fn lines_give_the_cells_their_bits() {
        // from 0 to 40: a stored value is its part of 40
        let part = |v: u32| (v * 65535 / 40) as u16;
        let d = made_up(false, 1, &[[(0, 1, 0), (3, 4, -2)], [(0, 0, 0), (0, 0, 0)]], 0, 40, &[part(8), part(32)]);
        let m = read(&d).unwrap();
        assert_eq!((m.width, m.height, &m.parts), (4, 3, &vec![vec![0, 0, 0, 0, 8, 40, 40, 32, 0, 0, 0, 0]]));
        // the same as columns: the line is the second column, from the top down
        let d = made_up(true, 1, &[[(0, 1, 0), (2, 3, -1)]], 0, 40, &[part(8), part(32)]);
        assert_eq!(read(&d).unwrap().parts, [[0, 8, 0, 0, 0, 40, 0, 0, 0, 32, 0, 0]]);
        let m = read(&made_up(false, 0, &[], 0, 0, &[])).unwrap();
        assert_eq!(m.parts, [[0; 12]]);
        assert!(png(&m).unwrap().starts_with(b"\x89PNG"));
        let v: serde_json::Value = serde_json::from_str(&to_json(&read(&d).unwrap(), "x/tile_2_41.zmsk")).unwrap();
        assert_eq!((&v["min"], &v["parts"][0][1]), (&json!([-12800.0, -9728.0]), &json!([0, 40, 0, 0])));
        assert_eq!(corner("x/mask.zmsk"), None);
    }

    #[test]
    fn a_broken_mask_is_an_error() {
        let good = made_up(false, 1, &[[(0, 1, 0), (3, 4, -2)]], 0, 40, &[1, 2]);
        assert!(read(&good).is_ok());
        for n in 0..good.len() {
            assert!(read(&good[..n]).is_err(), "cut at {n}");
        }
        assert!(read(&[&good[..], &[0; 2]].concat()).is_err());
        for bad in [[(0, 5, 0), (0, 0, 0)], [(0, 2, 0), (1, 1, 0)], [(0, 1, 9), (3, 4, -2)], [(0, 1, 0), (0, 0, 0)]] {
            assert!(read(&made_up(false, 1, &[bad], 0, 40, &[1, 2])).is_err(), "{bad:?}");
        }
        assert!(read(&made_up(false, 3, &[[(0, 1, 0), (3, 4, -2)]], 0, 40, &[1, 2])).is_err());
    }

    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_surface_mask() {
        let cells = std::sync::Mutex::new(std::collections::BTreeMap::<u16, u64>::new());
        let tiles: std::collections::HashMap<String, String> = (0..100).flat_map(|a| (0..100).map(move |b| format!("moverdeepsurfacetype/tile_{a}_{b}")))
            .map(|t| (format!("{:016x}", vicerpf_core::hash::name64(&t)), t)).collect();
        crate::tests::every(&["msk"], |name, d, _| {
            let m = read(d)?;
            ensure!((m.width, m.height, m.parts.len()) == (128, 128, 1), "{} by {}", m.width, m.height);
            // no name list here, so an entry shows its name's hash: find the tile it is
            let tile = name.split('.').next().and_then(|h| tiles.get(h)).context("not named after a tile")?;
            ensure!(corner(tile).is_some(), "{tile} has no place");
            serde_json::from_str::<serde_json::Value>(&to_json(&m, tile))?;
            png(&m)?;
            let mut n = cells.lock().unwrap();
            m.parts[0].iter().for_each(|&v| *n.entry(v).or_default() += 1);
            Ok(())
        });
        println!("PASS cells by value: {:?}", cells.into_inner().unwrap());
    }
}
