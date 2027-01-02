//! Small tables, each a kind of its own: the texture duplicates (`.ztdup`), the shader presets (`.spsdb`), the
//! boxes of the flat far away plants (`imposterextents.dat`) and the two tables of type 14 (`.zdatb`), one of texts and one
//! of places in the world. The layouts are in docs/FORMAT.md ("Small tables"). Only an edited `.zdatb` can be written back.

use crate::audiosettings::{bytes, hash, list as array, members};
use crate::clip::{f32_at, u16_at, u32_at};
use crate::framefilter::take;
use crate::psin::Dict;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::ops::Range;
use vicerpf_core::hash::joaat;

/// The name of a 64-bit hash, when it is known.
type Names64<'a> = &'a dyn Fn(u64) -> Option<String>;

fn u64_at(d: &[u8], o: usize) -> Result<u64> {
    Ok(u32_at(d, o)? as u64 | (u32_at(d, o + 4)? as u64) << 32)
}

fn quoted(s: &str) -> String {
    Value::from(s).to_string()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn named(names: &Dict, hash: u32) -> String {
    quoted(&(names.0)(hash).unwrap_or_else(|| format!("0x{hash:08X}")))
}

fn named64(names: Names64, hash: u64) -> String {
    quoted(&names(hash).unwrap_or_else(|| format!("{hash:016x}")))
}

/// `{"<key>": [...]}` with a line for each of `lines`.
fn list(key: &str, lines: &[String]) -> String {
    if lines.is_empty() {
        return format!("{{\"{key}\": []}}\n");
    }
    format!("{{\"{key}\": [\n  {}\n]}}\n", lines.join(",\n  "))
}

pub fn is_duplicates(d: &[u8]) -> bool {
    d.starts_with(b"EDUP")
}

/// The pairs of a duplicates table, `EDUP`: the hash a texture is asked for under and the one the stores hold it
/// under, sorted by the first (the game's reader is 0x141ACD830). That reader does not use what follows them.
pub fn duplicates(d: &[u8]) -> Result<Vec<(u64, u64)>> {
    ensure!(is_duplicates(d), "not a duplicates table");
    let n = u32_at(d, 4).context("duplicates table: cut short")? as usize;
    let pairs = n.checked_mul(16).and_then(|b| d.get(8..b.checked_add(8)?)).context("duplicates table: cut short")?;
    pairs.chunks_exact(16).map(|p| Ok((u64_at(p, 0)?, u64_at(p, 8)?))).collect()
}

pub fn duplicates_json(d: &[u8], names: Names64) -> Result<String> {
    let lines: Vec<String> = duplicates(d)?.iter().map(|(from, to)| format!("{{\"texture\": {}, \"held_as\": {}}}", named64(names, *from), named64(names, *to))).collect();
    Ok(list("duplicates", &lines))
}

pub fn is_presets(d: &[u8]) -> bool {
    d.starts_with(b"SPS1")
}

#[derive(Debug, PartialEq)]
pub struct Preset {
    name: String,
    shader: String,
    value: u8,
}

/// The shader presets of a `.spsdb` (the game's reader is 0x14249A480).
pub fn presets(d: &[u8]) -> Result<Vec<Preset>> {
    ensure!(is_presets(d), "not a table of shader presets");
    let mut o = 8;
    let mut text = |last: bool| -> Result<(String, u8)> {
        let n = *d.get(o).context("a text runs past the end")? as usize;
        let s = d.get(o + 1..o + 1 + n).and_then(|s| s.split_last()).filter(|(end, _)| **end == 0).context("a text without its end")?.1;
        o += 1 + n;
        let value = if last { *d.get(o).context("a preset without its value")? } else { 0 };
        o += last as usize;
        Ok((std::str::from_utf8(s)?.to_string(), value))
    };
    let list = (0..u32_at(d, 4)?).map(|i| {
        let (name, _) = text(false).with_context(|| format!("preset {i}"))?;
        let (shader, value) = text(true).with_context(|| format!("the preset {name}"))?;
        Ok(Preset { name, shader, value })
    }).collect::<Result<Vec<_>>>()?;
    ensure!(o == d.len(), "{} bytes after the last preset", d.len() - o);
    Ok(list)
}

pub fn presets_json(d: &[u8]) -> Result<String> {
    let lines: Vec<String> = presets(d)?.iter().map(|p| format!("{{\"preset\": {}, \"shader\": {}, \"value\": {}}}", quoted(&p.name), quoted(&p.shader), p.value)).collect();
    Ok(list("presets", &lines))
}

/// A model's record in `imposterextents.dat`: its name64 twice, then 64 views of 5 boxes.
const EXTENTS: usize = 0x510;

pub fn is_extents(d: &[u8]) -> bool {
    let n = u32_at(d, 0).unwrap_or(0) as usize;
    n > 0 && n.checked_mul(EXTENTS).and_then(|b| b.checked_add(4)) == Some(d.len()) && d[4..12] == d[12..20]
}

/// A box of a view: the lowest and highest x, then the lowest and highest y. 255 to 0 is a box with nothing in it.
type Extent = [u8; 4];

/// The models and the boxes of their views (the game's reader is 0x1426047C0, which uses the second hash).
pub fn extents(d: &[u8]) -> Result<Vec<(u64, Vec<[Extent; 5]>)>> {
    ensure!(is_extents(d), "not a table of flat plants");
    d[4..].chunks_exact(EXTENTS).map(|r| {
        let boxes = r[16..].chunks_exact(20).map(|v| std::array::from_fn(|k| std::array::from_fn(|i| v[4 * k + i]))).collect();
        Ok((u64_at(r, 8)?, boxes))
    }).collect()
}

pub fn extents_json(d: &[u8], names: Names64) -> Result<String> {
    let lines: Vec<String> = extents(d)?.iter().map(|(model, views)| {
        let views: Vec<String> = views.iter().map(|v| {
            let used = v.iter().rposition(|b| *b != [255, 0, 255, 0]).map_or(0, |i| i + 1);
            format!("[{}]", v[..used].iter().map(|b| format!("[{}, {}, {}, {}]", b[0], b[1], b[2], b[3])).collect::<Vec<_>>().join(", "))
        }).collect();
        format!("{{\"model\": {}, \"views\": [\n    {}\n  ]}}", named64(names, *model), views.join(",\n    "))
    }).collect();
    Ok(list("models", &lines))
}

/// A row of the world table: its place in the game's own tables, and the cells it has by their column's hash.
pub struct Row<'a> {
    page: u16,
    slot: u16,
    /// With the offset of each in the file.
    cells: Vec<(u32, usize, &'a [u8])>,
}

pub struct Text {
    key: String,
    text: String,
    /// The text's length and the room for the text, in the file.
    at: Range<usize>,
}

/// What a `.zdatb` holds.
pub enum Datb<'a> {
    /// The rows with a key and a text.
    Texts(Vec<Text>),
    /// The rows of each table.
    World(Vec<Vec<Row<'a>>>),
}

impl Datb<'_> {
    pub fn rows(&self) -> usize {
        match self {
            Datb::Texts(t) => t.len(),
            Datb::World(t) => t.iter().map(Vec::len).sum(),
        }
    }
}

pub fn datb(d: &[u8]) -> Result<Datb<'_>> {
    ensure!(u32_at(d, 4)? as usize == d.len(), "it gives another size than it has");
    if u16_at(d, 2)? == 1 {
        return Ok(Datb::Texts(texts(d)?));
    }
    ensure!(u16_at(d, 0xA)? == 0x1C, "a kind of table no file of the game is");
    let (mut at, mut left) = (0x1C, d.len());
    let tables = (0..u16_at(d, 8)?).map(|i| {
        let rows = world(d, at, &mut left).with_context(|| format!("table {i}"))?;
        at += u16_at(d, at)? as usize;
        Ok(rows)
    }).collect::<Result<_>>()?;
    Ok(Datb::World(tables))
}

fn texts(d: &[u8]) -> Result<Vec<Text>> {
    ensure!(u16_at(d, 8)? == 1, "more than one table, which no file of the game has");
    let (len, pool) = (u16_at(d, 0xC)? as usize, u16_at(d, 0xE)? as usize);
    let mut keys = d.get(pool..pool + len).context("the keys run past the end")?.split(|b| *b == 0);
    let rows = u32_at(d, 0x18)? as usize;
    let at = 0x10 + u32_at(d, 0x1C)? as usize;
    // the first column's cell: the key's joaat, the text's length, the text
    let size = (u16_at(d, 0x24)? >> 4) as usize;
    ensure!(size > 6, "rows of {size} bytes");
    (0..rows).map(|i| {
        let start = i.checked_mul(size).and_then(|o| at.checked_add(o)).with_context(|| format!("row {i} runs past the end"))?;
        let row = d.get(start..).and_then(|d| d.get(..size)).with_context(|| format!("row {i} runs past the end"))?;
        let key = std::str::from_utf8(keys.next().with_context(|| format!("row {i} has no key"))?)?;
        ensure!(joaat(key) == u32_at(row, 0)?, "row {i} is not {key}'s");
        let text = row.get(6..6 + u16_at(row, 4)? as usize).with_context(|| format!("the text of {key} is longer than its row"))?;
        Ok(Text { key: key.to_string(), text: std::str::from_utf8(text)?.to_string(), at: start + 4..start + size })
    }).collect()
}

/// The columns every row has: where the game keeps it, and a bit for each column it has a cell in.
const HANDLE: u32 = 0x1E72_3101;
const MASK: u32 = 0x4348_C901;

/// The table at `at`. Its cells are column by column, each column from a multiple of 64.
fn world<'a>(d: &'a [u8], at: usize, left: &mut usize) -> Result<Vec<Row<'a>>> {
    let columns = u16_at(d, at + 4)? as usize;
    let first = at + u16_at(d, at + 6)? as usize;
    let rows = u32_at(d, at + 0x10)? as usize;
    let mut o = at + u32_at(d, at + 0x14)? as usize;
    ensure!((2..=64).contains(&columns), "{columns} columns");
    let cells = (0..columns).map(|c| {
        let (name, size) = (u32_at(d, first + 0x190 * c)?, *d.get(first + 0x190 * c + 5).context("the columns run past the end")? as usize);
        ensure!(size > 0, "column {c} has no size");
        let all = rows.checked_mul(size).context("too many rows")?;
        take(left, all)?;
        let start = o;
        let cells = d.get(o..o + all).with_context(|| format!("column {c} runs past the end"))?;
        o = (o + all).next_multiple_of(64);
        Ok((name, size, cells, start))
    }).collect::<Result<Vec<_>>>()?;
    ensure!((cells[0].0, cells[0].1, cells[1].0, cells[1].1) == (HANDLE, 8, MASK, 8), "its rows have no place or no column bits");
    (0..rows).map(|r| {
        let cell = |c: usize| &cells[c].2[r * cells[c].1..][..cells[c].1];
        let mask = u64_at(cell(1), 0)?;
        ensure!(columns == 64 || mask >> columns == 0, "row {r} has a cell in a column that is not there");
        Ok(Row { page: u16_at(cell(0), 0)?, slot: u16_at(cell(0), 2)?, cells: (2..columns).filter(|c| mask >> c & 1 == 1).map(|c| (cells[c].0, cells[c].3 + r * cells[c].1, cell(c))).collect() })
    }).collect()
}

/// The columns whose cells are known.
const NAMES: u32 = 0xFF43_1401;
const PLACE: u32 = 0xCE11_CB07;
const SCRIPT: u32 = 0x9537_B4A4;

/// The keys `cell` writes for a known column.
fn known(column: u32, size: usize) -> Option<&'static [&'static str]> {
    match (column, size) {
        (NAMES, 24) => Some(&["id", "id2", "name", "kind"]),
        (PLACE, 24) => Some(&["place"]),
        (SCRIPT, 8) => Some(&["script"]),
        _ => None,
    }
}

/// A cell as JSON, with its key: the columns that are known by what is in them, the others as their bytes.
fn cell(column: u32, x: &[u8], names: &Dict) -> Result<String> {
    Ok(match (column, x.len()) {
        (NAMES, 24) => format!("\"id\": \"{:016x}\", \"id2\": \"{:016x}\", \"name\": {}, \"kind\": {}", u64_at(x, 0)?, u64_at(x, 8)?, named(names, u32_at(x, 16)?), named(names, u32_at(x, 20)?)),
        (PLACE, 24) => {
            let at = [f32_at(x, 8)?, f32_at(x, 12)?, f32_at(x, 16)?];
            ensure!(at.iter().all(|v| v.is_finite()), "a place that is no number");
            format!("\"place\": {{\"name\": {}, \"index\": {}, \"position\": [{}, {}, {}], \"value\": {}}}", named(names, u32_at(x, 0)?), u32_at(x, 4)? as i32, at[0], at[1], at[2], x[20])
        }
        (SCRIPT, 8) => format!("\"script\": [{}, {}]", named(names, u32_at(x, 0)?), named(names, u32_at(x, 4)?)),
        _ => format!("{}: \"{}\"", named(names, column), hex(x)),
    })
}

pub fn datb_json(d: &[u8], names: &Dict) -> Result<String> {
    let tables = match datb(d)? {
        Datb::Texts(t) => return Ok(list("texts", &t.iter().map(|t| format!("{{\"key\": {}, \"text\": {}}}", quoted(&t.key), quoted(&t.text))).collect::<Vec<_>>())),
        Datb::World(t) => t,
    };
    let tables = tables.iter().map(|rows| {
        let rows = rows.iter().map(|r| {
            let cells = r.cells.iter().map(|(c, _, x)| Ok(format!(", {}", cell(*c, x, names)?))).collect::<Result<String>>();
            Ok(format!("{{\"page\": {}, \"slot\": {}{}}}", r.page, r.slot, cells.with_context(|| format!("page {}, slot {}", r.page, r.slot))?))
        }).collect::<Result<Vec<_>>>()?;
        Ok(if rows.is_empty() { "[]".into() } else { format!("[\n    {}\n  ]", rows.join(",\n    ")) })
    }).collect::<Result<Vec<_>>>()?;
    Ok(list("tables", &tables))
}

/// Bytes of a `.zdatb` that an edited JSON changes: where, and to what.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    at: usize,
    to: Vec<u8>,
}

/// What the JSON of a `.zdatb` changes in the file `d`: the texts, the places, the scripts and the bytes of the columns that
/// are not known. The rows stay as they are, with their pages, slots, ids and names, for what looks them up by those is not known.
pub fn datb_edits(d: &[u8], text: &str) -> Result<Vec<Edit>> {
    let new: Value = serde_json::from_str(text).context("not JSON")?;
    let mut out = Vec::new();
    match datb(d)? {
        Datb::Texts(old) => {
            let rows = rows_of(&members(&new, &["texts"])?["texts"], "texts", old.len())?;
            for (i, (old, new)) in old.iter().zip(rows).enumerate() {
                out.extend(text_edit(d, old, new).with_context(|| format!("texts/{i} ({})", old.key))?);
            }
        }
        Datb::World(old) => {
            let tables = rows_of(&members(&new, &["tables"])?["tables"], "tables", old.len())?;
            for (t, (old, new)) in old.iter().zip(tables).enumerate() {
                for (i, (old, new)) in old.iter().zip(rows_of(new, &format!("tables/{t}"), old.len())?).enumerate() {
                    row_edits(old, new, &mut out).with_context(|| format!("tables/{t}/{i} (page {}, slot {})", old.page, old.slot))?;
                }
            }
        }
    }
    out.retain(|e| d[e.at..e.at + e.to.len()] != e.to);
    Ok(out)
}

fn rows_of<'a>(v: &'a Value, what: &str, n: usize) -> Result<&'a Vec<Value>> {
    let rows = array(v, what)?;
    ensure!(rows.len() == n, "{what}: {} of them where the game's file has {n}: none can be added or taken out", rows.len());
    Ok(rows)
}

fn text_edit(d: &[u8], old: &Text, new: &Value) -> Result<Option<Edit>> {
    let new = members(new, &["key", "text"])?;
    ensure!(new["key"] == old.key, "the key cannot be changed, and the rows stay in their order");
    // the game's own texts all have a 0 after them
    let room = old.at.len() - 3;
    let text = new["text"].as_str().filter(|s| s.len() <= room && !s.contains('\0')).with_context(|| format!("{} is not a text of up to {room} bytes", new["text"]))?;
    let mut to = d[old.at.clone()].to_vec();
    to[2..].fill(0);
    to[..2].copy_from_slice(&(text.len() as u16).to_le_bytes());
    to[2..2 + text.len()].copy_from_slice(text.as_bytes());
    Ok((text != old.text).then_some(Edit { at: old.at.start, to }))
}

fn row_edits(old: &Row, new: &Value, out: &mut Vec<Edit>) -> Result<()> {
    let given = new.as_object().context("this is not an object")?;
    let mut keys = vec!["page", "slot"];
    for (column, _, x) in &old.cells {
        match known(*column, x.len()) {
            Some(k) => keys.extend(k),
            // its key is the name or the hash, by the names of whoever converted it
            None => keys.push(given.keys().find(|k| !keys.contains(&k.as_str()) && hash(&Value::from(k.as_str())).ok() == Some(*column)).with_context(|| format!("\"0x{column:08X}\" is missing"))?),
        }
    }
    let new = members(new, &keys)?;
    ensure!(new["page"] == old.page && new["slot"] == old.slot, "the page and the slot cannot be changed, and the rows stay in their order");
    let mut keys = keys[2..].iter();
    for &(column, at, x) in &old.cells {
        let mut next = || keys.next().map(|k| (*k, &new[*k])).expect("a key for each cell");
        match (column, x.len()) {
            (NAMES, 24) => {
                let (id, id2, name, kind) = (next().1, next().1, next().1, next().1);
                let same = *id == format!("{:016x}", u64_at(x, 0)?) && *id2 == format!("{:016x}", u64_at(x, 8)?) && hash(name)? == u32_at(x, 16)? && hash(kind)? == u32_at(x, 20)?;
                ensure!(same, "the ids, the name and the kind say which row it is and cannot be changed");
            }
            (PLACE, 24) => place_edits(at, next().1, out).context("place")?,
            (SCRIPT, 8) => {
                let names = array(next().1, "\"script\"")?;
                ensure!(names.len() == 2, "\"script\" has {} names and not 2", names.len());
                for (i, name) in names.iter().enumerate() {
                    out.push(Edit { at: at + 4 * i, to: hash(name).context("script")?.to_le_bytes().to_vec() });
                }
            }
            _ => {
                let (key, v) = next();
                let to = bytes(v).with_context(|| key.to_string())?;
                ensure!(to.len() == x.len(), "{key}: {} bytes where the game's has {}", to.len(), x.len());
                out.push(Edit { at, to });
            }
        }
    }
    Ok(())
}

/// The place in the cell at `at`. The bytes after its value are only there to fill it, so they stay.
fn place_edits(at: usize, new: &Value, out: &mut Vec<Edit>) -> Result<()> {
    let new = members(new, &["name", "index", "position", "value"])?;
    let index = new["index"].as_i64().and_then(|i| i32::try_from(i).ok()).with_context(|| format!("{} is not an index", new["index"]))?;
    let value = new["value"].as_u64().and_then(|v| u8::try_from(v).ok()).with_context(|| format!("the value {} is not a whole number from 0 to 255", new["value"]))?;
    let position = array(&new["position"], "\"position\"")?;
    ensure!(position.len() == 3, "the position has {} numbers and not 3", position.len());
    out.push(Edit { at, to: hash(&new["name"])?.to_le_bytes().to_vec() });
    out.push(Edit { at: at + 4, to: index.to_le_bytes().to_vec() });
    for (i, v) in position.iter().enumerate() {
        let v = v.as_f64().map(|v| v as f32).filter(|v| v.is_finite()).with_context(|| format!("{v} is not a number the file can hold"))?;
        out.push(Edit { at: at + 8 + 4 * i, to: v.to_le_bytes().to_vec() });
    }
    out.push(Edit { at: at + 20, to: vec![value] });
    Ok(())
}

/// The file `d` with these edits. It keeps its size.
pub fn datb_apply(d: &[u8], edits: &[Edit]) -> Result<Vec<u8>> {
    let mut out = d.to_vec();
    for e in edits {
        out[e.at..e.at + e.to.len()].copy_from_slice(&e.to);
    }
    datb(&out)?;
    Ok(out)
}

/// What the file `d` is of these, by what is in it: its name in words, what it has and how many.
pub fn contents(d: &[u8]) -> Option<(&'static str, &'static str, Result<usize>)> {
    Some(match () {
        _ if is_duplicates(d) => ("a table of duplicate textures", "pairs", duplicates(d).map(|l| l.len())),
        _ if is_presets(d) => ("a table of shader presets", "presets", presets(d).map(|l| l.len())),
        _ if is_extents(d) => ("a table of flat plants", "models", extents(d).map(|l| l.len())),
        _ => return None,
    })
}

/// One of the tables `contents` knows as JSON.
pub fn to_json(d: &[u8], names: Names64) -> Result<String> {
    match () {
        _ if is_duplicates(d) => duplicates_json(d, names),
        _ if is_presets(d) => presets_json(d),
        _ if is_extents(d) => extents_json(d, names),
        _ => bail!("not a table"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none64(_: u64) -> Option<String> {
        None
    }

    fn made_duplicates() -> Vec<u8> {
        let mut d = b"EDUP\x02\0\0\0".to_vec();
        for v in [5u64, 9, 7, 0x1122_3344_5566_7788] {
            d.extend(v.to_le_bytes());
        }
        d.extend(0u32.to_le_bytes());
        d
    }

    fn made_presets() -> Vec<u8> {
        b"SPS1\x02\0\0\0\x08one.sps\0\x05lamp\0\x03\x08two.sps\0\x05\"a\"b\0\x07".to_vec()
    }

    fn made_extents() -> Vec<u8> {
        let mut d = 2u32.to_le_bytes().to_vec();
        for model in [3u64, 4] {
            d.extend(model.to_le_bytes());
            d.extend(model.to_le_bytes());
            for view in 0..64u8 {
                d.extend([view, 200, 1, 100]);
                d.extend([255, 0, 255, 0].repeat(4));
            }
        }
        d
    }

    fn made_texts() -> Vec<u8> {
        let mut d = vec![0u8; 0x3C0];
        let keys = b"PART_A\0PART_B\0";
        d[2] = 1;
        d[8] = 1;
        d[0xC] = keys.len() as u8;
        d[0xE..0x10].copy_from_slice(&0x330u16.to_le_bytes());
        d[0x18] = 2;
        d[0x1C..0x20].copy_from_slice(&0x3B0u32.to_le_bytes());
        d[0x24..0x26].copy_from_slice(&(40u16 << 4).to_le_bytes());
        d[0x330..0x330 + keys.len()].copy_from_slice(keys);
        for (key, text) in [("PART_A", "Hood"), ("PART_B", "Left door")] {
            let mut row = joaat(key).to_le_bytes().to_vec();
            row.extend((text.len() as u16).to_le_bytes());
            row.extend(text.as_bytes());
            row.resize(40, 0);
            d.extend(row);
        }
        let size = d.len() as u32;
        d[4..8].copy_from_slice(&size.to_le_bytes());
        d
    }

    /// One table of two rows: the first with a place, the second with a cell of a column that is not known.
    fn made_world() -> Vec<u8> {
        let columns = [(HANDLE, 8u8), (MASK, 8), (0xFF43_1401, 24), (0xCE11_CB07, 24), (0x0102_0304, 2)];
        let head = 0x1C + 0x3C + 0x190 * columns.len();
        let mut d = vec![0u8; head];
        d[8] = 1;
        d[0xA] = 0x1C;
        d[0x1C..0x1E].copy_from_slice(&((head - 0x1C) as u16).to_le_bytes());
        d[0x20] = columns.len() as u8;
        d[0x22] = 0x3C;
        d[0x2C] = 2;
        let start = head.next_multiple_of(64);
        d[0x30..0x34].copy_from_slice(&((start - 0x1C) as u32).to_le_bytes());
        for (c, (name, size)) in columns.iter().enumerate() {
            let o = 0x1C + 0x3C + 0x190 * c;
            d[o..o + 4].copy_from_slice(&name.to_le_bytes());
            d[o + 5] = *size;
        }
        let mut column = |cells: Vec<u8>| {
            d.resize(d.len().next_multiple_of(64), 0);
            d.extend(cells);
        };
        column([18u16, 0, 1, 1, 18, 5, 1, 1].iter().flat_map(|v| v.to_le_bytes()).collect());
        column([0b01100u64, 0b10100].iter().flat_map(|v| v.to_le_bytes()).collect());
        column([1u32, 0, 2, 0, 7, 8, 3, 0, 4, 0, 9, 8].iter().flat_map(|v| v.to_le_bytes()).collect());
        let mut places: Vec<u8> = [7u32, u32::MAX, 1.5f32.to_bits(), (-2.0f32).to_bits(), 3.25f32.to_bits(), 0x0404_0402].iter().flat_map(|v| v.to_le_bytes()).collect();
        places.extend([4u8; 24]);
        column(places);
        column(vec![5, 5, 0xAB, 1]);
        let size = d.len() as u32;
        d[4..8].copy_from_slice(&size.to_le_bytes());
        d
    }

    #[test]
    fn small_tables_read() {
        let names = |h: u64| (h == 9).then(|| "wall_brick".to_string());
        assert_eq!(duplicates(&made_duplicates()).unwrap(), [(5, 9), (7, 0x1122_3344_5566_7788)]);
        assert!(to_json(&made_duplicates(), &names).unwrap().contains(r#"{"texture": "0000000000000005", "held_as": "wall_brick"}"#));
        let v: Value = serde_json::from_str(&to_json(&made_presets(), &names).unwrap()).unwrap();
        assert_eq!(v["presets"][1], serde_json::json!({"preset": "two.sps", "shader": "\"a\"b", "value": 7}));
        let v: Value = serde_json::from_str(&to_json(&made_extents(), &names).unwrap()).unwrap();
        assert_eq!(v["models"][1]["model"], "0000000000000004");
        assert_eq!(v["models"][1]["views"][63], serde_json::json!([[63, 200, 1, 100]]));
        for (d, n) in [(made_duplicates(), 2), (made_presets(), 2), (made_extents(), 2)] {
            assert_eq!(contents(&d).unwrap().2.unwrap(), n);
        }
        assert!(contents(b"PSIN").is_none() && contents(b"").is_none());
    }

    #[test]
    fn the_two_kinds_of_type_14_read() {
        let names = |h: u32| (h == 7).then(|| "shop".to_string());
        assert_eq!(datb(&made_texts()).unwrap().rows(), 2);
        assert!(datb_json(&made_texts(), &Dict(&names)).unwrap().contains(r#"{"key": "PART_B", "text": "Left door"}"#));
        assert_eq!(datb(&made_world()).unwrap().rows(), 2);
        let text = datb_json(&made_world(), &Dict(&names)).unwrap();
        let first = r#"{"page": 18, "slot": 0, "id": "0000000000000001", "id2": "0000000000000002", "name": "shop", "kind": "0x00000008", "place": {"name": "shop", "index": -1, "position": [1.5, -2, 3.25], "value": 2}}"#;
        assert!(text.contains(first), "{text}");
        assert!(text.contains(r#""kind": "0x00000008", "0x01020304": "ab01"}"#), "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["tables"][0].as_array().unwrap().len(), 2);
    }

    /// The file with one change to its JSON.
    fn edited(d: &[u8], change: impl Fn(&mut Value)) -> Result<Vec<u8>> {
        let mut v: Value = serde_json::from_str(&datb_json(d, &Dict(&|_| None))?)?;
        change(&mut v);
        datb_apply(d, &datb_edits(d, &v.to_string())?)
    }

    #[test]
    fn data_tables_write_back() {
        let shop = |h: u32| (h == joaat("shop")).then(|| "shop".to_string());
        for d in [made_texts(), made_world()] {
            for names in [Dict(&|_| None), Dict(&shop)] {
                assert_eq!(datb_edits(&d, &datb_json(&d, &names).unwrap()).unwrap(), []);
            }
        }

        // a shorter and the longest text: only that row differs, and nothing of the old text stays
        let d = made_texts();
        for new in ["", "Door", &"x".repeat(33)] {
            let out = edited(&d, |v| v["texts"][1]["text"] = new.into()).unwrap();
            let Datb::Texts(t) = datb(&out).unwrap() else { panic!() };
            assert_eq!((t[0].text.as_str(), t[1].text.as_str()), ("Hood", new));
            let row = d.len() - 40;
            assert_eq!((out.len(), &out[..row + 4]), (d.len(), &d[..row + 4]));
            assert!(out[row + 6 + new.len()..].iter().all(|b| *b == 0));
        }

        // every part of a place, and the bytes that fill its cell stay
        let d = made_world();
        let out = edited(&d, |v| v["tables"][0][0]["place"] = serde_json::json!({"name": "shop", "index": 5, "position": [-0.5, 7, 1e3], "value": 9})).unwrap();
        let v: Value = serde_json::from_str(&datb_json(&out, &Dict(&shop)).unwrap()).unwrap();
        assert_eq!(v["tables"][0][0]["place"], serde_json::json!({"name": "shop", "index": 5, "position": [-0.5, 7, 1000], "value": 9}));
        let Datb::World(t) = datb(&out).unwrap() else { panic!() };
        let (_, at, cell) = t[0][0].cells[1];
        assert_eq!(cell[21..], [4, 4, 4]);
        assert_eq!((&out[..at], &out[at + 24..]), (&d[..at], &d[at + 24..]));

        // the bytes of a column that is not known, under its hash or a name of it
        let out = edited(&d, |v| v["tables"][0][1]["0x01020304"] = "ffee".into()).unwrap();
        assert_eq!((0..d.len()).filter(|&i| d[i] != out[i]).collect::<Vec<_>>(), [d.len() - 2, d.len() - 1]);
        assert_eq!(out[d.len() - 2..], [0xFF, 0xEE]);

        // two mods that change one place in two ways both count
        let one = |key: &str, to: Value| {
            let mut v: Value = serde_json::from_str(&datb_json(&d, &Dict(&|_| None)).unwrap()).unwrap();
            v["tables"][0][0]["place"][key] = to;
            datb_edits(&d, &v.to_string()).unwrap()
        };
        let both = [one("index", 3.into()), one("position", serde_json::json!([1.5, -2, 8]))].concat();
        assert_eq!(both.len(), 2);
        assert!(datb_json(&datb_apply(&d, &both).unwrap(), &Dict(&|_| None)).unwrap().contains(r#""index": 3, "position": [1.5, -2, 8], "value": 2"#));
    }

    #[test]
    fn data_tables_changes_that_are_refused() {
        type Change = fn(&mut Value);
        let says = |d: &[u8], change: Change, says: &str| {
            let e = format!("{:#}", edited(d, change).expect_err(says));
            assert!(e.contains(says), "{e:?} does not say {says:?}");
        };
        let d = made_texts();
        let texts: [(Change, &str); 6] = [
            (|v| v["texts"][0]["text"] = "x".repeat(34).into(), "texts/0 (PART_A): \"xxx"),
            (|v| v["texts"][0]["text"] = 5.into(), "5 is not a text of up to 33 bytes"),
            (|v| v["texts"][1]["key"] = "PART_C".into(), "texts/1 (PART_B): the key cannot be changed"),
            (|v| v["texts"][1] = serde_json::json!({"key": "PART_B"}), "\"text\" is missing"),
            (|v| { v["texts"].as_array_mut().unwrap().pop(); }, "texts: 1 of them where the game's file has 2"),
            (|v| *v = serde_json::json!({"tables": []}), "\"tables\" is not in the game's file"),
        ];
        for (change, what) in texts {
            says(&d, change, what);
        }
        let d = made_world();
        let world: [(Change, &str); 15] = [
            (|v| v["tables"][0][0]["slot"] = 4.into(), "tables/0/0 (page 18, slot 0): the page and the slot cannot be changed"),
            (|v| v["tables"][0][0]["id"] = "0000000000000009".into(), "say which row it is"),
            (|v| v["tables"][0][0]["name"] = "other".into(), "say which row it is"),
            (|v| v["tables"][0][0]["place"]["position"] = serde_json::json!([1, 2]), "place: the position has 2 numbers and not 3"),
            (|v| v["tables"][0][0]["place"]["position"][1] = 1e39.into(), "place: 1e+39 is not a number the file can hold"),
            (|v| v["tables"][0][0]["place"]["value"] = 256.into(), "the value 256 is not a whole number from 0 to 255"),
            (|v| v["tables"][0][0]["place"]["index"] = 1.5.into(), "1.5 is not an index"),
            (|v| v["tables"][0][0]["place"]["name"] = "0x12".into(), "is not a hash of 8 digits"),
            (|v| v["tables"][0][0]["place"]["more"] = 1.into(), "\"more\" is not in the game's file"),
            (|v| v["tables"][0][1]["place"] = serde_json::json!({}), "tables/0/1 (page 18, slot 5): \"place\" is not in the game's file"),
            (|v| { v["tables"][0][1].as_object_mut().unwrap().remove("0x01020304"); }, "\"0x01020304\" is missing"),
            (|v| v["tables"][0][1]["0x01020304"] = "ab".into(), "0x01020304: 1 bytes where the game's has 2"),
            (|v| v["tables"][0][1]["0x01020304"] = "xy01".into(), "0x01020304: the data is not pairs of hex digits"),
            (|v| { v["tables"][0].as_array_mut().unwrap().pop(); }, "tables/0: 1 of them where the game's file has 2"),
            (|v| { v["tables"].as_array_mut().unwrap().pop(); }, "tables: 0 of them where the game's file has 1"),
        ];
        for (change, what) in world {
            says(&d, change, what);
        }
    }

    /// Both files come out the same when nothing is changed. When every text, place, script and unknown cell is, the new JSON
    /// is what comes back.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn game_data_tables_write_back() {
        let cells = std::sync::atomic::AtomicUsize::new(0);
        crate::tests::every(&["datb"], |_, d, _| {
            let json = datb_json(d, &Dict(&|_| None))?;
            ensure!(datb_edits(d, &json)?.is_empty() && datb_apply(d, &[])? == d, "an unedited one is not the same");
            let mut v: Value = serde_json::from_str(&json)?;
            let mut n = 0;
            for t in v.get_mut("texts").and_then(Value::as_array_mut).into_iter().flatten() {
                t["text"] = format!("{} 2", t["text"].as_str().unwrap()).into();
                n += 1;
            }
            for row in v.get_mut("tables").and_then(Value::as_array_mut).into_iter().flatten().flat_map(|t| t.as_array_mut().unwrap()) {
                for (key, x) in row.as_object_mut().unwrap() {
                    match key.as_str() {
                        "page" | "slot" | "id" | "id2" | "name" | "kind" => continue,
                        "place" => {
                            for i in 0..3 {
                                x["position"][i] = ((x["position"][i].as_f64().unwrap() as f32 + 0.5) as f64).into();
                            }
                            x["value"] = (x["value"].as_u64().unwrap() ^ 1).into();
                        }
                        "script" => x[1] = "0x12345678".into(),
                        _ => *x = format!("{}5a", &x.as_str().unwrap()[2..]).into(),
                    }
                    n += 1;
                }
            }
            let out = datb_apply(d, &datb_edits(d, &v.to_string())?)?;
            ensure!(out.len() == d.len() && out != d, "it has another size or did not change");
            let back = datb_json(&out, &Dict(&|_| None))?;
            ensure!(datb_edits(&out, &v.to_string())?.is_empty(), "what comes back is not what was written");
            ensure!(datb_apply(&out, &datb_edits(&out, &json)?)? == d, "changing it back does not give the game's file");
            ensure!(back != json, "the JSON is the same");
            cells.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        });
        let cells = cells.into_inner();
        println!("data tables written back: {cells} cells and texts changed");
        assert!(cells > 15_000);
    }

    #[test]
    fn a_small_table_cut_short() {
        for d in [made_duplicates(), made_presets(), made_extents(), made_texts(), made_world()] {
            let read = |d: &[u8]| {
                let _ = to_json(d, &none64);
                let json = datb_json(d, &Dict(&|_| None));
                let _ = json.and_then(|j| datb_edits(d, &j));
            };
            for i in 0..d.len().min(0x900) {
                for v in [0, 0xFF, d[i] ^ 0x80] {
                    let mut b = d.clone();
                    b[i] = v;
                    read(&b);
                }
                read(&d[..i]);
            }
        }
    }

    /// Every file of these kinds in the game reads, and its JSON is JSON with as many of each.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn game_small_tables() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        let (pairs, presets) = ("ttdb/globalduplicates.ztdup", "shaders/sga_spsdb/presets.spsdb");
        ctx.names.add(pairs);
        ctx.names.add(presets);
        let mut found = [0, 0];
        for a in ctx.archives(&dir).unwrap() {
            for e in &a.entries {
                let name = ctx.name(e);
                if name != pairs && name != presets {
                    continue;
                }
                let d = a.read(&ctx.exe, e).unwrap();
                let (_, key, n) = contents(&d).unwrap();
                let v: Value = serde_json::from_str(&to_json(&d, &none64).unwrap()).unwrap();
                let list = v[if key == "pairs" { "duplicates" } else { key }].as_array().unwrap();
                assert_eq!(list.len(), n.unwrap(), "{}/{name}", a.label);
                if name == pairs {
                    assert!(duplicates(&d).unwrap().windows(2).all(|w| w[0].0 < w[1].0), "the pairs of {} are not sorted", a.label);
                }
                found[(name == presets) as usize] += 1;
            }
        }
        println!("ztdup and spsdb: PASS {found:?}");
        assert_eq!(found, [5, 1]);
        crate::tests::every(&["datb"], |_, d, _| {
            let rows = datb(d)?.rows();
            ensure!(rows == 8 || rows == 4456, "{rows} rows");
            let v: Value = serde_json::from_str(&datb_json(d, &Dict(&|_| None))?)?;
            let n = match v["tables"].as_array() {
                Some(t) => t.iter().map(|t| t.as_array().map_or(0, Vec::len)).sum(),
                None => v["texts"].as_array().context("no texts")?.len(),
            };
            ensure!(n == rows, "{n} rows in the JSON");
            Ok(())
        });
    }

    /// The flat plants' table is the only file of its kind, and the models in it are models of the game.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn game_flat_plants() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (a, e) = ctx.open(&format!("{}/common.rpf/data/imposterextents.dat", dir.display())).unwrap();
        let d = a.read(&ctx.exe, &e.expect("the file")).unwrap();
        let all = extents(&d).unwrap();
        assert_eq!((all.len(), all[0].1.len()), (801, 64));
        let v: Value = serde_json::from_str(&to_json(&d, &none64).unwrap()).unwrap();
        assert_eq!(v["models"].as_array().unwrap().len(), 801);
        println!("flat plants: PASS {} models", all.len());
    }
}
