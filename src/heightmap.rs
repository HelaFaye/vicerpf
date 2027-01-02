//! The height map (type 105, `.zhdat`, `PAMH`): the highest and lowest ground of each 8 m cell of a 512 m tile,
//! in `levels.rpf/levels/americas/terrain/heightmap.rpf/minmaxheight/tile_A_B.zhdat` (docs/FORMAT.md, "Types 64,
//! 104 and 105").
//!
//! The reader 0x1414E81A0 takes a header of 0x2C bytes: u16 +0x0C and +0x0E the grid's width and height, floats
//! +0x10 to +0x18 the box's minimum and +0x1C to +0x24 its maximum, u32 +0x28 the bytes after the header. With bit
//! 0 of u32 +0x08 set (all 1,476) those are a row of 8 bytes a grid row { u16 first cell, u16 cells, u32 where the
//! row's cells start }, then the highest heights and then the lowest, a byte a cell: `min z + v / 255 * (max z -
//! min z)`. `tile_A_B` is the box from x `A * 512 - 13824`, y `B * 512 - 10240`.
//!
//! The pause map's two maps of the whole world (`MHIU`) have another header and one height a cell.

use anyhow::{bail, ensure, Context, Result};

pub struct Heights {
    pub width: usize,
    pub height: usize,
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// A byte a cell, row after row (y from the box's minimum), 0 where a row has no cell.
    pub high: Vec<u8>,
    /// The same for the lowest; empty when the map has one height a cell.
    #[allow(dead_code)] // read by the tests; the views draw the highest
    pub low: Vec<u8>,
}

impl Heights {
    /// A stored byte in metres.
    pub fn metres(&self, v: u8) -> f32 {
        self.min[2] + v as f32 / 255.0 * (self.max[2] - self.min[2])
    }
}

pub fn is(d: &[u8]) -> bool {
    d.starts_with(b"PAMH") || d.starts_with(b"MHIU")
}

pub fn read(d: &[u8]) -> Result<Heights> {
    ensure!(d.len() >= 0x2C, "{} bytes: shorter than the header", d.len());
    let u16_ = |o: usize| u16::from_le_bytes([d[o], d[o + 1]]) as usize;
    let u32_ = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap()) as usize;
    let f3 = |o: usize| -> [f32; 3] { std::array::from_fn(|k| f32::from_le_bytes(d[o + 4 * k..o + 4 * k + 4].try_into().unwrap())) };
    if d.starts_with(b"MHIU") {
        let (width, height) = (u16_(0x06), u16_(0x08));
        let rest = d.get(0x2C..0x2C + u32_(0x24)).context("the data ends before the length the header gives")?;
        let (rows, cells) = rest.split_at_checked(8 * height).context("the data ends in the rows")?;
        // a grid has a byte a cell, so one far larger than the data is not one
        ensure!(width * height <= 64 * rest.len(), "a grid of {width} x {height} in {} bytes", rest.len());
        let mut high = vec![0; width * height];
        for (y, r) in rows.chunks_exact(8).enumerate() {
            let (first, n, start) = (u16::from_le_bytes([r[0], r[1]]) as usize, u16::from_le_bytes([r[2], r[3]]) as usize, i32::from_le_bytes(r[4..8].try_into()?));
            let from = usize::try_from(start as i64 + first as i64).ok().and_then(|at| cells.get(at..at + n)).with_context(|| format!("row {y} runs past the data"))?;
            high.get_mut(y * width + first..y * width + first + n).filter(|_| first + n <= width).with_context(|| format!("row {y} runs past the grid"))?.copy_from_slice(from);
        }
        return Ok(Heights { width, height, min: f3(0x0C), max: f3(0x18), high, low: Vec::new() });
    }
    let (width, height) = (u16_(0x0C), u16_(0x0E));
    if u32_(0x08) & 1 == 0 {
        bail!("not in rows (bit 0 of +0x08 is clear): no entry of 1.0.2.1 is so");
    }
    let rest = d.get(0x2C..0x2C + u32_(0x28)).context("the data ends before the length the header gives")?;
    let rows = 8 * height;
    ensure!(rest.len() >= rows, "the data ends in the rows");
    let half = (rest.len() - rows) / 2;
    let (mut high, mut low) = (vec![0; width * height], vec![0; width * height]);
    for y in 0..height {
        let r = &rest[8 * y..8 * y + 8];
        let (first, n, at) = (u16::from_le_bytes([r[0], r[1]]) as usize, u16::from_le_bytes([r[2], r[3]]) as usize, u32::from_le_bytes(r[4..8].try_into()?) as usize);
        ensure!(first + n <= width && at + n <= half, "row {y} runs past the grid");
        high[y * width + first..y * width + first + n].copy_from_slice(&rest[rows + at..rows + at + n]);
        low[y * width + first..y * width + first + n].copy_from_slice(&rest[rows + half + at..rows + half + at + n]);
    }
    Ok(Heights { width, height, min: f3(0x10), max: f3(0x1C), high, low })
}

/// The height map's entry that holds the point (x, y): `minmaxheight/tile_A_B`.
pub fn name(x: f32, y: f32) -> String {
    format!("minmaxheight/tile_{}_{}", ((x + 13824.0) / 512.0).floor() as i32, ((y + 10240.0) / 512.0).floor() as i32)
}

/// The highest heights as an 8-bit grey PNG, the stored bytes as they are, north at the top.
pub fn png(h: &Heights) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, h.width as u32, h.height as u32);
    e.set_color(png::ColorType::Grayscale);
    let rows: Vec<u8> = (0..h.height).rev().flat_map(|y| h.high[y * h.width..(y + 1) * h.width].iter().copied()).collect();
    e.write_header()?.write_image_data(&rows)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2 x 2 grid whose second row starts at its second cell.
    #[test]
    fn rows_give_the_cells_their_heights() {
        let mut d = b"PAMH\x01xxx\x01\0\0\0".to_vec();
        d.extend([2u16, 2].iter().flat_map(|v| v.to_le_bytes()));
        d.extend([0f32, 0.0, -100.0, 16.0, 16.0, 155.0].iter().flat_map(|v| v.to_le_bytes()));
        d.extend(((16 + 6) as u32).to_le_bytes());
        d.extend([0u8, 0, 2, 0, 0, 0, 0, 0, 1, 0, 1, 0, 2, 0, 0, 0]);
        d.extend([255u8, 10, 20, 0, 5, 15]);
        let h = read(&d).unwrap();
        assert_eq!((h.high.as_slice(), h.low.as_slice()), (&[255, 10, 0, 20][..], &[0, 5, 0, 15][..]));
        assert_eq!((h.metres(0), h.metres(255)), (-100.0, 155.0));
        assert!(png(&h).unwrap().starts_with(b"\x89PNG"));
        assert_eq!(name(-6144.0, 2048.0), "minmaxheight/tile_15_24");
        d[8] = 0;
        assert!(read(&d).is_err());
    }

    /// A 3 x 3 grid with an empty row, and rows whose start counts from cell 0, so it can be below 0.
    #[test]
    fn a_map_with_one_height_a_cell_reads() {
        let mut d = b"MHIU".to_vec();
        d.extend([1u16, 3, 3, 0].iter().flat_map(|v| v.to_le_bytes()));
        d.extend([0f32, 0.0, 0.0, 3.0, 3.0, 255.0].iter().flat_map(|v| v.to_le_bytes()));
        d.extend((24 + 5u32).to_le_bytes());
        d.extend([9, 9, 9, 9]);
        for (first, n, start) in [(1u16, 2u16, -1i32), (0, 0, 0), (0, 3, 2)] {
            d.extend(first.to_le_bytes());
            d.extend(n.to_le_bytes());
            d.extend(start.to_le_bytes());
        }
        d.extend([10, 20, 30, 40, 50]);
        let h = read(&d).unwrap();
        assert_eq!((h.high.as_slice(), h.low.len(), h.max), (&[0, 10, 20, 0, 0, 0, 30, 40, 50][..], 0, [3.0, 3.0, 255.0]));
        for i in 0..d.len() {
            assert!(read(&d[..i]).is_err());
            for v in [0, 0xFF, d[i] ^ 0x80] {
                let mut b = d.clone();
                b[i] = v;
                let _ = read(&b);
            }
        }
    }

    /// The three maps of the whole world read, and the pause map's heights lie in the fallback's.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn game_world_height_maps() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let map = |name: &str| {
            let (a, e) = ctx.open(&format!("{}/common.rpf/data/levels/americas/{name}.dat", dir.display())).unwrap();
            read(&a.read(&ctx.exe, &e.expect("the file")).unwrap()).unwrap()
        };
        let all = map("fallback_heightmap");
        assert_eq!((all.width, all.height, all.low.len()), (144, 164, 144 * 164));
        for name in ["pause_map_heightmap", "pause_map_heightmap_everything"] {
            let h = map(name);
            assert_eq!((h.width, h.height), (2048, 2048));
            let (mut asked, mut inside) = (0, 0);
            for i in (0..h.high.len()).step_by(61).filter(|i| h.high[*i] > 0) {
                let at = |k: usize, c: usize, n: usize| h.min[k] + (c as f32 + 0.5) / n as f32 * (h.max[k] - h.min[k]);
                let (x, y) = (at(0, i % 2048, 2048), at(1, i / 2048, 2048));
                let c = |v: f32, k: usize, n: usize| ((v - all.min[k]) / (all.max[k] - all.min[k]) * n as f32).floor();
                let (cx, cy) = (c(x, 0, 144), c(y, 1, 164));
                if !(0.0..144.0).contains(&cx) || !(0.0..164.0).contains(&cy) {
                    continue;
                }
                let j = cy as usize * 144 + cx as usize;
                asked += 1;
                inside += (all.metres(all.low[j]) - 5.0..=all.metres(all.high[j]) + 5.0).contains(&h.metres(h.high[i])) as usize;
            }
            println!("{name}: PASS {inside} of {asked} heights are in the fallback's");
            assert!(asked > 10_000 && inside * 100 > asked * 99);
        }
    }

    /// Every tile of the height map (VICERPF_GAME_DIR): its box is the one its name gives, 512 m and 8 m a cell, and
    /// the highest height of a cell is not below the lowest (but for a few cells, counted).
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_height_map_tile_reads() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let a = ctx.open(&format!("{}/levels.rpf/levels/americas/terrain/heightmap.rpf", dir.display())).unwrap().0;
        let (mut tiles, mut cells, mut below) = (0, 0, 0);
        for e in a.entries.iter().filter(|e| e.ty == Some(105)) {
            let h = read(&a.read(&ctx.exe, e).unwrap()).unwrap();
            assert_eq!((h.width, h.height, h.max[0] - h.min[0], h.max[1] - h.min[1]), (64, 64, 512.0, 512.0));
            assert_eq!(e.name, vicerpf_core::hash::name64(&name(h.min[0] + 1.0, h.min[1] + 1.0)));
            cells += h.high.len();
            below += h.high.iter().zip(&h.low).filter(|(a, b)| a < b).count();
            tiles += 1;
        }
        println!("{tiles} height map tiles, {cells} cells, {below} with the highest below the lowest");
        assert_eq!((tiles, cells), (1476, 1476 * 4096));
        assert!(below < 100);
    }
}
