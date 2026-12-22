//! PSIN instance data to XML and back: the LSCH kind, the older big-endian kind (PMAP and PSCH, read as
//! the game makes it into the LSCH kind: `Doc::older`), and PSO resources, which are that kind as the
//! game holds it in memory (resource.rs).
//!
//! The PSIN section starts with a table of blocks, 16 bytes each { u32 type hash, u32 size, 0xAA x 8 },
//! then the blocks, each aligned to 16. A reference is a u64: block number (from 1) in the low 20
//! bits, byte offset in the block in the next 36; null when its low 56 bits are 0 (0x145161330). The
//! root struct is where the reference at +0x18 of the LRSC section points, of its block's type
//! (0x1409DFCCA). The LSCH schema gives each struct's members { name, offset, u8 type, u8 sub, u16
//! ref, u32 extra }; a container's element is the member named 0x100 at index `ref`. Types (sizes
//! from 57,105 structs, values checked against the data):
//!
//! | type | value |
//! |---|---|
//! | 1 | bool |
//! | 16, 17, 18, 19, 20, 21, 22, 23 | s8, u8, s16, u16, s32, u32, s64, u64 |
//! | 32, 33 | f16, f32 |
//! | 48, 49, 50, 51, 52, 53, 54 | 2, 3, 3, 4, 4 floats (8, 16, 12, 16, 16 bytes), 3x4 and 4x4 floats |
//! | 74, 75 | 32-bit name hash (joaat) |
//! | 77 | 32-bit hash of a name in a namespace, the low 6 bits of sub (29: a text label in the item catalogs) |
//! | 96, 97, 98 | enum of 1, 2, 4 bytes; extra = the enum's hash (LENM) |
//! | 5 | struct inside this one; extra = its hash |
//! | 7 | reference to a struct (the block's type) |
//! | 80 | fixed array: extra elements |
//! | 82 | array { u64 ref, u16 count, u16 capacity } |
//! | 92 | array { u32 count, u32 capacity, u64 ref } |
//! | 113 | map { u8 1, 7 bytes, u64 ref, u16 count, u16 capacity }: count structs of the type of the block ref points into |
//! | 117 | hash map { u32 groups, u32 count, u64 ref } of a hash to a reference (`Doc::hash_map`); each pair an `<Item key="...">` with its `<value>` |
//!
//! Other types (8, 12, 66, 68, 79, 83, 99, 101, ...) are shown as hex. The XML holds
//! one element per value, in order; converting back walks the same order and writes only the values
//! whose text changed, in place, so an unedited file gives the same bytes. References can not change;
//! items may be added to an array or a map, anywhere in it (`grown`). XML whose root element has no `block` attribute was written before the
//! root and the maps were read (earlier builds): it starts at the first block and shows maps as hex,
//! and is applied that way. A `block` that is not the root's block is refused.

pub(crate) mod resource;

use crate::psin::Dict;
use anyhow::{bail, ensure, Context, Result};
use std::collections::HashMap;
use std::fmt::Write as _;
use vicerpf_core::hash::joaat;

#[derive(Clone, Copy)]
struct Member {
    name: u32,
    off: u32,
    ty: u8,
    refi: u16,
    extra: u32,
}

struct Doc<'a> {
    d: &'a [u8],
    structs: HashMap<u32, (u32, Vec<Member>)>,
    enums: HashMap<u32, Vec<(i64, u32)>>,
    blocks: Vec<(u32, usize, usize)>,
    /// (type, where it is, block number) of the root struct
    root: Option<(u32, usize, usize)>,
    /// the older form: numbers are big-endian
    be: bool,
}

fn rd<const N: usize>(d: &[u8], o: usize) -> Result<[u8; N]> {
    Ok(d.get(o..o + N).context("PSIN: read past the end")?.try_into().unwrap())
}

/// A schema member of 16 bytes (`LSCH`, and a resource's schemas).
fn member(b: &[u8], q: usize) -> Result<Member> {
    Ok(Member {
        name: u32::from_le_bytes(rd(b, q)?),
        off: u32::from_le_bytes(rd(b, q + 4)?),
        ty: *b.get(q + 8).context("PSIN: read past the end")?,
        refi: u16::from_le_bytes(rd(b, q + 10)?),
        extra: u32::from_le_bytes(rd(b, q + 12)?),
    })
}

/// The member type the game gives a member of the older form's PSCH (its type and the low 6 bits of
/// its subtype): 0x1402948A0, through the jump tables at 0x146763808 and 0x1467638AC and the byte
/// tables at 0x1465A1E80 (strings) and 0x1465A1E90 (arrays). 0 is no type (types 8, 9 and 10 among them).
fn older_type(t: u8, sub: u8) -> u8 {
    let pick = |table: &[u8]| table.get(sub as usize).copied().unwrap_or(0);
    match t {
        0 => 1,
        1..=6 => t + 15,
        7 => 33,
        11 => pick(b"@BBDEGIJJJKMMNOO"),
        12 => pick(&[5, 7, 7, 7, 7, 12, 10]),
        13 => pick(b"RSPXPVZZZ\0\\T^"),
        14 => pick(&[105, 98, 97, 96]),
        15 => pick(&[101, 100, 99, 103, 104]),
        16 => pick(&[0, 113, 115, 117]),
        17 | 23 => 54,
        18 | 24 => 56,
        19 => 49,
        20 => 51,
        21 | 36 => 52,
        22 => 53,
        25 => 34,
        26 => 2,
        27 => 3,
        28 | 31 => 22,
        29 | 32 => 23,
        30 => 32,
        33 => 35,
        34 => 8,
        35 => 48,
        37 => 57,
        38 => pick(&[118, 119]),
        39 => 13,
        40 => 50,
        200..=206 => [68, 73, 92, 82, 115, 117, 113][t as usize - 200],
        _ => 0,
    }
}

/// The width of the numbers the game swaps in a value of this type when it reads the older form
/// (0x145B4C5B0: 0x14407C9C0 swaps a u16, 0x14407C9D0 a u32, 0x14407C9E0 a u64, 0x14407CA30,
/// 0x14407CA50 and 0x14407CA80 16, 48 and 64 bytes as u32s, 0x14407C9F0 two u32 for type 48 and
/// 0x14407CA10 three for type 50).
fn width(ty: u8) -> Option<usize> {
    Some(match ty {
        1 | 16 | 17 | 96 => 1,
        18 | 19 | 32 | 97 => 2,
        20 | 21 | 33 | 74 | 75 | 98 | 48..=54 => 4,
        22 | 23 => 8,
        _ => return None,
    })
}

/// A value: where it is, its type, its byte length, and its enum (for enums).
struct Leaf {
    at: usize,
    ty: u8,
    len: usize,
    extra: u32,
}

struct Out<'a> {
    xml: Option<(String, &'a Dict<'a>)>,
    leaves: Vec<Leaf>,
    /// values and containers walked, plus the values' bytes: arrays and references that repeat one
    /// another (or elements of no size) could otherwise make an XML of any size from a small file
    cost: usize,
    /// as XML without `block` has the values: maps as hex
    old: bool,
    /// where every value and container is, for the survey's blocks reached
    #[cfg(test)]
    seen: Vec<usize>,
    /// when collected: every container shown with `n`, in the XML's order (None: a fixed array)
    arrays: Option<Vec<Option<Arr>>>,
    /// non-empty arrays and maps, and non-null references, walked
    links: usize,
}

/// An array (82 or 92) or a map (113) as `apply` grows it: where its count and reference are, its type, count,
/// reference, element size and element.
struct Arr {
    at: usize,
    ty: u8,
    count: usize,
    refr: u64,
    stride: usize,
    el: Member,
}

thread_local! {
    /// Type 77 as builds up to 0.9.4 showed it, as hex, while XML they wrote is applied (`apply`).
    static HEX77: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn size(ty: u8) -> Option<usize> {
    Some(match ty {
        1 | 16 | 17 | 96 => 1,
        18 | 19 | 32 | 97 => 2,
        20 | 21 | 33 | 74 | 75 | 98 => 4,
        77 if !HEX77.get() => 4,
        22 | 23 | 48 | 7 => 8,
        50 => 12,
        49 | 51 | 52 | 82 | 92 => 16,
        53 => 48,
        54 => 64,
        _ => return None,
    })
}

fn f16_to_f32(h: u16) -> f32 {
    let (s, e, m) = ((h >> 15) as u32, ((h >> 10) & 0x1F) as u32, (h & 0x3FF) as u32);
    let bits = match (e, m) {
        (0, 0) => s << 31,
        (0, _) => {
            // subnormal: normalise
            let mut e = 127 - 15 + 1;
            let mut m = m;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            s << 31 | (e as u32) << 23 | (m & 0x3FF) << 13
        }
        (31, 0) => s << 31 | 0xFF << 23,
        (31, _) => s << 31 | 0xFF << 23 | m << 13,
        _ => s << 31 | (e + 127 - 15) << 23 | m << 13,
    };
    f32::from_bits(bits)
}

fn f32_to_f16(f: f32) -> u16 {
    let b = f.to_bits();
    let s = ((b >> 16) & 0x8000) as u16;
    let e = ((b >> 23) & 0xFF) as i32;
    let m = b & 0x7F_FFFF;
    if e == 0xFF {
        return s | 0x7C00 | if m != 0 { 0x200 } else { 0 };
    }
    let e2 = e - 127 + 15;
    if e2 >= 31 {
        return s | 0x7C00;
    }
    if e2 <= 0 {
        if e2 < -10 {
            return s;
        }
        let m = m | 0x80_0000;
        let shift = (14 - e2) as u32;
        let half = 1 << (shift - 1);
        let r = m >> shift;
        let rem = m & ((1 << shift) - 1);
        let r = if rem > half || (rem == half && r & 1 == 1) { r + 1 } else { r };
        return s | r as u16;
    }
    let r = (e2 as u32) << 10 | m >> 13;
    let rem = m & 0x1FFF;
    let r = if rem > 0x1000 || (rem == 0x1000 && r & 1 == 1) { r + 1 } else { r };
    s | r as u16
}

fn xml_name(dict: &Dict, h: u32) -> String {
    match (dict.0)(h) {
        Some(n) if n.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && n.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) => n,
        _ => format!("_0x{h:08X}"),
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

impl<'a> Doc<'a> {
    /// A PSIN file, or a PSO resource (`virt` bytes of virtual block, then its physical block).
    fn parse(d: &'a [u8], virt: u64) -> Result<Option<Doc<'a>>> {
        if !d.starts_with(b"PSIN") && d.get(0x10..0x14) == Some(b"0DRP") {
            return resource::parse(d, virt as usize).map(Some);
        }
        ensure!(d.starts_with(b"PSIN"), "not a PSIN file");
        let mut secs = HashMap::new();
        let mut p = 0;
        while p + 8 <= d.len() {
            let n = u32::from_be_bytes(rd(d, p + 4)?) as usize;
            if n < 8 || p + n > d.len() {
                break;
            }
            secs.insert(<[u8; 4]>::try_from(&d[p..p + 4]).unwrap(), (p, n));
            p += n;
        }
        let Some(&(o, n)) = secs.get(b"LSCH") else { return Doc::older(d, &secs) };
        let body = &d[o + 8..o + n];
        let (mut hdrs, mut q) = (Vec::new(), 0);
        while q + 32 <= body.len() && body[q + 16..q + 24] == [0xAA; 8] {
            hdrs.push((u32::from_le_bytes(rd(body, q)?), u32::from_le_bytes(rd(body, q + 24)?), u16::from_le_bytes(rd(body, q + 30)?)));
            q += 32;
        }
        let mut structs = HashMap::new();
        for (name, sz, cnt) in hdrs {
            let mems = (0..cnt as usize).map(|k| member(body, q + 16 * k)).collect::<Result<_>>()?;
            q += 16 * cnt as usize;
            structs.insert(name, (sz, mems));
        }
        let mut enums = HashMap::new();
        if let Some(&(o, n)) = secs.get(b"LENM") {
            for e in crate::psin::parse_lenm(&d[o + 8..o + n])? {
                enums.insert(e.name_hash, e.values.iter().map(|&(v, n)| (v, n as u32)).collect());
            }
        }
        let mut blocks = Vec::new();
        let mut p = 8;
        let mut hs = Vec::new();
        while p + 16 <= d.len() && d[p + 8..p + 16] == [0xAA; 8] {
            hs.push((u32::from_le_bytes(rd(d, p)?), u32::from_le_bytes(rd(d, p + 4)?) as usize));
            p += 16;
        }
        let mut at = (8 + 16 * hs.len()).next_multiple_of(16);
        for (t, n) in hs {
            ensure!(at + n <= d.len(), "PSIN block past the end");
            blocks.push((t, at, n));
            at = (at + n).next_multiple_of(16);
        }
        let mut doc = Doc { d, structs, enums, blocks, root: None, be: false };
        // LRSC holds a 0DRP resource header whose +0x10 is the root's reference: 0x1420ACB90 copies it
        // to +0x20 of the resource, which 0x1409DFCCA reads.
        if let Some(&(o, n)) = secs.get(b"LRSC") {
            if n >= 0x20 {
                doc.set_root(u64::from_le_bytes(rd(d, o + 0x18)?))?;
            }
        }
        Ok(Some(doc))
    }

    /// The root from its reference. A root that is a 0xDE396FE2 document is the binary-XML kind, psin.rs's.
    fn set_root(&mut self, r: u64) -> Result<()> {
        let x = self.reference(r)?.filter(|x| x.0 != 0xDE39_6FE2 && self.structs.contains_key(&x.0));
        self.root = x.map(|x| (x.0, x.1, (r & 0xF_FFFF) as usize));
        Ok(())
    }

    /// The older form: `PSIN`, `PMAP`, `PSCH` and no `LSCH`, its numbers big-endian. When the reader
    /// 0x14407E700 finds no `LRSC` (from 0x14407ECDB) it swaps PMAP (0x145F029B0) and PSCH (0x14407C850)
    /// in place, makes the schema of the form above from PSCH (0x145B60AB0: a structure 0x145B60BA0,
    /// a member 0x145B60E90, its type 0x1402948A0), the blocks from PMAP (0x145DE2500), the root's
    /// reference from PMAP +8 (0x14407ED70), and swaps each block's values by that schema
    /// (0x145B925D0). vicerpf reads it the same way, but does not swap: it reads the numbers big-endian.
    fn older(d: &'a [u8], secs: &HashMap<[u8; 4], (usize, usize)>) -> Result<Option<Doc<'a>>> {
        let (Some(&(pm, _)), Some(&(ps, _)), Some(&(sc, _))) = (secs.get(b"PMAP"), secs.get(b"PSIN"), secs.get(b"PSCH")) else { return Ok(None) };
        let be16 = |o: usize| -> Result<u16> { Ok(u16::from_be_bytes(rd(d, o)?)) };
        let be32 = |o: usize| -> Result<u32> { Ok(u32::from_be_bytes(rd(d, o)?)) };
        // PMAP: u32 root block at +8, u16 count at +0x10, then { u32 type, u32 offset from the PSIN
        // section, u32, u32 size } a block from +0x18; a type below 0x100 is a member type (0x145B926C0)
        let mut blocks = Vec::new();
        for i in 0..be16(pm + 0x10)? as usize {
            let e = pm + 0x18 + 16 * i;
            let (t, at, n) = (be32(e)?, ps + be32(e + 4)? as usize, be32(e + 12)? as usize);
            ensure!(at + n <= d.len(), "PSIN block past the end");
            let t = match t {
                11 | 13..=16 => 0,
                12 => 66,
                0..=0xFF => older_type(t as u8, 0) as u32,
                _ => t,
            };
            blocks.push((t, at, n));
        }
        // PSCH: u32 count, then { u32 name, u32 offset } an element. A structure (first byte 0): u16
        // count at +2, u32 size at +4, members of 12 bytes from +0xC { u32 name, u8 type, u8 subtype
        // (its top 2 bits are bits 16 and 17 of the offset), u16 offset, u32 reference: a structure's or
        // enum's hash, else two u16 }. An enum (1): u16 count at +2, values of 16 bytes from +4
        // { u32 name, 4 bytes, s64 value }.
        let (mut structs, mut enums) = (HashMap::new(), HashMap::new());
        for i in 0..be32(sc + 8)? as usize {
            let (name, at) = (be32(sc + 12 + 8 * i)?, sc + be32(sc + 16 + 8 * i)? as usize);
            let n = be16(at + 2)? as usize;
            match rd::<1>(d, at)?[0] {
                0 => {
                    let mut mems = Vec::new();
                    for m in (0..n).map(|k| at + 12 + 12 * k) {
                        let [t, sub] = rd(d, m + 4)?;
                        let ty = older_type(t, sub & 0x3F);
                        let (hi, lo) = (be16(m + 8)?, be16(m + 10)?);
                        // as 0x145B60E90 fills a member's ref and extra, by its type's high nibble
                        let (refi, extra) = match ty >> 4 {
                            5 => (lo & 0xFFF, hi as u32),
                            6 if (99..=104).contains(&ty) => (hi, 0),
                            7 => (0, hi as u32 | (lo as u32) << 16),
                            4 | 8 => (0, hi as u32),
                            _ => (0, be32(m + 8)?),
                        };
                        mems.push(Member { name: be32(m)?, off: be16(m + 6)? as u32 | ((sub >> 6) as u32) << 16, ty, refi, extra });
                    }
                    structs.insert(name, (be32(at + 4)?, mems));
                }
                1 => {
                    let vals = (0..n).map(|k| at + 4 + 16 * k).map(|v| Ok((i64::from_be_bytes(rd(d, v + 8)?), be32(v)?))).collect::<Result<_>>()?;
                    enums.insert(name, vals);
                }
                k => bail!("PSCH: element {i} is of kind {k}"),
            }
        }
        let mut doc = Doc { d, structs, enums, blocks, root: None, be: true };
        // the game takes the 8 bytes at PMAP +8 for the root's reference, the first 4 swapped
        doc.set_root(be32(pm + 8)? as u64 | (u32::from_le_bytes(rd(d, pm + 12)?) as u64) << 32)?;
        Ok(Some(doc))
    }

    /// A count of `n` bytes at `at`, in the file's byte order.
    fn num(&self, at: usize, n: usize) -> Result<u64> {
        let mut v = [0u8; 8];
        v[..n].copy_from_slice(self.d.get(at..at + n).context("PSIN: read past the end")?);
        if self.be {
            v[..n].reverse();
        }
        Ok(u64::from_le_bytes(v))
    }

    /// The reference at `at`. In the older form the game swaps only its first 4 bytes (0x14407C9D0).
    fn ref_at(&self, at: usize) -> Result<u64> {
        Ok(if self.be { self.num(at, 4)? | (u32::from_le_bytes(rd(self.d, at + 4)?) as u64) << 32 } else { self.num(at, 8)? })
    }

    /// Whether a value of this type is shown as a value (else as hex).
    fn decoded(&self, ty: u8) -> bool {
        size(ty).is_some() && (!self.be || width(ty).is_some())
    }

    /// A value's bytes in little-endian order (or back): in the older form, its numbers reversed.
    fn le(&self, ty: u8, b: &[u8]) -> Vec<u8> {
        let mut v = b.to_vec();
        if let (true, Some(w)) = (self.be, width(ty)) {
            v.chunks_mut(w).for_each(|c| c.reverse());
        }
        v
    }

    /// The first block, where XML without `block` starts.
    fn first(&self) -> Option<(u32, usize)> {
        self.blocks.first().filter(|b| self.structs.contains_key(&b.0)).map(|b| (b.0, b.1))
    }

    /// The values from the root, or (`old`) as XML without `block` has them (`apply` walks them with its XML).
    #[cfg(test)]
    fn walk(&self, old: bool) -> Result<Out<'static>> {
        let (t, at) = if old { self.first() } else { self.root.map(|r| (r.0, r.1)) }.context("this PSIN file is not of the kind whose data converts")?;
        let mut out = Out { xml: None, leaves: Vec::new(), cost: 0, old, #[cfg(test)] seen: Vec::new(), arrays: None, links: 0 };
        self.walk_struct(t, at, 0, &mut out)?;
        Ok(out)
    }

    /// (block type, where it points, where its block ends), None for null.
    fn reference(&self, r: u64) -> Result<Option<(u32, usize, usize)>> {
        if r << 8 == 0 {
            return Ok(None);
        }
        let (bi, off) = ((r & 0xF_FFFF) as usize, (r >> 20 & 0xF_FFFF_FFFF) as usize);
        let &(t, at, n) = self.blocks.get(bi.wrapping_sub(1)).with_context(|| format!("reference 0x{r:x}: no block {bi}"))?;
        ensure!(off <= n, "reference 0x{r:x} past its block");
        Ok(Some((t, at + off, at + n)))
    }

    /// A hash map (type 117) of a 32-bit hash to a reference: { u32 groups, u32 count, u64 ref }, the
    /// reference to `groups` groups of 0x110 bytes, each 16 control bytes (a slot's key & 0x7F, 0x80 for an
    /// empty slot) then 16 slots { u32 key, u32 0, u64 value }. `extra` holds the key's and the value's
    /// member numbers (low and high 16 bits). The key, the value and where each pair's slot is, in the
    /// groups' order; None for an empty map, or a map of another form, which stays hex (the data: anim
    /// scenes' entities, sections and events, `.zas`).
    #[allow(clippy::type_complexity)]
    fn hash_map(&self, m: &Member, mems: &[Member], at: usize) -> Result<Option<(Member, Member, Vec<usize>)>> {
        let el = |i: u32| mems.get(i as usize).filter(|e| e.name == 0x100).copied();
        let (Some(k), Some(v)) = (el(m.extra & 0xFFFF), el(m.extra >> 16)) else { return Ok(None) };
        if !matches!(k.ty, 74 | 75) || v.ty != 7 {
            return Ok(None);
        }
        let (groups, count) = (self.num(at, 4)? as usize, self.num(at + 4, 4)? as usize);
        let Some((_, p, end)) = self.reference(self.ref_at(at + 8)?)? else { return Ok(None) };
        if count == 0 || groups.checked_mul(0x110).is_none_or(|n| p + n > end) {
            return Ok(None);
        }
        let mut slots = Vec::new();
        for g in (0..groups).map(|g| p + g * 0x110) {
            for i in (0..16).filter(|&i| self.d[g + i] != 0x80) {
                let s = g + 16 + i * 16;
                // a control byte that is not its key's: not this form
                if self.d[g + i] as u64 != self.num(s, 4)? & 0x7F {
                    return Ok(None);
                }
                slots.push(s);
            }
        }
        Ok((slots.len() == count).then_some((k, v, slots)))
    }

    /// Where new items of block `bi` may start: a multiple of its struct's size, where the game steps
    /// through a block one struct at a time, in a PSIN file and a PSO resource's region alike (stock blocks
    /// are whole structs: the copy of an item 8 bytes off in catalog_sp's 0x102B3CF2 block had its array's
    /// capacity set from the bytes before it, and an archetype 8 bytes off in a .ztyp was never constructed);
    /// else 16.
    fn unit(&self, bi: usize) -> usize {
        let s = self.blocks.get(bi.wrapping_sub(1)).and_then(|b| self.structs.get(&b.0)).map_or(0, |s| s.0 as usize);
        if s > 0 { s } else { 16 }
    }

    fn stride(&self, m: &Member) -> Option<usize> {
        if m.ty == 5 { self.structs.get(&m.extra).map(|s| s.0 as usize) } else { size(m.ty) }
    }

    fn walk_struct(&self, name: u32, at: usize, depth: usize, out: &mut Out) -> Result<()> {
        ensure!(depth < 64, "PSIN nested too deep");
        let (sz, mems) = self.structs.get(&name).context("struct not in the schema")?;
        ensure!(at + *sz as usize <= self.d.len(), "struct past the end");
        let real: Vec<u32> = mems.iter().filter(|m| m.name != 0x100).map(|m| m.off).collect();
        for m in mems.iter().filter(|m| m.name != 0x100) {
            // a value's room: up to the next member, or the struct's end
            let room = real.iter().copied().filter(|&o| o > m.off).min().unwrap_or(*sz).saturating_sub(m.off);
            let tag = match &out.xml { Some((_, dict)) => xml_name(dict, m.name), None => String::new() };
            self.walk_value(m, mems, at + m.off as usize, room as usize, &tag, depth, out)?;
        }
        Ok(())
    }

    fn open(&self, out: &mut Out, depth: usize, tag: &str, attrs: &str) {
        if let Some((x, _)) = &mut out.xml {
            let _ = writeln!(x, "{}<{tag}{attrs}>", "  ".repeat(depth));
        }
    }
    fn close(&self, out: &mut Out, depth: usize, tag: &str) {
        if let Some((x, _)) = &mut out.xml {
            let _ = writeln!(x, "{}</{tag}>", "  ".repeat(depth));
        }
    }
    fn empty(&self, out: &mut Out, depth: usize, tag: &str, attrs: &str) {
        if let Some((x, _)) = &mut out.xml {
            let _ = writeln!(x, "{}<{tag}{attrs} />", "  ".repeat(depth));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn leaf(&self, out: &mut Out, depth: usize, tag: &str, at: usize, ty: u8, len: usize, extra: u32) -> Result<()> {
        // a member's offset is not checked against its struct's size
        ensure!(at + len <= self.d.len(), "PSIN: a value past the end");
        out.cost += len;
        if let Some((x, dict)) = &mut out.xml {
            let text = self.show(at, ty, len, extra, Some(dict));
            let hex = if !self.decoded(ty) { " hex=\"1\"" } else { "" };
            let _ = writeln!(x, "{}<{tag}{hex}>{}</{tag}>", "  ".repeat(depth), esc(&text));
        }
        out.leaves.push(Leaf { at, ty, len, extra });
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_value(&self, m: &Member, mems: &[Member], at: usize, room: usize, tag: &str, depth: usize, out: &mut Out) -> Result<()> {
        let d = depth + 1;
        // a file's values each have bytes of their own, so 8 walks and value bytes per byte of the file
        // means repeats; every PSIN file and PSO resource of the package stays under it (the surveys)
        out.cost += 1;
        ensure!(out.cost <= 8 * self.d.len() + 1024, "PSIN: more values than the file holds bytes (arrays or references that repeat one another, or elements of no size)");
        #[cfg(test)]
        out.seen.push(at);
        let name_of = |out: &Out, h: u32| match &out.xml { Some((_, dict)) => xml_name(dict, h), None => String::new() };
        match m.ty {
            5 if self.structs.contains_key(&m.extra) => {
                let t = name_of(out, m.extra);
                self.open(out, d, tag, &format!(" type=\"{t}\""));
                self.walk_struct(m.extra, at, d, out)?;
                self.close(out, d, tag);
            }
            7 => match self.reference(self.ref_at(at)?)? {
                None => self.empty(out, d, tag, " null=\"1\""),
                Some((t, p, _)) if self.structs.contains_key(&t) => {
                    out.links += 1;
                    let tn = name_of(out, t);
                    self.open(out, d, tag, &format!(" type=\"{tn}\""));
                    self.walk_struct(t, p, d, out)?;
                    self.close(out, d, tag);
                }
                Some(_) => self.leaf(out, d, tag, at, 0, 8, 0)?,
            },
            80 | 82 | 92 | 113 if !(out.old && m.ty == 113) => {
                let mut el = mems.get(m.refi as usize).filter(|e| e.name == 0x100).copied();
                let (count, base) = match m.ty {
                    80 => (m.extra as usize, Some(at)),
                    // the counts and references where 0x145B4C5B0 swaps them for 82 (0x145B4C9F0) and 92 (0x14407CA10)
                    82 => (self.num(at + 8, 2)? as usize, self.reference(self.ref_at(at)?)?.map(|x| x.1)),
                    92 => (self.num(at, 4)? as usize, self.reference(self.ref_at(at + 8)?)?.map(|x| x.1)),
                    _ => {
                        // a map: 0x140C0FB90 takes its reference at +8, 0x14407CAF0 swaps it and the
                        // u16 count and capacity after it; its pairs are structs of the type of the block
                        // it points into (the data: all 5,649 non-empty maps of data.rpf's files)
                        let r = self.reference(self.ref_at(at + 8)?)?;
                        el = r.map(|x| Member { name: 0x100, off: 0, ty: 5, refi: 0, extra: x.0 });
                        (self.num(at + 16, 2)? as usize, r.map(|x| x.1))
                    }
                };
                let stride = el.as_ref().and_then(|e| self.stride(e));
                match (el, stride, base) {
                    (Some(el), Some(stride), Some(base)) if count > 0 => {
                        ensure!(base + count * stride <= self.d.len(), "array past the end");
                        // a fixed array is in place: an item that holds one is copied whole
                        if m.ty != 80 {
                            out.links += 1;
                        }
                        if let Some(arrays) = &mut out.arrays {
                            let arr = match m.ty {
                                82 | 92 | 113 => Some(Arr { at, ty: m.ty, count, refr: self.ref_at(if m.ty == 82 { at } else { at + 8 })?, stride, el }),
                                _ => None,
                            };
                            arrays.push(arr);
                        }
                        self.open(out, d, tag, &format!(" n=\"{count}\""));
                        for i in 0..count {
                            self.walk_value(&el, mems, base + i * stride, stride, "Item", d, out)?;
                        }
                        self.close(out, d, tag);
                    }
                    (_, _, _) if count == 0 => {
                        if let Some(a) = &mut out.arrays {
                            a.push(matches!(m.ty, 82 | 92 | 113).then_some(Arr { at, ty: m.ty, count: 0, refr: 0, stride: 0, el: *m }));
                        }
                        self.empty(out, d, tag, " n=\"0\"")
                    }
                    _ => self.leaf(out, d, tag, at, 0, if matches!(m.ty, 80 | 113) { room } else { 16 }, 0)?,
                }
            }
            117 if !out.old && self.hash_map(m, mems, at)?.is_some() => {
                let (k, v, slots) = self.hash_map(m, mems, at)?.unwrap();
                out.links += 1;
                self.open(out, d, tag, "");
                for s in slots {
                    // the key is shown, not a value: its control byte and group go with it
                    let key = match &out.xml { Some((_, dict)) => esc(&self.show(s, k.ty, 4, k.extra, Some(dict))), None => String::new() };
                    self.open(out, d + 1, "Item", &format!(" key=\"{key}\""));
                    self.walk_value(&v, mems, s + 8, 8, "value", d + 1, out)?;
                    self.close(out, d + 1, "Item");
                }
                self.close(out, d, tag);
            }
            t if size(t).is_some() => self.leaf(out, d, tag, at, t, size(t).unwrap(), m.extra)?,
            // hex; the member type is kept for the survey (show and parse_value treat it as hex)
            t => self.leaf(out, d, tag, at, t, room.min(self.d.len().saturating_sub(at)), 0)?,
        }
        Ok(())
    }

    /// A value as text (with names when `dict` is given).
    fn show(&self, at: usize, ty: u8, len: usize, extra: u32, dict: Option<&Dict>) -> String {
        let raw = &self.d[at..at + len];
        if !self.decoded(ty) {
            return raw.iter().map(|x| format!("{x:02x}")).collect();
        }
        let b = &self.le(ty, raw)[..];
        let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let floats = |n: usize| (0..n).map(|i| format!("{}", f(4 * i))).collect::<Vec<_>>().join(", ");
        let int = |signed: bool| -> i128 {
            let mut v = [0u8; 16];
            v[..len].copy_from_slice(b);
            let u = u128::from_le_bytes(v);
            if signed && len < 16 && b[len - 1] & 0x80 != 0 { (u | !0u128 << (8 * len)) as i128 } else { u as i128 }
        };
        match ty {
            1 => if b[0] != 0 { "true".into() } else { "false".into() },
            16 | 18 | 20 | 22 => int(true).to_string(),
            17 | 19 | 21 | 23 => int(false).to_string(),
            32 => format!("{}", f16_to_f32(u16::from_le_bytes([b[0], b[1]]))),
            33 => format!("{}", f(0)),
            48 => floats(2),
            49 | 50 => floats(3),
            51 | 52 => floats(4),
            53 => floats(12),
            54 => floats(16),
            74 | 75 | 77 => {
                let h = u32::from_le_bytes(b.try_into().unwrap());
                dict.and_then(|dict| (dict.0)(h)).filter(|_| h != 0).unwrap_or_else(|| format!("0x{h:08X}"))
            }
            96..=98 => {
                let v = int(true) as i64;
                let name = self.enums.get(&extra).and_then(|vals| vals.iter().find(|x| x.0 == v)).and_then(|x| dict.and_then(|dict| (dict.0)(x.1)));
                name.unwrap_or_else(|| v.to_string())
            }
            _ => b.iter().map(|x| format!("{x:02x}")).collect(),
        }
    }

    /// Text back to a value's bytes.
    fn parse_value(&self, text: &str, l: &Leaf) -> Result<Vec<u8>> {
        let t = text.trim();
        if !self.decoded(l.ty) {
            ensure!(t.len() == 2 * l.len && t.is_ascii(), "{t:?}: {} hex digits expected", 2 * l.len);
            return (0..l.len).map(|i| u8::from_str_radix(&t[2 * i..2 * i + 2], 16)).collect::<std::result::Result<_, _>>().context("not hex");
        }
        let cur = self.le(l.ty, &self.d[l.at..l.at + l.len]);
        // a number past a float's range would become infinity
        let float = |x: &str, max: f32, what: &str| -> Result<f32> {
            let v = x.trim().parse::<f32>().with_context(|| format!("{x:?}: not a number"))?;
            ensure!(v.is_finite() && v.abs() <= max, "{}: out of range for {what} (-{max:e} to {max:e})", x.trim());
            Ok(v)
        };
        let floats = |n: usize, len: usize| -> Result<Vec<u8>> {
            let v: Vec<f32> = t.split(',').map(|x| float(x, f32::MAX, "a 32-bit float")).collect::<Result<_>>().with_context(|| format!("{t:?}: not {n} numbers"))?;
            let before = if matches!(l.ty, 48 | 50) { " (builds before this one showed type 48 as one number and 50 as two: convert the entry again)" } else { "" };
            ensure!(v.len() == n, "{t:?}: {n} numbers expected{before}");
            let mut out: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
            out.extend_from_slice(&cur[out.len()..len]); // padding as it was
            Ok(out)
        };
        let int = |signed: bool| -> Result<Vec<u8>> {
            let v: i128 = t.parse().with_context(|| format!("{t:?}: not a whole number"))?;
            let bits = 8 * l.len as u32;
            let (lo, hi) = if signed { (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1) } else { (0, (1i128 << bits) - 1) };
            ensure!((lo..=hi).contains(&v), "{t}: out of range for {} {bits}-bit integer ({lo} to {hi})", if signed { "a signed" } else { "an unsigned" });
            Ok(v.to_le_bytes()[..l.len].to_vec())
        };
        let v = match l.ty {
            1 => match t {
                "true" | "1" => vec![1],
                "false" | "0" => vec![0],
                _ => bail!("{t:?}: true or false"),
            },
            16 | 18 | 20 | 22 => int(true)?,
            17 | 19 | 21 | 23 => int(false)?,
            32 => f32_to_f16(float(t, 65504.0, "a 16-bit float")?).to_le_bytes().to_vec(),
            33 => float(t, f32::MAX, "a 32-bit float")?.to_le_bytes().to_vec(),
            48 => floats(2, 8)?,
            49 => floats(3, 16)?,
            50 => floats(3, 12)?,
            51 | 52 => floats(4, 16)?,
            53 => floats(12, 48)?,
            54 => floats(16, 64)?,
            74 | 75 | 77 => match t.strip_prefix("0x").and_then(|h| u32::from_str_radix(h, 16).ok()) {
                Some(h) => h.to_le_bytes().to_vec(),
                None => joaat(t).to_le_bytes().to_vec(),
            },
            96..=98 => match t.parse::<i128>() {
                // a number as it is shown: signed
                Ok(_) => int(true)?,
                Err(_) => {
                    let h = joaat(t);
                    let v = self.enums.get(&l.extra).and_then(|vals| vals.iter().find(|x| x.1 == h)).map(|x| x.0).with_context(|| format!("{t:?}: not a value of this enum"))?;
                    v.to_le_bytes()[..l.len].to_vec()
                }
            },
            t => unreachable!("type {t} has no size"),
        };
        Ok(self.le(l.ty, &v))
    }

    /// The text builds before this one gave a value of type 48 (one f64) or 50 (two floats), which in
    /// their XML, unedited, changes nothing.
    fn shown_before(&self, l: &Leaf) -> Option<String> {
        let b = self.d.get(l.at..l.at + 8).filter(|_| !self.be)?;
        let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        match l.ty {
            48 => Some(format!("{}", f64::from_le_bytes(b.try_into().unwrap()))),
            50 => Some(format!("{}, {}", f(0), f(4))),
            _ => None,
        }
    }
}

/// The data of a PSIN entry or a PSO resource as XML; None when it is not of the kind decoded here.
pub fn to_xml(d: &[u8], virt: u64, dict: &Dict) -> Result<Option<String>> {
    let Some(doc) = Doc::parse(d, virt)? else { return Ok(None) };
    let Some((root, at, block)) = doc.root else { return Ok(None) };
    let mut out = Out { xml: Some((String::new(), dict)), leaves: Vec::new(), cost: 0, old: false, #[cfg(test)] seen: Vec::new(), arrays: None, links: 0 };
    let t = xml_name(dict, root);
    if let Some((x, _)) = &mut out.xml {
        let kind = if d.starts_with(b"PSIN") { "PSIN" } else { "PSO resource" };
        let rule = "values may be edited, items added to an array or a map (copy an <Item>, set n; mark it new=\"1\" to put it in where it is, not at the end) or taken out (<Item delete=\"1\">); references may not change";
        let _ = writeln!(x, "<?xml version=\"1.0\"?>\n<!-- {kind} data (vicerpf): {rule} -->");
        let _ = writeln!(x, "<{t} type=\"{t}\" block=\"{block}\">");
    }
    doc.walk_struct(root, at, 0, &mut out)?;
    let (mut x, _) = out.xml.unwrap();
    let _ = writeln!(x, "</{t}>");
    Ok(Some(x))
}

/// `d` with the values of `xml` (as `to_xml` wrote it, edited) put in, in place; also the items it adds
/// to arrays and maps (`grown`), which make a PSO resource's virtual block or a PSIN file longer.
pub fn apply(d: &[u8], virt: u64, xml: &str) -> Result<Vec<u8>> {
    let now = apply_as(d, virt, xml);
    // XML of builds up to 0.9.4, which showed type 77 (text labels) as hex
    if now.is_err() && xml.contains("hex=\"1\"") {
        HEX77.set(true);
        let before = apply_as(d, virt, xml);
        HEX77.set(false);
        if before.is_ok() {
            return before;
        }
    }
    now
}

fn apply_as(d: &[u8], virt: u64, xml: &str) -> Result<Vec<u8>> {
    if let Some((d, xml)) = removed(d, virt, xml)? {
        return apply_as(&d, virt, &xml);
    }
    let x = roxmltree::Document::parse(xml).context("reading the XML")?;
    match grown(d, virt, &x)? {
        Some((g, v)) => values(&g, v, &x),
        None => values(d, virt, &x),
    }
}

/// The entry's own XML without names, and its arrays in that XML's order.
fn own_arrays(doc: &Doc) -> Result<(String, Vec<Option<Arr>>)> {
    let none = |_: u32| None;
    let dict = Dict(&none);
    let (t, at, _) = doc.root.context("this PSIN file is not of the kind whose data converts")?;
    let tn = xml_name(&dict, t);
    let mut out = Out { xml: Some((format!("<{tn} type=\"{tn}\">\n"), &dict)), leaves: Vec::new(), cost: 0, old: false, #[cfg(test)] seen: Vec::new(), arrays: Some(Vec::new()), links: 0 };
    doc.walk_struct(t, at, 0, &mut out)?;
    let (mut own, _) = out.xml.unwrap();
    own.push_str(&format!("</{tn}>\n"));
    Ok((own, out.arrays.unwrap()))
}

/// `d` with the items `x` adds to its arrays and maps, each a copy of the array's last item of its shape
/// (their values are put in after, as any value), and its new virtual size; None when it adds none. A
/// reference is a region and an offset in it, so the array moves, with its new items, to the end of a
/// copy of its region. In a PSO resource that copy is put at the end of the virtual block; the region's
/// record and the array's count and reference change, nothing else moves, and the physical block keeps
/// its length. In a PSIN file the block itself grows (`append_psin`). Added items are the last ones,
/// or those marked `<Item new="1">`, which go in where they are (a sorted table's place). Unmarked
/// ones go at the end, and the values then go in by place, so a flat item may still be added anywhere.
fn grown(d: &[u8], virt: u64, x: &roxmltree::Document) -> Result<Option<(Vec<u8>, u64)>> {
    if x.root_element().attribute("block").is_none() {
        return Ok(None);
    }
    let doc = Doc::parse(d, virt)?.context("this PSIN file is not of the kind whose data converts")?;
    let (own, arrays) = own_arrays(&doc)?;
    let own = roxmltree::Document::parse(&own).context("the entry's own XML")?;
    let index: HashMap<roxmltree::NodeId, usize> = own.descendants().filter(|n| n.has_attribute("n")).enumerate().map(|(i, n)| (n.id(), i)).collect();
    ensure!(index.len() == arrays.len(), "{} arrays in the XML, {} walked", index.len(), arrays.len());
    // a fixed array's count is checked with the rest of the shape (`same_shape`)
    let index: HashMap<_, _> = index.into_iter().filter(|&(_, i)| arrays[i].is_some()).collect();
    // (the array's place in that order, each added item's place and the item it copies, the line of the XML)
    type Adds = Vec<(usize, Vec<(usize, usize)>, u32)>;
    fn adds(x: &roxmltree::Document, g: roxmltree::Node, o: roxmltree::Node, index: &HashMap<roxmltree::NodeId, usize>, out: &mut Adds) -> Result<()> {
        let (mut gk, ok): (Vec<_>, Vec<_>) = (g.children().filter(|n| n.is_element()).collect(), o.children().filter(|n| n.is_element()).collect());
        if let Some(&i) = index.get(&o.id()) {
            // text_pos_at reads the text from its start: only for an array that is reported, not for each one
            let line = |n: roxmltree::Node| x.text_pos_at(n.range().start).row;
            ensure!(gk.len() >= ok.len(), "<{}> (line {}) holds {} items, the entry's {}: items cannot be removed (move an entity away instead)", g.tag_name().name(), line(g), gk.len(), ok.len());
            let n = gk.len() - ok.len();
            if n > 0 {
                let marked: Vec<usize> = (0..gk.len()).filter(|&k| matches!(gk[k].attribute("new"), Some("1" | "true"))).collect();
                ensure!(marked.is_empty() || marked.len() == n, "<{}> (line {}) holds {n} items more than the entry, but {} are marked new=\"1\": mark each added item, or none when they are the last", g.tag_name().name(), line(g), marked.len());
                let new = if marked.is_empty() { (ok.len()..gk.len()).collect() } else { marked };
                let mut list = Vec::new();
                for &k in &new {
                    let src = (0..ok.len()).rev().find(|&j| like(gk[k], ok[j])).with_context(|| format!("line {}: no item of the array has the shape of this one (its types and array sizes): copy one whole", line(gk[k])))?;
                    list.push((k, src));
                }
                out.push((i, list, line(g)));
                let mut k = 0;
                gk.retain(|_| (!new.contains(&k), k += 1).0);
            }
        }
        gk.into_iter().zip(ok).try_for_each(|(g, o)| adds(x, g, o, index, out))
    }
    let mut added = Vec::new();
    adds(x, x.root_element(), own.root_element(), &index, &mut added)?;
    if added.is_empty() {
        return Ok(None);
    }
    // the last first: items added to an array come after the arrays before it in the XML's order
    added.sort_by(|a, b| b.0.cmp(&a.0));
    let (mut cur, mut v) = (d.to_vec(), virt as usize);
    for (i, list, line) in added {
        let doc = Doc::parse(&cur, v as u64)?.context("this PSIN file is not of the kind whose data converts")?;
        let arrays = own_arrays(&doc)?.1;
        let a = arrays.get(i).and_then(Option::as_ref).with_context(|| format!("line {line}: a fixed array cannot get items"))?;
        ensure!(a.count > 0, "line {line}: an empty array cannot get items yet (it has no item to copy)");
        (cur, v) = grow(&doc, &cur, v, a, i, &list).with_context(|| format!("line {line}"))?;
    }
    if cur.starts_with(b"PSIN") {
        checksum(&mut cur);
    }
    Ok(Some((cur, v as u64)))
}

/// `d` without the items `xml` marks `<Item delete="1">`, and `xml` without them; None when it marks
/// none. The array's later items move down in its own region and its count goes down, so nothing else
/// moves and the virtual size stays. A value that points at items by their number (a parent index) is
/// not renumbered.
fn removed(d: &[u8], virt: u64, xml: &str) -> Result<Option<(Vec<u8>, String)>> {
    let x = roxmltree::Document::parse(xml).context("reading the XML")?;
    let marked = |n: &roxmltree::Node| matches!(n.attribute("delete"), Some("1" | "true"));
    if !x.descendants().any(|n| marked(&n)) {
        return Ok(None);
    }
    let doc = Doc::parse(d, virt)?.context("this PSIN file is not of the kind whose data converts")?;
    let (own, arrays) = own_arrays(&doc)?;
    let own = roxmltree::Document::parse(&own).context("the entry's own XML")?;
    let index: HashMap<roxmltree::NodeId, usize> = own.descendants().filter(|n| n.has_attribute("n")).enumerate().map(|(i, n)| (n.id(), i)).collect();
    ensure!(index.len() == arrays.len(), "{} arrays in the XML, {} walked", index.len(), arrays.len());
    // (the array's place in that order, the numbers of its items taken out), and the XML's edits: each
    // item's text cut, each array's n set to what it keeps
    let (mut gone, mut cut) = (Vec::new(), Vec::new());
    fn walk(x: &roxmltree::Document, g: roxmltree::Node, o: roxmltree::Node, index: &HashMap<roxmltree::NodeId, usize>, gone: &mut Vec<(usize, Vec<usize>, u32)>, cut: &mut Vec<(std::ops::Range<usize>, String)>) -> Result<()> {
        let (gk, ok): (Vec<_>, Vec<_>) = (g.children().filter(|n| n.is_element()).collect(), o.children().filter(|n| n.is_element()).collect());
        let line = |n: roxmltree::Node| x.text_pos_at(n.range().start).row;
        let mut here = Vec::new();
        for (k, c) in gk.iter().enumerate() {
            if matches!(c.attribute("delete"), Some("1" | "true")) {
                ensure!(index.contains_key(&o.id()), "line {}: only an item of an array can be deleted", line(*c));
                ensure!(k < ok.len(), "line {}: an item added in this XML cannot also be deleted", line(*c));
                here.push(k);
                cut.push((c.range(), String::new()));
            }
        }
        if !here.is_empty() {
            gone.push((index[&o.id()], here.clone(), line(g)));
            let n = g.attribute_node("n").context("an array without n")?.range_value();
            cut.push((n, (gk.len() - here.len()).to_string()));
        }
        gk.into_iter().zip(ok).enumerate().filter(|(k, _)| !here.contains(k)).try_for_each(|(_, (g, o))| walk(x, g, o, index, gone, cut))
    }
    walk(&x, x.root_element(), own.root_element(), &index, &mut gone, &mut cut)?;
    let mut out = d.to_vec();
    for (i, ks, line) in gone {
        let a = arrays.get(i).and_then(Option::as_ref).with_context(|| format!("line {line}: a fixed array cannot lose items"))?;
        let (bi, off) = ((a.refr & 0xF_FFFF) as usize, (a.refr >> 20 & 0xF_FFFF_FFFF) as usize);
        let &(_, at, _) = doc.blocks.get(bi.wrapping_sub(1)).context("an array's region is not in the resource")?;
        let base = at + off;
        let keep: Vec<u8> = (0..a.count).filter(|k| !ks.contains(k)).flat_map(|k| d[base + k * a.stride..base + (k + 1) * a.stride].to_vec()).collect();
        out[base..base + keep.len()].copy_from_slice(&keep);
        // the freed tail is zeroed; the capacity after the count stays as it was
        out[base + keep.len()..base + a.count * a.stride].fill(0);
        let n = keep.len() / a.stride;
        match a.ty {
            82 => out[a.at + 8..a.at + 10].copy_from_slice(&(n as u16).to_le_bytes()),
            113 => out[a.at + 16..a.at + 18].copy_from_slice(&(n as u16).to_le_bytes()),
            _ => out[a.at..a.at + 4].copy_from_slice(&(n as u32).to_le_bytes()),
        }
    }
    if out.starts_with(b"PSIN") {
        checksum(&mut out);
    }
    cut.sort_by_key(|r| std::cmp::Reverse(r.0.start));
    let mut xml = xml.to_string();
    for (r, t) in cut {
        xml.replace_range(r, &t);
    }
    Ok(Some((out, xml)))
}

/// `d` (`virt` bytes of virtual block) with copies of items of `a` (array `i` of `own_arrays`) put in
/// where `adds` says: (its place among the items after, the item copied). What a copy points at is copied
/// too (`Copies`), so a new item shares nothing with the one it copies and its values can change apart.
fn grow(doc: &Doc, d: &[u8], virt: usize, a: &Arr, i: usize, adds: &[(usize, usize)]) -> Result<(Vec<u8>, usize)> {
    let refd = |r: u64| ((r & 0xF_FFFF) as usize, (r >> 20 & 0xF_FFFF_FFFF) as usize);
    let (bi, off) = refd(a.refr);
    let &(_, at, _) = doc.blocks.get(bi.wrapping_sub(1)).context("an array's region is not in the resource")?;
    let base = at + off;
    ensure!(base + a.count * a.stride <= d.len(), "array past the end");
    let mut copies = Copies { doc, regions: std::collections::BTreeMap::new() };
    let mut new = Vec::new();
    for &(_, k) in adds {
        let mut item = d[base + k * a.stride..base + (k + 1) * a.stride].to_vec();
        copies.value(&a.el, &[], base + k * a.stride, &mut item, 0)?;
        new.push(item);
    }
    let (mut cur, mut v) = (d.to_vec(), virt);
    for (bi, b) in copies.regions {
        let doc = Doc::parse(&cur, v as u64)?.context("this PSIN file is not of the kind whose data converts")?;
        let want = doc.blocks.get(bi.wrapping_sub(1)).context("a region not in the resource")?.2.next_multiple_of(doc.unit(bi));
        let (c, nv, start, _) = append(&doc, &cur, v, bi, &b)?;
        ensure!(start == want, "the copies went in at 0x{start:x} of region {bi}, not 0x{want:x}");
        (cur, v) = (c, nv);
    }
    let doc2 = Doc::parse(&cur, v as u64)?.context("this PSIN file is not of the kind whose data converts")?;
    let a2 = own_arrays(&doc2)?.1.into_iter().nth(i).flatten().context("the array, after its items' copies went in")?;
    ensure!(a2.count == a.count && a2.stride == a.stride, "the array changed while its items' copies went in");
    let (bi, off) = refd(a2.refr);
    let &(_, at, _) = doc2.blocks.get(bi.wrapping_sub(1)).context("an array's region is not in the resource")?;
    let old = &cur[at + off..at + off + a2.count * a2.stride];
    let (mut items, mut o, mut n) = (Vec::with_capacity(old.len() + new.len() * a.stride), 0, 0);
    for p in 0..a2.count + new.len() {
        if adds.get(n).is_some_and(|x| x.0 == p) {
            items.extend_from_slice(&new[n]);
            n += 1;
        } else {
            items.extend_from_slice(&old[o * a.stride..(o + 1) * a.stride]);
            o += 1;
        }
    }
    place(&doc2, &cur, v, &a2, &items)
}

/// Copies of what new items point at: structs, arrays and maps, and what they point at in turn. Each
/// region's copies go at its end in one `append`, which puts them at its length rounded up to `Doc::unit`.
struct Copies<'a> {
    doc: &'a Doc<'a>,
    regions: std::collections::BTreeMap<usize, Vec<u8>>,
}

impl Copies<'_> {
    /// `out`, which starts as the bytes of the value `m` at `at`, pointed at copies of what it points at.
    fn value(&mut self, m: &Member, mems: &[Member], at: usize, out: &mut [u8], depth: usize) -> Result<()> {
        ensure!(depth < 64, "PSIN nested too deep");
        let doc = self.doc;
        match m.ty {
            5 if doc.structs.contains_key(&m.extra) => self.fields(m.extra, at, out, depth)?,
            7 => {
                let r = doc.ref_at(at)?;
                // a reference to bytes of no struct in the schema stays shared: they are hex, which only `values` edits, in place
                if let Some((t, p, _)) = doc.reference(r)? {
                    if let Some(size) = doc.structs.get(&t).map(|s| s.0 as usize) {
                        ensure!(p + size <= doc.d.len(), "struct past the end");
                        let mut b = doc.d[p..p + size].to_vec();
                        self.fields(t, p, &mut b, depth)?;
                        out[..8].copy_from_slice(&self.put(r, b)?.to_le_bytes());
                    }
                }
            }
            80 => {
                let e = mems.get(m.refi as usize).filter(|e| e.name == 0x100).copied();
                if let Some((e, stride)) = e.and_then(|e| doc.stride(&e).map(|s| (e, s))) {
                    for k in 0..m.extra as usize {
                        self.value(&e, mems, at + k * stride, &mut out[k * stride..(k + 1) * stride], depth + 1)?;
                    }
                }
            }
            82 | 92 | 113 => {
                // where walk_value reads the count and the reference
                let (count, ro) = match m.ty {
                    82 => (doc.num(at + 8, 2)? as usize, 0),
                    92 => (doc.num(at, 4)? as usize, 8),
                    _ => (doc.num(at + 16, 2)? as usize, 8),
                };
                let r = doc.ref_at(at + ro)?;
                let Some((bt, p, _)) = doc.reference(r)? else { return Ok(()) };
                if count == 0 {
                    return Ok(());
                }
                let e = if m.ty == 113 { Some(Member { name: 0x100, off: 0, ty: 5, refi: 0, extra: bt }) } else { mems.get(m.refi as usize).filter(|e| e.name == 0x100).copied() };
                // shortcut: an array of items of no known size is hex in the XML (convert shows the reference), so the copy shares it; copy it once its items decode
                let Some((e, stride)) = e.and_then(|e| doc.stride(&e).map(|s| (e, s))) else { return Ok(()) };
                ensure!(p + count * stride <= doc.d.len(), "array past the end");
                let mut b = doc.d[p..p + count * stride].to_vec();
                for k in 0..count {
                    self.value(&e, mems, p + k * stride, &mut b[k * stride..(k + 1) * stride], depth + 1)?;
                }
                out[ro..ro + 8].copy_from_slice(&self.put(r, b)?.to_le_bytes());
            }
            // shortcut: a hash map is not copied, the data has none in an item that would be (catalog_sp's tables); copy its groups when one is needed
            117 => ensure!(doc.ref_at(at + 8)? << 8 == 0, "an item that holds a hash map (type 117) cannot be copied yet"),
            _ => {}
        }
        Ok(())
    }

    fn fields(&mut self, t: u32, at: usize, out: &mut [u8], depth: usize) -> Result<()> {
        let doc = self.doc;
        let (_, mems) = doc.structs.get(&t).context("struct not in the schema")?;
        for m in mems.iter().filter(|m| m.name != 0x100) {
            let o = m.off as usize;
            self.value(m, mems, at + o, &mut out[o..], depth + 1)?;
        }
        Ok(())
    }

    /// The reference `r` as it is to `b`, a copy put at the end of its region.
    fn put(&mut self, r: u64, b: Vec<u8>) -> Result<u64> {
        let bi = (r & 0xF_FFFF) as usize;
        let len = self.doc.blocks.get(bi.wrapping_sub(1)).context("a region not in the resource")?.2;
        let u = self.doc.unit(bi);
        let buf = self.regions.entry(bi).or_default();
        buf.resize(buf.len().next_multiple_of(u), 0);
        let off = len.next_multiple_of(u) + buf.len();
        buf.extend_from_slice(&b);
        Ok((r & 0xFF00_0000_0000_0000) | (off as u64) << 20 | bi as u64)
    }
}

/// `d` with `items` as the elements of the array `a`, in a copy of its region (`append`).
fn place(doc: &Doc, d: &[u8], virt: usize, a: &Arr, items: &[u8]) -> Result<(Vec<u8>, usize)> {
    let count = items.len() / a.stride;
    ensure!(a.ty == 92 || count <= 0xFFFF, "an array of this kind holds at most 65,535 items");
    let bi = (a.refr & 0xF_FFFF) as usize;
    let (mut out, nv, moved_to, (from, by)) = append(doc, d, virt, bi, items)?;
    let h = if a.at >= from { a.at + by } else { a.at };
    let r = (a.refr & 0xFF00_0000_0000_0000) | (moved_to as u64) << 20 | bi as u64;
    // the walk reads the count, not the capacity after it: a damaged file may end before it
    ensure!(h + match a.ty { 82 => 12, 113 => 20, _ => 16 } <= out.len(), "an array's header is past the end");
    if a.ty == 82 {
        out[h..h + 8].copy_from_slice(&r.to_le_bytes());
        out[h + 8..h + 10].copy_from_slice(&(count as u16).to_le_bytes());
        out[h + 10..h + 12].copy_from_slice(&(count as u16).to_le_bytes());
    } else if a.ty == 113 {
        // { u8 1, 7 bytes, u64 reference, u16 count, u16 capacity } (0x14407CAF0)
        out[h + 8..h + 16].copy_from_slice(&r.to_le_bytes());
        out[h + 16..h + 18].copy_from_slice(&(count as u16).to_le_bytes());
        out[h + 18..h + 20].copy_from_slice(&(count as u16).to_le_bytes());
    } else {
        out[h..h + 4].copy_from_slice(&(count as u32).to_le_bytes());
        out[h + 4..h + 8].copy_from_slice(&(count as u32).to_le_bytes());
        out[h + 8..h + 16].copy_from_slice(&r.to_le_bytes());
    }
    Ok((out, nv))
}

/// `d` with region `bi` copied to the end of the virtual block and `extra` after it (at a multiple of
/// 16 from the region's start): the bytes, the new virtual size, where `extra` starts in the region,
/// and from where the old bytes moved and by how much. A PSIN file: `append_psin`.
fn append(doc: &Doc, d: &[u8], virt: usize, bi: usize, extra: &[u8]) -> Result<(Vec<u8>, usize, usize, (usize, usize))> {
    if d.starts_with(b"PSIN") {
        return append_psin(doc, d, bi, extra);
    }
    let &(_, at, len) = doc.blocks.get(bi.wrapping_sub(1)).context("a region not in the resource")?;
    let mut region = d[at..at + len].to_vec();
    // whole structures: the game steps through a region one structure at a time (0x144E95360), so a copy
    // put 16 bytes on, as before 0.9.7, was never constructed (V49: an added archetype's vtable stayed null)
    region.resize(len.next_multiple_of(doc.unit(bi)), 0);
    let start = region.len();
    region.extend_from_slice(extra);
    ensure!(region.len() <= u32::MAX as usize, "a region would pass 4 GiB");
    // the page map has a slot for each memory block of the original (docs/FORMAT.md, Resources): a
    // virtual block that would take one more is padded to a whole 64 KiB, which is one
    let blocks = |v: usize| (v & 0x7FFF_0000 != 0) as usize + (v & 0xFFF0 != 0) as usize;
    let mut nv = virt + region.len().next_multiple_of(16);
    if blocks(nv) > blocks(virt) {
        nv = nv.next_multiple_of(0x1_0000);
    }
    ensure!(nv <= 0x7FFF_FFF0, "the virtual block would pass 2 GiB");
    let mut out = Vec::with_capacity(d.len() + nv - virt);
    out.extend_from_slice(&d[..virt]);
    out.extend_from_slice(&region);
    out.resize(nv, 0);
    out.extend_from_slice(&d[virt..]);
    let tab = match u64::from_le_bytes(rd(d, 0x38)?) {
        p @ 0x5000_0000..0x6000_0000 => (p - 0x5000_0000) as usize,
        p => (p - 0x6000_0000) as usize + virt,
    };
    let rec = tab + 16 * (bi - 1);
    let rec = if rec >= virt { rec - virt + nv } else { rec };
    out[rec + 4..rec + 8].copy_from_slice(&(region.len() as u32).to_le_bytes());
    out[rec + 8..rec + 16].copy_from_slice(&(0x5000_0000 + virt as u64).to_le_bytes());
    // the used size: a nonzero one would free what lies past it, the moved region among it (docs/FORMAT.md)
    out[0x4E..0x50].fill(0);
    Ok((out, nv, start, (virt, nv - virt)))
}

/// `append` for a PSIN file: block `bi` grows in place by `extra` (at `Doc::unit` from its start; its
/// size counts no padding after it), and every byte after it (later blocks, then the other sections) moves on by the same amount. A
/// reference is a block number and an offset in its block, so none changes; the block's size in the
/// table and the PSIN section's length do. The checksum is the caller's (`grown`).
fn append_psin(doc: &Doc, d: &[u8], bi: usize, extra: &[u8]) -> Result<(Vec<u8>, usize, usize, (usize, usize))> {
    ensure!(!doc.be, "a PSIN file of the older form (PMAP, PSCH) cannot get items");
    let &(_, at, len) = doc.blocks.get(bi.wrapping_sub(1)).context("a block not in the file")?;
    let sec = u32::from_be_bytes(rd(d, 4)?) as usize;
    ensure!(at + len <= sec && sec <= d.len(), "PSIN: the block is past its section");
    let mut block = d[at..at + len].to_vec();
    block.resize(len.next_multiple_of(doc.unit(bi)), 0);
    let start = block.len();
    block.extend_from_slice(extra);
    let size = block.len();
    block.resize(block.len().next_multiple_of(16), 0);
    ensure!(block.len() <= u32::MAX as usize, "a block would pass 4 GiB");
    // the next block starts at the next multiple of 16 (Doc::parse); the last ends the section
    let from = (at + len).next_multiple_of(16).min(sec);
    let by = at + block.len() - from;
    let mut out = Vec::with_capacity(d.len() + by);
    out.extend_from_slice(&d[..at]);
    out.extend_from_slice(&block);
    out.extend_from_slice(&d[from..]);
    out[8 + 16 * (bi - 1) + 4..8 + 16 * (bi - 1) + 8].copy_from_slice(&(size as u32).to_le_bytes());
    out[4..8].copy_from_slice(&((sec + by) as u32).to_be_bytes());
    Ok((out, 0, start, (from, by)))
}

/// `d` with the values of `x` put in, in place.
fn values(d: &[u8], virt: u64, x: &roxmltree::Document) -> Result<Vec<u8>> {
    let doc = Doc::parse(d, virt)?.context("this PSIN file is not of the kind whose data converts")?;
    let block = x.root_element().attribute("block");
    let psin = d.starts_with(b"PSIN");
    // only the LSCH form had XML of its values before `block` (the older form's was its schema, a `<psin>` element)
    ensure!(block.is_some() || psin && !doc.be, "the XML's root element has no `block` attribute (earlier builds wrote this kind of entry as its schema only, or not at all): convert the entry again");
    if let (Some(b), Some(r)) = (block, doc.root) {
        ensure!(b == r.2.to_string(), "the XML's root element says block {b}, the entry's root is block {}: convert the entry again", r.2);
    }
    // the entry's own XML without names, which the given one must match but for the values
    let none = |_: u32| None;
    let dict = Dict(&none);
    let (t, at) = if block.is_none() { doc.first() } else { doc.root.map(|r| (r.0, r.1)) }.context("this PSIN file is not of the kind whose data converts")?;
    let tn = xml_name(&dict, t);
    let mut out = Out { xml: Some((format!("<{tn} type=\"{tn}\">\n"), &dict)), leaves: Vec::new(), cost: 0, old: block.is_none(), #[cfg(test)] seen: Vec::new(), arrays: None, links: 0 };
    doc.walk_struct(t, at, 0, &mut out)?;
    let (mut own, _) = out.xml.unwrap();
    own.push_str(&format!("</{tn}>\n"));
    let leaves = out.leaves;
    let old = if block.is_none() { " (XML whose root element has no `block` attribute is read as earlier builds wrote it: from the first block, maps as hex)" } else { "" };
    same_shape(x, x.root_element(), roxmltree::Document::parse(&own).context("the entry's own XML")?.root_element()).map_err(|e| anyhow::anyhow!("{e}{old}"))?;
    let texts: Vec<(String, roxmltree::Node)> = x
        .descendants()
        .filter(|n| n.is_element() && !n.children().any(|c| c.is_element()) && !["n", "type", "null"].iter().any(|a| n.has_attribute(*a)))
        .map(|n| (n.text().unwrap_or("").to_string(), n))
        .collect();
    ensure!(texts.len() == leaves.len(), "the XML has {} values, the entry {}: only values can change, not array sizes or references{old}", texts.len(), leaves.len());
    let mut res = d.to_vec();
    for ((text, node), l) in texts.iter().zip(&leaves) {
        // unchanged: the same text as written (names aside, or as builds before wrote it), or the same bytes
        if doc.show(l.at, l.ty, l.len, l.extra, None) == text.trim() || doc.shown_before(l).is_some_and(|s| s == text.trim()) {
            continue;
        }
        let bytes = doc.parse_value(text, l).with_context(|| format!("<{}> (line {})", node.tag_name().name(), x.text_pos_at(node.range().start).row))?;
        if bytes != d[l.at..l.at + l.len] {
            res[l.at..l.at + l.len].copy_from_slice(&bytes);
        }
    }
    // a resource has no CHKS
    if res != d && psin {
        checksum(&mut res);
    }
    Ok(res)
}

/// That `given` (an element of `x`, as a modder edited it) has the names, array sizes, types and
/// elements of `own` (the entry's XML without names): a value is taken by its place, so a tag that is
/// not the member's, or a changed count or type, would be taken silently.
fn same_shape(x: &roxmltree::Document, given: roxmltree::Node, own: roxmltree::Node) -> Result<()> {
    // a tag or type as the entry's XML has it: `_0x` and the hash, or a name whose joaat is that hash
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b) || b.strip_prefix("_0x").and_then(|h| u32::from_str_radix(h, 16).ok()).is_some_and(|h| joaat(a) == h);
    let (g, o) = (given.tag_name().name(), own.tag_name().name());
    let at = || format!("<{g}> (line {})", x.text_pos_at(given.range().start).row);
    const ONLY: &str = "only values can change, not names, array sizes or types, but for items added to an array or a map (convert the entry again to see it as it is)";
    ensure!(same(g, o), "{}: the entry has <{o}> here; {ONLY}", at());
    match (given.attribute("type"), own.attribute("type")) {
        (Some(a), Some(b)) if same(a, b) => {}
        (None, None) => {}
        (a, b) => bail!("{}: type {}, the entry's is {}; {ONLY}", at(), a.unwrap_or("none"), b.unwrap_or("none")),
    }
    for a in ["n", "null"] {
        let (ga, oa) = (given.attribute(a), own.attribute(a));
        // items added to an array (`grown`) with `n` left as it was
        let items = given.children().filter(|n| n.is_element()).count().to_string();
        ensure!(a != "n" || ga == oa || ga.is_none() || oa != Some(items.as_str()), "{}: n=\"{}\", but it holds {items} items: n is the number of items", at(), ga.unwrap_or(""));
        ensure!(ga == oa, "{}: {a}=\"{}\", the entry's is {}; {ONLY}", at(), ga.unwrap_or(""), oa.map_or("none".into(), |v| format!("\"{v}\"")));
    }
    let (gk, ok): (Vec<_>, Vec<_>) = (given.children().filter(|n| n.is_element()).collect(), own.children().filter(|n| n.is_element()).collect());
    ensure!(gk.len() == ok.len(), "{} holds {} elements, the entry {}; {ONLY}", at(), gk.len(), ok.len());
    gk.into_iter().zip(ok).try_for_each(|(g, o)| same_shape(x, g, o))
}

/// Whether `given` has the shape `same_shape` checks of `own`, without its report (it is tried on many items).
fn like(given: roxmltree::Node, own: roxmltree::Node) -> bool {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b) || b.strip_prefix("_0x").and_then(|h| u32::from_str_radix(h, 16).ok()).is_some_and(|h| joaat(a) == h);
    let (gk, ok): (Vec<_>, Vec<_>) = (given.children().filter(|n| n.is_element()).collect(), own.children().filter(|n| n.is_element()).collect());
    same(given.tag_name().name(), own.tag_name().name())
        && match (given.attribute("type"), own.attribute("type")) { (Some(a), Some(b)) => same(a, b), (a, b) => a == b }
        && ["n", "null"].iter().all(|a| given.attribute(*a) == own.attribute(*a))
        && gk.len() == ok.len()
        && gk.into_iter().zip(ok).all(|(g, o)| like(g, o))
}

/// Rewrites the CHKS section: { u32 BE file length, u32 BE checksum, 0x7A707070 }, the checksum being
/// joaat over signed bytes, seeded 0x3FAC7125, of the whole file with those two fields zeroed (the
/// reader 0x14407E700 checks it when asked to, hashing with 0x144DD1900).
fn checksum(d: &mut [u8]) {
    let Some(i) = d.windows(4).rposition(|w| w == b"CHKS") else { return };
    if i + 16 > d.len() {
        return;
    }
    d[i + 8..i + 16].fill(0);
    let mut h: u32 = 0x3FAC_7125;
    for &c in d.iter() {
        h = h.wrapping_add(c as i8 as i32 as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h = h.wrapping_add(h << 15);
    let len = d.len() as u32;
    d[i + 8..i + 12].copy_from_slice(&len.to_be_bytes());
    d[i + 12..i + 16].copy_from_slice(&h.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashSet};

    /// With VICERPF_GAME_DIR: every PSIN file of the package (type 11 entries stored as files), by top
    /// archive: roots that are not the first block; files whose XML leaves blocks unreached (none of
    /// its values or containers in them), before (from the first block, maps as hex) and after, and
    /// those blocks; every file that converts comes back byte for byte and an edited value reads back;
    /// and the values shown as hex, by member type.
    #[test]
    #[ignore = "reads every PSIN file of the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn psin_survey() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let none = |_: u32| None;
        let dict = Dict(&none);
        let cols = ["PSIN files", "with a schema", "binary XML", "root not block 1", "XML before", "files with blocks unreached before", "XML after", "files with blocks unreached after", "back byte for byte", "edited", "blocks unreached before", "after", "older form"];
        let (mut rows, mut hex, mut failed) = (BTreeMap::<String, [usize; 13]>::new(), BTreeMap::<u8, [usize; 2]>::new(), Vec::new());
        for a in ctx.archives(&dir).unwrap() {
            let row = rows.entry(a.label.split('/').next().unwrap().to_string()).or_default();
            for e in a.entries.iter().filter(|e| e.ty == Some(11) && e.virt == 0 && !a.is_archive(e)) {
                let what = format!("{}/{:016x}", a.label, e.name);
                let data = match a.read(&ctx.exe, e) {
                    Ok(d) => d,
                    Err(x) => { failed.push(format!("{what}: {x:#}")); continue }
                };
                if !data.starts_with(b"PSIN") { continue }
                row[0] += 1;
                if crate::psin::PsinContainer::parse(&data).is_ok_and(|c| c.dom.is_some()) { row[2] += 1 }
                let Some(doc) = Doc::parse(&data, 0).unwrap_or_else(|x| panic!("{what}: {x:#}")) else { continue };
                row[1] += 1;
                row[12] += doc.be as usize;
                row[3] += doc.root.is_some_and(|r| r.1 != doc.blocks[0].1) as usize;
                for (i, (old, ok)) in [(true, doc.first().is_some() && !doc.be), (false, doc.root.is_some())].into_iter().enumerate() {
                    if !ok { continue }
                    let out = doc.walk(old).unwrap_or_else(|x| panic!("{what}: {x:#}"));
                    // blocks of some bytes that no value or container of the XML is in
                    let hit: HashSet<usize> = out.seen.iter().map(|&at| doc.blocks.partition_point(|b| b.1 <= at)).collect();
                    let unreached = (1..=doc.blocks.len()).filter(|&i| doc.blocks[i - 1].2 > 0 && !hit.contains(&i)).count();
                    row[4 + 2 * i] += 1;
                    row[5 + 2 * i] += (unreached > 0) as usize;
                    row[10 + i] += unreached;
                    for l in out.leaves.iter().filter(|l| !doc.decoded(l.ty)) {
                        hex.entry(l.ty).or_default()[i] += 1;
                    }
                }
                let Some(x) = to_xml(&data, 0, &dict).unwrap_or_else(|x| panic!("{what}: {x:#}")) else { continue };
                assert!(apply(&data, 0, &x).unwrap() == data, "{what}");
                let mut c = data.clone();
                checksum(&mut c);
                assert!(c == data, "{what}: checksum");
                row[8] += 1;
                // the first 1, changed, reads back
                if let Some(i) = x.find(">1<") {
                    let y = format!("{}>2<{}", &x[..i], &x[i + 3..]);
                    if let Ok(e) = apply(&data, 0, &y) {
                        assert!(e != data && to_xml(&e, 0, &dict).unwrap().unwrap() == y, "{what}");
                        row[9] += 1;
                    }
                }
            }
        }
        rows.retain(|_, r| r[0] > 0);
        println!("| archive | {} |\n|---|{}", cols.join(" | "), "---|".repeat(cols.len()));
        for (a, r) in &rows {
            println!("| {a} | {} |", r.map(|n| n.to_string()).join(" | "));
        }
        println!("\n| member type (0: a reference or container not followed) | values as hex before | after |\n|---|---|---|");
        for (t, [b, a]) in &hex {
            println!("| {t} | {b} | {a} |");
        }
        for f in &failed { println!("FAILED {f}") }
        assert!(failed.is_empty() && rows.values().any(|r| r[8] > 0));
    }

    /// A PSIN file: blocks (type, bytes); structs (name, size, members (name, offset, type, ref, extra));
    /// the root's reference in LRSC; a checksum.
    #[allow(clippy::type_complexity)]
    fn psin(blocks: &[(u32, Vec<u8>)], structs: &[(u32, u32, &[(u32, u32, u8, u16, u32)])], root: u64) -> Vec<u8> {
        let mut p = b"PSIN\0\0\0\0".to_vec();
        for (t, b) in blocks {
            p.extend(t.to_le_bytes());
            p.extend((b.len() as u32).to_le_bytes());
            p.extend([0xAA; 8]);
        }
        for (_, b) in blocks {
            p.resize(p.len().next_multiple_of(16), 0);
            p.extend(b);
        }
        p.resize(p.len().next_multiple_of(16), 0);
        let n = p.len() as u32;
        p[4..8].copy_from_slice(&n.to_be_bytes());
        let mut s = Vec::new();
        for (name, size, mems) in structs {
            s.extend(name.to_le_bytes());
            s.extend([0; 12]);
            s.extend([0xAA; 8]);
            s.extend(size.to_le_bytes());
            s.extend([0, 0]);
            s.extend((mems.len() as u16).to_le_bytes());
        }
        for &(_, _, mems) in structs {
            for &(name, off, ty, refi, extra) in mems {
                s.extend(name.to_le_bytes());
                s.extend(off.to_le_bytes());
                s.extend([ty, 0]);
                s.extend(refi.to_le_bytes());
                s.extend(extra.to_le_bytes());
            }
        }
        let mut r = b"0DRP\x7a\0\0\0\0\0\0\0\0\0\0\0".to_vec();
        r.extend(root.to_le_bytes());
        r.resize(0x50, 0);
        for (tag, body) in [(b"LSCH", s), (b"LRSC", r), (b"CHKS", vec![0, 0, 0, 0, 0, 0, 0, 0, 0x7A, 0x70, 0x70, 0x70])] {
            p.extend(tag);
            p.extend((body.len() as u32 + 8).to_be_bytes());
            p.extend(body);
        }
        checksum(&mut p);
        p
    }

    fn u32s(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    /// The colour table's form: the root in the third block, with four u32 inline and two maps whose
    /// pairs are the first and second blocks (the second map from the second pair on).
    #[test]
    fn the_root_is_where_lrsc_points_and_maps_decode() {
        let pairs: Vec<u8> = (0..3).flat_map(|i| u32s(&[0x1000 + i, 10 * i + 1, 0x0A0B_0C0D, 10 * i + 3, 10 * i + 4])).collect();
        let mut root = u32s(&[7, 8, 9, 10]);
        root.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        root.extend(1u64.to_le_bytes());
        root.extend([3, 0, 3, 0, 0, 0, 0, 0]);
        root.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        root.extend((2u64 | 8 << 20).to_le_bytes());
        root.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        let four: &[_] = &[(0x100, 0, 21, 0, 0), (0x11, 0, 80, 0, 4)];
        let pair: &[_] = &[(0x21, 0, 74, 0, 0), (0x22, 4, 5, 0, 0xA)];
        let names: &[_] = &[(0x31, 0, 74, 0, 0), (0x32, 4, 74, 0, 0)];
        let top: &[_] = &[(0x41, 0, 5, 0, 0xA), (0x100, 0, 74, 0, 0), (0x100, 0, 5, 0, 0xA), (0x42, 0x10, 113, 0, 0x20001), (0x100, 0, 74, 0, 0), (0x100, 0, 74, 0, 0), (0x43, 0x28, 113, 0, 0x50004)];
        let d = psin(&[(0x100, pairs), (0x101, u32s(&[0x51, 0x52, 0x53, 0x54])), (0xC0, root)], &[(0xA, 0x10, four), (0xC0, 0x40, top), (0x100, 0x14, pair), (0x101, 8, names)], 3);
        let none = |_: u32| None;
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        assert!(x.contains("<_0x000000C0 type=\"_0x000000C0\" block=\"3\">"), "{x}");
        assert!(x.contains("<_0x00000042 n=\"3\">") && x.contains("<_0x00000043 n=\"1\">") && x.contains("<Item type=\"_0x00000100\">"), "{x}");
        assert!(x.contains("<_0x00000031>0x00000053</_0x00000031>") && !x.contains("0x00000051"), "{x}");
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        // the second pair's second colour: its four bytes change, and the checksum
        let y = x.replacen("<Item>168496141</Item>", "<Item>99</Item>", 2).replacen("<Item>99</Item>", "<Item>168496141</Item>", 1);
        let e = apply(&d, 0, &y).unwrap();
        let at = 0x40 + 0x14 + 8;
        let chks = d.len() - 8;
        let diff: Vec<usize> = (0..d.len()).filter(|&i| d[i] != e[i]).collect();
        assert!(diff.iter().all(|&i| (at..at + 4).contains(&i) || (chks..chks + 4).contains(&i)) && e[at..at + 4] == 99u32.to_le_bytes(), "{diff:x?}");
        assert_eq!(to_xml(&e, 0, &Dict(&none)).unwrap().unwrap(), y);
        // XML of before the root rule: the first block's first pair, applied where it was
        let old = "<?xml version=\"1.0\"?>\n<_0x00000100 type=\"_0x00000100\">\n  <_0x00000021>0x00001000</_0x00000021>\n  <_0x00000022 type=\"_0x0000000A\">\n    <_0x00000011 n=\"4\">\n      <Item>1</Item>\n      <Item>168496141</Item>\n      <Item>3</Item>\n      <Item>4</Item>\n    </_0x00000011>\n  </_0x00000022>\n</_0x00000100>\n";
        assert_eq!(apply(&d, 0, old).unwrap(), d);
        assert_eq!(apply(&d, 0, &old.replace(">3<", ">5<")).unwrap()[0x40 + 12], 5);
        // a `block` that is not the root's is refused
        let e = apply(&d, 0, &x.replace(" block=\"3\"", " block=\"1\"")).unwrap_err().to_string();
        assert!(e.contains("says block 1, the entry's root is block 3"), "{e}");
    }

    /// A hash map (117) shows each pair's key and the struct its value points at, in the groups' order;
    /// its values apply like any other, and one whose control bytes are not its keys' stays hex.
    #[test]
    fn a_hash_map_shows_its_pairs() {
        // two groups: the first holds key 0x34D90761 ("ped") in slot 1, the second 0x12345680 in slot 0
        let mut table = vec![0x80u8; 2 * 0x110];
        table[1] = 0x61;
        table[16 + 16..16 + 16 + 4].copy_from_slice(&0x34D9_0761u32.to_le_bytes());
        table[16 + 16 + 8..16 + 16 + 16].copy_from_slice(&2u64.to_le_bytes());
        table[0x110] = 0x00;
        table[0x110 + 16..0x110 + 20].copy_from_slice(&0x1234_5680u32.to_le_bytes());
        table[0x110 + 24..0x110 + 32].copy_from_slice(&(2u64 | 8 << 20).to_le_bytes());
        for g in [0, 0x110] {
            for i in 0..16 {
                let s = g + 16 + i * 16;
                if table[g + i] == 0x80 {
                    table[s..s + 16].fill(0);
                }
            }
        }
        let mut root = u32s(&[2, 2]);
        root.extend(1u64.to_le_bytes());
        let top: &[_] = &[(0x51, 0, 117, 0, 0x20001), (0x100, 0, 74, 0, 0), (0x100, 0, 7, 0, 0)];
        let value: &[_] = &[(0x52, 0, 21, 0, 0), (0x53, 4, 21, 0, 0)];
        let d = psin(&[(0x101, table.clone()), (0xA, u32s(&[11, 12, 21, 22])), (0xC2, root)], &[(0xC2, 0x10, top), (0xA, 8, value)], 3);
        let ped = |h: u32| (h == 0x34D9_0761).then(|| "ped".to_string());
        let x = to_xml(&d, 0, &Dict(&ped)).unwrap().unwrap();
        assert!(x.contains("<Item key=\"ped\">\n      <value type=\"_0x0000000A\">\n        <_0x00000052>11</_0x00000052>"), "{x}");
        assert!(x.contains("<Item key=\"0x12345680\">") && x.contains("<_0x00000053>22</_0x00000053>") && !x.contains("hex="), "{x}");
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        let e = apply(&d, 0, &x.replace(">22<", ">23<")).unwrap();
        assert_eq!(to_xml(&e, 0, &Dict(&ped)).unwrap().unwrap(), x.replace(">22<", ">23<"));
        // a control byte that is not its key's
        table[1] = 0x62;
        let d = psin(&[(0x101, table), (0xA, u32s(&[11, 12, 21, 22])), (0xC2, u32s(&[2, 2, 1, 0]))], &[(0xC2, 0x10, top), (0xA, 8, value)], 3);
        assert!(to_xml(&d, 0, &Dict(&ped)).unwrap().unwrap().contains("<_0x00000051 hex=\"1\">"));
    }

    /// A PSIN map gets a pair in the middle, as a sorted map needs: the pairs' block (the first) grows
    /// in place and the root after it moves; the file reads back with both pairs, and its checksum holds.
    #[test]
    fn a_psin_map_gets_a_pair() {
        let mut root = 5u32.to_le_bytes().to_vec();
        root.extend([0; 4]);
        root.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        root.extend(1u64.to_le_bytes());
        root.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x62, 8, 113, 0, 0x30002), (0x100, 0, 74, 0, 0), (0x100, 0, 74, 0, 0)];
        let pair: &[_] = &[(0x31, 0, 74, 0, 0), (0x32, 4, 74, 0, 0)];
        let d = psin(&[(0x101, u32s(&[0x71, 0x72])), (0xC1, root)], &[(0xC1, 0x20, top), (0x101, 8, pair)], 2);
        let none = |_: u32| None;
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        let item = "    <Item type=\"_0x00000101\">\n      <_0x00000031>0x00000071</_0x00000031>\n      <_0x00000032>0x00000072</_0x00000032>\n    </Item>\n";
        assert!(x.contains(item), "{x}");
        let first = item.replace("0x00000071", "0x00000011").replace("0x00000072", "0x00000012");
        let y = x.replace(item, &(first + item)).replace("n=\"1\"", "n=\"2\"").replace(">5<", ">6<");
        let g = apply(&d, 0, &y).unwrap();
        assert_eq!(to_xml(&g, 0, &Dict(&none)).unwrap().unwrap(), y);
        let mut c = g.clone();
        checksum(&mut c);
        assert_eq!(c, g, "the checksum holds");
    }

    /// A PSIN array of references (82) gets an item at its end while an array of numbers (92) gets one
    /// in the middle: the struct the last reference points at is copied, three blocks grow and the root
    /// after them moves; the file reads back as the XML given, and its checksum holds.
    #[test]
    fn a_psin_array_of_references_and_a_second_array_grow() {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 4, 33, 0, 0)];
        let top: &[_] = &[(0x61, 0, 82, 2, 0), (0x62, 0x10, 92, 3, 0), (0x100, 0, 7, 0, 0), (0x100, 0, 21, 0, 0)];
        let mut root = 2u64.to_le_bytes().to_vec(); // block 2, offset 0
        root.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        root.extend(u32s(&[2, 2]));
        root.extend(3u64.to_le_bytes());
        let recs = [7u32.to_le_bytes(), 1.5f32.to_le_bytes()].concat();
        let d = psin(&[(0xA1, recs), (0xB3, 1u64.to_le_bytes().to_vec()), (0xB4, u32s(&[10, 20])), (0xC1, root)], &[(0xA1, 8, rec), (0xC1, 0x20, top)], 4);
        let none = |_: u32| None;
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        assert!(x.contains("<_0x00000061 n=\"1\">") && x.contains("<_0x00000062 n=\"2\">") && x.contains("    <Item>20</Item>\n"), "{x}");
        let i = x[..x.find("<Item type=").unwrap()].rfind('\n').unwrap() + 1;
        let j = i + x[i..].find("</Item>\n").unwrap() + 8;
        let y = format!("{}{}{}", &x[..j], x[i..j].replace(">1.5<", ">-3<"), &x[j..]).replace("n=\"1\"", "n=\"2\"").replace("n=\"2\">\n    <Item>10", "n=\"3\">\n    <Item>10").replace("    <Item>20</Item>\n", "    <Item>15</Item>\n    <Item>20</Item>\n");
        let g = apply(&d, 0, &y).unwrap();
        assert_eq!(to_xml(&g, 0, &Dict(&none)).unwrap().unwrap(), y);
        let mut c = g.clone();
        checksum(&mut c);
        assert_eq!(c, g, "the checksum holds");
    }

    /// An array of references gets, in the middle (new="1"), a copy of an item that holds an array of its
    /// own: the struct and its array are copied, so the copy's values change apart from the item it copies;
    /// the file reads back as the XML given. An added item of no existing item's shape is refused.
    #[test]
    fn an_item_with_arrays_of_its_own_is_copied_in_place() {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 8, 92, 2, 0), (0x100, 0, 21, 0, 0)];
        let top: &[_] = &[(0x61, 0, 82, 1, 0), (0x100, 0, 7, 0, 0)];
        let mut recs = u32s(&[10, 0, 2, 2]);
        recs.extend(3u64.to_le_bytes()); // block 3, offset 0
        recs.extend(u32s(&[30, 0, 1, 1]));
        recs.extend((3u64 | 8 << 20).to_le_bytes());
        recs.extend([0; 0x18]); // a third record, so the block's length is no multiple of 16
        let refs = [1u64.to_le_bytes(), (1u64 | 0x18 << 20).to_le_bytes()].concat();
        let mut root = 2u64.to_le_bytes().to_vec();
        root.extend([2, 0, 2, 0, 0, 0, 0, 0]);
        let d = psin(&[(0xA1, recs), (0xB3, refs), (0xB4, u32s(&[1, 2, 3])), (0xC1, root)], &[(0xA1, 0x18, rec), (0xC1, 0x10, top)], 4);
        let none = |_: u32| None;
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        let i = x[..x.find("<Item type=").unwrap()].rfind('\n').unwrap() + 1;
        let j = i + x[i..].find("\n    </Item>\n").unwrap() + 13;
        assert!(x[i..j].contains(">10<") && x[i..j].contains("<Item>1</Item>") && x[i..j].contains("<Item>2</Item>"), "{x}");
        let copy = x[i..j].replace("<Item type", "<Item new=\"1\" type").replace(">10<", ">20<").replace(">1<", ">5<").replace(">2<", ">6<");
        let y = format!("{}{copy}{}", &x[..j], &x[j..]).replace("<_0x00000061 n=\"2\">", "<_0x00000061 n=\"3\">");
        let g = apply(&d, 0, &y).unwrap();
        assert_eq!(to_xml(&g, 0, &Dict(&none)).unwrap().unwrap(), y.replace("<Item new=\"1\" type", "<Item type"));
        let doc = Doc::parse(&g, 0).unwrap().unwrap();
        assert_eq!(doc.blocks[0].2, 0x60, "the copy goes in after the third record, a whole record on");
        for &(t, _, n) in &doc.blocks {
            assert!(doc.structs.get(&t).is_none_or(|s| n % s.0 as usize == 0), "block {t:x} of {n} bytes is not whole structs");
        }
        let mut c = g.clone();
        checksum(&mut c);
        assert_eq!(c, g, "the checksum holds");
        // a copy whose own array has an item more than any item's
        let odd = copy.replace("<_0x00000052 n=\"2\">", "<_0x00000052 n=\"3\">").replace("<Item>6</Item>", "<Item>6</Item>\n        <Item>7</Item>");
        let z = format!("{}{odd}{}", &x[..j], &x[j..]).replace("<_0x00000061 n=\"2\">", "<_0x00000061 n=\"3\">");
        assert!(format!("{:#}", apply(&d, 0, &z).unwrap_err()).contains("no item of the array has the shape of this one"));
    }

    /// The item catalogs' form: an item's labels are an array of type 77 (a text label's hash) in a block
    /// of their own. A copy of the item gets labels of its own, so its label changes apart from the
    /// item it copies; XML of builds that showed type 77 as hex still applies.
    #[test]
    fn a_copied_item_gets_labels_of_its_own() {
        let item: &[_] = &[(0x51, 0, 77, 0, 0), (0x52, 8, 82, 2, 0), (0x100, 0, 77, 0, 0)];
        let top: &[_] = &[(0x61, 0, 82, 1, 0), (0x100, 0, 5, 0, 0xA1)];
        let mut items = u32s(&[0x7318_6832, 0]);
        items.extend((2u64 | 4 << 20).to_le_bytes()); // block 2, offset 4
        items.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        let mut root = 1u64.to_le_bytes().to_vec();
        root.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        let d = psin(&[(0xA1, items), (0x4D, u32s(&[0x1111_1111, 0xB77A_8708])), (0xC1, root)], &[(0xA1, 0x18, item), (0xC1, 0x10, top)], 3);
        let none = |_: u32| None;
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        assert!(x.contains("<_0x00000051>0x73186832</_0x00000051>") && x.contains("<Item>0xB77A8708</Item>"), "{x}");
        let i = x[..x.find("<Item type=").unwrap()].rfind('\n').unwrap() + 1;
        let j = i + x[i..].find("\n    </Item>\n").unwrap() + 13;
        let copy = x[i..j].replace("0xB77A8708", "0xC00C2F64");
        let y = format!("{}{copy}{}", &x[..j], &x[j..]).replace("<_0x00000061 n=\"1\">", "<_0x00000061 n=\"2\">");
        let g = apply(&d, 0, &y).unwrap();
        assert_eq!(to_xml(&g, 0, &Dict(&none)).unwrap().unwrap(), y);
        let doc = Doc::parse(&g, 0).unwrap().unwrap();
        assert!(doc.blocks[1].2 > 8, "the copy's label is a new one in the labels' block");
        let pool = &g[doc.blocks[1].1..doc.blocks[1].1 + 8];
        assert_eq!(pool, &u32s(&[0x1111_1111, 0xB77A_8708])[..], "the item's label stays");
        // as builds up to 0.9.4 wrote it: hex, a label edited in place
        HEX77.set(true);
        let old = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        HEX77.set(false);
        assert!(old.contains("<_0x00000051 hex=\"1\">3268187300000000</_0x00000051>"), "{old}");
        let e = apply(&d, 0, &old.replace("3268187300000000", "bba1321e00000000")).unwrap();
        assert!(to_xml(&e, 0, &Dict(&none)).unwrap().unwrap().contains("<_0x00000051>0x1E32A1BB</_0x00000051>"));
        assert_eq!(apply(&d, 0, &old).unwrap(), d);
    }

    /// A map of a PSO resource gets a pair in the middle: its pairs' region moves to the end of the
    /// virtual block, the physical block (the root) keeps its length, and the resource reads back as the
    /// XML given.
    #[test]
    fn a_resource_map_gets_a_pair() {
        let mut root = 5u32.to_le_bytes().to_vec();
        root.extend([0; 4]);
        root.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        root.extend(1u64.to_le_bytes());
        root.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x62, 8, 113, 0, 0x30002), (0x100, 0, 74, 0, 0), (0x100, 0, 74, 0, 0)];
        let pair: &[_] = &[(0x31, 0, 74, 0, 0), (0x32, 4, 74, 0, 0)];
        let (d, virt) = resource::tests::resource(&[(0xC1, 0x20, top), (0x101, 8, pair)], (0xE1, &[]), &[(0x101, u32s(&[0x71, 0x72])), (0xC1, root)], 2);
        let none = |_: u32| None;
        let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
        let item = "    <Item type=\"_0x00000101\">\n      <_0x00000031>0x00000071</_0x00000031>\n      <_0x00000032>0x00000072</_0x00000032>\n    </Item>\n";
        assert!(x.contains(item), "{x}");
        let first = item.replace("0x00000071", "0x00000011").replace("0x00000072", "0x00000012");
        let y = x.replace(item, &(first + item)).replace("n=\"1\"", "n=\"2\"").replace(">5<", ">6<");
        let e = apply(&d, virt, &y).unwrap();
        let phys = d.len() - virt as usize;
        let nv = e.len() - phys;
        assert!(nv > virt as usize && nv % 16 == 0, "{nv:x}");
        assert_eq!(to_xml(&e, nv as u64, &Dict(&none)).unwrap().unwrap(), y);
    }

    /// `<Item delete="1">` takes an item out: of a PSIN array of numbers (the first of two) and of a
    /// resource's map (the first of two pairs, after one was added). The file keeps its length, reads back
    /// as the XML without the item, and a PSIN file's checksum holds; an item that is not an array's, or
    /// one added in the same XML, is refused.
    #[test]
    fn an_item_marked_delete_is_taken_out() {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 4, 33, 0, 0)];
        let top: &[_] = &[(0x61, 0, 82, 2, 0), (0x62, 0x10, 92, 3, 0), (0x100, 0, 7, 0, 0), (0x100, 0, 21, 0, 0)];
        let mut root = 2u64.to_le_bytes().to_vec();
        root.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        root.extend(u32s(&[2, 2]));
        root.extend(3u64.to_le_bytes());
        let recs = [7u32.to_le_bytes(), 1.5f32.to_le_bytes()].concat();
        let d = psin(&[(0xA1, recs), (0xB3, 1u64.to_le_bytes().to_vec()), (0xB4, u32s(&[10, 20])), (0xC1, root)], &[(0xA1, 8, rec), (0xC1, 0x20, top)], 4);
        let none = |_: u32| None;
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        let g = apply(&d, 0, &x.replace("    <Item>10</Item>\n", "    <Item delete=\"1\">10</Item>\n")).unwrap();
        assert_eq!(g.len(), d.len());
        assert_eq!(to_xml(&g, 0, &Dict(&none)).unwrap().unwrap(), x.replace("    <Item>10</Item>\n", "").replace("n=\"2\"", "n=\"1\""));
        let mut c = g.clone();
        checksum(&mut c);
        assert_eq!(c, g, "the checksum holds");
        assert!(apply(&d, 0, &x.replacen("<Item type=", "<Item delete=\"1\" type=", 1).replace("    <Item>20</Item>\n", "    <Item>20</Item>\n    <Item delete=\"1\">30</Item>\n")).is_err());

        let mut root = 5u32.to_le_bytes().to_vec();
        root.extend([0; 4]);
        root.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        root.extend(1u64.to_le_bytes());
        root.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x62, 8, 113, 0, 0x30002), (0x100, 0, 74, 0, 0), (0x100, 0, 74, 0, 0)];
        let pair: &[_] = &[(0x31, 0, 74, 0, 0), (0x32, 4, 74, 0, 0)];
        let (d, virt) = resource::tests::resource(&[(0xC1, 0x20, top), (0x101, 8, pair)], (0xE1, &[]), &[(0x101, u32s(&[0x71, 0x72])), (0xC1, root)], 2);
        let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
        let item = "    <Item type=\"_0x00000101\">\n      <_0x00000031>0x00000071</_0x00000031>\n      <_0x00000032>0x00000072</_0x00000032>\n    </Item>\n";
        let first = item.replace("0x00000071", "0x00000011").replace("0x00000072", "0x00000012");
        let y = x.replace(item, &(first.clone() + item)).replace("n=\"1\"", "n=\"2\"");
        let e = apply(&d, virt, &y).unwrap();
        let nv = (e.len() - (d.len() - virt as usize)) as u64;
        let f = apply(&e, nv, &y.replace(&first, &first.replacen("<Item ", "<Item delete=\"1\" ", 1))).unwrap();
        assert_eq!(f.len(), e.len());
        assert_eq!(to_xml(&f, nv, &Dict(&none)).unwrap().unwrap(), x);
    }

    /// An array (82) or a map (113) whose header ends at its count, the file's last bytes, and that gets an
    /// item: its capacity would be past the end, so an error, not a panic.
    #[test]
    fn a_header_past_the_end_is_refused_when_it_grows() {
        let pair: &[_] = &[(0x31, 0, 74, 0, 0), (0x32, 4, 74, 0, 0)];
        let map: &[_] = &[(0x62, 0, 113, 0, 0)];
        let arr: &[_] = &[(0x63, 0, 82, 1, 0), (0x100, 0, 5, 0, 0x101)];
        let map_head = [[1, 0, 0, 0, 0, 0, 0, 0], 1u64.to_le_bytes()].concat().into_iter().chain([1, 0]).collect::<Vec<u8>>();
        let arr_head = 1u64.to_le_bytes().into_iter().chain([1, 0]).collect::<Vec<u8>>();
        for (top, head) in [(map, map_head), (arr, arr_head)] {
            let (d, virt) = resource::tests::resource(&[(0xC1, head.len() as u32, top), (0x101, 8, pair)], (0xE1, &[]), &[(0x101, u32s(&[0x71, 0x72])), (0xC1, head)], 2);
            let none = |_: u32| None;
            let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
            let i = x[..x.find("<Item type=").unwrap()].rfind('\n').unwrap() + 1;
            let j = i + x[i..].find("</Item>\n").unwrap() + 8;
            let y = format!("{}{}", &x[..j], &x[i..]).replace("n=\"1\"", "n=\"2\"");
            let err = format!("{:#}", apply(&d, virt, &y).unwrap_err());
            assert!(err.contains("an array's header is past the end"), "{err}");
        }
    }

    /// A root in the first block with a map: XML of before (the map as hex) still applies, byte for byte.
    #[test]
    fn old_xml_with_a_map_as_hex_applies() {
        let mut root = 5u32.to_le_bytes().to_vec();
        root.extend([0; 4]);
        root.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        root.extend(2u64.to_le_bytes());
        root.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x62, 8, 113, 0, 0x30002), (0x100, 0, 74, 0, 0), (0x100, 0, 74, 0, 0)];
        let names: &[_] = &[(0x31, 0, 74, 0, 0), (0x32, 4, 74, 0, 0)];
        let d = psin(&[(0xC1, root), (0x101, u32s(&[0x71, 0x72]))], &[(0xC1, 0x20, top), (0x101, 8, names)], 1);
        let none = |_: u32| None;
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        assert!(x.contains("<_0x00000032>0x00000072</_0x00000032>"), "{x}");
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        let old = "<?xml version=\"1.0\"?>\n<_0x000000C1 type=\"_0x000000C1\">\n  <_0x00000061>5</_0x00000061>\n  <_0x00000062 hex=\"1\">010000000000000002000000000000000100010000000000</_0x00000062>\n</_0x000000C1>\n";
        assert_eq!(apply(&d, 0, old).unwrap(), d);
        assert_eq!(apply(&d, 0, &old.replace(">5<", ">6<")).unwrap()[0x30], 6);
        // the new XML without `block` is read as the old one: refused, not misplaced, and the message says why
        let e = apply(&d, 0, &x.replace(" block=\"1\"", "")).unwrap_err().to_string();
        assert!(e.contains("<_0x00000062> (line 5): n=\"1\", the entry's is none") && e.contains("no `block` attribute"), "{e}");
    }

    /// What the XML may not change is refused with the member and line, not taken by position: a tag that
    /// is not the member's, an array's count, a structure's type, an element dropped; a number past its
    /// member's range (an enum's too) and a float past a float's. A member's name for its hash is taken.
    #[test]
    fn only_values_change() {
        let mut b = u32s(&[7, 0x10]);
        b.extend([0, 0, 0x80, 0x3F, 2, 0, 0, 0]);
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x62, 4, 98, 0, 0x77), (0x63, 8, 33, 0, 0), (0x64, 12, 80, 4, 2), (0x100, 0, 16, 0, 0)];
        let d = psin(&[(0xC1, b)], &[(0xC1, 16, top)], 1);
        let none = |_: u32| None;
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        assert!(x.contains("<_0x00000064 n=\"2\">") && x.contains("<_0x00000062>16</_0x00000062>"), "{x}");
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        let e = |y: String| format!("{:#}", apply(&d, 0, &y).unwrap_err());
        assert!(e(x.replace("_0x00000061>", "Bogus>")).contains("<Bogus> (line 4): the entry has <_0x00000061> here; only values can change"));
        assert!(e(x.replace("n=\"2\"", "n=\"3\"")).contains("n=\"3\", but it holds 2 items: n is the number of items"));
        assert!(e(x.replace("type=\"_0x000000C1\"", "type=\"_0x11111111\"")).contains("type _0x11111111, the entry's is _0x000000C1"));
        assert!(e(x.replacen("    <Item>2</Item>\n", "", 1)).contains("holds 1 elements, the entry 2"));
        assert!(e(x.replace(">16<", ">99999999999<")).contains("<_0x00000062> (line 5): 99999999999: out of range for a signed 32-bit integer (-2147483648 to 2147483647)"));
        assert!(e(x.replace(">7<", ">4294967296<")).contains("out of range for an unsigned 32-bit integer (0 to 4294967295)"));
        assert!(e(x.replace(">1<", ">1e39<")).contains("1e39: out of range for a 32-bit float"));
        // the name of a member's hash is the member
        let name = "colour";
        let h = joaat(name);
        let named = psin(&[(0xC1, u32s(&[5]))], &[(0xC1, 4, &[(h, 0, 21, 0, 0)])], 1);
        let y = to_xml(&named, 0, &Dict(&none)).unwrap().unwrap().replace(&format!("_0x{h:08X}>5<"), "Colour>6<").replace(&format!("/_0x{h:08X}>"), "/Colour>");
        assert_eq!(apply(&named, 0, &y).unwrap(), psin(&[(0xC1, u32s(&[6]))], &[(0xC1, 4, &[(h, 0, 21, 0, 0)])], 1));
    }

    /// Type 48 is two floats (8 bytes), 50 three (12 bytes): the game swaps them as two and three u32
    /// (0x14407C9F0, 0x14407CA10). XML of the builds before (48 as one f64, 50 as two floats) applies
    /// unedited, and an edited value of that shape is refused with the reason.
    #[test]
    fn vectors_of_two_and_three_floats() {
        let mut b: Vec<u8> = [-2.5f32, 1.5, 1.0, 2.0, 3.0].iter().flat_map(|f| f.to_le_bytes()).collect();
        b.extend(9u32.to_le_bytes());
        let top: &[_] = &[(0x61, 0, 48, 0, 0), (0x62, 8, 50, 0, 0), (0x63, 20, 21, 0, 0)];
        let d = psin(&[(0xC1, b)], &[(0xC1, 24, top)], 1);
        let none = |_: u32| None;
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        assert!(x.contains(">-2.5, 1.5<") && x.contains(">1, 2, 3<") && x.contains(">9<"), "{x}");
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        // the third float of the 50: its four bytes change, and the checksum
        let e = apply(&d, 0, &x.replace(">1, 2, 3<", ">1, 2, 4<")).unwrap();
        let chks = d.len() - 8;
        let diff: Vec<usize> = (0..d.len()).filter(|&i| d[i] != e[i] && !(chks..chks + 4).contains(&i)).collect();
        assert!(diff.iter().all(|&i| (0x30..0x34).contains(&i)) && e[0x30..0x34] == 4f32.to_le_bytes(), "{diff:x?}");
        let old48 = format!("{}", f64::from_le_bytes(d[0x20..0x28].try_into().unwrap()));
        let old = x.replace(">-2.5, 1.5<", &format!(">{old48}<")).replace(">1, 2, 3<", ">1, 2<");
        assert_eq!(apply(&d, 0, &old).unwrap(), d);
        let err = format!("{:#}", apply(&d, 0, &old.replace(">1, 2<", ">1, 5<")).unwrap_err());
        assert!(err.contains("3 numbers expected (builds before this one"), "{err}");
    }

    /// Damaged files give an error, not a panic, an allocation of the size of a count, or an XML of any
    /// size: a member past the file, an enum count of 0xFFFFFFFF in LENM, a million elements of no
    /// size, and arrays whose elements repeat one block (100 x 100 x 100 values from 4 KB).
    #[test]
    fn damaged_files_are_refused() {
        let none = |_: u32| None;
        let err = |d: &[u8]| to_xml(d, 0, &Dict(&none)).unwrap_err().to_string();
        let far: &[_] = &[(0x61, 0x10000, 21, 0, 0)];
        let d = psin(&[(0xC1, vec![0; 8])], &[(0xC1, 8, far)], 1);
        assert!(err(&d).contains("a value past the end"), "{}", err(&d));
        let mut lenm = 0xE1u32.to_le_bytes().to_vec();
        lenm.extend([0; 4]);
        lenm.extend([0xEE; 8]);
        lenm.extend(u32::MAX.to_le_bytes());
        lenm.extend([0; 4]);
        lenm.extend([5; 16]);
        assert_eq!(crate::psin::parse_lenm(&lenm).unwrap()[0].values.len(), 1);
        let nothing: &[(u32, u32, u8, u16, u32)] = &[];
        let top: &[_] = &[(0x61, 0, 92, 1, 0), (0x100, 0, 5, 0, 0xA1)];
        let b = [1_000_000u32.to_le_bytes(), 1_000_000u32.to_le_bytes(), [2, 0, 0, 0], [0; 4]].concat();
        let d = psin(&[(0xB1, b), (0xA1, vec![0; 16])], &[(0xA1, 0, nothing), (0xB1, 16, top)], 1);
        assert!(err(&d).contains("more values than the file holds bytes"), "{}", err(&d));
        let levels = |n: u32| {
            let head = |block: u64| [n.to_le_bytes(), n.to_le_bytes()].concat().into_iter().chain(block.to_le_bytes()).collect::<Vec<u8>>();
            // each level an array of elements of the next level's struct, all in one block
            let level = |name: u32, el: u32| [(name + 0x10, 0, 92, 1, 0), (0x100, 0, 5, 0, el)];
            let (a0, a1, a2, a3) = (level(0xA0, 0xA1), level(0xA1, 0xA2), level(0xA2, 0xA3), [(0x71, 0, 21, 0, 0)]);
            psin(&[(0xA0, head(2)), (0xA1, head(3).repeat(100)), (0xA2, head(4).repeat(100)), (0xA3, vec![7; 400])], &[(0xA0, 16, &a0), (0xA1, 16, &a1), (0xA2, 16, &a2), (0xA3, 4, &a3)], 1)
        };
        let d = levels(100);
        assert!(d.len() < 4100 && err(&d).contains("more values than the file holds bytes"), "{}", err(&d));
        assert_eq!(to_xml(&levels(2), 0, &Dict(&none)).unwrap().unwrap().matches(">117901063<").count(), 8);
    }

    /// A PSIN file of the older form (big-endian): blocks (type, bytes) at 16-byte steps from +0x10 of
    /// PSIN, the root block, structures (name, size, members (name, type, subtype, offset, reference)),
    /// enums (name, values (name, value)); a checksum.
    #[allow(clippy::type_complexity)]
    fn older(blocks: &[(u32, Vec<u8>)], root: u32, structs: &[(u32, u32, &[(u32, u8, u8, u16, u32)])], enums: &[(u32, &[(u32, i64)])]) -> Vec<u8> {
        let mut p = b"PSIN\0\0\0\0".to_vec();
        let mut map = Vec::new();
        for (t, b) in blocks {
            p.resize(p.len().next_multiple_of(16), 0x70);
            map.extend([t.to_be_bytes(), (p.len() as u32).to_be_bytes(), [0; 4], (b.len() as u32).to_be_bytes()].concat());
            p.extend(b);
        }
        let n = p.len() as u32;
        p[4..8].copy_from_slice(&n.to_be_bytes());
        let mut m = [root.to_be_bytes(), [0; 4]].concat();
        m.extend((blocks.len() as u16).to_be_bytes());
        m.extend([0x70; 6]);
        m.extend(map);
        let mut elems = Vec::new();
        for &(name, size, mems) in structs {
            let mut e = [0u8, 0].to_vec();
            e.extend((mems.len() as u16).to_be_bytes());
            e.extend(size.to_be_bytes());
            e.extend([0; 4]);
            for &(n, t, sub, off, r) in mems {
                e.extend(n.to_be_bytes());
                e.extend([t, sub]);
                e.extend(off.to_be_bytes());
                e.extend(r.to_be_bytes());
            }
            elems.push((name, e));
        }
        for &(name, vals) in enums {
            let mut e = [1u8, 0].to_vec();
            e.extend((vals.len() as u16).to_be_bytes());
            for &(n, v) in vals {
                e.extend(n.to_be_bytes());
                e.extend([0; 4]);
                e.extend(v.to_be_bytes());
            }
            elems.push((name, e));
        }
        let mut s = (elems.len() as u32).to_be_bytes().to_vec();
        let mut at = 12 + 8 * elems.len();
        for (name, e) in &elems {
            s.extend(name.to_be_bytes());
            s.extend((at as u32).to_be_bytes());
            at += e.len();
        }
        elems.iter().for_each(|(_, e)| s.extend(e));
        for (tag, body) in [(b"PMAP", m), (b"PSCH", s), (b"CHKS", vec![0, 0, 0, 0, 0, 0, 0, 0, 0x7A, 0x70, 0x70, 0x70])] {
            p.extend(tag);
            p.extend((body.len() as u32 + 8).to_be_bytes());
            p.extend(body);
        }
        checksum(&mut p);
        p
    }

    /// The older form: its numbers read big-endian, a hash array that starts 4 bytes into its block (the
    /// offset in bits 20 and up of the reference), a vector of type 8 (no type in 0x1402948A0) as hex;
    /// the same bytes back, an edit written big-endian, and the schema-only XML of earlier builds refused.
    #[test]
    fn the_older_form_reads_big_endian() {
        let two = joaat("two");
        let hashes = [0xAAAA_0001u32, 0xBBBB_0002, 0xCCCC_0003].iter().flat_map(|h| h.to_be_bytes()).collect();
        let mut root = [7u32.to_be_bytes(), 1.5f32.to_be_bytes(), 2i32.to_be_bytes(), 3f32.to_be_bytes(), 4f32.to_be_bytes(), [0; 4]].concat();
        root.extend([(1u32 | 4 << 20).to_be_bytes(), [0; 4], [0, 2, 0, 2], [0; 4]].concat());
        let top: &[_] = &[(0x61, 6, 0, 0, 0), (0x62, 7, 0, 4, 0), (0x63, 14, 1, 8, 0xE1), (0x64, 8, 0, 0xC, 0), (0x65, 13, 0, 0x18, 5), (0x100, 11, 7, 0, 0)];
        // a block type below 0x100 is a member type (0x145B926C0), so the structure's name is above it
        let d = older(&[(6, hashes), (0xC1C1, root)], 2, &[(0xC1C1, 0x28, top)], &[(0xE1, &[(0x71, 1), (two, 2)])]);
        let names = |h: u32| (h == two).then(|| "two".to_string());
        let x = to_xml(&d, 0, &Dict(&names)).unwrap().unwrap();
        for want in ["<_0x0000C1C1 type=\"_0x0000C1C1\" block=\"2\">", ">7<", ">1.5<", ">two<", "hex=\"1\">404000004080000000000000<", "<_0x00000065 n=\"2\">", ">0xBBBB0002<", ">0xCCCC0003<"] {
            assert!(x.contains(want), "{want} in {x}");
        }
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        let e = apply(&d, 0, &x.replace(">1.5<", ">2<").replace(">0xCCCC0003<", ">0x12345678<")).unwrap();
        let chks = d.len() - 8;
        let diff: Vec<usize> = (0..d.len()).filter(|&i| d[i] != e[i] && !(chks..chks + 4).contains(&i)).collect();
        let (f, h) = (0x20 + 4, 0x10 + 8);
        assert!(diff.iter().all(|&i| (f..f + 4).contains(&i) || (h..h + 4).contains(&i)), "{diff:x?}");
        assert!(e[f..f + 4] == 2f32.to_be_bytes() && e[h..h + 4] == 0x1234_5678u32.to_be_bytes());
        let err = apply(&d, 0, "<?xml version=\"1.0\"?>\n<psin>\n</psin>\n").unwrap_err().to_string();
        assert!(err.contains("no `block` attribute"), "{err}");
    }

    #[test]
    fn halves_round_trip() {
        for h in [0u16, 0x3C00, 0x4F80, 0x2E66, 0x34CC, 0x8001, 0x03FF, 0x7BFF, 0xFBFF] {
            assert_eq!(f32_to_f16(f16_to_f32(h)), h, "{h:04x}");
        }
        assert_eq!(f16_to_f32(0x4F80), 30.0);
        assert_eq!(f32_to_f16(0.1), 0x2E66);
    }
}
