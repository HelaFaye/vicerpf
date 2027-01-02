//! Text tables (`data/lang/*.rpf` entries, the game's dialogue and UI strings) to key -> text, and back.
//!
//! An entry is a resource whose virtual block (pointers 0x50000000 + offset) starts with a header
//! (`0DRP` at +0x10; it is a PSO resource, 0x144DA6330). The header holds the structure schemas at
//! +0x28 (count u16 +0x48), the enum schemas at +0x30 (count u16 +0x4A) and the structure arrays, which
//! this module calls regions, at +0x38 (count u16 +0x4C), 16 bytes each: { u32 kind, u32 size,
//! u64 pointer }. u16 +0x4E is the used size in 4 KiB pages, 0 when all pages are in use: after
//! placing a resource the loader frees what lies past it (0x142593560; 0x14089AE90). The kinds seen:
//!
//! - 0x10: a page of strings, UTF-8, each ending in 0; a table has one page per MiB of text, in order;
//! - 0xA8478889: the values, 16 bytes each, { u64 0, u64 string offset << 20 | (4 + page) };
//! - 0x0101: a hash map in groups of 16 (a power of two of them): 16 control bytes (0x80 empty, else the
//!   key's low 7 bits), then 16 slots { u32 key, u32 0, u64 value index << 24 | 1 }. A key's home
//!   group is (key >> 7) & (groups - 1); a key goes into the first group from its home, going on one
//!   group at a time, that has an empty slot, which is where a lookup stops. Checked on every table of
//!   the package (`every_table_s_map_is_laid_out_as_this_module_writes_it`).
//!   A slot whose last u64 ends in 5 rather than 1 (50 of the 362 of one table) points elsewhere, not at
//!   a string value: not a text, and left alone;
//! - 0x99331089: the root, { u32 groups, u32 slots in use, u32 string pages, u32 0 }.
//!
//! The keys are 32-bit hashes of the labels (joaat), which are not stored.

use anyhow::{bail, ensure, Context, Result};
use std::collections::HashMap;

fn rd32(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}
fn rd64(d: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(d.get(o..o + 8)?.try_into().ok()?))
}

/// Whether `d` has a text table's header.
pub fn is_table(d: &[u8]) -> bool {
    d.get(0x10..0x14) == Some(b"0DRP")
}

/// A table's layout: string pages (region record, offset, size), and key -> the offset of its
/// value's string word.
struct Layout {
    pages: Vec<(usize, usize, usize)>,
    keys: Vec<(u32, usize)>,
    /// the values (region record, offset, size), the map (offset, size) and the root, where there is one
    values: (usize, usize, usize),
    map: (usize, usize),
    root: Option<usize>,
}

/// The most a string page holds: a string's offset in its page has 20 bits.
const PAGE: usize = 0x10_0000;

/// The size of one group of the map: 16 control bytes and 16 slots of 16 bytes.
const GROUP: usize = 16 + 16 * 16;

fn layout(d: &[u8]) -> Result<Option<Layout>> {
    ensure!(is_table(d), "not a text table");
    let ptr = |p: u64| -> Result<usize> {
        ensure!(p >= 0x5000_0000 && ((p - 0x5000_0000) as usize) < d.len(), "pointer 0x{p:x} out of range");
        Ok((p - 0x5000_0000) as usize)
    };
    let regions = ptr(rd64(d, 0x38).context("short header")?)?;
    let n = u16::from_le_bytes(d.get(0x4C..0x4E).context("short header")?.try_into()?) as usize;
    ensure!(n < 64, "{n} regions");
    let (mut pages, mut values, mut map, mut root) = (Vec::new(), None, None, None);
    for i in 0..n {
        let o = regions + 16 * i;
        let (kind, size, at) = (rd32(d, o).context("short region")?, rd32(d, o + 4).context("short region")? as usize, ptr(rd64(d, o + 8).context("short region")?)?);
        ensure!(at + size <= d.len(), "region out of range");
        match kind {
            0x10 => pages.push((o, at, size)),
            0xA847_8889 => values = Some((o, at, size)),
            0x0101 => map = Some((at, size)),
            0x9933_1089 if size >= 16 => root = Some(at),
            _ => {}
        }
    }
    let (false, Some((v_rec, v_at, v_len)), Some((m_at, m_len))) = (pages.is_empty(), values, map) else { return Ok(None) };
    // the slots: control bytes ahead of them hold no record of this shape (key, 0, index << 24 | 1)
    let mut keys = Vec::new();
    let mut o = m_at;
    while o + 16 <= m_at + m_len {
        let (key, zero, v) = (rd32(d, o).unwrap(), rd32(d, o + 4).unwrap(), rd64(d, o + 8).unwrap());
        if zero == 0 && v & 0xFF_FFFF == 1 && ((v >> 24) as usize) < v_len / 16 {
            keys.push((key, v_at + 16 * (v >> 24) as usize + 8));
        }
        o += 16;
    }
    Ok(Some(Layout { pages, keys, values: (v_rec, v_at, v_len), map: (m_at, m_len), root }))
}

impl Layout {
    /// The string a value's word points at; None for a value that is not a string.
    fn text<'a>(&self, d: &'a [u8], word: u64) -> Result<Option<&'a [u8]>> {
        let Some(page) = (word & 0xF_FFFF).checked_sub(4) else { return Ok(None) };
        let &(_, at, len) = self.pages.get(page as usize).with_context(|| format!("string page {page} is missing"))?;
        let s = d.get(at + (word >> 20) as usize..at + len).context("string out of range")?;
        Ok(Some(&s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())]))
    }

    /// Where in the table a value's string starts; None for a value that is not a string.
    fn place(&self, word: u64) -> Option<usize> {
        let page = (word & 0xF_FFFF).checked_sub(4)?;
        Some(self.pages.get(page as usize)?.1 + (word >> 20) as usize)
    }
}

/// key -> text, by key; None when the entry is a resource of this kind holding no strings.
pub fn entries(d: &[u8]) -> Result<Option<Vec<(u32, String)>>> {
    let Some(l) = layout(d)? else { return Ok(None) };
    let mut out = Vec::new();
    for &(key, w) in &l.keys {
        if let Some(t) = l.text(d, rd64(d, w).unwrap())? {
            out.push((key, String::from_utf8_lossy(t).into_owned()));
        }
    }
    out.sort_unstable_by_key(|e| e.0);
    out.dedup_by_key(|e| e.0);
    Ok(Some(out))
}

/// `d` with the texts of `edits` (key, text) put in; the same bytes when every text is already the
/// table's. A text that fits the label's own bytes goes over them, and the table keeps its size. Other
/// new texts go at the end of the last string page, which moves to the end of the resource; when they do
/// not fit its 1 MiB, every text is written again into the table's own pages (repacked), and only past
/// those into new pages after it, whose records go in after the last page's, the records moved to the end too,
/// and the resource is zero-padded to a multiple of 64 KiB (under 32 MiB); +0x4E becomes 0, so nothing
/// is trimmed (the moved page lies past where a nonzero used size would cut). A key the table does not
/// have is a new label: a value for it goes at the end of the values, which move to the end of the
/// resource too, its key into the map (`insert`, which keeps the map at most 7/8 full) and the root's
/// count of slots in use goes up. Every other byte stays.
pub fn apply(d: &[u8], edits: &[(u32, String)]) -> Result<Vec<u8>> {
    let l = layout(d)?.context("this text table holds no strings")?;
    let slots: HashMap<u32, usize> = l.keys.iter().copied().collect();
    let (record, last_at, last_len) = *l.pages.last().unwrap();
    let kind = 4 + l.pages.len() as u64 - 1;
    let mut page = d[last_at..last_at + last_len].to_vec();
    let (mut words, mut added) = (Vec::new(), Vec::new());
    // An edit that equals the table's own text changes nothing (a mod that ships the whole table with
    // one label changed must not undo another mod's labels). Of the edits that do change a label, the
    // last counts (a later mod's): an earlier text would stay in the page with nothing pointing at it.
    let mut last: HashMap<u32, usize> = HashMap::new();
    for (i, (key, text)) in edits.iter().enumerate() {
        match slots.get(key) {
            Some(&w) if l.text(d, rd64(d, w).unwrap())? == Some(text.as_bytes()) => {}
            _ => {
                last.insert(*key, i);
            }
        }
    }
    // A text no longer than the old one, whose bytes no other label points into, goes over the old one
    // (the rest zeroed): the table keeps its size, so its archive can be written in place and keep its
    // signature. The others go into the last page, copied after these.
    let mut out = d.to_vec();
    let mut starts: Vec<(usize, u32)> = l.keys.iter().filter_map(|&(k, w)| Some((l.place(rd64(d, w)?)?, k))).collect();
    starts.sort_unstable();
    let new_text = |k: u32| last.get(&k).map(|&i| edits[i].1.as_str());
    let mut rest = Vec::new();
    for (i, (key, text)) in edits.iter().enumerate() {
        if last.get(key) != Some(&i) {
            continue;
        }
        ensure!(!text.as_bytes().contains(&0), "label 0x{key:08X}: the text holds a NUL");
        let at = slots.get(key).and_then(|&w| Some((l.place(rd64(d, w)?)?, l.text(d, rd64(d, w)?).ok()??.len())));
        match at {
            // its own: every label that starts in it starts where it does and is given the same text (one
            // string, as "Settings", may be several labels'), and none starts before it and runs on into it
            Some((s, old))
                if text.len() <= old
                    && starts[starts.partition_point(|x| x.0 < s)..starts.partition_point(|x| x.0 < s + old)].iter().all(|&(p, k)| p == s && new_text(k) == Some(text.as_str()))
                    && (d[s - 1] == 0 || l.pages.iter().any(|p| p.1 == s)) =>
            {
                out[s..s + text.len()].copy_from_slice(text.as_bytes());
                out[s + text.len()..s + old].fill(0);
            }
            _ => rest.push(i),
        }
    }
    page.copy_from_slice(&out[last_at..last_at + last_len]);
    // a text goes into the last page while it fits in 1 MiB (issue #10). When the new texts do not fit, every
    // text of the table is written again into its own pages, the old texts nothing points at dropped, and a
    // new page comes only when they fill the pages the table has: the game reads 4 pages (Russian global
    // ships 4) but crashed on English global given 5 (V34, 2026-12-19).
    let mut more: Vec<Vec<u8>> = Vec::new();
    let need = page.len() + rest.iter().map(|&i| edits[i].1.len() + 1).sum::<usize>();
    // a repack moves every string, so only where every slot of the map is a text's
    let only_texts = l.map.1 % GROUP == 0
        && (0..l.map.1 / GROUP).all(|g| {
            let b = l.map.0 + GROUP * g;
            (0..16).all(|s| out[b + s] == 0x80 || (rd32(&out, b + 16 + 16 * s + 4) == Some(0) && rd64(&out, b + 16 + 16 * s + 8).is_some_and(|v| v & 0xFF_FFFF == 1)))
        });
    let rest = if need > PAGE && only_texts {
        let n_old = l.pages.len();
        let new_texts: HashMap<u32, &str> = rest.iter().map(|&i| (edits[i].0, edits[i].1.as_str())).collect();
        // every label's text after the edits, in the order the strings lie now
        let mut all: Vec<(usize, usize, Vec<u8>)> = Vec::new();
        for &(key, w) in &l.keys {
            let word = rd64(&out, w).unwrap();
            let Some(place) = l.place(word) else { continue };
            let text = match new_texts.get(&key) {
                Some(t) => t.as_bytes().to_vec(),
                None => l.text(&out, word)?.with_context(|| format!("label 0x{key:08X}: its string is missing"))?.to_vec(),
            };
            all.push((place, w, text));
        }
        all.sort_by_key(|a| a.0);
        let mut bufs: Vec<Vec<u8>> = vec![Vec::new()];
        let mut seen: HashMap<Vec<u8>, u64> = HashMap::new();
        // the pages before the last keep their place and size; the last and new ones hold up to 1 MiB
        let cap = |i: usize| if i + 1 < n_old { l.pages[i].2 } else { PAGE };
        let mut put = |text: &[u8]| -> Result<u64> {
            if let Some(&word) = seen.get(text) {
                return Ok(word);
            }
            ensure!(text.len() < PAGE, "a text alone passes 1 MiB");
            if bufs.last().unwrap().len() + text.len() + 1 > cap(bufs.len() - 1) {
                bufs.push(Vec::new());
            }
            let i = bufs.len() - 1;
            let b = bufs.last_mut().unwrap();
            let word = (b.len() as u64) << 20 | (4 + i as u64);
            b.extend_from_slice(text);
            b.push(0);
            seen.insert(text.to_vec(), word);
            Ok(word)
        };
        for (_, w, text) in &all {
            words.push((*w, put(text)?));
        }
        for &i in &rest {
            let (key, text) = &edits[i];
            if !slots.contains_key(key) {
                added.push((*key, put(text.as_bytes()).with_context(|| format!("label 0x{key:08X}"))?));
            }
        }
        while bufs.len() < n_old {
            bufs.push(Vec::new());
        }
        for (i, b) in bufs.iter().enumerate().take(n_old - 1) {
            let (_, at, len) = l.pages[i];
            out[at..at + len].fill(0);
            out[at..at + b.len()].copy_from_slice(b);
        }
        more = bufs.split_off(n_old);
        page = bufs.pop().unwrap();
        Vec::new()
    } else {
        rest
    };
    for (key, text) in rest.into_iter().map(|i| &edits[i]) {
        ensure!(text.len() < PAGE, "label 0x{key:08X}: its text alone passes 1 MiB");
        let cur = more.last().map_or(page.len(), |p| p.len());
        if cur + text.len() + 1 > PAGE {
            more.push(Vec::new());
        }
        let k = kind + more.len() as u64;
        let p = more.last_mut().unwrap_or(&mut page);
        let word = (p.len() as u64) << 20 | k;
        match slots.get(key) {
            Some(&w) => words.push((w, word)),
            None => added.push((*key, word)),
        }
        p.extend_from_slice(text.as_bytes());
        p.push(0);
    }
    if words.is_empty() && added.is_empty() {
        return Ok(out);
    }
    out.resize(out.len().next_multiple_of(16), 0);
    let at = out.len();
    out.extend_from_slice(&page);
    out[record + 4..record + 8].copy_from_slice(&(page.len() as u32).to_le_bytes());
    out[record + 8..record + 16].copy_from_slice(&(0x5000_0000 + at as u64).to_le_bytes());
    let mut new_pages = Vec::new();
    for p in &more {
        out.resize(out.len().next_multiple_of(16), 0);
        new_pages.push((p.len(), out.len()));
        out.extend_from_slice(p);
    }
    for (w, word) in words {
        out[w..w + 8].copy_from_slice(&word.to_le_bytes());
    }
    if !added.is_empty() {
        let root = l.root.context("this table has no root record (0x99331089): labels cannot be added to it")?;
        let ((v_rec, v_at, v_len), (m_at, m_len)) = (l.values, l.map);
        let groups = m_len / GROUP;
        ensure!(m_len % GROUP == 0 && groups.is_power_of_two(), "its label map is not laid out in groups of 16: labels cannot be added to it");
        // every slot in use counts, a text's or not
        let n = v_len / 16;
        let keys = (0..groups).map(|g| out[m_at + GROUP * g..m_at + GROUP * g + 16].iter().filter(|&&c| c != 0x80).count()).sum::<usize>();
        ensure!(keys + added.len() <= groups * 16 * 7 / 8, "the table's label map holds {} labels: {} more would fill it past 7/8 ({} at most)", keys, added.len(), (groups * 16 * 7 / 8).saturating_sub(keys));
        // the values as edited above: an edited label's new word moves with them
        let mut values = out[v_at..v_at + v_len].to_vec();
        for (j, &(key, word)) in added.iter().enumerate() {
            values.extend_from_slice(&0u64.to_le_bytes());
            values.extend_from_slice(&word.to_le_bytes());
            insert(&mut out[m_at..m_at + m_len], key, (n + j) as u64);
        }
        out.resize(out.len().next_multiple_of(16), 0);
        let v_new = out.len();
        out.extend_from_slice(&values);
        out[v_rec + 4..v_rec + 8].copy_from_slice(&(values.len() as u32).to_le_bytes());
        out[v_rec + 8..v_rec + 16].copy_from_slice(&(0x5000_0000 + v_new as u64).to_le_bytes());
        out[root + 4..root + 8].copy_from_slice(&((keys + added.len()) as u32).to_le_bytes());
    }
    if !new_pages.is_empty() {
        // new pages need records of their own, right after the last page's: a string's word names its page
        // as 4 + its number, which is also its record's place + 1 (the pages are records 3, 4, 5, ...). So
        // the records go, with the new ones put in, to the end of the resource, and the root counts them.
        let root = l.root.context("this table has no root record (0x99331089): string pages cannot be added to it")?;
        let regions = (rd64(&out, 0x38).unwrap() - 0x5000_0000) as usize;
        let n = u16::from_le_bytes(out[0x4C..0x4E].try_into()?) as usize;
        let after = (record - regions) / 16 + 1;
        ensure!(after as u64 == kind, "the table's string pages are not its records 3, 4, 5, ...: string pages cannot be added to it");
        let mut recs = out[regions..regions + 16 * after].to_vec();
        for &(len, p) in &new_pages {
            recs.extend_from_slice(&0x10u32.to_le_bytes());
            recs.extend_from_slice(&(len as u32).to_le_bytes());
            recs.extend_from_slice(&(0x5000_0000 + p as u64).to_le_bytes());
        }
        recs.extend_from_slice(&out[regions + 16 * after..regions + 16 * n]);
        out.resize(out.len().next_multiple_of(16), 0);
        let r = out.len();
        out.extend_from_slice(&recs);
        out[0x38..0x40].copy_from_slice(&(0x5000_0000 + r as u64).to_le_bytes());
        out[0x4C..0x4E].copy_from_slice(&((n + new_pages.len()) as u16).to_le_bytes());
        let pages = rd32(&out, root + 8).unwrap() + new_pages.len() as u32;
        out[root + 8..root + 12].copy_from_slice(&pages.to_le_bytes());
    }
    // The game pours the chunks into the resource's blocks, and a block is stored as its whole 64 KiB
    // part and the rest (core/src/write.rs): nothing may cross the end of that part. A whole number of
    // 64 KiB is one chunk, so the grown table is padded to that.
    out.resize(out.len().next_multiple_of(0x1_0000), 0);
    ensure!(out.len() < 0x200_0000, "the table would pass 32 MiB");
    out[0x4E..0x50].fill(0);
    Ok(out)
}

/// `key` into `map` (groups of 16, a power of two of them) for value `index`: the first empty slot of
/// the first group from its home group that has one, as the game's own tables are filled. The caller
/// keeps the map at most 7/8 full, so there is one.
fn insert(map: &mut [u8], key: u32, index: u64) {
    let groups = map.len() / GROUP;
    let home = (key as usize >> 7) & (groups - 1);
    for j in 0..groups {
        let g = GROUP * ((home + j) & (groups - 1));
        if let Some(s) = map[g..g + 16].iter().position(|&c| c == 0x80) {
            map[g + s] = (key & 0x7F) as u8;
            let at = g + 16 + 16 * s;
            map[at..at + 4].copy_from_slice(&key.to_le_bytes());
            map[at + 4..at + 8].fill(0);
            map[at + 8..at + 16].copy_from_slice(&(index << 24 | 1).to_le_bytes());
            return;
        }
    }
    unreachable!("a map at most 7/8 full has an empty slot");
}

/// The value index of `key` as the game finds it: the slots of its home group whose control byte is its
/// low 7 bits, then the next group while the group is full.
#[cfg(test)]
fn lookup(map: &[u8], key: u32) -> Option<u64> {
    let groups = map.len() / GROUP;
    let home = (key as usize >> 7) & (groups - 1);
    for j in 0..groups {
        let g = GROUP * ((home + j) & (groups - 1));
        for s in 0..16 {
            let at = g + 16 + 16 * s;
            if map[g + s] == (key & 0x7F) as u8 && rd32(map, at) == Some(key) {
                return Some(rd64(map, at + 8).unwrap() >> 24);
            }
        }
        if map[g..g + 16].contains(&0x80) {
            return None;
        }
    }
    None
}

/// The JSON `convert` writes (label or 0xHASH -> text) as (key, text). A label given twice is refused: only one text can be meant.
pub fn from_json(json: &[u8]) -> Result<Vec<(u32, String)>> {
    let map: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(json).context("not a JSON object")?;
    let key = |k: &str| match k.strip_prefix("0x").and_then(|h| u32::from_str_radix(h, 16).ok()) {
        Some(h) if k.len() == 10 => h,
        _ => vicerpf_core::hash::joaat(k),
    };
    let mut seen = std::collections::HashMap::new();
    for k in keys(json)? {
        if let Some(first) = seen.insert(key(&k), k.clone()) {
            ensure!(first != k, "label {k} is there twice: keep one of them");
            bail!("{first} and {k} are the same label: keep one of them");
        }
    }
    map.into_iter().map(|(k, v)| Ok((key(&k), v.as_str().with_context(|| format!("{k}: not a string"))?.to_string()))).collect()
}

/// The keys of a JSON object that is known to read, each as often as it is there (a `Map` keeps the last of two).
fn keys(json: &[u8]) -> Result<Vec<String>> {
    let (mut out, mut depth, mut i) = (Vec::new(), 0, 0);
    while i < json.len() {
        match json[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b'"' => {
                let start = i;
                i += 1;
                while json[i] != b'"' {
                    i += if json[i] == b'\\' { 2 } else { 1 };
                }
                if depth == 1 && json[i + 1..].iter().find(|c| !c.is_ascii_whitespace()) == Some(&b':') {
                    out.push(serde_json::from_slice(&json[start..=i])?);
                }
            }
            _ => {}
        }
        i += 1;
    }
    Ok(out)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A table of one string, laid out as the game's are.
    pub fn table() -> Vec<u8> {
        let mut d = vec![0u8; 0x1E0];
        d[0x10..0x14].copy_from_slice(b"0DRP");
        let p = |o: u64| 0x5000_0000 + o;
        d[0x38..0x40].copy_from_slice(&p(0x60).to_le_bytes());
        d[0x48..0x4C].copy_from_slice(&3u32.to_le_bytes());
        d[0x4C..0x4E].copy_from_slice(&4u16.to_le_bytes());
        // the map is one group (16 control bytes, 16 slots), the root { groups, values, pages, 0 }
        let regions = [(0x10u32, 5u32, 0xA0u64), (0xA847_8889, 16, 0xB0), (0x0101, GROUP as u32, 0xC0), (0x9933_1089, 16, 0x1D0)];
        for (i, (k, s, at)) in regions.iter().enumerate() {
            let o = 0x60 + 16 * i;
            d[o..o + 4].copy_from_slice(&k.to_le_bytes());
            d[o + 4..o + 8].copy_from_slice(&s.to_le_bytes());
            d[o + 8..o + 16].copy_from_slice(&p(*at).to_le_bytes());
        }
        d[0xA0..0xA5].copy_from_slice(b"Cash\0");
        d[0xB8..0xC0].copy_from_slice(&4u64.to_le_bytes()); // string at offset 0
        d[0xC0..0xD0].fill(0x80); // control bytes
        d[0xC0] = 0x7C40_7083u32 as u8 & 0x7F;
        d[0xD0..0xD4].copy_from_slice(&0x7C40_7083u32.to_le_bytes());
        d[0xD8..0xE0].copy_from_slice(&1u64.to_le_bytes()); // value 0
        d[0x1D0..0x1DC].copy_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
        d
    }

    #[test]
    fn a_table_maps_its_key_to_its_string() {
        assert_eq!(entries(&table()).unwrap().unwrap(), vec![(0x7C40_7083, "Cash".to_string())]);
    }

    #[test]
    fn edits_round_trip() {
        let d = table();
        assert_eq!(apply(&d, &[(0x7C40_7083, "Cash".into())]).unwrap(), d, "an unchanged text leaves the table as it is");
        let e = apply(&d, &[(0x7C40_7083, "Money money".into())]).unwrap();
        assert_eq!(entries(&e).unwrap().unwrap(), vec![(0x7C40_7083, "Money money".to_string())]);
        assert_eq!(e.len() % 16, 0);
        // two edits of one label (two mods): the later one is the label's text, and the earlier text is
        // not left in the page
        let two = apply(&d, &[(0x7C40_7083, "LOSER-TEXT".into()), (0x7C40_7083, "Money money".into())]).unwrap();
        assert_eq!(two, e);
        assert!(!two.windows(10).any(|w| w == b"LOSER-TEXT"));
        // a later file that holds the table's own text for the label (a whole table with another label
        // changed) does not undo the edit
        assert_eq!(apply(&d, &[(0x7C40_7083, "Money money".into()), (0x7C40_7083, "Cash".into())]).unwrap(), e);
        // a grown table is not trimmed: its used size (+0x4E) is 0; one left alone keeps it
        let mut used = d.clone();
        used[0x4E..0x50].copy_from_slice(&1u16.to_le_bytes());
        assert_eq!(apply(&used, &[(0x7C40_7083, "Cash".into())]).unwrap(), used);
        assert_eq!(apply(&used, &[(0x7C40_7083, "Money money".into())]).unwrap()[0x4E..0x50], [0, 0]);
        // a label twice, also by its hash or in another letter case; a text that looks like a label is none
        let twice = |j: &str| from_json(j.as_bytes()).unwrap_err().to_string();
        assert_eq!(twice(r#"{"cash": "a", "b": "x", "cash" : "c"}"#), "label cash is there twice: keep one of them");
        assert_eq!(twice(r#"{"cash": "a", "CASH": "a"}"#), "cash and CASH are the same label: keep one of them");
        assert_eq!(twice(&format!(r#"{{"cash": "a", "0x{:08X}": "b"}}"#, vicerpf_core::hash::joaat("cash"))), format!("cash and 0x{:08X} are the same label: keep one of them", vicerpf_core::hash::joaat("cash")));
        assert_eq!(from_json(br#"{"cash": "b", "b": "say \"cash\": {", "c": "cash"}"#).unwrap().len(), 3);
        assert_eq!(from_json(br#"{"0x7C407083": "a", "cash": "b"}"#).unwrap(), vec![(0x7C40_7083, "a".into()), (vicerpf_core::hash::joaat("cash"), "b".into())]);
    }

    /// A text that fits the label's own bytes goes over them and the table keeps its size; one whose bytes
    /// another label shares (a tail of its text) goes to the end, so the other keeps its text.
    #[test]
    fn a_text_that_fits_is_written_in_place() {
        let d = table();
        let e = apply(&d, &[(0x7C40_7083, "Dosh".into())]).unwrap();
        assert_eq!((e.len(), &e[0xA0..0xA5]), (d.len(), &b"Dosh\0"[..]));
        let e = apply(&d, &[(0x7C40_7083, "Ca".into())]).unwrap();
        assert_eq!((e.len(), &e[0xA0..0xA5], entries(&e).unwrap().unwrap()), (d.len(), &b"Ca\0\0\0"[..], vec![(0x7C40_7083, "Ca".to_string())]));
        // a second label, 0x1234, on the tail "ash" of "Cash": the values move past the end and grow to two
        let mut s = d.clone();
        let v = s.len();
        s.extend_from_slice(&[0u64, 4, 0, 1 << 20 | 4].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>());
        s[0x70 + 4..0x70 + 8].copy_from_slice(&32u32.to_le_bytes());
        s[0x70 + 8..0x70 + 16].copy_from_slice(&(0x5000_0000 + v as u64).to_le_bytes());
        s[0xC1] = 0x34;
        s[0xE0..0xE4].copy_from_slice(&0x1234u32.to_le_bytes());
        s[0xE8..0xF0].copy_from_slice(&(1u64 << 24 | 1).to_le_bytes());
        assert_eq!(entries(&s).unwrap().unwrap(), vec![(0x1234, "ash".to_string()), (0x7C40_7083, "Cash".to_string())]);
        for (k, t) in [(0x7C40_7083, "Dosh"), (0x1234, "ump")] {
            let e = apply(&s, &[(k, t.into())]).unwrap();
            assert!(e.len() > s.len(), "{t}: appended");
            let want = if k == 0x1234 { [(0x1234, "ump"), (0x7C40_7083, "Cash")] } else { [(0x1234, "ash"), (0x7C40_7083, "Dosh")] };
            assert_eq!(entries(&e).unwrap().unwrap(), want.map(|(k, t)| (k, t.to_string())).to_vec());
        }
        // both labels on the whole of "Cash": in place when both are given one text, else at the end
        let v = s.len() - 32;
        s[v + 24..v + 32].copy_from_slice(&4u64.to_le_bytes());
        let both = apply(&s, &[(0x7C40_7083, "Dosh".into()), (0x1234, "Dosh".into())]).unwrap();
        assert_eq!((both.len(), entries(&both).unwrap().unwrap()), (s.len(), vec![(0x1234, "Dosh".to_string()), (0x7C40_7083, "Dosh".to_string())]));
        let one = apply(&s, &[(0x7C40_7083, "Dosh".into())]).unwrap();
        assert_eq!((one.len() > s.len(), entries(&one).unwrap().unwrap()), (true, vec![(0x1234, "Cash".to_string()), (0x7C40_7083, "Dosh".to_string())]));
    }

    /// Texts past 1 MiB go into new string pages after the last (issue #10): their records go in after the
    /// last page's, as the game's tables number them (pages are records 3, 4, 5, ...), and the root counts them.
    #[test]
    fn texts_past_one_mib_start_new_string_pages() {
        // table()'s records in the game's order: values, root, map, then the page
        let mut d = table();
        let rec = |d: &[u8], i: usize| d[0x60 + 16 * i..0x70 + 16 * i].to_vec();
        let order: Vec<Vec<u8>> = [1, 3, 2, 0].iter().map(|&i| rec(&d, i)).collect();
        for (i, r) in order.iter().enumerate() {
            d[0x60 + 16 * i..0x70 + 16 * i].copy_from_slice(r);
        }
        assert_eq!(entries(&d).unwrap().unwrap(), vec![(0x7C40_7083, "Cash".to_string())]);
        // 13 new labels of 200,000 bytes and a new text for Cash: 2.6 MB, three pages
        let mut edits: Vec<(u32, String)> = (0..13u32).map(|i| (0x100 + i, char::from(b'a' + i as u8).to_string().repeat(200_000))).collect();
        edits.push((0x7C40_7083, "Money".into()));
        let e = apply(&d, &edits).unwrap();
        let mut want: Vec<(u32, String)> = edits.clone();
        want.sort_by_key(|x| x.0);
        assert_eq!(entries(&e).unwrap().unwrap(), want);
        let l = layout(&e).unwrap().unwrap();
        assert_eq!(l.pages.len(), 3);
        assert!(l.pages.iter().all(|p| p.2 <= PAGE));
        // the records: the three pages are records 3, 4 and 5; the root counts 3 pages and 14 labels
        let r = (rd64(&e, 0x38).unwrap() - 0x5000_0000) as usize;
        let kinds: Vec<u32> = (0..6).map(|i| rd32(&e, r + 16 * i).unwrap()).collect();
        assert_eq!((kinds, u16::from_le_bytes([e[0x4C], e[0x4D]])), (vec![0xA847_8889, 0x9933_1089, 0x0101, 0x10, 0x10, 0x10], 6));
        assert_eq!(rd32(&e, l.root.unwrap() + 8), Some(3));
        assert_eq!(rd32(&e, l.root.unwrap() + 4), Some(14));
        // a single text of 1 MiB or more is refused
        assert!(apply(&d, &[(0x7C40_7083, "x".repeat(PAGE))]).is_err());
        // table()'s own order (the page first) cannot take new pages: its word does not name its record
        assert!(apply(&table(), &edits).is_err());
    }

    /// When new texts do not fit the last page, the table's texts are written again into its own pages
    /// (V34: the game crashed on a table given more pages than it reads), so a whole table translated again
    /// keeps its page count and the old texts are dropped.
    #[test]
    fn a_table_whose_new_texts_do_not_fit_is_repacked_into_its_pages() {
        let mut d = table();
        let rec = |d: &[u8], i: usize| d[0x60 + 16 * i..0x70 + 16 * i].to_vec();
        let order: Vec<Vec<u8>> = [1, 3, 2, 0].iter().map(|&i| rec(&d, i)).collect();
        for (i, r) in order.iter().enumerate() {
            d[0x60 + 16 * i..0x70 + 16 * i].copy_from_slice(r);
        }
        // 13 labels of 200,000 bytes: three pages
        let first: Vec<(u32, String)> = (0..13u32).map(|i| (0x100 + i, char::from(b'a' + i as u8).to_string().repeat(200_000))).collect();
        let e = apply(&d, &first).unwrap();
        assert_eq!(layout(&e).unwrap().unwrap().pages.len(), 3);
        // seven of them again at 300,000 bytes (past their own, so not in place), six at 50,000, Cash too, and two
        // labels sharing one text: appended, that would be five pages; repacked it is the three the table has
        let mut again: Vec<(u32, String)> = (0..13u32).map(|i| (0x100 + i, char::from(b'n' + i as u8).to_string().repeat(if i < 7 { 300_000 } else { 50_000 }))).collect();
        again[1].1 = again[0].1.clone();
        again.push((0x7C40_7083, "Money".into()));
        let f = apply(&e, &again).unwrap();
        let mut want = again.clone();
        want.sort_by_key(|x| x.0);
        assert_eq!(entries(&f).unwrap().unwrap(), want);
        let l = layout(&f).unwrap().unwrap();
        assert_eq!(l.pages.len(), 3);
        assert_eq!(u16::from_le_bytes([f[0x4C], f[0x4D]]), 6);
        assert_eq!(rd32(&f, l.root.unwrap() + 8), Some(3));
        // one string for the two labels of one text, and no old text left in the pages
        let (w0, w1) = (l.keys.iter().find(|k| k.0 == 0x100).unwrap().1, l.keys.iter().find(|k| k.0 == 0x101).unwrap().1);
        assert_eq!(rd64(&f, w0), rd64(&f, w1));
        assert!(l.pages.iter().all(|p| p.2 <= PAGE && !f[p.1..p.1 + p.2].windows(8).any(|w| w == b"aaaaaaaa")));
    }

    /// The map of the table (offset, size) in `d`, as `layout` finds it.
    fn map_of(d: &[u8]) -> (usize, usize) {
        layout(d).unwrap().unwrap().map
    }

    /// New labels are found as the game looks a key up, each with its own text; the table's own
    /// label keeps its text, the root counts them all, and a map would not be filled past 7/8.
    #[test]
    fn labels_are_added() {
        let d = table();
        let new: Vec<(u32, String)> = ["MY_MOD_TITLE", "MY_MOD_HELP", "MY_MOD_DONE"].iter().map(|l| (vicerpf_core::hash::joaat(l), format!("text of {l}"))).collect();
        let e = apply(&d, &[vec![(0x7C40_7083, "Money".into())], new.clone()].concat()).unwrap();
        let mut want: Vec<(u32, String)> = [vec![(0x7C40_7083, "Money".to_string())], new.clone()].concat();
        want.sort_unstable_by_key(|x| x.0);
        assert_eq!(entries(&e).unwrap().unwrap(), want);
        let (m_at, m_len) = map_of(&e);
        assert_eq!(lookup(&e[m_at..m_at + m_len], 0x7C40_7083), Some(0));
        for (j, (k, _)) in new.iter().enumerate() {
            assert_eq!(lookup(&e[m_at..m_at + m_len], *k), Some(1 + j as u64), "label {j}");
        }
        assert_eq!(lookup(&e[m_at..m_at + m_len], 12345), None);
        let root = layout(&e).unwrap().unwrap().root.unwrap();
        assert_eq!(rd32(&e, root + 4), Some(4));
        assert_eq!(e.len() % 0x1_0000, 0);
        // a label added again with the same text changes nothing more; a second text for it is an edit
        assert_eq!(apply(&e, &new).unwrap(), e);
        let again = apply(&e, &[(new[0].0, "other".into())]).unwrap();
        assert_eq!(rd32(&again, layout(&again).unwrap().unwrap().root.unwrap() + 4), Some(4));
        // one group holds 16 slots: at most 14 labels (7/8)
        let many: Vec<(u32, String)> = (0..14).map(|i| (1000 + i, "x".into())).collect();
        let err = apply(&d, &many).unwrap_err().to_string();
        assert!(err.contains("past 7/8"), "{err}");
        assert!(apply(&d, &many[..13]).is_ok());
    }

    /// Every text table of the package (VICERPF_GAME_DIR) has its map laid out as `insert` and
    /// `lookup` take it: each key's control byte is its low 7 bits, it is in its home group or past
    /// full groups only, the lookup finds it, and the root holds the groups and the values; and each
    /// takes three new labels, found by the lookup, its own labels unchanged.
    #[test]
    #[ignore]
    fn every_table_s_map_is_laid_out_as_this_module_writes_it() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (mut tables, mut keys) = (0, 0);
        for a in ctx.archives(&dir).unwrap() {
            let mut all = Vec::new();
            ctx.nested_all(a, &mut all);
            for a in all {
                for e in a.entries.iter().filter(|e| !a.is_archive(e)) {
                    let Ok(d) = a.read(&ctx.exe, e) else { continue };
                    if !is_table(&d) || crate::convert::pso_resource(&d) {
                        continue;
                    }
                    let Ok(Some(l)) = layout(&d) else { continue };
                    let name = format!("{}/{}", a.label, ctx.name(e));
                    let (m_at, m_len) = l.map;
                    assert_eq!(m_len % GROUP, 0, "{name}");
                    let groups = m_len / GROUP;
                    assert!(groups.is_power_of_two(), "{name}: {groups} groups");
                    let map = &d[m_at..m_at + m_len];
                    let full = |g: usize| !map[GROUP * g..GROUP * g + 16].contains(&0x80);
                    for g in 0..groups {
                        for s in 0..16 {
                            if map[GROUP * g + s] == 0x80 {
                                continue;
                            }
                            let key = rd32(map, GROUP * g + 16 + 16 * s).unwrap();
                            assert_eq!(map[GROUP * g + s], (key & 0x7F) as u8, "{name}: control byte of 0x{key:08X}");
                            let home = (key as usize >> 7) & (groups - 1);
                            let far = (g + groups - home) % groups;
                            assert!((0..far).all(|j| full((home + j) % groups)), "{name}: 0x{key:08X} past a group with room");
                            assert!(lookup(map, key).is_some(), "{name}: 0x{key:08X} not found");
                            keys += 1;
                        }
                    }
                    let root = l.root.unwrap_or_else(|| panic!("{name}: no root"));
                    let used = (0..groups).map(|g| map[GROUP * g..GROUP * g + 16].iter().filter(|&&c| c != 0x80).count()).sum::<usize>();
                    assert_eq!((rd32(&d, root), rd32(&d, root + 4)), (Some(groups as u32), Some(used as u32)), "{name}: root");
                    let n = l.values.2 / 16;
                    if used + 3 <= groups * 16 * 7 / 8 {
                        let new: Vec<(u32, String)> = (0..3).map(|i| (vicerpf_core::hash::joaat(&format!("vicerpf_test_label_{i}")), format!("new {i}"))).collect();
                        let e = apply(&d, &new).unwrap();
                        let (em, el) = map_of(&e);
                        for (j, (k, _)) in new.iter().enumerate() {
                            assert!(lookup(&e[em..em + el], *k).is_some_and(|v| v >= n as u64), "{name}: new label {j}");
                        }
                        let before: HashMap<u32, String> = entries(&d).unwrap().unwrap().into_iter().collect();
                        let after: HashMap<u32, String> = entries(&e).unwrap().unwrap().into_iter().collect();
                        assert!(before.iter().all(|(k, v)| after.get(k) == Some(v)), "{name}: a label changed");
                        assert_eq!(after.len(), before.len() + 3, "{name}");
                        assert_eq!(rd32(&e, layout(&e).unwrap().unwrap().root.unwrap() + 4), Some(used as u32 + 3), "{name}: root count");
                    }
                    tables += 1;
                }
            }
        }
        eprintln!("{tables} tables, {keys} keys");
        assert!(tables > 1000);
    }
}
