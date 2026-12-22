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
