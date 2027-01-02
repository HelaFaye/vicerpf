//! `.zfid` (resource type 103): the shape of a face, as an offset for each vertex of the head model all faces share.
//! `.ztsl` (type 101): how the normals of a face follow from its vertices.
//! docs/FORMAT.md, "Face shapes (type 103)" and "Face normals (type 101)".

use anyhow::{Context, Result, ensure};
use serde_json::json;

use crate::clip::{f32_at, u32_at};

/// Where the root's buffer of 4-byte elements lies in the file.
fn buffer(d: &[u8], virt: usize) -> Result<std::ops::Range<usize>> {
    let u64_ = |o: usize| anyhow::Ok(u32_at(d, o)? as u64 | (u32_at(d, o + 4)? as u64) << 32);
    let buffer = u64_(0x10)?.checked_sub(0x5000_0000).filter(|&b| b + 0x20 <= virt as u64).context("no buffer")? as usize;
    let (n, each) = (u32_at(d, buffer + 8)? as usize, u32_at(d, buffer + 0xC)? & 0xFFF);
    ensure!(each == 4 && n % 2 == 0, "{n} elements of {each} bytes");
    let data = u64_(buffer + 0x18)?.checked_sub(0x6000_0000).and_then(|p| virt.checked_add(p as usize)).context("the buffer is not in the physical block")?;
    let end = n.checked_mul(4).and_then(|len| len.checked_add(data)).filter(|&e| e <= d.len()).context("the buffer runs past the end")?;
    Ok(data..end)
}

/// The offsets by row, in metres, x to the right and z up. A head's vertex says its row, from 1, in stream 20 at +10.
pub fn read(d: &[u8], virt: usize) -> Result<Vec<[f64; 3]>> {
    let std::ops::Range { start: data, end } = buffer(d, virt)?;
    ensure!(end - data >= 0x20, "no room for the scales");
    // The shader takes 0 for three floats an offset. No file has that.
    let kind = u32_at(d, data)?;
    ensure!(kind == 1, "offsets of kind {kind}, only 1 is known");
    let f3 = |o: usize| anyhow::Ok([f32_at(d, o)? as f64, f32_at(d, o + 4)? as f64, f32_at(d, o + 8)? as f64]);
    let (offset, scale) = (f3(data + 4)?, f3(data + 0x10)?);
    ensure!(offset.iter().chain(&scale).all(|x| x.is_finite()), "an offset or a scale that is no number");
    Ok(d[data + 0x20..end].chunks_exact(8).map(|c| {
        // 24, 24 and 16 bits; the second one's low byte is the lowest of the eight
        let v = u64::from_le_bytes(c.try_into().expect("8 bytes"));
        let q = [v >> 8 & 0xFF_FFFF, (v >> 32 & 0xFFFF) << 8 | v & 0xFF, v >> 48];
        std::array::from_fn(|i| offset[i] + q[i] as f64 * scale[i])
    }).collect())
}

pub fn to_json(offsets: &[[f64; 3]]) -> String {
    // seven places: a tenth of a micrometre
    let row = |o: &[f64; 3]| format!("[{:.7}, {:.7}, {:.7}]", o[0], o[1], o[2]);
    let rows: Vec<String> = offsets.iter().map(row).collect();
    let order = json!("row n, from 1, moves the vertex of the head with n in vertex stream 20 at byte 10");
    format!("{{\n  \"vertices\": {},\n  \"order\": {order},\n  \"offsets\": [\n    {}\n  ]\n}}\n", offsets.len(), rows.join(",\n    "))
}

/// The rows of a `.ztsl`: four places a, b, c and d, counted from 0. The normal at a row's place is the direction of
/// (b - a) x (d - c).
pub fn read_normals(d: &[u8], virt: usize) -> Result<Vec<[u16; 4]>> {
    let at = buffer(d, virt)?;
    let rows: Vec<[u16; 4]> = d[at].chunks_exact(8).map(|c| std::array::from_fn(|i| u16::from_le_bytes([c[2 * i], c[2 * i + 1]]))).collect();
    let most = rows.iter().flatten().max().context("no rows")?;
    ensure!((*most as usize) < rows.len(), "place {most} of {}", rows.len());
    Ok(rows)
}

pub fn normals_json(rows: &[[u16; 4]]) -> String {
    let text: Vec<String> = rows.iter().map(|[a, b, c, d]| format!("[{a}, {b}, {c}, {d}]")).collect();
    let how = json!("the normal at a row's place is the direction of (b - a) x (d - c), for the places a, b, c and d");
    format!("{{\n  \"places\": {},\n  \"how\": {how},\n  \"rows\": [\n    {}\n  ]\n}}\n", rows.len(), text.join(",\n    "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made_up(offsets: &[[u64; 3]]) -> Vec<u8> {
        let mut d = vec![0; 0xF0];
        let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        put(0x10, &0x5000_0070u64.to_le_bytes());
        put(0x78, &[8 + 2 * offsets.len() as u32, 0x0009_0004].map(u32::to_le_bytes).concat());
        put(0x88, &0x6000_0000u64.to_le_bytes());
        d.extend(1u32.to_le_bytes());
        d.extend([-1.0f32, 0.0, 0.5, 0.5, 0.25, 2.0].map(f32::to_le_bytes).concat());
        d.extend([0; 4]);
        d.extend(offsets.iter().flat_map(|[a, b, c]| (a << 8 | (b >> 8) << 32 | b & 0xFF | c << 48).to_le_bytes()));
        d
    }

    #[test]
    fn packed_offsets_come_back() {
        let d = made_up(&[[0, 0, 0], [2, 0x01_0204, 3], [0xFF_FFFF, 0xFF_FFFF, 0xFFFF]]);
        let o = read(&d, 0xF0).unwrap();
        assert_eq!(o, [[-1.0, 0.0, 0.5], [0.0, 16_513.0, 6.5], [8_388_606.5, 4_194_303.75, 131_070.5]]);
        let v: serde_json::Value = serde_json::from_str(&to_json(&o)).unwrap();
        assert_eq!((&v["vertices"], &v["offsets"][1]), (&json!(3), &json!([0.0, 16_513.0, 6.5])));
    }

    #[test]
    fn a_broken_shape_is_an_error() {
        let good = made_up(&[[1, 2, 3], [4, 5, 6]]);
        for n in 0..good.len() {
            assert!(read(&good[..n], n.min(0xF0)).is_err(), "cut at {n}");
        }
        for (o, v) in [(0x10, 0), (0x10, u32::MAX), (0x78, 7), (0x78, u32::MAX - 1), (0x7C, 8), (0x88, 0), (0x88, u32::MAX), (0xF0, 0), (0xF0, 2), (0xF4, f32::NAN.to_bits())] {
            let mut d = good.clone();
            d[o..o + 4].copy_from_slice(&u32::to_le_bytes(v));
            assert!(read(&d, 0xF0).is_err(), "{v:#x} at {o:#x}");
        }
    }

    /// A `.ztsl`: the buffer object at V+0x20 and the rows at P+0.
    fn made_up_normals(rows: &[[u16; 4]]) -> Vec<u8> {
        let mut d = vec![0; 0xA0];
        let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        put(0x10, &0x5000_0020u64.to_le_bytes());
        put(0x28, &[2 * rows.len() as u32, 0x0009_0004].map(u32::to_le_bytes).concat());
        put(0x38, &0x6000_0000u64.to_le_bytes());
        d.extend(rows.iter().flatten().flat_map(|v| v.to_le_bytes()));
        d
    }

    #[test]
    fn rows_of_normals_come_back() {
        let rows = [[0, 1, 0, 2], [1, 2, 1, 0], [2, 0, 2, 1]];
        let good = made_up_normals(&rows);
        let r = read_normals(&good, 0xA0).unwrap();
        assert_eq!(r, rows);
        let v: serde_json::Value = serde_json::from_str(&normals_json(&r)).unwrap();
        assert_eq!((&v["places"], &v["rows"][1]), (&json!(3), &json!([1, 2, 1, 0])));
        for n in 0..good.len() {
            assert!(read_normals(&good[..n], n.min(0xA0)).is_err(), "cut at {n}");
        }
        assert!(read_normals(&made_up_normals(&[[0, 1, 0, 2], [1, 0, 1, 0]]), 0xA0).is_err(), "a place past the last row");
        assert!(read_normals(&made_up_normals(&[]), 0xA0).is_err(), "no rows");
    }

    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_row_of_face_normals() {
        crate::tests::every(&["tsl"], |_, d, virt| {
            let rows = read_normals(d, virt)?;
            ensure!(d[virt + 8 * rows.len()..].iter().all(|&b| b == 0), "bytes after the last row");
            serde_json::from_str::<serde_json::Value>(&normals_json(&rows))?;
            Ok(())
        });
    }

    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_face_shape() {
        let most = std::sync::Mutex::new((0.0f64, std::collections::BTreeMap::<usize, usize>::new()));
        crate::tests::every(&["fid"], |_, d, virt| {
            let o = read(d, virt)?;
            ensure!(d[virt + 0x20 + 8 * o.len()..].iter().all(|&b| b == 0), "bytes after the last offset");
            serde_json::from_str::<serde_json::Value>(&to_json(&o))?;
            let mut m = most.lock().unwrap();
            m.0 = o.iter().flatten().fold(m.0, |a, b| a.max(b.abs()));
            *m.1.entry(o.len()).or_default() += 1;
            Ok(())
        });
        println!("PASS largest offset, files by vertices: {:?}", most.into_inner().unwrap());
    }
}
