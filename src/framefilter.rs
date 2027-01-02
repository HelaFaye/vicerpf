//! Frame filters (`.zfd`): how much each bone counts when the game blends one animation into another. A filter
//! is a list of bones and kinds of track, each with a weight; what no entry takes has weight 0. The layout is in
//! docs/FORMAT.md (Type 86). An edited JSON goes back, `from_json`.

use crate::animdict::{text, KINDS};
use crate::clip::{f32_at, ptr, u16_at, u32_at};
use crate::psin::Dict;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use vicerpf_core::hash::joaat;

/// The bone of an entry that is for any bone.
const ANY: u32 = 0xFFFF_FFFF;

/// The flags of an entry: its bone is picked by the name, the bones below it count too, it does not itself.
const BY_NAME: u8 = 1;
const BELOW: u8 = 2;
const NOT_SELF: u8 = 4;

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    bone: u32,
    weight: f32,
    /// Names of bones, `*` being any end: the entry's own bones, and those of the ones below that count.
    names: String,
    within: String,
    kind: u32,
    flags: u8,
}

#[derive(Clone, Debug, PartialEq)]
struct Filter {
    /// Without the `pack:/` and `.iff` that are around it in the file. The dictionary has the hash of this.
    name: String,
    signature: u32,
    entries: Vec<Entry>,
}

/// The offsets of the objects of a dictionary at the start of the virtual block `d`, with their name hashes: a `.zfd`
/// and a `.zjd` begin the same way.
pub(crate) fn objects(d: &[u8]) -> Result<Vec<(u32, usize)>> {
    let n = u16_at(d, 0x28)? as usize;
    ensure!(u16_at(d, 0x38)? as usize == n, "{n} name hashes for {} objects", u16_at(d, 0x38)?);
    if n == 0 {
        return Ok(Vec::new());
    }
    let (hashes, at) = (ptr(d, 0x20).context("no name hashes")?, ptr(d, 0x30).context("no objects")?);
    let all: Vec<(u32, usize)> = (0..n).map(|i| Ok((u32_at(d, hashes + 4 * i)?, ptr(d, at + 8 * i).context("an object that points nowhere")?))).collect::<Result<_>>()?;
    ensure!(all.windows(2).all(|w| w[0].0 < w[1].0), "its name hashes are not in order");
    Ok(all)
}

/// Counts `n` more bytes read of a file that has `left` still to read: no part of it is there twice.
pub(crate) fn take(left: &mut usize, n: usize) -> Result<()> {
    *left = left.checked_sub(n).context("its parts are larger than the file")?;
    Ok(())
}

/// A text that may be missing, with its bytes counted.
fn words(d: &[u8], o: usize, left: &mut usize) -> Result<String> {
    if d.get(o..o + 16).context("an entry runs past the end")?.iter().all(|b| *b == 0) {
        return Ok(String::new());
    }
    let s = text(d, o)?;
    take(left, s.len())?;
    Ok(s)
}

fn read(d: &[u8]) -> Result<Vec<Filter>> {
    let mut left = d.len();
    objects(d)?.into_iter().map(|(hash, x)| {
        let name = words(d, x + 0x18, &mut left)?;
        let name = name.strip_prefix("pack:/").and_then(|n| n.strip_suffix(".iff")).with_context(|| format!("the filter {name} is not named pack:/<name>.iff"))?;
        ensure!(joaat(&name) == hash, "the filter {name} has another name's hash");
        filter(d, x, name.into(), &mut left).with_context(|| format!("the filter {name}"))
    }).collect()
}

/// How many filters the file has, all of them read.
pub fn count(d: &[u8]) -> Result<usize> {
    Ok(read(d)?.len())
}

fn filter(d: &[u8], x: usize, name: String, left: &mut usize) -> Result<Filter> {
    ensure!(u32_at(d, x + 0x10)? == 14, "it is of type {}, not 14", u32_at(d, x + 0x10)?);
    let n = u16_at(d, x + 0x30)? as usize;
    take(left, 0x30 * n)?;
    let at = if n > 0 { ptr(d, x + 0x28).context("entries that point nowhere")? } else { 0 };
    let entries = (0..n).map(|i| {
        let o = at + 0x30 * i;
        let weight = f32_at(d, o + 4)?;
        ensure!(weight.is_finite(), "entry {i} has no number for a weight");
        Ok(Entry { bone: u32_at(d, o)?, weight, names: words(d, o + 8, left)?, within: words(d, o + 0x18, left)?, kind: u32_at(d, o + 0x28)?, flags: *d.get(o + 0x2C).context("cut short")? })
    }).collect::<Result<_>>()?;
    Ok(Filter { name, signature: u32_at(d, x + 0x0C)?, entries })
}

/// The number the game tells two filters apart by: a CRC32 over every entry's texts, weight, bone, flags and kind.
fn signature(entries: &[Entry]) -> u32 {
    let mut h = flate2::Crc::new();
    for e in entries {
        for b in [e.names.as_bytes(), e.within.as_bytes(), &e.weight.to_le_bytes(), &e.bone.to_le_bytes(), &[e.flags], &e.kind.to_le_bytes()] {
            h.update(b);
        }
    }
    h.sum()
}

/// The filters of a `.zfd` as JSON, a line for each entry. `d` is its virtual block.
pub fn to_json(d: &[u8], names: &Dict) -> Result<String> {
    let q = |s: &str| Value::from(s).to_string();
    // a name only when it gives the same number back
    let named = |h: u32| (names.0)(h).filter(|n| hash(n).ok() == Some(h)).unwrap_or_else(|| format!("0x{h:08X}"));
    let filters: Vec<String> = read(d)?.iter().map(|f| {
        let entries: Vec<String> = f.entries.iter().map(|e| {
            let mut m = Vec::new();
            if e.bone != ANY {
                m.push(format!("\"bone\": {}", q(&named(e.bone))));
            }
            if !e.names.is_empty() {
                m.push(format!("\"bones\": {}", q(&e.names)));
            }
            if e.kind != 0 {
                m.push(format!("\"kind\": {}", q(&KINDS.iter().find(|k| joaat(k) == e.kind).map_or_else(|| named(e.kind), |k| k.to_string()))));
            }
            if e.flags & BELOW != 0 {
                m.push("\"below\": true".into());
            }
            if !e.within.is_empty() {
                m.push(format!("\"bones_below\": {}", q(&e.within)));
            }
            if e.flags & NOT_SELF != 0 {
                m.push("\"self\": false".into());
            }
            // what the rest of the line does not say
            if e.flags != flags(!e.names.is_empty(), e.flags & BELOW != 0, e.flags & NOT_SELF != 0) {
                m.push(format!("\"flags\": {}", e.flags));
            }
            m.push(format!("\"weight\": {}", e.weight));
            format!("      {{{}}}", m.join(", "))
        }).collect();
        let entries = if entries.is_empty() { "[]".into() } else { format!("[\n{}\n    ]", entries.join(",\n")) };
        format!("    {{\"name\": {}, \"entries\": {entries}}}", q(&f.name))
    }).collect();
    Ok(format!("{{\n  \"filters\": [\n{}\n  ]\n}}\n", filters.join(",\n")))
}

fn flags(by_name: bool, below: bool, not_self: bool) -> u8 {
    by_name as u8 * BY_NAME | below as u8 * BELOW | not_self as u8 * NOT_SELF
}

/// The number of a name, or of `0x` and its eight digits.
fn hash(s: &str) -> Result<u32> {
    match s.strip_prefix("0x") {
        Some(h) if h.len() == 8 => u32::from_str_radix(h, 16).with_context(|| format!("{s} is not a hash")),
        Some(_) => bail!("{s} is not a hash: it takes 0x and eight digits"),
        None => {
            ensure!(!s.is_empty(), "an empty name");
            Ok(joaat(s))
        }
    }
}

fn entry(v: &Value) -> Result<Entry> {
    let m = v.as_object().context("it is not { ... }")?;
    if let Some(k) = m.keys().find(|k| !["bone", "bones", "kind", "below", "bones_below", "self", "flags", "weight"].contains(&k.as_str())) {
        bail!("{k} is not known here");
    }
    let word = |k: &str| m.get(k).map(|v| v.as_str().with_context(|| format!("{k} is not a text"))).transpose();
    let yes = |k: &str, not: bool| m.get(k).map_or(Ok(not), |v| v.as_bool().with_context(|| format!("{k} is not true or false")));
    let weight = m.get("weight").and_then(Value::as_f64).context("it has no weight")? as f32;
    ensure!(weight.is_finite(), "its weight is too large");
    let (names, within) = (word("bones")?.unwrap_or_default().to_string(), word("bones_below")?.unwrap_or_default().to_string());
    ensure!(names.len().max(within.len()) < u16::MAX as usize, "its bones are too long a text");
    let flags = match m.get("flags") {
        Some(f) => f.as_u64().and_then(|f| u8::try_from(f).ok()).context("flags is not a number of 0 to 255")?,
        None => flags(!names.is_empty(), yes("below", false)?, !yes("self", true)?),
    };
    ensure!(yes("below", flags & BELOW != 0)? == (flags & BELOW != 0) && yes("self", flags & NOT_SELF == 0)? == (flags & NOT_SELF == 0), "its flags say something else than its below or self");
    Ok(Entry { bone: word("bone")?.map_or(Ok(ANY), hash)?, weight, names, within, kind: word("kind")?.map_or(Ok(0), hash)?, flags })
}

fn parse(text: &str) -> Result<Vec<Filter>> {
    let v: Value = serde_json::from_str(text).context("not JSON")?;
    let list = v.get("filters").and_then(Value::as_array).context("no filters in it")?;
    ensure!(list.len() < u16::MAX as usize, "{} filters, more than one file holds", list.len());
    let mut all: Vec<Filter> = list.iter().enumerate().map(|(i, f)| {
        let name = f.get("name").and_then(Value::as_str).filter(|n| !n.is_empty() && n.len() < 1000).with_context(|| format!("filter {i} has no name, or one over 1,000 bytes"))?;
        let list = f.get("entries").and_then(Value::as_array).with_context(|| format!("the filter {name} has no entries"))?;
        ensure!(list.len() < u16::MAX as usize, "the filter {name} has {} entries, more than it holds", list.len());
        let mut entries = list.iter().enumerate().map(|(i, e)| entry(e).with_context(|| format!("the filter {name}, entry {i}"))).collect::<Result<Vec<_>>>()?;
        // the game looks for the kind and the bone by halves when every entry says both and nothing more. Else it
        // takes the first that fits, so those stay in the order given
        if entries.iter().all(|e| e.bone != ANY && e.kind != 0 && e.flags == 0) {
            entries.sort_by_key(|e| (e.kind, e.bone));
        }
        Ok(Filter { name: name.into(), signature: signature(&entries), entries })
    }).collect::<Result<_>>()?;
    all.sort_by_key(|f| joaat(&f.name));
    if let Some(w) = all.windows(2).find(|w| joaat(&w[0].name) == joaat(&w[1].name)) {
        bail!("two filters are named {}", w[1].name);
    }
    Ok(all)
}

/// The `.zfd` `d` with the filters of `text`, as `to_json` writes them: `d` itself when they say the same.
pub fn from_json(d: &[u8], text: &str) -> Result<Vec<u8>> {
    let new = parse(text)?;
    if read(d).is_ok_and(|old| old == new) {
        return Ok(d.to_vec());
    }
    write(&new)
}

/// A file of `filters`, laid out as the game's own: the root, the entries, the objects, the texts, the memory map, the
/// pointers and the hashes.
fn write(filters: &[Filter]) -> Result<Vec<u8>> {
    let mut v = vec![0u8; 0x40];
    // what may not lie across two memory blocks: start and end
    let mut parts = vec![(0, 0x40)];
    let mut add = |v: &mut Vec<u8>, b: &[u8]| {
        v.resize(v.len().next_multiple_of(16), 0);
        let at = v.len();
        v.extend(b);
        parts.push((at, v.len()));
        at
    };
    let put = |v: &mut Vec<u8>, o: usize, b: &[u8]| v[o..o + b.len()].copy_from_slice(b);
    let to = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
    let counts = |n: usize| [(n as u16).to_le_bytes(), (n as u16).to_le_bytes()].concat();
    let mut lists = Vec::new();
    for f in filters {
        let b: Vec<u8> = f.entries.iter().flat_map(|e| {
            let mut b = [0u8; 0x30];
            b[..4].copy_from_slice(&e.bone.to_le_bytes());
            b[4..8].copy_from_slice(&e.weight.to_le_bytes());
            b[0x28..0x2C].copy_from_slice(&e.kind.to_le_bytes());
            b[0x2C] = e.flags;
            b
        }).collect();
        lists.push(if b.is_empty() { 0 } else { add(&mut v, &b) });
    }
    let objects: Vec<usize> = filters.iter().zip(&lists).map(|(f, &list)| {
        let x = add(&mut v, &[0; 0x40]);
        put(&mut v, x + 8, &1u32.to_le_bytes());
        put(&mut v, x + 0x0C, &f.signature.to_le_bytes());
        put(&mut v, x + 0x10, &14u32.to_le_bytes());
        if !f.entries.is_empty() {
            put(&mut v, x + 0x28, &to(list));
            put(&mut v, x + 0x30, &counts(f.entries.len()));
        }
        x
    }).collect();
    for ((f, &x), &list) in filters.iter().zip(&objects).zip(&lists) {
        let name = format!("pack:/{}.iff", f.name);
        let texts = f.entries.iter().enumerate().flat_map(|(i, e)| [(list + 0x30 * i + 8, &e.names), (list + 0x30 * i + 0x18, &e.within)]);
        for (o, s) in [(x + 0x18, &name)].into_iter().chain(texts).filter(|t| !t.1.is_empty()) {
            let at = add(&mut v, &[s.as_bytes(), &[0]].concat());
            put(&mut v, o, &to(at));
            put(&mut v, o + 8, &[(s.len() as u16).to_le_bytes(), (s.len() as u16 + 1).to_le_bytes()].concat());
        }
    }
    // the memory map has room for the two blocks there can be
    let map = add(&mut v, &[0; 0x20]);
    let pointers = add(&mut v, &objects.iter().flat_map(|&x| to(x)).collect::<Vec<_>>());
    let hashes = add(&mut v, &filters.iter().flat_map(|f| joaat(&f.name).to_le_bytes()).collect::<Vec<_>>());
    put(&mut v, 0x08, &to(map));
    put(&mut v, 0x18, &1u64.to_le_bytes());
    if !filters.is_empty() {
        put(&mut v, 0x20, &to(hashes));
        put(&mut v, 0x28, &counts(filters.len()));
        put(&mut v, 0x30, &to(pointers));
        put(&mut v, 0x38, &counts(filters.len()));
    }
    let len = vicerpf_core::write::grown(v.len(), v.len(), &parts);
    ensure!(len < 0x1000_0000, "the filters take {} MB, more than one file holds", len >> 20);
    v.resize(len, 0);
    put(&mut v, map + 8, &[crate::ytd::map_blocks(len) as u8]);
    Ok(v)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const TEXT: &str = r#"{"filters": [
        {"name": "arms_only", "entries": [
            {"bone": "skel_r_hand", "kind": "bonerotation", "weight": 0.5},
            {"bone": "skel_l_hand", "kind": "bonerotation", "weight": 1},
            {"bone": "0x00000007", "kind": "bonetranslation", "weight": -2.25}]},
        {"name": "all_but_the_head", "entries": [
            {"bone": "skel_head", "below": true, "self": false, "weight": 0},
            {"bones": "SKEL_*", "below": true, "bones_below": "SKEL_L_*", "weight": 0.1},
            {"weight": 1}]},
        {"name": "nothing", "entries": []}]}"#;

    pub(crate) fn made_up() -> Vec<u8> {
        write(&parse(TEXT).unwrap()).unwrap()
    }

    fn json(d: &[u8]) -> String {
        to_json(d, &Dict(&|h| ["skel_r_hand", "skel_l_hand"].iter().find(|n| joaat(n) == h).map(|n| n.to_string()))).unwrap()
    }

    #[test]
    fn a_frame_filter_goes_there_and_back() {
        let d = made_up();
        let f = read(&d).unwrap();
        assert_eq!(f, parse(TEXT).unwrap());
        assert!(f.windows(2).all(|w| joaat(&w[0].name) < joaat(&w[1].name)));
        let by = |n: &str| f.iter().find(|f| f.name == n).unwrap();
        // both said, so by kind and bone; with an entry for any bone, as given
        assert!(by("arms_only").entries.windows(2).all(|w| (w[0].kind, w[0].bone) < (w[1].kind, w[1].bone)));
        let e = &by("all_but_the_head").entries;
        assert_eq!(e.iter().map(|e| e.flags).collect::<Vec<_>>(), [6, 3, 0]);
        assert_eq!((e[2].bone, e[2].kind), (ANY, 0));
        let text = json(&d);
        assert!(text.contains(r#"{"bone": "skel_l_hand", "kind": "bonerotation", "weight": 1}"#), "{text}");
        assert!(text.contains(&format!(r#"{{"bone": "0x{:08X}", "below": true, "self": false, "weight": 0}}"#, joaat("skel_head"))), "{text}");
        assert!(text.contains(r#"{"bones": "SKEL_*", "below": true, "bones_below": "SKEL_L_*", "weight": 0.1}"#), "{text}");
        assert!(from_json(&d, &text).unwrap() == d);
        // the same bytes too when the file was laid out in another way
        let mut other = d.clone();
        other.resize(d.len() + 32, 0);
        assert!(from_json(&other, &text).unwrap() == other);
        // one weight changed: that filter's signature only
        let new = read(&from_json(&d, &text.replace("\"weight\": 0.5", "\"weight\": 0.25")).unwrap()).unwrap();
        for (a, b) in f.iter().zip(&new) {
            assert_eq!(a.signature != b.signature, a.name == "arms_only", "{}", a.name);
            assert_eq!(b.signature, signature(&b.entries));
        }
        assert!(read(&from_json(&d, r#"{"filters": []}"#).unwrap()).unwrap().is_empty());
    }

    #[test]
    fn the_signature_of_a_frame_filter() {
        let crc = |b: &[u8]| {
            let mut h = flate2::Crc::new();
            h.update(b);
            h.sum()
        };
        // CRC32 of the 13 bytes 0000803F 04030201 00 08070605
        let e = Entry { bone: 0x01020304, weight: 1.0, names: String::new(), within: String::new(), kind: 0x05060708, flags: 0 };
        assert_eq!(signature(&[e.clone()]), crc(&[0, 0, 0x80, 0x3F, 4, 3, 2, 1, 0, 8, 7, 6, 5]));
        assert_eq!(signature(&[]), 0);
        let named = Entry { names: "SKEL_*".into(), flags: 1, ..e };
        assert_eq!(signature(&[named]), crc(b"SKEL_*\0\0\x80\x3F\x04\x03\x02\x01\x01\x08\x07\x06\x05"));
    }

    #[test]
    fn a_frame_filter_with_a_mistake_is_refused() {
        for (from, to, says) in [
            ("\"weight\": 0.5", "\"wieght\": 0.5", "wieght is not known here"),
            ("\"self\": false", "\"self\": false, \"flags\": 2", "flags say something else"),
            (", \"weight\": 0.5", "", "it has no weight"),
            ("\"weight\": 0.5", "\"weight\": 1e60", "its weight is too large"),
            ("0x00000007", "0x7", "is not a hash"),
            ("\"nothing\"", "\"Arms_Only\"", "two filters are named"),
            ("\"below\": true", "\"below\": 1", "below is not true or false"),
            ("\"filters\"", "\"filter\"", "no filters in it"),
        ] {
            assert!(TEXT.contains(from), "{from}");
            let e = format!("{:#}", parse(&TEXT.replacen(from, to, 1)).unwrap_err());
            assert!(e.contains(says), "{says}: {e}");
        }
    }

    #[test]
    fn one_edited_frame_filter_file_goes_into_the_entry() {
        let d = made_up();
        let dir = std::env::temp_dir().join(format!("vicerpf-framefilter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.zfd.json");
        std::fs::write(&file, json(&d).replace("\"weight\": 0.5", "\"weight\": 0.75")).unwrap();
        let one = (".json".to_string(), file.clone());
        let entry = |files: &[(String, std::path::PathBuf)]| crate::unconvert::entry(&[], &vicerpf_core::platform::XBOX_SERIES, &d, "a.zfd", d.len() as u64, files);
        let new = read(&entry(std::slice::from_ref(&one)).unwrap()).unwrap();
        assert!(new.iter().flat_map(|f| &f.entries).any(|e| e.weight == 0.75));
        let e = format!("{:#}", entry(&[one.clone(), one]).unwrap_err());
        assert!(e.contains("more than one .json file"), "{e}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_large_frame_filter_file_has_no_part_across_two_memory_blocks() {
        let mut f = parse(TEXT).unwrap();
        for i in 0..40 {
            let entries = (0..100 + i).map(|b| Entry { bone: b, weight: 1.0, names: String::new(), within: String::new(), kind: 1, flags: 0 }).collect();
            f.push(Filter { name: format!("filter_{i}"), signature: 0, entries });
        }
        f.sort_by_key(|f| joaat(&f.name));
        let d = write(&f).unwrap();
        assert!(d.len() > 0x1_0000);
        assert!(read(&d).unwrap() == f);
        let blocks = d[ptr(&d, 8).unwrap() + 8] as usize;
        assert_eq!(blocks, crate::ytd::map_blocks(d.len()));
        let lists = objects(&d).unwrap().into_iter().map(|(_, x)| (ptr(&d, x + 0x28).unwrap_or(0), 0x30 * u16_at(&d, x + 0x30).unwrap() as usize));
        assert!(vicerpf_core::write::cut_part(d.len(), 0, lists).is_none());
    }

    #[test]
    fn a_damaged_frame_filter_does_not_stop_the_program() {
        let d = made_up();
        for i in 0..d.len() {
            for v in [0, 0xFF, d[i] ^ 0x80] {
                let mut b = d.clone();
                b[i] = v;
                let _ = to_json(&b, &Dict(&|_| None));
            }
            let _ = to_json(&d[..i], &Dict(&|_| None));
        }
    }

    /// Every `.zfd` of the game goes to JSON and back to the same bytes, its signatures are the ones worked out here, and
    /// a file laid out anew reads as the same filters.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn game_frame_filters() {
        crate::tests::every(&["fd"], |name, d, virt| {
            ensure!(d.len() == virt, "{name} has a physical block");
            let f = read(d)?;
            for f in &f {
                ensure!(signature(&f.entries) == f.signature, "{}: signature {:08X}, not {:08X}", f.name, signature(&f.entries), f.signature);
            }
            let text = to_json(d, &Dict(&|_| None))?;
            ensure!(from_json(d, &text)? == d, "other bytes");
            ensure!(parse(&text)? == f, "other filters");
            let new = write(&f)?;
            ensure!(read(&new)? == f, "laid out anew it reads as other filters");
            Ok(())
        });
    }
}
