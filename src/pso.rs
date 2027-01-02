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
//! | 66 | text: a u64 reference to characters that a zero byte ends (`Doc::pointed`) |
//! | 68 | text, 16 bytes: up to 14 bytes in place, longer in the block of characters (`Doc::string`) |
//! | 74, 75 | 32-bit name hash (joaat) |
//! | 77 | 32-bit hash of a name in a namespace, the low 6 bits of sub (29: a text label in the item catalogs) |
//! | 96, 97, 98 | enum of 1, 2, 4 bytes; extra = the enum's hash (LENM) |
//! | 5 | struct inside this one; extra = its hash |
//! | 7 | reference to a struct (the block's type) |
//! | 80 | fixed array: extra elements |
//! | 82 | array { u64 ref, u16 count, u16 capacity } |
//! | 92 | array { u32 count, u32 capacity, u64 ref } |
//! | 113 | map { u8 1, 7 bytes, u64 ref, u16 count, u16 capacity }: count structs of the type of the block ref points into |
//! | 117 | hash map { u32 groups, u32 count, u64 ref } (`Doc::hash_map`); each pair an `<Item key="...">` with its `<value>`, an empty one `n="0"` |
//!
//! Other types (8, 12, 79, 83, 99, 101, ...) are shown as hex. The XML holds
//! one element per value, in order; converting back walks the same order and writes only the values
//! whose text changed, in place, so an unedited file gives the same bytes. References can not change;
//! items may be added to an array or a map, anywhere in it (`grown`). XML whose root element has no `block` attribute was written before the
//! root and the maps were read (earlier builds): it starts at the first block and shows maps as hex,
//! and is applied that way. A `block` that is not the root's block is refused.

pub(crate) mod build;
pub(crate) mod resource;

use crate::psin::Dict;
use anyhow::{bail, ensure, Context, Result};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::rc::Rc;
use vicerpf_core::hash::joaat;

/// A text of 15 characters was to be put in place, where the game's files keep at most 14.
#[derive(Debug)]
pub(crate) struct FifteenInPlace(String);

impl std::fmt::Display for FifteenInPlace {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FifteenInPlace {}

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
    /// `xml` has the elements and their attributes alone, for a reader of the entry's shape: no value's text is made
    bare: bool,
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
    /// with `arrays`: every hash map (117) shown as its pairs, in the XML's order
    maps: Vec<Pairs>,
    /// the key of every pair of a hash map, in the XML's order: shown, but not a value that can change
    keys: Vec<Leaf>,
    /// non-empty arrays and maps, and non-null references, walked
    links: usize,
    /// the bytes of the texts of type 66 shown, each counted for every value that has it
    texts: usize,
    /// for each reference of type 66: how many bytes its text takes to read, and `usize::MAX` for one shown as hex.
    /// So each text is read once to find out, however many values point at it
    reads: HashMap<u64, usize>,
    /// without `xml`: the few values that `items` is after
    seek: Option<Seek<'a>>,
}

/// What `items` finds on its walk: the elements it is after (each one's name hash and its name in the XML), and for each
/// struct of a list the text of the first of each.
struct Seek<'a> {
    dict: &'a Dict<'a>,
    tags: Vec<(u32, &'a str)>,
    found: Vec<[Option<String>; 2]>,
}

impl Out<'_> {
    /// A line of the XML, when there is one.
    fn line(&mut self, depth: usize, text: std::fmt::Arguments) {
        let Some((x, _)) = &mut self.xml else { return };
        if self.bare {
            let _ = x.write_fmt(text);
            return;
        }
        (0..depth).for_each(|_| x.push_str("  "));
        let _ = x.write_fmt(text);
        x.push('\n');
    }
}

impl Seek<'_> {
    /// The place for the text of `tag`: None when it is not looked for, stands before the first item, or has one already.
    fn place(&mut self, tag: &str) -> Option<&mut Option<String>> {
        let i = self.tags.iter().take(2).position(|t| !tag.is_empty() && t.1 == tag)?;
        Some(&mut self.found.last_mut()?[i]).filter(|p| p.is_none())
    }
}

/// For each element of `d`'s XML that has `n` (an array or a map), in the XML's order: how its keys are read, for a map
/// with items. `n` is how many the XML has: earlier builds showed some as hex. None at all when no build shows that many.
pub fn maps(d: &[u8], virt: u64, n: usize) -> Vec<Option<Rc<MapKey>>> {
    let read = || -> Result<Vec<Option<Rc<MapKey>>>> {
        let doc = Doc::parse(d, virt)?.context("not of the kind whose data converts")?;
        let mut keys: HashMap<u32, Option<Rc<MapKey>>> = HashMap::new();
        Ok(own_lists(&doc)?.0.iter().map(|a| {
            let a = a.as_ref().filter(|a| a.ty == 113 && a.count > 0)?;
            keys.entry(a.el.extra).or_insert_with(|| doc.map_key(a.el.extra).map(|k| Rc::new(k.0))).clone()
        }).collect())
    };
    (0..=3).find_map(|before| {
        BEFORE.set(before);
        let got = read();
        BEFORE.set(0);
        got.ok().filter(|m| m.len() == n)
    }).unwrap_or_default()
}

/// How the keys of a sorted map (113) are read and ordered: their type, whether the file is of the older form, and an
/// enum's values.
#[derive(Debug)]
pub struct MapKey {
    ty: u8,
    be: bool,
    values: Vec<(i64, u32)>,
}

impl MapKey {
    /// The key `text` stands for, read as `Doc::parse_value` does. None for what is no key, and for the types no map of
    /// the game (1.0.2.1) has as its key: a float, a bool, a text.
    pub fn read(&self, text: &str) -> Option<i128> {
        let t = text.trim();
        match self.ty {
            16..=23 => t.parse().ok(),
            74 | 75 | 77 => match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                Some(h) => ((1..=8).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit())).then(|| i128::from_str_radix(h, 16).ok())?,
                None => Some(joaat(t) as i128),
            },
            // a 64-bit hash, shown as its bytes
            79 if t.len() == 16 && t.bytes().all(|b| b.is_ascii_hexdigit()) => {
                let v = u64::from_str_radix(t, 16).ok()?;
                Some(if self.be { v } else { v.swap_bytes() } as i128)
            }
            96..=98 => t.parse().ok().or_else(|| {
                let h = joaat(t);
                self.values.iter().find(|x| x.1 == h).map(|x| x.0 as i128)
            }),
            _ => None,
        }
    }

    /// Where `k` goes among `keys`: before the first larger one. None when they are in no order. An enum's keys are
    /// shown signed, but some maps have them as unsigned numbers in order (the enums whose values are hashes). When the
    /// keys fit both ways, one far below zero is taken for a hash.
    pub fn place(&self, keys: &[i128], k: i128) -> Option<usize> {
        let by = |up: i128| {
            let of = |x: i128| if x < 0 { x + up } else { x };
            keys.windows(2).all(|w| of(w[0]) <= of(w[1])).then(|| keys.iter().position(|&x| of(x) > of(k)).unwrap_or(keys.len()))
        };
        let signed = by(0);
        if !matches!(self.ty, 96..=98) {
            return signed;
        }
        let unsigned = by(1 << (8 << (self.ty - 96)));
        let hash = keys.iter().chain([&k]).any(|&x| x < -0x1_0000);
        if hash { unsigned.or(signed) } else { signed.or(unsigned) }
    }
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

/// A hash map (117): where it is, its key and its value (and, for `paired`, the members of its struct, which its value's
/// own numbers count in), a key's bytes, a pair's bytes, where in a pair its value is, and where each pair is.
struct Pairs {
    at: usize,
    key: Member,
    value: Member,
    mems: Vec<Member>,
    klen: usize,
    pair: usize,
    voff: usize,
    slots: Vec<usize>,
}

/// The bytes of a hash map's key, for the types the data has as keys (79 is a 64-bit hash).
fn key_len(ty: u8) -> Option<usize> {
    Some(match ty {
        17 | 96 => 1,
        19 => 2,
        20 | 21 | 74 | 75 | 77 | 98 => 4,
        22 | 23 | 79 => 8,
        _ => return None,
    })
}

/// What a hash map places a key by: a hash as it is, a number (its bytes, zeros after) mixed as MurmurHash3's last step
/// does, in 32 bits or 64. Its low 7 bits are the control byte, the rest modulo the groups the group it goes in.
fn key_hash(ty: u8, k: u64) -> u64 {
    match ty {
        17 | 19 | 20 | 21 | 96 | 98 => {
            let mut h = k as u32;
            h = (h ^ h >> 16).wrapping_mul(0x85EB_CA6B);
            h = (h ^ h >> 13).wrapping_mul(0xC2B2_AE35);
            (h ^ h >> 16) as u64
        }
        22 | 23 => {
            let mut h = (k ^ k >> 33).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
            h = (h ^ h >> 33).wrapping_mul(0xC4CE_B9FE_1A85_EC53);
            h ^ h >> 33
        }
        _ => k,
    }
}

thread_local! {
    /// What is shown as earlier builds showed it, while XML they wrote is applied (`apply`): 0 nothing; 1 text (types 66 and 68),
    /// and a list of it, as hex; 2 as builds up to 0.9.9, hash maps of a hash to a reference only, and an empty one as hex too;
    /// 3 as builds up to 0.9.4, type 77 as hex too.
    static BEFORE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

fn size(ty: u8) -> Option<usize> {
    Some(match ty {
        1 | 16 | 17 | 96 => 1,
        18 | 19 | 32 | 97 => 2,
        20 | 21 | 33 | 74 | 75 | 98 => 4,
        77 if BEFORE.get() < 3 => 4,
        66 if BEFORE.get() < 1 => 8,
        68 if BEFORE.get() < 1 => 16,
        22 | 23 | 48 | 7 => 8,
        50 => 12,
        49 | 51 | 52 | 82 | 92 => 16,
        53 => 48,
        54 => 64,
        _ => return None,
    })
}

/// A character that XML can not hold, or would not give back as it was.
fn unshowable(c: char) -> bool {
    c < ' ' || matches!(c, '\u{FFFE}' | '\u{FFFF}')
}

/// Whether a value of type 68 points at its characters.
fn is_long(b: &[u8]) -> bool {
    b[15] & 0x80 == 0 && b[..7].iter().any(|&x| x != 0)
}

/// The bytes that hex digits, two for each, stand for.
fn unhex(t: &str) -> Option<Vec<u8>> {
    let t = Some(t).filter(|t| t.len() % 2 == 0 && t.bytes().all(|b| b.is_ascii_hexdigit()))?;
    (0..t.len() / 2).map(|i| u8::from_str_radix(&t[2 * i..2 * i + 2], 16).ok()).collect()
}

/// The 16 bytes that 32 hex digits stand for.
fn hex16(t: &str) -> Option<Vec<u8>> {
    unhex(t).filter(|b| b.len() == 16)
}

pub(crate) fn f16_to_f32(h: u16) -> f32 {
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

    /// The key of a map whose pairs are structs of type `t`: how it is read, and its member.
    fn map_key(&self, t: u32) -> Option<(MapKey, Member)> {
        let m = *self.structs.get(&t)?.1.iter().find(|m| m.name != 0x100)?;
        let values = if matches!(m.ty, 96..=98) { self.enums.get(&m.extra).cloned().unwrap_or_default() } else { Vec::new() };
        Some((MapKey { ty: m.ty, be: self.be, values }, m))
    }

    /// The values from the root, or (`old`) as XML without `block` has them (`apply` walks them with its XML).
    #[cfg(test)]
    fn walk(&self, old: bool) -> Result<Out<'static>> {
        let (t, at) = if old { self.first() } else { self.root.map(|r| (r.0, r.1)) }.context("this PSIN file is not of the kind whose data converts")?;
        let mut out = Out { xml: None, bare: false, leaves: Vec::new(), cost: 0, old, #[cfg(test)] seen: Vec::new(), arrays: None, maps: Vec::new(), keys: Vec::new(), links: 0, texts: 0, reads: HashMap::new(), seek: None };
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

    /// A hash map (type 117): { u32 groups, u32 count, u64 ref }, the reference to `groups` (a power of two) groups, each
    /// 16 control bytes (the low 7 bits of a slot's key as `key_hash` has it, 0x80 for an empty slot) then 16 pairs, whose
    /// form is in the schema (`pair_form`). `extra` holds the key's and the value's member numbers (low and high 16 bits).
    /// Its pairs are in the groups' order. None for an empty map (shown as `n="0"`), and for one of the older form and one
    /// where a key is not where the game looks for it, which stay hex: a key is in its group, or in a later one when all from its own on are full.
    fn hash_map(&self, m: &Member, mems: &[Member], at: usize) -> Result<Option<Pairs>> {
        let before = BEFORE.get() > 1;
        let el = |i: u32| mems.get(i as usize).filter(|e| e.name == 0x100).copied();
        let (Some(key), Some(value)) = (el(m.extra & 0xFFFF), el(m.extra >> 16)) else { return Ok(None) };
        let Some(klen) = key_len(key.ty) else { return Ok(None) };
        if if before { !matches!(key.ty, 74 | 75) || value.ty != 7 } else { self.be } {
            return Ok(None);
        }
        let (groups, count) = (self.num(at, 4)? as usize, self.num(at + 4, 4)? as usize);
        let Some((t, p, end)) = self.reference(self.ref_at(at + 8)?)? else { return Ok(None) };
        let form = if before { Some((16, 8)) } else { self.pair_form(t, klen, &key, &value) };
        let Some((pair, voff)) = form.filter(|_| count > 0 && (before || groups.is_power_of_two())) else { return Ok(None) };
        let step = 16 + 16 * pair;
        if groups.checked_mul(step).is_none_or(|n| n > end - p) {
            return Ok(None);
        }
        let full = |g: usize| (0..16).all(|i| self.d[p + g * step + i] != 0x80);
        // how many groups right before this one are full, the last ones before the first
        let mut run = (0..groups).rev().take_while(|&g| full(g)).count();
        let mut slots = Vec::new();
        for g in 0..groups {
            let c = p + g * step;
            for i in (0..16).filter(|&i| self.d[c + i] != 0x80) {
                let s = c + 16 + i * pair;
                let h = key_hash(key.ty, self.num(s, klen)?);
                let past = g.wrapping_sub((h >> 7) as usize) & (groups - 1);
                // a control byte that is not its key's, or a key the game would not find: not this form
                if self.d[c + i] as u64 != h & 0x7F || !before && past > run {
                    return Ok(None);
                }
                slots.push(s);
            }
            run = if full(g) { run + 1 } else { 0 };
        }
        Ok((slots.len() == count).then_some(Pairs { at, key, value, mems: Vec::new(), klen, pair, voff, slots }))
    }

    /// The bytes of a pair, and where in it the value is, in a hash map whose groups are the struct `t`: its 16 control
    /// bytes, then a fixed array of 16 pairs, each a struct of the key and the value.
    fn pair_form(&self, t: u32, klen: usize, key: &Member, value: &Member) -> Option<(usize, usize)> {
        let Some((size, mems)) = self.structs.get(&t) else { return (matches!(key.ty, 74 | 75) && value.ty == 7).then_some((16, 8)) };
        let find = |ms: &[Member], n: u32| ms.iter().find(|m| m.name == n).copied();
        let pairs = find(mems, 0x93C4_95AF).filter(|m| m.ty == 80 && m.off == 16 && m.extra == 16)?;
        let el = mems.get(pairs.refi as usize).filter(|e| e.name == 0x100 && e.ty == 5)?;
        let (pair, ms) = self.structs.get(&el.extra)?;
        let (k, v) = (find(ms, 0x6098_A50E)?, find(ms, 0x063F_A3F2)?);
        let (pair, voff) = (*pair as usize, v.off as usize);
        let long = match value.ty {
            117 => 16,
            113 => 24,
            _ => self.stride(value).unwrap_or(1),
        };
        (k.off == 0 && voff >= klen && voff + long <= pair && *size as usize == 16 + 16 * pair).then_some((pair, voff))
    }

    /// A hash map's key as text: a 64-bit hash as 0x and 16 digits, any other as a value of its type.
    fn show_key(&self, k: &Leaf, dict: Option<&Dict>) -> String {
        if k.ty != 79 {
            return self.show(k.at, k.ty, k.len, k.extra, dict);
        }
        format!("0x{:016X}", self.num(k.at, 8).unwrap_or(0))
    }

    /// Text back to the bytes of a key like `k`.
    fn parse_key(&self, text: &str, k: &Leaf) -> Result<Vec<u8>> {
        if k.ty != 79 {
            return self.parse_value(text, k);
        }
        let h = text.trim().strip_prefix("0x").filter(|h| h.len() == 16).and_then(|h| u64::from_str_radix(h, 16).ok());
        Ok(h.with_context(|| format!("{text:?}: 0x and 16 hex digits expected"))?.to_le_bytes().to_vec())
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
        if m.ty == 5 { self.structs.get(&m.extra).map(|s| s.0 as usize) } else { self.sized(m.ty) }
    }

    /// `size`, but for text of the older form, whose layout is not known: it stays hex, and so does a list of it.
    fn sized(&self, ty: u8) -> Option<usize> {
        size(ty).filter(|_| !matches!(ty, 66 | 68) || !self.be)
    }

    /// The text of a value of type 68, its 16 bytes given. In place when the last byte has its top bit set: its low 7 bits
    /// are the length, and zeros fill what is left. Else { u64 reference into the characters' block, u16 length, u16
    /// capacity (the closing zero too), u32 1 }. All zeros are an empty text. None for bytes that no text in XML would give
    /// back, which stay hex; a length or a reference that is outside is an error.
    fn string(&self, b: &[u8]) -> Result<Option<String>> {
        if b.iter().all(|&x| x == 0) {
            return Ok(Some(String::new()));
        }
        let chars = if b[15] & 0x80 != 0 {
            let n = (b[15] & 0x7F) as usize;
            ensure!(n <= 15, "a text of {n} bytes in the place of 15");
            if b[n..15].iter().any(|&x| x != 0) {
                return Ok(None);
            }
            &b[..n]
        } else {
            let n = u16::from_le_bytes([b[8], b[9]]) as usize;
            match self.reference(u64::from_le_bytes(b[..8].try_into().unwrap())).context("a text")? {
                None if n == 0 => return Ok(None),
                None => bail!("a text of {n} bytes with no reference to them"),
                Some((_, p, end)) => {
                    ensure!(n <= end - p, "a text of {n} bytes past the end of its block");
                    &self.d[p..p + n]
                }
            }
        };
        Ok(std::str::from_utf8(chars).ok().filter(|t| !t.chars().any(unshowable)).map(str::to_string))
    }

    /// The text of a value of type 66, its 8 bytes given: a reference to characters that a zero byte ends, in a block of
    /// type 0x10. Also how many bytes were read to find that zero. None for null and for a reference to anything but
    /// the start of a text that XML would give back: these stay hex, as they were before this was read.
    fn pointed(&self, b: &[u8]) -> (Option<String>, usize) {
        let r = u64::from_le_bytes(b[..8].try_into().unwrap());
        let Some((0x10, p, end)) = self.reference(r).ok().flatten() else { return (None, 0) };
        // the first in the block, or right after another's zero
        if r >> 20 & 0xF_FFFF_FFFF != 0 && self.d[p - 1] != 0 {
            return (None, 0);
        }
        let chars = &self.d[p..end];
        let Some(n) = chars.iter().position(|&x| x == 0) else { return (None, chars.len()) };
        (std::str::from_utf8(&chars[..n]).ok().filter(|t| !t.chars().any(unshowable)).map(str::to_string), n + 1)
    }

    /// That a value of type 66 may become `b` (its first 8 bytes): null, or a reference into a block of characters. The
    /// place there may be no start of a text.
    fn may_point(&self, b: &[u8]) -> Result<()> {
        let r = u64::from_le_bytes(b[..8].try_into().unwrap());
        ensure!(matches!(self.reference(r), Ok(None | Some((0x10, ..)))), "{}: 16 hex digits mean a reference here, and this one is not to a block of characters of the file", b[..8].iter().map(|x| format!("{x:02x}")).collect::<String>());
        Ok(())
    }

    fn walk_struct(&self, name: u32, at: usize, depth: usize, out: &mut Out) -> Result<()> {
        ensure!(depth < 64, "PSIN nested too deep");
        let (sz, mems) = self.structs.get(&name).context("struct not in the schema")?;
        ensure!(at + *sz as usize <= self.d.len(), "struct past the end");
        let real: Vec<u32> = mems.iter().filter(|m| m.name != 0x100).map(|m| m.off).collect();
        for m in mems.iter().filter(|m| m.name != 0x100) {
            // a value's room: up to the next member, or the struct's end
            let room = real.iter().copied().filter(|&o| o > m.off).min().unwrap_or(*sz).saturating_sub(m.off);
            let tag = match (&out.xml, &out.seek) {
                (Some((_, dict)), _) => xml_name(dict, m.name),
                (None, Some(s)) => s.tags.iter().find(|t| t.0 == m.name).map_or_else(String::new, |t| t.1.to_string()),
                (None, None) => String::new(),
            };
            self.walk_value(m, mems, at + m.off as usize, room as usize, &tag, depth, out)?;
        }
        Ok(())
    }

    fn open(&self, out: &mut Out, depth: usize, tag: &str, attrs: &str) {
        out.line(depth, format_args!("<{tag}{attrs}>"));
        if let Some(s) = &mut out.seek {
            if tag == "Item" && attrs.starts_with(" type=") {
                s.found.push([None, None]);
            } else if attrs.is_empty() {
                // a hash map: no text of its own
                s.place(tag).map(|p| p.insert(String::new()));
            }
        }
    }
    fn close(&self, out: &mut Out, depth: usize, tag: &str) {
        out.line(depth, format_args!("</{tag}>"));
    }
    fn empty(&self, out: &mut Out, depth: usize, tag: &str, attrs: &str) {
        out.line(depth, format_args!("<{tag}{attrs} />"));
    }

    /// A file's values each have bytes of their own, so 8 walks and value bytes per byte of the file means repeats;
    /// every PSIN file and PSO resource of the package stays under it (the surveys).
    fn fits(&self, out: &Out) -> Result<()> {
        ensure!(out.cost <= 8 * self.d.len() + 1024, "PSIN: more values than the file holds bytes (arrays, references or texts that repeat one another, or elements of no size)");
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn leaf(&self, out: &mut Out, depth: usize, tag: &str, at: usize, ty: u8, len: usize, extra: u32) -> Result<()> {
        // a member's offset is not checked against its struct's size
        ensure!(at + len <= self.d.len(), "PSIN: a value past the end");
        out.cost += len;
        let mut hex = !self.decoded(ty);
        if ty == 68 && !hex {
            let b = &self.d[at..at + len];
            // the characters count before they are read, also those that stay hex: many values may share them
            if is_long(b) {
                out.cost += u16::from_le_bytes([b[8], b[9]]) as usize;
                self.fits(out)?;
            }
            hex = self.string(b)?.is_none();
        }
        if ty == 66 && !hex {
            // many values may share a long text: what goes over the limit stays hex, as no value may make a file that
            // earlier builds read unreadable. The limit is the texts' own, so the values after them still fit
            let b = &self.d[at..at + len];
            let read = *out.reads.entry(self.ref_at(at)? << 8).or_insert_with(|| match self.pointed(b) {
                (Some(_), n) => n,
                (None, _) => usize::MAX,
            });
            hex = out.texts.saturating_add(read) > 8 * self.d.len() + 1024;
            if !hex {
                out.texts += read;
            }
        }
        if out.bare {
            out.line(depth, format_args!("<{tag}/>"));
        } else if let Some((_, dict)) = &out.xml {
            // `show` has the text, also where it is over the limit
            let text = if ty == 66 && hex { self.d[at..at + len].iter().map(|b| format!("{b:02x}")).collect() } else { self.show(at, ty, len, extra, Some(dict)) };
            let hex = if hex { " hex=\"1\"" } else { "" };
            out.line(depth, format_args!("<{tag}{hex}>{}</{tag}>", esc(&text)));
        }
        if let Some(s) = &mut out.seek {
            let dict = s.dict;
            if let Some(p) = s.place(tag).filter(|_| !hex) {
                *p = Some(self.show(at, ty, len, extra, Some(dict)));
            }
            return Ok(());
        }
        out.leaves.push(Leaf { at, ty, len, extra });
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_value(&self, m: &Member, mems: &[Member], at: usize, room: usize, tag: &str, depth: usize, out: &mut Out) -> Result<()> {
        // an array or map can name itself as its own element, and never gets to `walk_struct`
        ensure!(depth < 96, "PSIN nested too deep");
        let d = depth + 1;
        out.cost += 1;
        self.fits(out)?;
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
            117 if !out.old => match self.hash_map(m, mems, at)? {
                Some(p) => {
                    out.links += 1;
                    self.open(out, d, tag, "");
                    if out.arrays.is_some() {
                        out.maps.push(Pairs { mems: mems.to_vec(), slots: p.slots.clone(), ..p });
                    }
                    for &s in &p.slots {
                        // the key is shown, not a value: its control byte and group go with it
                        let k = Leaf { at: s, ty: p.key.ty, len: p.klen, extra: p.key.extra };
                        let key = match &out.xml { Some((_, dict)) => esc(&self.show_key(&k, Some(dict))), None => String::new() };
                        out.keys.push(k);
                        self.open(out, d + 1, "Item", &format!(" key=\"{key}\""));
                        self.walk_value(&p.value, mems, s + p.voff, p.pair - p.voff, "value", d + 1, out)?;
                        self.close(out, d + 1, "Item");
                    }
                    self.close(out, d, tag);
                }
                None if BEFORE.get() < 2 && self.d.get(at..at + 16).is_some_and(|b| b.iter().all(|&x| x == 0)) => {
                    // it has no item to copy, like a fixed array
                    if let Some(a) = &mut out.arrays {
                        a.push(None);
                    }
                    self.empty(out, d, tag, " n=\"0\"")
                }
                None => self.leaf(out, d, tag, at, 117, room.min(self.d.len().saturating_sub(at)), 0)?,
            },
            t if self.sized(t).is_some() => self.leaf(out, d, tag, at, t, self.sized(t).unwrap(), m.extra)?,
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
            _ => {
                let text = match ty {
                    66 if self.decoded(66) => self.pointed(b).0,
                    68 => self.string(b).ok().flatten(),
                    _ => None,
                };
                text.unwrap_or_else(|| b.iter().map(|x| format!("{x:02x}")).collect())
            }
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
            // a hash with a typo in it is not a name
            74 | 75 | 77 => match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                Some(h) if (1..=8).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit()) => u32::from_str_radix(h, 16)?.to_le_bytes().to_vec(),
                Some(_) => bail!("{t:?}: a hash is 0x and up to 8 hex digits"),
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
            66 | 68 => bail!("text is put in by `values`"),
            t => unreachable!("type {t} has no size"),
        };
        Ok(self.le(l.ty, &v))
    }

    /// What `text` makes of a value of type 68 whose bytes are `cur`; `hex`: marked as hex. Up to 14 bytes go in place
    /// and longer ones to the block of characters, as in the game's files, where 15 bytes are never in place: their
    /// length is then where the closing zero has to be.
    fn new_text(&self, text: &str, hex: bool, cur: &[u8]) -> Result<NewText> {
        // text laid out over lines by an editor; else spaces are the text's own, as many of the game's have them
        let t = if text.contains('\n') { text.trim() } else { text };
        let set = |b: Vec<u8>| {
            if b == cur {
                return Ok(NewText::Same);
            }
            if b[15] == 0x8F {
                let how = if hex { " and take hex=\"1\" away" } else { "" };
                bail!(FifteenInPlace(format!("{t:?}: these are the bytes of a text of 15 characters ({:?}), one too many to be kept this way: write the text itself{how}", String::from_utf8_lossy(&b[..15]))));
            }
            Ok(NewText::Bytes(b))
        };
        if hex {
            let b = hex16(t.trim()).with_context(|| format!("{t:?}: 32 hex digits expected (to write text, take hex=\"1\" away)"))?;
            // unedited: `leaf` has checked it
            if b != cur {
                self.string(&b)?;
            }
            return set(b);
        }
        if self.string(cur)?.as_deref() == Some(t) {
            return Ok(NewText::Same);
        }
        // the 16 bytes as hex, as a patch made for an earlier build sets them
        if let Some(b) = hex16(t).filter(|b| matches!(self.string(b), Ok(Some(_)))) {
            return set(b);
        }
        if let Some(c) = t.chars().find(|&c| unshowable(c)) {
            bail!("{t:?}: a text can not hold the character U+{:04X}", c as u32);
        }
        if t.len() <= 14 {
            let mut b = vec![0; 16];
            b[..t.len()].copy_from_slice(t.as_bytes());
            b[15] = 0x80 | t.len() as u8;
            return set(b);
        }
        ensure!(t.len() < 0xFFFF, "a text of {} bytes: at most 65,534 fit", t.len());
        // the block its characters are in now, else the first block of characters
        let own = if is_long(cur) { Some((cur[0] as usize) | (cur[1] as usize) << 8 | (cur[2] as usize & 0xF) << 16) } else { None };
        let bi = own.or_else(|| self.blocks.iter().position(|b| b.0 == 0x10).map(|i| i + 1));
        let bi = bi.with_context(|| format!("{t:?} is {} bytes: this file has no block of characters, so a text in it holds at most 14 bytes", t.len()))?;
        Ok(NewText::Long(bi, t.to_string()))
    }

    /// `new_text` for the value of type 66 at `at`, whose text always goes to a block of characters.
    fn new_pointed(&self, text: &str, hex: bool, at: usize) -> Result<NewText> {
        let t = if text.contains('\n') { text.trim() } else { text };
        let cur = &self.d[at..at + 8];
        // earlier builds showed the bytes up to the next member: those after the reference stay as they are
        let set = |b: &[u8]| {
            ensure!(self.d.get(at..at + b.len()).is_some_and(|c| c[8..] == b[8..]), "{t:?}: 16 hex digits expected, the bytes after them are not the value's");
            // unedited: it goes through whatever it points at
            if &b[..8] == cur {
                return Ok(NewText::Same);
            }
            self.may_point(b)?;
            Ok(NewText::Bytes(b[..8].to_vec()))
        };
        if hex {
            let b = unhex(t.trim()).filter(|b| b.len() >= 8).with_context(|| format!("{t:?}: 16 hex digits expected (to write text, take hex=\"1\" away)"))?;
            return set(&b);
        }
        if self.pointed(cur).0.as_deref() == Some(t) {
            return Ok(NewText::Same);
        }
        // the reference as hex, as a patch made for an earlier build sets it, also with the bytes after it. The game's names
        // have at most 15 characters, so 16 hex digits are never taken as a name
        let after = |b: &[u8]| self.d.get(at..at + b.len()).is_some_and(|c| c[8..] == b[8..]);
        if let Some(b) = unhex(t).filter(|b| b.len() >= 8 && (after(b) || self.pointed(b).0.is_some())) {
            return set(&b);
        }
        if let Some(c) = t.chars().find(|&c| unshowable(c)) {
            bail!("{t:?}: a text can not hold the character U+{:04X}", c as u32);
        }
        // the block its characters are in now, else the first block of characters
        let own = (u32::from_le_bytes(cur[..4].try_into().unwrap()) & 0xF_FFFF) as usize;
        let own = Some(own).filter(|&i| self.blocks.get(i.wrapping_sub(1)).is_some_and(|b| b.0 == 0x10));
        let bi = own.or_else(|| self.blocks.iter().position(|b| b.0 == 0x10).map(|i| i + 1));
        let bi = bi.with_context(|| format!("{t:?}: this file has no block of characters to put a text in"))?;
        Ok(NewText::Long(bi, t.to_string()))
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

/// What a value of type 66 or 68 becomes (`Doc::new_pointed`, `Doc::new_text`).
enum NewText {
    Same,
    Bytes(Vec<u8>),
    /// text for the block of this number
    Long(usize, String),
}

/// `to_xml` without names, as earlier builds showed the entry: `level` as in `BEFORE`, 1 to 3.
pub fn to_xml_before(d: &[u8], virt: u64, level: u8) -> Result<Option<String>> {
    BEFORE.set(level);
    let xml = to_xml(d, virt, &Dict(&|_: u32| None));
    BEFORE.set(0);
    xml
}

/// The data of a PSIN entry or a PSO resource as XML; None when it is not of the kind decoded here.
pub fn to_xml(d: &[u8], virt: u64, dict: &Dict) -> Result<Option<String>> {
    let Some(doc) = Doc::parse(d, virt)? else { return Ok(None) };
    let Some((root, at, block)) = doc.root else { return Ok(None) };
    let mut out = Out { xml: Some((String::new(), dict)), bare: false, leaves: Vec::new(), cost: 0, old: false, #[cfg(test)] seen: Vec::new(), arrays: None, maps: Vec::new(), keys: Vec::new(), links: 0, texts: 0, reads: HashMap::new(), seek: None };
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

/// For each struct in a list (`<Item type=`), in the order of `to_xml`: the text it would show under each of `tags`, the first
/// from that item up to the next. None for one that is not there or is shown as hex. The file is walked and checked as `to_xml`
/// does it, but nothing else becomes text, so it takes a small part of the time.
pub fn items(d: &[u8], virt: u64, dict: &Dict, tags: [&str; 2]) -> Result<Option<Vec<[Option<String>; 2]>>> {
    let Some(doc) = Doc::parse(d, virt)? else { return Ok(None) };
    let Some((root, at, _)) = doc.root else { return Ok(None) };
    // a name's hash, or the one it is written as; left out when the file shows that hash under another name
    let hash = |t: &str| t.strip_prefix("_0x").and_then(|h| u32::from_str_radix(h, 16).ok()).unwrap_or_else(|| joaat(t));
    let tags = [tags[0], tags[1], "Item"].map(|t| (hash(t), if xml_name(dict, hash(t)) == t { t } else { "" })).to_vec();
    let seek = Some(Seek { dict, tags, found: Vec::new() });
    let mut out = Out { xml: None, bare: false, leaves: Vec::new(), cost: 0, old: false, #[cfg(test)] seen: Vec::new(), arrays: None, maps: Vec::new(), keys: Vec::new(), links: 0, texts: 0, reads: HashMap::new(), seek };
    doc.walk_struct(root, at, 0, &mut out)?;
    Ok(out.seek.map(|s| s.found))
}

/// That `to_xml` reads `d`: the same walk with every check of it, but no text is made.
fn reads(d: &[u8], virt: u64) -> Result<()> {
    let Some(doc) = Doc::parse(d, virt)? else { return Ok(()) };
    let Some((root, at, _)) = doc.root else { return Ok(()) };
    let mut out = Out { xml: None, bare: false, leaves: Vec::new(), cost: 0, old: false, #[cfg(test)] seen: Vec::new(), arrays: None, maps: Vec::new(), keys: Vec::new(), links: 0, texts: 0, reads: HashMap::new(), seek: None };
    doc.walk_struct(root, at, 0, &mut out)
}

/// `d` with the values of `xml` (as `to_xml` wrote it, edited) put in, in place; also the items it adds
/// to arrays and maps (`grown`), which make a PSO resource's virtual block or a PSIN file longer.
pub fn apply(d: &[u8], virt: u64, xml: &str) -> Result<Vec<u8>> {
    // what is written has to read back: a text's hex may point many values at one long text, and earlier builds'
    // forms (below) put it in unchecked
    let back = |e: Vec<u8>| {
        if e != d {
            let virt = if virt > 0 { (virt + e.len() as u64).saturating_sub(d.len() as u64) } else { 0 };
            reads(&e, virt).context("the changed file would not read back")?;
        }
        Ok(e)
    };
    let now = apply_as(d, virt, xml).and_then(back);
    // XML of earlier builds, which showed more as hex (`BEFORE`)
    if now.is_err() && xml.contains("hex=\"1\"") {
        for b in [1, 2, 3] {
            BEFORE.set(b);
            let before = apply_as(d, virt, xml);
            BEFORE.set(0);
            if let Ok(e) = before.and_then(back) {
                return Ok(e);
            }
        }
    }
    now
}

fn apply_as(d: &[u8], virt: u64, xml: &str) -> Result<Vec<u8>> {
    let (out, v) = edited(d, virt, xml)?;
    if out.starts_with(b"PSIN") || v == virt {
        return Ok(out);
    }
    Ok(padded(&out, virt as usize, v as usize)?.0)
}

/// `d` with the edit `xml` in it, and its new virtual size: the items marked delete out, then the pairs marked new in one
/// at a time, then the new items, then the values. Nothing is padded yet (`padded`).
fn edited(d: &[u8], virt: u64, xml: &str) -> Result<(Vec<u8>, u64)> {
    let x = roxmltree::Document::parse(xml).context("reading the XML")?;
    if let Some((d, xml)) = removed(d, virt, &x)? {
        return edited(&d, virt, &xml);
    }
    if let Some((d, v, xml)) = paired(d, virt, &x)? {
        return edited(&d, v, &xml);
    }
    let g = grown(d, virt, &x)?;
    let (d, virt) = g.as_ref().map_or((d, virt), |(g, v)| (g.as_slice(), *v));
    let out = values(d, virt, &x)?;
    // a long text is put in after the rest (`lengthen`)
    let v = virt + (out.len() - d.len()) as u64;
    Ok((out, v))
}

/// The entry's own XML without names, and its arrays in that XML's order.
fn own_arrays(doc: &Doc) -> Result<(String, Vec<Option<Arr>>)> {
    own_all(doc, false).map(|(x, a, _)| (x, a))
}

/// The arrays and hash maps of `own_all` alone: the same walk with every check of it, but no text is made.
fn own_lists(doc: &Doc) -> Result<(Vec<Option<Arr>>, Vec<Pairs>)> {
    let (t, at, _) = doc.root.context("this PSIN file is not of the kind whose data converts")?;
    let mut out = Out { xml: None, bare: false, leaves: Vec::new(), cost: 0, old: false, #[cfg(test)] seen: Vec::new(), arrays: Some(Vec::new()), maps: Vec::new(), keys: Vec::new(), links: 0, texts: 0, reads: HashMap::new(), seek: None };
    doc.walk_struct(t, at, 0, &mut out)?;
    Ok((out.arrays.unwrap(), out.maps))
}

/// `own_arrays`, and the entry's hash maps in that XML's order. `bare`: the XML has no value's text (`Out::bare`).
fn own_all(doc: &Doc, bare: bool) -> Result<(String, Vec<Option<Arr>>, Vec<Pairs>)> {
    let none = |_: u32| None;
    let dict = Dict(&none);
    let (t, at, _) = doc.root.context("this PSIN file is not of the kind whose data converts")?;
    let tn = xml_name(&dict, t);
    let mut out = Out { xml: Some((format!("<{tn} type=\"{tn}\">\n"), &dict)), bare, leaves: Vec::new(), cost: 0, old: false, #[cfg(test)] seen: Vec::new(), arrays: Some(Vec::new()), maps: Vec::new(), keys: Vec::new(), links: 0, texts: 0, reads: HashMap::new(), seek: None };
    doc.walk_struct(t, at, 0, &mut out)?;
    let (mut own, _) = out.xml.unwrap();
    own.push_str(&format!("</{tn}>\n"));
    Ok((own, out.arrays.unwrap(), out.maps))
}

/// `d` with the items `x` adds, each a copy of the array's last item of its shape (one with its map keys
/// first, or records of several items; values go in after), and its new virtual size; None for none. A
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
    let (own, arrays, _) = own_all(&doc, true)?;
    let own = roxmltree::Document::parse(&own).context("the entry's own XML")?;
    let index: HashMap<roxmltree::NodeId, usize> = own.descendants().filter(|n| n.has_attribute("n")).enumerate().map(|(i, n)| (n.id(), i)).collect();
    ensure!(index.len() == arrays.len(), "{} arrays in the XML, {} walked", index.len(), arrays.len());
    // a fixed array's count is checked with the rest of the shape (`same_shape`)
    let index: HashMap<_, _> = index.into_iter().filter(|&(_, i)| arrays[i].is_some()).collect();
    // the arrays whose elements an added item can take from several items: of references (`mixed`)
    let refs: HashMap<_, _> = index.iter().map(|(&n, &i)| (n, i)).filter(|&(_, i)| arrays[i].as_ref().is_some_and(|a| matches!((a.ty, a.el.ty), (82 | 92, 7)))).collect();
    // (the array's place in that order, the items added, the line of the XML, the place after the last array in its items)
    type Adds = Vec<(usize, Vec<Added>, u32, usize)>;
    fn adds(x: &roxmltree::Document, g: roxmltree::Node, o: roxmltree::Node, index: &HashMap<roxmltree::NodeId, usize>, refs: &HashMap<roxmltree::NodeId, usize>, out: &mut Adds) -> Result<()> {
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
                    // one with the same keys in its hash maps first: a copied pair keeps its key
                    let copy = |keys: bool| {
                        let whole = (0..ok.len()).rev().find(|&j| like(gk[k], ok[j]) && (!keys || same_keys(gk[k], ok[j])));
                        whole.map(|j| (j, Vec::new())).or_else(|| mixed(gk[k], &ok, refs, keys))
                    };
                    let (src, mixed) = copy(true).or_else(|| copy(false)).with_context(|| format!("line {}: no item of the array has the shape of this one (its types and array sizes): copy one whole", line(gk[k])))?;
                    list.push(Added { place: k, src, mixed });
                }
                out.push((i, list, line(g), i + o.descendants().filter(|n| n.has_attribute("n")).count()));
                let mut k = 0;
                gk.retain(|_| (!new.contains(&k), k += 1).0);
            }
        }
        gk.into_iter().zip(ok).try_for_each(|(g, o)| adds(x, g, o, index, refs, out))
    }
    let mut added = Vec::new();
    adds(x, x.root_element(), own.root_element(), &index, &refs, &mut added)?;
    if added.is_empty() {
        return Ok(None);
    }
    // `Mixed` has places in the entry as it is, which an item added inside one of the array's items would move
    for (i, list, line, end) in &added {
        let inside = added.iter().find(|o| (i + 1..*end).contains(&o.0));
        if let Some(o) = inside.filter(|_| list.iter().any(|a| !a.mixed.is_empty())) {
            bail!("line {line}: an item added here has records of several items, and line {} adds one inside an item of the same array: add them one after the other, in two steps", o.2);
        }
    }
    // the last first: items added to an array come after the arrays before it in the XML's order
    added.sort_by(|a, b| b.0.cmp(&a.0));
    let (mut cur, mut v) = (d.to_vec(), virt as usize);
    for (i, list, line, _) in added {
        let doc = Doc::parse(&cur, v as u64)?.context("this PSIN file is not of the kind whose data converts")?;
        let arrays = own_lists(&doc)?.0;
        let a = arrays.get(i).and_then(Option::as_ref).with_context(|| format!("line {line}: a fixed array cannot get items"))?;
        ensure!(a.count > 0, "line {line}: an empty array cannot get items yet (it has no item to copy)");
        (cur, v) = grow(&doc, &cur, v, a, &arrays, i, &list).with_context(|| format!("line {line}"))?;
    }
    if cur.starts_with(b"PSIN") {
        checksum(&mut cur);
    }
    Ok(Some((cur, v as u64)))
}

/// `d` with the first pair `xml` marks `<Item new="1" key="...">` in a hash map (117), and `xml` with that item where the
/// pair's slot puts it and no longer marked; None when it marks none. The pair's value is a copy of what the last pair of
/// its shape points at, and takes the item's values after, as any item does. The slot is the first free one of the key's
/// group (`key_hash`), or of the next group with room: so on every pair of the maps of 1.0.2.1 looked at (`the_games_hash_maps_keep_their_keys_in_place`), none of which is more than 7/8 full.
/// A map without room for it is made larger first (`rehashed`), and the item is then still marked.
fn paired(d: &[u8], virt: u64, x: &roxmltree::Document) -> Result<Option<(Vec<u8>, u64, String)>> {
    let xml = x.input_text();
    let marked = |n: &roxmltree::Node| n.has_attribute("key") && matches!(n.attribute("new"), Some("1" | "true"));
    let Some(item) = x.descendants().find(marked) else { return Ok(None) };
    let line = x.text_pos_at(item.range().start).row;
    let doc = Doc::parse(d, virt)?.context("this PSIN file is not of the kind whose data converts")?;
    let (own, _, maps) = own_all(&doc, true)?;
    let own = roxmltree::Document::parse(&own).context("the entry's own XML")?;
    // the same map in the entry's own XML: the place of each of its parents among the items not added
    let kids = |n: roxmltree::Node<'_, '_>| n.children().filter(|c| c.is_element() && !matches!(c.attribute("new"), Some("1" | "true"))).map(|c| c.id()).collect::<Vec<_>>();
    let map = item.parent_element().context("a pair outside a map")?;
    let mut path = Vec::new();
    let mut n = map;
    while let Some(p) = n.parent_element() {
        path.push(kids(p).iter().position(|&c| c == n.id()).with_context(|| format!("line {line}: a map in an item that is itself added cannot get pairs"))?);
        n = p;
    }
    let mut o = own.root_element();
    for k in path.into_iter().rev() {
        o = o.children().filter(|c| c.is_element()).nth(k).with_context(|| format!("line {line}: the entry has no such map"))?;
    }
    let is_map = |n: &roxmltree::Node| n.children().find(|c| c.is_element()).is_some_and(|c| c.has_attribute("key"));
    let i = own.descendants().filter(is_map).position(|n| n.id() == o.id()).with_context(|| format!("line {line}: not a hash map of the entry (an empty one cannot get pairs yet)"))?;
    let m = maps.get(i).context("a hash map that was not walked")?;
    // what its value is copied from: the last pair of its shape
    let from = o.children().filter(|c| c.is_element()).collect::<Vec<_>>().into_iter().rposition(|p| like(item, p)).with_context(|| format!("line {line}: no pair of the map has the shape of this one (its types and array sizes): copy one whole"))?;
    let text = item.attribute("key").unwrap();
    ensure!(!doc.be, "line {line}: a map of the older form cannot get pairs");
    // another map on the same table would lose its pairs, or have more than it counts
    let table = |m: &Pairs| Ok::<_, anyhow::Error>(doc.ref_at(m.at + 8)? << 8);
    let mine = table(m)?;
    for o in maps.iter().filter(|o| o.at != m.at) {
        ensure!(table(o)? != mine, "line {line}: another map of the entry has the same table, so this one cannot get pairs");
    }
    let src = m.slots[from];
    let (klen, pair, voff) = (m.klen, m.pair, m.voff);
    let key = doc.parse_key(text, &Leaf { at: src, ty: m.key.ty, len: klen, extra: m.key.extra }).with_context(|| format!("line {line}: the key"))?;
    ensure!(!m.slots.iter().any(|&s| d[s..s + klen] == key[..]), "line {line}: the map has the key {text} already");
    // after the key's checks: the larger map has its items in another order, so later lines are not the file's
    if (m.slots.len() + 1) * 8 > doc.num(m.at, 4)? as usize * 16 * 7 {
        return rehashed(&doc, d, virt as usize, m, xml, &kids(map).into_iter().map(|n| x.get_node(n).unwrap().range()).collect::<Vec<_>>()).with_context(|| format!("line {line}: making the map larger")).map(Some);
    }

    let mut new = d[src..src + pair].to_vec();
    new[..klen].copy_from_slice(&key);
    new[klen..voff].fill(0);
    let mut copies = Copies { doc: &doc, regions: std::collections::BTreeMap::new(), mixed: HashMap::new() };
    copies.value(&m.value, &m.mems, src + voff, &mut new[voff..], 0)?;
    let (mut cur, v) = copies.put_in(d, virt as usize)?;
    let after = Doc::parse(&cur, v as u64)?.context("this PSIN file is not of the kind whose data converts")?;
    let m = own_lists(&after)?.1.into_iter().nth(i).context("the map, after its pair's value went in")?;
    let groups = after.num(m.at, 4)? as usize;
    ensure!(groups.is_power_of_two(), "line {line}: a map of {groups} groups cannot get pairs");
    let (_, table, _) = after.reference(after.ref_at(m.at + 8)?)?.context("a map without its groups")?;
    let count = after.num(m.at + 4, 4)? as u32;
    let mut k = [0u8; 8];
    k[..klen].copy_from_slice(&key);
    let h = key_hash(m.key.ty, u64::from_le_bytes(k));
    let (g, free) = (0..groups)
        .map(|i| table + (((h >> 7) as usize).wrapping_add(i) & (groups - 1)) * (16 + 16 * pair))
        .find_map(|g| (0..16).find(|&k| cur[g + k] == 0x80).map(|k| (g, k)))
        .context("a map without a free slot")?;
    let slot = g + 16 + free * pair;
    cur[g + free] = (h & 0x7F) as u8;
    cur[slot..slot + pair].copy_from_slice(&new);
    cur[m.at + 4..m.at + 8].copy_from_slice(&(count + 1).to_le_bytes());
    if cur.starts_with(b"PSIN") {
        checksum(&mut cur);
    }
    // the item goes before the pair of the next slot, or after the last one
    let place = m.slots.iter().filter(|&&s| s < slot).count();
    let there = kids(map);
    let at = match there.get(place) {
        Some(&n) => x.get_node(n).unwrap().range().start,
        None => x.get_node(*there.last().context("a map without pairs")?).unwrap().range().end,
    };
    let r = item.range();
    let new = item.attribute_node("new").unwrap().range();
    let text = format!("{}{}", &xml[r.start..new.start], &xml[new.end..r.end]);
    let mut out = xml.to_string();
    if at >= r.end {
        out.insert_str(at, &text);
        out.replace_range(r, "");
    } else {
        out.replace_range(r, "");
        out.insert_str(at, &text);
    }
    Ok(Some((cur, v as u64, out)))
}

/// `d` with the hash map `m` in a table of twice the groups at the end of its block, each pair where its key puts it
/// there, and `xml` with the map's items (`items`: where each old one is in it) in that order. A pair's bytes stay as they
/// are: a reference is a block and a place in it. The old table is left as an empty one.
fn rehashed(doc: &Doc, d: &[u8], virt: usize, m: &Pairs, xml: &str, items: &[std::ops::Range<usize>]) -> Result<(Vec<u8>, u64, String)> {
    let groups = doc.num(m.at, 4)? as usize;
    ensure!(groups.is_power_of_two(), "a map of {groups} groups cannot get pairs");
    ensure!(items.len() == m.slots.len(), "{} items in the XML, {} pairs in the map", items.len(), m.slots.len());
    let refr = doc.ref_at(m.at + 8)?;
    let (_, old, _) = doc.reference(refr)?.context("a map without its groups")?;
    let step = 16 + 16 * m.pair;
    let empty = |groups: usize| {
        let mut t = vec![0u8; groups * step];
        t.chunks_mut(step).for_each(|g| g[..16].fill(0x80));
        t
    };
    let mut table = empty(groups * 2);
    let mut at = Vec::new();
    for (i, &s) in m.slots.iter().enumerate() {
        let mut k = [0u8; 8];
        k[..m.klen].copy_from_slice(&d[s..s + m.klen]);
        let h = key_hash(m.key.ty, u64::from_le_bytes(k));
        let (g, free) = (0..groups * 2)
            .map(|i| ((h >> 7) as usize).wrapping_add(i) & (groups * 2 - 1))
            .find_map(|g| (0..16).find(|&k| table[g * step + k] == 0x80).map(|k| (g * step, k)))
            .context("a map without a free slot")?;
        table[g + free] = (h & 0x7F) as u8;
        let slot = g + 16 + free * m.pair;
        table[slot..slot + m.pair].copy_from_slice(&d[s..s + m.pair]);
        at.push((slot, i));
    }
    at.sort_unstable();
    let mut cur = d.to_vec();
    cur.get_mut(old..old + groups * step).context("a map's groups are past the end")?.copy_from_slice(&empty(groups));
    let bi = (refr & 0xF_FFFF) as usize;
    // the game reads a group's control bytes 16 at a time
    let unit = (1..=16).map(|k| k * doc.unit(bi)).find(|u| u % 16 == 0).unwrap();
    let (mut out, nv, start, (from, by)) = append(doc, &cur, virt, bi, &table, unit)?;
    let h = if m.at >= from { m.at + by } else { m.at };
    out[h..h + 4].copy_from_slice(&(groups as u32 * 2).to_le_bytes());
    out[h + 8..h + 16].copy_from_slice(&((refr & 0xFF00_0000_0000_0000) | (start as u64) << 20 | bi as u64).to_le_bytes());
    if out.starts_with(b"PSIN") {
        checksum(&mut out);
    }
    let (mut text, mut end) = (String::with_capacity(xml.len()), 0);
    for (r, &(_, i)) in items.iter().zip(&at) {
        text.push_str(&xml[end..r.start]);
        text.push_str(&xml[items[i].clone()]);
        end = r.end;
    }
    text.push_str(&xml[end..]);
    Ok((out, nv as u64, text))
}

/// `d` without the items `xml` marks `<Item delete="1">`, and `xml` without them; None when it marks
/// none. The array's later items move down in its own region and its count goes down, so nothing else
/// moves and the virtual size stays. A value that points at items by their number (a parent index) is
/// not renumbered.
fn removed(d: &[u8], virt: u64, x: &roxmltree::Document) -> Result<Option<(Vec<u8>, String)>> {
    let xml = x.input_text();
    let marked = |n: &roxmltree::Node| matches!(n.attribute("delete"), Some("1" | "true"));
    if !x.descendants().any(|n| marked(&n)) {
        return Ok(None);
    }
    let doc = Doc::parse(d, virt)?.context("this PSIN file is not of the kind whose data converts")?;
    let (own_xml, arrays) = own_arrays(&doc)?;
    let own = roxmltree::Document::parse(&own_xml).context("the entry's own XML")?;
    let index: HashMap<roxmltree::NodeId, usize> = own.descendants().filter(|n| n.has_attribute("n")).enumerate().map(|(i, n)| (n.id(), i)).collect();
    ensure!(index.len() == arrays.len(), "{} arrays in the XML, {} walked", index.len(), arrays.len());
    // (the array's place in that order, the numbers of its items taken out, where it is in the XML) for each array the
    // walk comes to, and the XML's edits: each item's text cut, each array's n set to what it keeps; the same edits of
    // the entry's own XML
    type Cuts = Vec<(std::ops::Range<usize>, String)>;
    let (mut gone, mut cut, mut own_cut) = (Vec::new(), Cuts::new(), Cuts::new());
    fn walk(x: &roxmltree::Document, g: roxmltree::Node, o: roxmltree::Node, index: &HashMap<roxmltree::NodeId, usize>, gone: &mut Vec<(usize, Vec<usize>, usize)>, cut: &mut Cuts, own_cut: &mut Cuts) -> Result<()> {
        let (mut gk, ok): (Vec<_>, Vec<_>) = (g.children().filter(|n| n.is_element()).collect(), o.children().filter(|n| n.is_element()).collect());
        let n_items = gk.len();
        // the items and pairs new="1" adds are not in the old array or hash map: the rest pair up with its own
        let old = |n: &roxmltree::Node| !matches!(n.attribute("new"), Some("1" | "true"));
        if gk.len() != ok.len() && gk.iter().filter(|n| old(n)).count() == ok.len() {
            gk.retain(old);
        }
        let line = |n: roxmltree::Node| x.text_pos_at(n.range().start).row;
        let mut here = Vec::new();
        for (k, c) in gk.iter().enumerate() {
            if matches!(c.attribute("delete"), Some("1" | "true")) {
                ensure!(index.contains_key(&o.id()), "line {}: only an item of an array can be deleted", line(*c));
                ensure!(k < ok.len(), "line {}: an item added in this XML cannot also be deleted", line(*c));
                here.push(k);
                cut.push((c.range(), String::new()));
                own_cut.push((ok[k].range(), String::new()));
            }
        }
        if let Some(&i) = index.get(&o.id()) {
            gone.push((i, here.clone(), g.range().start));
        }
        if !here.is_empty() {
            let n = g.attribute_node("n").context("an array without n")?.range_value();
            cut.push((n, (n_items - here.len()).to_string()));
            own_cut.push((o.attribute_node("n").context("an array without n")?.range_value(), (ok.len() - here.len()).to_string()));
        }
        gk.into_iter().zip(ok).enumerate().filter(|(k, _)| !here.contains(k)).try_for_each(|(_, (g, o))| walk(x, g, o, index, gone, cut, own_cut))
    }
    walk(&x, x.root_element(), own.root_element(), &index, &mut gone, &mut cut, &mut own_cut)?;
    let line = |at: usize| x.text_pos_at(at).row;
    // a mark the walk did not come to would still be there the next time round
    for n in x.descendants().filter(marked) {
        let r = n.range();
        ensure!(n != x.root_element(), "line {}: the root cannot be deleted, only an item of an array", line(r.start));
        ensure!(cut.iter().any(|(c, _)| c.start <= r.start && r.end <= c.end), "line {}: an item added in this XML has nothing to delete: leave the item out", line(r.start));
    }
    // where an array's items start and end in `d`
    let span = |a: &Arr| -> Result<std::ops::Range<usize>> {
        let (bi, off) = ((a.refr & 0xF_FFFF) as usize, (a.refr >> 20 & 0xF_FFFF_FFFF) as usize);
        let base = doc.blocks.get(bi.wrapping_sub(1)).context("an array's region is not in the resource")?.1 + off;
        Ok(base..base + a.count * a.stride)
    };
    // arrays may share their items: what one loses moves in the other too, so both have to lose the same
    let spans = gone.iter().filter_map(|(i, ks, p)| arrays[*i].as_ref().filter(|a| a.count > 0).map(|a| Ok((span(a)?, a.stride, ks, *p)))).collect::<Result<Vec<_>>>()?;
    for (r, stride, ks, p) in spans.iter().filter(|s| !s.2.is_empty()) {
        for (r2, stride2, ks2, _) in spans.iter().filter(|s| s.0.start < r.end && r.start < s.0.end) {
            ensure!((r, stride) == (r2, stride2), "line {}: this array shares some of its items with another one of the file, not all: none can be deleted", line(*p));
            ensure!(ks == ks2, "line {}: this array shares its items with another one of the file: delete the same items in both", line(*p));
        }
    }
    let mut out = d.to_vec();
    let (mut headers, mut moved) = (HashSet::new(), HashSet::new());
    // the inner arrays first: an outer one moves their headers
    for (i, ks, p) in gone.iter().rev().filter(|g| !g.1.is_empty()) {
        let a = arrays[*i].as_ref().with_context(|| format!("line {}: a fixed array cannot lose items", line(*p)))?;
        if !headers.insert(a.at) {
            continue;
        }
        let base = span(a)?.start;
        // items two arrays share move once
        if moved.insert(base) {
            let keep: Vec<u8> = (0..a.count).filter(|k| !ks.contains(k)).flat_map(|k| out[base + k * a.stride..base + (k + 1) * a.stride].to_vec()).collect();
            out[base..base + keep.len()].copy_from_slice(&keep);
            // the freed tail is zeroed; the capacity after the count stays as it was
            out[base + keep.len()..base + a.count * a.stride].fill(0);
        }
        let n = a.count - ks.len();
        match a.ty {
            82 => out[a.at + 8..a.at + 10].copy_from_slice(&(n as u16).to_le_bytes()),
            113 => out[a.at + 16..a.at + 18].copy_from_slice(&(n as u16).to_le_bytes()),
            _ => out[a.at..a.at + 4].copy_from_slice(&(n as u32).to_le_bytes()),
        }
    }
    if out.starts_with(b"PSIN") {
        checksum(&mut out);
    }
    let without = |xml: &str, mut cut: Cuts| {
        cut.sort_by_key(|r| std::cmp::Reverse(r.0.start));
        let mut xml = xml.to_string();
        for (r, t) in cut {
            xml.replace_range(r, &t);
        }
        xml
    };
    // a reference to an item that moved shows another one now: the file has to read as its own XML without the items
    let want = without(&own_xml, own_cut);
    let got = own_arrays(&Doc::parse(&out, virt)?.context("the file does not read after the delete")?)?.0;
    let (want, got) = (roxmltree::Document::parse(&want)?, roxmltree::Document::parse(&got)?);
    if let Some(n) = differs(want.root_element(), got.root_element()) {
        bail!("something else in the file points at an item that is deleted here, or at one after it, and would show other values (<{}>): these items cannot be deleted", n.tag_name().name());
    }
    Ok(Some((out, without(xml, cut))))
}

/// The first element of `a` that is not the same in `b`: its name, attributes, text or number of elements.
fn differs<'a>(a: roxmltree::Node<'a, 'a>, b: roxmltree::Node) -> Option<roxmltree::Node<'a, 'a>> {
    let elements = |n: roxmltree::Node| n.children().filter(|c| c.is_element()).count();
    let attributes = |n: roxmltree::Node| n.attributes().map(|a| (a.name().to_string(), a.value().to_string())).collect::<Vec<_>>();
    let text = |n: roxmltree::Node| n.text().unwrap_or("").trim().to_string();
    if a.tag_name() != b.tag_name() || attributes(a) != attributes(b) || text(a) != text(b) || elements(a) != elements(b) {
        return Some(a);
    }
    a.children().filter(|c| c.is_element()).zip(b.children().filter(|c| c.is_element())).find_map(|(a, b)| differs(a, b))
}

/// An item `grown` adds to an array: its place among the items after, and the item it copies. `mixed` has the arrays of that
/// item, by their place in `own_arrays`, whose elements are copied from other ones: from which array, and which of its.
struct Added {
    place: usize,
    src: usize,
    mixed: Mixed,
}

type Mixed = Vec<(usize, Vec<(usize, usize)>)>;

/// The item of `own` that `given` can be a copy of when each of its lists of references (`refs`: their places in `own_arrays`)
/// may take its elements from any of `own`'s items, as no item has just this set of types. None when an element is like none
/// of theirs, or the rest differs. With `keys` the pairs of its hash maps must have the same keys too.
fn mixed(given: roxmltree::Node, own: &[roxmltree::Node], refs: &HashMap<roxmltree::NodeId, usize>, keys: bool) -> Option<(usize, Mixed)> {
    let elements = |n: roxmltree::Node| n.children().filter(|c| c.is_element()).count();
    // each list that is not like `o`'s own: where it is in the item, and its place in `own_arrays`
    fn lists<'a, 'i>(g: roxmltree::Node<'a, 'i>, o: roxmltree::Node, refs: &HashMap<roxmltree::NodeId, usize>, keys: bool, path: &mut Vec<usize>, out: &mut Vec<(roxmltree::Node<'a, 'i>, Vec<usize>, usize)>) -> bool {
        if like(g, o) && (!keys || same_keys(g, o)) {
            return true;
        }
        let kids = |n: roxmltree::Node| n.children().filter(|c| c.is_element()).count();
        if !alike(g, o) || g.attribute("null") != o.attribute("null") || keys && !same_key(g, o) {
            return false;
        }
        if let Some(&i) = refs.get(&o.id()) {
            out.push((g, path.clone(), i));
            return kids(g) > 0 && kids(o) > 0 && g.children().filter(|c| c.is_element()).all(|c| c.has_attribute("type"));
        }
        g.attribute("n") == o.attribute("n")
            && kids(g) == kids(o)
            && g.children().filter(|c| c.is_element()).zip(o.children().filter(|c| c.is_element())).enumerate().all(|(k, (g, o))| {
                path.push(k);
                let ok = lists(g, o, refs, keys, path, out);
                path.pop();
                ok
            })
    }
    let (src, found) = (0..own.len()).rev().find_map(|j| {
        let mut out = Vec::new();
        lists(given, own[j], refs, keys, &mut Vec::new(), &mut out).then_some((j, out))
    })?;
    let mut all = Mixed::new();
    for (g, path, i) in found {
        // the same list of every item
        let peers: Vec<(roxmltree::Node, usize)> = own
            .iter()
            .filter_map(|&o| {
                let (mut a, mut b) = (own[src], o);
                for &k in &path {
                    (elements(a) == elements(b) && alike(a, b)).then_some(())?;
                    a = a.children().filter(|c| c.is_element()).nth(k)?;
                    b = b.children().filter(|c| c.is_element()).nth(k)?;
                }
                Some((b, *refs.get(&b.id()).filter(|_| alike(a, b))?))
            })
            .collect();
        let from = |c: roxmltree::Node| peers.iter().rev().find_map(|&(p, at)| p.children().filter(|k| k.is_element()).position(|k| like(c, k) && (!keys || same_keys(c, k))).map(|k| (at, k)));
        all.push((i, g.children().filter(|c| c.is_element()).map(from).collect::<Option<_>>()?));
    }
    Some((src, all))
}

/// `d` (`virt` bytes of virtual block) with copies of items of `a` (array `i` of `own_arrays`) put in
/// where `adds` says. What a copy points at is copied too (`Copies`), so a new item shares nothing with
/// the one it copies and its values can change apart.
fn grow(doc: &Doc, d: &[u8], virt: usize, a: &Arr, arrays: &[Option<Arr>], i: usize, adds: &[Added]) -> Result<(Vec<u8>, usize)> {
    let refd = |r: u64| ((r & 0xF_FFFF) as usize, (r >> 20 & 0xF_FFFF_FFFF) as usize);
    let (bi, off) = refd(a.refr);
    let &(_, at, _) = doc.blocks.get(bi.wrapping_sub(1)).context("an array's region is not in the resource")?;
    let base = at + off;
    ensure!(base + a.count * a.stride <= d.len(), "array past the end");
    let mut copies = Copies { doc, regions: std::collections::BTreeMap::new(), mixed: HashMap::new() };
    let mut new = Vec::new();
    for &Added { src: k, ref mixed, .. } in adds {
        copies.mixed.clear();
        for (to, from) in mixed {
            let list = |i: usize| arrays.get(i).and_then(Option::as_ref).filter(|a| matches!((a.ty, a.el.ty), (82 | 92, 7))).context("only a list of references can have elements of other items");
            let mut places = Vec::new();
            for &(i, k) in from {
                let l = list(i)?;
                let (_, p, _) = doc.reference(l.refr)?.context("an array's region is not in the resource")?;
                ensure!(k < l.count && p + l.count * l.stride <= d.len(), "array past the end");
                places.push(p + k * l.stride);
            }
            copies.mixed.insert(list(*to)?.at, places);
        }
        let mut item = d[base + k * a.stride..base + (k + 1) * a.stride].to_vec();
        copies.value(&a.el, &[], base + k * a.stride, &mut item, 0)?;
        new.push(item);
    }
    let (cur, v) = copies.put_in(d, virt)?;
    let doc2 = Doc::parse(&cur, v as u64)?.context("this PSIN file is not of the kind whose data converts")?;
    let a2 = own_lists(&doc2)?.0.into_iter().nth(i).flatten().context("the array, after its items' copies went in")?;
    ensure!(a2.count == a.count && a2.stride == a.stride, "the array changed while its items' copies went in");
    let (bi, off) = refd(a2.refr);
    let &(_, at, _) = doc2.blocks.get(bi.wrapping_sub(1)).context("an array's region is not in the resource")?;
    let old = &cur[at + off..at + off + a2.count * a2.stride];
    let (mut items, mut o, mut n) = (Vec::with_capacity(old.len() + new.len() * a.stride), 0, 0);
    for p in 0..a2.count + new.len() {
        if adds.get(n).is_some_and(|x| x.place == p) {
            items.extend_from_slice(&new[n]);
            n += 1;
        } else {
            items.extend_from_slice(&old[o * a.stride..(o + 1) * a.stride]);
            o += 1;
        }
    }
    place(&doc2, &cur, v, &a2, &items)
}

/// What is wrong with a schema (of a damaged file) that puts a member where its struct has no bytes.
const PAST: &str = "a member past the end of its struct";

/// Copies of what new items point at: structs, arrays and maps, and what they point at in turn. Each
/// region's copies go at its end in one `append`, which puts them at its length rounded up to `Doc::unit`.
struct Copies<'a> {
    doc: &'a Doc<'a>,
    regions: std::collections::BTreeMap<usize, Vec<u8>>,
    /// for an array of the item, by where its count and reference are: where each element of its copy is, in place of its own
    mixed: HashMap<usize, Vec<usize>>,
}

impl Copies<'_> {
    /// `d` (`virt` bytes of virtual block) with every region's copies at its end, and its new virtual size.
    fn put_in(self, d: &[u8], virt: usize) -> Result<(Vec<u8>, usize)> {
        let (mut cur, mut v) = (d.to_vec(), virt);
        for (bi, b) in self.regions {
            let doc = Doc::parse(&cur, v as u64)?.context("this PSIN file is not of the kind whose data converts")?;
            let want = doc.blocks.get(bi.wrapping_sub(1)).context("a region not in the resource")?.2.next_multiple_of(doc.unit(bi));
            let (c, nv, start, _) = append(&doc, &cur, v, bi, &b, doc.unit(bi))?;
            ensure!(start == want, "the copies went in at 0x{start:x} of region {bi}, not 0x{want:x}");
            (cur, v) = (c, nv);
        }
        Ok((cur, v))
    }

    /// `out`, which starts as the bytes of the value `m` at `at` (too few of them in a damaged file), pointed at copies of what it points at.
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
                        let at = self.put(r, b)?.to_le_bytes();
                        out.get_mut(..8).context(PAST)?.copy_from_slice(&at);
                    }
                }
            }
            80 => {
                let e = mems.get(m.refi as usize).filter(|e| e.name == 0x100).copied();
                if let Some((e, stride)) = e.and_then(|e| doc.stride(&e).map(|s| (e, s))) {
                    for k in 0..m.extra as usize {
                        self.value(&e, mems, at + k * stride, out.get_mut(k * stride..(k + 1) * stride).context(PAST)?, depth + 1)?;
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
                let other = self.mixed.get(&at).cloned();
                if let Some(n) = other.as_ref().map(Vec::len) {
                    // the count, and the room after it (`place`)
                    if m.ty == 82 {
                        let n = u16::try_from(n).context("an array of this kind holds at most 65,535 items")?.to_le_bytes();
                        out.get_mut(8..12).context(PAST)?.copy_from_slice(&[n, n].concat());
                    } else {
                        let n = (n as u32).to_le_bytes();
                        out.get_mut(..8).context(PAST)?.copy_from_slice(&[n, n].concat());
                    }
                }
                let places = other.unwrap_or_else(|| (0..count).map(|k| p + k * stride).collect());
                let mut b = Vec::with_capacity(places.len() * stride);
                for p in places {
                    let mut item = doc.d.get(p..p + stride).context("array past the end")?.to_vec();
                    self.value(&e, mems, p, &mut item, depth + 1)?;
                    b.extend_from_slice(&item);
                }
                let at = self.put(r, b)?.to_le_bytes();
                out.get_mut(ro..ro + 8).context(PAST)?.copy_from_slice(&at);
            }
            117 => {
                let r = doc.ref_at(at + 8)?;
                if r << 8 == 0 {
                    return Ok(());
                }
                // the whole table as it is, so every key keeps its slot; only what the values point at moves
                let h = doc.hash_map(m, mems, at)?.context("an item that holds a hash map (type 117) that does not decode cannot be copied")?;
                let (_, p, _) = doc.reference(r)?.context("a map without its groups")?;
                // `hash_map` checked that the groups are in the block
                let mut b = doc.d[p..p + doc.num(at, 4)? as usize * (16 + 16 * h.pair)].to_vec();
                for s in h.slots {
                    let v = s + h.voff;
                    self.value(&h.value, mems, v, &mut b[v - p..s + h.pair - p], depth + 1)?;
                }
                let at = self.put(r, b)?.to_le_bytes();
                out.get_mut(8..16).context(PAST)?.copy_from_slice(&at);
            }
            _ => {}
        }
        Ok(())
    }

    fn fields(&mut self, t: u32, at: usize, out: &mut [u8], depth: usize) -> Result<()> {
        let doc = self.doc;
        let (_, mems) = doc.structs.get(&t).context("struct not in the schema")?;
        for m in mems.iter().filter(|m| m.name != 0x100) {
            let o = m.off as usize;
            self.value(m, mems, at + o, out.get_mut(o..).context(PAST)?, depth + 1)?;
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
    let (mut out, nv, moved_to, (from, by)) = append(doc, d, virt, bi, items, doc.unit(bi))?;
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
/// `unit` from the region's start): the bytes, the new virtual size, where `extra` starts in the region,
/// and from where the old bytes moved and by how much. The block is padded for the game's memory once, after the
/// whole edit (`padded`). A PSIN file: `append_psin`.
fn append(doc: &Doc, d: &[u8], virt: usize, bi: usize, extra: &[u8], unit: usize) -> Result<(Vec<u8>, usize, usize, (usize, usize))> {
    if d.starts_with(b"PSIN") {
        return append_psin(doc, d, bi, extra, unit);
    }
    let &(_, at, len) = doc.blocks.get(bi.wrapping_sub(1)).context("a region not in the resource")?;
    let mut region = d[at..at + len].to_vec();
    // whole structures: the game steps through a region one structure at a time (0x144E95360), so a copy
    // put 16 bytes on, as before 0.9.7, was never constructed (V49: an added archetype's vtable stayed null)
    region.resize(len.next_multiple_of(unit), 0);
    let start = region.len();
    region.extend_from_slice(extra);
    ensure!(region.len() <= u32::MAX as usize, "a region would pass 4 GiB");
    let nv = (virt + region.len()).next_multiple_of(16);
    ensure!(nv <= 0x1000_0000, "the virtual block would pass 256 MiB, the most its pointers reach");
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

/// The PSO resource `d` after an edit that took its virtual block from `orig` to `virt` bytes, padded so that each
/// region put in is whole in one memory block, with no more of those than before (docs/FORMAT.md, Memory map): the
/// bytes and the new virtual size. The regions put in are the ones the table says start after the old end; all that
/// `append` adds, nested structs, arrays, maps and long texts too, is in one. The zeros go after the last of them, so none
/// moves and every pointer into the block stays right; one into the physical block counts from that block's own start.
fn padded(d: &[u8], orig: usize, virt: usize) -> Result<(Vec<u8>, usize)> {
    let doc = Doc::parse(d, virt as u64)?.context("not a PSO resource")?;
    let pieces: Vec<_> = doc.blocks.iter().filter(|b| (orig..virt).contains(&b.1)).map(|b| (b.1, b.1 + b.2)).collect();
    let nv = vicerpf_core::write::grown(orig, virt, &pieces);
    ensure!(nv <= 0x1000_0000, "the virtual block would pass 256 MiB, the most its pointers reach");
    let mut out = d[..virt].to_vec();
    out.resize(nv, 0);
    out.extend_from_slice(&d[virt..]);
    Ok((out, nv))
}

/// `append` for a PSIN file: block `bi` grows in place by `extra` (at a multiple of `unit` from its start; its
/// size counts no padding after it), and every byte after it (later blocks, then the other sections) moves on by the same amount. A
/// reference is a block number and an offset in its block, so none changes; the block's size in the
/// table and the PSIN section's length do. The checksum is the caller's (`grown`).
fn append_psin(doc: &Doc, d: &[u8], bi: usize, extra: &[u8], unit: usize) -> Result<(Vec<u8>, usize, usize, (usize, usize))> {
    ensure!(!doc.be, "a PSIN file of the older form (PMAP, PSCH) cannot get items");
    let &(_, at, len) = doc.blocks.get(bi.wrapping_sub(1)).context("a block not in the file")?;
    let sec = u32::from_be_bytes(rd(d, 4)?) as usize;
    ensure!(at + len <= sec && sec <= d.len(), "PSIN: the block is past its section");
    let mut block = d[at..at + len].to_vec();
    block.resize(len.next_multiple_of(unit), 0);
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

/// How an error names a value: its element and line, and the key of the pair it is in, as a pair added to a hash map moves
/// lines (`paired`).
fn where_in(x: &roxmltree::Document, n: roxmltree::Node) -> String {
    let key = n.ancestors().find_map(|a| a.attribute("key")).map(|k| format!(", key {k}")).unwrap_or_default();
    format!("<{}> (line {}{key})", n.tag_name().name(), x.text_pos_at(n.range().start).row)
}

/// `d` with the values of `x` put in, in place, but for new text too long for that (`lengthen`).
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
    let mut out = Out { xml: Some((format!("<{tn} type=\"{tn}\">\n"), &dict)), bare: true, leaves: Vec::new(), cost: 0, old: block.is_none(), #[cfg(test)] seen: Vec::new(), arrays: None, maps: Vec::new(), keys: Vec::new(), links: 0, texts: 0, reads: HashMap::new(), seek: None };
    doc.walk_struct(t, at, 0, &mut out)?;
    let (mut own, _) = out.xml.unwrap();
    own.push_str(&format!("</{tn}>\n"));
    let leaves = out.leaves;
    let old = if block.is_none() { " (XML whose root element has no `block` attribute is read as earlier builds wrote it: from the first block, maps as hex)" } else { "" };
    same_shape(x, x.root_element(), roxmltree::Document::parse(&own).context("the entry's own XML")?.root_element()).map_err(|e| anyhow::anyhow!("{e}{old}"))?;
    // a changed key would need another slot: say so, not take it as the old one
    let keys: Vec<roxmltree::Node> = x.descendants().filter(|n| n.has_attribute("key")).collect();
    ensure!(keys.len() == out.keys.len(), "the XML has {} keys of hash maps, the entry {}: convert the entry again", keys.len(), out.keys.len());
    for (n, k) in keys.iter().zip(&out.keys) {
        let text = n.attribute("key").unwrap();
        ensure!(doc.show_key(k, None) == text || doc.parse_key(text, k).is_ok_and(|b| b == d[k.at..k.at + k.len]), "line {}: the entry has the key {} here, not {text}: a pair's key cannot change (add a pair with new=\"1\" instead)", x.text_pos_at(n.range().start).row, doc.show_key(k, None));
    }
    let texts: Vec<(String, roxmltree::Node)> = x
        .descendants()
        .filter(|n| n.is_element() && !n.children().any(|c| c.is_element()) && !["n", "type", "null"].iter().any(|a| n.has_attribute(*a)))
        // all of it: a comment in it cuts it in parts
        .map(|n| (n.children().filter(|c| c.is_text()).filter_map(|c| c.text()).collect(), n))
        .collect();
    ensure!(texts.len() == leaves.len(), "the XML has {} values, the entry {}: only values can change, not array sizes or references{old}", texts.len(), leaves.len());
    let mut res = d.to_vec();
    let mut long = Vec::new();
    for ((text, node), l) in texts.iter().zip(&leaves) {
        if matches!(l.ty, 66 | 68) && doc.decoded(l.ty) {
            let to = &mut res[l.at..l.at + l.len];
            let at = || where_in(x, *node);
            let spaced = !text.contains('\n') && text.trim() != text && node.children().any(|c| c.is_comment());
            ensure!(!spaced, "{}: {text:?} has a comment, and a space at its start or end that may not be the text's: take the comment out", at());
            let hex = node.attribute("hex") == Some("1");
            let new = if l.ty == 66 { doc.new_pointed(text, hex, l.at) } else { doc.new_text(text, hex, &d[l.at..l.at + 16]) };
            match new.with_context(at)? {
                NewText::Same => {}
                NewText::Bytes(b) => to.copy_from_slice(&b),
                NewText::Long(bi, t) => long.push((l.at, bi, l.ty, t)),
            }
            continue;
        }
        // unchanged: the same text as written (names aside, or as builds before wrote it), or the same bytes
        if doc.show(l.at, l.ty, l.len, l.extra, None) == text.trim() || doc.shown_before(l).is_some_and(|s| s == text.trim()) {
            continue;
        }
        let at = || where_in(x, *node);
        let bytes = doc.parse_value(text, l).with_context(at)?;
        if bytes != d[l.at..l.at + l.len] {
            // a reference to text in the form of an earlier build (`BEFORE`), which `new_pointed` has not seen
            if l.ty == 66 && !doc.be && l.len >= 8 && bytes[..8] != d[l.at..l.at + 8] {
                doc.may_point(&bytes).with_context(at)?;
            }
            res[l.at..l.at + l.len].copy_from_slice(&bytes);
        }
    }
    let mut res = lengthen(res, virt as usize, long)?;
    // a resource has no CHKS
    if res != d && psin {
        checksum(&mut res);
    }
    Ok(res)
}

/// `d` with each text of `long` (where its value is, its block, its type, the text) in its block: at the block's end,
/// one right after the other as in the game's own files, each with a closing zero, and the value pointed at it. Characters
/// that are there already never change, as other values may point at them. Two values with the same text get one each: the
/// reader counts a text for every value that has it (`fits`), so the file grows by as much.
fn lengthen(mut d: Vec<u8>, virt: usize, mut long: Vec<(usize, usize, u8, String)>) -> Result<Vec<u8>> {
    let blocks: std::collections::BTreeSet<usize> = long.iter().map(|x| x.1).collect();
    let mut virt = virt;
    for bi in blocks {
        let doc = Doc::parse(&d, virt as u64)?.context("this PSIN file is not of the kind whose data converts")?;
        let &(_, p, n) = doc.blocks.get(bi.wrapping_sub(1)).context("a text's block is not in the file")?;
        // a text of type 66 has to come after a zero (`pointed`), which a block's last text may lack
        let mut chars = vec![0; (n > 0 && d[p + n - 1] != 0 && long.iter().any(|x| x.1 == bi && x.2 == 66)) as usize];
        let first = chars.len();
        for (.., t) in long.iter().filter(|x| x.1 == bi) {
            chars.extend_from_slice(t.as_bytes());
            chars.push(0);
        }
        let (mut out, nv, mut start, (from, by)) = append(&doc, &d, virt, bi, &chars, 1)?;
        start += first;
        for (at, b, ty, t) in &mut long {
            if *at >= from {
                *at += by;
            }
            if *b == bi {
                let (r, n) = ((start as u64) << 20 | bi as u64, t.len() as u16);
                start += t.len() + 1;
                if *ty == 66 {
                    // the top byte is not the reference's
                    out[*at..*at + 7].copy_from_slice(&r.to_le_bytes()[..7]);
                    continue;
                }
                out[*at..*at + 8].copy_from_slice(&r.to_le_bytes());
                out[*at + 8..*at + 10].copy_from_slice(&n.to_le_bytes());
                out[*at + 10..*at + 12].copy_from_slice(&(n + 1).to_le_bytes());
                out[*at + 12..*at + 16].copy_from_slice(&1u32.to_le_bytes());
            }
        }
        (d, virt) = (out, nv);
    }
    Ok(d)
}

/// That `given` (an element of `x`, as a modder edited it) has the names, array sizes, types and
/// elements of `own` (the entry's XML without names): a value is taken by its place, so a tag that is
/// not the member's, or a changed count or type, would be taken silently.
fn same_shape(x: &roxmltree::Document, given: roxmltree::Node, own: roxmltree::Node) -> Result<()> {
    // a tag or type as the entry's XML has it: `_0x` and the hash, or a name whose joaat is that hash
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b) || b.strip_prefix("_0x").and_then(|h| u32::from_str_radix(h, 16).ok()).is_some_and(|h| joaat(a) == h);
    let (g, o) = (given.tag_name().name(), own.tag_name().name());
    let at = || format!("<{g}> (line {})", x.text_pos_at(given.range().start).row);
    const ONLY: &str = "only values can change, not names, array sizes or types, but for items added to an array or a map (mark a new pair of a hash map new=\"1\"); convert the entry again to see it as it is";
    ensure!(same(g, o), "{}: the entry has <{o}> here; {ONLY}", at());
    match (given.attribute("type"), own.attribute("type")) {
        (Some(a), Some(b)) if same(a, b) => {}
        (None, None) => {}
        (a, b) => bail!("{}: type {}, the entry's is {}; {ONLY}", at(), a.unwrap_or("none"), b.unwrap_or("none")),
    }
    for a in ["n", "null"] {
        let (ga, oa) = (given.attribute(a), own.attribute(a));
        if ga == oa {
            continue;
        }
        // items added to an array (`grown`) with `n` left as it was
        let items = given.children().filter(|n| n.is_element()).count().to_string();
        ensure!(a != "n" || ga.is_none() || oa != Some(items.as_str()), "{}: n=\"{}\", but it holds {items} items: n is the number of items", at(), ga.unwrap_or(""));
        bail!("{}: {a}=\"{}\", the entry's is {}; {ONLY}", at(), ga.unwrap_or(""), oa.map_or("none".into(), |v| format!("\"{v}\"")));
    }
    let (gk, ok) = (given.children().filter(|n| n.is_element()), own.children().filter(|n| n.is_element()));
    let (gn, on) = (gk.clone().count(), ok.clone().count());
    ensure!(gn == on, "{} holds {gn} elements, the entry {on}; {ONLY}", at());
    gk.zip(ok).try_for_each(|(g, o)| same_shape(x, g, o))
}

/// Whether `given` has the shape `same_shape` checks of `own`, without its report (it is tried on many items).
fn like(given: roxmltree::Node, own: roxmltree::Node) -> bool {
    let (gk, ok) = (given.children().filter(|n| n.is_element()), own.children().filter(|n| n.is_element()));
    alike(given, own)
        && ["n", "null"].iter().all(|a| given.attribute(*a) == own.attribute(*a))
        && gk.clone().count() == ok.clone().count()
        && gk.zip(ok).all(|(g, o)| like(g, o))
}

/// Whether two elements that are `like` each other have the same keys in their hash maps, in the same order.
fn same_keys(given: roxmltree::Node, own: roxmltree::Node) -> bool {
    given.descendants().filter(|n| n.has_attribute("key")).zip(own.descendants().filter(|n| n.has_attribute("key"))).all(|(g, o)| same_key(g, o))
}

/// Whether both are a pair of one key, which the XML may give by its name, or neither is a pair.
fn same_key(given: roxmltree::Node, own: roxmltree::Node) -> bool {
    match (given.attribute("key"), own.attribute("key")) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) || b.strip_prefix("0x").and_then(|h| u32::from_str_radix(h, 16).ok()).is_some_and(|h| joaat(a) == h),
        (a, b) => a == b,
    }
}

/// Whether an element of the XML and one of the entry's own have the same name and type.
fn alike(given: roxmltree::Node, own: roxmltree::Node) -> bool {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b) || b.strip_prefix("_0x").and_then(|h| u32::from_str_radix(h, 16).ok()).is_some_and(|h| joaat(a) == h);
    same(given.tag_name().name(), own.tag_name().name()) && match (given.attribute("type"), own.attribute("type")) { (Some(a), Some(b)) => same(a, b), (a, b) => a == b }
}

/// Rewrites the CHKS section: { u32 BE file length, u32 BE checksum, 0x7A707070 }, the checksum being
/// joaat over signed bytes, seeded 0x3FAC7125, of the whole file with those two fields zeroed (the
/// reader 0x14407E700 checks it when asked to, hashing with 0x144DD1900).
pub(crate) fn checksum(d: &mut [u8]) {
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
pub(crate) mod tests {
    use super::*;
    use std::collections::BTreeMap;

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
    pub(crate) fn psin(blocks: &[(u32, Vec<u8>)], structs: &[(u32, u32, &[(u32, u32, u8, u16, u32)])], root: u64) -> Vec<u8> {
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

    /// `items` has what a search of the XML finds: the first of each value from an item up to the next one, also where that
    /// next item is inside the first.
    #[test]
    fn items_are_the_ones_in_the_xml() {
        let f = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        // an entity: a position, a list of two items (with a position of their own), its archetype after the list
        let entity = |p: [f32; 3], at: u64, n: u16, a: u32| {
            let mut b = f(&p);
            b.extend([0; 4]);
            b.extend(if n > 0 { 2u64 | at << 20 } else { 0 }.to_le_bytes());
            b.extend(n.to_le_bytes());
            b.extend(n.to_le_bytes());
            b.extend([0; 4]);
            b.extend(a.to_le_bytes());
            b.resize(0x30, 0);
            b
        };
        let list = [entity([1.5, -2.0, 3.25], 0, 2, 0xAA), entity([4.0, 5.0, 6.0], 0, 0, 0xBB), entity([7.0, 8.0, f32::NAN], 0x10, 1, 0xCC)].concat();
        let inner = [f(&[9.0, 9.5, 10.0, 0.0]), f(&[11.0, 12.0, 13.0, 0.0])].concat();
        let mut root = 1u64.to_le_bytes().to_vec();
        root.extend([3, 0, 3, 0, 0, 0, 0, 0]);
        let (pos, arch) = (joaat("position"), 0xA023_A02C);
        let ent: &[_] = &[(pos, 0, 50, 0, 0), (0x100, 0, 5, 0, 0x201), (0x61, 0x10, 82, 1, 0), (arch, 0x20, 74, 0, 0)];
        let ext: &[_] = &[(pos, 0, 50, 0, 0)];
        let top: &[_] = &[(0x100, 0, 5, 0, 0x200), (0x62, 0, 82, 0, 0)];
        let d = psin(&[(0x200, list), (0x201, inner), (0xC0, root)], &[(0x200, 0x30, ent), (0x201, 0x10, ext), (0xC0, 0x10, top)], 3);
        let known = |h: u32| (h == joaat("position")).then(|| "position".to_string());
        let both = [known as fn(u32) -> Option<String>, |_| None];
        for (i, names) in both.iter().enumerate() {
            let dict = Dict(names);
            let x = to_xml(&d, 0, &dict).unwrap().unwrap();
            let tag = |s: &str, t: &str| s.split_once(&format!("<{t}>")).map(|(_, r)| r[..r.find("</").unwrap()].to_string());
            let want: Vec<_> = x.split("<Item type=").skip(1).map(|s| [tag(s, "position"), tag(s, "_0xA023A02C")]).collect();
            assert_eq!(want.len(), 6, "{x}");
            assert_eq!(items(&d, 0, &dict, ["position", "_0xA023A02C"]).unwrap().unwrap(), want);
            // the first entity's archetype comes after its own list, so the list's last item has it
            let some = |t: &str| Some(t.to_string());
            let p = |t: &str| some(t).filter(|_| i == 0);
            assert_eq!(want[..3], [[p("1.5, -2, 3.25"), None], [p("9, 9.5, 10"), None], [p("11, 12, 13"), some("0x000000AA")]]);
        }
        // a file that to_xml refuses is refused in the same words
        let mut bad = d.clone();
        bad[0x40] = 9; // the first block's first bytes: a position, still fine
        assert!(items(&bad, 0, &Dict(&known), ["position", "x"]).is_ok());
        let cut = &d[..0x80];
        assert_eq!(items(cut, 0, &Dict(&known), ["position", "x"]).map_err(|e| format!("{e:#}")).map(|_| ()), to_xml(cut, 0, &Dict(&known)).map_err(|e| format!("{e:#}")).map(|_| ()));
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

    /// A hash map gets a pair (`<Item new="1" key="...">`) in the first free slot of its key's group, wherever its item is
    /// in the XML, with a struct of its own; the others keep theirs. A full group's key goes in the next group. A key the map
    /// has is refused. A pair that would fill it past 7/8 makes it larger, and each pair keeps its value.
    #[test]
    fn a_hash_map_gets_a_pair() {
        // two groups: group 0 holds 0x05 in its slot 0, group 1 holds 0x80 to 0x8E in slots 0 to 14
        let mut table = vec![0u8; 2 * 0x110];
        table[..16].fill(0x80);
        table[0x110..0x120].fill(0x80);
        let mut put = |g: usize, k: usize, key: u32, at: u64| {
            table[g * 0x110 + k] = (key & 0x7F) as u8;
            let s = g * 0x110 + 16 + k * 16;
            table[s..s + 4].copy_from_slice(&key.to_le_bytes());
            table[s + 8..s + 16].copy_from_slice(&(2u64 | (at * 8) << 20).to_le_bytes());
        };
        put(0, 0, 5, 0);
        (0..15).for_each(|k| put(1, k, 0x80 + k as u32, 1 + k as u64));
        let mut root = u32s(&[2, 16]);
        root.extend(1u64.to_le_bytes());
        let top: &[_] = &[(0x51, 0, 117, 0, 0x20001), (0x100, 0, 74, 0, 0), (0x100, 0, 7, 0, 0)];
        let value: &[_] = &[(0x52, 0, 21, 0, 0), (0x53, 4, 21, 0, 0)];
        let d = psin(&[(0x101, table), (0xA, u32s(&(0..32).collect::<Vec<_>>())), (0xC2, root)], &[(0xC2, 0x10, top), (0xA, 8, value)], 3);
        let none = |_: u32| None;
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        let i = x.find("    <Item key=\"0x00000005\">").unwrap();
        let j = i + x[i..].find("    </Item>\n").unwrap() + "    </Item>\n".len();
        let item = |key: &str, a: u32| x[i..j].replace("key=\"0x00000005\"", &format!("new=\"1\" key=\"{key}\"")).replace(">0<", &format!(">{a}<"));
        let end = x.rfind("  </_0x00000051>").unwrap();
        let at = |p: usize, t: &str| format!("{}{t}{}", &x[..p], &x[p..]);
        // at the end of the map, but its key is of group 0: after 0x05
        let g = apply(&d, 0, &at(end, &item("0x00000206", 77))).unwrap();
        let plain = |t: String| t.replace("new=\"1\" ", "");
        assert_eq!(to_xml(&g, 0, &Dict(&none)).unwrap().unwrap(), at(j, &plain(item("0x00000206", 77))));
        // one of each group, given in the other order; group 1 has one place left
        let g = apply(&d, 0, &at(i, &(item("0x000001FF", 9) + &item("0x00000007", 8)))).unwrap();
        let y = to_xml(&g, 0, &Dict(&none)).unwrap().unwrap();
        assert_eq!(y, format!("{}{}{}{}{}", &x[..j], plain(item("0x00000007", 8)), &x[j..end], plain(item("0x000001FF", 9)), &x[end..]));
        let mut c = g.clone();
        checksum(&mut c);
        assert_eq!(c, g, "the checksum holds");
        let e = |t: String| format!("{:#}", apply(&d, 0, &t).unwrap_err());
        assert!(e(at(end, &item("0x00000081", 1))).contains("has the key 0x00000081 already"));
        // group 1 has one place: the second key of it goes in group 0, after 0x05
        let g = apply(&d, 0, &at(end, &(item("0x000001FF", 1) + &item("0x000001FE", 2)))).unwrap();
        let y = to_xml(&g, 0, &Dict(&none)).unwrap().unwrap();
        assert_eq!(y, format!("{}{}{}{}{}", &x[..j], plain(item("0x000001FE", 2)), &x[j..end], plain(item("0x000001FF", 1)), &x[end..]));
        // 28 of the 32 places are the most
        let many = |n: u32| (0..n).map(|k| item(&format!("0x{:08X}", 0x200 + k), k + 40)).collect::<String>();
        assert_eq!(to_xml(&apply(&d, 0, &at(end, &many(12))).unwrap(), 0, &Dict(&none)).unwrap().unwrap().matches("<Item key=").count(), 28);
        // one more, or 40 more: the map gets twice the groups, and each pair keeps its value
        for n in [13u32, 40, 100] {
            let g = apply(&d, 0, &at(end, &many(n))).unwrap();
            let y = to_xml(&g, 0, &Dict(&none)).unwrap().unwrap();
            assert_eq!(y.matches("<Item key=").count(), 16 + n as usize);
            let one = |xml: &str, key: &str| {
                let i = xml.find(&format!("<Item key=\"{key}\">")).unwrap();
                xml[i..i + xml[i..].find("</Item>").unwrap()].to_string()
            };
            for key in ["0x00000005".to_string(), "0x00000080".into(), "0x0000008E".into()] {
                assert_eq!(one(&y, &key), one(&x, &key));
            }
            for k in 0..n {
                let key = format!("0x{:08X}", 0x200 + k);
                assert_eq!(one(&y, &key), one(&item(&key, k + 40).replace("new=\"1\" ", ""), &key));
            }
            // every pair is in the group its key puts it in, or a later one with room; the XML is the file's own
            let doc = Doc::parse(&g, 0).unwrap().unwrap();
            let m = own_all(&doc, false).unwrap().2.remove(0);
            let groups = doc.num(m.at, 4).unwrap() as usize;
            assert!(groups.is_power_of_two() && (16 + n as usize) * 8 <= groups * 16 * 7 && (16 + n as usize) * 16 > groups * 16 * 7, "{groups}");
            assert_eq!(doc.num(m.at + 4, 4).unwrap() as usize, 16 + n as usize);
            let table = doc.reference(doc.ref_at(m.at + 8).unwrap()).unwrap().unwrap().1;
            assert_eq!(table % 16, doc.blocks[0].1 % 16);
            for &s in &m.slots {
                let h = u32::from_le_bytes(g[s..s + 4].try_into().unwrap());
                let (at, home) = ((s - table) / 0x110, (h >> 7) as usize & (groups - 1));
                assert_eq!(g[table + at * 0x110 + (s - table - at * 0x110 - 16) / 16], (h & 0x7F) as u8);
                assert!((home..).take_while(|q| q & (groups - 1) != at).all(|q| (0..16).all(|k| g[table + (q & (groups - 1)) * 0x110 + k] != 0x80)));
            }
            assert_eq!(apply(&g, 0, &y).unwrap(), g);
        }
    }

    /// Two maps on one table: a pair in one would leave the other's count wrong, or its table empty.
    #[test]
    fn a_map_that_shares_its_table_gets_no_pair() {
        let mut table = vec![0u8; 0x110];
        table[..16].fill(0x80);
        table[0] = 5;
        table[16] = 5;
        table[24..32].copy_from_slice(&2u64.to_le_bytes());
        let made = |second: u64| {
            let mut root = u32s(&[1, 1]);
            root.extend(1u64.to_le_bytes());
            root.extend(u32s(&[1, 1]));
            root.extend(second.to_le_bytes());
            let top: &[_] = &[(0x51, 0, 117, 0, 0x20001), (0x100, 0, 74, 0, 0), (0x100, 0, 7, 0, 0), (0x54, 0x10, 117, 0, 0x50004), (0x100, 0, 74, 0, 0), (0x100, 0, 7, 0, 0)];
            let value: &[_] = &[(0x52, 0, 21, 0, 0)];
            psin(&[(0x101, table.clone()), (0xA, u32s(&[70, 71])), (0xC2, root), (0x101, table.clone())], &[(0xC2, 0x20, top), (0xA, 4, value)], 3)
        };
        let none = |_: u32| None;
        let add = |d: &[u8]| {
            let x = to_xml(d, 0, &Dict(&none)).unwrap().unwrap();
            assert_eq!(x.matches("key=\"0x00000005\"").count(), 2, "{x}");
            let i = x.find("    <Item key=").unwrap();
            let item = x[i..i + x[i..].find("    </Item>\n").unwrap() + 12].replace("key=\"0x00000005\"", "new=\"1\" key=\"0x00000006\"");
            apply(d, 0, &format!("{}{item}{}", &x[..i], &x[i..]))
        };
        let e = format!("{:#}", add(&made(1)).unwrap_err());
        assert!(e.contains("another map of the entry has the same table"), "{e}");
        let y = to_xml(&add(&made(4)).unwrap(), 0, &Dict(&none)).unwrap().unwrap();
        assert_eq!(y.matches("key=\"0x00000005\"").count() + y.matches("key=\"0x00000006\"").count(), 3);
    }

    /// A copied item gets a hash map of its own: the same keys in the same slots, and values that change apart, both where
    /// they are in the pairs and where the pairs point at them. A map that stays hex is refused.
    #[test]
    fn a_copied_item_gets_its_own_hash_map() {
        let step = 16 + 16 * 16;
        // a map of values pointed at, two groups: 0x05 in the first and 0x81 in the second
        let mut table = vec![0u8; 2 * step];
        for (g, key, at) in [(0, 5u32, 0u64), (1, 0x81, 8)] {
            table[g * step..g * step + 16].fill(0x80);
            table[g * step + 3] = (key & 0x7F) as u8;
            let s = g * step + 16 + 3 * 16;
            table[s..s + 4].copy_from_slice(&key.to_le_bytes());
            table[s + 8..s + 16].copy_from_slice(&(3u64 | at << 20).to_le_bytes());
        }
        // a map with its values in the pairs, one group: 0x07
        let mut flat = vec![0u8; 16 + 16 * 8];
        flat[..16].fill(0x80);
        flat[0] = 7;
        flat[16..24].copy_from_slice(&u32s(&[7, 70]));
        let map = |groups: u32, count: u32, bi: u64| [u32s(&[groups, count]), bi.to_le_bytes().to_vec()].concat();
        let item = [map(2, 2, 1), map(1, 1, 2)].concat();
        let root = [u32s(&[1, 1]), 4u64.to_le_bytes().to_vec()].concat();
        let top: &[_] = &[(0x50, 0, 92, 1, 0), (0x100, 0, 5, 0, 0xD0)];
        let it: &[_] = &[(0x51, 0, 117, 0, 0x30002), (0x52, 16, 117, 0, 0x40002), (0x100, 0, 74, 0, 0), (0x100, 0, 7, 0, 0), (0x100, 0, 5, 0, 0xB2)];
        let value: &[_] = &[(0x53, 0, 21, 0, 0), (0x54, 4, 21, 0, 0)];
        let group: &[_] = &[(0x93C4_95AF, 16, 80, 1, 16), (0x100, 0, 5, 0, 0xB1)];
        let one: &[_] = &[(0x6098_A50E, 0, 74, 0, 0), (0x063F_A3F2, 4, 5, 0, 0xB2)];
        let build = |table: Vec<u8>| {
            let structs: &[_] = &[(0xC2, 0x10, top), (0xD0, 32, it), (0xA, 8, value), (0xB0, 16 + 16 * 8, group), (0xB1, 8, one), (0xB2, 4, &[(0x55, 0, 21, 0, 0)])];
            psin(&[(0x101, table), (0xB0, flat.clone()), (0xA, u32s(&[11, 12, 21, 22])), (0xD0, item.clone()), (0xC2, root.clone())], structs, 5)
        };
        let d = build(table.clone());
        let none = |_: u32| None;
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        assert!(!x.contains("hex=") && x.contains(">70<") && x.contains(">22<"), "{x}");
        let (i, j) = (x.find("    <Item type=").unwrap(), x.rfind("  </_0x00000050>").unwrap());
        let own = x[i..j].replace(">70<", ">71<").replace(">22<", ">23<");
        let add = |t: &str| format!("{}{}{}", x[..j].replacen("n=\"1\"", "n=\"2\"", 1), t.replacen("<Item ", "<Item new=\"1\" ", 1), &x[j..]);
        let g = apply(&d, 0, &add(&own)).unwrap();
        let y = to_xml(&g, 0, &Dict(&none)).unwrap().unwrap();
        assert_eq!(y, format!("{}{own}{}", &x[..j], &x[j..]).replace("n=\"1\"", "n=\"2\""));
        // and the first one's values change without the copy's
        let z = y.replacen(">11<", ">99<", 1).replacen(">70<", ">98<", 1);
        assert_eq!(to_xml(&apply(&g, 0, &z).unwrap(), 0, &Dict(&none)).unwrap().unwrap(), z);
        // a control byte that is not its key's
        table[3] = 6;
        let d = build(table);
        let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        let (i, j) = (x.find("    <Item type=").unwrap(), x.rfind("  </_0x00000050>").unwrap());
        let e = format!("{:#}", apply(&d, 0, &format!("{}{}{}", x[..j].replacen("n=\"1\"", "n=\"2\"", 1), x[i..j].replacen("<Item ", "<Item new=\"1\" ", 1), &x[j..])).unwrap_err());
        assert!(e.contains("does not decode cannot be copied"), "{e}");
    }

    /// A file whose root is one hash map with keys of the type `kt` and values that are a struct of one number, in the pairs
    /// themselves; its form is in the schema. `at` is each pair's group, slot, key and value.
    fn a_map(kt: u8, pair: usize, voff: usize, groups: usize, at: &[(usize, usize, u64, u32)]) -> Vec<u8> {
        a_map_in(false, kt, pair, voff, groups, at).0
    }

    /// `a_map`, as a PSO resource when `res`, and its virtual size.
    fn a_map_in(res: bool, kt: u8, pair: usize, voff: usize, groups: usize, at: &[(usize, usize, u64, u32)]) -> (Vec<u8>, u64) {
        let step = 16 + 16 * pair;
        let mut table = vec![0u8; groups * step];
        (0..groups).for_each(|g| table[g * step..g * step + 16].fill(0x80));
        for &(g, i, key, v) in at {
            table[g * step + i] = (key_hash(kt, key) & 0x7F) as u8;
            let s = g * step + 16 + i * pair;
            let n = key_len(kt).unwrap();
            table[s..s + n].copy_from_slice(&key.to_le_bytes()[..n]);
            table[s + voff..s + voff + 4].copy_from_slice(&v.to_le_bytes());
        }
        let mut root = u32s(&[groups as u32, at.len() as u32]);
        root.extend((!at.is_empty() as u64).to_le_bytes());
        let top: &[_] = &[(0x51, 0, 117, 0, 0x20001), (0x100, 0, kt, 0, 0), (0x100, 0, 5, 0, 0xA)];
        let group: &[_] = &[(0x93C4_95AF, 16, 80, 1, 16), (0x100, 0, 5, 0, 0xB1)];
        let one: &[_] = &[(0x6098_A50E, 0, kt, 0, 0), (0x063F_A3F2, voff as u32, 5, 0, 0xA)];
        let structs = [(0xC2, 0x10, top), (0xB0, step as u32, group), (0xB1, pair as u32, one), (0xA, 4, &[(0x52, 0, 21, 0, 0)][..])];
        if res {
            return resource::tests::resource(&structs, (0xE1, &[]), &[(0xB0, table), (0xC2, root)], 2);
        }
        let d = if at.is_empty() { psin(&[(0xC2, vec![0; 16])], &structs, 1) } else { psin(&[(0xB0, table), (0xC2, root)], &structs, 2) };
        (d, 0)
    }

    fn plain_xml(d: &[u8]) -> String {
        to_xml(d, 0, &Dict(&|_| None)).unwrap().unwrap()
    }

    /// Number keys are placed by MurmurHash3's last step (the values are its own, of 1), and every kind of key is shown, takes a
    /// changed value and gets a pair, in a map whose values are in its pairs.
    #[test]
    fn hash_maps_of_every_key_get_pairs() {
        assert_eq!((key_hash(21, 1), key_hash(22, 1), key_hash(74, 1)), (0x514E_28B7, 0xB456_BCFC_34C2_CB2C, 1));
        for (kt, pair, voff, new) in [(17u8, 8, 4, "7"), (19, 8, 4, "7"), (20, 8, 4, "-7"), (21, 8, 4, "7"), (22, 16, 8, "-7"), (23, 16, 8, "7"), (74, 12, 8, "0x00000007"), (79, 16, 8, "0x0123456789ABCDEF")] {
            let at = |k: u64| (key_hash(kt, k) >> 7 & 1) as usize;
            let d = a_map(kt, pair, voff, 2, &[(at(1), 0, 1, 11), (at(2), 1, 2, 22)]);
            let x = plain_xml(&d);
            assert!(x.matches("<Item key=").count() == 2 && !x.contains("hex="), "{kt}: {x}");
            assert_eq!(apply(&d, 0, &x).unwrap(), d);
            let y = x.replace(">22<", ">23<");
            assert_eq!(plain_xml(&apply(&d, 0, &y).unwrap()), y);
            // a pair more: a copy of the first with another key and value
            let i = x.find("    <Item key=").unwrap();
            let j = i + x[i..].find("    </Item>\n").unwrap() + "    </Item>\n".len();
            let was = x[i..].split('"').nth(1).unwrap();
            let item = x[i..j].replace(&format!("key=\"{was}\""), &format!("new=\"1\" key=\"{new}\"")).replace(">11<", ">33<").replace(">22<", ">33<");
            let g = apply(&d, 0, &format!("{}{item}{}", &x[..j], &x[j..])).unwrap_or_else(|e| panic!("{kt}: {e:#}"));
            let z = plain_xml(&g);
            assert!(z.matches("<Item key=").count() == 3 && z.contains(&format!("key=\"{new}\"")) && z.contains(">33<"), "{kt}: {z}");
            assert_eq!(z.replacen(&item.replace("new=\"1\" ", ""), "", 1), x, "{kt}: the others are as they were");
            let e = format!("{:#}", apply(&d, 0, &x.replacen(&format!("key=\"{was}\""), &format!("key=\"{new}\""), 1)).unwrap_err());
            assert!(e.contains("a pair's key cannot change"), "{kt}: {e}");
        }
    }

    /// A map of one group with 14 pairs, the most it holds, gets a second group for one more, for every kind of key and in
    /// both kinds of file: each old pair is as it was. What is wrong with the new pair is said with its key.
    #[test]
    fn full_hash_maps_of_every_key_grow() {
        for (kt, pair, voff, new) in [(17u8, 8, 4, "7"), (19, 8, 4, "7"), (20, 8, 4, "-7"), (21, 8, 4, "7"), (22, 16, 8, "-7"), (23, 16, 8, "7"), (74, 12, 8, "0x00000007"), (79, 16, 8, "0x0123456789ABCDEF")] {
            let at: Vec<_> = (0..14).map(|i| (0, i, 100 + i as u64, 1000 + i as u32)).collect();
            for res in [false, true] {
                let (d, virt) = a_map_in(res, kt, pair, voff, 1, &at);
                let xml = |d: &[u8], virt: u64| to_xml(d, virt, &Dict(&|_| None)).unwrap().unwrap();
                let items = |x: &str| {
                    let mut v: Vec<String> = x.split("    <Item key=").skip(1).map(|t| t[..t.find("    </Item>").unwrap()].to_string()).collect();
                    v.sort();
                    v
                };
                let x = xml(&d, virt);
                assert_eq!(items(&x).len(), 14, "{kt} {res}: {x}");
                let i = x.find("    <Item key=").unwrap();
                let j = i + x[i..].find("    </Item>\n").unwrap() + "    </Item>\n".len();
                let was = x[i..].split('"').nth(1).unwrap();
                let item = x[i..j].replace(&format!("key=\"{was}\""), &format!("new=\"1\" key=\"{new}\"")).replace(">1000<", ">33<");
                let with = |item: &str| format!("{}{item}{}", &x[..i], &x[i..]);
                let g = apply(&d, virt, &with(&item)).unwrap_or_else(|e| panic!("{kt} {res}: {e:#}"));
                let gv = if res { virt + (g.len() - d.len()) as u64 } else { 0 };
                let z = xml(&g, gv);
                let mut want = items(&x);
                want.extend(items(&item.replace("new=\"1\" ", "")));
                want.sort();
                assert_eq!(items(&z), want, "{kt} {res}");
                let doc = Doc::parse(&g, gv).unwrap().unwrap();
                assert_eq!(doc.num(own_all(&doc, false).unwrap().2[0].at, 4).unwrap(), 2, "{kt} {res}: two groups");
                assert_eq!(apply(&g, gv, &z).unwrap(), g);
                // the lines are the file's own where the key is wrong, and the key is named where a value is
                let line = x[..i].matches('\n').count() + 1;
                let e = format!("{:#}", apply(&d, virt, &with(&item.replace(new, was))).unwrap_err());
                assert!(e.contains(&format!("line {line}: the map has the key {was} already")), "{kt} {res}: {e}");
                let e = format!("{:#}", apply(&d, virt, &with(&item.replace(">33<", ">x<"))).unwrap_err());
                assert!(e.contains(&format!("key {new})")), "{kt} {res}: {e}");
            }
        }
    }

    /// A map whose value is that same map, and an array whose element is that same array, stop with an error.
    #[test]
    fn a_map_or_array_in_itself_is_refused() {
        let step = 16 + 16 * 24;
        let mut table = vec![0u8; step];
        table[..16].fill(0x80);
        table[0] = 0;
        // slot 0: key 0, then a map: one group, one pair, block 1, which is this table
        table[16 + 8..16 + 24].copy_from_slice(&[u32s(&[1, 1]), 1u64.to_le_bytes().to_vec()].concat());
        table.resize(100_000, 0);
        let mut root = u32s(&[1, 1]);
        root.extend(1u64.to_le_bytes());
        let top: &[_] = &[(0x51, 0, 117, 0, 0x20001), (0x100, 0, 74, 0, 0), (0x100, 0, 117, 0, 0x20001)];
        let group: &[_] = &[(0x93C4_95AF, 16, 80, 1, 16), (0x100, 0, 5, 0, 0xB1)];
        let one: &[_] = &[(0x6098_A50E, 0, 74, 0, 0), (0x063F_A3F2, 8, 117, 0, 0x20001)];
        let d = psin(&[(0xB0, table), (0xC2, root)], &[(0xC2, 0x10, top), (0xB0, step as u32, group), (0xB1, 24, one)], 2);
        let e = format!("{:#}", to_xml(&d, 0, &Dict(&|_| None)).unwrap_err());
        assert!(e.contains("nested too deep"), "{e}");
        // an array (82: reference, count) of one array, which is itself
        let mut a = 1u64.to_le_bytes().to_vec();
        a.extend(1u64.to_le_bytes());
        let root = a.clone();
        a.resize(100_000, 0);
        let top: &[_] = &[(0x51, 0, 82, 1, 0), (0x100, 0, 82, 1, 0)];
        let d = psin(&[(0xB0, a), (0xC2, root)], &[(0xC2, 0x10, top)], 2);
        let e = format!("{:#}", to_xml(&d, 0, &Dict(&|_| None)).unwrap_err());
        assert!(e.contains("nested too deep"), "{e}");
    }

    /// A pair past the last group is in the first one; one a group with room comes before is not where the game looks, so
    /// that map stays hex.
    #[test]
    fn a_hash_map_goes_round() {
        // sixteen keys of group 1 fill it; the next is in group 0
        let full = |n: usize| (0..n).map(|k| (1, k, 0x80 + k as u64, k as u32)).collect::<Vec<_>>();
        let mut at = full(16);
        at.push((0, 0, 0x90 + 0x100, 99));
        assert_eq!(plain_xml(&a_map(74, 12, 8, 2, &at)).matches("<Item key=").count(), 17);
        let mut at = full(15);
        at.push((0, 0, 0x90 + 0x100, 99));
        assert!(plain_xml(&a_map(74, 12, 8, 2, &at)).contains("<_0x00000051 hex=\"1\">"));
    }

    /// An empty map says so, and XML of builds up to 0.9.9, which showed it as hex, still applies.
    #[test]
    fn an_empty_hash_map_and_its_old_xml() {
        let d = a_map(74, 12, 8, 2, &[]);
        let x = plain_xml(&d);
        assert!(x.contains("<_0x00000051 n=\"0\" />"), "{x}");
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        BEFORE.set(2);
        let old = plain_xml(&d);
        BEFORE.set(0);
        assert!(old.contains("<_0x00000051 hex=\"1\">"), "{old}");
        assert_eq!(apply(&d, 0, &old).unwrap(), d);
    }

    /// The package's hash maps (VICERPF_GAME_DIR, one entry in 23) keep each key where `paired` puts one: in its group, or the
    /// next with room when that is full, its slots taken from the first on, the groups a power of two, 7/8 full at most.
    #[test]
    #[ignore]
    fn the_games_hash_maps_keep_their_keys_in_place() {
        use rayon::prelude::*;
        let Some((dir, ctx)) = crate::tests::game() else { return };
        // a sample of the entries: maps, pairs, maps whose slots skip one, groups not a power of two, pairs past a group with
        // room, maps over 7/8 full
        let mut n = [0usize; 6];
        for a in ctx.archives(&dir).unwrap() {
            let got: Vec<[usize; 6]> = a.entries.par_iter().filter(|e| !a.is_archive(e) && e.size < 64 << 20 && e.name % 23 == 0).filter_map(|e| {
                let b = a.read(&ctx.exe, e).ok()?;
                let doc = Doc::parse(&b, e.virt).ok()??;
                let mut n = [0; 6];
                for m in own_all(&doc, false).ok()?.2 {
                    let groups = doc.num(m.at, 4).unwrap() as usize;
                    let (_, t, _) = doc.reference(doc.ref_at(m.at + 8).unwrap()).unwrap().unwrap();
                    let step = 16 + 16 * m.pair;
                    n[0] += 1;
                    n[1] += m.slots.len();
                    n[2] += (0..groups).any(|g| (1..16).any(|k| b[t + g * step + k] != 0x80 && b[t + g * step + k - 1] == 0x80)) as usize;
                    n[3] += !groups.is_power_of_two() as usize;
                    let full = |g: usize| (0..16).all(|k| b[t + g * step + k] != 0x80);
                    for &s in &m.slots {
                        let (at, home) = ((s - t) / step, (key_hash(m.key.ty, doc.num(s, m.klen).unwrap()) >> 7) as usize % groups);
                        n[4] += (0..groups).map(|i| (home + i) % groups).take_while(|&g| g != at).any(|g| !full(g)) as usize;
                    }
                    n[5] += (m.slots.len() * 8 > groups * 16 * 7) as usize;
                }
                Some(n)
            }).collect();
            got.iter().for_each(|g| (0..6).for_each(|i| n[i] += g[i]));
        }
        println!("maps: {n:?}");
        assert!(n[0] > 1000 && n[2..] == [0; 4], "{n:?}");
    }

    /// The mount table (VICERPF_GAME_DIR: appdata0.rpf/install.dat) comes back byte for byte from its own XML, and takes a
    /// new row: a copy of core_licenses' pack row under another key, in its place, every other row as it was.
    #[test]
    #[ignore]
    fn the_mount_table_gets_a_row() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (a, e) = ctx.open(&format!("{}/appdata0.rpf/install.dat", dir.to_string_lossy().replace('\\', "/"))).unwrap();
        let d = a.read(&ctx.exe, &e.unwrap()).unwrap();
        let none = |_: u32| None;
        let xml = |d: &[u8]| to_xml(d, 0, &Dict(&none)).unwrap().unwrap();
        let x = xml(&d);
        assert_eq!(apply(&d, 0, &x).unwrap(), d, "unchanged, byte for byte");
        let i = x.find("    <Item key=\"0x3F79597D\">").unwrap();
        let j = i + x[i..].find("\n    </Item>\n").unwrap() + "\n    </Item>\n".len();
        // 0x80: group 1, which has 6 of its 16 places taken
        let row = x[i..j].replace("0x3F79597D", "0x00000080").replace("0xC296A70A", "0x00000076");
        let g = apply(&d, 0, &format!("{}{}{}", &x[..j], row.replace("<Item key", "<Item new=\"1\" key"), &x[j..])).unwrap();
        let y = xml(&g);
        assert_eq!(y.matches(&row).count(), 1);
        assert_eq!(y.replacen(&row, "", 1), x);
        assert_eq!(apply(&g, 0, &y).unwrap(), g);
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

    /// A patch's `add` into a sorted map puts each new key at its place, also on top of another mod's
    /// add; a key the map has is refused.
    #[test]
    fn a_patch_adds_to_a_sorted_map_in_order() {
        let mut root = 5u32.to_le_bytes().to_vec();
        root.extend([0; 4]);
        root.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        root.extend(1u64.to_le_bytes());
        root.extend([2, 0, 2, 0, 0, 0, 0, 0]);
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x62, 8, 113, 0, 0x30002), (0x100, 0, 74, 0, 0), (0x100, 0, 74, 0, 0)];
        let pair: &[_] = &[(0x31, 0, 74, 0, 0), (0x32, 4, 74, 0, 0)];
        let d = psin(&[(0x101, u32s(&[0x21, 0x22, 0x71, 0x72])), (0xC1, root)], &[(0xC1, 0x20, top), (0x101, 8, pair)], 2);
        let dir = std::env::temp_dir().join(format!("vicerpf-sortedmap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let add = |base: &[u8], n: &str, keys: &[u32]| {
            let item = |k: &u32| format!("<Item type=\"_0x00000101\"><_0x00000031>0x{k:08X}</_0x00000031><_0x00000032>0x00000001</_0x00000032></Item>");
            let f = dir.join(n);
            std::fs::write(&f, serde_json::json!({"patches": [{"xpath": "/*/_0x00000062", "add": keys.iter().map(item).collect::<String>()}]}).to_string()).unwrap();
            crate::patch::apply(&f, base, base.to_vec(), 0, "m.zmt").map(|x| x.0)
        };
        let keys = |b: &[u8]| -> Vec<String> {
            let x = to_xml(b, 0, &Dict(&|_| None)).unwrap().unwrap();
            x.lines().filter_map(|l| l.trim().strip_prefix("<_0x00000031>0x").map(|k| k[..8].to_string())).collect()
        };
        let a = add(&d, "a.patch.json", &[0x91, 0x11, 0x51]).unwrap();
        assert_eq!(keys(&a), ["00000011", "00000021", "00000051", "00000071", "00000091"]);
        let b = add(&a, "b.patch.json", &[0x31]).unwrap();
        assert_eq!(keys(&b), ["00000011", "00000021", "00000031", "00000051", "00000071", "00000091"]);
        let e = format!("{:#}", add(&d, "c.patch.json", &[0x71]).unwrap_err());
        assert!(e.contains("has the key 0x00000071 already"), "{e}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file with one sorted map: its keys are of type `ty`, `len` bytes each, and each item's value is its number
    /// (from 0xA0) as a hash.
    fn sorted_map(ty: u8, len: u32, keys: &[u64]) -> Vec<u8> {
        let pairs: Vec<u8> = keys.iter().zip(0xA0u32..).flat_map(|(k, i)| [&k.to_le_bytes()[..len as usize], &i.to_le_bytes(), &[0; 4][..len as usize % 8]].concat()).collect();
        let size = (pairs.len() / keys.len()) as u32;
        let mut root = [0u8; 8].to_vec();
        root.extend(1u64.to_le_bytes());
        root.extend([keys.len() as u8, 0, keys.len() as u8, 0, 0, 0, 0, 0]);
        let top: &[_] = &[(0x62, 0, 113, 0, 0x20001), (0x100, 0, 74, 0, 0), (0x100, 0, 74, 0, 0)];
        psin(&[(0x101, pairs), (0xC1, root)], &[(0xC1, 0x18, top), (0x101, size, &[(0x31, 0, ty, 0, 0), (0x32, len, 74, 0, 0)])], 2)
    }

    /// `d` with the patch `ops` on it, and its XML on one line.
    fn patched(name: &str, d: &[u8], ops: serde_json::Value) -> Result<String> {
        let f = std::env::temp_dir().join(format!("vicerpf-{name}-{}.json", std::process::id()));
        std::fs::write(&f, serde_json::json!({ "patches": ops }).to_string()).unwrap();
        let got = crate::patch::apply(&f, d, d.to_vec(), 0, "m.zmt");
        let _ = std::fs::remove_file(&f);
        Ok(to_xml(&got?.0, 0, &Dict(&|_| None))?.unwrap().lines().map(str::trim).collect())
    }

    /// An added key goes to its place whatever its type is: 64-bit hashes shown as bytes, enums in signed or unsigned
    /// order, a name of digits. After the equal ones where a key repeats already, and refused where none does.
    #[test]
    fn a_patch_adds_to_maps_with_other_keys() {
        let add = |ty: u8, len: u32, had: &[u64], new: &str| -> Result<Vec<String>> {
            let item = format!("<Item type=\"_0x00000101\"><_0x00000031>{new}</_0x00000031><_0x00000032>0x000000FF</_0x00000032></Item>");
            let x = patched(&format!("keys{ty}"), &sorted_map(ty, len, had), serde_json::json!([{"xpath": "/*/_0x00000062", "add": item}]))?;
            Ok(x.split("<_0x00000031").skip(1).map(|s| {
                let (k, rest) = s[s.find('>').unwrap() + 1..].split_once('<').unwrap();
                format!("{k}{}", if rest.contains(">0x000000FF<") { " new" } else { "" })
            }).collect())
        };
        let digits = joaat("100");
        for (what, ty, len, had, new, want) in [
            ("bytes of a 64-bit hash", 79, 8, vec![1, 0x200], "1000000000000000", vec!["0100000000000000", "1000000000000000 new", "0002000000000000"]),
            ("an enum of hashes", 98, 4, vec![0x1000_0000, 0x9000_0000], "1342177280", vec!["268435456", "1342177280 new", "-1879048192"]),
            ("an enum of hashes, past them", 98, 4, vec![0x1000_0000, 0x9000_0000], "-1342177280", vec!["268435456", "-1879048192", "-1342177280 new"]),
            ("a signed enum", 98, 4, vec![0xFFFF_FFFB, 3], "-1", vec!["-5", "-1 new", "3"]),
            ("an enum that fits both ways, a small number", 98, 4, vec![5], "-1", vec!["-1 new", "5"]),
            ("an enum that fits both ways, a hash", 98, 4, vec![5], "-1879048192", vec!["5", "-1879048192 new"]),
            ("signed numbers", 20, 4, vec![0xFFFF_FFFB, 3], "-1", vec!["-5", "-1 new", "3"]),
            ("a repeated key", 23, 8, vec![4, 4, 9], "4", vec!["4", "4", "4 new", "9"]),
            ("among repeated keys", 23, 8, vec![4, 4, 9], "7", vec!["4", "4", "7 new", "9"]),
            ("no order", 21, 4, vec![9, 4], "7", vec!["9", "4", "7 new"]),
        ] {
            assert_eq!(add(ty, len, &had, new).unwrap(), want, "{what}");
        }
        // a hash with no 0x is a name, digits too
        let (low, high) = (digits as u64 - 1, digits as u64 + 1);
        assert_eq!(add(74, 4, &[low, high], "100").unwrap(), [format!("0x{low:08X}"), format!("0x{digits:08X} new"), format!("0x{high:08X}")]);
        for (ty, had, new) in [(21, 4, "4"), (74, digits as u64, "100")] {
            let e = format!("{:#}", add(ty, 4, &[had, had + 9], new).unwrap_err());
            assert!(e.contains(&format!("has the key {new} already")), "{e}");
        }
        let names = MapKey { ty: 98, be: false, values: vec![(-7, joaat("seven"))] };
        assert_eq!((names.read("seven"), names.read("-7"), names.read("eight")), (Some(-7), Some(-7), None));
        assert_eq!(MapKey { ty: 79, be: true, values: Vec::new() }.read("0000000000000010"), Some(16));
    }

    /// A sorted map whose items hold arrays of their own, of different lengths: an item added in the middle brings its
    /// own array and the others keep theirs, also when the same patch takes items out or changes them.
    #[test]
    fn a_patch_adds_to_a_sorted_map_of_arrays() {
        let rec: &[_] = &[(0x31, 0, 74, 0, 0), (0x32, 8, 82, 2, 0), (0x100, 0, 74, 0, 0)];
        let top: &[_] = &[(0x62, 0, 113, 0, 0x20001), (0x100, 0, 74, 0, 0), (0x100, 0, 74, 0, 0)];
        let make = |items: &[(u32, u64, u8)]| {
            let mut recs = Vec::new();
            for &(k, off, n) in items {
                recs.extend(u32s(&[k, 0]));
                recs.extend((2u64 | off << 20).to_le_bytes());
                recs.extend([n, 0, n, 0, 0, 0, 0, 0]);
            }
            let mut root = [0u8; 8].to_vec();
            root.extend(1u64.to_le_bytes());
            root.extend([items.len() as u8, 0, items.len() as u8, 0, 0, 0, 0, 0]);
            psin(&[(0xA1, recs), (0x4A, u32s(&[1, 2, 3, 4])), (0xC1, root)], &[(0xA1, 0x18, rec), (0xC1, 0x18, top)], 3)
        };
        let item = |k: u32, v: &[u32]| format!("<Item type=\"_0x000000A1\"><_0x00000031>0x{k:08X}</_0x00000031><_0x00000032 n=\"{}\">{}</_0x00000032></Item>", v.len(), v.iter().map(|v| format!("<Item>0x{v:08X}</Item>")).collect::<String>());
        let two = make(&[(0x21, 0, 1), (0x71, 4, 2)]); // 21[1], 71[2 3]
        let three = make(&[(0x21, 0, 1), (0x71, 4, 3)]); // 21[1], 71[2 3 4]
        let short = make(&[(0x21, 0, 1), (0x71, 4, 1)]); // 21[1], 71[2]
        let map = "/*/_0x00000062";
        let (first, second) = (format!("{map}/Item[1]"), format!("{map}/Item[2]"));
        let inner = format!("{second}/_0x00000032");
        let add = |k: u32, v: &[u32]| serde_json::json!({"xpath": map, "add": item(k, v)});
        let remove = |p: &str| serde_json::json!({"xpath": p, "remove": true});
        let delete = |p: &str| serde_json::json!({"xpath": format!("{p}/@delete"), "set": "1"});
        type Items<'a> = &'a [(u32, &'a [u32])];
        let cases: Vec<(&str, &Vec<u8>, serde_json::Value, Items)> = vec![
            ("middle, short", &two, serde_json::json!([add(0x51, &[9])]), &[(0x21, &[1]), (0x51, &[9]), (0x71, &[2, 3])]),
            ("middle, long", &two, serde_json::json!([add(0x51, &[8, 9])]), &[(0x21, &[1]), (0x51, &[8, 9]), (0x71, &[2, 3])]),
            ("last and first", &two, serde_json::json!([add(0x81, &[9]), add(0x11, &[7])]), &[(0x11, &[7]), (0x21, &[1]), (0x71, &[2, 3]), (0x81, &[9])]),
            ("an added item replaced", &two, serde_json::json!([add(0x51, &[9]), {"xpath": second, "replace": item(0x52, &[6, 7])}]), &[(0x21, &[1]), (0x52, &[6, 7]), (0x71, &[2, 3])]),
            ("replace, then add", &two, serde_json::json!([{"xpath": first, "replace": item(0x31, &[6])}, add(0x51, &[9])]), &[(0x31, &[6]), (0x51, &[9]), (0x71, &[2, 3])]),
            ("remove, then add one", &two, serde_json::json!([remove(&first), add(0x51, &[9])]), &[(0x51, &[9]), (0x71, &[2, 3])]),
            ("remove, then add two", &two, serde_json::json!([remove(&first), add(0x51, &[9]), add(0x81, &[8, 7])]), &[(0x51, &[9]), (0x71, &[2, 3]), (0x81, &[8, 7])]),
            ("remove, add inside another, add", &short, serde_json::json!([{"xpath": inner, "add": "<Item>0x00000009</Item>"}, remove(&first), add(0x81, &[5])]), &[(0x71, &[2, 9]), (0x81, &[5])]),
            ("remove, replace with a shorter one, add", &three, serde_json::json!([{"xpath": second, "replace": item(0x71, &[5, 6])}, remove(&first), add(0x81, &[7, 8, 9])]), &[(0x71, &[5, 6]), (0x81, &[7, 8, 9])]),
            ("remove, take out inside another, add", &three, serde_json::json!([remove(&format!("{inner}/Item[1]")), remove(&first), add(0x81, &[7, 8, 9])]), &[(0x71, &[3, 4]), (0x81, &[7, 8, 9])]),
            ("delete, then add", &two, serde_json::json!([delete(&first), add(0x51, &[8, 9])]), &[(0x51, &[8, 9]), (0x71, &[2, 3])]),
            ("a deleted item's key is free", &two, serde_json::json!([delete(&second), add(0x71, &[9])]), &[(0x21, &[1]), (0x71, &[9])]),
            // 21[1] can not go where 71[2 3] was, so the new one goes last, as in builds before
            ("only last fits", &two, serde_json::json!([remove(&second), add(0x11, &[7, 8])]), &[(0x21, &[1]), (0x11, &[7, 8])]),
        ];
        let mut wrong = Vec::new();
        for (what, d, ops, want) in cases {
            let want: String = want.iter().map(|(k, v)| item(*k, v)).collect();
            match patched("arraymap", d, ops) {
                Ok(x) if x.contains(&format!(">{want}</_0x00000062>")) => {}
                Ok(x) => wrong.push(format!("{what}: {x}")),
                Err(e) => wrong.push(format!("{what}: refused: {e:#}")),
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// In the game's sorted maps (VICERPF_GAME_DIR, all of them) every key's place among the others is the one it has.
    #[test]
    #[ignore]
    fn the_games_map_keys_go_to_their_own_places() {
        use rayon::prelude::*;
        let Some((dir, ctx)) = crate::tests::game() else { return };
        // maps with items, those in no order, keys looked at, keys whose place is another one, keys with no place
        let mut n = [0usize; 5];
        let mut odd = Vec::new();
        for a in ctx.archives(&dir).unwrap() {
            let got: Vec<([usize; 5], Vec<String>)> = a.entries.par_iter().filter(|e| !a.is_archive(e) && e.size < 64 << 20).filter_map(|e| {
                let b = a.read(&ctx.exe, e).ok()?;
                let doc = Doc::parse(&b, e.virt).ok()??;
                let (mut n, mut odd) = ([0; 5], Vec::new());
                for m in own_arrays(&doc).ok()?.1.iter().flatten().filter(|m| m.ty == 113 && m.count > 0) {
                    let (key, mem) = doc.map_key(m.el.extra).unwrap();
                    let (_, base, _) = doc.reference(m.refr).unwrap().unwrap();
                    let len = size(mem.ty).unwrap_or(8);
                    let keys: Vec<i128> = (0..m.count).map(|i| {
                        let t = doc.show(base + i * m.stride + mem.off as usize, mem.ty, len, mem.extra, None);
                        key.read(&t).unwrap_or_else(|| panic!("a key of type {}: {t}", mem.ty))
                    }).collect();
                    n[0] += 1;
                    if key.place(&keys, keys[0]).is_none() {
                        n[1] += 1;
                        continue;
                    }
                    // up to 64 keys of a map
                    for i in (0..m.count).step_by(m.count.div_ceil(64)) {
                        let mut rest = keys.clone();
                        let k = rest.remove(i);
                        n[2] += 1;
                        match key.place(&rest, k) {
                            // equal ones: after the last
                            Some(p) if p == i + keys[i + 1..].iter().take_while(|&&x| x == k).count() => {}
                            Some(_) => {
                                n[3] += 1;
                                odd.push(format!("{}/{:016x} type {}: {k} among {:?}", a.label, e.name, mem.ty, &rest[..rest.len().min(6)]));
                            }
                            None => n[4] += 1,
                        }
                    }
                }
                Some((n, odd))
            }).collect();
            for (g, o) in got {
                (0..5).for_each(|i| n[i] += g[i]);
                odd.extend(o);
            }
        }
        println!("maps: {n:?}");
        odd.iter().take(40).for_each(|o| println!("{o}"));
        assert!(n[0] > 1000 && n[3] == 0 && n[4] == 0, "{n:?}");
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

    /// Two records, each with an array of numbers of its own (1 2 and 3 4), in an array of the root: of
    /// references to them, or of the records themselves.
    fn records(inline: bool) -> (Vec<u8>, String) {
        records_at(inline, 8)
    }

    /// `records`, the second one's array at `off` of the numbers: at 0 the two share their items (1 2).
    fn records_at(inline: bool, off: u64) -> (Vec<u8>, String) {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 8, 92, 2, 0), (0x100, 0, 21, 0, 0)];
        let mut recs = u32s(&[10, 0, 2, 2]);
        recs.extend(3u64.to_le_bytes()); // block 3, offset 0
        recs.extend(u32s(&[30, 0, 2, 2]));
        recs.extend((3u64 | off << 20).to_le_bytes());
        let refs = [1u64.to_le_bytes(), (1u64 | 0x18 << 20).to_le_bytes()].concat();
        let mut root = if inline { 1u64 } else { 2 }.to_le_bytes().to_vec();
        root.extend([2, 0, 2, 0, 0, 0, 0, 0]);
        let el = if inline { (0x100, 0, 5, 0, 0xA1) } else { (0x100, 0, 7, 0, 0) };
        let top: &[_] = &[(0x61, 0, 82, 1, 0), el];
        let d = psin(&[(0xA1, recs), (0xB3, refs), (0xB4, u32s(&[1, 2, 3, 4])), (0xC1, root)], &[(0xA1, 0x18, rec), (0xC1, 0x10, top)], 4);
        let x = to_xml(&d, 0, &Dict(&|_: u32| None)).unwrap().unwrap();
        (d, x)
    }

    /// The first record's XML in `records`.
    fn first_record(x: &str) -> &str {
        let i = x[..x.find(">10<").unwrap()].rfind("    <Item").unwrap();
        &x[i..i + x[i..].find("\n    </Item>\n").unwrap() + 13]
    }

    /// Two items with a list of records each: the first has one of the first type, the second one of the second. An added
    /// item with both is put together from the two, wherever it goes, and its records are its own. One with a record no
    /// item has is refused.
    #[test]
    fn an_added_item_can_have_records_of_several_items() {
        let item: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 8, 82, 2, 0), (0x100, 0, 7, 0, 0)];
        let one: &[_] = &[(0x71, 0, 21, 0, 0)];
        let two: &[_] = &[(0x71, 0, 21, 0, 0), (0x72, 4, 33, 0, 0)];
        let top: &[_] = &[(0x61, 0, 82, 1, 0), (0x100, 0, 5, 0, 0xA1)];
        let list = |off: u64| [(4u64 | off << 20).to_le_bytes(), [1, 0, 1, 0, 0, 0, 0, 0]].concat();
        let items = [u32s(&[10, 0]), list(0), u32s(&[30, 0]), list(8)].concat();
        let refs = [2u64.to_le_bytes(), 3u64.to_le_bytes()].concat();
        let root = [1u64.to_le_bytes(), [2, 0, 2, 0, 0, 0, 0, 0]].concat();
        let blocks = [(0xA1, items), (0xA2, u32s(&[7, 0])), (0xA3, [8u32.to_le_bytes(), 1.5f32.to_le_bytes()].concat()), (0xB3, refs), (0xC1, root)];
        let d = psin(&blocks, &[(0xA1, 0x18, item), (0xA2, 8, one), (0xA3, 8, two), (0xC1, 0x10, top)], 5);
        let xml = |d: &[u8]| to_xml(d, 0, &Dict(&|_: u32| None)).unwrap().unwrap();
        let x = xml(&d);
        let part = |from: &str, to: &str| {
            let i = x[..x.find(from).unwrap()].rfind("        <Item type=").unwrap();
            x[i..i + x[i..].find(to).unwrap() + to.len()].to_string()
        };
        let (r1, r2) = (part(">7<", "\n        </Item>\n"), part(">8<", "\n        </Item>\n"));
        let first = first_record(&x);
        let both = first.replace(">10<", ">20<").replace("n=\"1\"", "n=\"2\"").replace(&r1, &(r1.replace(">7<", ">9<") + &r2.replace(">1.5<", ">-3<")));
        let grown = |s: String| s.replace("<_0x00000061 n=\"2\">", "<_0x00000061 n=\"3\">");
        // at the end, and before the game's own
        let last = grown(x.replace("\n  </_0x00000061>", &format!("\n{}\n  </_0x00000061>", both.trim_end_matches('\n'))));
        let start = grown(x.replace(first, &(both.replacen("<Item", "<Item new=\"1\"", 1) + first)));
        for y in [last, start] {
            assert!(y.contains(">9<") && y.contains(">-3<"), "{y}");
            let g = apply(&d, 0, &y).unwrap();
            assert_eq!(xml(&g), y.replace("<Item new=\"1\" ", "<Item "));
            let mut c = g.clone();
            checksum(&mut c);
            assert_eq!(c, g, "the checksum holds");
        }
        // an item added inside one of the array's items at the same time would move what the new one is put together from
        let two = |s: &str| s.replacen("n=\"1\"", "n=\"2\"", 1).replace(&r1, &r1.repeat(2));
        let z = grown(x.replace(first, &(both.replacen("<Item", "<Item new=\"1\"", 1) + &two(first))));
        assert!(format!("{:#}", apply(&d, 0, &z).unwrap_err()).contains("in two steps"));
        // a type of record that no item has
        let z = grown(x.replace(first, &(both.replacen("<Item", "<Item new=\"1\"", 1).replace("0x000000A3", "0x000000A4") + first)));
        assert!(z.contains("0x000000A4"), "{z}");
        assert!(format!("{:#}", apply(&d, 0, &z).unwrap_err()).contains("no item of the array has the shape of this one"));
    }

    /// Records that hold a hash map of one pair, all of one shape but each with its own key. An added item takes the record
    /// with its key, not the last one, as a whole item and put together from two. A key no item has is refused.
    #[test]
    fn an_added_item_takes_the_records_with_its_keys() {
        let item: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 8, 82, 2, 0), (0x100, 0, 7, 0, 0)];
        let plain: &[_] = &[(0x71, 0, 21, 0, 0)];
        let map: &[_] = &[(0x71, 0, 21, 0, 0), (0x72, 8, 117, 0, 0x30002), (0x100, 0, 21, 0, 0), (0x100, 0, 5, 0, 0xA)];
        let group: &[_] = &[(0x93C4_95AF, 16, 80, 1, 16), (0x100, 0, 5, 0, 0xB1)];
        let pair: &[_] = &[(0x6098_A50E, 0, 21, 0, 0), (0x063F_A3F2, 4, 5, 0, 0xA)];
        let top: &[_] = &[(0x61, 0, 82, 1, 0), (0x100, 0, 5, 0, 0xA1)];
        let list = |v: u32, off: u64| [u32s(&[v, 0]), (4u64 | off << 20).to_le_bytes().to_vec(), vec![1, 0, 1, 0, 0, 0, 0, 0]].concat();
        let rec = |v: u32, off: u64| [u32s(&[v, 0, 1, 1]), (5u64 | off << 20).to_le_bytes().to_vec()].concat();
        let table = |key: u32, v: u32| {
            let mut t = vec![0u8; 16 + 16 * 8];
            t[..16].fill(0x80);
            t[0] = (key_hash(21, key as u64) & 0x7F) as u8;
            t[16..24].copy_from_slice(&u32s(&[key, v]));
            t
        };
        let refs = [2u64.to_le_bytes(), 3u64.to_le_bytes(), (3u64 | 0x18 << 20).to_le_bytes()].concat();
        let root = [1u64.to_le_bytes(), [3, 0, 3, 0, 0, 0, 0, 0]].concat();
        let blocks = [(0xA1, [list(10, 0), list(20, 8), list(30, 16)].concat()), (0xA2, u32s(&[7, 0])), (0xA3, [rec(8, 0), rec(9, 144)].concat()), (0xB3, refs), (0xB0, [table(101, 1), table(102, 2)].concat()), (0xC1, root)];
        let structs: [(u32, u32, &[_]); 7] = [(0xA1, 0x18, item), (0xA2, 8, plain), (0xA3, 0x18, map), (0xB0, 144, group), (0xB1, 8, pair), (0xA, 4, &[(0x53, 0, 21, 0, 0)]), (0xC1, 0x10, top)];
        let d = psin(&blocks, &structs, 6);
        let x = plain_xml(&d);
        assert!(x.contains("key=\"101\"") && x.contains("key=\"102\""), "{x}");
        let items: Vec<&str> = x.match_indices("\n    <Item type=").map(|(i, _)| &x[i..i + x[i..].find("\n    </Item>").unwrap() + 12]).collect();
        assert_eq!(items.len(), 3, "{x}");
        let part = |s: &str| s[s.find("\n        <Item type=").unwrap()..s.rfind("\n        </Item>").unwrap() + 16].to_string();
        let whole = items[1].replace(">20<", ">40<");
        let both = whole.replace("n=\"1\"", "n=\"2\"").replace(&part(items[1]), &(part(items[0]) + &part(items[1])));
        assert!(both.contains(">7<") && both.contains(">8<") && both.contains("key=\"101\""), "{both}");
        let with = |s: &str| x.replacen("n=\"3\"", "n=\"4\"", 1).replace("\n  </_0x00000061>", &format!("{s}\n  </_0x00000061>"));
        for s in [&whole, &both] {
            let y = with(s);
            assert_eq!(plain_xml(&apply(&d, 0, &y).unwrap()), y);
            let e = format!("{:#}", apply(&d, 0, &with(&s.replace("key=\"101\"", "key=\"103\""))).unwrap_err());
            assert!(e.contains("a pair's key cannot change"), "{e}");
        }
        // the entry's own keys are hashes, the XML may have the name
        let same = |g: &str, o: &str| same_key(roxmltree::Document::parse(&format!("<a key='{g}'/>")).unwrap().root_element(), roxmltree::Document::parse(&format!("<a key='{o}'/>")).unwrap().root_element());
        assert!(same("Banshee", "0xC1E908D2") && same("0xc1e908d2", "0xC1E908D2") && !same("banshee2", "0xC1E908D2"));
    }

    /// The items also have a list of structs in place, of one in the first item and two in the last. An added item gets the
    /// size of the item it can be a copy of, not the last one's, and one of a size no item has is refused as before.
    #[test]
    fn an_added_item_with_records_of_several_items_keeps_its_other_lists() {
        let item: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 8, 82, 3, 0), (0x53, 0x18, 92, 4, 0), (0x100, 0, 7, 0, 0), (0x100, 0, 5, 0, 0xA2)];
        let one: &[_] = &[(0x71, 0, 21, 0, 0)];
        let top: &[_] = &[(0x61, 0, 82, 1, 0), (0x100, 0, 5, 0, 0xA1)];
        let rec = |v: u32, off: u64, n: u32, at: u64| [u32s(&[v, 0]), (4u64 | off << 20).to_le_bytes().to_vec(), vec![1, 0, 1, 0, 0, 0, 0, 0], u32s(&[n, n]), (2u64 | at << 20).to_le_bytes().to_vec()].concat();
        let items = [rec(10, 0, 1, 8), rec(30, 8, 2, 8)].concat();
        let refs = [2u64.to_le_bytes(), 3u64.to_le_bytes()].concat();
        let root = [1u64.to_le_bytes(), [2, 0, 2, 0, 0, 0, 0, 0]].concat();
        let blocks = [(0xA1, items), (0xA2, u32s(&[7, 0, 5, 0, 6, 0])), (0xA3, u32s(&[8, 0])), (0xB3, refs), (0xC1, root)];
        let d = psin(&blocks, &[(0xA1, 0x28, item), (0xA2, 8, one), (0xA3, 8, one), (0xC1, 0x10, top)], 5);
        let xml = |d: &[u8]| to_xml(d, 0, &Dict(&|_: u32| None)).unwrap().unwrap();
        let x = xml(&d);
        let first = first_record(&x);
        let i = first.find("        <Item type=").unwrap();
        let r1 = &first[i..i + first[i..].find("\n        </Item>\n").unwrap() + 17];
        let new = first.replacen("n=\"1\"", "n=\"2\"", 1).replacen(r1, &(r1.to_string() + &r1.replace("0x000000A2", "0x000000A3").replace(">7<", ">9<")), 1);
        let put = |new: &str| x.replace(first, &(new.replacen("<Item", "<Item new=\"1\"", 1) + first)).replace("<_0x00000061 n=\"2\">", "<_0x00000061 n=\"3\">");
        let y = put(&new);
        assert_eq!(xml(&apply(&d, 0, &y).unwrap()), y.replace("<Item new=\"1\" ", "<Item "));
        let five = &r1.replace(">7<", ">5<");
        assert!(new.contains(five.as_str()), "{new}");
        let z = put(&new.replace("<_0x00000053 n=\"1\">", "<_0x00000053 n=\"3\">").replace(five.as_str(), &five.repeat(3)));
        assert!(format!("{:#}", apply(&d, 0, &z).unwrap_err()).contains("copy one whole"));
    }

    /// An item is added before the game's own (new="1") and an item of the last one's array is taken out.
    #[test]
    fn an_item_is_deleted_after_a_new_one() {
        let (d, x) = records(false);
        let first = first_record(&x);
        let new = first.replace(">10<", ">20<").replacen("<Item", "<Item new=\"1\"", 1);
        let y = x.replace(first, &(new.clone() + first)).replace("<Item>3<", "<Item delete=\"1\">3<").replace("<_0x00000061 n=\"2\">", "<_0x00000061 n=\"3\">");
        let g = apply(&d, 0, &y).unwrap();
        let want = x.replace(first, &(new.replace(" new=\"1\"", "") + first)).replace("n=\"2\">\n        <Item>3</Item>\n", "n=\"1\">\n").replace("<_0x00000061 n=\"2\">", "<_0x00000061 n=\"3\">");
        assert_eq!(to_xml(&g, 0, &Dict(&|_: u32| None)).unwrap().unwrap(), want);
    }

    /// A hash map gets a pair (new="1") written before its own, and the array of a pair after it loses an item: that pair
    /// loses it, not the one after.
    #[test]
    fn an_item_is_deleted_after_a_new_pair() {
        let mut table = vec![0u8; 0x110];
        table[..16].fill(0x80);
        for (k, key) in [5u32, 6].into_iter().enumerate() {
            table[k] = key as u8;
            table[16 + k * 16..20 + k * 16].copy_from_slice(&key.to_le_bytes());
            table[24 + k * 16..32 + k * 16].copy_from_slice(&(2u64 | (k as u64 * 0x18) << 20).to_le_bytes());
        }
        let mut recs = u32s(&[10, 0, 2, 2]);
        recs.extend(3u64.to_le_bytes());
        recs.extend(u32s(&[30, 0, 2, 2]));
        recs.extend((3u64 | 8 << 20).to_le_bytes());
        let mut root = u32s(&[1, 2]);
        root.extend(1u64.to_le_bytes());
        let top: &[_] = &[(0x51, 0, 117, 0, 0x20001), (0x100, 0, 74, 0, 0), (0x100, 0, 7, 0, 0)];
        let rec: &[_] = &[(0x51, 0, 21, 0, 0), (0x52, 8, 92, 2, 0), (0x100, 0, 21, 0, 0)];
        let d = psin(&[(0x101, table), (0xA, recs), (0xB4, u32s(&[1, 2, 3, 4])), (0xC2, root)], &[(0xC2, 0x10, top), (0xA, 0x18, rec)], 4);
        let xml = |d: &[u8]| to_xml(d, 0, &Dict(&|_: u32| None)).unwrap().unwrap();
        let x = xml(&d);
        let i = x.find("    <Item key=\"0x00000005\">").unwrap();
        let j = i + x[i..].find("\n    </Item>\n").unwrap() + 13;
        let pair = x[i..j].replace("0x00000005", "0x00000004").replace(">10<", ">20<");
        let gone = |t: &str, v: u32| t.replace(&format!("<Item>{v}<"), &format!("<Item delete=\"1\">{v}<"));
        let end = x.rfind("  </_0x00000051>").unwrap();
        for (v, left) in [(1, 2), (3, 4)] {
            let y = format!("{}{}{}", &x[..i], pair.replace("<Item key", "<Item new=\"1\" key"), gone(&x[i..], v));
            let own = x[i..end].replace(&format!("n=\"2\">\n          <Item>{v}</Item>\n          <Item>{left}<"), &format!("n=\"1\">\n          <Item>{left}<"));
            assert_ne!(own, x[i..end]);
            assert_eq!(xml(&apply(&d, 0, &y).unwrap()), format!("{}{own}{pair}{}", &x[..i], &x[end..]), "{v}");
        }
    }

    /// Two arrays that share their items lose one once, with both counts down; a delete in only one of
    /// them is refused, it would change the other too, and so is one in arrays that share only some.
    #[test]
    fn an_item_two_arrays_share_is_deleted_once() {
        for inline in [true, false] {
            let (d, x) = records_at(inline, 0);
            assert_eq!(x.matches("<Item>1<").count(), 2, "{x}");
            let g = apply(&d, 0, &x.replace("<Item>1<", "<Item delete=\"1\">1<")).unwrap();
            let want = x.replace("n=\"2\">\n        <Item>1</Item>\n", "n=\"1\">\n");
            assert_eq!(to_xml(&g, 0, &Dict(&|_: u32| None)).unwrap().unwrap(), want, "inline {inline}");
            let e = format!("{:#}", apply(&d, 0, &x.replacen("<Item>1<", "<Item delete=\"1\">1<", 1)).unwrap_err());
            assert!(e.contains("shares its items"), "{e}");
            // the second array one number further on: 1 2 and 2 3
            let (d, x) = records_at(inline, 4);
            let at = x.rfind("<Item>2<").unwrap();
            for y in [format!("{}<Item delete=\"1\">2<{}", &x[..at], &x[at + 8..]), x.replace("<Item>2<", "<Item delete=\"1\">2<")] {
                let e = format!("{:#}", apply(&d, 0, &y).unwrap_err());
                assert!(e.contains("shares some of its items"), "{e}");
            }
        }
    }

    /// A reference of the root to a record of its own array: a delete that would move the record is refused, one after
    /// it is not.
    #[test]
    fn a_delete_that_moves_what_a_reference_points_at_is_refused() {
        let rec: &[_] = &[(0x51, 0, 21, 0, 0)];
        let top: &[_] = &[(0x61, 0, 82, 1, 0), (0x100, 0, 5, 0, 0xA1), (0x62, 0x10, 7, 0, 0)];
        let mut root = 1u64.to_le_bytes().to_vec();
        root.extend([3, 0, 3, 0, 0, 0, 0, 0]);
        root.extend((1u64 | 4 << 20).to_le_bytes());
        let d = psin(&[(0xA1, u32s(&[10, 30, 50])), (0xC1, root)], &[(0xA1, 4, rec), (0xC1, 0x18, top)], 2);
        let x = to_xml(&d, 0, &Dict(&|_: u32| None)).unwrap().unwrap();
        assert_eq!(x.matches(">30<").count(), 2, "{x}");
        let del = |v: &str| {
            let i = x[..x.find(v).unwrap()].rfind("<Item").unwrap();
            format!("{}<Item delete=\"1\"{}", &x[..i], &x[i + 5..])
        };
        for v in [">10<", ">30<"] {
            let e = format!("{:#}", apply(&d, 0, &del(v)).unwrap_err());
            assert!(e.contains("points at an item"), "{e}");
        }
        let y = to_xml(&apply(&d, 0, &del(">50<")).unwrap(), 0, &Dict(&|_: u32| None)).unwrap().unwrap();
        assert_eq!((y.matches(">30<").count(), y.contains(">50<")), (2, false), "{y}");
    }

    /// `delete` where nothing of the file can go is refused with the line it is on: in an added item, and
    /// on the root.
    #[test]
    fn a_delete_in_an_added_item_is_refused() {
        let (d, x) = records(false);
        let first = first_record(&x);
        let new = first.replacen("<Item", "<Item new=\"1\"", 1).replace("<Item>1<", "<Item delete=\"1\">1<");
        let y = x.replace("  </_0x00000061>", &(new + "  </_0x00000061>"));
        let line = y[..y.rfind("delete").unwrap()].lines().count();
        let e = format!("{:#}", apply(&d, 0, &y).unwrap_err());
        assert!(e.starts_with(&format!("line {line}: ")) && e.contains("added"), "{e}");
    }

    #[test]
    fn a_delete_on_the_root_is_refused() {
        let (d, x) = records(false);
        let y = x.replacen(" block=", " delete=\"1\" block=", 1);
        let line = y[..y.rfind("delete").unwrap()].lines().count();
        let e = format!("{:#}", apply(&d, 0, &y).unwrap_err());
        assert!(e.starts_with(&format!("line {line}: ")), "{e}");
    }

    /// One edit takes out a record and an item of the next record's own array.
    #[test]
    fn an_item_and_one_inside_the_next_are_deleted() {
        for inline in [true, false] {
            let (d, x) = records(inline);
            let first = first_record(&x);
            let gone = first.replacen("<Item", "<Item delete=\"1\"", 1);
            let want = x.replace(first, "").replace("n=\"2\">\n        <Item>3</Item>\n", "n=\"1\">\n").replace("<_0x00000061 n=\"2\">", "<_0x00000061 n=\"1\">");
            // a mark inside a record that goes too changes nothing
            for gone in [gone.clone(), gone.replace("<Item>1<", "<Item delete=\"1\">1<")] {
                let y = x.replace(first, &gone).replace("<Item>3<", "<Item delete=\"1\">3<");
                let g = apply(&d, 0, &y).unwrap();
                assert_eq!(to_xml(&g, 0, &Dict(&|_: u32| None)).unwrap().unwrap(), want, "inline {inline}");
            }
        }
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

    /// A value of type 68: in place, or at `at` of block `bi`.
    pub(crate) fn short(t: &str) -> Vec<u8> {
        let mut b = t.as_bytes().to_vec();
        b.resize(15, 0);
        b.push(0x80 | t.len() as u8);
        b
    }

    pub(crate) fn far(bi: u64, at: u64, n: u16) -> Vec<u8> {
        [&(at << 20 | bi).to_le_bytes()[..], &n.to_le_bytes(), &(n + 1).to_le_bytes(), &[1, 0, 0, 0]].concat()
    }

    /// The schema of a struct with a text (0x61) and a list of texts (`_0xBDA5F9F5`), as the game's list of cars.
    const TEXTS: &[(u32, u32, u8, u16, u32)] = &[(0x61, 0, 68, 0, 0), (0xBDA5_F9F5, 16, 92, 2, 0), (0x100, 0, 68, 0, 0)];
    const CHARS: &[u8] = b"base_game/vehicleinfo\0other_pack/vehicleinfo\0";

    fn texts_root(one: &[u8], n: u32) -> Vec<u8> {
        [one, &n.to_le_bytes(), &n.to_le_bytes(), &1u64.to_le_bytes()].concat()
    }

    /// Blocks: 1 the list, 2 the characters, 3 the root, 4 what comes after. Two values share one text.
    pub(crate) fn texts() -> Vec<u8> {
        let list = [far(2, 0, 21), short("base/a"), far(2, 22, 22), vec![0; 16]].concat();
        psin(&[(0x44, list), (0x10, CHARS.to_vec()), (0xC1, texts_root(&far(2, 0, 21), 4)), (0x4A, u32s(&[1, 2, 3]))], &[(0xC1, 0x20, TEXTS)], 3)
    }

    const LIST: &str = "  <_0xBDA5F9F5 n=\"4\">\n    <Item>base_game/vehicleinfo</Item>\n    <Item>base/a</Item>\n    <Item>other_pack/vehicleinfo</Item>\n    <Item></Item>\n  </_0xBDA5F9F5>\n";

    fn block(d: &[u8], virt: u64, bi: usize) -> Vec<u8> {
        let doc = Doc::parse(d, virt).unwrap().unwrap();
        let (_, at, n) = doc.blocks[bi - 1];
        d[at..at + n].to_vec()
    }

    #[test]
    fn text_is_shown_and_changed() {
        let d = texts();
        let x = plain_xml(&d);
        assert!(x.contains("  <_0x00000061>base_game/vehicleinfo</_0x00000061>\n") && x.contains(LIST), "{x}");
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        let one = |t: &str| x.replacen("<_0x00000061>base_game/vehicleinfo<", &format!("<_0x00000061>{t}<"), 1);
        // 14 bytes in place, 15 with the characters; other values that point at the old text keep it
        for (t, long) in [("", false), ("a", false), ("  two  spaces ", false), ("abcdefghijklmn", false), ("abcdefghijklmno", true), (" h\u{e9} &lt;&amp;&gt; \u{4e16}\u{754c}", true)] {
            let y = one(t);
            let e = apply(&d, 0, &y).unwrap();
            assert_eq!(plain_xml(&e), y, "{t}");
            let raw = t.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
            let want = if long { [CHARS, raw.as_bytes(), &[0]].concat() } else { CHARS.to_vec() };
            assert_eq!(block(&e, 0, 2), want, "{t}");
            let value = if long { far(2, CHARS.len() as u64, raw.len() as u16) } else { short(&raw) };
            assert!(block(&e, 0, 3)[..16] == value || raw.is_empty() && block(&e, 0, 3)[..16] == [0; 16], "{t}");
            assert_eq!((block(&e, 0, 1), block(&e, 0, 4)), (block(&d, 0, 1), block(&d, 0, 4)));
            let mut again = e.clone();
            checksum(&mut again);
            assert_eq!(again, e, "the checksum is right");
            assert_eq!(apply(&e, 0, &y).unwrap(), e);
        }
        // the longest, one more, and what no text can hold
        let most = "x".repeat(0xFFFE);
        assert_eq!(plain_xml(&apply(&d, 0, &one(&most)).unwrap()), one(&most));
        for t in ["x".repeat(0xFFFF), "a\tb".into(), "a\nb".into()] {
            let e = format!("{:#}", apply(&d, 0, &one(&t)).unwrap_err());
            assert!(e.contains("_0x00000061") && e.len() < 400, "{}", &e[..200.min(e.len())]);
        }
    }

    #[test]
    fn a_list_of_text_gets_items() {
        let d = texts();
        let x = plain_xml(&d);
        // the last item, which new ones are copies of, is a long one that others share, or empty
        for last in ["base_game/vehicleinfo", ""] {
            let new = "    <Item>vrcar1</Item>\n    <Item>vrcar1/vehicleinfo</Item>\n    <Item>vrcar1/vehicleinfo</Item>\n    <Item>base_game/vehicleinfo</Item>\n    <Item></Item>\n";
            let d = apply(&d, 0, &x.replace("    <Item></Item>\n", &format!("    <Item>{last}</Item>\n"))).unwrap();
            let y = plain_xml(&d).replace("  </_0xBDA5F9F5>", &format!("{new}  </_0xBDA5F9F5>")).replace("n=\"4\"", "n=\"9\"");
            let e = apply(&d, 0, &y).unwrap();
            assert_eq!(plain_xml(&e), y);
            let has = |b: Vec<u8>, t: &[u8]| b.windows(t.len()).filter(|w| *w == t).count();
            assert_eq!(has(block(&e, 0, 2), b"vrcar1/vehicleinfo\0"), 2, "a text for each");
        }
        // in the place it is marked for; one can't be taken out, as in any other array
        let y = x.replace("    <Item>base/a</Item>\n", "    <Item new=\"1\">vrcar2/vehicleinfo</Item>\n    <Item>base/a</Item>\n").replace("n=\"4\"", "n=\"5\"");
        let e = apply(&d, 0, &y).unwrap();
        assert_eq!(plain_xml(&e), y.replace("<Item new=\"1\">vrcar2", "<Item>vrcar2"));
        let z = plain_xml(&e).replace("    <Item>vrcar2/vehicleinfo</Item>\n", "").replace("n=\"5\"", "n=\"4\"");
        let refused = format!("{:#}", apply(&e, 0, &z).unwrap_err());
        assert!(refused.contains("items cannot be removed"), "{refused}");
    }

    /// What is written reads back: the reader counts a text for every value that has it.
    #[test]
    fn many_items_of_one_text_read_back() {
        let d = texts();
        let t = "x".repeat(200);
        let with = |x: &str, item: &str, n: usize| x.replace("  </_0xBDA5F9F5>", &format!("{}  </_0xBDA5F9F5>", format!("    {item}\n").repeat(n))).replace("n=\"4\"", &format!("n=\"{}\"", 4 + n));
        let y = with(&plain_xml(&d), &format!("<Item>{t}</Item>"), 300);
        assert_eq!(plain_xml(&apply(&d, 0, &y).unwrap()), y);
        // many that point at one text there is: refused as it is written, not when it is read
        let one = apply(&d, 0, &plain_xml(&d).replacen(">base_game/vehicleinfo<", &format!(">{t}<"), 1)).unwrap();
        let far: String = far(2, CHARS.len() as u64, 200).iter().map(|b| format!("{b:02x}")).collect();
        let some = |n| apply(&one, 0, &with(&plain_xml(&one), &format!("<Item hex=\"1\">{far}</Item>"), n));
        assert_eq!(plain_xml(&some(3).unwrap()).matches(&t).count(), 4);
        let e = format!("{:#}", some(300).unwrap_err());
        assert!(e.contains("would not read back") && e.contains("more values than the file holds bytes"), "{e}");
    }

    /// The check of what `apply` made, which makes no text, refuses each damaged file that `to_xml` refuses, in the same
    /// words: every byte of files of both kinds changed, one at a time.
    #[test]
    fn a_file_with_one_byte_changed_reads_back_as_its_xml_does() {
        let map = |res, kt, voff| a_map_in(res, kt, 2 * voff, voff, 2, &[(0, 0, 1, 11), (1, 1, 2, 22)]);
        let mut refused = Vec::new();
        for (d, virt) in [(texts(), 0), (named(), 0), (text_and_items(), 0), (records(false).0, 0), map(false, 21, 4), map(true, 79, 8)] {
            let same = |e: &[u8]| {
                let (a, b) = (to_xml(e, virt, &Dict(&|_| None)).map(|_| ()), reads(e, virt));
                assert_eq!(a.as_ref().map_err(|x| format!("{x:#}")), b.as_ref().map_err(|x| format!("{x:#}")));
                b.is_err()
            };
            assert!(!same(&d));
            let n = (0..d.len()).flat_map(|i| [0x01, 0x10, 0x80, 0xFF].map(|x| (i, x))).filter(|&(i, x)| {
                let mut e = d.clone();
                e[i] ^= x;
                same(&e)
            });
            refused.push(n.count());
        }
        assert!(refused.iter().all(|&n| n > 100), "{refused:?}");
    }

    /// The arrays and maps without the XML are those with it, and a file that is refused is refused in the same words: every
    /// byte of files of both kinds changed, one at a time.
    #[test]
    fn the_lists_alone_are_the_same() {
        let map = |res, kt, voff| a_map_in(res, kt, 2 * voff, voff, 2, &[(0, 0, 1, 11), (1, 1, 2, 22)]);
        for (d, virt) in [(older_lists(), 0), (texts(), 0), (named(), 0), (text_and_items(), 0), (records(false).0, 0), (records(true).0, 0), map(false, 21, 4), map(true, 79, 8)] {
            let member = |m: &Member| (m.name, m.off, m.ty, m.refi, m.extra);
            let told = |(arrays, maps): (Vec<Option<Arr>>, Vec<Pairs>)| {
                let a: Vec<_> = arrays.iter().map(|a| a.as_ref().map(|a| (a.at, a.ty, a.count, a.refr, a.stride, member(&a.el)))).collect();
                let m: Vec<_> = maps.iter().map(|m| (m.at, member(&m.key), member(&m.value), m.mems.iter().map(member).collect::<Vec<_>>(), (m.klen, m.pair, m.voff), &m.slots)).collect();
                format!("{a:?} {m:?}")
            };
            let same = |e: &[u8]| {
                let Ok(Some(doc)) = Doc::parse(e, virt) else { return false };
                // as earlier builds showed the entry too
                (0..=3).rev().all(|before| {
                    BEFORE.set(before);
                    let all = own_all(&doc, false).map(|(_, a, m)| told((a, m))).map_err(|x| format!("{x:#}"));
                    assert_eq!(own_lists(&doc).map(told).map_err(|x| format!("{x:#}")), all, "{before}");
                    before > 0 || all.is_ok()
                })
            };
            assert!(same(&d));
            let read = (0..d.len()).flat_map(|i| [0x01, 0x10, 0x80, 0xFF].map(|x| (i, x))).filter(|&(i, x)| {
                let mut e = d.clone();
                e[i] ^= x;
                same(&e)
            });
            assert!(read.count() > 100);
        }
    }

    /// The entry's own XML without its values' text has the elements and attributes of the one with it, but for `hex`, and
    /// the same lists, and is refused in the same words: every byte of files of both kinds changed, one at a time.
    #[test]
    fn the_xml_without_text_has_the_same_shape() {
        let map = |res, kt, voff| a_map_in(res, kt, 2 * voff, voff, 2, &[(0, 0, 1, 11), (1, 1, 2, 22)]);
        for (d, virt) in [(older_lists(), 0), (texts(), 0), (named(), 0), (wide(), 0), (text_and_items(), 0), (records(false).0, 0), (records(true).0, 0), map(false, 21, 4), map(true, 79, 8)] {
            let told = |(x, arrays, maps): (String, Vec<Option<Arr>>, Vec<Pairs>)| {
                let x = roxmltree::Document::parse(&x).map_err(|e| e.to_string())?;
                let shape = x.descendants().filter(|n| n.is_element()).map(|n| {
                    let attrs: Vec<_> = n.attributes().filter(|a| a.name() != "hex").map(|a| (a.name(), a.value())).collect();
                    format!("{} {} {attrs:?}", n.ancestors().count(), n.tag_name().name())
                });
                let lists: Vec<_> = arrays.iter().map(|a| a.as_ref().map(|a| (a.at, a.count))).collect();
                Ok((shape.collect::<Vec<_>>(), lists, maps.iter().map(|m| m.slots.clone()).collect::<Vec<_>>()))
            };
            let own = |doc: &Doc, bare| own_all(doc, bare).map_err(|e| format!("{e:#}")).and_then(told);
            let same = |e: &[u8]| {
                let Ok(Some(doc)) = Doc::parse(e, virt) else { return false };
                (0..=3).rev().all(|before| {
                    BEFORE.set(before);
                    let all = own(&doc, false);
                    assert_eq!(own(&doc, true), all, "{before}");
                    before > 0 || all.is_ok()
                })
            };
            assert!(same(&d));
            // and it has no text
            let doc = Doc::parse(&d, virt).unwrap().unwrap();
            let [some, none] = [false, true].map(|bare| own_all(&doc, bare).unwrap().0);
            let text = |x: &str| roxmltree::Document::parse(x).unwrap().descendants().any(|n| n.is_text() && !n.text().unwrap().trim().is_empty());
            assert!(text(&some) && !text(&none), "{none}");
            let read = (0..d.len()).flat_map(|i| [0x01, 0x10, 0x80, 0xFF].map(|x| (i, x))).filter(|&(i, x)| {
                let mut e = d.clone();
                e[i] ^= x;
                same(&e)
            });
            assert!(read.count() > 100);
        }
    }

    /// An item of structs with a long text and a list of them: its copy's texts change, the item's do not.
    #[test]
    fn a_copied_item_with_text_leaves_the_others() {
        let item: &[_] = &[(0x51, 0, 68, 0, 0), (0x52, 16, 82, 2, 0), (0x100, 0, 68, 0, 0)];
        let top: &[_] = &[(0x61, 0, 82, 1, 0), (0x100, 0, 5, 0, 0xA1)];
        let array = |bi: u64| [&bi.to_le_bytes()[..], &[1, 0, 1, 0, 0, 0, 0, 0]].concat();
        let d = psin(&[(0xA1, [far(3, 0, 21), array(2)].concat()), (0x44, far(3, 0, 21)), (0x10, CHARS.to_vec()), (0xC1, array(1))], &[(0xA1, 0x20, item), (0xC1, 0x10, top)], 4);
        let x = plain_xml(&d);
        let i = x.find("    <Item").unwrap();
        let j = i + x[i..].find("\n    </Item>\n").unwrap() + 13;
        assert_eq!(x[i..j].matches("base_game/vehicleinfo").count(), 2, "{x}");
        for (a, b) in [("base_game/vehicleinfo", "base_game/vehicleinfo"), ("vrcar1/vehicleinfo", "vrcar1/v"), ("vrcar1/vehicleinfo", "vrcar2/vehicleinfo")] {
            let k = x[i..j].rfind("base_game/vehicleinfo").unwrap();
            let copy = format!("{}{b}{}", x[i..i + k].replacen("base_game/vehicleinfo", a, 1), &x[i + k + 21..j]);
            let y = format!("{}{copy}{}", &x[..j], &x[j..]).replace("<_0x00000061 n=\"1\">", "<_0x00000061 n=\"2\">");
            assert_eq!(plain_xml(&apply(&d, 0, &y).unwrap()), y);
        }
    }

    #[test]
    fn a_resource_gets_text() {
        let list = [far(2, 0, 21), short("base/a")].concat();
        let root = texts_root(&far(2, 22, 22), 2);
        let (d, virt) = resource::tests::resource(&[(0xC1, 0x20, TEXTS)], (0xE1, &[]), &[(0x44, list), (0x10, CHARS.to_vec()), (0xC1, root)], 3);
        let none = |_: u32| None;
        let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
        assert!(x.contains("<_0x00000061>other_pack/vehicleinfo<") && x.contains("<Item>base/a</Item>"), "{x}");
        assert_eq!(apply(&d, virt, &x).unwrap(), d);
        let y = x.replace("    <Item>base/a</Item>\n", "    <Item>base/a</Item>\n    <Item>vrcar1/vehicleinfo</Item>\n    <Item>vrcar2</Item>\n").replace("n=\"2\"", "n=\"4\"").replace("other_pack", "one_more_pack");
        let e = apply(&d, virt, &y).unwrap();
        let nv = (e.len() - (d.len() - virt as usize)) as u64;
        assert!(nv > virt && nv % 16 == 0);
        assert_eq!(to_xml(&e, nv, &Dict(&none)).unwrap().unwrap(), y);
    }

    /// A long text and new items together: the block is padded once, after all of it, and no region is cut. Padded after
    /// the items too, the last case would take four pages.
    #[test]
    fn a_long_text_in_a_resource_is_in_one_memory_block() {
        let list = [far(2, 0, 21), short("base/a")].concat();
        let root = texts_root(&far(2, 22, 22), 2);
        let (d, virt) = resource::tests::resource(&[(0xC1, 0x20, TEXTS)], (0xE1, &[]), &[(0x44, list), (0x10, CHARS.to_vec()), (0xC1, root)], 3);
        let none = |_: u32| None;
        let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
        for (n, items, pages) in [(1000, 1, 0), (0xFFFE, 1, 2), (0xFFFE, 5000, 3)] {
            let more = format!("    <Item>base/a</Item>\n{}", "    <Item>vrcar2</Item>\n".repeat(items));
            let y = x.replace("    <Item>base/a</Item>\n", &more).replace("n=\"2\"", &format!("n=\"{}\"", 2 + items)).replace("other_pack/vehicleinfo", &"t".repeat(n));
            let e = apply(&d, virt, &y).unwrap();
            let nv = e.len() - (d.len() - virt as usize);
            assert_eq!(to_xml(&e, nv as u64, &Dict(&none)).unwrap().unwrap(), y);
            assert!(if pages == 0 { nv < 0x1_0000 } else { nv == pages * 0x1_0000 }, "{n}: {nv:#x}");
            let doc = Doc::parse(&e, nv as u64).unwrap().unwrap();
            let parts: Vec<_> = doc.blocks.iter().map(|b| (b.1, b.2)).collect();
            assert_eq!(vicerpf_core::write::cut_part(nv, e.len() - nv, parts), None);
        }
    }

    /// XML that earlier builds wrote, with text and a list of it as hex, is taken as it was.
    #[test]
    fn old_xml_with_text_as_hex_applies() {
        let d = texts();
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let one = hex(&far(2, 0, 21));
        let list = format!("0400000004000000{}", hex(&1u64.to_le_bytes()));
        for level in 1..=3 {
            let old = to_xml_before(&d, 0, level).unwrap().unwrap();
            assert!(old.contains(&format!("<_0x00000061 hex=\"1\">{one}</_0x00000061>")) && old.contains(&format!("<_0xBDA5F9F5 hex=\"1\">{list}</_0xBDA5F9F5>")), "{old}");
            assert_eq!(apply(&d, 0, &old).unwrap(), d);
            let e = apply(&d, 0, &old.replace(&one, &hex(&short("vrcar1"))).replace(&list, &list.replacen("04", "03", 1))).unwrap();
            assert_eq!(plain_xml(&e), plain_xml(&d).replacen(">base_game/vehicleinfo<", ">vrcar1<", 1).replace("n=\"4\"", "n=\"3\"").replace("    <Item></Item>\n", ""));
        }
        // a single value's hex in XML of this build
        let x = plain_xml(&d);
        let y = x.replacen("<_0x00000061>base_game/vehicleinfo", &format!("<_0x00000061 hex=\"1\">{}", hex(&short("vrcar1"))), 1);
        assert_eq!(plain_xml(&apply(&d, 0, &y).unwrap()), x.replacen(">base_game/vehicleinfo<", ">vrcar1<", 1));
    }

    /// The bytes of 15 characters in place are refused, marked as hex or not. The same text is taken, and so is hex of 14.
    #[test]
    fn hex_of_15_characters_in_place_is_refused() {
        let d = texts();
        let x = plain_xml(&d);
        let one = |tag: &str, t: &str| apply(&d, 0, &x.replacen("<_0x00000061>base_game/vehicleinfo<", &format!("<_0x00000061{tag}>{t}<"), 1));
        let hex = |t: &str| [&[t.as_bytes(), &[0; 15][t.len()..]].concat()[..], &[0x80 | t.len() as u8]].concat().iter().map(|b| format!("{b:02x}")).collect::<String>();
        let (path, fits) = ("%ROOT%/pack/sq/", "%ROOT%/pack/q/");
        for (tag, how) in [(" hex=\"1\"", "take hex=\"1\" away"), ("", "write the text itself")] {
            let e = format!("{:#}", one(tag, &hex(path)).unwrap_err());
            assert!(e.contains(path) && e.contains(how), "{e}");
            assert_eq!(block(&one(tag, &hex(fits)).unwrap(), 0, 3)[..16], short(fits));
        }
        assert_eq!(block(&one("", path).unwrap(), 0, 3)[..16], far(2, CHARS.len() as u64, 15));
    }

    #[test]
    fn odd_and_damaged_text() {
        let file = |one: &[u8], chars: &[u8]| psin(&[(0x44, short("a")), (0x10, chars.to_vec()), (0xC1, texts_root(one, 1))], &[(0xC1, 0x20, TEXTS)], 3);
        // 15 bytes in place, which the game's files do not have, both empty forms, and no closing zero
        let xs = "x".repeat(47);
        for (one, text) in [([b"abcdefghijklmno".to_vec(), vec![0x8F]].concat(), "abcdefghijklmno"), (vec![0; 16], ""), (short(""), ""), (far(2, 0, 47), &xs)] {
            let d = file(&one, &[b'x'; 47]);
            let x = plain_xml(&d);
            assert!(x.contains(&format!("<_0x00000061>{text}</_0x00000061>")), "{x}");
            assert_eq!(apply(&d, 0, &x).unwrap(), d);
        }
        // no text in XML gives these back: hex, and they may still be changed
        let mut tail = short("ab");
        tail[9] = 7;
        let latin = [&b"caf\xE9"[..], &[0; 11], &[0x84]].concat();
        for one in [tail, short("a\tb"), latin, far(2, 0, 46)] {
            let d = file(&one, &[&[0xE9; 46][..], &[0]].concat());
            let x = plain_xml(&d);
            let hex: String = one.iter().map(|b| format!("{b:02x}")).collect();
            assert!(x.contains(&format!("<_0x00000061 hex=\"1\">{hex}</_0x00000061>")), "{x}");
            assert_eq!(apply(&d, 0, &x).unwrap(), d);
            let y = x.replace(&format!(" hex=\"1\">{hex}"), ">vrcar1/vehicleinfo");
            assert_eq!(plain_xml(&apply(&d, 0, &y).unwrap()), y);
        }
        // a length past the block, a reference outside it or to no block
        for one in [far(2, 0, 48), far(2, 40, 8), far(2, 48, 1), far(9, 0, 1), far(2, 0, 0xFFFE)] {
            assert!(to_xml(&file(&one, &[b'x'; 47]), 0, &Dict(&|_| None)).is_err(), "{one:02x?}");
        }
        // many values of one large text would make far more XML than the file has bytes
        let many = (0..5000).flat_map(|_| far(2, 0, 60_000)).collect::<Vec<_>>();
        let d = psin(&[(0x44, many), (0x10, [vec![b'x'; 60_000], vec![0]].concat()), (0xC1, texts_root(&short("a"), 5000))], &[(0xC1, 0x20, TEXTS)], 3);
        assert!(to_xml(&d, 0, &Dict(&|_| None)).is_err());
        // nor are they read for each value when they are no text, and stay hex
        let many = |n: u32| {
            let rows = (0..n).flat_map(|_| far(2, 0, 60_000)).collect::<Vec<_>>();
            psin(&[(0x44, rows), (0x10, [vec![b'x'; 59_999], vec![1, 0]].concat()), (0xC1, texts_root(&short("a"), n))], &[(0xC1, 0x20, TEXTS)], 3)
        };
        assert_eq!(plain_xml(&many(5)).matches("<Item hex=\"1\">").count(), 5);
        let e = format!("{:#}", to_xml(&many(5000), 0, &Dict(&|_| None)).unwrap_err());
        assert!(e.contains("more values than the file holds bytes"), "{e}");
        // a count past the file
        let d = psin(&[(0x44, short("a")), (0xC1, texts_root(&short("a"), u32::MAX))], &[(0xC1, 0x20, TEXTS)], 2);
        assert!(to_xml(&d, 0, &Dict(&|_| None)).is_err());
        // no block of characters: short text goes in, long is refused
        let d = psin(&[(0x44, short("a")), (0xC1, texts_root(&short("a"), 1))], &[(0xC1, 0x20, TEXTS)], 2);
        let y = |t: &str| plain_xml(&d).replace("<Item>a<", &format!("<Item>{t}<"));
        assert_eq!(plain_xml(&apply(&d, 0, &y("vrcar1")).unwrap()), y("vrcar1"));
        let e = format!("{:#}", apply(&d, 0, &y("vrcar1/vehicleinfo")).unwrap_err());
        assert!(e.contains("block"), "{e}");
    }

    /// Bytes that are no text are refused in the older forms too, where nothing but the bytes tells it is one.
    #[test]
    fn bad_hex_for_a_text_is_refused() {
        // one text and no list of them, so the XML of this build has the shape of the older one's
        let d = psin(&[(0x10, CHARS.to_vec()), (0xC1, short("a"))], &[(0xC1, 0x10, &TEXTS[..1])], 2);
        let x = plain_xml(&d);
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let with = |t: &str| x.replace("<_0x00000061>a<", &format!("<_0x00000061 hex=\"1\">{t}<"));
        for (t, why) in [("000102030405060708090a0b0c0d0ee8".to_string(), "a text of 104 bytes"), (hex(&far(9, 0, 1)), "a text"), (hex(&far(1, 40, 9)), "past the end")] {
            let e = format!("{:#}", apply(&d, 0, &with(&t)).unwrap_err());
            assert!(e.contains("_0x00000061") && e.contains(why), "{e}");
        }
        assert_eq!(plain_xml(&apply(&d, 0, &with(&hex(&far(1, 22, 22)))).unwrap()), x.replace(">a<", ">other_pack/vehicleinfo<"));
        // a list whose count or reference is bad, in the older form's hex
        let d = texts();
        let old = to_xml_before(&d, 0, 1).unwrap().unwrap();
        for bad in ["ff000000ff0000000100000000000000", "04000000040000000900000000000000"] {
            let y = old.replace("04000000040000000100000000000000", bad);
            assert!(y != old && apply(&d, 0, &y).is_err(), "{bad}");
        }
    }

    /// A long text whose place in the struct has 24 bytes, and a list.
    pub(crate) fn wide() -> Vec<u8> {
        let at: &[_] = &[(0x61, 0, 68, 0, 0), (0xBDA5_F9F5, 24, 92, 2, 0), (0x100, 0, 68, 0, 0)];
        let root = [&far(2, 0, 21)[..], &[0; 8], &[2, 0, 0, 0, 2, 0, 0, 0], &1u64.to_le_bytes()].concat();
        psin(&[(0x44, [far(2, 22, 22), short("base/a")].concat()), (0x10, CHARS.to_vec()), (0xC1, root)], &[(0xC1, 0x28, at)], 3)
    }

    /// What vicerpf 0.9.9 wrote for `wide`.
    pub(crate) const WIDE_099: &str = r#"<?xml version="1.0"?>
<!-- PSIN data (vicerpf): values may be edited, items added to an array or a map (copy an <Item>, set n; mark it new="1" to put it in where it is, not at the end) or taken out (<Item delete="1">); references may not change -->
<_0x000000C1 type="_0x000000C1" block="3">
  <_0x00000061 hex="1">020000000000000015001600010000000000000000000000</_0x00000061>
  <_0xBDA5F9F5 hex="1">02000000020000000100000000000000</_0xBDA5F9F5>
</_0x000000C1>
"#;

    #[test]
    fn xml_of_0_9_9_applies() {
        let d = wide();
        assert_eq!(apply(&d, 0, WIDE_099).unwrap(), d);
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let one = hex(&far(2, 0, 21));
        let e = apply(&d, 0, &WIDE_099.replace(&one, &hex(&short("vrcar1"))).replace("0200000002000000", "0100000001000000")).unwrap();
        assert_eq!(plain_xml(&e), plain_xml(&d).replace(">base_game/vehicleinfo<", ">vrcar1<").replace("n=\"2\"", "n=\"1\"").replace("    <Item>base/a</Item>\n", ""));
        assert!(apply(&d, 0, &WIDE_099.replace(&one, "000102030405060708090a0b0c0d0ee8")).is_err());
    }

    #[test]
    fn a_comment_does_not_cut_a_text() {
        let d = texts();
        let x = plain_xml(&d);
        let one = |t: &str| x.replace("<Item>base/a</Item>", &format!("<Item>{t}</Item>"));
        for t in ["<!-- mine -->vrcar1/vehicleinfo", "vrcar1/<!-- mine -->vehicleinfo", "vrcar1/vehicleinfo<!-- mine -->", "\n      <!-- mine -->\n      vrcar1/vehicleinfo\n    "] {
            assert_eq!(plain_xml(&apply(&d, 0, &one(t)).unwrap()), one("vrcar1/vehicleinfo"), "{t}");
        }
        assert_eq!(apply(&d, 0, &one("base/<!-- mine -->a")).unwrap(), d);
        let e = format!("{:#}", apply(&d, 0, &one("vrcar1 <!-- mine -->")).unwrap_err());
        assert!(e.contains("take the comment out"), "{e}");
    }

    /// Two blocks of characters: a long text's new one goes to the block it is in, a short one's to the first.
    #[test]
    fn two_blocks_of_characters() {
        let other = b"more/vehicleinfo\0";
        let d = psin(&[(0x44, short("a")), (0x10, CHARS.to_vec()), (0xC1, texts_root(&far(4, 0, 16), 1)), (0x10, other.to_vec())], &[(0xC1, 0x20, TEXTS)], 3);
        let x = plain_xml(&d);
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        let y = x.replace(">more/vehicleinfo<", ">vrcar1/vehicleinfo<").replace("<Item>a<", "<Item>vrcar2/vehicleinfo<");
        let e = apply(&d, 0, &y).unwrap();
        assert_eq!(plain_xml(&e), y);
        assert_eq!(block(&e, 0, 2), [CHARS, b"vrcar2/vehicleinfo\0"].concat());
        assert_eq!(block(&e, 0, 4), [&other[..], b"vrcar1/vehicleinfo\0"].concat());
    }

    /// A list of texts and one of hashes, and no block of characters.
    pub(crate) fn text_and_hashes() -> Vec<u8> {
        let two: &[_] = &[(0xBDA5_F9F5, 0, 92, 1, 0), (0x100, 0, 68, 0, 0), (0x62, 16, 92, 3, 0), (0x100, 0, 74, 0, 0)];
        let list = |bi: u64| [&[1, 0, 0, 0, 1, 0, 0, 0][..], &bi.to_le_bytes()].concat();
        psin(&[(0x44, short("a")), (0x4A, u32s(&[0x1234_5678])), (0xC1, [list(1), list(2)].concat())], &[(0xC1, 0x20, two)], 3)
    }

    /// A list of texts and one of three structs.
    pub(crate) fn text_and_items() -> Vec<u8> {
        let two: &[_] = &[(0xBDA5_F9F5, 0, 92, 1, 0), (0x100, 0, 68, 0, 0), (0x4C, 16, 92, 3, 0), (0x100, 0, 5, 0, 0xA1)];
        let list = |bi: u64, n: u8| [&[n, 0, 0, 0, n, 0, 0, 0][..], &bi.to_le_bytes()].concat();
        psin(&[(0x44, short("a")), (0xA1, u32s(&[10, 20, 30])), (0xC1, [list(1, 1), list(2, 3)].concat())], &[(0xA1, 4, &[(0x62, 0, 21, 0, 0)]), (0xC1, 0x20, two)], 3)
    }

    /// A value of type 66 that points at `at` of block `bi`, and a struct of two (0x61, 0x62) and a list of them (0x63).
    pub(crate) fn to_text(bi: u64, at: u64) -> Vec<u8> {
        (at << 20 | bi).to_le_bytes().to_vec()
    }

    const NAMED: &[(u32, u32, u8, u16, u32)] = &[(0x61, 0, 66, 0, 0), (0x62, 8, 66, 0, 0), (0x63, 16, 92, 3, 0), (0x100, 0, 66, 0, 0)];
    const NAMES: &[u8] = b"banshee\0car_b\0";

    fn named_root(one: &[u8], n: u32) -> Vec<u8> {
        [one, &to_text(2, 0), &n.to_le_bytes(), &n.to_le_bytes(), &1u64.to_le_bytes()].concat()
    }

    /// Blocks: 1 the list, 2 the characters, 3 the root, 4 what comes after. Three values share one text.
    pub(crate) fn named() -> Vec<u8> {
        let list = [to_text(2, 0), to_text(2, 8), to_text(2, 7)].concat();
        psin(&[(0x42, list), (0x10, NAMES.to_vec()), (0xC2, named_root(&to_text(2, 0), 3)), (0x4A, u32s(&[1, 2, 3]))], &[(0xC2, 0x20, NAMED)], 3)
    }

    #[test]
    fn pointed_text_is_shown_and_changed() {
        let mut d = named();
        // the third is no start of a text: it points at the zero after one
        let x = plain_xml(&d);
        assert!(x.contains("  <_0x00000061>banshee</_0x00000061>\n  <_0x00000062>banshee</_0x00000062>\n"), "{x}");
        assert!(x.contains("    <Item>banshee</Item>\n    <Item>car_b</Item>\n    <Item hex=\"1\">0200700000000000</Item>\n"), "{x}");
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        // the top byte of a reference stays
        let at = d.windows(8).rposition(|w| w == to_text(2, 0)).unwrap() - 8;
        d[at + 7] = 0xA5;
        checksum(&mut d);
        assert_eq!(plain_xml(&d), x);
        for t in ["r32", "averylongcar15x", "", " a  b ", "h\u{e9} &lt;&amp;", "0200000000000000x", "00112233445566f"] {
            let y = x.replacen(">banshee<", &format!(">{t}<"), 1);
            let e = apply(&d, 0, &y).unwrap();
            assert_eq!(plain_xml(&e), y, "{t}");
            let raw = t.replace("&lt;", "<").replace("&amp;", "&");
            assert_eq!(block(&e, 0, 2), [NAMES, raw.as_bytes(), &[0]].concat(), "{t}");
            let mut root = block(&d, 0, 3);
            root[..7].copy_from_slice(&to_text(2, NAMES.len() as u64)[..7]);
            assert_eq!(block(&e, 0, 3), root);
            assert_eq!((block(&e, 0, 1), block(&e, 0, 4)), (block(&d, 0, 1), block(&d, 0, 4)));
            let mut again = e.clone();
            checksum(&mut again);
            assert_eq!(again, e, "the checksum is right");
            assert_eq!(apply(&e, 0, &y).unwrap(), e);
        }
        // two values with one new text, and items of the list, one put in between
        let y = x.replace(">banshee<", ">r32<").replace("    <Item>car_b", "    <Item new=\"1\">car_c</Item>\n    <Item>car_b").replace("n=\"3\"", "n=\"4\"");
        assert_eq!(plain_xml(&apply(&d, 0, &y).unwrap()), y.replace("<Item new=\"1\">car_c", "<Item>car_c"));
        for t in ["a\tb", "a\nb"] {
            let e = format!("{:#}", apply(&d, 0, &x.replacen(">banshee<", &format!(">{t}<"), 1)).unwrap_err());
            assert!(e.contains("_0x00000061") && e.contains("can not hold"), "{e}");
        }
    }

    /// 16 hex digits are the reference, as earlier builds showed it, and not a name; a text that is that already stays.
    #[test]
    fn sixteen_hex_digits_are_a_reference() {
        let d = named();
        let x = plain_xml(&d);
        for t in ["00112233445566ff", "0900000000000000", "0100000000000000", "0200f00000000000"] {
            for hex in ["", " hex=\"1\""] {
                let e = format!("{:#}", apply(&d, 0, &x.replacen(">banshee<", &format!("{hex}>{t}<"), 1)).unwrap_err());
                assert!(e.contains("_0x00000061") && e.contains("16 hex digits mean a reference"), "{e}");
            }
        }
        for t in ["0000000000000000", "0200100000000000"] {
            let e = apply(&d, 0, &x.replacen(">banshee<", &format!(">{t}<"), 1)).unwrap();
            assert_eq!(plain_xml(&e), x.replacen(">banshee<", &format!(" hex=\"1\">{t}<"), 1));
        }
        let one: &[_] = &[(0x61, 0, 66, 0, 0), (0x62, 8, 21, 0, 0)];
        let file = |r: &[u8]| psin(&[(0x10, b"00112233445566ff\0r32\0".to_vec()), (0xC3, [r, &u32s(&[7, 0])].concat())], &[(0xC3, 0x10, one)], 2);
        let d = file(&to_text(1, 0));
        let x = plain_xml(&d);
        assert!(x.contains("<_0x00000061>00112233445566ff<"), "{x}");
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        let y = x.replace(">7<", ">8<");
        assert_eq!(plain_xml(&apply(&d, 0, &y).unwrap()), y);
        // all hex, so this is also XML of an earlier build, where the reference is checked too
        let d = file(&[0; 8]);
        let x = plain_xml(&d);
        assert!(x.contains("<_0x00000061 hex=\"1\">0000000000000000<"), "{x}");
        for t in ["0900000000000000", "0200000000000000"] {
            let e = format!("{:#}", apply(&d, 0, &x.replace("0000000000000000", t)).unwrap_err());
            assert!(e.contains("_0x00000061") && e.contains("16 hex digits mean a reference"), "{e}");
        }
        let e = apply(&d, 0, &x.replace("0000000000000000", "0100100100000000")).unwrap();
        assert_eq!(plain_xml(&e), x.replace(" hex=\"1\">0000000000000000<", ">r32<"));
    }

    #[test]
    fn a_reference_to_no_text_stays_hex() {
        // no closing zero in its last text
        let chars = b"ab\0\xE9\0c\td\0last";
        let file = |one: &[u8]| psin(&[(0x42, to_text(2, 0)), (0x10, chars.to_vec()), (0xC2, named_root(one, 1))], &[(0xC2, 0x20, NAMED)], 3);
        // null, inside a text, not UTF-8, a character XML can't hold, no zero, the block's end and past it, other blocks
        for one in [vec![0; 8], to_text(2, 1), to_text(2, 3), to_text(2, 5), to_text(2, 9), to_text(2, 13), to_text(2, 14), to_text(1, 0), to_text(9, 0), to_text(0, 3)] {
            let d = file(&one);
            let x = plain_xml(&d);
            let hex: String = one.iter().map(|b| format!("{b:02x}")).collect();
            assert!(x.contains(&format!("<_0x00000061 hex=\"1\">{hex}</_0x00000061>")), "{x}");
            assert_eq!(apply(&d, 0, &x).unwrap(), d);
            let y = x.replacen(&format!(" hex=\"1\">{hex}"), ">r32", 1);
            let e = apply(&d, 0, &y).unwrap();
            assert_eq!(plain_xml(&e), y);
            assert_eq!(block(&e, 0, 2), [&chars[..], b"\0r32\0"].concat(), "a zero ends the last text first");
            let e = format!("{:#}", apply(&d, 0, &x.replacen(&hex, "r32", 1)).unwrap_err());
            assert!(e.contains("take hex=\"1\" away"), "{e}");
            // hex that is changed to a reference to no characters: no such block, another block, past the block
            for bad in [to_text(9, 0), to_text(1, 0), to_text(2, 15)].iter().filter(|&b| *b != one) {
                let bad: String = bad.iter().map(|b| format!("{b:02x}")).collect();
                let e = format!("{:#}", apply(&d, 0, &x.replacen(&hex, &bad, 1)).unwrap_err());
                assert!(e.contains("_0x00000061") && e.contains("16 hex digits mean a reference"), "{e}");
            }
        }
        // a file with no characters
        let d = psin(&[(0x42, vec![0; 8]), (0x4A, u32s(&[1])), (0xC2, named_root(&[0; 8], 1))], &[(0xC2, 0x20, NAMED)], 3);
        let e = format!("{:#}", apply(&d, 0, &plain_xml(&d).replacen(" hex=\"1\">0000000000000000", ">r32", 1)).unwrap_err());
        assert!(e.contains("no block of characters"), "{e}");
    }

    /// Many values that point at one text: those whose text goes over the limit are hex, and the file still reads.
    #[test]
    fn a_text_that_many_values_share() {
        // `n` values of the list (and two before it) with the text of `len` bytes that `end` follows, and one at `last`
        let many = |n: u32, len: usize, end: &[u8], last: u64| {
            let rows = [(0..n).flat_map(|_| to_text(2, 0)).collect::<Vec<_>>(), to_text(2, last)].concat();
            psin(&[(0x42, rows), (0x10, [&vec![b'x'; len][..], end].concat()), (0xC2, named_root(&to_text(2, 0), n + 1))], &[(0xC2, 0x20, NAMED)], 3)
        };
        const HEX: &str = " hex=\"1\">0200000000000000<";
        // these fit, though not with what the values themselves cost
        let d = many(2000, 60, b"\0r32\0", 61);
        let x = plain_xml(&d);
        assert_eq!((x.matches(&format!(">{}<", "x".repeat(60))).count(), x.matches("<Item>r32<").count()), (2002, 1));
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
        for n in [5, 5000] {
            // a clean text, one XML can't hold, and one without a zero
            for (end, last) in [(&b"\0r32\0"[..], 60_001), (&b"\x01\0r32\0"[..], 60_002), (&b""[..], 0)] {
                let d = many(n, 60_000, end, last);
                let x = plain_xml(&d);
                assert_eq!(apply(&d, 0, &x).unwrap(), d);
                let (all, hex) = (n as usize + 2, x.matches(HEX).count());
                match end {
                    // a short text after those over the limit is still shown
                    b"\0r32\0" => assert!(hex < all && (hex > 0) == (n == 5000) && x.contains("<Item>r32<"), "{hex} of {all}"),
                    b"" => assert_eq!(hex, all + 1),
                    _ => assert!(hex == all && x.contains("<Item>r32<"), "{hex} of {all}"),
                }
                if hex > 0 && !end.is_empty() {
                    let y = x.replacen(HEX, ">car_b<", 1);
                    let e = apply(&d, 0, &y).unwrap();
                    assert!(plain_xml(&e) == y, "the one value changes");
                }
            }
        }
    }

    #[test]
    fn a_copied_item_gets_pointed_text_of_its_own() {
        let item: &[_] = &[(0x51, 0, 66, 0, 0), (0x52, 8, 82, 2, 0), (0x100, 0, 66, 0, 0)];
        let top: &[_] = &[(0x61, 0, 82, 1, 0), (0x100, 0, 5, 0, 0xA1)];
        let array = |bi: u64| [&bi.to_le_bytes()[..], &[1, 0, 1, 0, 0, 0, 0, 0]].concat();
        let d = psin(&[(0xA1, [to_text(3, 0), array(2)].concat()), (0x42, to_text(3, 0)), (0x10, NAMES.to_vec()), (0xC1, array(1))], &[(0xA1, 0x18, item), (0xC1, 0x10, top)], 4);
        let x = plain_xml(&d);
        let i = x.find("    <Item").unwrap();
        let j = i + x[i..].find("\n    </Item>\n").unwrap() + 13;
        assert_eq!(x[i..j].matches(">banshee<").count(), 2, "{x}");
        for (a, b) in [("banshee", "banshee"), ("r32", "averylongcar15x"), ("banshee", "r32")] {
            let copy = x[i..j].replacen(">banshee<", ">\u{1}<", 1).replacen(">banshee<", &format!(">{b}<"), 1).replace('\u{1}', a);
            let y = format!("{}{copy}{}", &x[..j], &x[j..]).replace("<_0x00000061 n=\"1\">", "<_0x00000061 n=\"2\">");
            assert_eq!(plain_xml(&apply(&d, 0, &y).unwrap()), y);
        }
    }

    #[test]
    fn a_resource_gets_pointed_text() {
        let (d, virt) = resource::tests::resource(&[(0xC2, 0x20, NAMED)], (0xE1, &[]), &[(0x42, to_text(2, 8)), (0x10, NAMES.to_vec()), (0xC2, named_root(&to_text(2, 0), 1))], 3);
        let none = |_: u32| None;
        let x = to_xml(&d, virt, &Dict(&none)).unwrap().unwrap();
        assert!(x.contains("<_0x00000061>banshee<") && x.contains("<Item>car_b</Item>"), "{x}");
        assert_eq!(apply(&d, virt, &x).unwrap(), d);
        let y = x.replacen(">banshee<", ">averylongcar15x<", 1).replace("    <Item>car_b</Item>\n", "    <Item>car_b</Item>\n    <Item>r32</Item>\n").replace("n=\"1\"", "n=\"2\"");
        let e = apply(&d, virt, &y).unwrap();
        let nv = (e.len() - (d.len() - virt as usize)) as u64;
        assert_eq!(to_xml(&e, nv, &Dict(&none)).unwrap().unwrap(), y);
    }

    /// XML that earlier builds wrote, with the reference as hex, and with the padding after it.
    #[test]
    fn old_xml_with_a_reference_as_hex_applies() {
        let d = named();
        let x = plain_xml(&d);
        let change = |old: &str| {
            assert_eq!(apply(&d, 0, old).unwrap(), d);
            // to the other text there is, and to the middle of one
            let e = apply(&d, 0, &old.replacen("0200000000000000", "0200800000000000", 1)).unwrap();
            assert_eq!(plain_xml(&e), x.replacen(">banshee<", ">car_b<", 1));
            let e = apply(&d, 0, &old.replacen("0200000000000000", "0200100000000000", 1)).unwrap();
            assert_eq!(plain_xml(&e), x.replacen(">banshee<", " hex=\"1\">0200100000000000<", 1));
        };
        for level in 1..=3 {
            let old = to_xml_before(&d, 0, level).unwrap().unwrap();
            assert!(old.contains("<_0x00000061 hex=\"1\">0200000000000000<") && old.contains("<_0x00000063 hex=\"1\">03000000030000000100000000000000<"), "{old}");
            change(&old);
        }
        change(&x.replacen(">banshee<", " hex=\"1\">0200000000000000<", 1));
        // 0.9.9 showed all 16 bytes up to the next member
        let pad: &[_] = &[(0x61, 0, 66, 0, 0), (0x62, 16, 21, 0, 0)];
        let root = [to_text(1, 0), vec![1, 2, 3, 4, 5, 6, 7, 8], u32s(&[7, 0])].concat();
        let d = psin(&[(0x10, NAMES.to_vec()), (0xC3, root)], &[(0xC3, 0x18, pad)], 2);
        let x = plain_xml(&d);
        let old = x.replacen(">banshee<", " hex=\"1\">01000000000000000102030405060708<", 1);
        assert_eq!(to_xml_before(&d, 0, 2).unwrap().unwrap(), old);
        assert_eq!(apply(&d, 0, &old).unwrap(), d);
        assert_eq!(plain_xml(&apply(&d, 0, &old.replace(">0100000", ">0100800")).unwrap()), x.replace("banshee", "car_b"));
        let e = format!("{:#}", apply(&d, 0, &old.replace(">0100000", ">0900000")).unwrap_err());
        assert!(e.contains("16 hex digits mean a reference"), "{e}");
        // the padding too, as it could be changed there
        let e = apply(&d, 0, &old.replace("0708<", "07ff<")).unwrap();
        assert_eq!((plain_xml(&e), block(&e, 0, 2)[15]), (x, 0xFF));
    }

    /// The older form's layout of text is not known: it stays hex.
    #[test]
    fn older_text_stays_hex() {
        let d = older(&[(0xC1C1, vec![7; 32])], 1, &[(0xC1C1, 32, &[(0x61, 200, 0, 0, 0)])], &[]);
        let x = plain_xml(&d);
        assert!(x.contains(&format!("<_0x00000061 hex=\"1\">{}</_0x00000061>", "07".repeat(32))), "{x}");
        assert_eq!(apply(&d, 0, &x).unwrap(), d);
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
        BEFORE.set(3);
        let old = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
        BEFORE.set(0);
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

    /// A damaged schema, with a member past the end of its struct, is refused when an item of it is copied.
    #[test]
    fn a_member_past_its_struct_is_refused_when_its_item_is_copied() {
        let arr: &[_] = &[(0x63, 0, 82, 1, 0), (0x100, 0, 5, 0, 0xA1)];
        let head = 1u64.to_le_bytes().into_iter().chain([1, 0, 1, 0, 0, 0, 0, 0]).collect::<Vec<u8>>();
        let none = |_: u32| None;
        // a number wholly past the 8 bytes, a reference half past them, and a fixed array of 4 numbers from their middle
        let cases: [&[_]; 3] = [&[(0x51, 0, 21, 0, 0), (0x52, 0x10, 21, 0, 0)], &[(0x51, 0, 21, 0, 0), (0x52, 4, 7, 0, 0)], &[(0x51, 0, 21, 0, 0), (0x52, 4, 80, 2, 4), (0x100, 0, 21, 0, 0)]];
        for (i, rec) in cases.into_iter().enumerate() {
            let d = psin(&[(0xA1, u32s(&[5, 2, 0, 0, 0, 0, 0, 0])), (0xA2, u32s(&[6])), (0xC1, head.clone())], &[(0xA1, 8, rec), (0xA2, 4, &[(0x71, 0, 21, 0, 0)]), (0xC1, 16, arr)], 3);
            let x = to_xml(&d, 0, &Dict(&none)).unwrap().unwrap();
            let s = x[..x.find("<Item type=").unwrap()].rfind('\n').unwrap() + 1;
            let e = s + x[s..].find("\n    </Item>\n").unwrap() + 13;
            let y = format!("{}{}", &x[..e], &x[s..]).replacen("n=\"1\"", "n=\"2\"", 1);
            let err = format!("{:#}", apply(&d, 0, &y).unwrap_err());
            assert!(err.contains(PAST), "{i}: {err}");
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

    /// A file of the older form with a value of each of a few kinds, an enum's name and a list of hashes.
    fn older_lists() -> Vec<u8> {
        let hashes = [0xAAAA_0001u32, 0xBBBB_0002, 0xCCCC_0003].iter().flat_map(|h| h.to_be_bytes()).collect();
        let mut root = [7u32.to_be_bytes(), 1.5f32.to_be_bytes(), 2i32.to_be_bytes(), 3f32.to_be_bytes(), 4f32.to_be_bytes(), [0; 4]].concat();
        root.extend([(1u32 | 4 << 20).to_be_bytes(), [0; 4], [0, 2, 0, 2], [0; 4]].concat());
        let top: &[_] = &[(0x61, 6, 0, 0, 0), (0x62, 7, 0, 4, 0), (0x63, 14, 1, 8, 0xE1), (0x64, 8, 0, 0xC, 0), (0x65, 13, 0, 0x18, 5), (0x100, 11, 7, 0, 0)];
        // a block type below 0x100 is a member type (0x145B926C0), so the structure's name is above it
        older(&[(6, hashes), (0xC1C1, root)], 2, &[(0xC1C1, 0x28, top)], &[(0xE1, &[(0x71, 1), (joaat("two"), 2)])])
    }

    /// The older form: its numbers read big-endian, a hash array that starts 4 bytes into its block (the
    /// offset in bits 20 and up of the reference), a vector of type 8 (no type in 0x1402948A0) as hex;
    /// the same bytes back, an edit written big-endian, and the schema-only XML of earlier builds refused.
    #[test]
    fn the_older_form_reads_big_endian() {
        let two = joaat("two");
        let d = older_lists();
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
