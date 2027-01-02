//! PSO resources: entries whose decoded bytes have `0DRP` at +0x10 (data.rpf's `.zmt` resources, the
//! vehicle metadata, the map files of type 73, the text tables ...). Such a resource is a PSIN file as
//! the game holds it in memory once read (0x1420ACB90 builds the same object from a PSIN file's LRSC):
//! the root at offset 0 points at the schemas, which the resource carries, and at the blocks of
//! structures, which it calls regions. So it converts to XML and back as a PSIN file does (pso.rs).
//!
//! The root, pointers being 0x50000000 + an offset into the virtual block or 0x60000000 + one into the
//! physical block: +0x20 the root's reference
//! (as a PSIN reference: region number in the low 20 bits, offset in the next 36); +0x28 the structure
//! schemas, 32 bytes each { u32 name, u32 signature, 8 bytes, u64 members, u32 size, u16, u16 count },
//! the members 16 bytes each as in `LSCH`; +0x30 the enum schemas, 24 bytes each { u32 name, u32,
//! u64 values, u32 count, 4 bytes }, the values 16 bytes each { s64 value, u64 name } as in `LENM`;
//! +0x38 the regions, 16 bytes each { u32 type, u32 size, u64 pointer }; u16 counts at +0x48, +0x4A
//! and +0x4C (src/texttable.rs, docs/FORMAT.md).

use super::{member, rd, Doc};
use anyhow::{ensure, Context, Result};
use std::collections::HashMap;

/// The resource `d` (its decoded bytes: `virt` bytes of virtual block, then the physical block) as a
/// document.
pub(super) fn parse(d: &[u8], virt: usize) -> Result<Doc<'_>> {
    let u16_ = |o: usize| -> Result<usize> { Ok(u16::from_le_bytes(rd(d, o)?) as usize) };
    let u32_ = |o: usize| -> Result<u32> { Ok(u32::from_le_bytes(rd(d, o)?)) };
    // a pointer: 0x50000000 + an offset into the virtual block, or 0x60000000 + one into the physical
    // block (docs/FORMAT.md, Resources; the regions of 138,827 map files of type 73 are there)
    let ptr = |o: usize| -> Result<usize> {
        let p = u64::from_le_bytes(rd(d, o)?);
        let at = match p {
            0x5000_0000..0x6000_0000 if p - 0x5000_0000 < virt as u64 => p - 0x5000_0000,
            0x6000_0000..0x7000_0000 => (p - 0x6000_0000).saturating_add(virt as u64),
            _ => u64::MAX,
        };
        ensure!(at < d.len() as u64, "PSO resource: pointer 0x{p:x} at +0x{o:x} is outside the resource");
        Ok(at as usize)
    };
    // the records of a table (pointer at `o`, `n` records of `size` bytes), checked to lie in the
    // resource before any is taken; a table of none may be null. `left` is what the tables read so far
    // leave of the resource's size: together they fit in it in every resource of the package
    // (pso_resource_survey), so a table that does not is damaged.
    let mut left = d.len();
    let mut table = |o: usize, n: usize, size: usize| -> Result<Vec<usize>> {
        if n == 0 {
            return Ok(Vec::new());
        }
        let at = ptr(o)?;
        ensure!(at + n * size <= d.len() && n * size <= left, "PSO resource: {n} records of the table at +0x{o:x} do not fit in the resource");
        left -= n * size;
        Ok((0..n).map(|i| at + size * i).collect())
    };
    let mut structs = HashMap::new();
    for s in table(0x28, u16_(0x48)?, 32)? {
        let mems = table(s + 16, u16_(s + 30)?, 16)?.into_iter().map(|m| member(d, m)).collect::<Result<_>>()?;
        structs.insert(u32_(s)?, (u32_(s + 24)?, mems));
    }
    let mut enums = HashMap::new();
    for e in table(0x30, u16_(0x4A)?, 24)? {
        let vals = table(e + 8, u32_(e + 16)? as usize, 16)?.into_iter().map(|v| Ok((i64::from_le_bytes(rd(d, v)?), u32_(v + 8)?))).collect::<Result<_>>()?;
        enums.insert(u32_(e)?, vals);
    }
    let mut blocks = Vec::new();
    for r in table(0x38, u16_(0x4C)?, 16)? {
        let (t, n) = (u32_(r)?, u32_(r + 4)? as usize);
        let at = if n > 0 { ptr(r + 8)? } else { 0 };
        ensure!(at + n <= d.len(), "PSO resource: region past the end");
        blocks.push((t, at, n));
    }
    let mut doc = Doc { d, structs, enums, blocks, root: None, be: false };
    doc.set_root(u64::from_le_bytes(rd(d, 0x20)?)).context("PSO resource: the root")?;
    Ok(doc)
}

/// Why the game would not read the PSO resource `d` as it is written: a region across two of its memory blocks,
/// as vicerpf up to 0.9.9 could leave an array it grew. None when there is none, or `d` is not one that reads.
pub(crate) fn cut_region(d: &[u8], virt: usize) -> Option<String> {
    if !crate::texttable::is_table(d) {
        return None;
    }
    let doc = parse(d, virt).ok()?;
    let (i, cut) = vicerpf_core::write::cut_part(virt, d.len().checked_sub(virt)?, doc.blocks.iter().map(|b| (b.1, b.2)))?;
    let (ty, at, len) = doc.blocks[i];
    Some(format!("region {} (type {ty:08x}, 0x{len:x} bytes at 0x{at:x}) lies across two of the game's memory blocks, which part at 0x{cut:x}: the game can crash on it. Builds up to 0.9.9 wrote this when they added items: make the file again from its XML", i + 1))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::{apply, to_xml};
    use crate::psin::Dict;
    use std::collections::BTreeMap;

    /// A resource and its virtual size: schemas (name, size, members (name, offset, type, ref, extra)),
    /// one enum, regions (type, bytes), the root's reference; laid out as the game's are (root, then
    /// schemas, then data), the last region in the physical block.
    #[allow(clippy::type_complexity)]
    pub(crate) fn resource(structs: &[(u32, u32, &[(u32, u32, u8, u16, u32)])], en: (u32, &[(i64, u32)]), regions: &[(u32, Vec<u8>)], root: u64) -> (Vec<u8>, u64) {
        let p = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        let mut d = vec![0u8; 0x60];
        d[0x10..0x15].copy_from_slice(b"0DRP\x7a");
        d[0x20..0x28].copy_from_slice(&root.to_le_bytes());
        d[0x48..0x4A].copy_from_slice(&(structs.len() as u16).to_le_bytes());
        d[0x4A..0x4C].copy_from_slice(&1u16.to_le_bytes());
        d[0x4C..0x4E].copy_from_slice(&(regions.len() as u16).to_le_bytes());
        let (heads, members) = (d.len(), d.len() + 32 * structs.len());
        let mut m = members;
        let mut body = Vec::new();
        for &(name, size, mems) in structs {
            let mut h = name.to_le_bytes().to_vec();
            h.extend([0; 12]);
            h.extend(p(m));
            h.extend(size.to_le_bytes());
            h.extend([0, 0]);
            h.extend((mems.len() as u16).to_le_bytes());
            body.extend(h);
            m += 16 * mems.len();
        }
        for &(_, _, mems) in structs {
            for &(name, off, ty, refi, extra) in mems {
                body.extend(name.to_le_bytes());
                body.extend(off.to_le_bytes());
                body.extend([ty, 0]);
                body.extend(refi.to_le_bytes());
                body.extend(extra.to_le_bytes());
            }
        }
        d.extend(body);
        d[0x28..0x30].copy_from_slice(&p(heads));
        let e = d.len();
        d[0x30..0x38].copy_from_slice(&p(e));
        d.extend(en.0.to_le_bytes());
        d.extend([0; 4]);
        d.extend(p(e + 24));
        d.extend((en.1.len() as u32).to_le_bytes());
        d.extend([0; 4]);
        for &(v, n) in en.1 {
            d.extend(v.to_le_bytes());
            d.extend((n as u64).to_le_bytes());
        }
        let rg = d.len();
        d[0x38..0x40].copy_from_slice(&p(rg));
        d.resize(rg + 16 * regions.len(), 0);
        let mut virt = 0;
        for (i, (t, b)) in regions.iter().enumerate() {
            d.resize(d.len().next_multiple_of(16), 0);
            let at = d.len();
            let ptr = if i + 1 < regions.len() { p(at) } else { virt = at; 0x6000_0000u64.to_le_bytes() };
            d[rg + 16 * i..rg + 16 * i + 4].copy_from_slice(&t.to_le_bytes());
            d[rg + 16 * i + 4..rg + 16 * i + 8].copy_from_slice(&(b.len() as u32).to_le_bytes());
            d[rg + 16 * i + 8..rg + 16 * i + 16].copy_from_slice(&ptr);
            d.extend(b);
        }
        (d, virt as u64)
    }

    /// A root in its second region (in the physical block) with a u32, an enum, a float and an array of
    /// two records in the first region: XML of all of them, the same bytes back, an edit changes only
    /// its value's bytes (no checksum: a resource has none), and XML without `block` is refused.
    #[test]
    fn a_resource_converts_and_comes_back() {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 4, 33, 0, 0)];
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x62, 4, 98, 0, 0xE1), (0x63, 8, 82, 3, 0), (0x100, 0, 5, 0, 0xA1)];
        let recs: Vec<u8> = [7u32.to_le_bytes(), 1.5f32.to_le_bytes(), 9u32.to_le_bytes(), 2.5f32.to_le_bytes()].concat();
        let mut root = [0xDEAD_BEEFu32.to_le_bytes(), 2u32.to_le_bytes()].concat();
        root.extend(1u64.to_le_bytes());
        root.extend([2, 0, 2, 0, 0, 0, 0, 0]);
        let two = vicerpf_core::hash::joaat("two");
        let (d, virt) = resource(&[(0xA1, 8, rec), (0xB2, 0x18, top)], (0xE1, &[(1, 0x71), (2, two)]), &[(0xA1, recs), (0xB2, root)], 2);
        let names = |h: u32| (h == two).then(|| "two".to_string());
        let x = to_xml(&d, virt, &Dict(&names)).unwrap().unwrap();
        assert!(x.contains("PSO resource data") && x.contains("<_0x000000B2 type=\"_0x000000B2\" block=\"2\">"), "{x}");
        assert!(x.contains("<_0x00000061>3735928559</_0x00000061>") && x.contains("<_0x00000062>two</_0x00000062>"), "{x}");
        assert!(x.contains("<_0x00000063 n=\"2\">") && x.contains("<_0x00000052>2.5</_0x00000052>"), "{x}");
        assert_eq!(apply(&d, virt, &x).unwrap(), d);
        let e = apply(&d, virt, &x.replace(">2.5<", ">4<")).unwrap();
        let diff: Vec<usize> = (0..d.len()).filter(|&i| d[i] != e[i]).collect();
        let at = d.len() - 0x18 - 16 + 12;
        assert!(diff.iter().all(|&i| (at..at + 4).contains(&i)) && e[at..at + 4] == 4f32.to_le_bytes(), "{diff:x?}");
        assert_eq!(to_xml(&e, virt, &Dict(&names)).unwrap().unwrap(), x.replace(">2.5<", ">4<"));
        let err = apply(&d, virt, &x.replace(" block=\"2\"", "")).unwrap_err().to_string();
        assert!(err.contains("no `block` attribute"), "{err}");
        // without its physical block the root region points past the end: an error, not a read past it
        let err = to_xml(&d[..virt as usize], virt, &Dict(&names)).unwrap_err().to_string();
        assert!(err.contains("outside the resource"), "{err}");
        // an enum's value count of 0xFFFFFFFF: refused before a record is collected
        let e = u64::from_le_bytes(d[0x30..0x38].try_into().unwrap()) as usize - 0x5000_0000;
        let mut bad = d.clone();
        bad[e + 16..e + 20].copy_from_slice(&u32::MAX.to_le_bytes());
        let err = to_xml(&bad, virt, &Dict(&names)).unwrap_err().to_string();
        assert!(err.contains("do not fit in the resource"), "{err}");
    }

    /// An item added at the end of an array (a copy of the last one, edited): the array moves, with it,
    /// to a copy of its region at the end of the virtual block; the physical block keeps its length (its
    /// bytes but the array's reference and counts), the used size is 0, and the resource reads back as the XML given. `n` left as it was, and an item
    /// taken away, are refused with the reason.
    #[test]
    fn an_item_added_to_an_array() {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 4, 33, 0, 0)];
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x62, 4, 98, 0, 0xE1), (0x63, 8, 82, 3, 0), (0x100, 0, 5, 0, 0xA1)];
        let recs: Vec<u8> = [7u32.to_le_bytes(), 1.5f32.to_le_bytes(), 9u32.to_le_bytes(), 2.5f32.to_le_bytes()].concat();
        let mut root = [0xDEAD_BEEFu32.to_le_bytes(), 2u32.to_le_bytes()].concat();
        root.extend(1u64.to_le_bytes());
        root.extend([2, 0, 2, 0, 0, 0, 0, 0]);
        let (mut d, virt) = resource(&[(0xA1, 8, rec), (0xB2, 0x18, top)], (0xE1, &[(1, 0x71)]), &[(0xA1, recs), (0xB2, root)], 2);
        d[0x4E] = 1; // a used size, which would free the moved region
        let none = |_: u32| None;
        let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
        let i = x[..x.rfind("<Item").unwrap()].rfind('\n').unwrap() + 1;
        let j = i + x[i..].find("</Item>\n").unwrap() + 8;
        let added = format!("{}{}{}", &x[..j], x[i..j].replace(">9<", ">11<"), &x[j..]).replace("n=\"2\"", "n=\"3\"");
        let e = apply(&d, virt, &added).unwrap();
        let phys = d.len() - virt as usize;
        let nv = e.len() - phys;
        // the physical block keeps its length; of its bytes only the array's reference and counts (in the root) change
        let diff: Vec<usize> = (0..phys).filter(|&k| e[nv + k] != d[virt as usize + k]).collect();
        assert!(nv > virt as usize && nv % 16 == 0 && e[0x4E..0x50] == [0, 0] && diff.iter().all(|&k| (8..20).contains(&k)), "{diff:?}");
        assert_eq!(to_xml(&e, nv as u64, &Dict(&none)).unwrap().unwrap(), added);
        let err = |y: &str| format!("{:#}", apply(&d, virt, y).unwrap_err());
        assert!(err(&added.replace("n=\"3\"", "n=\"2\"")).contains("n=\"2\", but it holds 3 items: n is the number of items"));
        let fewer = format!("{}{}", &x[..i], &x[j..]).replace("n=\"2\"", "n=\"1\"");
        assert!(err(&fewer).contains("holds 1 items, the entry's 2: items cannot be removed"));
    }

    /// An array whose grown copy would lie across the end of the virtual block's whole 64 KiB part (two memory
    /// blocks before and after): the block is padded to a whole 64 KiB, so the copy is in one. A smaller one that
    /// ends before that gets no padding, and `cut_region` tells the bad layout from both.
    #[test]
    fn a_grown_region_stays_in_one_memory_block() {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 4, 33, 0, 0)];
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x62, 4, 98, 0, 0xE1), (0x63, 8, 82, 3, 0), (0x100, 0, 5, 0, 0xA1)];
        let none = |_: u32| None;
        // an array of `n` items, then `fill` bytes in two regions that meet at 0x10000, as the game would lay them out
        let grow = |n: usize, fill: usize| {
            let recs: Vec<u8> = (0..n).flat_map(|k| [(k as u32).to_le_bytes(), 1.5f32.to_le_bytes()].concat()).collect();
            let mut root = [0xDEAD_BEEFu32.to_le_bytes(), 2u32.to_le_bytes()].concat();
            root.extend(1u64.to_le_bytes());
            root.extend([(n as u16).to_le_bytes(), (n as u16).to_le_bytes()].concat());
            root.extend([0; 4]);
            let made = |a: usize, b: usize| resource(&[(0xA1, 8, rec), (0xB2, 0x18, top)], (0xE1, &[(1, 0x71)]), &[(0xA1, recs.clone()), (0xC3, vec![0xC3; a]), (0xC3, vec![0xC3; b]), (0xB2, root.clone())], 4);
            let first = 0x1_0000 - made(16, 16).0.windows(16).position(|w| w == [0xC3; 16]).unwrap();
            let (d, virt) = made(first, fill - first);
            assert_eq!(super::cut_region(&d, virt as usize), None);
            let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
            let i = x[..x.rfind("<Item").unwrap()].rfind('\n').unwrap() + 1;
            let j = i + x[i..].find("</Item>\n").unwrap() + 8;
            let y = format!("{}{}{}", &x[..j], &x[i..j], &x[j..]).replace(&format!("n=\"{n}\""), &format!("n=\"{}\"", n + 1));
            let e = apply(&d, virt, &y).unwrap();
            let nv = e.len() - (d.len() - virt as usize);
            assert_eq!(to_xml(&e, nv as u64, &Dict(&none)).unwrap().unwrap(), y);
            assert_eq!(super::cut_region(&e, nv), None);
            (virt as usize, e, nv)
        };
        // a region of 0x4000 bytes, copied from 0x11xxx with the new array of 0x4008 after it: the copy ends before 0x20000, no padding but to 16
        let (virt, _, nv) = grow(0x800, 0xD000);
        assert!(virt > 0x1_0000 && virt & 0xFFFF != 0 && nv == virt + 0x8010, "0x{virt:x} 0x{nv:x}");
        // the same items from 0x1Fxxx: across 0x20000
        let (virt, e, nv) = grow(0x800, 0x1_B000);
        assert!(virt < 0x2_0000 && virt + 0x8008 > 0x2_0000 && nv == 0x3_0000, "0x{virt:x} 0x{nv:x}");
        // as 0.9.9 wrote it, without the padding: found
        let bad = [&e[..virt + 0x8010], &e[nv..]].concat();
        let why = super::cut_region(&bad, virt + 0x8010).unwrap();
        assert!(why.starts_with("region 1 (type 000000a1, 0x8008 bytes at ") && why.contains("part at 0x20000"), "{why}");
    }

    /// An item added to each of ten arrays in one edit, and the same edit made again on what came out: the block is
    /// padded at the end of an edit, to the next whole 64 KiB at most, however many regions went in. One that was a
    /// single memory block stays one, no region lies across two, and every result reads back the same.
    #[test]
    fn many_arrays_grown_at_once_are_padded_once() {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 4, 33, 0, 0)];
        let top: Vec<_> = (0..10).map(|k| (0x61 + k, 16 * k, 82, 10, 0)).chain([(0x100, 0, 5, 0, 0xA1)]).collect();
        let none = |_: u32| None;
        let recs: Vec<u8> = (0..94u32).flat_map(|k| [k.to_le_bytes(), 1.5f32.to_le_bytes()].concat()).collect();
        let root: Vec<u8> = (1..=10u64).flat_map(|k| [k.to_le_bytes(), [94, 0, 94, 0, 0, 0, 0, 0]].concat()).collect();
        // the arrays, then two regions, as the game would lay them out
        let made = |a: usize, b: usize| {
            let mut regions = vec![(0xA1, recs.clone()); 10];
            regions.extend([(0xC3, vec![0xC3; a]), (0xC3, vec![0xC3; b]), (0xB2, root.clone())]);
            resource(&[(0xA1, 8, rec), (0xB2, 0xA0, &top)], (0xE1, &[(1, 0x71)]), &regions, 13)
        };
        let base = made(16, 16).0.windows(16).position(|w| w == [0xC3; 16]).unwrap();
        let parts = |n: usize| (n & 0x7FFF_0000 != 0) as usize + (n & 0xFFFF != 0) as usize;
        let mut sizes = Vec::new();
        // two memory blocks; one of whole 64 KiB; one under 64 KiB; and one the first edit leaves under 64 KiB
        for (a, b) in [(0xE_0000 - base, 0xFF10), (0xE_0000 - base, 0x1_0000), (0x1000, 0xEF10 - base), (0x1000, 0x7F10 - base)] {
            let (d, virt) = made(a, b);
            assert_eq!(super::cut_region(&d, virt as usize), None);
            let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
            // each array's last item again
            let i = x[..x.find("</Item>\n    </").or(x.find("</Item>\n  </")).unwrap()].rfind("<Item").map(|i| x[..i].rfind('\n').unwrap() + 1).unwrap();
            let j = i + x[i..].find("</Item>\n").unwrap() + 8;
            let item = &x[i..j];
            assert_eq!(x.matches(item).count(), 10, "{item}");
            let (mut cur, mut v, mut got) = (d, virt as usize, vec![virt as usize]);
            for round in 1..=2 {
                let y = x.replace(item, &item.repeat(1 + round)).replace("n=\"94\"", &format!("n=\"{}\"", 94 + round));
                let e = apply(&cur, v as u64, &y).unwrap();
                let nv = e.len() - (cur.len() - v);
                assert_eq!(super::cut_region(&e, nv), None, "0x{virt:x}, edit {round}: 0x{nv:x}");
                assert!(parts(nv) <= parts(v), "0x{virt:x}, edit {round}: 0x{nv:x}");
                assert_eq!(to_xml(&e, nv as u64, &Dict(&none)).unwrap().unwrap(), y, "0x{virt:x}, edit {round}");
                (cur, v) = (e, nv);
                got.push(nv);
            }
            sizes.push(got);
        }
        println!("{sizes:x?}");
        // a second edit goes after the padding of the first and does not use it up: a single block of whole 64 KiB takes
        // 64 KiB more each time, one still under 64 KiB takes no padding
        assert_eq!(sizes, [[0xE_FF10, 0x10_0000, 0x11_0000], [0xF_0000, 0x10_0000, 0x11_0000], [0xFF10, 0x2_0000, 0x3_0000], [0x8F10, 0xCA70, 0x2_0000]]);
    }

    /// Pairs added to a hash map (117), alone and with an item for an array: every pair copies the region its value is in,
    /// and the block is still padded only once, after the last of them, and only when it has to be. No region lies across
    /// two memory blocks, there are no more blocks than before, and the result reads back the same.
    #[test]
    fn pairs_added_to_a_hash_map_are_padded_once() {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 4, 33, 0, 0)];
        let top: &[_] = &[(0x51, 0, 117, 0, 0x30002), (0x61, 0x10, 82, 4, 0), (0x100, 0, 74, 0, 0), (0x100, 0, 7, 0, 0), (0x100, 0, 5, 0, 0xA1)];
        let none = |_: u32| None;
        // one group with one pair, the key 5, whose value is the first struct of region 2
        let mut table = vec![0u8; 0x110];
        table[..16].fill(0x80);
        table[0] = 5;
        table[16..20].copy_from_slice(&5u32.to_le_bytes());
        table[24..32].copy_from_slice(&2u64.to_le_bytes());
        let recs: Vec<u8> = (0..94u32).flat_map(|k| [k.to_le_bytes(), 1.5f32.to_le_bytes()].concat()).collect();
        let mut root = [1u32.to_le_bytes(), 1u32.to_le_bytes()].concat();
        root.extend(1u64.to_le_bytes());
        root.extend(3u64.to_le_bytes());
        root.extend([94, 0, 94, 0, 0, 0, 0, 0]);
        let made = |a: usize, b: usize| {
            let regions = [(0x101, table.clone()), (0xA1, recs.clone()), (0xA1, recs.clone()), (0xC3, vec![0xC3; a]), (0xC3, vec![0xC3; b]), (0xB2, root.clone())];
            resource(&[(0xA1, 8, rec), (0xB2, 0x20, top)], (0xE1, &[(1, 0x71)]), &regions, 6)
        };
        let base = made(16, 16).0.windows(16).position(|w| w == [0xC3; 16]).unwrap();
        // two memory blocks. Each pair copies the region the one before it made, so only the tenth copy, 0x340 bytes from 0x1C00
        // after the old end, is in use. 0xF0 bytes short of the second block's end it lies past that end whole, and nothing is
        // padded. 0x1D00 bytes short it would lie across the end, so the block is padded, once. The item for the array takes
        // 0x5F0 bytes more: a copy of its region, and the array of 95 after it.
        for (left, sizes) in [(0xF0, [0xF_1E50, 0xF_2440]), (0x1D00, [0x10_0000; 2])] {
            let (d, virt) = made(0xE_0000 - base, 0x1_0000 - left);
            assert_eq!((virt, super::cut_region(&d, virt as usize)), (0xF_0000 - left as u64, None));
            let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
            let i = x.find("    <Item key=\"0x00000005\">").unwrap();
            let j = i + x[i..].find("\n    </Item>\n").unwrap() + 13;
            let pairs: String = (0..10).map(|k| x[i..j].replace("0x00000005", &format!("0x{:08X}", 0x10 + k)).replace(">0<", &format!(">{}<", 200 + k))).collect();
            let k = x.rfind("\n    <Item").unwrap() + 1;
            let l = k + x[k..].find("\n    </Item>\n").unwrap() + 13;
            assert!(j < k, "{x}");
            for (item, size) in ["", &x[k..l]].into_iter().zip(sizes) {
                let y = |pairs: &str| format!("{}{pairs}{}{item}{}", &x[..j], &x[j..l], &x[l..]).replace("n=\"94\"", if item.is_empty() { "n=\"94\"" } else { "n=\"95\"" });
                let e = apply(&d, virt, &y(&pairs.replace("<Item key", "<Item new=\"1\" key"))).unwrap();
                let nv = e.len() - (d.len() - virt as usize);
                assert_eq!(super::cut_region(&e, nv), None, "0x{nv:x}");
                assert_eq!(nv, size, "0x{left:x} bytes short: 0x{nv:x}");
                assert_eq!(to_xml(&e, nv as u64, &Dict(&none)).unwrap().unwrap(), y(&pairs));
            }
        }
    }

    /// A pointer into the virtual block is 0x50000000 plus the offset, and 0x60000000 starts the physical block, so an
    /// item that would take the virtual block past 256 MiB is refused.
    #[test]
    fn a_block_past_what_its_pointers_reach_is_refused() {
        let top: &[_] = &[(0x61, 0, 82, 1, 0), (0x100, 0, 5, 0, 0xA1)];
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 4, 33, 0, 0)];
        let recs = [7u32.to_le_bytes(), 1.5f32.to_le_bytes()].concat();
        let root = [&1u64.to_le_bytes()[..], &[1, 0, 1, 0, 0, 0, 0, 0]].concat();
        let none = |_: u32| None;
        let made = |n: usize| resource(&[(0xA1, 8, rec), (0xB2, 0x10, top)], (0xE1, &[(1, 0x71)]), &[(0xA1, recs.clone()), (0xC3, vec![0; n]), (0xB2, root.clone())], 3);
        let small = made(16).1 as usize;
        let add = |n: usize| {
            let (d, virt) = made(n);
            let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
            let i = x[..x.find("<Item type").unwrap()].rfind('\n').unwrap() + 1;
            let j = i + x[i..].find("</Item>\n").unwrap() + 8;
            let y = format!("{}{}{}", &x[..j], &x[i..j], &x[j..]).replace("n=\"1\"", "n=\"2\"");
            assert_ne!(x, y);
            apply(&d, virt, &y).map(|e| e.len() - (d.len() - virt as usize))
        };
        assert_eq!(add(0x0FFF_0000 - small + 16).unwrap(), 0x1000_0000);
        let e = add(0x1000_0000 - small + 16).unwrap_err();
        assert!(format!("{e:#}").contains("pass 256 MiB"), "{e:#}");
    }

    /// With VICERPF_GAME_DIR: no region of the package's PSO resources lies across two memory blocks, and many
    /// resources have two, so the rule `cut_region` checks is the game's own. Then the longest region of each one
    /// up to 4 MiB is grown by a little and past the next 64 KiB: still none does, with no more blocks than before.
    #[test]
    #[ignore = "reads the PSO resources of the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn no_region_of_the_game_lies_across_two_memory_blocks() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (mut read, mut two, mut grown, mut padded, mut bad) = (0usize, 0usize, 0usize, 0usize, Vec::new());
        let parts = |n: usize| (n & 0x7FFF_0000 != 0) as usize + (n & 0xFFF0 != 0) as usize;
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.virt > 0 && e.ty.is_some_and(|t| [11u8, 73, 74, 87, 93, 94, 108, 111, 113, 115].contains(&t))) {
                let Ok(d) = a.read(&ctx.exe, e) else { continue };
                let virt = e.virt as usize;
                if d.get(0x10..0x14) != Some(b"0DRP") || super::parse(&d, virt).is_err() { continue }
                read += 1;
                two += [virt, d.len() - virt].iter().any(|&n| n > 0x1_0000 && n % 0x1_0000 != 0) as usize;
                bad.extend(super::cut_region(&d, virt).map(|w| format!("{}/{}: {w}", a.label, ctx.name(e))));
                let doc = super::parse(&d, virt).unwrap();
                let Some((i, len)) = doc.blocks.iter().enumerate().filter(|(_, b)| b.1 < virt && b.2 > 0).map(|(i, b)| (i, b.2)).max_by_key(|x| x.1) else { continue };
                if d.len() > 4 << 20 { continue }
                for extra in [0x10, (virt + len).next_multiple_of(0x1_0000) - (virt + len) + 0x4010] {
                    let (out, nv, _, _) = super::super::append(&doc, &d, virt, i + 1, &vec![0; extra], doc.unit(i + 1)).unwrap();
                    let (out, nv) = super::super::padded(&out, virt, nv).unwrap();
                    grown += 1;
                    padded += (nv - virt >= len + extra + 0x1000) as usize;
                    let why = super::cut_region(&out, nv).or((parts(nv) > parts(virt)).then(|| format!("0x{nv:x} bytes take more blocks than 0x{virt:x}")));
                    bad.extend(why.map(|w| format!("{}/{} grown by 0x{extra:x}: {w}", a.label, ctx.name(e))));
                }
            }
        }
        println!("{read} resources read, {two} with a block in two parts, {grown} grown ones made, {padded} of them padded, {} with a region across", bad.len());
        assert!(two > 1000 && padded > 1000 && bad.is_empty(), "{:?}", bad.iter().take(5).collect::<Vec<_>>());
    }

    /// An item added to an array of references (as a map file's entities are): the struct the last
    /// item points at is copied into its region, the new item points at the copy, and the old item and
    /// its struct read as before.
    #[test]
    fn an_item_added_to_an_array_of_references() {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 4, 33, 0, 0)];
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x63, 8, 82, 2, 0), (0x100, 0, 7, 0, 0)];
        let recs: Vec<u8> = [7u32.to_le_bytes(), 1.5f32.to_le_bytes()].concat();
        let refs = 1u64.to_le_bytes().to_vec(); // region 1, offset 0
        let mut root = [5u32.to_le_bytes(), 0u32.to_le_bytes()].concat();
        root.extend(2u64.to_le_bytes()); // region 2, offset 0
        root.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        let (d, virt) = resource(&[(0xA1, 8, rec), (0xB2, 0x18, top)], (0xE1, &[(1, 0x71)]), &[(0xA1, recs), (0xC3, refs), (0xB2, root)], 3);
        let none = |_: u32| None;
        let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
        assert!(x.contains("<_0x00000063 n=\"1\">") && x.contains("<Item type=\"_0x000000A1\">"), "{x}");
        let i = x[..x.rfind("<Item").unwrap()].rfind('\n').unwrap() + 1;
        let j = i + x[i..].find("</Item>\n").unwrap() + 8;
        let added = format!("{}{}{}", &x[..j], x[i..j].replace(">1.5<", ">-3<"), &x[j..]).replace("n=\"1\"", "n=\"2\"");
        let e = apply(&d, virt, &added).unwrap();
        let nv = e.len() - (d.len() - virt as usize);
        assert_eq!(to_xml(&e, nv as u64, &Dict(&none)).unwrap().unwrap(), added);
    }

    /// A struct copied into its region lands a whole struct on from the last, never at the next 16 bytes:
    /// the game steps through a region one struct at a time (a 0xB8-byte archetype put 8 bytes on in a
    /// .ztyp was never constructed, and the game crashed on its null vtable), and the region's size stays
    /// whole structs.
    #[test]
    fn a_copied_struct_lands_a_whole_struct_on() {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 4, 33, 0, 0), (0x53, 8, 22, 0, 0), (0x54, 16, 22, 0, 0)];
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x63, 8, 82, 2, 0), (0x100, 0, 7, 0, 0)];
        let recs: Vec<u8> = (0..3u8).flat_map(|k| [vec![k; 4], 1.5f32.to_le_bytes().to_vec(), vec![0; 16]].concat()).collect();
        let refs: Vec<u8> = (0..3u64).flat_map(|k| (1 | (k * 0x18) << 20).to_le_bytes()).collect();
        let mut root = [5u32.to_le_bytes(), 0u32.to_le_bytes()].concat();
        root.extend(2u64.to_le_bytes());
        root.extend([3, 0, 3, 0, 0, 0, 0, 0]);
        let (d, virt) = resource(&[(0xA1, 0x18, rec), (0xB2, 0x18, top)], (0xE1, &[(1, 0x71)]), &[(0xA1, recs), (0xC3, refs), (0xB2, root)], 3);
        let none = |_: u32| None;
        let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
        let i = x[..x.rfind("<Item").unwrap()].rfind('\n').unwrap() + 1;
        let j = i + x[i..].find("</Item>\n").unwrap() + 8;
        let added = format!("{}{}{}", &x[..j], x[i..j].replace(">1.5<", ">-3<"), &x[j..]).replace("n=\"3\"", "n=\"4\"");
        let e = apply(&d, virt, &added).unwrap();
        let nv = e.len() - (d.len() - virt as usize);
        assert_eq!(to_xml(&e, nv as u64, &Dict(&none)).unwrap().unwrap(), added);
        let doc = super::parse(&e, nv as usize).unwrap();
        let (_, at, len) = doc.blocks[0];
        assert_eq!(len, 4 * 0x18, "four whole structs, no padding");
        assert_eq!(f32::from_le_bytes(e[at + 3 * 0x18 + 4..at + 3 * 0x18 + 8].try_into().unwrap()), -3.0, "the copy a whole struct on");
    }

    /// A pair added to a map (113: { u8 1, 7 bytes, u64 reference, u16 count, u16 capacity }): the pairs
    /// move to a copy of their region at the end of the virtual block, the reference points there, count
    /// and capacity are 2, nothing else in the physical block changes, and the resource reads back as
    /// the XML given.
    #[test]
    fn a_pair_added_to_a_map() {
        let pair: &[_] = &[(0x51, 0, 74, 0, 0), (0x52, 4, 33, 0, 0)];
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x63, 8, 113, 0, 0)];
        let pairs: Vec<u8> = [0x71u32.to_le_bytes(), 1.5f32.to_le_bytes()].concat();
        let mut root = [5u32.to_le_bytes(), 0u32.to_le_bytes()].concat();
        root.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        root.extend(1u64.to_le_bytes()); // region 1, offset 0
        root.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        let (d, virt) = resource(&[(0xA1, 8, pair), (0xB2, 0x20, top)], (0xE1, &[(1, 0x71)]), &[(0xA1, pairs), (0xB2, root)], 2);
        let none = |_: u32| None;
        let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
        assert!(x.contains("<_0x00000063 n=\"1\">") && x.contains("<_0x00000051>0x00000071</_0x00000051>"), "{x}");
        let i = x[..x.rfind("<Item").unwrap()].rfind('\n').unwrap() + 1;
        let j = i + x[i..].find("</Item>\n").unwrap() + 8;
        let added = format!("{}{}{}", &x[..j], x[i..j].replace("0x00000071", "0x00000080").replace(">1.5<", ">-3<"), &x[j..]).replace("n=\"1\"", "n=\"2\"");
        let e = apply(&d, virt, &added).unwrap();
        let phys = d.len() - virt as usize;
        let nv = e.len() - phys;
        assert_eq!(to_xml(&e, nv as u64, &Dict(&none)).unwrap().unwrap(), added);
        // the root is the physical block's start: of it only the map's reference, count and capacity change
        let diff: Vec<usize> = (0..phys).filter(|&k| e[nv + k] != d[virt as usize + k]).collect();
        assert!(diff.iter().all(|&k| (16..28).contains(&k)), "{diff:?}");
        assert_eq!((&e[nv + 24..nv + 26], &e[nv + 26..nv + 28]), (&[2, 0][..], &[2, 0][..]), "count and capacity");
        // the reference: region 1 (the pairs' record now points at their copy) and an offset in it
        let r = u64::from_le_bytes(e[nv + 16..nv + 24].try_into().unwrap());
        assert_eq!(r & 0xF_FFFF, 1);
        let rg = u64::from_le_bytes(e[0x38..0x40].try_into().unwrap()) as usize - 0x5000_0000;
        let at = u64::from_le_bytes(e[rg + 8..rg + 16].try_into().unwrap()) as usize - 0x5000_0000 + (r >> 20 & 0xF_FFFF_FFFF) as usize;
        assert!(at >= virt as usize && at < nv, "the pairs are in the copy at the end of the virtual block");
        assert_eq!(e[at..at + 16], [0x71u32.to_le_bytes(), 1.5f32.to_le_bytes(), 0x80u32.to_le_bytes(), (-3f32).to_le_bytes()].concat());
    }

    /// With VICERPF_GAME_DIR: the PSO resources of the package (`0DRP` at +0x10), by top archive and
    /// entry type. Read whole: every resource of the types whose stores are PSO stores (11, 73, 87, 93,
    /// 94, 108, 111, 113, 115; docs/FORMAT.md, Entry types) and of type 74 (a first pass found all of its
    /// resources sampled to be PSO); of every other resource type the first 20 of each archive, to show
    /// they hold none. Each is a text table (stays JSON), or converts whole
    /// (no value as hex), or in part (values as hex, counted by member type), or not at all (why); every
    /// one that converts comes back byte for byte, and an edited value reads back. With
    /// VICERPF_SURVEY_EVERY=n only every n-th resource of the PSO types of each top archive and type is
    /// read (the first of each among them), and no other type.
    #[test]
    #[ignore = "reads the PSO resources of the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn pso_resource_survey() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let none = |_: u32| None;
        let pso = [11u8, 73, 74, 87, 93, 94, 108, 111, 113, 115];
        let cols = ["resources read", "0DRP", "text tables", "whole", "in part", "not at all", "back byte for byte", "edited"];
        let (mut rows, mut hex, mut why, mut sampled) = (BTreeMap::<(String, u8), [usize; 8]>::new(), BTreeMap::<u8, usize>::new(), BTreeMap::<String, usize>::new(), BTreeMap::<u8, [usize; 2]>::new());
        let mut failed = Vec::new();
        // what one entry gave: 0 not 0DRP, 1 text table, 2 whole, 3 in part, 4 not at all (why), 5 a read
        // failure; back byte for byte; edited; values as hex by member type
        type Got = (u8, String, bool, bool, Vec<u8>);
        let one = |data: &[u8], virt: u64, what: &str| -> Got {
            let dict = Dict(&none);
            if data.get(0x10..0x14) != Some(b"0DRP") || data.starts_with(b"PSIN") { return (0, String::new(), false, false, Vec::new()) }
            if crate::texttable::entries(data).is_ok_and(|t| t.is_some()) { return (1, String::new(), false, false, Vec::new()) }
            let x = match to_xml(data, virt, &dict) {
                Ok(Some(x)) => x,
                Ok(None) => return (4, "no root structure".into(), false, false, Vec::new()),
                // the reason without its numbers, so that alike ones count together
                Err(err) => return (4, format!("{err:#}").split(' ').map(|w| if w.contains("0x") { "N" } else { w }).collect::<Vec<_>>().join(" "), false, false, Vec::new()),
            };
            let doc = super::super::Doc::parse(data, virt).unwrap().unwrap();
            let hex: Vec<u8> = doc.walk(false).unwrap().leaves.iter().filter(|l| !doc.decoded(l.ty)).map(|l| l.ty).collect();
            assert!(apply(data, virt, &x).unwrap() == data, "{what}");
            let mut edited = false;
            if let Some(i) = x.find(">1<") {
                let y = format!("{}>2<{}", &x[..i], &x[i + 3..]);
                if let Ok(e) = apply(data, virt, &y) {
                    assert!(e != data && to_xml(&e, virt, &dict).unwrap().unwrap() == y, "{what}");
                    edited = true;
                }
            }
            (if hex.is_empty() { 2 } else { 3 }, String::new(), true, edited, hex)
        };
        let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
        let t0 = std::time::Instant::now();
        let every: usize = std::env::var("VICERPF_SURVEY_EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
        let mut seen = BTreeMap::<(String, u8), usize>::new();
        for a in ctx.archives(&dir).unwrap() {
            use rayon::prelude::*;
            let top = a.label.split('/').next().unwrap().to_string();
            let mut per = BTreeMap::<u8, usize>::new();
            let mut todo: Vec<_> = a.entries.iter().filter(|e| e.virt > 0 && !a.is_archive(e)).filter(|e| {
                let Some(ty) = e.ty else { return false };
                if every > 1 {
                    let s = seen.entry((top.clone(), ty)).or_default();
                    *s += 1;
                    return pso.contains(&ty) && (*s - 1) % every == 0;
                }
                let k = per.entry(ty).or_default();
                *k += 1;
                pso.contains(&ty) || *k <= 20
            }).collect();
            todo.sort_by_key(|e| e.offset);
            let got: Vec<(u8, Result<Got, String>)> = pool.install(|| todo.par_iter().map(|e| {
                let what = format!("{}/{:016x}", a.label, e.name);
                let t = std::time::Instant::now();
                let g = a.read(&ctx.exe, e).map(|d| one(&d, e.virt, &what)).map_err(|x| format!("{what}: {x:#}"));
                if t.elapsed().as_secs() >= 10 { eprintln!("slow: {what} {:?}", t.elapsed()) }
                (e.ty.unwrap(), g)
            }).collect());
            for (ty, g) in got {
                let (k, w, back, edited, hx) = match g { Ok(g) => g, Err(f) => { failed.push(f); continue } };
                if !pso.contains(&ty) {
                    let s = sampled.entry(ty).or_default();
                    s[0] += 1;
                    s[1] += (k > 0) as usize;
                }
                let row = rows.entry((top.clone(), ty)).or_default();
                row[0] += 1;
                if k == 0 { continue }
                row[1] += 1;
                row[k as usize + 1] += 1;
                row[6] += back as usize;
                row[7] += edited as usize;
                if k == 4 { *why.entry(w).or_default() += 1 }
                hx.into_iter().for_each(|t| *hex.entry(t).or_default() += 1);
            }
            if !todo.is_empty() { eprintln!("{:?} {} {}", t0.elapsed(), a.label, todo.len()) }
        }
        rows.retain(|_, r| r[1] > 0);
        println!("| archive | type | {} |\n|---|---|{}", cols.join(" | "), "---|".repeat(cols.len()));
        for ((a, t), r) in &rows {
            println!("| {a} | {t} | {} |", r.map(|n| n.to_string()).join(" | "));
        }
        println!("\n| member type | values as hex |\n|---|---|");
        for (t, n) in &hex { println!("| {t} | {n} |") }
        println!("\n| not converted, why | resources |\n|---|---|");
        for (w, n) in &why { println!("| {w} | {n} |") }
        println!("\nother resource types, read / with 0DRP (the first 20 of each archive): {sampled:?}");
        for f in &failed { println!("FAILED {f}") }
        assert!(failed.is_empty() && rows.values().any(|r| r[6] > 0));
    }
}
