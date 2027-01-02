//! RBF0 files (the game's binary XML: menu and HUD layouts, credits, tuning) to XML and back.
//! The layout is in docs/FORMAT.md ("RBF0"). The whole file is rebuilt from the XML, so values,
//! strings, elements and attributes can be added, changed and removed; an unedited XML gives the
//! file's own bytes (`to_xml` checks that for every file it converts).
//!
//! The XML is `<rbf version="1">` around the one root element. An attribute value is text; a
//! number or flag carries its kind as a prefix (`int:12`, `float:0.5`, `bool:true`), a string that
//! itself begins with a prefix gets `str:`. A node the file stores as one token (an element that
//! has only `value`, or only `x`, `y`, `z`, and nothing inside) is written the same way. Text is
//! the element's content; text that is not text, and text beside child elements, is
//! `<rbf-bytes>` (hex) and `<rbf-text>`.

use anyhow::{bail, ensure, Context, Result};
use std::collections::HashMap;
use std::fmt::Write as _;

pub const MAGIC: &[u8] = b"RBF0";
const KINDS: [&str; 4] = ["int:", "float:", "bool:", "str:"];
/// Elements nested in elements, either way; the deepest of the game's files has 37. Recursion needs a bound
/// so that a damaged file or a hand-made XML is an error, not a stack overflow.
const MAX_DEPTH: usize = 256;

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Str(Vec<u8>),
    Int(i64),
    /// a double, or a float widened to one when the file has no version
    Float(f64),
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq)]
enum Item {
    Elem(Elem),
    /// a node stored as one token: type 1 (int), 2/3 (true, false) or 4 (float)
    Leaf(String, Value),
    /// type 5: three floats
    Vec3(String, [f32; 3]),
    Text(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
struct Elem {
    name: String,
    attrs: Vec<(String, Value)>,
    kids: Vec<Item>,
}

#[derive(Debug, PartialEq)]
struct Doc {
    /// the u16 after the 0xFFFB token; None when the file has no such token
    version: Option<u16>,
    root: Elem,
}

impl Doc {
    /// Integers and floats are 8 bytes only when the version is 1, else 4.
    fn wide(&self) -> bool {
        self.version == Some(1)
    }
}

// ---- bytes to tree ----

struct Rd<'a> {
    d: &'a [u8],
    p: usize,
    names: Vec<String>,
    wide: bool,
    depth: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let b = self.d.get(self.p..self.p.saturating_add(n)).with_context(|| format!("offset {}: the file ends inside a {n}-byte field", self.p))?;
        self.p += n;
        Ok(b)
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    /// A token: (the u16, node type, name id). 0xFFFE is followed by a u32 of type in the top 4 bits and id.
    fn token(&mut self) -> Result<(u16, u16, u32)> {
        let t = self.u16()?;
        if t == 0xFFFE {
            let x = self.u32()?;
            return Ok((t, (x >> 28) as u16, x & 0xFFF_FFFF));
        }
        Ok((t, t >> 12, (t & 0xFFF) as u32))
    }
    /// The name a token stands for; a name's first use is followed by its length and bytes.
    fn name(&mut self, id: u32) -> Result<String> {
        if id as usize == self.names.len() {
            let n = self.u16()? as usize;
            let s = String::from_utf8(self.take(n)?.to_vec()).context("a name is not UTF-8")?;
            self.names.push(s);
        }
        self.names.get(id as usize).cloned().with_context(|| format!("offset {}: name {id} is used before it is defined", self.p))
    }
    fn num(&mut self, float: bool) -> Result<Value> {
        Ok(match (self.wide, float) {
            (true, false) => Value::Int(i64::from_le_bytes(self.take(8)?.try_into().unwrap())),
            (true, true) => Value::Float(f64::from_le_bytes(self.take(8)?.try_into().unwrap())),
            (false, false) => Value::Int(i32::from_le_bytes(self.take(4)?.try_into().unwrap()) as i64),
            (false, true) => Value::Float(f32::from_le_bytes(self.take(4)?.try_into().unwrap()) as f64),
        })
    }
    /// An element after its name token: two words the game reads and drops (0 in every file seen), the
    /// attribute count, the attributes, then the nodes up to 0xFFFF.
    fn elem(&mut self, name: String) -> Result<Elem> {
        self.depth += 1;
        ensure!(self.depth <= MAX_DEPTH, "offset {}: <{name}> is nested more than {MAX_DEPTH} deep", self.p);
        let e = self.elem_in(name);
        self.depth -= 1;
        e
    }
    fn elem_in(&mut self, name: String) -> Result<Elem> {
        let at = self.p;
        let (a, b, n) = (self.u16()?, self.u16()?, self.u16()?);
        ensure!(a == 0 && b == 0, "offset {at}: <{name}> has the words {a:#x}, {b:#x} where the game's files have 0; their meaning is not known");
        let mut attrs = Vec::new();
        for _ in 0..n {
            let (_, ty, id) = self.token()?;
            let an = self.name(id)?;
            let v = match ty {
                1 => self.num(false)?,
                2 => Value::Bool(true),
                3 => Value::Bool(false),
                4 => self.num(true)?,
                6 => {
                    let l = self.u16()? as usize;
                    Value::Str(self.take(l)?.to_vec())
                }
                _ => bail!("offset {}: attribute {an} of <{name}> has type {ty}, not known", self.p),
            };
            attrs.push((an, v));
        }
        let mut kids = Vec::new();
        loop {
            let (t, ty, id) = self.token()?;
            match t {
                0xFFFF => return Ok(Elem { name, attrs, kids }),
                0xFFFD => {
                    let l = self.u32()? as usize;
                    kids.push(Item::Text(self.take(l)?.to_vec()));
                }
                0xFFFB | 0xFFFC => bail!("offset {}: token {t:#06x} inside <{name}> (a header or comment) is not supported", self.p - 2),
                _ => {
                    let n = self.name(id)?;
                    kids.push(match ty {
                        0 => Item::Elem(self.elem(n)?),
                        1 | 4 => Item::Leaf(n, self.num(ty == 4)?),
                        2 | 3 => Item::Leaf(n, Value::Bool(ty == 2)),
                        5 => {
                            let mut v = [0f32; 3];
                            for x in &mut v {
                                *x = f32::from_le_bytes(self.take(4)?.try_into().unwrap());
                            }
                            Item::Vec3(n, v)
                        }
                        _ => bail!("offset {}: node <{n}> has type {ty}, not known", self.p),
                    });
                }
            }
        }
    }
}

impl Doc {
    fn parse(d: &[u8]) -> Result<Doc> {
        ensure!(d.starts_with(MAGIC), "not an RBF0 file");
        let mut r = Rd { d, p: 4, names: Vec::new(), wide: false, depth: 0 };
        let mut version = None;
        if d.get(4..6) == Some(&[0xFB, 0xFF]) {
            r.p = 6;
            version = Some(r.u16()?);
            r.wide = version == Some(1);
        }
        let (_, ty, id) = r.token()?;
        ensure!(ty == 0, "offset {}: the root is not an element", r.p);
        let name = r.name(id)?;
        let root = r.elem(name)?;
        ensure!(r.p == d.len(), "offset {}: {} bytes follow the root element", r.p, d.len() - r.p);
        Ok(Doc { version, root })
    }
}

// ---- tree to bytes ----

struct Wr {
    out: Vec<u8>,
    ids: HashMap<String, u32>,
    wide: bool,
}

impl Wr {
    fn token(&mut self, ty: u16, name: &str) -> Result<()> {
        ensure!(name.len() <= 0xFFFF, "a name of {} bytes is longer than the format's 65,535", name.len());
        let len = self.ids.len() as u32;
        let new = !self.ids.contains_key(name);
        let id = *self.ids.entry(name.to_string()).or_insert(len);
        if id <= 0xFFF {
            self.out.extend_from_slice(&((ty << 12) | id as u16).to_le_bytes());
        } else {
            self.out.extend_from_slice(&0xFFFEu16.to_le_bytes());
            self.out.extend_from_slice(&(((ty as u32) << 28) | id).to_le_bytes());
        }
        if new {
            self.out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            self.out.extend_from_slice(name.as_bytes());
        }
        Ok(())
    }
    fn num(&mut self, v: &Value, what: &str) -> Result<()> {
        match (v, self.wide) {
            (Value::Int(i), true) => self.out.extend_from_slice(&i.to_le_bytes()),
            (Value::Int(i), false) => self.out.extend_from_slice(&i32::try_from(*i).with_context(|| format!("{what}: {i} does not fit the 4 bytes of a file without version 1"))?.to_le_bytes()),
            (Value::Float(f), true) => self.out.extend_from_slice(&f.to_le_bytes()),
            (Value::Float(f), false) => self.out.extend_from_slice(&(*f as f32).to_le_bytes()),
            _ => unreachable!(),
        }
        Ok(())
    }
    fn elem(&mut self, e: &Elem) -> Result<()> {
        self.token(0, &e.name)?;
        ensure!(e.attrs.len() <= 0xFFFF, "<{}> has {} attributes, the format holds 65,535", e.name, e.attrs.len());
        self.out.extend_from_slice(&[0; 4]);
        self.out.extend_from_slice(&(e.attrs.len() as u16).to_le_bytes());
        for (n, v) in &e.attrs {
            let what = format!("<{}> {n}", e.name);
            match v {
                Value::Int(_) => self.token(1, n)?,
                Value::Bool(b) => self.token(if *b { 2 } else { 3 }, n)?,
                Value::Float(_) => self.token(4, n)?,
                Value::Str(_) => self.token(6, n)?,
            }
            match v {
                Value::Str(s) => {
                    ensure!(s.len() <= 0xFFFF, "{what}: a string of {} bytes is longer than the format's 65,535", s.len());
                    self.out.extend_from_slice(&(s.len() as u16).to_le_bytes());
                    self.out.extend_from_slice(s);
                }
                Value::Bool(_) => {}
                _ => self.num(v, &what)?,
            }
        }
        for k in &e.kids {
            match k {
                Item::Elem(c) => self.elem(c)?,
                Item::Leaf(n, v) => {
                    self.token(match v { Value::Int(_) => 1, Value::Bool(true) => 2, Value::Bool(false) => 3, _ => 4 }, n)?;
                    if !matches!(v, Value::Bool(_)) {
                        self.num(v, &format!("<{n}>"))?;
                    }
                }
                Item::Vec3(n, v) => {
                    self.token(5, n)?;
                    for x in v {
                        self.out.extend_from_slice(&x.to_le_bytes());
                    }
                }
                Item::Text(t) => {
                    self.out.extend_from_slice(&0xFFFDu16.to_le_bytes());
                    self.out.extend_from_slice(&u32::try_from(t.len()).context("a text of 4 GiB or more")?.to_le_bytes());
                    self.out.extend_from_slice(t);
                }
            }
        }
        self.out.extend_from_slice(&0xFFFFu16.to_le_bytes());
        Ok(())
    }
}

impl Doc {
    fn bytes(&self) -> Result<Vec<u8>> {
        let mut w = Wr { out: MAGIC.to_vec(), ids: HashMap::new(), wide: self.wide() };
        if let Some(v) = self.version {
            w.out.extend_from_slice(&[0xFB, 0xFF]);
            w.out.extend_from_slice(&v.to_le_bytes());
        }
        w.elem(&self.root)?;
        Ok(w.out)
    }
}

// ---- tree to XML ----

fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

/// A name as an XML name: letters, digits and `_` stay; any other character (a `:`, a
/// space, a hyphen) becomes `_xHHHH_` with its code point in hex, as OOXML does, and so does a
/// leading digit, and a `_` that begins what looks like such an escape.
fn enc_name(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for (i, c) in s.char_indices() {
        let looks = c == '_' && dec_at(&s[i..]).is_some();
        if (c.is_ascii_alphabetic() || c == '_' || (c.is_ascii_digit() && i > 0)) && !looks {
            o.push(c);
        } else {
            let _ = write!(o, "_x{:04X}_", c as u32);
        }
    }
    o
}

/// The character an escape `_xHHHH_` (4 to 6 hex digits) at the start of `s` stands for.
fn dec_at(s: &str) -> Option<(char, usize)> {
    let h = s.strip_prefix("_x")?;
    let n = h.find('_').filter(|n| (4..=6).contains(n) && h[..*n].bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some((char::from_u32(u32::from_str_radix(&h[..n], 16).ok()?)?, n + 3))
}

fn dec_name(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        match dec_at(&s[i..]) {
            Some((c, n)) => { o.push(c); i += n }
            None => { let c = s[i..].chars().next().unwrap(); o.push(c); i += c.len_utf8() }
        }
    }
    o
}

fn esc(s: &str, attr: bool) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' if attr => o.push_str("&quot;"),
            '\r' => o.push_str("&#13;"),
            '\t' | '\n' if attr => { let _ = write!(o, "&#{};", c as u32); }
            _ => o.push(c),
        }
    }
    o
}

fn show_f(f: f64, wide: bool) -> String {
    // a number the shortest text of which reads back to the same bits; others as their bits
    if wide {
        if f.is_finite() { format!("{f:?}") } else { format!("0x{:016X}", f.to_bits()) }
    } else if (f as f32).is_finite() {
        format!("{:?}", f as f32)
    } else {
        format!("0x{:08X}", (f as f32).to_bits())
    }
}

fn show(v: &Value, wide: bool, what: &str) -> Result<String> {
    Ok(match v {
        Value::Int(i) => format!("int:{i}"),
        Value::Float(f) => format!("float:{}", show_f(*f, wide)),
        Value::Bool(b) => format!("bool:{b}"),
        Value::Str(s) => {
            let t = std::str::from_utf8(s).with_context(|| format!("{what}: the string is not UTF-8"))?;
            ensure!(t.chars().all(xml_char), "{what}: the string holds a character XML cannot carry");
            if KINDS.iter().any(|k| t.starts_with(k)) { format!("str:{t}") } else { t.to_string() }
        }
    })
}

/// Text that XML can carry as it is: UTF-8, one NUL at the end and none else.
fn plain(t: &[u8]) -> Option<&str> {
    let s = t.strip_suffix(&[0])?;
    std::str::from_utf8(s).ok().filter(|s| !s.contains('\0') && s.chars().all(xml_char))
}

fn xml_item(x: &mut String, k: &Item, wide: bool, depth: usize) -> Result<()> {
    let pad = "  ".repeat(depth);
    match k {
        Item::Elem(e) => xml_elem(x, e, wide, depth)?,
        Item::Leaf(n, v) => {
            let en = enc_name(n);
            let _ = writeln!(x, "{pad}<{en} value=\"{}\"/>", esc(&show(v, wide, n)?, true));
        }
        Item::Vec3(n, v) => {
            let n = enc_name(n);
            let f = |a: f32| show_f(a as f64, false);
            let _ = writeln!(x, "{pad}<{n} x=\"float:{}\" y=\"float:{}\" z=\"float:{}\"/>", f(v[0]), f(v[1]), f(v[2]));
        }
        Item::Text(t) => match plain(t) {
            Some(s) => { let _ = writeln!(x, "{pad}<rbf-text>{}</rbf-text>", esc(s, false)); }
            None => {
                let hex: Vec<String> = t.iter().map(|b| format!("{b:02x}")).collect();
                let _ = writeln!(x, "{pad}<rbf-bytes>{}</rbf-bytes>", hex.join(" "));
            }
        },
    }
    Ok(())
}

fn xml_elem(x: &mut String, e: &Elem, wide: bool, depth: usize) -> Result<()> {
    let name = enc_name(&e.name);
    let pad = "  ".repeat(depth);
    let _ = write!(x, "{pad}<{name}");
    for (n, v) in &e.attrs {
        let _ = write!(x, " {}=\"{}\"", enc_name(n), esc(&show(v, wide, &format!("<{}> {n}", e.name))?, true));
    }
    match e.kids.as_slice() {
        [] => x.push_str("/>\n"),
        // the usual case: one text, written inline
        [Item::Text(t)] if plain(t).is_some_and(|s| !s.is_empty()) => {
            let _ = writeln!(x, ">{}</{name}>", esc(plain(t).unwrap(), false));
        }
        kids => {
            x.push_str(">\n");
            for k in kids {
                xml_item(x, k, wide, depth + 1)?;
            }
            let _ = writeln!(x, "{pad}</{name}>");
        }
    }
    Ok(())
}

/// The XML of an RBF0 file. The XML is read back and written again before it is returned: a file
/// that would not come back byte for byte is refused, with the reason.
pub fn to_xml(d: &[u8]) -> Result<String> {
    let doc = Doc::parse(d)?;
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- RBF0 data (vicerpf): values, strings and elements may be edited; the layout is in docs/FORMAT.md -->\n<rbf");
    if let Some(v) = doc.version {
        let _ = write!(x, " version=\"{v}\"");
    }
    x.push_str(">\n");
    xml_elem(&mut x, &doc.root, doc.wide(), 1)?;
    x.push_str("</rbf>\n");
    let back = apply(&x).context("the XML does not read back")?;
    if back != d {
        let at = back.iter().zip(d).take_while(|(a, b)| a == b).count();
        bail!("the file would not come back byte for byte from its XML (first difference at offset {at}; it holds a form vicerpf does not write the way the file has it)");
    }
    Ok(x)
}

// ---- XML to tree ----

fn read_value(s: &str, wide: bool) -> Result<Value> {
    let bad = || format!("{s:?} is not a value of its kind");
    Ok(if let Some(t) = s.strip_prefix("int:") {
        Value::Int(t.parse::<i64>().with_context(bad)?)
    } else if let Some(t) = s.strip_prefix("float:") {
        let hex = t.strip_prefix("0x");
        Value::Float(match (hex, wide) {
            (Some(h), true) => f64::from_bits(u64::from_str_radix(h, 16).with_context(bad)?),
            (Some(h), false) => f32::from_bits(u32::from_str_radix(h, 16).with_context(bad)?) as f64,
            (None, true) => t.parse::<f64>().with_context(bad)?,
            (None, false) => t.parse::<f32>().with_context(bad)? as f64,
        })
    } else if let Some(t) = s.strip_prefix("bool:") {
        Value::Bool(match t { "true" => true, "false" => false, _ => bail!(bad()) })
    } else {
        Value::Str(s.strip_prefix("str:").unwrap_or(s).as_bytes().to_vec())
    })
}

fn read_elem(n: roxmltree::Node, wide: bool, depth: usize) -> Result<Elem> {
    let name = dec_name(n.tag_name().name());
    ensure!(depth <= MAX_DEPTH, "<{name}> (line {}) is nested more than {MAX_DEPTH} deep", n.document().text_pos_at(n.range().start).row);
    let at = |n: roxmltree::Node| n.document().text_pos_at(n.range().start).row;
    let mut attrs = Vec::new();
    for a in n.attributes() {
        attrs.push((dec_name(a.name()), read_value(a.value(), wide).with_context(|| format!("<{name}> {} (line {})", a.name(), at(n)))?));
    }
    let mut kids = Vec::new();
    let has_elems = n.children().any(|c| c.is_element());
    let text: String = n.children().filter(|c| c.is_text()).filter_map(|c| c.text()).collect();
    if !has_elems {
        if !text.is_empty() {
            kids.push(Item::Text([text.as_bytes(), &[0]].concat()));
        }
    } else {
        ensure!(text.trim().is_empty(), "<{name}> (line {}) has text beside elements; put the text in <rbf-text>", at(n));
        for c in n.children().filter(|c| c.is_element()) {
            kids.push(read_item(c, wide, depth + 1)?);
        }
    }
    Ok(Elem { name, attrs, kids })
}

fn read_item(n: roxmltree::Node, wide: bool, depth: usize) -> Result<Item> {
    let tag = n.tag_name().name();
    let line = || n.document().text_pos_at(n.range().start).row;
    match tag {
        "rbf-text" => {
            ensure!(n.attributes().next().is_none() && !n.children().any(|c| c.is_element()), "<rbf-text> (line {}) holds attributes or elements", line());
            let t: String = n.children().filter_map(|c| c.text()).collect();
            Ok(Item::Text([t.as_bytes(), &[0]].concat()))
        }
        "rbf-bytes" => {
            let t: String = n.children().filter_map(|c| c.text()).collect();
            let h: Vec<u8> = t.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
            ensure!(h.len() % 2 == 0 && h.iter().all(u8::is_ascii_hexdigit) && !n.children().any(|c| c.is_element()), "<rbf-bytes> (line {}) is not pairs of hex digits", line());
            Ok(Item::Text(h.chunks(2).map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap()).collect()))
        }
        _ => {
            ensure!(!tag.starts_with("rbf-"), "<{tag}> (line {}): names beginning rbf- are the file's own", line());
            let e = read_elem(n, wide, depth)?;
            // the forms the game stores as one token (see the module comment)
            let names: Vec<&str> = e.attrs.iter().map(|a| a.0.as_str()).collect();
            Ok(match (e.kids.is_empty(), names.as_slice(), e.attrs.iter().map(|a| &a.1).collect::<Vec<_>>().as_slice()) {
                (true, ["value"], [Value::Int(_) | Value::Float(_) | Value::Bool(_)]) => Item::Leaf(e.name, e.attrs[0].1.clone()),
                (true, ["x", "y", "z"], [Value::Float(a), Value::Float(b), Value::Float(c)]) => Item::Vec3(e.name, [*a as f32, *b as f32, *c as f32]),
                _ => Item::Elem(e),
            })
        }
    }
}

/// The RBF0 file for `xml` (as `to_xml` wrote it, edited).
pub fn apply(xml: &str) -> Result<Vec<u8>> {
    let x = roxmltree::Document::parse(xml).context("reading the XML")?;
    let r = x.root_element();
    ensure!(r.tag_name().name() == "rbf", "the XML's root element is <{}>, not <rbf>", r.tag_name().name());
    let version = r.attribute("version").map(|v| v.parse::<u16>().with_context(|| format!("version {v:?} is not a number up to 65,535"))).transpose()?;
    // the game's reader takes any word, but every game file has 1 or none, and what another means is not known
    ensure!(matches!(version, None | Some(1)), "<rbf version=\"{}\">: the game's files have version 1 (8-byte numbers) or no version (4-byte numbers); give one of those", version.unwrap_or(0));
    let mut kids = r.children().filter(|c| c.is_element());
    let (Some(root), None) = (kids.next(), kids.next()) else { bail!("<rbf> must hold exactly one element") };
    ensure!(!r.children().any(|c| c.is_text() && !c.text().unwrap_or("").trim().is_empty()), "<rbf> holds text");
    let root = match read_item(root, version == Some(1), 1)? {
        Item::Elem(e) => e,
        _ => bail!("the root <{}> is not an element with content or attributes of its own", root.tag_name().name()),
    };
    Doc { version, root }.bytes()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One of everything, in the 8-byte form: names reused, a long name table slot, binary text.
    pub(crate) fn sample(version: Option<u16>) -> Vec<u8> {
        let mut e = Elem { name: "Root".into(), attrs: vec![("type".into(), Value::Str(b"int:7".to_vec())), ("n".into(), Value::Int(-3)), ("f".into(), Value::Float(0.25)), ("on".into(), Value::Bool(true)), ("off".into(), Value::Bool(false))], kids: vec![] };
        let item = Elem { name: "Item".into(), attrs: vec![("key".into(), Value::Str(b"0".to_vec()))], kids: vec![Item::Text(b"a < b & \"c\"\r\n\0".to_vec())] };
        e.kids.push(Item::Elem(item.clone()));
        e.kids.push(Item::Leaf("Alpha".into(), Value::Int(255)));
        e.kids.push(Item::Leaf("Alpha".into(), Value::Float(-1.5)));
        e.kids.push(Item::Leaf("Visible".into(), Value::Bool(false)));
        e.kids.push(Item::Vec3("Pos".into(), [1.0, -2.5, 0.1]));
        e.kids.push(Item::Elem(Elem { name: "Blob".into(), attrs: vec![("content".into(), Value::Str(b"f32_array".to_vec()))], kids: vec![Item::Text(vec![0, 0, 0x20, 0x41, 0])] }));
        e.kids.push(Item::Elem(Elem { name: "Mixed".into(), attrs: vec![], kids: vec![Item::Text(b"one\0".to_vec()), Item::Elem(item), Item::Text(b"\0".to_vec())] }));
        e.kids.push(Item::Elem(Elem { name: "Empty".into(), attrs: vec![], kids: vec![] }));
        Doc { version, root: e }.bytes().unwrap()
    }

    #[test]
    fn every_kind_of_value_round_trips() {
        for v in [Some(1), None] {
            let mut d = sample(v);
            if v.is_none() {
                // 4-byte numbers: the -1.5 and 0.25 survive, so does the whole file
                assert!(Doc::parse(&d).unwrap().version.is_none());
            }
            let x = to_xml(&d).unwrap();
            assert_eq!(apply(&x).unwrap(), d, "{x}");
            assert!(x.contains("type=\"str:int:7\"") && x.contains("n=\"int:-3\"") && x.contains("<Visible value=\"bool:false\"/>"), "{x}");
            assert!(x.contains("<Pos x=\"float:1.0\" y=\"float:-2.5\" z=\"float:0.1\"/>"), "{x}");
            assert!(x.contains("<rbf-bytes>00 00 20 41 00</rbf-bytes>") && x.contains("&#13;"), "{x}");
            d.push(0);
            assert!(Doc::parse(&d).unwrap_err().to_string().contains("bytes follow"));
        }
    }

    #[test]
    fn an_edit_that_changes_lengths_reads_back() {
        let d = sample(Some(1));
        let x = to_xml(&d).unwrap();
        // a longer string, a removed element, an added element with a new name and a new attribute
        let y = x.replace("key=\"0\"", "key=\"a much longer string than before\"").replace("  <Empty/>\n", "  <Added kind=\"bool:true\" size=\"int:9\"><Inner>text</Inner></Added>\n");
        assert!(y != x);
        let e = apply(&y).unwrap();
        assert!(e.len() > d.len());
        let doc = Doc::parse(&e).unwrap();
        assert!(!doc.root.kids.iter().any(|k| matches!(k, Item::Elem(e) if e.name == "Empty")));
        let Some(Item::Elem(a)) = doc.root.kids.iter().find(|k| matches!(k, Item::Elem(e) if e.name == "Added")) else { panic!("{y}") };
        assert_eq!(a.attrs, [("kind".to_string(), Value::Bool(true)), ("size".to_string(), Value::Int(9))]);
        assert_eq!(a.kids, [Item::Elem(Elem { name: "Inner".into(), attrs: vec![], kids: vec![Item::Text(b"text\0".to_vec())] })]);
        assert!(to_xml(&e).unwrap().contains("a much longer string than before"));
    }

    #[test]
    fn refusals_name_the_element() {
        let d = sample(Some(1));
        let x = to_xml(&d).unwrap();
        let e = |y: &str| format!("{:#}", apply(y).unwrap_err());
        assert!(e(&x.replace("n=\"int:-3\"", "n=\"int:three\"")).contains("<Root> n"), "int");
        assert!(e(&x.replace("<Empty/>", "<Empty>stray<x/></Empty>")).contains("<Empty>"));
        assert!(e(&x.replace("<rbf version=\"1\">", "<rbf version=\"x\">")).contains("version"));
        assert!(e(&x.replace("<rbf version=\"1\">", "<rbf version=\"9\">")).contains("version 1 (8-byte numbers) or no version"));
        assert!(e(&x.replace("n=\"int:-3\"", "n=\"int:18446744073709551615\"")).contains("<Root> n"), "above i64");
        let narrow = to_xml(&sample(None)).unwrap().replace("int:255", "int:99999999999");
        assert!(e(&narrow).contains("<Alpha>"));
        // a name that is not an XML name cannot be shown
        let mut odd = Doc::parse(&d).unwrap();
        odd.root.attrs.push(("a:b".into(), Value::Str(b"u".to_vec())));
        odd.root.attrs.push(("_x0041_".into(), Value::Int(1)));
        odd.root.kids.push(Item::Leaf("9 lives-".into(), Value::Bool(true)));
        let ob = odd.bytes().unwrap();
        let ox = to_xml(&ob).unwrap();
        assert!(ox.contains(" a_x003A_b=\"u\"") && ox.contains(" _x005F_x0041_=") && ox.contains("<_x0039__x0020_lives_x002D_ "), "{ox}");
        assert_eq!(Doc::parse(&apply(&ox).unwrap()).unwrap(), odd);
        // a header-less file with a word set where the game has 0
        let mut z = sample(None);
        z[12] = 1;
        assert!(Doc::parse(&z).unwrap_err().to_string().contains("not known"));
    }

    #[test]
    fn nesting_is_bounded_both_ways() {
        let deep = |n: usize| Doc { version: Some(1), root: (0..n).fold(Elem { name: "L".into(), attrs: vec![], kids: vec![] }, |c, _| Elem { name: "E".into(), attrs: vec![], kids: vec![Item::Elem(c)] }) };
        let ok = deep(MAX_DEPTH - 1).bytes().unwrap();
        assert_eq!(apply(&to_xml(&ok).unwrap()).unwrap(), ok);
        let bad = deep(5000).bytes().unwrap();
        assert!(Doc::parse(&bad).unwrap_err().to_string().contains("nested more than"));
        let xml = format!("<rbf version=\"1\">{}{}</rbf>", "<a>".repeat(3000), "</a>".repeat(3000));
        assert!(apply(&xml).is_err());
        let xml = format!("<rbf version=\"1\">{}{}</rbf>", "<a>".repeat(MAX_DEPTH + 1), "</a>".repeat(MAX_DEPTH + 1));
        assert!(format!("{:#}", apply(&xml).unwrap_err()).contains("nested more than"));
    }

    #[test]
    fn ids_above_4095_use_the_long_token() {
        let kids = (0..4200).map(|i| Item::Leaf(format!("n{i}"), Value::Int(i))).collect();
        let d = Doc { version: Some(1), root: Elem { name: "R".into(), attrs: vec![], kids } }.bytes().unwrap();
        assert_eq!(Doc::parse(&d).unwrap().root.kids.len(), 4200);
        assert_eq!(apply(&to_xml(&d).unwrap()).unwrap(), d);
    }

    /// Every RBF0 entry of the package in VICERPF_GAME_DIR, counted by archive: the entries of type zmt
    /// (decoded, whatever their form) and every other entry stored as is (its first four bytes). Each
    /// must parse to its last byte, convert and come back byte for byte. Entries of other types that
    /// are compressed or encrypted are not looked at.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release rbf_entries -- --ignored --nocapture"]
    fn rbf_entries_of_the_package() {
        let Some(dir) = std::env::var_os("VICERPF_GAME_DIR").map(std::path::PathBuf::from) else { return };
        let ctx = crate::Ctx { exe: vicerpf_core::exe::Exe::load(&dir.join("game_scarlett_master.exe")).unwrap(), names: Default::default(), failed: Default::default(), json: false, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() };
        let (mut seen, mut parsed, mut back) = (0usize, 0usize, 0usize);
        let mut by = std::collections::BTreeMap::<String, usize>::new();
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| !a.is_archive(e)) {
                let zmt = e.ty.is_some_and(|t| ctx.exe.ext(t) == Some("zmt"));
                let plain = e.cipher.is_none() && e.chunks.is_empty() && e.size <= e.stored;
                let data = if zmt {
                    match a.read(&ctx.exe, e) { Ok(d) => d, Err(_) => continue }
                } else if plain && e.stored >= 4 && a.src.read_at(a.base + e.offset, 4).is_ok_and(|m| m == MAGIC) {
                    a.read(&ctx.exe, e).unwrap()
                } else {
                    continue
                };
                if !data.starts_with(MAGIC) { continue }
                seen += 1;
                *by.entry(a.label.clone()).or_default() += 1;
                match Doc::parse(&data) {
                    Ok(_) => parsed += 1,
                    Err(err) => eprintln!("{}/{:016x}: {err:#}", a.label, e.name),
                }
                match to_xml(&data).and_then(|x| apply(&x)) {
                    Ok(b) if b == data => back += 1,
                    Ok(_) => eprintln!("{}/{:016x}: not the same bytes", a.label, e.name),
                    Err(err) => eprintln!("{}/{:016x}: {err:#}", a.label, e.name),
                }
            }
        }
        for (k, n) in &by { eprintln!("{n:6} {k}") }
        eprintln!("{seen} RBF0 entries, {parsed} parse to their last byte, {back} convert and come back byte for byte");
        assert!(seen > 0 && parsed == seen && back == seen);
    }

    /// With VICERPF_RBF_DIR (files, e.g. `vicerpf extract data.rpf -p "*.zmt" -r`): every RBF0 file
    /// converts and comes back byte for byte.
    #[test]
    #[ignore]
    fn rbf_files_round_trip() {
        let Some(dir) = std::env::var_os("VICERPF_RBF_DIR") else { return };
        let (mut n, mut ok) = (0, 0);
        let mut stack = vec![std::path::PathBuf::from(dir)];
        while let Some(d) = stack.pop() {
            for f in std::fs::read_dir(&d).unwrap() {
                let p = f.unwrap().path();
                if p.is_dir() { stack.push(p); continue }
                let data = std::fs::read(&p).unwrap();
                if !data.starts_with(MAGIC) { continue }
                n += 1;
                match to_xml(&data) {
                    Ok(x) => { assert!(apply(&x).unwrap() == data, "{}", p.display()); ok += 1 }
                    Err(e) => eprintln!("{}: {e:#}", p.display()),
                }
            }
        }
        eprintln!("{n} RBF0 files, {ok} converted and back byte for byte");
        assert!(n > 0 && ok == n);
    }
}
