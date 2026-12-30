//! The saved script objects of the animation script (`.zasd`, type 96): mostly how each vehicle's doors, bonnet, boot and
//! steering wheel move. The layout is in docs/FORMAT.md ("Type 96"). Read only.
//!
//! The file has no field names or field types. A field is written as a number when every value it has in the file fits one,
//! and otherwise as the name its hash has, or the hash.

use crate::clip::{u16_at, u32_at};
use crate::psin::Dict;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::collections::HashMap;

/// The high half of a word that points at another element.
const REFERENCE: u32 = 0x71717171;
/// The type of an array.
const ARRAY: u32 = 0x14;
/// The game's file goes 10 elements deep.
const DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Int,
    Float,
    Hash,
}

struct Element<'a> {
    name: u32,
    flag: u16,
    /// The type of an object, or of what an array holds.
    ty: u32,
    /// The bytes of each item of an array; none for an object.
    item: Option<usize>,
    body: &'a [u8],
}

pub struct Objects<'a> {
    elements: Vec<Element<'a>>,
    /// The element at an offset.
    at: HashMap<usize, usize>,
    /// What a field holds, by type and the field's place in it.
    kinds: HashMap<(u32, usize), Kind>,
}

fn word(d: &[u8], i: usize) -> u32 {
    d.get(i * 4..i * 4 + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn is_int(v: u32) -> bool {
    (v as i32).unsigned_abs() < 1 << 20
}

fn is_float(v: u32) -> bool {
    let f = f32::from_bits(v).abs();
    f == 0.0 || (1e-9..1e7).contains(&f)
}

impl<'a> Element<'a> {
    /// The words of each item, or of the object.
    fn rows(&self) -> impl Iterator<Item = &'a [u8]> {
        self.body.chunks_exact(self.item.unwrap_or(self.body.len()).max(1))
    }
}

/// The offset a word pair of an element points at. The pairs lie on 8 bytes.
fn reference(row: &[u8], i: usize) -> Option<usize> {
    (word(row, i + 1) == REFERENCE && i * 4 + 8 <= row.len()).then(|| word(row, i) as usize)
}

/// The words of a row, and which of them are a reference: `f(place, Ok(offset))` or `f(place, Err(value))`.
fn fields(row: &[u8], mut f: impl FnMut(usize, std::result::Result<usize, u32>) -> Result<()>) -> Result<()> {
    let mut i = 0;
    while i < row.len() / 4 {
        match reference(row, i).filter(|_| i % 2 == 0) {
            Some(to) => {
                f(i, Ok(to))?;
                i += 2;
            }
            None => {
                f(i, Err(word(row, i)))?;
                i += 1;
            }
        }
    }
    Ok(())
}

pub fn read(d: &[u8]) -> Result<Objects<'_>> {
    ensure!(u32_at(d, 0x10)? == 0, "not a file of script objects");
    let n = u32_at(d, 0x14)? as usize;
    let table = n.checked_mul(8).and_then(|b| d.get(0x28..b.checked_add(0x28)?)).context("the table of elements is cut short")?;
    let mut starts: Vec<usize> = table.chunks_exact(8).map(|b| word(b, 0) as usize | (word(b, 1) as usize) << 32).collect();
    ensure!(starts.first().is_none_or(|s| *s == 0x28 + n * 8), "the elements do not follow their table");
    starts.push(d.len());
    let mut elements = Vec::with_capacity(n);
    for w in starts.windows(2) {
        let e = d.get(w[0]..w[1]).filter(|e| e.len() >= 16).with_context(|| format!("no element at {:#x}", w[0]))?;
        let (name, flag, ty) = (word(e, 0), u16_at(e, 6)?, word(e, 2));
        ensure!(e.len().is_multiple_of(16), "element at {:#x}: {} bytes", w[0], e.len());
        ensure!(u16_at(e, 4)? == 0 && word(e, 3) == 0, "element at {:#x}: a header of another kind", w[0]);
        elements.push(if ty == ARRAY {
            let (count, size) = (u32_at(e, 0x10)? as usize, u32_at(e, 0x18)? as usize);
            ensure!(u32_at(e, 0x14)? as usize == count, "array at {:#x}: two counts", w[0]);
            ensure!(size > 0 && size.is_multiple_of(4), "array at {:#x}: items of {size} bytes", w[0]);
            let end = count.checked_mul(size).and_then(|b| b.checked_add(0x30)).filter(|end| *end <= e.len() && e.len() - end < 16);
            let end = end.with_context(|| format!("array at {:#x}: {count} items of {size} bytes in {} bytes", w[0], e.len()))?;
            Element { name, flag, ty: u32_at(e, 0x28)?, item: Some(size), body: &e[0x30..end] }
        } else {
            Element { name, flag, ty, item: None, body: &e[16..] }
        });
    }
    let at: HashMap<usize, usize> = starts[..n].iter().enumerate().map(|(i, s)| (*s, i)).collect();
    // each element is a root, which has a name, or is pointed at once
    let mut used = vec![false; n];
    let mut kinds = HashMap::new();
    for e in &elements {
        for row in e.rows() {
            fields(row, |i, v| {
                match v {
                    Ok(to) => {
                        let to = to.checked_sub(8).and_then(|to| at.get(&to)).with_context(|| format!("a reference to {to:#x}, where no element is"))?;
                        ensure!(!std::mem::replace(&mut used[*to], true), "two references to one element");
                    }
                    Err(v) => {
                        let (int, float) = kinds.entry((e.ty, i)).or_insert((true, true));
                        (*int, *float) = (*int && is_int(v), *float && is_float(v));
                    }
                }
                Ok(())
            })?;
        }
    }
    for (e, used) in elements.iter().zip(used) {
        ensure!(used != (e.name != 0), "an element that is both a root and pointed at, or neither");
    }
    let kinds = kinds.into_iter().map(|(k, (int, float))| (k, if int { Kind::Int } else if float { Kind::Float } else { Kind::Hash })).collect();
    Ok(Objects { elements, at, kinds })
}

fn named(names: &Dict, hash: u32) -> String {
    Value::from((names.0)(hash).unwrap_or_else(|| format!("0x{hash:08X}"))).to_string()
}

impl Objects<'_> {
    pub fn len(&self) -> usize {
        self.elements.len()
    }

    fn value(&self, ty: u32, i: usize, v: u32, names: &Dict) -> String {
        match self.kinds.get(&(ty, i)) {
            Some(Kind::Int) => (v as i32).to_string(),
            Some(Kind::Float) => format!("{:?}", f32::from_bits(v)),
            _ if v == 0 => "0".into(),
            _ => named(names, v),
        }
    }

    fn write(&self, out: &mut String, e: &Element, depth: usize, written: &mut usize, names: &Dict) -> Result<()> {
        ensure!(depth < DEPTH, "elements more than {DEPTH} deep");
        *written += 1;
        let line = |out: &mut String, depth: usize| {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', depth * 2));
        };
        let mut row = |out: &mut String, row: &[u8]| -> Result<()> {
            out.push('[');
            fields(row, |i, v| {
                if i > 0 {
                    out.push_str(", ");
                }
                match v {
                    Ok(to) => {
                        let to = to.checked_sub(8).and_then(|to| self.at.get(&to)).context("a reference to no element")?;
                        self.write(out, &self.elements[*to], depth + 1, written, names)
                    }
                    Err(v) => {
                        out.push_str(&self.value(e.ty, i, v, names));
                        Ok(())
                    }
                }
            })?;
            out.push(']');
            Ok(())
        };
        if e.item.is_none() {
            out.push_str(&format!("{{\"type\": {}, \"fields\": ", named(names, e.ty)));
            row(out, e.body)?;
        } else {
            out.push_str(&format!("{{\"list_of\": {}, \"items\": [", named(names, e.ty)));
            for (i, r) in e.rows().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                line(out, depth + 1);
                row(out, r)?;
            }
            out.push(']');
        }
        out.push('}');
        Ok(())
    }
}

/// The roots as JSON, each with everything it points at written in its place.
pub fn to_json(d: &[u8], names: &Dict) -> Result<String> {
    let o = read(d)?;
    let mut out = String::from("{\"objects\": [");
    let mut written = 0;
    let mut first = true;
    for e in o.elements.iter().filter(|e| e.name != 0) {
        out.push_str(if std::mem::take(&mut first) { "\n  " } else { ",\n  " });
        let flag = if e.flag == 0xFFFF { -1 } else { e.flag as i32 };
        out.push_str(&format!("{{\"name\": {}, \"flag\": {flag}, \"object\": ", named(names, e.name)));
        o.write(&mut out, e, 1, &mut written, names)?;
        out.push('}');
    }
    out.push_str("\n]}\n");
    if written != o.len() {
        bail!("{} of {} elements belong to no root", o.len() - written, o.len());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vicerpf_core::hash::joaat;

    fn known(h: u32) -> Option<String> {
        ["car", "boot"].into_iter().find(|n| joaat(n) == h).map(String::from)
    }

    /// An element: its header, then its words, then zeros up to 16 bytes.
    fn element(name: u32, flag: u16, ty: u32, w: &[u32]) -> Vec<u8> {
        let mut e: Vec<u8> = [name, (flag as u32) << 16, ty, 0].iter().chain(w).flat_map(|v| v.to_le_bytes()).collect();
        e.resize(e.len().next_multiple_of(16), 0);
        e
    }

    fn file(elements: &[Vec<u8>]) -> Vec<u8> {
        let mut d = vec![0; 0x28];
        d[0x14..0x18].copy_from_slice(&(elements.len() as u32).to_le_bytes());
        let mut at = 0x28 + elements.len() * 8;
        for e in elements {
            d.extend((at as u64).to_le_bytes());
            at += e.len();
        }
        d.extend(elements.concat());
        d
    }

    /// A root that points at a list of two keys: a name, a number, a float.
    fn made() -> Vec<u8> {
        let list = 0x28 + 16 + 32;
        let keys = [joaat("boot"), 3, 0.5f32.to_bits(), 0x89ABCDEF, u32::MAX, 0];
        let head = [2, 2, 12, 0, 0, 0, 0x1234, 0];
        file(&[element(joaat("car"), 0xFFFF, 0x77, &[list + 8, REFERENCE]), element(0, 0, ARRAY, &[&head[..], &keys].concat())])
    }

    #[test]
    fn script_objects_read() {
        let d = made();
        assert_eq!(read(&d).unwrap().len(), 2);
        let json = to_json(&d, &Dict(&known)).unwrap();
        let v: Value = serde_json::from_str(&json).unwrap();
        let root = &v["objects"][0];
        assert_eq!((root["name"].as_str(), root["flag"].as_i64()), (Some("car"), Some(-1)));
        let list = &root["object"]["fields"][0];
        assert_eq!(list["list_of"], "0x00001234");
        assert_eq!(list["items"], serde_json::json!([["boot", 3, 0.5], ["0x89ABCDEF", -1, 0.0]]));
    }

    #[test]
    fn script_objects_cut_short() {
        let d = made();
        for n in 0..d.len() {
            assert!(to_json(&d[..n], &Dict(&known)).is_err(), "{n} bytes");
        }
        // any changed byte is read or refused, without a panic
        for i in 0..d.len() {
            for v in [0, 1, 0x7F, 0xFF] {
                let mut d = d.clone();
                d[i] = v;
                let _ = to_json(&d, &Dict(&known));
            }
        }
    }

    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn game_script_objects() {
        let total = std::sync::Mutex::new((0, 0, 0));
        crate::tests::every(&["asd"], |_, d, _| {
            let o = read(d)?;
            let json = to_json(d, &Dict(&|_| None))?;
            let v: Value = serde_json::from_str(&json)?;
            let roots = v["objects"].as_array().context("no list")?.len();
            for k in [Kind::Int, Kind::Float, Kind::Hash] {
                println!("{k:?} fields: {}", o.kinds.values().filter(|v| **v == k).count());
            }
            let mut t = total.lock().unwrap();
            *t = (t.0 + 1, t.1 + o.len(), t.2 + roots);
            if let Some(out) = std::env::var_os("VICERPF_OUT") {
                std::fs::write(std::path::Path::new(&out).join("zasd.json"), json)?;
            }
            Ok(())
        });
        let total = total.into_inner().unwrap();
        println!("script objects: PASS {} file, {} elements, {} roots", total.0, total.1, total.2);
        assert!(total.2 > 0);
    }
}
