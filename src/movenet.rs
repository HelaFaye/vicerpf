//! `.mrf`: animation networks (RPF9 type 64), read to JSON and written back from it.
//!
//! A network is a flat list of nodes: state machines, states, clips, blends, filters. Every node is described once, in [`Io::node`],
//! and that description runs both ways: reading fills a JSON object, writing takes the same keys out of it again. A key that is left
//! over after writing is an error, so a misspelt one is not lost silently.
//!
//! Layout: docs/FORMAT.md, "Type 64 (mrf)".

use anyhow::{bail, ensure, Context, Result};
use serde_json::{Map, Number, Value};
use std::collections::{HashMap, HashSet};
use vicerpf_core::hash::joaat;

type Obj = Map<String, Value>;

/// How one word is shown in JSON.
#[derive(Clone, Copy, PartialEq)]
enum K {
    Int,
    Hash,
    Float,
    /// 0 or 0x01000000: one byte that is true or false
    Bool,
    /// Not known: a small number, `true` or a hash, by its value
    Word,
}

/// What an optional field holds when its value is in the file.
#[derive(Clone, Copy)]
enum F {
    /// Nothing: the field is only on or off
    On,
    One(K),
    Many(&'static [K]),
    /// Where a clip comes from: a source, a dictionary and, unless the source is 3, a clip
    Clip,
    /// A filter dictionary and a filter in it
    Filter,
}

const TWO: F = F::Many(&[K::Hash, K::Hash]);
const FOUR: &[K] = &[K::Float; 4];

/// An optional field of a node: the bit its two flag bits start at, its key and what it holds.
type Field = (u32, &'static str, F);

const LABELS: &[(u16, &str)] = &[
    (0x01, "state machine"),
    (0x02, "input"),
    (0x03, "motion machine"),
    (0x04, "blend"),
    (0x05, "add"),
    (0x06, "filter"),
    (0x08, "frame"),
    (0x09, "class"),
    (0x0A, "blend many"),
    (0x0B, "clip"),
    (0x0C, "clip set"),
    (0x10, "reference"),
    (0x12, "identity"),
    (0x13, "merge"),
    (0x16, "state"),
    (0x17, "invalid"),
    (0x19, "network"),
    (0x1B, "network"),
    (0x1C, "class"),
];
const CONDITIONS: &[(u16, &str)] = &[(2, "request"), (3, "flag"), (4, "event"), (5, "parameter"), (6, "parameter"), (7, "parameter"), (8, "parameter"), (12, "boolean"), (14, "name")];

/// The parameter types of each class of node 09. 0x80 is added where the game skips the parameter.
const CLASS_09: &[(u32, &[u8])] = &[
    (0, &[0x0B, 0x0B, 0x0B, 0x09, 0x09, 0x09, 0x09, 0x02, 0x02, 0x01, 0x01, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x06, 0x04, 0x04, 0x04, 0x04, 0x04, 0x02, 0x02, 0x04, 0x02, 0x02]),
    (1, &[0x0B, 0x02, 0x09, 0x09, 0x0C, 0x0C, 0x0C, 0x0C, 0x0B, 0x0B, 0x0B, 0x0B, 0x0B, 0x0B, 0x0B, 0x0B, 0x0B, 0x09, 0x05, 0x05, 0x0B, 0x0B, 0x0C, 0x0C, 0x05, 0x05, 0x0B, 0x02]),
    (2, &[0x02, 0x0B, 0x09, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x0C, 0x0C, 0x0C, 0x02, 0x02, 0x06, 0x0C, 0x02, 0x0B, 0x09, 0x05, 0x05, 0x05, 0x06, 0x06, 0x0C]),
    (3, &[0x04, 0x02, 0x02, 0x02, 0x02]),
    (4, &[0x04, 0x04, 0x04, 0x04, 0x02, 0x02, 0x02, 0x04, 0x04]),
    (5, &[0x05, 0x02, 0x06, 0x04]),
    (6, &[0x04, 0x02, 0x0B, 0x0B, 0x01, 0x05, 0x02, 0x02, 0x02]),
    (7, &[0x04, 0x04]),
    (8, &[0x04, 0x04, 0x02, 0x0B, 0x0B, 0x01, 0x05, 0x02, 0x02, 0x06, 0x05, 0x06, 0x02]),
    (9, &[0x02, 0x04, 0x04, 0x04, 0x04, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0C, 0x04, 0x04, 0x04]),
    (10, &[0x05, 0x05, 0x14, 0x14, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x05, 0x05, 0x06, 0x05, 0x05, 0x02]),
    (11, &[0x0B, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0B, 0x04, 0x02, 0x0C]),
    (12, &[0x01, 0x0B, 0x09, 0x04, 0x01, 0x02, 0x02, 0x01, 0x02]),
    (13, &[0x14, 0x0B, 0x09, 0x04, 0x04, 0x02, 0x02, 0x02, 0x11]),
    (14, &[0x01, 0x04]),
    (15, &[0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0B, 0x0B, 0x04]),
    (16, &[]),
    (17, &[0x06, 0x06, 0x06, 0x06, 0x04, 0x04, 0x04, 0x0B]),
    (18, &[0x02, 0x05, 0x05, 0x01, 0x0B, 0x0B, 0x09, 0x0B, 0x0B, 0x0B, 0x0B, 0x02, 0x02, 0x05, 0x05, 0x04, 0x02, 0x05, 0x04, 0x02, 0x04, 0x04, 0x02, 0x02, 0x04, 0x04, 0x04]),
    (19, &[0x02, 0x05, 0x05, 0x01, 0x0B, 0x0B, 0x09, 0x0B, 0x0B, 0x02, 0x05, 0x05, 0x04, 0x02, 0x02, 0x05, 0x04, 0x02, 0x04, 0x04, 0x02, 0x04]),
    (20, &[0x04, 0x04, 0x05]),
    (23, &[0x01, 0x0B, 0x0B, 0x04]),
    (24, &[]),
    (25, &[0x0B, 0x0B, 0x0B, 0x0B, 0x0B, 0x0B, 0x09, 0x09, 0x09, 0x09, 0x09, 0x09, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0B, 0x0B, 0x0B, 0x0B, 0x0B, 0x0B, 0x04]),
    (27, &[0x05, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04]),
    (28, &[0x05, 0x05, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x05, 0x02, 0x05, 0x06, 0x05, 0x05, 0x02, 0x02, 0x06, 0x06, 0x02, 0x02, 0x02, 0x05, 0x02]),
    (29, &[0x14]),
];

/// For each class of node 1C: how many nodes feed it, and its parameter types as in [`CLASS_09`].
const CLASS_1C: &[(u32, usize, &[u8])] = &[
    (0, 1, &[0x16, 0x04, 0x06, 0x85]),
    (1, 1, &[0x16, 0x16, 0x85]),
    (2, 0, &[0x16, 0x16, 0x05, 0x04, 0x0B, 0x06, 0x86, 0x05, 0x85]),
    (3, 1, &[0x16, 0x0B, 0x02, 0x02, 0x05, 0x05, 0x05, 0x02, 0x04, 0x82, 0x04, 0x85]),
    (4, 1, &[0x16, 0x06, 0x0B, 0x02, 0x0B, 0x0F, 0x06, 0x85]),
    (5, 1, &[0x16, 0x04, 0x04, 0x04, 0x86, 0x04, 0x0B, 0x04, 0x0B, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x85]),
    (7, 0, &[0x16, 0x85]),
    (8, 0, &[0x16, 0x16, 0x04, 0x85]),
    (9, 1, &[0x16, 0x16, 0x04, 0x0B, 0x04, 0x06, 0x86, 0x84, 0x84, 0x86, 0x14, 0x85]),
    (10, 1, &[0x16, 0x04, 0x04, 0x05, 0x85, 0x85, 0x85, 0x84, 0x84, 0x96, 0x85, 0x85, 0x85, 0x86, 0x84, 0x84, 0x8F, 0x84, 0x06, 0x85]),
    (11, 1, &[0x16, 0x85]),
    (12, 1, &[0x16, 0x85]),
    (13, 1, &[0x16, 0x05, 0x85]),
    (14, 0, &[]),
    (15, 0, &[]),
    (16, 1, &[0x16, 0x0B, 0x02, 0x04, 0x85]),
    (17, 1, &[0x16, 0x85]),
    (18, 1, &[0x16, 0x85]),
    (19, 1, &[0x16, 0x05, 0x0B, 0x02, 0x0B, 0x04, 0x02, 0x04, 0x04, 0x06, 0x85]),
    (20, 1, &[0x16, 0x04, 0x85]),
    (21, 0, &[0x16, 0x0B, 0x0B, 0x0F, 0x06, 0x85]),
    (22, 0, &[0x16, 0x16, 0x85]),
    (23, 0, &[0x16, 0x02, 0x02, 0x06, 0x85]),
    (24, 0, &[0x16, 0x06, 0x86, 0x85]),
    (25, 0, &[0x16, 0x16, 0x05, 0x05, 0x0B, 0x06, 0x85]),
    (26, 0, &[0x16, 0x06, 0x85]),
    (27, 0, &[0x16, 0x06, 0x06, 0x06, 0x85]),
    (28, 0, &[0x16, 0x0F, 0x85]),
    (29, 1, &[0x16, 0x0F, 0x0E, 0x84, 0x85]),
    (30, 0, &[0x16, 0x0B, 0x0B, 0x0F, 0x06, 0x85]),
    (31, 0, &[0x16, 0x0E, 0x0E, 0x0B, 0x85]),
    (32, 0, &[0x16, 0x16, 0x06, 0x85]),
    (34, 1, &[0x16, 0x16, 0x0B, 0x0B, 0x06, 0x06, 0x86, 0x84, 0x86, 0x14, 0x85]),
    (35, 0, &[0x16, 0x85]),
    (36, 0, &[0x16, 0x85]),
    (37, 1, &[0x16, 0x0B, 0x0F, 0x0B, 0x0F, 0x06, 0x85]),
    (38, 1, &[0x16, 0x04, 0x0B, 0x86, 0x06, 0x86, 0x14, 0x85]),
    (39, 1, &[0x16, 0x06, 0x85]),
    (40, 1, &[0x16, 0x04, 0x04, 0x04, 0x04, 0x02, 0x85]),
    (41, 1, &[0x16, 0x85]),
    (42, 1, &[0x16, 0x0B, 0x04, 0x04, 0x06, 0x85]),
    (43, 1, &[0x16, 0x02, 0x85]),
];

fn class_09(c: u32) -> Result<Vec<u8>> {
    Ok(CLASS_09.iter().find(|x| x.0 == c).with_context(|| format!("node 09 has no class {c}"))?.1.to_vec())
}

/// The node count and the parameter types of a class of node 1C. Two classes build on class 5: its nodes come last, its parameters first.
fn class_1c(c: u32) -> Result<(usize, Vec<u8>)> {
    let one = |c: u32| CLASS_1C.iter().find(|x| x.0 == c).with_context(|| format!("node 1C has no class {c}"));
    let own = one(c)?;
    let (mut nodes, mut types) = (own.1, Vec::new());
    if c == 14 || c == 15 {
        let base = one(5)?;
        nodes += base.1;
        types.extend_from_slice(base.2);
    }
    types.extend_from_slice(own.2);
    Ok((nodes, types))
}

/// What a class parameter holds by its type; `None` when it has no words in either form.
fn param(t: u8) -> Result<Option<F>> {
    Ok(Some(match t {
        t if t & 0x80 != 0 => return Ok(None),
        0x03 | 0x07 | 0x08 | 0x0A | 0x0D | 0x12 | 0x18..=0x1C => return Ok(None),
        0x01 | 0x05 => F::One(K::Hash),
        0x02 => F::One(K::Bool),
        0x04 => F::One(K::Float),
        0x06 | 0x14 => F::One(K::Word),
        0x09 | 0x0C => F::Many(FOUR),
        0x0B => F::Many(&[K::Float; 3]),
        0x0E | 0x0F | 0x10 | 0x1D => F::On,
        0x11 => F::Clip,
        0x13 | 0x15 | 0x16 | 0x17 | 0x1E => TWO,
        _ => bail!("class parameter of type {t:02X}"),
    }))
}

pub(crate) fn float(v: u32) -> Option<Number> {
    let x: f64 = format!("{}", f32::from_bits(v)).parse().ok()?;
    if (x as f32).to_bits() == v { Number::from_f64(x) } else { None }
}

fn parse(k: K, v: &Value) -> Result<u32> {
    Ok(match v {
        Value::Bool(b) if matches!(k, K::Bool | K::Word) => (*b as u32) << 24,
        Value::Number(n) if k == K::Float => {
            let x = n.as_f64().context("not a number")? as f32;
            ensure!(x.is_finite(), "{n} is too big for a 32-bit number");
            x.to_bits()
        }
        Value::Number(n) if k != K::Bool => n.as_u64().and_then(|x| u32::try_from(x).ok()).with_context(|| format!("{n} is not a whole number from 0 to 4294967295"))?,
        Value::String(s) if s.starts_with("0x") => u32::from_str_radix(&s[2..], 16).ok().with_context(|| format!("{s} is not a hash"))?,
        Value::String(s) if matches!(k, K::Hash | K::Word) => joaat(s),
        _ => bail!("{v} does not fit here"),
    })
}

/// The number that a `"type"` starts with.
fn kind_of(m: &mut Obj, radix: u32) -> Result<u16> {
    kind(&m.remove("type").context("no \"type\"")?, radix)
}

fn kind(v: &Value, radix: u32) -> Result<u16> {
    let s = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
    u16::from_str_radix(s.split(' ').next().unwrap_or(""), radix).ok().with_context(|| format!("\"type\" {v} does not start with a number"))
}

fn label(t: String, name: Option<&(u16, &str)>) -> Value {
    Value::String(match name {
        Some((_, n)) => format!("{t} {n}"),
        None => t,
    })
}

/// The two flag bits a field gets for its JSON: 0 absent, 1 a value, 2 a parameter's name.
fn form(v: Option<&Value>) -> Result<u32> {
    Ok(match v {
        None => 0,
        Some(Value::Object(o)) if o.contains_key("parameter") => 2,
        Some(Value::Object(o)) if o.contains_key("form") => {
            let f = parse(K::Int, &o["form"])?;
            ensure!((1..4).contains(&f), "\"form\" goes from 1 to 3");
            f
        }
        Some(_) => 1,
    })
}

fn done(m: &Obj) -> Result<()> {
    match m.keys().next() {
        Some(k) => bail!("\"{k}\" is not known here"),
        None => Ok(()),
    }
}

/// The file on one side and JSON on the other. Every function below reads from `b` into the object, or writes from the object to `b`.
struct Io<'a> {
    write: bool,
    b: Vec<u8>,
    at: usize,
    /// Reading: the number of the node that starts at a position. Empty on the first pass, which only looks for the starts.
    starts: HashMap<usize, u32>,
    first: bool,
    /// Writing: the words that point at a node
    links: Vec<(usize, u32)>,
    names: &'a dyn Fn(u32) -> Option<String>,
}

impl Io<'_> {
    fn pos(&self) -> usize {
        if self.write { self.b.len() } else { self.at }
    }

    /// One number of `n` bytes: written as given, or read, and either way given back.
    fn raw(&mut self, v: u32, n: usize) -> Result<u32> {
        if self.write {
            ensure!(n == 4 || v >> (8 * n) == 0, "{v} does not fit in {n} bytes");
            self.b.extend_from_slice(&v.to_le_bytes()[..n]);
            return Ok(v);
        }
        let s = self.b.get(self.at..self.at + n).context("the file ends too early")?;
        self.at += n;
        Ok(s.iter().rev().fold(0, |a, &x| a << 8 | x as u32))
    }

    /// The word at `at` has to be `v`: put there, or compared.
    fn fix(&mut self, at: usize, v: usize, n: usize, what: &str) -> Result<()> {
        let v = u32::try_from(v)?;
        ensure!(n == 4 || v >> (8 * n) == 0, "{what} {v} does not fit in {n} bytes");
        if self.write {
            self.b[at..at + n].copy_from_slice(&v.to_le_bytes()[..n]);
        } else {
            ensure!(self.b[at..at + n] == v.to_le_bytes()[..n], "{what} at 0x{at:X} is not {v}");
        }
        Ok(())
    }

    fn show(&self, k: K, v: u32) -> Value {
        let hash = |v: u32| match (self.names)(v) {
            Some(n) if joaat(&n) == v && !n.starts_with("0x") => Value::String(n),
            _ => Value::String(format!("0x{v:08X}")),
        };
        match k {
            K::Int => v.into(),
            K::Float => float(v).map(Value::Number).unwrap_or_else(|| Value::String(format!("0x{v:08X}"))),
            K::Bool | K::Word if v == 1 << 24 => true.into(),
            K::Bool if v == 0 => false.into(),
            K::Hash | K::Word | K::Bool if v == 0 => 0.into(),
            K::Word if v < 0x10000 => v.into(),
            _ => hash(v),
        }
    }

    fn value(&mut self, k: K, v: Option<&Value>, n: usize) -> Result<Value> {
        let w = match v {
            Some(v) if self.write => parse(k, v)?,
            _ => 0,
        };
        let w = self.raw(w, n)?;
        Ok(if self.write { Value::Null } else { self.show(k, w) })
    }

    /// A number of `n` bytes under `key`, left out of the JSON when it is 0.
    fn num(&mut self, m: &mut Obj, key: &str, k: K, n: usize) -> Result<u32> {
        let w = match m.remove(key) {
            Some(v) if self.write => parse(k, &v).with_context(|| format!("\"{key}\""))?,
            _ => 0,
        };
        let w = self.raw(w, n).with_context(|| format!("\"{key}\""))?;
        if !self.write && w != 0 {
            m.insert(key.to_string(), self.show(k, w));
        }
        Ok(w)
    }

    fn word(&mut self, m: &mut Obj, key: &str, k: K) -> Result<u32> {
        self.num(m, key, k, 4)
    }

    /// Words that are not known, under their place in the record: `+2C`.
    fn words(&mut self, m: &mut Obj, from: usize, kinds: &[K]) -> Result<()> {
        for (i, &k) in kinds.iter().enumerate() {
            self.word(m, &format!("+{:02X}", from + 4 * i), k)?;
        }
        Ok(())
    }

    /// The offset of another node, from the word itself. JSON has the node's number.
    fn link(&mut self, v: Option<&Value>) -> Result<Value> {
        let at = self.pos();
        if self.write {
            let id = parse(K::Int, v.context("no node to point at")?)?;
            self.links.push((at, id));
            self.raw(0, 4)?;
            return Ok(Value::Null);
        }
        let to = at as i64 + self.raw(0, 4)? as i32 as i64;
        if self.first {
            return Ok(0.into());
        }
        let id = usize::try_from(to).ok().and_then(|t| self.starts.get(&t)).with_context(|| format!("the offset at 0x{at:X} is not a node's"))?;
        Ok((*id).into())
    }

    fn node_link(&mut self, m: &mut Obj, key: &str) -> Result<u32> {
        let v = m.remove(key);
        let id = v.as_ref().map(|v| parse(K::Int, v)).transpose()?;
        let r = self.link(v.as_ref()).with_context(|| format!("\"{key}\""))?;
        if self.write {
            return Ok(id.unwrap_or(0));
        }
        let id = parse(K::Int, &r)?;
        m.insert(key.to_string(), r);
        Ok(id)
    }

    /// How many entries the list under `key` has. Only for writing; 0 when reading.
    fn len(&self, m: &Obj, key: &str) -> Result<u32> {
        Ok(match m.get(key) {
            Some(Value::Array(a)) if self.write => u32::try_from(a.len())?,
            Some(_) if self.write => bail!("\"{key}\" is not a list"),
            _ => 0,
        })
    }

    /// A list of `n` entries, left out of the JSON when it is empty.
    fn each(&mut self, m: &mut Obj, key: &str, n: u32, mut f: impl FnMut(&mut Self, Option<&Value>) -> Result<Value>) -> Result<()> {
        let old = match m.remove(key) {
            Some(Value::Array(a)) => a,
            Some(_) => bail!("\"{key}\" is not a list"),
            None => Vec::new(),
        };
        ensure!(!self.write || old.len() == n as usize, "\"{key}\" has {} entries and not {n}", old.len());
        let mut new = Vec::new();
        for i in 0..n as usize {
            new.push(f(self, old.get(i)).with_context(|| format!("\"{key}\" {i}"))?);
        }
        if !self.write && !new.is_empty() {
            m.insert(key.to_string(), Value::Array(new));
        }
        Ok(())
    }

    /// One object: `f` fills it or takes it apart.
    fn object(&mut self, v: Option<&Value>, f: impl FnOnce(&mut Self, &mut Obj) -> Result<()>) -> Result<Value> {
        let mut m = match v {
            Some(Value::Object(o)) => o.clone(),
            Some(_) if self.write => bail!("not an object"),
            _ => Obj::new(),
        };
        f(self, &mut m)?;
        if self.write {
            done(&m)?;
        }
        Ok(Value::Object(m))
    }

    fn objects(&mut self, m: &mut Obj, key: &str, n: u32, mut f: impl FnMut(&mut Self, &mut Obj) -> Result<()>) -> Result<()> {
        self.each(m, key, n, |s, v| s.object(v, &mut f))
    }

    fn node_links(&mut self, m: &mut Obj, key: &str, n: u32) -> Result<()> {
        self.each(m, key, n, |s, v| s.link(v))
    }

    /// A count and that many words.
    fn hashes(&mut self, m: &mut Obj, key: &str) -> Result<()> {
        let n = self.len(m, key)?;
        let n = self.raw(n, 4)?;
        self.each(m, key, n, |s, v| s.value(K::Hash, v, 4))
    }

    fn array(&mut self, v: Option<&Value>, kinds: &[K]) -> Result<Value> {
        let old = match v {
            Some(Value::Array(a)) => a.as_slice(),
            _ => &[],
        };
        ensure!(!self.write || old.len() == kinds.len(), "needs a list of {} values", kinds.len());
        let mut new = Vec::new();
        for (i, &k) in kinds.iter().enumerate() {
            new.push(self.value(k, old.get(i), 4)?);
        }
        Ok(Value::Array(new))
    }

    /// The words of an optional field whose two flag bits are `mode`.
    fn field(&mut self, m: &mut Obj, key: &str, mode: u32, f: F) -> Result<()> {
        let old = m.remove(key);
        let v = self.field_value(old.as_ref(), mode, f).with_context(|| format!("\"{key}\""))?;
        if let (false, Some(v)) = (self.write, v) {
            m.insert(key.to_string(), v);
        }
        Ok(())
    }

    fn field_value(&mut self, old: Option<&Value>, mode: u32, f: F) -> Result<Option<Value>> {
        ensure!(!self.write || form(old)? == mode, "does not agree with \"flags\"");
        let v = old;
        Ok(Some(match mode {
            0 => return Ok(None),
            1 => match f {
                F::On => {
                    ensure!(!self.write || v == Some(&Value::Bool(true)), "can only be true or a parameter");
                    true.into()
                }
                F::One(k) => self.value(k, v, 4)?,
                F::Many(k) => self.array(v, k)?,
                F::Clip => self.object(v, |s, o| {
                    let source = s.word(o, "source", K::Int)?;
                    s.word(o, "dictionary", K::Hash)?;
                    if source != 3 {
                        s.word(o, "clip", K::Hash)?;
                    }
                    Ok(())
                })?,
                F::Filter => self.object(v, |s, o| {
                    s.word(o, "dictionary", K::Hash)?;
                    s.word(o, "filter", K::Hash).map(drop)
                })?,
            },
            2 => self.object(v, |s, o| {
                let old = o.remove("parameter");
                let v = s.value(K::Hash, old.as_ref(), 4)?;
                if !s.write {
                    o.insert("parameter".into(), v);
                }
                Ok(())
            })?,
            _ => bail!("has both of its flag bits set"),
        }))
    }

    /// A node's flags: two bits for each field, the bits of `count`, and what is left under `"flags"`.
    fn flags(&mut self, m: &mut Obj, fields: &[Field], wide: bool, count: (u32, u32, u32)) -> Result<u64> {
        let (shift, bits, n) = count;
        let mut known = ((1u64 << bits) - 1) << shift;
        let mut fl = 0;
        for f in fields {
            known |= 3 << f.0;
            if self.write {
                fl |= (form(m.get(f.1)).with_context(|| format!("\"{}\"", f.1))? as u64) << f.0;
            }
        }
        if self.write {
            ensure!((n as u64) < 1 << bits, "{n} entries are more than the node can count");
            fl |= (n as u64) << shift;
            if let Some(v) = m.remove("flags") {
                let s = v.as_str().and_then(|s| s.strip_prefix("0x")).and_then(|s| u64::from_str_radix(s, 16).ok()).context("\"flags\" is not a hex number")?;
                ensure!(s & known == 0, "\"flags\" sets bits that belong to the fields");
                fl |= s;
            }
        }
        let mut v = self.raw(fl as u32, 4)? as u64;
        if wide {
            v |= (self.raw((fl >> 32) as u32, 4)? as u64) << 32;
        } else {
            ensure!(fl >> 32 == 0, "\"flags\" has more than 32 bits");
        }
        if !self.write && v & !known != 0 {
            m.insert("flags".into(), format!("0x{:X}", v & !known).into());
        }
        Ok(v)
    }

    fn fields(&mut self, m: &mut Obj, fields: &[Field], fl: u64) -> Result<()> {
        for f in fields {
            self.field(m, f.1, (fl >> f.0) as u32 & 3, f.2)?;
        }
        Ok(())
    }

    fn condition(&mut self, m: &mut Obj) -> Result<()> {
        let t = if self.write { kind_of(m, 10)? } else { 0 };
        let t = self.raw(t as u32, 2)? as u16;
        ensure!(t <= 16, "there is no condition of type {t}");
        if !self.write {
            m.insert("type".into(), label(t.to_string(), CONDITIONS.iter().find(|x| x.0 == t)));
        }
        self.num(m, "x", K::Int, 2)?;
        match t {
            0 | 1 => {
                self.word(m, "name", K::Hash)?;
                self.word(m, "from", K::Float)?;
                self.word(m, "to", K::Float)?;
                self.num(m, "+10", K::Int, 2)?;
                self.num(m, "+12", K::Int, 2)?;
            }
            2..=4 => drop(self.word(m, "name", K::Hash)?),
            9 | 10 => drop(self.word(m, "value", K::Float)?),
            11 => drop(self.word(m, "value", K::Word)?),
            _ => {
                self.word(m, "name", K::Hash)?;
                self.word(m, "value", match t { 5..=8 => K::Float, 14 => K::Hash, _ => K::Word })?;
            }
        }
        Ok(())
    }

    fn transition(&mut self, m: &mut Obj) -> Result<()> {
        let at = self.pos();
        let n = self.len(m, "conditions")?;
        let fl = self.flags(m, &[], false, (6, 4, n))?;
        let one = self.word(m, "+04", K::Int)?;
        ensure!(one == 0 || one == 4, "\"+04\" is {one} and not 0 or 4");
        self.word(m, "+08", K::Hash)?;
        self.word(m, "name", K::Hash)?;
        self.raw(0, 4)?;
        self.words(m, 0x14, &[K::Hash, K::Word])?;
        self.word(m, "seconds", K::Float)?;
        self.word(m, "seconds parameter", K::Hash)?;
        self.word(m, "filter dictionary", K::Hash)?;
        self.word(m, "filter", K::Hash)?;
        self.words(m, 0x2C, &[K::Word; 7])?;
        self.node_link(m, "to")?;
        self.objects(m, "conditions", (fl >> 6) as u32 & 15, Self::condition)?;
        let size = self.pos() - at;
        self.fix(at + 0x10, size, 4, "the size of a transition")
    }

    fn edge(&mut self, m: &mut Obj) -> Result<()> {
        let at = self.pos();
        self.raw(0, 2)?;
        let n = self.len(m, "conditions")?;
        let n = self.raw(n, 1)?;
        self.num(m, "x", K::Int, 1)?;
        self.node_link(m, "to")?;
        self.objects(m, "conditions", n, Self::condition)?;
        let size = self.pos() - at;
        self.fix(at, size, 2, "the size of an edge")
    }

    /// How a state's parameters and events go to one of its nodes.
    fn wiring(&mut self, m: &mut Obj) -> Result<()> {
        let at = self.pos();
        self.raw(0, 4)?;
        self.num(m, "id", K::Int, 2)?;
        const LISTS: [&str; 5] = ["signals", "inputs", "outputs", "events", "operations"];
        let mut n = [0; 5];
        for (n, key) in n.iter_mut().zip(LISTS) {
            *n = self.len(m, key)?;
            *n = self.raw(*n, 1)?;
        }
        self.num(m, "+0B", K::Int, 1)?;
        for i in 0..3 {
            self.objects(m, LISTS[i], n[i], |s, o| {
                s.word(o, "name", K::Hash)?;
                s.word(o, "slot", K::Int)?;
                s.words(o, 8, &[K::Hash; 2])
            })?;
        }
        self.objects(m, LISTS[3], n[3], |s, o| {
            s.word(o, "name", K::Hash)?;
            s.words(o, 4, &[K::Int])
        })?;
        self.objects(m, LISTS[4], n[4], Self::operation)?;
        let size = self.pos() - at;
        self.fix(at, size, 4, "the size of a wiring record")
    }

    fn operation(&mut self, m: &mut Obj) -> Result<()> {
        let at = self.pos();
        self.num(m, "+00", K::Int, 2)?;
        self.num(m, "+02", K::Int, 2)?;
        self.raw(0, 2)?;
        self.num(m, "+06", K::Int, 2)?;
        let step = |s: &mut Self, o: &mut Obj, kind: u32| -> Result<()> {
            ensure!((1..64).contains(&kind), "there is no step of kind {kind}");
            if kind != 5 {
                return s.word(o, if kind == 2 { "name" } else { "value" }, if kind == 2 { K::Hash } else { K::Word }).map(drop);
            }
            ensure!(s.raw(4, 4)? == 4, "the points of a step are not behind it");
            s.words(o, 8, &[K::Float; 2])?;
            let n = s.len(o, "points")?;
            let n = s.raw(n, 4)?;
            ensure!(s.raw(4, 4)? == 4, "the points of a step are not behind it");
            s.each(o, "points", n, |s, v| s.array(v, FOUR))
        };
        if self.write {
            let n = self.len(m, "steps")?;
            self.objects(m, "steps", n, |s, o| {
                let kind = parse(K::Int, &o.remove("kind").context("no \"kind\"")?)?;
                s.raw(kind, 4)?;
                step(s, o, kind)
            })?;
            self.raw(0, 4)?;
        } else {
            let mut steps = Vec::new();
            loop {
                let kind = self.raw(0, 4)?;
                if kind == 0 {
                    break;
                }
                let mut o = Obj::new();
                step(self, &mut o, kind)?;
                o.insert("kind".into(), kind.into());
                steps.push(Value::Object(o));
            }
            if !steps.is_empty() {
                m.insert("steps".into(), Value::Array(steps));
            }
        }
        self.word(m, "end", K::Word)?;
        let size = self.pos() - at;
        self.fix(at + 4, size, 2, "the size of an operation")
    }

    /// The transitions behind an offset at `off`.
    fn transitions(&mut self, m: &mut Obj, off: usize, n: u32) -> Result<()> {
        let to = self.pos() - off;
        self.fix(off, to, 4, "the offset of the transitions")?;
        self.objects(m, "transitions", n, Self::transition)
    }

    /// Types 01 and 03, a machine with its states, and 16, one state.
    fn machine(&mut self, m: &mut Obj, t: u16, at: usize) -> Result<()> {
        let first = self.node_link(m, "first")?;
        self.word(m, "+0C", K::Int)?;
        self.num(m, "+10", K::Int, 1)?;
        self.num(m, "+11", K::Int, 1)?;
        let states = if t == 0x16 { self.num(m, "nodes", K::Int, 1)? } else { let n = self.len(m, "states")?; self.raw(n, 1)? };
        let n = self.len(m, "transitions")?;
        let n = self.raw(n, 1)?;
        self.words(m, 0x14, &[K::Word; 4])?;
        let has = m.contains_key("transitions");
        let off = self.raw(0, 4)?;
        if t == 0x16 {
            self.raw(0, 4)?;
            let k = self.len(m, "wiring")?;
            let k = self.raw(k, 4)?;
            self.transitions(m, at + 0x24, n)?;
            let to = self.pos() - (at + 0x28);
            self.fix(at + 0x28, to, 4, "the offset of the wiring")?;
            return self.objects(m, "wiring", k, Self::wiring);
        }
        let mut kinds = [K::Word; 10];
        kinds[7] = K::Float;
        self.words(m, 0x28, &kinds)?;
        let k = self.len(m, "edges")?;
        let k = self.raw(k, 4)?;
        self.raw(0, 4)?;
        if t == 3 {
            let n = self.len(m, "inputs")?;
            let n = self.raw(n, 4)?;
            self.node_links(m, "inputs", n)?;
        }
        let mut own = false;
        let only_starts = self.first;
        self.objects(m, "states", states, |s, o| {
            s.word(o, "name", K::Hash)?;
            own |= s.node_link(o, "node")? == first;
            Ok(())
        })?;
        ensure!(own || only_starts, "\"first\" is not one of the machine's states");
        if t == 3 {
            ensure!(n == 0 && off == 0 && !has, "a motion machine has no transitions of its own");
        } else if (self.write && has) || off != 0 {
            // without transitions the offset is there in some files and 0 in others: an empty list says that it is there
            self.transitions(m, at + 0x24, n)?;
            if !self.write && n == 0 {
                m.insert("transitions".into(), Value::Array(Vec::new()));
            }
        } else {
            ensure!(n == 0, "the transitions have no offset");
        }
        let to = self.pos() - (at + 0x54);
        self.fix(at + 0x54, to, 4, "the offset of the edges")?;
        self.objects(m, "edges", k, Self::edge)
    }

    /// Two bits for each parameter of a class, 64 at most.
    fn mask(&mut self, m: &Obj, count: usize) -> Result<Vec<u32>> {
        let mut w = [0u32; 4];
        if let (true, Some(p)) = (self.write, m.get("parameters")) {
            for (key, v) in p.as_object().context("\"parameters\" is not an object")? {
                let i: usize = key.parse().ok().filter(|&i| i < count).with_context(|| format!("the class has no parameter {key}: it has {count}, from 00 on"))?;
                ensure!(*key == format!("{i:02}"), "write parameter {key} as {i:02}");
                w[i / 16] |= form(Some(v)).with_context(|| format!("parameter {key}"))? << (i % 16 * 2);
            }
        }
        let mut forms = Vec::new();
        for x in &mut w {
            *x = self.raw(*x, 4)?;
            forms.extend((0..16).map(|i| *x >> (2 * i) & 3));
        }
        ensure!(forms[count..].iter().all(|&f| f == 0), "more parameters than the class has");
        Ok(forms)
    }

    fn params(&mut self, m: &mut Obj, types: &[u8], forms: &[u32]) -> Result<()> {
        let old = m.remove("parameters");
        let v = self.object(old.as_ref().or(Some(&Value::Object(Obj::new()))), |s, o| {
            for (i, (&t, &f)) in types.iter().zip(forms).enumerate() {
                let key = format!("{i:02}");
                match param(t)? {
                    Some(p) => s.field(o, &key, f, p)?,
                    // the game has nothing to read here, so there is no place for a value
                    None if s.write => ensure!(o.remove(&key).is_none_or(|v| v.get("form").is_some()), "parameter {key} can only be {{ \"form\": 1 to 3 }}"),
                    None if f != 0 => drop(o.insert(key, serde_json::json!({ "form": f }))),
                    None => {}
                }
            }
            Ok(())
        })?;
        if !self.write && v.as_object().is_some_and(|o| !o.is_empty()) {
            m.insert("parameters".into(), v);
        }
        Ok(())
    }

    /// The inputs of a blend of many: a node each, then a byte each with the forms of its weight and filter, then those.
    fn blend_inputs(&mut self, m: &mut Obj, n: u32) -> Result<()> {
        let mut list: Vec<Obj> = match m.remove("inputs") {
            Some(Value::Array(a)) if self.write => a.into_iter().map(|v| match v { Value::Object(o) => Ok(o), _ => bail!("\"inputs\" has an entry that is not an object") }).collect::<Result<_>>()?,
            _ => vec![Obj::new(); n as usize],
        };
        ensure!(list.len() == n as usize, "\"inputs\" has {} entries and not {n}", list.len());
        for o in &mut list {
            self.node_link(o, "node")?;
        }
        let mut forms = Vec::new();
        for o in &list {
            let f = if self.write { form(o.get("weight"))? | form(o.get("filter"))? << 4 } else { 0 };
            let f = self.raw(f, 1)?;
            ensure!(f & !0x33 == 0, "an input has forms 0x{f:02X}");
            forms.push(f);
        }
        while forms.len() < (((2 * n as usize) | 7) + 1) / 2 {
            ensure!(self.raw(0, 1)? == 0, "the bytes behind the inputs are not 0");
            forms.push(0);
        }
        for (i, o) in list.iter_mut().enumerate() {
            self.field(o, "weight", forms[i] & 3, F::One(K::Float)).and_then(|_| self.field(o, "filter", forms[i] >> 4, F::Filter)).with_context(|| format!("\"inputs\" {i}"))?;
            if self.write {
                done(o)?;
            }
        }
        if !self.write && n > 0 {
            m.insert("inputs".into(), Value::Array(list.into_iter().map(Value::Object).collect()));
        }
        Ok(())
    }

    fn clip_set(&mut self, m: &mut Obj) -> Result<()> {
        let kind = self.word(m, "kind", K::Int)?;
        let fields: &[Field] = &[(0, "clip", F::Clip), (2, "phase", F::One(K::Float)), (4, "rate", F::One(K::Float)), (6, "f6", F::One(K::Word)), (8, "f8", F::One(K::Word)), (10, "f10", F::One(K::Word)), (12, "f12", F::One(K::Word))];
        let fl = self.flags(m, if kind == 0 { fields } else { &[] }, false, (0, 0, 0))?;
        self.words(m, 0x10, &[K::Word; 3])?;
        if kind != 0 {
            return Ok(());
        }
        self.fields(m, fields, fl)?;
        const W3: F = F::Many(&[K::Word; 3]);
        const W4: F = F::Many(&[K::Word; 4]);
        for (key, f) in [("list1", F::One(K::Word)), ("list2", W3), ("list3", W4), ("list4", W4), ("list5", F::One(K::Hash))] {
            let n = self.len(m, key)?;
            let n = self.raw(n, 4)?;
            ensure!(n <= 16, "\"{key}\" has {n} entries, 16 is the most");
            if n == 0 {
                m.remove(key);
                continue;
            }
            let mut forms = 0;
            if let (true, Some(Value::Array(a))) = (self.write, m.get(key)) {
                for (i, v) in a.iter().enumerate() {
                    forms |= form(v.get("value"))? << (2 * i);
                }
            }
            let forms = self.raw(forms, 4)?;
            ensure!(n == 16 || forms >> (2 * n) == 0, "\"{key}\" has forms for more than {n} entries");
            let mut i = 0;
            self.objects(m, key, n, |s, o| {
                s.word(o, "name", K::Hash)?;
                s.field(o, "value", forms >> (2 * i) & 3, f)?;
                i += 1;
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Type 22, in 6 nodes of the game. Its flags also say how long two of its values are, so JSON has them whole.
    fn node_22(&mut self, m: &mut Obj) -> Result<()> {
        let fl = self.flags(m, &[], false, (0, 0, 0))? as u32;
        self.node_link(m, "input")?;
        let k = fl >> 9 & 7;
        if k == 4 {
            self.word(m, "k4", K::Word)?;
            if matches!(fl >> 12 & 3, 1 | 2) {
                self.word(m, "k4b", K::Word)?;
            }
        }
        if k != 0 && fl & 4 != 0 {
            self.hashes(m, "list")?;
        } else if k != 0 {
            self.field(m, "f0", fl & 3, TWO)?;
        }
        if matches!(k, 0 | 3 | 4) {
            for (key, bit, n) in [("v3", 3, 4), ("v5", 5, 3)] {
                self.each(m, key, if fl >> bit & 3 == 1 { n } else { 1 }, |s, v| s.value(K::Word, v, 4))?;
            }
        }
        self.field(m, "f7", fl >> 7 & 3, F::One(K::Word))?;
        self.field(m, "f14", fl >> 14 & 3, F::One(K::Bool))
    }

    /// A node with flags, `links` nodes that feed it and its optional fields.
    fn plain(&mut self, m: &mut Obj, links: u32, fields: &[Field]) -> Result<()> {
        let fl = self.flags(m, fields, false, (0, 0, 0))?;
        match links {
            0 => {}
            1 => drop(self.node_link(m, "input")?),
            n => self.node_links(m, "inputs", n)?,
        }
        self.fields(m, fields, fl)
    }

    /// The same with one word in place of the nodes.
    fn worded(&mut self, m: &mut Obj, key: &str, k: K, fields: &[Field]) -> Result<()> {
        let fl = self.flags(m, fields, false, (0, 0, 0))?;
        self.word(m, key, k)?;
        self.fields(m, fields, fl)
    }

    fn node(&mut self, m: &mut Obj) -> Result<()> {
        const W: F = F::One(K::Word);
        const H: F = F::One(K::Hash);
        const X: F = F::One(K::Float);
        const B: F = F::One(K::Bool);
        let at = self.pos();
        let t = if self.write { kind_of(m, 16)? } else { 0 };
        let t = self.raw(t as u32, 2)? as u16;
        if !self.write {
            m.insert("type".into(), label(format!("{t:02X}"), LABELS.iter().find(|x| x.0 == t)));
        }
        self.num(m, "id", K::Int, 2)?;
        self.word(m, "name", K::Hash)?;
        match t {
            0x01 | 0x03 | 0x16 => self.machine(m, t, at)?,
            0x02 => drop(self.word(m, "index", K::Int)?),
            0x10 => drop(self.word(m, "refers to", K::Hash)?),
            0x12 | 0x17 => {}
            0x1E => self.words(m, 8, &[K::Word; 5])?,
            0x1F => {
                self.words(m, 8, &[K::Hash])?;
                self.node_link(m, "input")?;
            }
            0x21 => self.words(m, 8, &[K::Word; 2])?,
            0x04 | 0x05 => {
                let fields: &[Field] = &[(19, "f19", H), (0, "weight", X), (2, "filter", F::Filter), (21, "f21", W), (23, "f23", W), (32, "f32", W)];
                let fl = self.flags(m, fields, true, (0, 0, 0))?;
                self.node_links(m, "inputs", 2)?;
                self.fields(m, fields, fl)?;
                if fl >> 26 & 1 != 0 && fl & 0x1800_0000 != 0 {
                    self.word(m, "f26", K::Word)?;
                }
            }
            0x0A | 0x11 | 0x15 => {
                let fields: &[Field] = &[(19, "f19", H), (2, "filter", F::Filter), (21, "f21", W), (23, "f23", W), (4, "f4", W)];
                let n = self.len(m, "inputs")?;
                let fl = self.flags(m, fields, false, (25, 7, n))?;
                // the inputs' nodes come after the node's own fields
                self.fields(m, fields, fl)?;
                self.blend_inputs(m, (fl >> 25) as u32 & 0x7F)?;
            }
            0x0B => self.plain(m, 0, &[(0, "clip", F::Clip), (2, "phase", X), (4, "rate", X), (6, "f6", W), (8, "f8", W), (10, "f10", B), (12, "f12", B), (14, "f14", B), (17, "f17", B)])?,
            0x0C => self.clip_set(m)?,
            0x09 => {
                let types = class_09(self.word(m, "class", K::Int)?)?;
                let forms = self.mask(m, types.len())?;
                let n = self.len(m, "inputs")?;
                let n = self.raw(n, 4)?;
                self.node_links(m, "inputs", n)?;
                self.params(m, &types, &forms)?;
            }
            0x1C => {
                let (n, types) = class_1c(self.word(m, "class", K::Int)?)?;
                self.node_links(m, "inputs", n as u32)?;
                let forms = self.mask(m, types.len())?;
                self.params(m, &types, &forms)?;
            }
            0x1A => {
                let n = self.len(m, "items")?;
                let n = self.raw(n, 4)?;
                self.node_link(m, "input")?;
                self.each(m, "items", n, |s, v| s.array(v, &[K::Hash, K::Hash, K::Int, K::Hash]))?;
            }
            0x20 => {
                let fields: &[Field] = &[(8, "f8", W)];
                let n = self.len(m, "items")?;
                let fl = self.flags(m, fields, false, (0, 8, n))?;
                self.words(m, 0xC, &[K::Hash])?;
                self.node_link(m, "input")?;
                self.fields(m, fields, fl)?;
                self.each(m, "items", fl as u32 & 0xFF, |s, v| s.array(v, &[K::Hash, K::Int]))?;
            }
            0x22 => self.node_22(m)?,
            0x23 | 0x2A | 0x2B => {
                self.words(m, 8, &[K::Word])?;
                self.node_link(m, "input")?;
                let fields: &[Field] = if t == 0x2B { &[(0, "f0", F::On)] } else { &[(0, "f0", W), (2, "f2", W), (4, "f4", W)] };
                let fl = self.flags(m, fields, false, (0, 0, 0))?;
                self.words(m, 0x14, &[K::Word; 3])?;
                self.fields(m, fields, fl)?;
            }
            0x28 => {
                self.words(m, 8, &[K::Hash; 2])?;
                let n = self.len(m, "inputs")?;
                let n = self.raw(n, 4)?;
                self.node_links(m, "inputs", n)?;
            }
            0x1B => {
                let fields: &[Field] = &[(0, "f0", TWO), (2, "f2", W)];
                let fl = self.flags(m, fields, false, (0, 0, 0))?;
                self.word(m, "network", K::Hash)?;
                let n = self.len(m, "inputs")?;
                let n = self.raw(n, 4)?;
                self.node_links(m, "inputs", n)?;
                self.fields(m, fields, fl)?;
            }
            0x06 => self.plain(m, 1, &[(0, "filter", F::Filter)])?,
            0x07 => self.worded(m, "+0C", K::Word, &[(0, "f0", TWO), (2, "f2", W)])?,
            0x08 => self.plain(m, 0, &[(0, "frame", H), (4, "f4", W)])?,
            0x0D => self.worded(m, "+0C", K::Word, &[(0, "f0", X), (2, "f2", H), (4, "f4", H), (6, "f6", TWO), (8, "f8", TWO)])?,
            0x0F => self.plain(m, 1, &[(0, "f0", H), (2, "f2", TWO), (4, "f4", W)])?,
            0x13 => self.plain(m, 2, &[(19, "f19", H), (0, "filter", F::Filter), (21, "f21", W), (23, "f23", W), (26, "f26", W)])?,
            0x14 => self.plain(m, 0, &[(0, "f0", B)])?,
            0x18 => self.worded(m, "+0C", K::Word, &[(0, "f0", TWO), (2, "f2", TWO)])?,
            0x19 => self.worded(m, "network", K::Hash, &[(0, "f0", TWO), (2, "f2", W)])?,
            0x24 => self.plain(m, 1, &[(0, "f0", F::On), (2, "f2", B)])?,
            0x25 => self.plain(m, 1, &[(0, "f0", F::On), (2, "f2", B), (4, "filter", F::Filter)])?,
            0x26 => self.plain(m, 1, &[(0, "f0", W), (2, "f2", W), (4, "f4", TWO), (6, "f6", W)])?,
            0x27 => self.plain(m, 1, &[(0, "f0", TWO)])?,
            0x29 => self.plain(m, 0, &[(0, "clip", F::Clip), (2, "f2", F::On)])?,
            _ => bail!("there is no node of type {t:02X}"),
        }
        Ok(())
    }

    fn file(&mut self, m: &mut Obj) -> Result<()> {
        ensure!(self.raw(u32::from_le_bytes(*b"MoVE"), 4)? == u32::from_le_bytes(*b"MoVE"), "not an animation network: it does not start with MoVE");
        let version = self.raw(19, 4)?;
        ensure!(version == 19, "version {version} of the format is not known, only 19");
        for _ in 0..3 {
            ensure!(self.raw(0, 4)? == 0, "the header has a word that is 0 in every known file");
        }
        self.word(m, "name", K::Hash)?;
        self.raw(0, 4)?;
        ensure!(self.raw(0, 4)? == 0, "the file has a part behind its nodes that is not known");
        let lists = self.pos();
        self.hashes(m, "requests")?;
        self.hashes(m, "flags")?;
        let lists = self.pos() - lists - 8;
        self.word(m, "unknown 1", K::Word)?;
        let n = self.len(m, "dictionaries")?;
        let n = self.raw(n, 4)?;
        self.objects(m, "dictionaries", n, |s, o| {
            s.word(o, "name", K::Hash)?;
            s.num(o, "kind", K::Int, 1).map(drop)
        })?;
        self.num(m, "unknown 2", K::Int, 1)?;
        self.num(m, "unknown 3", K::Int, 1)?;
        self.word(m, "unknown 4", K::Hash)?;
        self.word(m, "unknown 5", K::Hash)?;
        let start = self.pos();
        if self.write {
            self.write_nodes(m)?;
        } else {
            self.read_nodes(m, start)?;
        }
        let size = self.pos() - start + 12 + lists;
        self.fix(0x18, size, 4, "the size in the header")
    }

    fn read_nodes(&mut self, m: &mut Obj, start: usize) -> Result<()> {
        let mut nodes = Vec::new();
        for first in [true, false] {
            (self.first, self.at) = (first, start);
            nodes.clear();
            while self.at < self.b.len() {
                let (id, at) = (nodes.len() as u32, self.at);
                if first {
                    self.starts.insert(at, id);
                }
                let mut o = Obj::new();
                self.node(&mut o).with_context(|| format!("node {id} at 0x{at:X}"))?;
                o.insert("node".into(), id.into());
                nodes.push(Value::Object(o));
            }
        }
        ensure!(!nodes.is_empty(), "no nodes");
        m.insert("nodes".into(), Value::Array(nodes));
        Ok(())
    }

    fn write_nodes(&mut self, m: &mut Obj) -> Result<()> {
        let Some(Value::Array(nodes)) = m.remove("nodes") else { bail!("no list of \"nodes\"") };
        ensure!(!nodes.is_empty(), "no nodes");
        let mut at = HashMap::new();
        for (i, n) in nodes.into_iter().enumerate() {
            let Value::Object(mut o) = n else { bail!("entry {i} of \"nodes\" is not an object") };
            let id = parse(K::Int, &o.remove("node").with_context(|| format!("entry {i} of \"nodes\" has no \"node\" number"))?)?;
            ensure!(at.insert(id, self.pos()).is_none(), "two nodes have the number {id}");
            self.node(&mut o).and_then(|_| done(&o)).with_context(|| format!("node {id}"))?;
        }
        for (word, id) in std::mem::take(&mut self.links) {
            let to = at.get(&id).with_context(|| format!("there is no node {id}, but another one points at it"))?;
            let v = i32::try_from(*to as i64 - word as i64)?;
            self.b[word..word + 4].copy_from_slice(&v.to_le_bytes());
        }
        Ok(())
    }
}

fn io(write: bool, b: Vec<u8>, names: &dyn Fn(u32) -> Option<String>) -> Io<'_> {
    Io { write, b, at: 0, starts: HashMap::new(), first: false, links: Vec::new(), names }
}

pub fn is_network(data: &[u8]) -> bool {
    data.starts_with(b"MoVE")
}

fn read(data: &[u8], names: &dyn Fn(u32) -> Option<String>) -> Result<Value> {
    let mut m = Obj::new();
    io(false, data.to_vec(), names).file(&mut m)?;
    Ok(Value::Object(m))
}

pub fn to_json(data: &[u8], dict: &crate::psin::Dict) -> Result<String> {
    let mut out = String::new();
    print(&read(data, dict.0)?, 0, &mut out);
    out.push('\n');
    Ok(out)
}

/// What [`number`] needs of a node. Other nodes are named by their place in the list.
struct Node {
    number: u32,
    t: u16,
    /// The `id` and, for a state, the `nodes` it was given
    id: u32,
    nodes: u32,
    /// Its inputs, or a state's top node
    links: Vec<usize>,
    states: Vec<usize>,
}

/// The nodes as [`number`] wants them, or nothing when one of them is wrong. Writing them says what is wrong then.
fn outline(nodes: &[Value]) -> Option<Vec<Node>> {
    let int = |o: &Obj, key: &str| o.get(key).map_or(Some(0), |v| parse(K::Int, v).ok());
    let place = nodes.iter().enumerate().map(|(i, n)| Some((parse(K::Int, n.get("node")?).ok()?, i))).collect::<Option<HashMap<u32, usize>>>()?;
    let link = |v: &Value| place.get(&parse(K::Int, v.get("node").unwrap_or(v)).ok()?).copied();
    let list = |o: &Obj, key: &str| o.get(key).map_or(Some(Vec::new()), |v| v.as_array()?.iter().map(link).collect::<Option<Vec<usize>>>());
    if place.len() < nodes.len() {
        return None;
    }
    nodes.iter().map(|n| {
        let o = n.as_object()?;
        let t = kind(o.get("type")?, 16).ok()?;
        let mut links = list(o, "inputs")?;
        for key in ["input", "first"] {
            if let Some(v) = o.get(key).filter(|_| key == "input" || t == 0x16) {
                links.push(link(v)?);
            }
        }
        Some(Node { number: int(o, "node")?, t, id: int(o, "id")?, nodes: if t == 0x16 { int(o, "nodes")? } else { 0 }, links, states: list(o, "states")? })
    }).collect()
}

/// Which state each node is in.
struct Owners {
    of: Vec<Option<usize>>,
    /// The ids that the nodes of a state came with
    ids: HashSet<(usize, u32)>,
}

impl Owners {
    /// `from` and all that goes into it is in `state`. A machine in between is as well, but not what its own states have.
    fn take(&mut self, ns: &[Node], from: &[usize], state: usize) -> Result<()> {
        let mut todo = from.to_vec();
        while let Some(i) = todo.pop() {
            match self.of[i] {
                _ if ns[i].t == 0x16 => {}
                Some(s) => ensure!(s == state, "node {} is used in state node {} and in state node {}: give one of them a copy with a \"node\" number of its own", ns[i].number, ns[s].number, ns[state].number),
                None => {
                    self.of[i] = Some(state);
                    if ns[i].t != 2 {
                        self.ids.insert((state, ns[i].id));
                    }
                    todo.extend(&ns[i].links);
                }
            }
        }
        Ok(())
    }
}

/// A state says how many nodes it has, and each of those has an `id`: its place among them, which the state's wiring names it by. A state's
/// own `id` is its place in its machine. This works all of them out, for nodes that came, went or moved. All 4,716 states of the game's
/// files have the numbers that this gives them. Type 02 stands for an input of a motion machine: it is not counted and its `id` is 0.
fn number(m: &mut Obj) -> Result<()> {
    let Some(Value::Array(nodes)) = m.get_mut("nodes") else { return Ok(()) };
    let Some(ns) = outline(nodes) else { return Ok(()) };
    let mut machine: Vec<Option<usize>> = vec![None; ns.len()];
    let mut id = vec![None; ns.len()];
    for (i, n) in ns.iter().enumerate() {
        for (k, &s) in n.states.iter().enumerate() {
            ensure!(machine[s].replace(i).is_none(), "node {} is more than once in the \"states\" of a machine", ns[s].number);
            id[s] = Some(k as u32);
        }
    }
    let mut own = Owners { of: vec![None; ns.len()], ids: HashSet::new() };
    for (i, n) in ns.iter().enumerate().filter(|x| x.1.t == 0x16) {
        own.take(&ns, &n.links, i)?;
    }
    // a node that nothing uses is counted too: in the state whose nodes it stands behind, or in one further out when its id has no place there
    let mut last: Option<usize> = None;
    for (i, n) in ns.iter().enumerate() {
        if let (None, Some(last), false) = (own.of[i], last, matches!(n.t, 1 | 2 | 0x16)) {
            let (mut state, mut steps) = (Some(last), 0..ns.len());
            while let Some(s) = state.filter(|&s| n.id >= ns[s].nodes || own.ids.contains(&(s, n.id))) {
                state = steps.next().and_then(|_| own.of[machine[s]?]);
            }
            own.take(&ns, &[i], state.unwrap_or(last))?;
        }
        last = if n.t == 0x16 { Some(i) } else { own.of[i].or(last) };
    }
    let mut count = vec![0; ns.len()];
    let mut now: HashMap<(usize, u32), Vec<usize>> = HashMap::new();
    for (i, n) in ns.iter().enumerate() {
        if let Some(s) = own.of[i] {
            id[i] = Some(0);
            if n.t != 2 {
                id[i] = Some(count[s]);
                count[s] += 1;
                now.entry((s, n.id)).or_default().push(i);
            }
        }
    }
    for (i, v) in nodes.iter_mut().enumerate() {
        if let Some(id) = id[i] {
            v["id"] = id.into();
        }
        if ns[i].t != 0x16 {
            continue;
        }
        v["nodes"] = count[i].into();
        for w in v.get_mut("wiring").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
            let Ok(old) = w.get("id").map_or(Ok(0), |x| parse(K::Int, x)) else { continue };
            let to = match now.get(&(i, old)).map_or(&[][..], |x| x) {
                &[to] => to,
                [] => bail!("the \"wiring\" of node {} has a record for \"id\" {old}, and none of the state's nodes has that one: take the record out", ns[i].number),
                &[a, b, ..] => bail!("nodes {} and {} of state node {} both have the \"id\" {old}, which is in the state's \"wiring\": give the new one an \"id\" that is not used in the state", ns[a].number, ns[b].number, ns[i].number),
            };
            w.insert("id".into(), id[to].into());
        }
    }
    Ok(())
}

/// Whether an object in `text`, which is `v`, has a key twice. Reading keeps only the last one.
fn twice(text: &str, v: &Value) -> bool {
    fn keys(v: &Value) -> usize {
        match v {
            Value::Array(a) => a.iter().map(keys).sum(),
            Value::Object(o) => o.len() + o.values().map(keys).sum::<usize>(),
            _ => 0,
        }
    }
    let (mut colons, mut quoted, mut escaped) = (0, false, false);
    for b in text.bytes() {
        match b {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => quoted = !quoted,
            b':' if !quoted => colons += 1,
            _ => {}
        }
    }
    colons != keys(v)
}

/// The file for an edited JSON. Sizes, counts, offsets and the ids in a state are worked out again, so nodes can be added, moved and
/// taken out.
pub fn from_json(text: &str) -> Result<Vec<u8>> {
    let v = serde_json::from_str(text).context("not JSON")?;
    ensure!(!twice(text, &v), "an object in it has the same key twice");
    let Value::Object(mut m) = v else { bail!("not a JSON object") };
    number(&mut m)?;
    written(m)
}

fn written(mut m: Obj) -> Result<Vec<u8>> {
    let none = |_: u32| None;
    let mut w = io(true, Vec::new(), &none);
    w.file(&mut m)?;
    done(&m)?;
    let b = w.b;
    read(&b, &none).context("the file written from this JSON does not read back")?;
    Ok(b)
}

/// The keys that come first, in this order. The rest follows by name, then the words that are not known.
fn rank(k: &str) -> (usize, &str) {
    const FIRST: &[&str] = &["node", "type", "id", "name", "class", "kind", "first", "source", "dictionary", "slot", "to"];
    const LAST: &[&str] = &["states", "transitions", "edges", "wiring", "nodes"];
    if let Some(i) = FIRST.iter().position(|x| *x == k) {
        (i, k)
    } else if let Some(i) = LAST.iter().position(|x| *x == k) {
        (102 + i, k)
    } else {
        (100 + k.starts_with('+') as usize, k)
    }
}

fn sorted(o: &Obj) -> Vec<(&String, &Value)> {
    let mut v: Vec<_> = o.iter().collect();
    v.sort_by(|a, b| rank(a.0).cmp(&rank(b.0)));
    v
}

fn line(v: &Value, out: &mut String) {
    match v {
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                out.push_str(if i > 0 { ", " } else { "" });
                line(x, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, x)) in sorted(o).into_iter().enumerate() {
                out.push_str(if i > 0 { ", " } else { " " });
                out.push_str(&format!("{}: ", Value::String(k.clone())));
                line(x, out);
            }
            out.push_str(" }");
        }
        _ => out.push_str(&v.to_string()),
    }
}

/// What fits in a line goes on one.
pub(crate) fn print(v: &Value, depth: usize, out: &mut String) {
    let mut one = String::new();
    line(v, &mut one);
    if one.len() + 2 * depth <= 160 || !(v.is_array() || v.is_object()) {
        out.push_str(&one);
        return;
    }
    let pad = "  ".repeat(depth + 1);
    match v {
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                out.push_str(if i > 0 { ",\n" } else { "\n" });
                out.push_str(&pad);
                print(x, depth + 1, out);
            }
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, x)) in sorted(o).into_iter().enumerate() {
                out.push_str(if i > 0 { ",\n" } else { "\n" });
                out.push_str(&format!("{pad}{}: ", Value::String(k.clone())));
                print(x, depth + 1, out);
            }
        }
        _ => {}
    }
    out.push('\n');
    out.push_str(&pad[2..]);
    out.push(if v.is_array() { ']' } else { '}' });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const NONE: &dyn Fn(u32) -> Option<String> = &|_| None;

    /// A network that has every type of node a file of the game has, and the ones only the game's code reads.
    pub(crate) fn made_up() -> Value {
        let mut nodes = serde_json::json!([
            { "type": "01", "id": 1, "name": "main", "first": 1, "+14": 7, "states": [{ "name": "idle", "node": 1 }, { "name": "go", "node": 2 }],
              "transitions": [{ "flags": "0x55414002", "name": "t", "to": 2, "seconds": 0.25, "+38": true, "conditions": [
                { "type": "0", "name": "speed", "from": -0.5, "to": 0.1, "+10": 1 }, { "type": "2 request", "name": "start" }, { "type": "3 flag", "x": 1, "name": "wet" },
                { "type": "5 parameter", "name": "speed", "value": 1.5 }, { "type": "10", "value": 0.2 }, { "type": "12", "name": "left", "value": 1 }, { "type": "14 name", "name": "gait", "value": "run" }] }],
              "edges": [{ "to": 1, "x": 3, "conditions": [{ "type": "4 event", "name": "done" }] }, { "to": 2 }] },
            { "type": "16", "name": "idle", "first": 3, "nodes": 1, "wiring": [{ "signals": [{ "name": "s", "slot": 2 }],
                "inputs": [{ "name": "speed", "slot": 2, "+08": "sub", "+0C": 5 }], "outputs": [{ "name": "phase", "slot": 1 }], "events": [{ "name": "done", "+04": 1 }],
                "operations": [{ "+00": 2, "+06": 1, "steps": [{ "kind": 2, "name": "speed" }, { "kind": 5, "+0C": 1.0, "points": [[0, 0.5, 2.0, 0.0], [0, 1.0, 0, 1.0]] }, { "kind": 4 }], "end": 0 }] }] },
            { "type": "16", "id": 1, "name": "go", "first": 4, "transitions": [{ "name": "back", "to": 1 }] },
            { "type": "0B", "clip": { "source": 1, "dictionary": "walks", "clip": "walk" }, "phase": 0.0, "rate": { "parameter": "speed" }, "f10": true, "f12": false, "f6": "0xDEADBEEF" },
            { "type": "04", "flags": "0x9C000000", "inputs": [5, 6], "weight": { "parameter": "w" }, "filter": { "dictionary": "player", "filter": "upper" }, "f19": "0xADD23FFF", "f32": 1, "f26": 9 },
            { "type": "05", "inputs": [7, 8], "weight": 1.0 },
            { "type": "0A", "f4": 3, "inputs": [{ "node": 9 }, { "node": 10, "weight": 0.3 }, { "node": 11, "filter": { "dictionary": "a", "filter": "b" } }, { "node": 12, "weight": { "parameter": "w" }, "filter": { "parameter": "f" } }] },
            { "type": "03", "first": 13, "inputs": [14], "states": [{ "name": "x", "node": 13 }], "edges": [{ "to": 13 }] },
            { "type": "0C", "clip": { "source": 3, "dictionary": "d" }, "rate": 1.0, "list1": [{ "name": "a", "value": { "parameter": "a" } }, { "name": "b" }], "list3": [{ "name": "c", "value": [1, 2, true, "z"] }], "list5": [{ "name": "e", "value": "clip" }] },
            { "type": "09", "class": 3, "inputs": [15, 16], "parameters": { "00": 0.5, "01": true, "02": false, "04": { "parameter": "on" } } },
            { "type": "1C", "class": 14, "inputs": [17], "parameters": { "00": ["a", "b"], "01": { "parameter": "x" }, "04": { "form": 3 }, "06": [0.1, 0.2, 0.3] } },
            { "type": "20", "+0C": "n", "input": 19, "f8": { "parameter": "p" }, "items": [["a", 5], ["b", 7]] },
            { "type": "22", "flags": "0x9628", "input": 20, "f0": 0, "v3": [1, 2, 3, 4], "v5": [5, 6, 7], "f14": { "parameter": "q" } }
        ]);
        let list = nodes.as_array_mut().unwrap();
        // that one's first two flag bits say that its f0 is not there
        list[12].as_object_mut().unwrap().remove("f0");
        let mut add = |v: Value| list.push(v);
        for v in [
            serde_json::json!({ "type": "16", "first": 21 }),
            serde_json::json!({ "type": "02", "index": 2 }),
            serde_json::json!({ "type": "06", "input": 22, "filter": { "parameter": "f" } }),
            serde_json::json!({ "type": "07", "+0C": 1, "f0": ["a", "b"], "f2": 3 }),
            serde_json::json!({ "type": "08", "frame": "rest" }),
            serde_json::json!({ "type": "0D", "+0C": 0x24, "f0": -1.0, "f2": "x", "f6": ["a", "b"] }),
            serde_json::json!({ "type": "0F", "input": 23, "f0": { "parameter": "x" } }),
            serde_json::json!({ "type": "13", "inputs": [24, 25], "filter": { "dictionary": "a", "filter": "b" }, "f26": 1 }),
            serde_json::json!({ "type": "10", "refers to": "walk" }),
            serde_json::json!({ "type": "12" }),
            serde_json::json!({ "type": "14", "f0": true }),
            serde_json::json!({ "type": "17" }),
            serde_json::json!({ "type": "18", "f2": ["a", "b"] }),
            serde_json::json!({ "type": "19", "network": "tasks", "f0": ["a", "b"] }),
            serde_json::json!({ "type": "1A", "input": 26, "items": [["a", "b", 4, "c"]] }),
            serde_json::json!({ "type": "1B", "network": "tasks", "inputs": [27, 28] }),
            serde_json::json!({ "type": "1E", "+08": 0x14 }),
            serde_json::json!({ "type": "1F", "+08": "a", "input": 29 }),
            serde_json::json!({ "type": "21", "+08": "a", "+0C": 0x59C }),
            serde_json::json!({ "type": "23", "+08": 1, "input": 30, "f0": "a", "f4": "b" }),
            serde_json::json!({ "type": "24", "input": 31, "f0": { "parameter": "a" }, "f2": true }),
            serde_json::json!({ "type": "25", "input": 32, "f0": true, "filter": { "dictionary": "a", "filter": "b" } }),
            serde_json::json!({ "type": "26", "input": 33, "f4": ["a", "b"] }),
            serde_json::json!({ "type": "27", "input": 34, "f0": ["a", "b"] }),
            serde_json::json!({ "type": "28", "+0C": "a", "inputs": [35] }),
            serde_json::json!({ "type": "29", "clip": { "parameter": "a" }, "f2": true }),
            serde_json::json!({ "type": "2B", "input": 36, "f0": { "parameter": "a" } }),
        ] {
            add(v);
        }
        for (i, n) in list.iter_mut().enumerate() {
            n["node"] = i.into();
        }
        serde_json::json!({ "name": "net", "requests": ["start"], "flags": ["wet", "dry"], "dictionaries": [{ "name": "walks", "kind": 1 }], "unknown 2": 1, "unknown 5": "x", "nodes": nodes })
    }

    fn text(d: &[u8], names: &dyn Fn(u32) -> Option<String>) -> String {
        to_json(d, &crate::psin::Dict(names)).unwrap()
    }

    #[test]
    fn a_network_goes_to_json_and_back() {
        let d = from_json(&made_up().to_string()).unwrap();
        assert_eq!(u32::from_le_bytes(d[24..28].try_into().unwrap()) as usize, d.len() - 75 + 12 + 4 * 3, "the nodes start at 75");
        let t = text(&d, NONE);
        assert_eq!(from_json(&t).unwrap(), d);
        let v: Value = serde_json::from_str(&t).unwrap();
        let n = &v["nodes"];
        assert_eq!(n[0]["type"], "01 state machine");
        assert_eq!((&n[0]["transitions"][0]["to"], &n[0]["transitions"][0]["seconds"], &n[0]["transitions"][0]["flags"]), (&2.into(), &0.25.into(), &"0x55414002".into()));
        assert_eq!(n[0]["transitions"][0]["conditions"][0]["to"], 0.1);
        assert_eq!((&n[3]["phase"], &n[3]["f12"], &n[3]["f10"]), (&0.0.into(), &false.into(), &true.into()));
        assert_eq!(n[4]["flags"], "0x9C000000");
        assert_eq!(n[10]["parameters"]["04"], serde_json::json!({ "form": 3 }));
        // names where the list has them
        let named = text(&d, &|h| ["walk", "speed", "net"].into_iter().find(|n| joaat(n) == h).map(str::to_string));
        assert!(named.contains("\"clip\": \"walk\"") && named.contains("{ \"parameter\": \"speed\" }") && named.starts_with("{\n  \"name\": \"net\",\n"), "{named}");
        assert_eq!(from_json(&named).unwrap(), d);
    }

    #[test]
    fn nodes_can_be_added_and_moved() {
        let mut v = made_up();
        let list = v["nodes"].as_array_mut().unwrap();
        list.insert(5, serde_json::json!({ "type": "0B", "node": 900, "clip": { "source": 1, "dictionary": "walks", "clip": "new" } }));
        list[1]["first"] = 900.into();
        let back: Value = serde_json::from_str(&text(&from_json(&v.to_string()).unwrap(), NONE)).unwrap();
        assert_eq!((&back["nodes"][1]["first"], &back["nodes"][2]["first"]), (&5.into(), &4.into()));
        assert_eq!(back["nodes"][4]["inputs"], serde_json::json!([6, 7]));
    }

    /// A state's count and its nodes' ids follow the nodes that are there, and its wiring follows the ids.
    #[test]
    fn a_state_counts_its_nodes() {
        let clip = |node: u32| serde_json::json!({ "type": "0B", "node": node, "clip": { "source": 1, "dictionary": "walks", "clip": "new" } });
        let edit = |f: &dyn Fn(&mut Vec<Value>)| {
            let mut v = serde_json::from_str(&text(&from_json(&made_up().to_string()).unwrap(), NONE)).unwrap();
            let Value::Object(m) = &mut v else { unreachable!() };
            f(m["nodes"].as_array_mut().unwrap());
            from_json(&v.to_string()).map(|d| serde_json::from_str::<Value>(&text(&d, NONE)).unwrap()["nodes"].take())
        };
        let of = |n: &Value, i: usize| (n[i]["nodes"].as_u64().unwrap_or(0), n[i]["wiring"][0]["id"].as_u64().unwrap_or(0));
        let n = edit(&|_| {}).unwrap();
        assert_eq!((of(&n, 1), &n[2]["id"], n[3].get("id"), &n[5]["id"]), ((1, 0), &1.into(), None, &1.into()));
        // two more in the state, one on each side of the one that has the wiring
        let more = |id: u32| edit(&|list| {
            list[1]["first"] = 900.into();
            list.insert(3, serde_json::json!({ "type": "04", "node": 900, "id": id, "flags": "0x0", "inputs": [3, 901] }));
            list.push(clip(901));
            list.last_mut().unwrap()["id"] = 41.into();
        });
        let n = more(40).unwrap();
        assert_eq!((of(&n, 1), n[3].get("id"), &n[4]["id"], &n.as_array().unwrap().last().unwrap()["id"]), ((3, 1), None, &1.into(), &2.into()));
        let e = more(0).unwrap_err().to_string();
        assert!(e.contains("nodes 900 and 3 of state node 1 both have the \"id\" 0"), "{e}");
        // one that nothing uses is counted where it stands
        let n = edit(&|list| {
            list.insert(4, clip(900));
            list[4]["id"] = 9.into();
        }).unwrap();
        assert_eq!((of(&n, 1), &n[4]["id"]), ((2, 0), &1.into()));
    }

    #[test]
    fn a_key_that_is_there_twice_is_an_error() {
        let t = made_up().to_string();
        let v = serde_json::from_str(&t).unwrap();
        assert!(!twice(&t, &v));
        assert!(!twice(r#"{ "a:\"b:": ":\\" }"#, &serde_json::json!({ "a:\"b:": ":\\" })));
        let e = from_json(&t.replacen("\"phase\":0.0", "\"phase\":0.5,\"phase\":0.0", 1)).unwrap_err().to_string();
        assert!(e.contains("same key twice"), "{e}");
    }

    #[test]
    fn a_wrong_edit_says_what_is_wrong() {
        for (path, value, says) in [
            ("/nodes/3/clip/clp", Value::from("x"), "\"clp\" is not known"),
            ("/nodes/3/speed", 1.into(), "\"speed\" is not known"),
            ("/nodes/3/flags", "0x1".into(), "belong to the fields"),
            ("/nodes/1/first", 77.into(), "no node 77"),
            ("/nodes/0/first", 3.into(), "not one of the machine's states"),
            ("/nodes/3/type", "0E".into(), "no node of type 0E"),
            ("/nodes/3/node", 2.into(), "two nodes have the number 2"),
            ("/nodes/0/id", 70000.into(), "does not fit in 2 bytes"),
            ("/nodes/3/phase", "fast".into(), "does not fit here"),
            ("/nodes/3/f12", 1.into(), "1 does not fit here"),
            ("/nodes/2/first", 3.into(), "node 3 is used in state node 1 and in state node 2"),
            ("/nodes/7/states/0/node", 1.into(), "node 1 is more than once"),
            ("/nodes/1/wiring/0/id", 4.into(), "a record for \"id\" 4"),
            ("/nodes/9/parameters/40", 1.into(), "no parameter 40"),
            ("/nodes/0/transitions/0/conditions/0/type", "17".into(), "no condition of type 17"),
            ("/nodes/12/v3", serde_json::json!([1]), "has 1 entries and not 4"),
            ("/extra", 1.into(), "\"extra\" is not known"),
        ] {
            let mut v = made_up();
            let (o, k) = path.rsplit_once('/').unwrap();
            v.pointer_mut(o).unwrap()[k] = value;
            let e = format!("{:#}", from_json(&v.to_string()).unwrap_err());
            assert!(e.contains(says), "{path}: {e}");
        }
    }

    #[test]
    fn a_broken_network_is_an_error() {
        let d = from_json(&made_up().to_string()).unwrap();
        for n in 0..d.len() {
            assert!(read(&d[..n], NONE).is_err(), "cut at {n}");
        }
        // any byte changed: an error, or a file that still comes back the same
        for i in 0..d.len() {
            for x in [0x01, 0x80, 0xFF] {
                let mut b = d.clone();
                b[i] ^= x;
                if let Ok(v) = read(&b, NONE) {
                    let Value::Object(m) = v else { unreachable!() };
                    assert_eq!(written(m.clone()).unwrap_or_else(|e| panic!("0x{i:X}: {e:#}")), b, "0x{i:X}");
                    let _ = from_json(&Value::Object(m).to_string());
                }
            }
        }
    }

    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_network() {
        let nodes = std::sync::atomic::AtomicUsize::new(0);
        crate::tests::every(&[".mrf"], |_, d, _| {
            let t = text(d, NONE);
            ensure!(from_json(&t)? == d, "does not come back byte for byte");
            let v: Value = serde_json::from_str(&t)?;
            nodes.fetch_add(v["nodes"].as_array().map_or(0, Vec::len), std::sync::atomic::Ordering::Relaxed);
            Ok(())
        });
        println!("PASS nodes {}", nodes.into_inner());
    }
}
