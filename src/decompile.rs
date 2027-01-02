//! Script programs as C-like text (`<entry>.c` beside the listing, and `vicerpf script`).
//!
//! The VM is a stack machine of 8-byte cells. A function runs from its `enter` (or, with no arguments and no
//! locals, from where it is called) to the next function. Each instruction's stack effect is read from its
//! interpreter case (`FX`; the type-sized ones from the type record's size, +0x70). Calls take their callee's
//! argument cells (its `enter`) and result cells (its returns); a virtual call takes the result count every
//! method it can reach agrees on (the type's vtable at +0x58, its interface map at +0x60, the types derived from
//! it by their base at +0x20). What no instruction states (a builtin method's results, the default value of a
//! builtin type, an element of an array of structs) is solved from the package: a function is consistent only
//! when each instruction is reached at one depth and each return leaves its result cells, so one unknown in a
//! function is often fixed by it, and the next round sees more.
//!
//! A function then becomes blocks, each block's stack code becomes statements and expressions, and the blocks
//! become `if`/`else`, `while`, `switch`, `break` and `continue` from dominators and post-dominators; what does
//! not fit gets a label and a `goto`. A function with an instruction of no known effect comes out as its listing.

use crate::script::{Ins, Program, NAMES};
use anyhow::{bail, Result};
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::rc::Rc;

const BASE: u64 = 0x5000_0000;
const ENTER: [usize; 3] = [131, 132, 398];

// ---- instructions --------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct I {
    at: usize,
    op: usize,
    len: usize,
    o: [u8; 16],
}

impl I {
    fn b(&self, k: usize) -> usize {
        self.o[k] as usize
    }
    fn w(&self, k: usize) -> usize {
        u16::from_le_bytes([self.o[k], self.o[k + 1]]) as usize
    }
    fn d(&self, k: usize) -> u32 {
        u32::from_le_bytes(self.o[k..k + 4].try_into().unwrap())
    }
    fn kind(&self) -> char {
        match self.op {
            156 | 157 => 'J',
            158 => 'W',
            159..=196 => 'B',
            144..=146 => 'R',
            505 => 'T',
            _ => 'S',
        }
    }
    fn target(&self) -> Option<usize> {
        let imm = match self.op {
            157 | 160 | 163 => self.o[0] as i8 as i64,
            156 | 159..=196 => self.d(0) as i32 as i64,
            _ => return None,
        };
        usize::try_from(self.at as i64 + 2 + imm).ok()
    }
    fn name(&self) -> String {
        if NAMES[self.op].is_empty() { format!("op{}", self.op) } else { NAMES[self.op].to_string() }
    }
}

fn walk(p: &Program, from: usize, to: usize) -> Vec<Option<I>> {
    let mut out = Vec::new();
    let mut at = from;
    while at < to {
        match p.decode(at) {
            Ok((op, len, o)) => {
                out.push(Some(I { at, op, len, o }));
                at += len;
            }
            Err(_) => {
                out.push(None);
                at += 2;
            }
        }
    }
    out
}

fn u32_at(d: &[u8], o: usize) -> u32 {
    d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
}
fn u64_at(d: &[u8], o: usize) -> u64 {
    d.get(o..o + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap()))
}
fn ptr(p: u64) -> Option<usize> {
    (p >= BASE).then(|| (p - BASE) as usize)
}
fn cells(n: usize) -> i32 {
    n.div_ceil(8) as i32
}

// ---- stack effects read from the interpreter's cases ---------------------------------------------------------

/// Each opcode's net change in cells: a number, or a sum of terms in its operand bytes (b<k> a byte, w<k> a
/// u16 at byte k, cells(..) that many bytes in cells). Empty: not known, or by type, call or solve.
const FX: [&str; 530] = include!("decompile_fx.in");

#[derive(Clone, Copy)]
enum Term {
    One,
    B(usize),
    W(usize),
    CellsB(usize),
    CellsW(usize),
}

fn formulas() -> &'static Vec<Option<Vec<(i32, Term)>>> {
    static F: std::sync::OnceLock<Vec<Option<Vec<(i32, Term)>>>> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        FX.iter()
            .map(|f| {
                if f.is_empty() {
                    return None;
                }
                let s = f.replace(' ', "");
                let mut terms = Vec::new();
                let mut rest = s.as_str();
                while !rest.is_empty() {
                    let (sign, r) = match rest.as_bytes()[0] {
                        b'-' => (-1, &rest[1..]),
                        b'+' => (1, &rest[1..]),
                        _ => (1, rest),
                    };
                    let end = r[1..].find(['+', '-']).map_or(r.len(), |k| k + 1);
                    let (t, next) = r.split_at(end);
                    rest = next;
                    let (num, var) = t.split_once('*').map_or((t, None), |(n, v)| (n, Some(v)));
                    let c = sign * num.parse::<i32>().ok()?;
                    let term = match var {
                        None => Term::One,
                        Some(v) => {
                            let inner = v.strip_prefix("cells(").and_then(|x| x.strip_suffix(')'));
                            let (cl, v) = inner.map_or((false, v), |x| (true, x));
                            let k: usize = v[1..].parse().ok()?;
                            match (cl, &v[..1]) {
                                (false, "b") => Term::B(k),
                                (false, "w") => Term::W(k),
                                (true, "b") => Term::CellsB(k),
                                (true, "w") => Term::CellsW(k),
                                _ => return None,
                            }
                        }
                    };
                    terms.push((c, term));
                }
                Some(terms)
            })
            .collect()
    })
}

fn formula(i: &I) -> Option<i32> {
    let f = formulas()[i.op].as_ref()?;
    Some(f.iter().map(|(c, t)| c * match *t {
        Term::One => 1,
        Term::B(k) => i.b(k) as i32,
        Term::W(k) => i.w(k) as i32,
        Term::CellsB(k) => cells(i.b(k)),
        Term::CellsW(k) => cells(i.w(k)),
    }).sum())
}

/// Type-sized opcodes: the change for a type of `c` cells.
fn typed(op: usize, c: i32) -> Option<i32> {
    Some(match op {
        375 => -(1 + c), // a struct stored through an address
        374 => c - 1,    // a struct loaded through an address
        379 => 0,
        150 => 1 - c, // box
        371 => c - 1, // unbox.any
        _ => return None,
    })
}

/// A stack effect no instruction states: one integer per shape, solved over the package.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
enum Key {
    /// a virtual call of a slot of a type (program hash, type index, slot): its result cells
    Virt(u32, u32, u16),
    /// a virtual call through a token no type resolves (calling program, token, slot)
    VirtTok(u32, u32, u16),
    /// a virtual call of a builtin type's slot
    VirtBuiltin(u32, u16),
    /// a builtin method (method, type) or an opcode by its operand bytes: its whole effect
    Builtin(u8, u8),
    Op(u16, u64),
    /// an element of an array of structs, per site (program hash, code offset)
    Elem(u32, u32),
}

// ---- the package ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Code(u32, u32),
    Abstract,
    Builtin,
}

/// Names for 32-bit constants: the joaat hash of a known string, and text labels with their text.
#[derive(Default)]
pub struct Consts {
    pub joaat: HashMap<u32, String>,
    pub labels: HashMap<u32, String>,
}

/// A 32-bit constant as it reads best: `joaat("name")` when it is the hash of a known name, the number with its
/// text when it is a text label, a float when its bits are a short one (-1082130432 is -1.0f), else the number.
pub fn konst(v: i32, c: Option<&Consts>) -> String {
    let u = v as u32;
    if v.unsigned_abs() >= 0x10000 {
        if let Some(n) = c.and_then(|c| c.joaat.get(&u)) {
            return format!("joaat(\"{n}\")");
        }
        if let Some(t) = c.and_then(|c| c.labels.get(&u)) {
            let t: String = t.chars().take(60).collect::<String>().replace("*/", "* /").replace('\n', " ");
            return format!("{v} /* \"{t}\" */");
        }
        let f = f32::from_bits(u);
        if f.is_finite() && (1e-3..1e7).contains(&f.abs()) {
            let t = format!("{f:?}");
            if t.trim_start_matches('-').len() <= 8 {
                return format!("{t}f");
            }
        }
    }
    v.to_string()
}

/// Names of your own for functions, statics and globals: a file VICERPF_SCRIPT_NAMES names, `program<TAB>token<TAB>name`
/// a line (`native<TAB>f_1bb42<TAB>speech_request_defaults`), the token as the text writes it. Read once.
pub fn own_names() -> &'static HashMap<(String, String), String> {
    static N: std::sync::OnceLock<HashMap<(String, String), String>> = std::sync::OnceLock::new();
    N.get_or_init(|| {
        let Some(p) = std::env::var_os("VICERPF_SCRIPT_NAMES") else { return HashMap::new() };
        let text = std::fs::read_to_string(&p).unwrap_or_else(|e| {
            eprintln!("warning: VICERPF_SCRIPT_NAMES ({}): {e}; no names of your own", std::path::Path::new(&p).display());
            String::new()
        });
        text.lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .filter_map(|l| {
                let mut f = l.split('\t');
                let (prog, tok, name) = (f.next()?.trim(), f.next()?.trim(), f.next()?.trim());
                Some(((prog.to_string(), tok.to_string()), name.to_string()))
            })
            .collect()
    })
}

/// `text` of program `own` with the tokens `names` has (a function, static or global: `f_1bb42`, `native.f_1bb42`)
/// in their names.
pub fn rename(text: &str, own: &str, names: &HashMap<(String, String), String>) -> String {
    if names.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        let (prog, tok) = match word.rsplit_once('.') {
            Some((p, t)) => (p, t),
            None => (own, word.as_str()),
        };
        match names.get(&(prog.to_string(), tok.to_string())) {
            Some(n) if word.contains('.') => out.push_str(&format!("{prog}.{n}")),
            Some(n) => out.push_str(n),
            None => out.push_str(word),
        }
        word.clear();
    };
    let mut in_str = false;
    for c in text.chars() {
        if in_str {
            out.push(c);
            in_str = c != '"';
            continue;
        }
        if c.is_ascii_alphanumeric() || c == '_' || (c == '.' && !word.is_empty()) {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            in_str = c == '"';
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// An entry's name without `.zscript`, its folders apart by `/`.
fn entry_path(name: &str) -> String {
    let n = name.replace('\\', "/");
    let end = n.len().saturating_sub(".zscript".len());
    if n.get(end..).is_some_and(|x| x.eq_ignore_ascii_case(".zscript")) { n[..end].to_string() } else { n }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The name each program has in the text: its file name up to the first dot. Where several share that (`shared` and
/// `shared.story000`), each has its whole file name, and where that is shared too, its hash after it.
fn shown(paths: &[String], hashes: &[u32]) -> Vec<String> {
    fn stem(p: &str) -> &str {
        file_name(p).split('.').next().unwrap_or(p)
    }
    let alone = |of: fn(&str) -> &str, p: &str| paths.iter().filter(|x| of(x).eq_ignore_ascii_case(of(p))).count() == 1;
    paths.iter().zip(hashes).map(|(p, h)| match p {
        p if alone(stem, p) => stem(p).to_string(),
        p if alone(file_name, p) => file_name(p).to_string(),
        p => format!("{}_{h:08x}", file_name(p)),
    }).collect()
}

/// Every program of a script archive, with what one needs from the others: function signatures, types, vtables.
pub struct Package<'a> {
    progs: Vec<Program<'a>>,
    /// per program: its entry's name, folders and all, without `.zscript`
    paths: Vec<String>,
    /// per program: the name the text shows ([`shown`]), one of its own
    names: Vec<String>,
    by_hash: HashMap<u32, usize>,
    /// per program: each function's first and last-plus-one code offsets
    funcs: Vec<Vec<(usize, usize)>>,
    /// (program hash, code offset) -> (argument cells, result cells)
    sig: HashMap<(u32, u32), (u8, u8)>,
    sub: HashMap<(u32, u32), Vec<(u32, u32)>>,
    imp: HashMap<(u32, u32), Vec<(u32, u32, u32)>>,
    solved: HashMap<Key, i32>,
    natives: &'a HashMap<u32, String>,
    consts: Option<&'a Consts>,
}

impl<'a> Package<'a> {
    /// The programs (name, bytes); natives by handler address. Solves the package's unknown stack effects.
    pub fn new(entries: &'a [(String, Vec<u8>)], natives: &'a HashMap<u32, String>) -> Result<Self> {
        let mut progs = Vec::new();
        let mut paths = Vec::new();
        for (n, d) in entries {
            if let Ok(p) = Program::new(d) {
                progs.push(p);
                paths.push(entry_path(n));
            }
        }
        let names = shown(&paths, &progs.iter().map(|p| p.hash).collect::<Vec<_>>());
        let by_hash = progs.iter().enumerate().map(|(i, p)| (p.hash, i)).collect();
        let mut pk = Package { progs, paths, names, by_hash, funcs: Vec::new(), sig: HashMap::new(), sub: HashMap::new(), imp: HashMap::new(), solved: HashMap::new(), natives, consts: None };
        pk.index();
        pk.solve();
        Ok(pk)
    }

    /// Names constants with `c` (see [`konst`]).
    pub fn with_consts(mut self, c: &'a Consts) -> Self {
        self.consts = Some(c);
        self
    }

    fn module_hash(&self, p: usize, m: usize) -> Option<u32> {
        let p = &self.progs[p];
        if m == 0 { Some(p.hash) } else { p.imports.get(m).copied() }
    }

    fn index(&mut self) {
        // functions start at an `enter`, and also where they are called, taken by ldftn or put in a vtable
        let mut extra: HashMap<u32, HashSet<usize>> = HashMap::new();
        for (pi, p) in self.progs.iter().enumerate() {
            for i in walk(p, 0, p.size).into_iter().flatten() {
                if matches!(i.op, 133 | 134 | 126) {
                    let t = if i.op == 134 { i.w(1) } else { i.d(1) as usize };
                    if let Some(h) = self.module_hash(pi, i.b(0)) {
                        extra.entry(h).or_default().insert(t);
                    }
                }
            }
            for k in 0..p.ntypes {
                let r = p.types + 0x88 * k;
                let (vt, cnt) = (u64_at(p.d, r + 0x58), u32_at(p.d, r + 0x7E) & 0xFFFF);
                let Some(vt) = ptr(vt) else { continue };
                for s in 0..cnt as usize {
                    if u32_at(p.d, vt + 8 * s + 4) == 0 {
                        extra.entry(p.hash).or_default().insert(u32_at(p.d, vt + 8 * s) as usize);
                    }
                }
            }
        }
        for (pi, p) in self.progs.iter().enumerate() {
            let none = HashSet::new();
            let ex = extra.get(&p.hash).unwrap_or(&none);
            let ins = walk(p, 0, p.size);
            let mut starts: BTreeSet<usize> = ins.iter().flatten().filter(|i| ENTER.contains(&i.op) || ex.contains(&i.at)).map(|i| i.at).collect();
            // code after a return that no branch of its function reaches is another function too (one the runtime
            // runs, such as a type's initializer: no `enter`, not called)
            let mut reach = 0;
            let mut added = Vec::new();
            for i in ins.iter().flatten() {
                if starts.contains(&i.at) {
                    reach = 0;
                }
                if let Some(t) = i.target() {
                    reach = reach.max(t);
                }
                if i.kind() == 'W' {
                    let ins = Ins { op: i.op, len: i.len, ops: i.o[..i.len - 2].to_vec() };
                    reach = reach.max(p.cases(i.at, &ins).ok().and_then(|c| c.into_iter().max()).unwrap_or(0));
                }
                let next = i.at + i.len;
                if matches!(i.kind(), 'R' | 'T') && next < p.size && reach < next && starts.insert(next) {
                    added.push(next);
                }
            }
            // ... unless that code branches back before it (dead code the compiler left after the return)
            for s in added {
                let end = starts.range(s + 1..).next().copied().unwrap_or(p.size);
                if walk(p, s, end).iter().flatten().any(|i| i.target().is_some_and(|t| t < s)) {
                    starts.remove(&s);
                }
            }
            let starts: Vec<usize> = starts.into_iter().collect();
            let mut f = Vec::new();
            for (k, &s) in starts.iter().enumerate() {
                f.push((s, starts.get(k + 1).copied().unwrap_or(p.size)));
            }
            for &(s, e) in &f {
                let body = walk(p, s, e);
                let Some(Some(first)) = body.first() else { continue };
                let argc = match first.op {
                    398 => first.b(0),
                    131 | 132 => first.b(0) >> 4,
                    _ => 0,
                };
                let rets: BTreeSet<usize> = body.iter().flatten().filter_map(|i| match i.op {
                    144 => Some(0),
                    145 => Some(1),
                    146 => Some(i.b(0)),
                    _ => None,
                }).collect();
                if rets.len() == 1 {
                    self.sig.insert((p.hash, s as u32), (argc as u8, *rets.first().unwrap() as u8));
                }
            }
            self.funcs.push(f);
            let _ = pi;
        }
        // types derived from each type, and the types implementing each interface (with their first slot for it)
        for (pi, p) in self.progs.iter().enumerate() {
            for k in 0..p.ntypes {
                let r = p.types + 0x88 * k;
                if let Some(b) = self.resolve(pi, u32_at(p.d, r + 0x20)) {
                    self.sub.entry(b).or_default().push((p.hash, k as u32));
                }
                let (im, n) = (u64_at(p.d, r + 0x60), u32_at(p.d, r + 0x80) & 0xFFFF);
                let Some(im) = ptr(im) else { continue };
                for j in 0..n as usize {
                    if let Some(t) = self.resolve(pi, u32_at(p.d, im + 8 * j)) {
                        self.imp.entry(t).or_default().push((p.hash, k as u32, u32_at(p.d, im + 8 * j + 4)));
                    }
                }
            }
        }
    }

    /// (program hash, type index) of type token `tok` as program `p` sees it.
    fn resolve(&self, p: usize, tok: u32) -> Option<(u32, u32)> {
        if tok & 0x8000_0000 != 0 {
            return None;
        }
        let pr = &self.progs[p];
        if (tok as usize) < pr.ntypes {
            return Some((pr.hash, tok));
        }
        for (k, &(first, end)) in pr.ranges.iter().enumerate().skip(1) {
            if first <= tok && tok < end {
                let h = pr.imports[k];
                return self.by_hash.contains_key(&h).then_some((h, tok - first));
            }
        }
        None
    }

    fn type_cells(&self, p: usize, tok: u32) -> Option<i32> {
        let (h, i) = self.resolve(p, tok)?;
        let q = &self.progs[self.by_hash[&h]];
        Some(cells((u32_at(q.d, q.types + 0x88 * i as usize + 0x70) & 0xFFFF) as usize))
    }

    fn slot(&self, h: u32, i: u32, slot: usize) -> Option<Slot> {
        let q = &self.progs[*self.by_hash.get(&h)?];
        let r = q.types + 0x88 * i as usize;
        let (vt, cnt) = (ptr(u64_at(q.d, r + 0x58))?, (u32_at(q.d, r + 0x7E) & 0xFFFF) as usize);
        if slot >= cnt {
            return None;
        }
        let (lo, hi) = (u32_at(q.d, vt + 8 * slot), u32_at(q.d, vt + 8 * slot + 4));
        match hi {
            0 => Some(Slot::Code(h, lo)),
            0xFFFF_FFFF => Some(Slot::Abstract),
            0xFF => Some(Slot::Builtin),
            n if (n as usize) < q.imports.len() => Some(Slot::Code(q.imports[n as usize], lo)),
            _ => None,
        }
    }

    /// Every method a virtual call (token, slot) of program `p` can reach; None when one of them is not known.
    fn targets(&self, p: usize, tok: u32, slot: usize) -> Option<BTreeSet<(u32, u32)>> {
        let t = self.resolve(p, tok)?;
        let mut todo: Vec<((u32, u32), usize)> = match self.imp.get(&t) {
            Some(v) if !v.is_empty() => v.iter().map(|&(h, i, s)| ((h, i), s as usize + slot)).collect(),
            _ => vec![(t, slot)],
        };
        let (mut out, mut seen) = (BTreeSet::new(), HashSet::new());
        while let Some((ty, sl)) = todo.pop() {
            if !seen.insert((ty, sl)) {
                continue;
            }
            match self.slot(ty.0, ty.1, sl) {
                Some(Slot::Code(h, o)) => {
                    out.insert((h, o));
                }
                Some(Slot::Builtin) => return None,
                _ => {}
            }
            if let Some(s) = self.sub.get(&ty) {
                todo.extend(s.iter().map(|&u| (u, sl)));
            }
        }
        (!out.is_empty()).then_some(out)
    }

    /// The result cells every method a virtual call can reach agrees on.
    fn virt_ret(&self, p: usize, tok: u32, slot: usize) -> Option<i32> {
        if let Some((h, i)) = self.resolve(p, tok) {
            if let Some(Slot::Code(h, o)) = self.slot(h, i, slot) {
                if let Some(s) = self.sig.get(&(h, o)) {
                    return Some(s.1 as i32);
                }
            }
        }
        let ts = self.targets(p, tok, slot)?;
        let mut r = None;
        for t in ts {
            let v = self.sig.get(&t)?.1 as i32;
            if r.is_some_and(|x| x != v) {
                return None;
            }
            r = Some(v);
        }
        r
    }

    fn key(&self, p: usize, i: &I) -> Option<(Key, i32)> {
        Some(match i.op {
            135..=137 => {
                let (tok, slot) = vtok(i);
                let k = if tok & 0x8000_0000 != 0 {
                    Key::VirtBuiltin(tok & 0x3FFF_FFFF, slot as u16)
                } else if let Some((h, t)) = self.resolve(p, tok) {
                    Key::Virt(h, t, slot as u16)
                } else {
                    Key::VirtTok(self.progs[p].hash, tok, slot as u16)
                };
                (k, -(i.b(0) as i32))
            }
            138 => (Key::Builtin(i.o[0], i.o[1]), 0),
            367 | 369 | 98 | 459 | 376 => {
                let n = (i.len - 2).min(8);
                let mut b = [0u8; 8];
                b[..n].copy_from_slice(&i.o[..n]);
                (Key::Op(i.op as u16, u64::from_le_bytes(b)), 0)
            }
            387 => (Key::Elem(self.progs[p].hash, i.at as u32), 0),
            _ => return None,
        })
    }

    /// The net stack change of an instruction of program `p`, when it is known.
    fn net(&self, p: usize, i: &I) -> Option<i32> {
        match i.op {
            133 | 134 => {
                let t = if i.op == 133 { i.d(1) } else { i.w(1) as u32 };
                let (a, r) = *self.sig.get(&(self.module_hash(p, i.b(0))?, t))?;
                return Some(r as i32 - a as i32);
            }
            374 | 375 | 379 | 150 | 371 => return typed(i.op, self.type_cells(p, i.d(0))?),
            _ => {}
        }
        if let Some(v) = formula(i) {
            return Some(v);
        }
        if (135..=137).contains(&i.op) {
            let (tok, slot) = vtok(i);
            if let Some(r) = self.virt_ret(p, tok, slot) {
                return Some(r - i.b(0) as i32);
            }
        }
        let (k, base) = self.key(p, i)?;
        self.solved.get(&k).map(|v| v + base)
    }

    fn body(&self, p: usize, f: usize) -> Vec<Option<I>> {
        let (s, e) = self.funcs[p][f];
        walk(&self.progs[p], s, e)
    }

    /// One function walked with at most one shape of no known effect: the shape, what its joins say
    /// (value as numerator and denominator) and what its returns say.
    fn constraints(&self, p: usize, body: &[Option<I>], known: &HashMap<Key, i32>) -> Option<(Key, Vec<(i64, i64)>, Vec<(i64, i64)>)> {
        let ins: Vec<I> = body.iter().map(|x| x.as_ref().copied()).collect::<Option<_>>()?;
        let at: HashMap<usize, usize> = ins.iter().enumerate().map(|(k, i)| (i.at, k)).collect();
        let (first, last) = (ins[0].at, ins.last().map(|i| i.at + i.len)?);
        let mut depth: HashMap<usize, (i64, i64)> = HashMap::new();
        let mut todo = vec![(0usize, 0i64, 0i64)];
        let (mut open, mut hard, mut votes) = (None, Vec::new(), Vec::new());
        while let Some((mut k, mut a, mut n)) = todo.pop() {
            while k < ins.len() {
                let i = &ins[k];
                if let Some(&(a2, n2)) = depth.get(&i.at) {
                    if n != n2 {
                        hard.push((a2 - a, n - n2));
                    } else if a != a2 {
                        return None;
                    }
                    break;
                }
                depth.insert(i.at, (a, n));
                if i.kind() == 'R' {
                    let need = match i.op { 144 => 0, 145 => 1, _ => i.b(0) as i64 };
                    if n != 0 {
                        votes.push((need - a, n));
                    }
                    break;
                }
                let mut eff = None;
                if matches!(i.op, 133 | 134 | 374 | 375 | 379 | 150 | 371) || formula(i).is_some() {
                    eff = Some(self.net(p, i)?);
                } else {
                    let (kk, base) = self.key(p, i)?;
                    let mut rv = None;
                    if (135..=137).contains(&i.op) && !known.contains_key(&kk) {
                        let (tok, slot) = vtok(i);
                        rv = self.virt_ret(p, tok, slot);
                    }
                    if let Some(r) = rv {
                        eff = Some(r - i.b(0) as i32);
                    } else if let Some(v) = known.get(&kk) {
                        eff = Some(v + base);
                    } else {
                        if open.is_some_and(|o| o != kk) {
                            return None;
                        }
                        open = Some(kk);
                        a += base as i64;
                        n += 1;
                    }
                }
                if let Some(e) = eff {
                    a += e as i64;
                }
                match i.kind() {
                    'B' | 'J' => {
                        let t = i.target()?;
                        if !(first..last).contains(&t) {
                            return None;
                        }
                        let tk = *at.get(&t)?;
                        if i.kind() == 'J' {
                            k = tk;
                            continue;
                        }
                        todo.push((tk, a, n));
                    }
                    'W' => {
                        for t in self.cases(p, i)? {
                            todo.push((*at.get(&t)?, a, n));
                        }
                    }
                    'T' => break,
                    _ => {}
                }
                k += 1;
            }
        }
        Some((open?, hard, votes))
    }

    fn cases(&self, p: usize, i: &I) -> Option<Vec<usize>> {
        let pr = &self.progs[p];
        let ins = Ins { op: i.op, len: i.len, ops: i.o[..i.len - 2].to_vec() };
        pr.cases(i.at, &ins).ok()
    }

    fn solve(&mut self) {
        // op98 01 pushes the default value of builtin type 1: one cell (a hypothesis the depth check over the
        // package holds up; f_192a of 015c2a29d83811da makes a 3-argument builtin call from it and args 1-2)
        let mut known: HashMap<Key, i32> = HashMap::from([(Key::Op(98, 1), 1)]);
        let all: Vec<(usize, usize)> = (0..self.progs.len()).flat_map(|p| (0..self.funcs[p].len()).map(move |f| (p, f))).collect();
        for _ in 0..12 {
            let found: Vec<_> = all.par_iter().filter_map(|&(p, f)| self.constraints(p, &self.body(p, f), &known)).collect();
            let mut hardv: HashMap<Key, BTreeMap<(i64, i64), usize>> = HashMap::new();
            let mut votev: HashMap<Key, BTreeMap<(i64, i64), usize>> = HashMap::new();
            for (k, hard, votes) in found {
                for (num, den) in hard {
                    *hardv.entry(k).or_default().entry(frac(num, den)).or_default() += 1;
                }
                for (num, den) in votes {
                    *votev.entry(k).or_default().entry(frac(num, den)).or_default() += 1;
                }
            }
            let mut new = 0;
            let keys: BTreeSet<Key> = hardv.keys().chain(votev.keys()).copied().collect();
            for k in keys {
                if known.contains_key(&k) {
                    continue;
                }
                let v = match hardv.get(&k) {
                    Some(h) if !h.is_empty() => {
                        if h.len() != 1 {
                            continue; // joins disagree: left open
                        }
                        *h.keys().next().unwrap()
                    }
                    _ => {
                        let vs = &votev[&k];
                        let (v, n) = vs.iter().max_by_key(|(v, n)| (**n, std::cmp::Reverse(**v))).map(|(v, n)| (*v, *n)).unwrap();
                        if n < 2 && vs.len() > 1 {
                            continue;
                        }
                        v
                    }
                };
                if v.1 == 1 {
                    known.insert(k, v.0 as i32);
                    new += 1;
                }
            }
            if new == 0 {
                break;
            }
        }
        self.solved = known;
    }

    /// How many functions the package has, how many of them come out as code (not as a listing), and how many of
    /// those need a `goto`.
    #[cfg(test)]
    fn counts(&self) -> (usize, usize, usize) {
        let all: Vec<(usize, usize)> = (0..self.progs.len()).flat_map(|p| (0..self.funcs[p].len()).map(move |f| (p, f))).collect();
        let r: Vec<(bool, bool)> = all.par_iter().map(|&(p, f)| match self.function(p, f) {
            Ok((_, g)) => (true, g > 0),
            Err(_) => (false, false),
        }).collect();
        (r.len(), r.iter().filter(|x| x.0).count(), r.iter().filter(|x| x.1).count())
    }

    /// The place of the program of entry `name`: its whole name, else its file name or the name the text shows, when
    /// that is one program's only.
    fn find(&self, name: &str) -> Result<usize> {
        let want = entry_path(name);
        if let Some(p) = self.paths.iter().position(|x| x.eq_ignore_ascii_case(&want)) {
            return Ok(p);
        }
        let is = |p: &usize| file_name(&self.paths[*p]).eq_ignore_ascii_case(&want) || self.names[*p].eq_ignore_ascii_case(&want);
        let found: Vec<usize> = (0..self.paths.len()).filter(is).collect();
        match found[..] {
            [p] => Ok(p),
            [] => bail!("{name} is not one of the package's script programs"),
            _ => bail!("{name} names {} of the package's script programs: give its whole name", found.len()),
        }
    }

    /// The program of entry `name` ([`Self::find`]), as text; `only` keeps one function (its code offset).
    pub fn program(&self, name: &str, only: Option<usize>) -> Result<String> {
        let p = self.find(name)?;
        let mut out = String::new();
        let (mut done, mut listed) = (0, 0);
        let mut text = String::new();
        for f in 0..self.funcs[p].len() {
            if only.is_some_and(|o| o != self.funcs[p][f].0) {
                continue;
            }
            match self.function(p, f) {
                Ok((t, _)) => {
                    text.push_str(&t);
                    done += 1;
                }
                Err(e) => {
                    text.push_str(&self.listing(p, f, &e.to_string()));
                    listed += 1;
                }
            }
            text.push('\n');
        }
        if let Some(o) = only {
            if done + listed == 0 {
                bail!("{name} has no function that starts at 0x{o:x}");
            }
        } else {
            let pr = &self.progs[p];
            let _ = writeln!(out, "// program {:08x} ({}): {} functions, {} as code, {} as listings", pr.hash, self.names[p], done + listed, done, listed);
            let _ = writeln!(out);
        }
        out.push_str(&text);
        Ok(rename(&out, &self.names[p], own_names()))
    }

    fn listing(&self, p: usize, f: usize, why: &str) -> String {
        let pr = &self.progs[p];
        let mut s = format!("// f_{:x}: {why}; its listing:\n", self.funcs[p][f].0);
        for i in self.body(p, f) {
            match i {
                Some(i) => {
                    let ins = Ins { op: i.op, len: i.len, ops: i.o[..i.len - 2].to_vec() };
                    let t = pr.text(i.at, &ins, self.natives).unwrap_or_else(|_| i.name());
                    let _ = writeln!(s, "//   {:7x}  {t}", i.at);
                }
                None => s.push_str("//   ??\n"),
            }
        }
        s
    }

    fn label(&self, h: u32) -> String {
        self.by_hash.get(&h).map_or(format!("{h:08x}"), |&i| self.names[i].clone())
    }

    fn tokname(&self, p: usize, tok: u32) -> String {
        if tok & 0x8000_0000 != 0 {
            return format!("builtin{}", tok & 0x3FFF_FFFF);
        }
        match self.resolve(p, tok) {
            Some((h, i)) if h == self.progs[p].hash => format!("T{i}"),
            Some((h, i)) => format!("{}.T{i}", self.label(h)),
            None => format!("tok{tok}"),
        }
    }

    fn modprefix(&self, p: usize, m: usize) -> String {
        if m == 0 { String::new() } else { self.module_hash(p, m).map_or(format!("m{m}."), |h| format!("{}.", self.label(h))) }
    }

    /// A string literal of the data section, when it reads as one (the object's header is not fully known: the
    /// text is looked for after it, UTF-16 first).
    fn string(&self, p: usize, off: usize) -> Option<String> {
        let pr = &self.progs[p];
        let o = pr.data + off;
        let raw = pr.d.get(o..(o + 0x200).min(pr.d.len()))?;
        for h in [0x10, 0x18, 0x20, 0x28, 0x14, 0x1C, 0xC, 8] {
            let s = raw.get(h..)?;
            let mut t: Vec<u8> = s.windows(2).position(|w| w == [0, 0]).map_or(s.to_vec(), |k| s[..k].to_vec());
            if t.len() % 2 == 1 {
                t.push(0);
            }
            let u: Vec<u16> = t.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            if let Ok(u) = String::from_utf16(&u) {
                if !u.is_empty() && u.chars().all(|c| (' '..'\x7f').contains(&c)) {
                    return Some(u);
                }
            }
            let a = &s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())];
            if a.len() >= 2 && a.iter().all(|&b| (32..0x7f).contains(&b)) {
                return Some(String::from_utf8_lossy(a).into_owned());
            }
        }
        None
    }
}

fn frac(num: i64, den: i64) -> (i64, i64) {
    fn gcd(a: i64, b: i64) -> i64 {
        if b == 0 { a.abs() } else { gcd(b, a % b) }
    }
    let g = gcd(num, den).max(1);
    let (n, d) = (num / g, den / g);
    if d < 0 { (-n, -d) } else { (n, d) }
}

fn vtok(i: &I) -> (u32, usize) {
    match i.op {
        137 => (i.o[1] as u32 | 0x8000_0000, i.b(2)),
        136 => (i.o[1] as u32 | (i.o[2] as u32) << 8, i.b(3)),
        _ => (i.d(1), i.w(5)),
    }
}

// ---- expressions ---------------------------------------------------------------------------------------------

struct E {
    t: String,
    /// precedence: 99 an atom, 98 a unary operator
    p: u8,
    /// calls a function (has side effects)
    fx: bool,
    op: Option<&'static str>,
    l: Option<X>,
    r: Option<X>,
}
type X = Rc<E>;

impl E {
    fn at(&self, p: u8) -> String {
        if self.p >= p { self.t.clone() } else { format!("({})", self.t) }
    }
}

fn ex(t: String, p: u8, fx: bool) -> X {
    Rc::new(E { t, p, fx, op: None, l: None, r: None })
}
fn atom(t: impl Into<String>) -> X {
    ex(t.into(), 99, false)
}

fn prec(op: &str) -> u8 {
    match op {
        "||" => 2,
        "&&" => 3,
        "|" => 4,
        "^" => 5,
        "&" => 6,
        "==" | "!=" => 7,
        "<" | ">" | "<=" | ">=" => 8,
        "<<" | ">>" => 9,
        "+" | "-" => 10,
        _ => 11,
    }
}

fn binop(a: &X, op: &'static str, b: &X) -> X {
    let p = prec(op);
    Rc::new(E { t: format!("{} {op} {}", a.at(p), b.at(p + 1)), p, fx: a.fx || b.fx, op: Some(op), l: Some(a.clone()), r: Some(b.clone()) })
}

fn negop(op: &str) -> Option<&'static str> {
    Some(match op {
        "==" => "!=",
        "!=" => "==",
        ">" => "<=",
        ">=" => "<",
        "<" => ">=",
        "<=" => ">",
        _ => return None,
    })
}

/// !e: comparisons flip, ! goes away, && and || by De Morgan.
fn neg(e: &X) -> X {
    match e.op {
        Some(op) if negop(op).is_some() => binop(e.l.as_ref().unwrap(), negop(op).unwrap(), e.r.as_ref().unwrap()),
        Some("!") => e.l.clone().unwrap(),
        Some(op @ ("&&" | "||")) => binop(&neg(e.l.as_ref().unwrap()), if op == "&&" { "||" } else { "&&" }, &neg(e.r.as_ref().unwrap())),
        _ => Rc::new(E { t: format!("!{}", e.at(98)), p: 98, fx: e.fx, op: Some("!"), l: Some(e.clone()), r: None }),
    }
}

/// One 8-byte cell of the stack: cell `k` of a value of `w` cells.
#[derive(Clone)]
struct Cell {
    e: X,
    k: usize,
    w: usize,
}

/// A builtin call's (cells popped, cells pushed) from its net change `ne` and the stack it runs on.
fn builtin_shape(st: &[Cell], ne: i32) -> (usize, usize) {
    if ne >= 1 {
        return (0, ne as usize);
    }
    if st.len() as i32 + ne <= 0 {
        return ((-ne) as usize, 0);
    }
    for p in [1i32, 0] {
        let pops = p - ne;
        if pops < 0 || pops as usize > st.len() {
            continue;
        }
        // the cut must fall between values, not inside one
        let cut = st.len() - pops as usize;
        if cut == st.len() || st[cut].k == 0 {
            return (pops as usize, p as usize);
        }
    }
    ((1 - ne) as usize, 1)
}

/// The text of one cell on its own: cell k of local_N is local_(N+k).
fn part(x: &Cell) -> String {
    if x.w == 1 {
        return x.e.t.clone();
    }
    for pre in ["local_", "arg"] {
        if let Some(n) = x.e.t.strip_prefix(pre).and_then(|n| n.parse::<usize>().ok()) {
            return format!("{pre}{}", n + x.k);
        }
    }
    format!("{}[{}]", x.e.at(99), x.k)
}

/// obj.f_off, or obj->f_off through a pointer; through &x it is x (offset 0) or x.f_off.
fn field(obj: &X, off: usize, ind: bool) -> X {
    if ind && obj.p == 98 && obj.t.starts_with('&') {
        let x = &obj.t[1..];
        return ex(if off == 0 { x.to_string() } else { format!("{x}.f_{off:x}") }, 99, obj.fx);
    }
    ex(format!("{}{}f_{off:x}", obj.at(99), if ind { "->" } else { "." }), 99, obj.fx)
}

fn amp(e: &X) -> Option<&str> {
    (e.p == 98).then(|| e.t.strip_prefix('&')).flatten()
}

// ---- one function --------------------------------------------------------------------------------------------

struct Block {
    ins: Vec<I>,
    succ: Vec<usize>,
    pred: Vec<usize>,
    depth: Option<usize>,
    stmts: Vec<String>,
    cond: Option<X>,
    /// values left for the next block: (slot, text)
    slots: Vec<(usize, String)>,
    /// entry slots this block never uses (it drops them)
    dead_in: HashSet<usize>,
}

struct Func<'p, 'a> {
    pk: &'p Package<'a>,
    p: usize,
    tmp: usize,
}

/// A compare's operator: 201-204 ==, 205-210 >, 211-216 <, 217-220 !=, 221-226 >=, 227-232 <= (by i32,
/// unsigned, i64, unsigned i64, float, double; a is the value pushed first).
fn cmp_op(op: usize) -> Option<&'static str> {
    Some(match op {
        201..=204 => "==",
        205..=210 => ">",
        211..=216 => "<",
        217..=220 => "!=",
        221..=226 => ">=",
        227..=232 => "<=",
        _ => return None,
    })
}

/// Value operations read from their cases: name, the widths they pop (first pushed first), the width they push.
fn value_op(op: usize) -> Option<(&'static str, &'static [usize], usize)> {
    Some(match op {
        310 => ("sqr", &[1], 1),
        311 => ("ipow", &[1, 1], 1),
        313 => ("mathf313", &[1, 1], 1),
        314 => ("sin", &[1], 1),
        315 => ("mathf315", &[1], 1),
        316 => ("cos", &[1], 1),
        317 => ("mathf317", &[1], 1),
        318 => ("mathf318", &[1], 1),
        319 => ("mathf319", &[1], 1),
        320 => ("mathf320", &[1, 1], 1),
        331 => ("round", &[1], 1),
        332 => ("floor", &[1], 1),
        333 => ("ceil", &[1], 1),
        336 => ("clamp", &[1, 1, 1], 1),
        337 => ("lerp", &[1, 1, 1], 1),
        340 => ("sign", &[1], 1),
        481 => ("*", &[1, 2], 2),
        485 => ("splat", &[1], 2),
        487 => ("normalize", &[2], 2),
        470 => ("stackalloc", &[1], 1),
        480 => ("lerp", &[2, 2, 2], 2),
        483 => ("dot4", &[2, 2], 1),
        486 => ("dot", &[2, 2], 1),
        488 => ("vector", &[1, 1, 1], 2),
        _ => return None,
    })
}

struct Stack<'s> {
    st: Vec<Cell>,
    out: &'s mut Vec<String>,
    at: usize,
}

impl Stack<'_> {
    fn push(&mut self, e: X, w: usize) {
        for k in 0..w {
            self.st.push(Cell { e: e.clone(), k, w });
        }
    }

    /// Values with side effects still on the stack go to temporaries before a statement runs.
    fn spill(&mut self, tmp: &mut usize) {
        let mut done: Vec<(*const E, X)> = Vec::new();
        for i in 0..self.st.len() {
            let x = self.st[i].clone();
            if !x.e.fx {
                continue;
            }
            let t = match done.iter().find(|(p, _)| *p == Rc::as_ptr(&x.e)) {
                Some((_, t)) => t.clone(),
                None => {
                    *tmp += 1;
                    let t = atom(format!("t{tmp}"));
                    self.out.push(format!("t{tmp} = {};", x.e.t));
                    done.push((Rc::as_ptr(&x.e), t.clone()));
                    t
                }
            };
            self.st[i] = Cell { e: t, k: x.k, w: x.w };
        }
    }

    fn stmt(&mut self, s: String, tmp: &mut usize) {
        self.spill(tmp);
        self.out.push(s);
    }

    /// Pop w cells as one value.
    fn pop(&mut self, w: usize, tmp: &mut usize) -> Result<X> {
        if w == 0 {
            return Ok(atom("{}"));
        }
        if self.st.len() < w {
            bail!("+0x{:x} pops {w} from {}", self.at, self.st.len());
        }
        let n = self.st.len();
        let whole = |cs: &[Cell]| cs[0].k == 0 && cs[0].w == w && cs.iter().enumerate().all(|(k, x)| Rc::ptr_eq(&x.e, &cs[0].e) && x.k == k);
        if !whole(&self.st[n - w..]) && self.st[n - w..].iter().any(|x| x.e.fx) {
            self.spill(tmp);
        }
        let cs: Vec<Cell> = self.st.drain(n - w..).collect();
        if whole(&cs) {
            return Ok(cs[0].e.clone());
        }
        let (mut parts, mut i) = (Vec::new(), 0);
        while i < w {
            let x = &cs[i];
            if x.k == 0 && i + x.w <= w && (0..x.w).all(|j| Rc::ptr_eq(&cs[i + j].e, &x.e)) {
                parts.push(x.e.t.clone());
                i += x.w;
            } else {
                parts.push(part(x));
                i += 1;
            }
        }
        Ok(if parts.len() == 1 { atom(parts.pop().unwrap()) } else { atom(format!("{{{}}}", parts.join(", "))) })
    }

    /// Pop n cells as a list of values: a whole multi-cell value stays one.
    fn popvals(&mut self, n: usize, tmp: &mut usize) -> Result<Vec<X>> {
        if n == 0 {
            return Ok(Vec::new());
        }
        if self.st.len() < n {
            bail!("+0x{:x} pops {n} from {}", self.at, self.st.len());
        }
        let len = self.st.len();
        let group = |cs: &[Cell]| {
            let (mut g, mut i) = (Vec::new(), 0);
            while i < cs.len() {
                let x = &cs[i];
                if x.k == 0 && i + x.w <= cs.len() && (0..x.w).all(|j| Rc::ptr_eq(&cs[i + j].e, &x.e) && cs[i + j].k == j) {
                    g.push((x.clone(), true));
                    i += x.w;
                } else {
                    g.push((x.clone(), false));
                    i += 1;
                }
            }
            g
        };
        if group(&self.st[len - n..]).iter().any(|(c, whole)| !whole && c.e.fx) {
            self.spill(tmp);
        }
        let g = group(&self.st[len - n..]);
        self.st.truncate(len - n);
        Ok(g.into_iter().map(|(c, whole)| if whole { c.e } else { atom(part(&c)) }).collect())
    }
}

impl Func<'_, '_> {
    fn local(&self, arg: bool, n: usize) -> String {
        if arg { format!("arg{n}") } else { format!("local_{n}") }
    }

    fn statics(&self, m: usize, off: usize, global: bool) -> String {
        format!("{}{}_{off:x}", self.pk.modprefix(self.p, m), if global { "global" } else { "static" })
    }

    fn callname(&self, m: usize, t: usize) -> String {
        format!("{}f_{t:x}", self.pk.modprefix(self.p, m))
    }

    fn tmp(&mut self) -> String {
        self.tmp += 1;
        format!("t{}", self.tmp)
    }

    /// One instruction on the symbolic stack. Returns a branch's condition (taken when true) or a switch's value.
    fn step(&mut self, s: &mut Stack, i: &I, ne: i32) -> Result<Option<X>> {
        let op = i.op;
        let m = i.name();
        let base0 = m.split('.').next().unwrap_or("").to_string();
        let base = base0.strip_suffix("64").unwrap_or(&base0).to_string();
        let b = |k: usize| i.b(k);
        let mut tmp = self.tmp;
        macro_rules! pop {
            ($w:expr) => {
                s.pop($w, &mut tmp)?
            };
        }
        macro_rules! stmt {
            ($t:expr) => {
                s.stmt($t, &mut tmp)
            };
        }
        let mut cond = None;
        match op {
            1..=6 => s.push(atom(self.local(true, if op == 1 { b(0) } else { op - 2 })), 1),
            7 | 8 => s.push(atom(self.local(true, b(0))), b(1)),
            12..=19 => s.push(atom(self.local(false, if op == 12 { b(0) } else { op - 13 })), 1),
            20 | 21 | 394 => {
                let (st, n) = if op == 394 { (i.w(0), i.w(2)) } else { (b(0), b(1)) };
                s.push(atom(self.local(false, st)), n);
            }
            393 => s.push(atom(self.local(false, i.w(0))), 1),
            11 | 22 | 395 => s.push(ex(format!("&{}", self.local(op == 11, if op == 395 { i.w(0) } else { b(0) })), 98, false), 1),
            9 | 23..=30 | 396 => {
                let v = pop!(1);
                let n = match op { 9 | 23 => b(0), 396 => i.w(0), _ => op - 24 };
                stmt!(format!("{} = {};", self.local(op == 9, n), v.t));
            }
            10 | 31 | 397 => {
                let (st, n) = if op == 397 { (i.w(0), i.w(2)) } else { (b(0), b(1)) };
                let v = pop!(n);
                stmt!(format!("{} = {};", self.local(op == 10, st), v.t));
            }
            32 => {
                let v = pop!(1);
                stmt!(format!("{} = {};", self.local(false, b(0)), v.t));
                s.push(atom(self.local(false, b(0))), 1);
            }
            33..=42 => s.push(atom((op - 33).to_string()), 1),
            43 => s.push(atom("-1"), 1),
            44 => s.push(atom("1.0f"), 1),
            45 => s.push(atom(b(0).to_string()), 1),
            46 => s.push(atom(konst(i.d(0) as i32, self.pk.consts)), 1),
            47 => s.push(atom(format!("{:?}f", f32::from_bits(i.d(0)))), 1),
            48 => s.push(atom(format!("0x{:x}", u64::from_le_bytes(i.o[..8].try_into().unwrap()))), 1),
            51 => s.push(atom((1u64 << (b(0) & 63)).to_string()), 1),
            49 => {
                for k in 0..4 {
                    s.push(atom(b(k).to_string()), 1);
                }
            }
            50 => {
                for k in 0..4 {
                    s.push(atom(format!("{:?}f", f32::from_bits(i.d(4 * k)))), 1);
                }
            }
            52 => {
                let off = i.d(0) as usize;
                let t = self.pk.string(self.p, off).map_or(format!("str_{off:x}"), |x| format!("\"{}\"", x.replace('\\', "\\\\").replace('"', "\\\"")));
                s.push(atom(t), 1);
            }
            53 => {
                let mut v = pop!(1);
                if v.p != 99 || v.fx || !v.t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    let t = { self.tmp = tmp; let t = self.tmp(); tmp = self.tmp; t };
                    stmt!(format!("{t} = {};", v.t));
                    v = atom(t);
                }
                s.push(v.clone(), 1);
                s.push(v, 1);
            }
            54 => {
                let n = b(0);
                if s.st.len() < n {
                    bail!("+0x{:x} dupn {n} from {}", i.at, s.st.len());
                }
                if s.st[s.st.len() - n..].iter().any(|x| x.e.fx) {
                    s.spill(&mut tmp);
                }
                let top: Vec<Cell> = s.st[s.st.len() - n..].to_vec();
                s.st.extend(top);
            }
            379 => {
                let v = pop!(1);
                s.push(ex(format!("({}){}", self.pk.tokname(self.p, i.d(0)), v.at(98)), 98, v.fx), 1);
            }
            // 2-cell (16-byte vector) forms
            490 | 492 => s.push(atom(self.local(op == 490, b(0))), 2),
            491 | 493 | 494 => {
                let v = pop!(2);
                let n = self.local(op == 491, b(0));
                stmt!(format!("{n} = {};", v.t));
                if op == 494 {
                    s.push(atom(n), 2);
                }
            }
            495 => {
                let o = pop!(1);
                s.push(field(&o, b(0), false), 2);
            }
            499 => {
                let o = pop!(1);
                s.push(field(&o, b(0), true), 2);
            }
            496 | 500 => {
                let v = pop!(2);
                let o = pop!(1);
                stmt!(format!("{} = {};", field(&o, b(0), op == 500).t, v.t));
            }
            503 => {
                let v = pop!(b(0));
                s.push(ex(format!("{}.f_{:x}", v.at(99), b(1)), 99, v.fx), 2);
            }
            501 => s.push(atom(self.statics(b(0), i.d(1) as usize, false)), 2),
            502 => {
                let v = pop!(2);
                stmt!(format!("{} = {};", self.statics(b(0), i.d(1) as usize, false), v.t));
            }
            473..=475 => {
                let r = pop!(2);
                let l = pop!(2);
                s.push(binop(&l, ["+", "-", "*"][op - 473], &r), 2);
            }
            489 => {
                let f: Vec<String> = (0..3).map(|k| format!("{:?}f", f32::from_bits(i.d(4 * k)))).collect();
                s.push(atom(format!("vector({})", f.join(", "))), 2);
            }
            471 => {
                let ix = pop!(1);
                let a = pop!(1);
                s.push(ex(format!("&{}[{}]", a.at(99), ix.t), 98, a.fx || ix.fx), 1);
            }
            _ if value_op(op).is_some() => {
                let (name, ws, pw) = value_op(op).unwrap();
                let mut args = Vec::new();
                for &w in ws.iter().rev() {
                    args.push(pop!(w));
                }
                args.reverse();
                if name == "*" {
                    s.push(binop(&args[0], "*", &args[1]), pw);
                } else {
                    let fx = args.iter().any(|a| a.fx);
                    s.push(ex(format!("{name}({})", args.iter().map(|a| a.t.as_str()).collect::<Vec<_>>().join(", ")), 99, fx), pw);
                }
            }
            55 => {
                let k = b(0);
                if s.st.len() <= k {
                    bail!("+0x{:x} pick {k} from {}", i.at, s.st.len());
                }
                let x = s.st[s.st.len() - 1 - k].clone();
                s.push(if x.w == 1 { x.e } else { atom(part(&x)) }, 1);
            }
            _ if (m.starts_with("ldfld") || m.starts_with("ldind") || m.starts_with("ldthis")) && !m.starts_with("ldflda") && m != "ldind.w.n" => {
                let wide = m.contains(".w.");
                let off = if wide { i.w(0) } else { b(0) };
                let w = if m.ends_with(".n") { cells(if wide { i.w(2) } else { b(1) }) as usize } else { 1 };
                let o = if m.contains("this") { atom("arg0") } else { pop!(1) };
                s.push(field(&o, off, m.contains("ind")), w);
            }
            _ if m.starts_with("ldflda") || m.starts_with("addp") => {
                let off = if m.contains(".w") { i.w(0) } else if m == "addp8" { 8 } else { b(0) };
                let o = pop!(1);
                s.push(ex(format!("&{}", field(&o, off, m.starts_with("addp")).t), 98, o.fx), 1);
            }
            _ if m.starts_with("sfld") => {
                let v = pop!(b(0));
                s.push(ex(format!("{}.f_{:x}", v.at(99), b(1)), 99, v.fx), if m.ends_with(".n") { cells(b(2)) as usize } else { 1 });
            }
            _ if m.starts_with("ldsfld") || m.starts_with("ldgfld") => {
                let g = m.starts_with("ldgfld");
                let wide = m.contains(".w.") || g;
                let off = if wide { i.d(1) as usize } else { b(1) };
                let w = if m.ends_with(".n") { cells(if m.contains(".w.") { i.w(5) } else { b(2) }) as usize } else { 1 };
                let t = self.statics(b(0), off, g);
                if m.ends_with('a') { s.push(ex(format!("&{t}"), 98, false), w) } else { s.push(atom(t), w) }
            }
            _ if m.starts_with("stfld") || m.starts_with("stind") => {
                let wide = m.contains(".w.");
                let off = if wide { i.w(0) } else { b(0) };
                let w = if m.ends_with(".n4") || m.ends_with(".nref") || m.ends_with(".nb") { b(1) } else if m.ends_with(".n") { cells(b(1)) as usize } else { 1 };
                let v = pop!(w);
                let o = pop!(1);
                stmt!(format!("{} = {};", field(&o, off, m.contains("ind")).t, v.t));
            }
            _ if m.starts_with("stsfld") => {
                let wide = m.contains(".w.");
                let off = if wide { i.d(1) as usize } else { b(1) };
                let w = if m.ends_with(".n") { cells(if wide { i.w(5) } else { b(2) }) as usize } else { 1 };
                let v = pop!(w);
                stmt!(format!("{} = {};", self.statics(b(0), off, false), v.t));
            }
            126 => s.push(ex(format!("&{}", self.callname(b(0), i.d(1) as usize)), 98, false), 1),
            128 => {
                let v = pop!(1);
                if v.fx {
                    stmt!(format!("{};", v.t));
                }
            }
            129 => {
                for _ in 0..b(0) {
                    let v = pop!(1);
                    if v.fx {
                        stmt!(format!("{};", v.t));
                    }
                }
            }
            0 | 131 | 132 | 398 | 349 | 156 | 157 => {}
            133 | 134 | 135..=137 | 139 | 140 => {
                let (argc, retc, name, virt) = match op {
                    133 | 134 => {
                        let t = if op == 133 { i.d(1) as usize } else { i.w(1) };
                        let h = self.pk.module_hash(self.p, b(0)).unwrap_or(0);
                        let (a, r) = self.pk.sig[&(h, t as u32)];
                        (a as usize, r as usize, self.callname(b(0), t), None)
                    }
                    139 => {
                        let h = i.d(0);
                        (b(4), b(5), self.pk.natives.get(&h).cloned().unwrap_or_else(|| format!("native_{h:x}")), None)
                    }
                    140 => (i.w(0), i.w(2), "invoke".to_string(), None),
                    _ => {
                        let (tok, slot) = vtok(i);
                        (b(0), (ne + b(0) as i32) as usize, String::new(), Some((tok, slot)))
                    }
                };
                let mut args = s.popvals(argc, &mut tmp)?;
                let name = match virt {
                    Some((tok, slot)) => {
                        let this = if args.is_empty() { atom("?") } else { args.remove(0) };
                        format!("{}->{}_v{slot}", this.at(99), self.pk.tokname(self.p, tok))
                    }
                    None => name,
                };
                let e = ex(format!("{name}({})", args.iter().map(|a| a.t.as_str()).collect::<Vec<_>>().join(", ")), 99, true);
                if retc == 0 { stmt!(format!("{};", e.t)) } else { s.push(e, retc) }
            }
            144..=146 => {
                let k = match op { 144 => 0, 145 => 1, _ => b(0) };
                if k > 0 {
                    let v = pop!(k);
                    stmt!(format!("return {};", v.t));
                } else {
                    stmt!("return;".to_string());
                }
            }
            505 => stmt!(format!("goto_tail(0x{});", i.o[..i.len - 2].iter().map(|b| format!("{b:02x}")).collect::<String>())),
            159..=196 => {
                if base == "brfalse" || base == "brtrue" {
                    let v = pop!(1);
                    cond = Some(if base == "brtrue" { v } else { neg(&v) });
                } else {
                    let r = pop!(1);
                    let l = pop!(1);
                    let o = match base.as_str() { "beq" => "==", "bne" => "!=", "bgt" => ">", "bge" => ">=", "blt" => "<", _ => "<=" };
                    cond = Some(binop(&l, o, &r));
                }
            }
            158 => cond = Some(pop!(1)),
            _ if cmp_op(op).is_some() => {
                let r = pop!(1);
                let l = pop!(1);
                s.push(binop(&l, cmp_op(op).unwrap(), &r), 1);
            }
            _ if ne == -1 && matches!(base.as_str(), "add" | "sub" | "mul" | "div" | "rem" | "and" | "or" | "xor" | "shl" | "shr" | "ceq" | "cgt" | "clt") => {
                let r = pop!(1);
                let l = pop!(1);
                let o = match base.as_str() {
                    "add" => "+", "sub" => "-", "mul" => "*", "div" => "/", "rem" => "%", "and" => "&", "or" => "|", "xor" => "^",
                    "shl" => "<<", "shr" => ">>", "ceq" => "==", "cgt" => ">", _ => "<",
                };
                s.push(binop(&l, o, &r), 1);
            }
            _ if ne == -1 && matches!(base.as_str(), "max" | "min" | "fmod") => {
                let r = pop!(1);
                let l = pop!(1);
                s.push(ex(format!("{base}({}, {})", l.t, r.t), 99, l.fx || r.fx), 1);
            }
            _ if ne == 0 && matches!(base.as_str(), "not" | "bnot" | "neg") => {
                let v = pop!(1);
                let u = match base.as_str() { "not" => "!", "bnot" => "~", _ => "-" };
                s.push(ex(format!("{u}{}", v.at(98)), 98, v.fx), 1);
            }
            _ if ne == 0 && base == "bool" => {
                let v = pop!(1);
                s.push(ex(format!("{} != 0", v.at(8)), 7, v.fx), 1);
            }
            258 | 265 => {
                let v = pop!(1);
                s.push(binop(&v, if op == 258 { "+" } else { "-" }, &atom("1")), 1);
            }
            259 | 260 | 266 | 267 => stmt!(format!("{}{};", self.local(matches!(op, 259 | 266), b(0)), if op < 265 { "++" } else { "--" })),
            261 | 262 | 268 | 269 => {
                let o = pop!(1);
                stmt!(format!("{}{};", field(&o, b(0), matches!(op, 262 | 269)).t, if op < 265 { "++" } else { "--" }));
            }
            263 | 264 | 270 | 271 => {
                let n = self.local(matches!(op, 263 | 270), b(0));
                let t = { self.tmp = tmp; let t = self.tmp(); tmp = self.tmp; t };
                stmt!(format!("{t} = {n}{};", if op < 265 { "++" } else { "--" }));
                s.push(atom(t), 1);
            }
            352 if ne == 0 => {}
            374 | 375 | 150 | 371 => {
                let tok = i.d(0);
                let c = self.pk.type_cells(self.p, tok).unwrap_or(1) as usize;
                let tn = self.pk.tokname(self.p, tok);
                match op {
                    375 => {
                        let v = pop!(c);
                        let a = pop!(1);
                        let dst = amp(&a).map_or(format!("*{}", a.at(98)), str::to_string);
                        stmt!(format!("{dst} = {};", v.t));
                    }
                    374 => {
                        let a = pop!(1);
                        let e = amp(&a).map_or(ex(format!("*{}", a.at(98)), 98, a.fx), atom);
                        s.push(e, c);
                    }
                    150 => {
                        let v = pop!(c);
                        s.push(ex(format!("box<{tn}>({})", v.t), 99, v.fx), 1);
                    }
                    _ => {
                        let v = pop!(1);
                        s.push(ex(format!("unbox<{tn}>({})", v.t), 99, v.fx), c);
                    }
                }
            }
            377 => {
                let a = pop!(1);
                stmt!(format!("initobj({}, {});", a.t, i.w(0)));
            }
            151 => {
                // a new object, two references to it put under the top b4 - 1 cells (one for its constructor)
                let n = b(4).saturating_sub(1);
                if s.st.len() < n {
                    bail!("+0x{:x} newstruct under {n} from {}", i.at, s.st.len());
                }
                let keep = s.st.split_off(s.st.len() - n);
                let t = { self.tmp = tmp; let t = self.tmp(); tmp = self.tmp; t };
                stmt!(format!("{t} = new {}();", self.pk.tokname(self.p, i.d(0))));
                s.push(atom(t.clone()), 1);
                s.push(atom(t), 1);
                s.st.extend(keep);
            }
            153 => s.push(ex(format!("new {}()", self.pk.tokname(self.p, i.d(0))), 99, true), 1),
            368 => {
                // a zeroed temporary of b0 cells and a pointer to it, put under the top b1 - 1 cells
                let n = b(1).saturating_sub(1);
                if s.st.len() < n {
                    bail!("+0x{:x} reserve under {n} from {}", i.at, s.st.len());
                }
                let keep = s.st.split_off(s.st.len() - n);
                let t = { self.tmp = tmp; let t = self.tmp(); tmp = self.tmp; t };
                stmt!(format!("{t} = {{}};"));
                s.push(atom(t.clone()), b(0));
                s.push(ex(format!("&{t}"), 98, false), 1);
                s.st.extend(keep);
            }
            _ if (m.starts_with("conv") || matches!(m.as_str(), "abs" | "abs.f" | "sqrt.f" | "castclass" | "castbuiltin" | "box.builtin" | "unbox.builtin" | "conv.builtin" | "addref" | "ldlen" | "ldlen64")) && ne == 0 => {
                let v = pop!(1);
                let e = if m == "castclass" {
                    ex(format!("({}){}", self.pk.tokname(self.p, i.d(0)), v.at(98)), 98, v.fx)
                } else if m == "addref" {
                    v
                } else if let Some(t) = m.strip_prefix("conv.") {
                    ex(format!("({t}){}", v.at(98)), 98, v.fx)
                } else {
                    ex(format!("{}({})", m.replace('.', "_"), v.t), 99, v.fx)
                };
                s.push(e, 1);
            }
            _ if m.starts_with("ldelem") && m != "ldelem.n" && m != "ldelema" => {
                let ix = pop!(1);
                let a = pop!(1);
                s.push(ex(format!("{}[{}]", a.at(99), ix.t), 99, a.fx || ix.fx), 1);
            }
            _ if m.starts_with("stelem") && ne == -3 => {
                let v = pop!(1);
                let ix = pop!(1);
                let a = pop!(1);
                stmt!(format!("{}[{}] = {};", a.at(99), ix.t, v.t));
            }
            _ if m.starts_with("ldi.") && ne == 0 => {
                let a = pop!(1);
                s.push(ex(format!("*{}", a.at(98)), 98, a.fx), 1);
            }
            _ if m.starts_with("sti.") => {
                let v = pop!(1);
                let a = pop!(1);
                stmt!(format!("*{} = {};", a.at(98), v.t));
            }
            138 | 367 | 369 => {
                // a builtin method: what it returns is not in the instruction. Nothing left after it: it returns
                // nothing. Else one value, unless taking that many cells would split a value of several (an
                // entity compared with null takes 2 + 2 cells and returns 1).
                let (pops, pushes) = builtin_shape(&s.st, ne);
                let args = s.popvals(pops, &mut tmp)?;
                let name = if op == 138 { format!("builtin{}_m{}", b(1), b(0)) } else { format!("{}_{:02x}{:02x}", m.replace('.', "_"), b(0), b(1)) };
                let e = ex(format!("{name}({})", args.iter().map(|a| a.t.as_str()).collect::<Vec<_>>().join(", ")), 99, true);
                if pushes > 0 { s.push(e, pushes) } else { stmt!(format!("{};", e.t)) }
            }
            _ => {
                // anything else: read as one value op from its net change (or a statement when it only pops)
                let (pops, pushes) = if ne >= 1 {
                    (0, ne as usize)
                } else if ne <= -2 {
                    ((-ne) as usize, 0)
                } else {
                    ((1 - ne) as usize, 1)
                };
                let mut args = Vec::new();
                for _ in 0..pops {
                    args.push(pop!(1));
                }
                args.reverse();
                let e = ex(format!("{}({})", m.replace('.', "_"), args.iter().map(|a| a.t.as_str()).collect::<Vec<_>>().join(", ")), 99, true);
                if pushes > 0 { s.push(e, pushes) } else { stmt!(format!("{};", e.t)) }
            }
        }
        self.tmp = self.tmp.max(tmp);
        Ok(cond)
    }
}

impl Package<'_> {
    /// One function as text, and how many `goto`s it needed; an error says why it stays a listing.
    fn function(&self, p: usize, f: usize) -> Result<(String, usize)> {
        let body: Vec<I> = self.body(p, f).into_iter().collect::<Option<_>>().ok_or_else(|| anyhow::anyhow!("an instruction that does not decode"))?;
        let first = body[0];
        let argc = match first.op { 398 => first.b(0), 131 | 132 => first.b(0) >> 4, _ => 0 };
        let rets: BTreeSet<usize> = body.iter().filter_map(|i| match i.op { 144 => Some(0), 145 => Some(1), 146 => Some(i.b(0)), _ => None }).collect();
        let mut fun = Func { pk: self, p, tmp: 0 };
        let (mut blocks, order) = self.lift(&mut fun, &body)?;
        let (lines, gotos) = structure(self, p, &mut blocks, order)?;
        let rt = match (rets.len(), rets.first()) {
            (1, Some(0)) => "void".to_string(),
            (1, Some(1)) | (0, _) => "var".to_string(),
            (_, Some(n)) => format!("var{n}"),
            _ => "var".to_string(),
        };
        let mut s = format!("{rt} f_{:x}({})  // +0x{:x}\n{{\n", first.at, (0..argc).map(|k| format!("arg{k}")).collect::<Vec<_>>().join(", "), first.at);
        for l in lines {
            s.push_str(&l);
            s.push('\n');
        }
        s.push_str("}\n");
        Ok((s, gotos))
    }

    fn lift(&self, fun: &mut Func, body: &[I]) -> Result<(BTreeMap<usize, Block>, Vec<usize>)> {
        let p = fun.p;
        let at: HashSet<usize> = body.iter().map(|i| i.at).collect();
        let end = body.last().map_or(0, |i| i.at + i.len);
        let succs = |i: &I| -> Result<Vec<usize>> {
            Ok(match i.kind() {
                'J' => vec![i.target().unwrap_or(usize::MAX)],
                'B' => vec![i.at + i.len, i.target().unwrap_or(usize::MAX)],
                'W' => {
                    let mut v = vec![i.at + i.len];
                    v.extend(self.cases(p, i).ok_or_else(|| anyhow::anyhow!("+0x{:x}: a switch table that does not read", i.at))?);
                    v
                }
                'R' | 'T' => vec![],
                _ => vec![i.at + i.len],
            })
        };
        let mut leaders: BTreeSet<usize> = BTreeSet::from([body[0].at]);
        for i in body {
            if matches!(i.kind(), 'B' | 'J' | 'R' | 'T' | 'W') {
                for s in succs(i)? {
                    if !at.contains(&s) && s != end {
                        bail!("+0x{:x} leaves its function", i.at);
                    }
                    if at.contains(&s) {
                        leaders.insert(s);
                    }
                }
                if at.contains(&(i.at + i.len)) {
                    leaders.insert(i.at + i.len);
                }
            }
        }
        let mut b: BTreeMap<usize, Block> = BTreeMap::new();
        let mut cur = 0;
        for i in body {
            if leaders.contains(&i.at) {
                cur = i.at;
                b.insert(cur, Block { ins: Vec::new(), succ: Vec::new(), pred: Vec::new(), depth: None, stmts: Vec::new(), cond: None, slots: Vec::new(), dead_in: HashSet::new() });
            }
            b.get_mut(&cur).unwrap().ins.push(*i);
        }
        let order: Vec<usize> = b.keys().copied().collect();
        for (k, &s) in order.iter().enumerate() {
            let last = *b[&s].ins.last().unwrap();
            let sc: Vec<usize> = if matches!(last.kind(), 'B' | 'J' | 'R' | 'T' | 'W') {
                succs(&last)?.into_iter().filter(|x| b.contains_key(x)).collect()
            } else {
                order.get(k + 1).map(|&x| vec![x]).unwrap_or_default()
            };
            for &x in &sc {
                b.get_mut(&x).unwrap().pred.push(s);
            }
            b.get_mut(&s).unwrap().succ = sc;
        }
        b.get_mut(&order[0]).unwrap().depth = Some(0);
        let (mut seen, mut todo) = (HashSet::new(), vec![order[0]]);
        while let Some(s) = todo.pop() {
            if !seen.insert(s) {
                continue;
            }
            let d = b[&s].depth.unwrap();
            let mut out = Vec::new();
            let mut cond = None;
            let ins = b[&s].ins.clone();
            let mut st = Stack { st: (0..d).map(|k| Cell { e: atom(format!("s{k}")), k: 0, w: 1 }).collect(), out: &mut out, at: 0 };
            for i in &ins {
                let ne = if matches!(i.kind(), 'R' | 'T') {
                    0
                } else {
                    self.net(p, i).ok_or_else(|| anyhow::anyhow!("+0x{:x} {}: no known stack effect", i.at, i.name()))?
                };
                let before = st.st.len() as i32;
                st.at = i.at;
                if let Some(c) = fun.step(&mut st, i, ne)? {
                    cond = Some(c);
                }
                if !matches!(i.kind(), 'R' | 'T') && st.st.len() as i32 != before + ne {
                    bail!("+0x{:x} {}: rendered {}, its effect {ne}", i.at, i.name(), st.st.len() as i32 - before);
                }
            }
            // values left for the next block go to the stack slots s0.. it starts with
            let left: Vec<Cell> = st.st.clone();
            drop(st);
            let mut slots = Vec::new();
            for (k, x) in left.iter().enumerate() {
                let t = part(x);
                if t != format!("s{k}") {
                    slots.push((k, t));
                }
            }
            // an entry slot that no statement, condition or value left behind mentions was dropped here
            let used = |k: usize| {
                let w = format!("s{k}");
                out.iter().chain(cond.iter().map(|c| &c.t)).chain(slots.iter().map(|x| &x.1)).any(|t| has_word(t, &w))
                    || left.get(k).is_some_and(|x| part(x) == w)
            };
            let dead_in = (0..d).filter(|&k| !used(k)).collect();
            let n = left.len();
            let blk = b.get_mut(&s).unwrap();
            blk.stmts = out;
            blk.cond = cond;
            blk.slots = slots;
            blk.dead_in = dead_in;
            for x in blk.succ.clone() {
                let nb = b.get_mut(&x).unwrap();
                match nb.depth {
                    None => nb.depth = Some(n),
                    Some(d) if d != n => bail!("block 0x{x:x} entered at depth {d} and {n}"),
                    _ => {}
                }
                todo.push(x);
            }
        }
        // a value left in a slot that every next block drops is not written (a call in it still runs)
        let keys: Vec<usize> = b.keys().copied().collect();
        for s in keys {
            let slots = std::mem::take(&mut b.get_mut(&s).unwrap().slots);
            let succ = b[&s].succ.clone();
            for (k, t) in slots {
                let line = if !succ.is_empty() && succ.iter().all(|x| b[x].dead_in.contains(&k)) {
                    if t.contains('(') { Some(format!("{t};")) } else { None }
                } else {
                    Some(format!("s{k} = {t};"))
                };
                b.get_mut(&s).unwrap().stmts.extend(line);
            }
        }
        // blocks never reached from the entry (dead code) are left out
        let dead: Vec<usize> = order.iter().copied().filter(|x| !seen.contains(x)).collect();
        for x in &dead {
            for y in b[x].succ.clone() {
                if let Some(nb) = b.get_mut(&y) {
                    nb.pred.retain(|p| p != x);
                }
            }
            b.remove(x);
        }
        let order = order.into_iter().filter(|x| seen.contains(x)).collect();
        Ok((b, order))
    }
}

// ---- structure -----------------------------------------------------------------------------------------------

/// Immediate dominators (Cooper, Harvey and Kennedy) of the nodes reachable from `entry`.
fn idoms(entry: usize, succ: &dyn Fn(usize) -> Vec<usize>) -> HashMap<usize, usize> {
    let (mut post, mut seen) = (Vec::new(), HashSet::from([entry]));
    let mut stack = vec![(entry, succ(entry), 0usize)];
    while let Some(top) = stack.last_mut() {
        if top.2 < top.1.len() {
            let x = top.1[top.2];
            top.2 += 1;
            if seen.insert(x) {
                let sx = succ(x);
                stack.push((x, sx, 0));
            }
        } else {
            post.push(top.0);
            stack.pop();
        }
    }
    let num: HashMap<usize, usize> = post.iter().enumerate().map(|(i, &n)| (n, i)).collect();
    let mut preds: HashMap<usize, Vec<usize>> = HashMap::new();
    for &n in &post {
        for x in succ(n) {
            preds.entry(x).or_default().push(n);
        }
    }
    let mut idom = HashMap::from([(entry, entry)]);
    let mut changed = true;
    while changed {
        changed = false;
        for &n in post.iter().rev() {
            if n == entry {
                continue;
            }
            let ps: Vec<usize> = preds.get(&n).map_or(Vec::new(), |v| v.iter().copied().filter(|p| idom.contains_key(p)).collect());
            let Some(&first) = ps.first() else { continue };
            let mut new = first;
            for &p in &ps[1..] {
                let (mut a, mut b) = (new, p);
                while a != b {
                    while num[&a] < num[&b] {
                        a = idom[&a];
                    }
                    while num[&b] < num[&a] {
                        b = idom[&b];
                    }
                }
                new = a;
            }
            if idom.get(&n) != Some(&new) {
                idom.insert(n, new);
                changed = true;
            }
        }
    }
    idom
}

const EXIT: usize = usize::MAX;

fn postdoms(b: &BTreeMap<usize, Block>, order: &[usize]) -> HashMap<usize, Option<usize>> {
    let exits: Vec<usize> = order.iter().copied().filter(|s| b[s].succ.is_empty()).collect();
    let ipd = idoms(EXIT, &|n| if n == EXIT { exits.clone() } else { b[&n].pred.clone() });
    order.iter().map(|&s| (s, ipd.get(&s).copied().filter(|&x| x != EXIT))).collect()
}

fn dominates(idom: &HashMap<usize, usize>, a: usize, mut b: usize) -> bool {
    while b != a {
        match idom.get(&b) {
            Some(&nb) if nb != b => b = nb,
            _ => return false,
        }
    }
    true
}

fn is_cond(bl: &Block) -> bool {
    bl.ins.last().is_some_and(|i| i.kind() == 'B') && bl.succ.len() == 2 && bl.succ[0] != bl.succ[1] && bl.cond.is_some()
}

/// Blocks with no statements that only go on to one other block are skipped.
fn thread_jumps(b: &mut BTreeMap<usize, Block>, order: &mut Vec<usize>, fwd: &mut HashMap<usize, usize>) {
    for j in order[1..].to_vec() {
        let jb = &b[&j];
        if !jb.stmts.is_empty() || jb.succ.len() != 1 || jb.succ[0] == j || jb.cond.is_some() {
            continue;
        }
        let t = jb.succ[0];
        let preds = jb.pred.clone();
        fwd.insert(j, t);
        for p in &preds {
            let pb = b.get_mut(p).unwrap();
            for x in pb.succ.iter_mut() {
                if *x == j {
                    *x = t;
                }
            }
        }
        let tb = b.get_mut(&t).unwrap();
        tb.pred.retain(|&p| p != j);
        for p in preds {
            if !tb.pred.contains(&p) {
                tb.pred.push(p);
            }
        }
        b.remove(&j);
        order.retain(|&x| x != j);
    }
}

/// `if (x > n) goto D; switch (x) {... default: D}`: the range check is the switch's own.
fn switch_bounds(b: &mut BTreeMap<usize, Block>, order: &mut Vec<usize>) {
    for x in order.clone() {
        let Some(xb) = b.get(&x) else { continue };
        if !is_cond(xb) || !matches!(xb.cond.as_ref().and_then(|c| c.op), Some(">" | ">=" | "<" | "<=")) {
            continue;
        }
        for w in xb.succ.clone() {
            let xb = &b[&x];
            let other = *xb.succ.iter().find(|&&y| y != w).unwrap();
            let wb = &b[&w];
            if wb.ins.last().map(|i| i.op) != Some(158) || wb.pred != [x] || !wb.stmts.is_empty() || wb.succ.first() != Some(&other) {
                continue;
            }
            let c = wb.cond.clone().unwrap();
            if !c.t.starts_with('s') && Some(c.t.as_str()) != xb.cond.as_ref().and_then(|c| c.l.as_ref()).map(|l| l.t.as_str()) {
                continue;
            }
            let wb = b.remove(&w).unwrap();
            order.retain(|&y| y != w);
            for &z in wb.succ.iter().collect::<BTreeSet<_>>() {
                let zb = b.get_mut(&z).unwrap();
                zb.pred.retain(|&p| p != w);
                if !zb.pred.contains(&x) {
                    zb.pred.push(x);
                }
            }
            let xb = b.get_mut(&x).unwrap();
            xb.ins.extend(wb.ins);
            xb.cond = wb.cond;
            xb.succ = wb.succ;
            break;
        }
    }
}

/// `if (p) {if (q) A else B} else B` -> `if (p && q) A else B`, and the || forms.
fn short_circuit(b: &mut BTreeMap<usize, Block>, order: &mut Vec<usize>) {
    let mut changed = true;
    while changed {
        changed = false;
        'outer: for &x in order.iter() {
            let Some(xb) = b.get(&x) else { continue };
            if !is_cond(xb) {
                continue;
            }
            for &y in &xb.succ {
                let yb = &b[&y];
                if y == x || !is_cond(yb) || !yb.stmts.is_empty() || yb.pred != [x] || y == order[0] {
                    continue;
                }
                let (p, a, bb) = (xb.cond.clone().unwrap(), xb.succ[1], xb.succ[0]);
                let (q, c, d) = (yb.cond.clone().unwrap(), yb.succ[1], yb.succ[0]);
                let (cond, t, f) = if y == bb && c == a {
                    (binop(&p, "||", &q), a, d)
                } else if y == bb && d == a {
                    (binop(&p, "||", &neg(&q)), a, c)
                } else if y == a && d == bb {
                    (binop(&p, "&&", &q), c, bb)
                } else if y == a && c == bb {
                    (binop(&p, "&&", &neg(&q)), d, bb)
                } else {
                    continue;
                };
                let yb = b.remove(&y).unwrap();
                for z in [c, d] {
                    b.get_mut(&z).unwrap().pred.retain(|&w| w != y);
                }
                for z in [t, f] {
                    let zb = b.get_mut(&z).unwrap();
                    if !zb.pred.contains(&x) {
                        zb.pred.push(x);
                    }
                }
                let xb = b.get_mut(&x).unwrap();
                xb.cond = Some(cond);
                xb.succ = vec![f, t];
                xb.ins.extend(yb.ins);
                let yy = y;
                order.retain(|&z| z != yy);
                changed = true;
                break 'outer;
            }
        }
    }
}

/// Loop header -> (its blocks, the block it leaves to): a back edge goes to a block that dominates it.
fn natural_loops(b: &BTreeMap<usize, Block>, order: &[usize], ipd: &HashMap<usize, Option<usize>>) -> HashMap<usize, (HashSet<usize>, Option<usize>)> {
    let idom = idoms(order[0], &|n| b[&n].succ.clone());
    let mut l: HashMap<usize, HashSet<usize>> = HashMap::new();
    for &s in order {
        for &h in &b[&s].succ {
            if idom.contains_key(&s) && dominates(&idom, h, s) {
                let body = l.entry(h).or_insert_with(|| HashSet::from([h]));
                let mut todo = vec![s];
                while let Some(x) = todo.pop() {
                    if body.insert(x) {
                        todo.extend(b[&x].pred.iter().copied());
                    }
                }
            }
        }
    }
    l.into_iter()
        .map(|(h, body)| {
            let exits: BTreeSet<usize> = body.iter().flat_map(|x| b[x].succ.iter().copied()).filter(|y| !body.contains(y)).collect();
            let mut x = ipd.get(&h).copied().flatten();
            while let Some(v) = x.filter(|v| body.contains(v)) {
                x = ipd.get(&v).copied().flatten();
            }
            let ex = match x {
                Some(v) if exits.contains(&v) => Some(v),
                _ => exits.first().copied(),
            };
            (h, (body, ex))
        })
        .collect()
}

enum Line {
    Text(String),
    Label(usize),
}

struct Out<'b> {
    b: &'b BTreeMap<usize, Block>,
    ipd: HashMap<usize, Option<usize>>,
    loops: HashMap<usize, (Rc<HashSet<usize>>, Option<usize>)>,
    fwd: HashMap<usize, usize>,
    /// each switch block's case targets
    cases: HashMap<usize, Vec<usize>>,
    lines: Vec<Line>,
    labels: HashSet<usize>,
    done: HashSet<usize>,
    gotos: usize,
}

/// Where a loop's `continue` and `break` go, and its blocks.
#[derive(Clone)]
struct Ctx {
    hdr: Option<usize>,
    ex: Option<usize>,
    body: Option<Rc<HashSet<usize>>>,
}

fn ends_jump(ls: &[Line]) -> bool {
    ls.iter().rev().find_map(|l| match l {
        Line::Text(t) => Some(["return", "break;", "continue;", "goto "].iter().any(|k| t.trim_start().starts_with(k))),
        Line::Label(_) => None,
    }).unwrap_or(false)
}

impl Out<'_> {
    fn w(&mut self, ind: usize, t: impl AsRef<str>) {
        self.lines.push(Line::Text(format!("{}{}", "    ".repeat(ind), t.as_ref())));
    }

    fn fwd(&self, mut x: usize) -> usize {
        while let Some(&y) = self.fwd.get(&x) {
            x = y;
        }
        x
    }

    fn jump(&mut self, ind: usize, x: usize, ctx: &Ctx) {
        if Some(x) == ctx.hdr {
            self.w(ind, "continue;");
        } else if Some(x) == ctx.ex {
            self.w(ind, "break;");
        } else if self.b.get(&x).is_some_and(|bl| bl.succ.is_empty() && bl.stmts.len() <= 3) {
            // a short block that ends the function: repeated here
            for t in self.b[&x].stmts.clone() {
                self.w(ind, t);
            }
        } else {
            self.w(ind, format!("goto L_{x:x};"));
            self.labels.insert(x);
            self.gotos += 1;
        }
    }

    fn seq(&mut self, mut s: Option<usize>, stop: Option<usize>, ind: usize, ctx: &Ctx) {
        while let Some(x) = s {
            if Some(x) == stop {
                return;
            }
            if self.done.contains(&x) || Some(x) == ctx.hdr || Some(x) == ctx.ex {
                self.jump(ind, x, ctx);
                return;
            }
            if let Some((body, ex)) = self.loops.get(&x).map(|(b, e)| (b.clone(), *e)) {
                let inner = Ctx { hdr: Some(x), ex, body: Some(body) };
                let bl = &self.b[&x];
                if bl.stmts.is_empty() && bl.ins.last().is_some_and(|i| i.kind() == 'B') && ex.is_some_and(|e| bl.succ.contains(&e)) && bl.succ.len() == 2 && bl.succ[0] != bl.succ[1] {
                    self.done.insert(x);
                    self.lines.push(Line::Label(x));
                    let stay = *bl.succ.iter().find(|&&y| Some(y) != ex).unwrap();
                    let c = bl.cond.clone().unwrap();
                    let cond = if bl.succ[1] == stay { c } else { neg(&c) };
                    self.w(ind, format!("while ({}) {{", cond.t));
                    self.seq(Some(stay), None, ind + 1, &inner);
                } else {
                    self.w(ind, "while (true) {");
                    let n = self.one(x, ind + 1, &inner, None);
                    self.seq(n, None, ind + 1, &inner);
                }
                self.w(ind, "}");
                s = ex;
                continue;
            }
            s = self.one(x, ind, ctx, stop);
        }
    }

    /// Block s and its branches; returns where this level goes on.
    fn one(&mut self, s: usize, ind: usize, ctx: &Ctx, stop: Option<usize>) -> Option<usize> {
        self.done.insert(s);
        self.lines.push(Line::Label(s));
        let bl = &self.b[&s];
        for t in bl.stmts.clone() {
            self.w(ind, t);
        }
        let last = *bl.ins.last().unwrap();
        let inside = |j: Option<usize>| j.filter(|j| ctx.body.as_ref().is_none_or(|b| b.contains(j)));
        let nxt;
        if last.kind() == 'B' && bl.succ.len() == 2 && bl.succ[0] != bl.succ[1] {
            let (fall, tgt) = (bl.succ[0], bl.succ[1]);
            let j = inside(self.ipd.get(&s).copied().flatten());
            let c = bl.cond.clone().unwrap();
            let (mut then_s, mut else_s, mut cnd) = (Some(fall), Some(tgt), neg(&c));
            if then_s == j {
                (then_s, else_s, cnd) = (Some(tgt), None, c);
            } else if else_s == j {
                else_s = None;
            }
            if else_s.is_some() && cnd.op == Some("!") {
                (then_s, else_s, cnd) = (else_s, then_s, neg(&cnd));
            }
            let start = self.lines.len();
            self.w(ind, format!("if ({}) {{", cnd.t));
            if then_s != j {
                self.seq(then_s, j, ind + 1, ctx);
            }
            let mid = self.lines.len();
            match else_s {
                None => self.w(ind, "}"),
                Some(_) if ends_jump(&self.lines[start + 1..mid]) => {
                    // the then part never falls through: the else part goes on at this level
                    self.w(ind, "}");
                    self.seq(else_s, j, ind, ctx);
                }
                Some(_) => {
                    self.w(ind, "} else {");
                    self.seq(else_s, j, ind + 1, ctx);
                    if ends_jump(&self.lines[mid + 1..]) {
                        // the else part never falls through: it goes first, the then part after at this level
                        let else_l: Vec<Line> = self.lines.drain(mid + 1..).collect();
                        let then_l: Vec<Line> = self.lines.drain(start + 1..mid).collect();
                        self.lines.truncate(start);
                        self.w(ind, format!("if ({}) {{", neg(&cnd).t));
                        self.lines.extend(else_l);
                        self.w(ind, "}");
                        self.lines.extend(then_l.into_iter().map(|l| match l {
                            Line::Text(t) => Line::Text(t.strip_prefix("    ").unwrap_or(&t).to_string()),
                            l => l,
                        }));
                    } else {
                        self.w(ind, "}");
                    }
                }
            }
            nxt = j;
        } else if last.op == 158 {
            let j = inside(self.ipd.get(&s).copied().flatten());
            let cond = bl.cond.clone().unwrap();
            let cases = self.cases.get(&s).cloned().unwrap_or_default();
            let mut by: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for (k, &t) in cases.iter().enumerate() {
                by.entry(self.fwd(t)).or_default().push(k);
            }
            self.w(ind, format!("switch ({}) {{", cond.t));
            let sctx = if j.is_some() { Ctx { hdr: ctx.hdr, ex: j, body: ctx.body.clone() } } else { ctx.clone() };
            for (t, ks) in by {
                for k in ks {
                    self.w(ind, format!("case {k}:"));
                }
                if Some(t) != j {
                    self.seq(Some(t), j, ind + 1, &sctx);
                }
                self.w(ind + 1, "break;");
            }
            let def = self.fwd(last.at + last.len);
            if Some(def) != j {
                self.w(ind, "default:");
                self.seq(Some(def), j, ind + 1, &sctx);
            }
            self.w(ind, "}");
            nxt = j;
        } else if matches!(last.kind(), 'R' | 'T') {
            return None;
        } else {
            nxt = bl.succ.first().copied();
        }
        let n = nxt?;
        if Some(n) == stop {
            return Some(n);
        }
        if Some(n) == ctx.hdr || Some(n) == ctx.ex || self.done.contains(&n) {
            self.jump(ind, n, ctx);
            return None;
        }
        Some(n)
    }
}

fn structure(pk: &Package, p: usize, b: &mut BTreeMap<usize, Block>, mut order: Vec<usize>) -> Result<(Vec<String>, usize)> {
    let mut fwd = HashMap::new();
    thread_jumps(b, &mut order, &mut fwd);
    switch_bounds(b, &mut order);
    short_circuit(b, &mut order);
    let ipd = postdoms(b, &order);
    let loops = natural_loops(b, &order, &ipd).into_iter().map(|(h, (body, ex))| (h, (Rc::new(body), ex))).collect();
    let mut cases = HashMap::new();
    for (&s, bl) in b.iter() {
        if let Some(i) = bl.ins.last().filter(|i| i.op == 158) {
            cases.insert(s, pk.cases(p, i).unwrap_or_default());
        }
    }
    let mut o = Out { b, ipd, loops, fwd, cases, lines: Vec::new(), labels: HashSet::new(), done: HashSet::new(), gotos: 0 };
    let top = Ctx { hdr: None, ex: None, body: None };
    o.seq(Some(order[0]), None, 1, &top);
    // every block reached from the entry must be in the text, else code went missing
    let (mut reach, mut todo) = (HashSet::new(), vec![order[0]]);
    while let Some(x) = todo.pop() {
        if reach.insert(x) {
            todo.extend(o.b[&x].succ.iter().copied());
        }
    }
    let missing: Vec<usize> = reach.iter().copied().filter(|x| !o.done.contains(x)).collect();
    if !missing.is_empty() {
        bail!("blocks {missing:x?} not placed");
    }
    let mut out = Vec::new();
    for l in &o.lines {
        match l {
            Line::Label(x) if o.labels.contains(x) => out.push(format!("L_{x:x}:")),
            Line::Label(_) => {}
            Line::Text(t) => out.push(t.clone()),
        }
    }
    // a `continue;` that ends a loop's body, and a jump right after another at the same depth, go
    let ind = |l: &str| l.len() - l.trim_start().len();
    let mut keep: Vec<String> = Vec::new();
    for (i, l) in out.iter().enumerate() {
        let t = l.trim();
        if t == "continue;" {
            if let Some(nx) = out.get(i + 1) {
                if nx.trim() == "}" && ind(nx) + 4 == ind(l) && closes_loop(&out, i + 1) {
                    continue;
                }
            }
        }
        if ["break;", "continue;", "return;"].contains(&t) && keep.last().is_some_and(|k| ["break;", "continue;"].contains(&k.trim()) && ind(k) == ind(l)) {
            continue;
        }
        keep.push(l.clone());
    }
    Ok((unread_slots(keep), o.gotos))
}

fn has_word(t: &str, w: &str) -> bool {
    let b = t.as_bytes();
    t.match_indices(w).any(|(k, _)| {
        let before = k == 0 || !(b[k - 1].is_ascii_alphanumeric() || b[k - 1] == b'_');
        let after = b.get(k + w.len()).is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == b'_'));
        before && after
    })
}

/// Stack slots (`s0`, `s1`, ...) given a value that nothing reads (a value dropped on the way: `dup` then `pop`)
/// lose their assignment; a value with a call stays as a statement.
fn unread_slots(lines: Vec<String>) -> Vec<String> {
    let word = has_word;
    let slot = |l: &str| -> Option<(String, String)> {
        let (lhs, rhs) = l.trim_start().split_once(" = ")?;
        (lhs.starts_with('s') && lhs.len() > 1 && lhs[1..].bytes().all(|c| c.is_ascii_digit())).then(|| (lhs.to_string(), rhs.to_string()))
    };
    let slots: BTreeSet<String> = lines.iter().filter_map(|l| slot(l).map(|x| x.0)).collect();
    let unread: BTreeSet<&String> = slots.iter().filter(|sl| !lines.iter().any(|l| {
        let body = slot(l).filter(|(lhs, _)| lhs == *sl).map_or(l.as_str(), |_| l.split_once(" = ").unwrap().1);
        word(body, sl)
    })).collect();
    lines.into_iter().filter_map(|l| match slot(&l) {
        Some((lhs, rhs)) if unread.contains(&lhs) => rhs.contains('(').then(|| format!("{}{rhs}", &l[..l.len() - l.trim_start().len()])),
        _ => Some(l),
    }).collect()
}

/// Whether the `}` at out[i] closes a while loop.
fn closes_loop(out: &[String], i: usize) -> bool {
    let ind = |l: &str| l.len() - l.trim_start().len();
    let d = ind(&out[i]);
    for l in out[..i].iter().rev() {
        if ind(l) == d && l.trim_end().ends_with('{') {
            return l.trim_start().starts_with("while");
        }
        if ind(l) < d {
            return false;
        }
    }
    false
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    enum A {
        I(u16, Vec<u8>),
        /// a branch or jmp to a label
        Br(u16, &'static str),
        L(&'static str),
        /// a switch: its case labels (its table goes in the data)
        Sw(Vec<&'static str>),
    }

    /// Code and data (switch tables) of a made-up function, labels resolved.
    fn asm(items: &[A]) -> (Vec<u8>, Vec<u8>) {
        let len = |a: &A| match a {
            A::I(_, o) => 2 + o.len(),
            A::Br(..) => 6,
            A::L(_) => 0,
            A::Sw(_) => 10,
        };
        let mut at = HashMap::new();
        let mut o = 0;
        for a in items {
            if let A::L(n) = a {
                at.insert(*n, o);
            }
            o += len(a);
        }
        let (mut code, mut data) = (Vec::new(), Vec::new());
        for a in items {
            let here = code.len() as i64;
            match a {
                A::I(op, ops) => {
                    assert_eq!(2 + ops.len(), crate::script::len_of(*op as usize), "opcode {op}");
                    code.extend(op.to_le_bytes());
                    code.extend(ops);
                }
                A::Br(op, l) => {
                    code.extend(op.to_le_bytes());
                    code.extend(((at[l] as i64 - here - 2) as i32).to_le_bytes());
                }
                A::Sw(ls) => {
                    code.extend(158u16.to_le_bytes());
                    code.extend((ls.len() as u32).to_le_bytes());
                    code.extend((data.len() as u32).to_le_bytes());
                    for l in ls {
                        data.extend(((at[l] as i64 - here - 2) as i32).to_le_bytes());
                    }
                }
                A::L(_) => {}
            }
        }
        (code, data)
    }

    /// An uncoded program: its hash, code, data and the programs it imports (after itself).
    pub(crate) fn program(hash: u32, (code, data): (Vec<u8>, Vec<u8>), imports: &[u32]) -> Vec<u8> {
        let mut d = vec![0u8; 0x410 + code.len() + data.len()];
        d[0x10..0x14].copy_from_slice(&hash.to_le_bytes());
        d[0x1C..0x24].copy_from_slice(&0x5936_CAB2_EADB_CE67u64.to_le_bytes());
        let (c, dt, im) = (0x400, 0x400 + code.len(), 0x200);
        d[0xE8..0xF0].copy_from_slice(&(BASE + c as u64).to_le_bytes());
        d[0xF0..0xF8].copy_from_slice(&(BASE + dt as u64).to_le_bytes());
        d[0xF8..0xFC].copy_from_slice(&(code.len() as u32).to_le_bytes());
        d[0x144..0x148].copy_from_slice(&(1 + imports.len() as u32).to_le_bytes());
        d[0x148..0x150].copy_from_slice(&(BASE + im as u64).to_le_bytes());
        for (k, h) in std::iter::once(&hash).chain(imports).enumerate() {
            d[im + 24 * k + 8..im + 24 * k + 12].copy_from_slice(&h.to_le_bytes());
        }
        d[c..c + code.len()].copy_from_slice(&code);
        d[dt..dt + data.len()].copy_from_slice(&data);
        d
    }

    fn text(progs: &[(String, Vec<u8>)], name: &str) -> String {
        let natives: HashMap<u32, String> = [(0x1234, "NS::SET_THING".to_string())].into();
        Package::new(progs, &natives).unwrap().program(name, Some(0)).unwrap()
    }

    fn one(items: &[A]) -> String {
        text(&[("t.zscript".to_string(), program(1, asm(items), &[]))], "t")
    }

    const ENTER1: [u8; 1] = [0x10];

    #[test]
    fn constants_read_as_names_labels_or_floats() {
        let c = Consts { joaat: HashMap::from([(vicerpf_core::hash::joaat("jason"), "Jason".to_string())]), labels: HashMap::from([(0x1234_5678, "Easter Egg VH".to_string())]) };
        assert_eq!(konst(vicerpf_core::hash::joaat("jason") as i32, Some(&c)), "joaat(\"Jason\")");
        assert_eq!(konst(0x1234_5678, Some(&c)), "305419896 /* \"Easter Egg VH\" */");
        assert_eq!(konst(-1_082_130_432, Some(&c)), "-1.0f");
        assert_eq!(konst(1_127_481_344, None), "180.0f");
        assert_eq!(konst(20000, Some(&c)), "20000", "a small number stays a number");
        assert_eq!(konst(-1_292_674_011, Some(&c)), "-1292674011", "a hash nothing names stays the number");
    }

    #[test]
    fn names_of_your_own_replace_tokens() {
        let names: HashMap<(String, String), String> = [
            (("native".to_string(), "f_1bb42".to_string()), "speech_request_defaults".to_string()),
            (("gym".to_string(), "static_10".to_string()), "lifts".to_string()),
        ]
        .into();
        let t = "void f_1f81(arg0)\n    native.f_1bb42(t1);\n    static_10 = \"f_1bb42 static_10\";\n    gym.static_10 = 1;\n";
        assert_eq!(rename(t, "gym", &names), "void f_1f81(arg0)\n    native.speech_request_defaults(t1);\n    lifts = \"f_1bb42 static_10\";\n    gym.lifts = 1;\n");
        assert_eq!(rename(t, "native", &names), "void f_1f81(arg0)\n    native.speech_request_defaults(t1);\n    static_10 = \"f_1bb42 static_10\";\n    gym.lifts = 1;\n");
    }

    #[test]
    fn if_else_and_returns() {
        use A::*;
        let t = one(&[I(131, ENTER1.to_vec()), I(2, vec![]), Br(159, "else"), I(34, vec![]), I(145, vec![]), L("else"), I(35, vec![]), I(145, vec![])]);
        assert_eq!(t, "var f_0(arg0)  // +0x0\n{\n    if (arg0) {\n        return 1;\n    }\n    return 2;\n}\n\n");
    }

    #[test]
    fn a_loop_with_its_test_first() {
        use A::*;
        let t = one(&[
            I(131, vec![0x11]), I(33, vec![]), I(24, vec![]),
            L("top"), I(13, vec![]), I(2, vec![]), Br(179, "end"), I(260, vec![0]), Br(156, "top"),
            L("end"), I(13, vec![]), I(145, vec![]),
        ]);
        assert_eq!(t, "var f_0(arg0)  // +0x0\n{\n    local_0 = 0;\n    while (local_0 < arg0) {\n        local_0++;\n    }\n    return local_0;\n}\n\n");
    }

    #[test]
    fn a_switch() {
        use A::*;
        let t = one(&[
            I(131, ENTER1.to_vec()), I(2, vec![]), Sw(vec!["a", "b", "a"]), I(33, vec![]), I(145, vec![]),
            L("a"), I(45, vec![10]), I(145, vec![]), L("b"), I(45, vec![20]), I(145, vec![]),
        ]);
        assert!(t.contains("    switch (arg0) {\n    case 0:\n    case 2:\n        return 10;\n        break;\n    case 1:\n        return 20;\n        break;\n    default:\n        return 0;\n    }\n"), "{t}");
    }

    #[test]
    fn and_of_two_tests_and_a_native() {
        use A::*;
        // if (arg0 && arg1) SET_THING(arg0, 5); return;
        let t = one(&[
            I(131, vec![0x20]), I(2, vec![]), Br(159, "end"), I(3, vec![]), Br(159, "end"),
            I(2, vec![]), I(45, vec![5]), I(139, vec![0x34, 0x12, 0, 0, 2, 0]),
            L("end"), I(144, vec![]),
        ]);
        assert_eq!(t, "void f_0(arg0, arg1)  // +0x0\n{\n    if (arg0 && arg1) {\n        NS::SET_THING(arg0, 5);\n    }\n    return;\n}\n\n");
    }

    #[test]
    fn a_call_into_another_program_takes_its_signature() {
        use A::*;
        // b's f_0 takes 2 arguments and returns 1; a calls it and returns what it gives
        let b = program(2, asm(&[I(131, vec![0x20]), I(2, vec![]), I(3, vec![]), I(250, vec![]), I(145, vec![])]), &[]);
        let a = program(1, asm(&[I(131, ENTER1.to_vec()), I(2, vec![]), I(45, vec![7]), I(133, vec![1, 0, 0, 0, 0]), I(145, vec![])]), &[2]);
        let progs = [("x/a.zscript".to_string(), a), ("x/b.zscript".to_string(), b)];
        assert_eq!(text(&progs, "a"), "var f_0(arg0)  // +0x0\n{\n    return b.f_0(arg0, 7);\n}\n\n");
        assert_eq!(text(&progs, "b"), "var f_0(arg0, arg1)  // +0x0\n{\n    return arg0 + arg1;\n}\n\n");
    }

    /// Entries whose names differ only after the first dot are programs of their own: each is found by its own name,
    /// and a call says which one it goes to.
    #[test]
    fn programs_with_one_first_name_stay_apart() {
        use A::*;
        let gives = |hash, op| program(hash, asm(&[I(131, vec![0x00]), I(op, vec![]), I(145, vec![])]), &[]);
        let calls = |m| asm(&[I(131, vec![0x00]), I(133, vec![m, 0, 0, 0, 0]), I(145, vec![])]);
        let mut progs = vec![
            ("x/lib.zscript".to_string(), gives(1, 34)),
            ("x/lib.extra.zscript".to_string(), gives(2, 35)),
            ("x/one.zscript".to_string(), program(3, calls(1), &[1, 2])),
            ("x/two.zscript".to_string(), program(4, calls(2), &[1, 2])),
        ];
        for _ in 0..2 {
            for (name, value) in [("x/lib.zscript", 1), ("x/lib.extra.zscript", 2), ("lib", 1), ("lib.extra", 2), ("X\\LIB.EXTRA.ZSCRIPT", 2)] {
                assert_eq!(text(&progs, name), format!("var f_0()  // +0x0\n{{\n    return {value};\n}}\n\n"), "{name}");
            }
            assert!(text(&progs, "one").contains("return lib.f_0();"), "{}", text(&progs, "one"));
            assert!(text(&progs, "two").contains("return lib.extra.f_0();"), "{}", text(&progs, "two"));
            progs.reverse(); // whichever comes first
        }
        // one name in two folders: the file name alone is not enough
        let twice = [("x/lib.zscript".to_string(), gives(1, 34)), ("y/lib.zscript".to_string(), gives(2, 35))];
        assert!(text(&twice, "y/lib.zscript").contains("return 2;"));
        assert!(text(&twice, "lib_00000001").contains("return 1;"));
        let natives = HashMap::new();
        let why = Package::new(&twice, &natives).unwrap().program("lib", None).unwrap_err().to_string();
        assert_eq!(why, "lib names 2 of the package's script programs: give its whole name");
    }

    #[test]
    fn a_builtin_call_returns_its_value_or_stands_alone() {
        use A::*;
        // two 2-cell values compared by a builtin (4 cells in, 1 out): its value is returned, the values stay whole
        let t = one(&[I(131, vec![0x04]), I(20, vec![0, 2]), I(20, vec![2, 2]), I(138, vec![4, 21]), I(145, vec![])]);
        assert_eq!(t, "var f_0()  // +0x0\n{\n    return builtin21_m4(local_0, local_2);\n}\n\n");
        // a builtin that leaves the stack empty returns nothing: a statement
        let t = one(&[I(131, ENTER1.to_vec()), I(2, vec![]), I(138, vec![5, 6]), I(144, vec![])]);
        assert_eq!(t, "void f_0(arg0)  // +0x0\n{\n    builtin6_m5(arg0);\n    return;\n}\n\n");
    }

    #[test]
    fn a_function_with_an_unknown_effect_is_its_listing() {
        use A::*;
        // two builtin method calls: one function cannot tell both effects (one alone it solves from the return)
        let t = one(&[I(131, ENTER1.to_vec()), I(2, vec![]), I(138, vec![3, 4]), I(138, vec![5, 6]), I(145, vec![])]);
        assert!(t.starts_with("// f_0: +0x5 callbuiltin: no known stack effect; its listing:\n//         0  enter"), "{t}");
    }

    /// With VICERPF_GAME_DIR: every function of the story package decompiles or is a listing for a stack effect not
    /// known (the counts only go down), and a known function reads as it was checked against its listing: a binary
    /// search of 015c2a29d83811da (f_29ee), a static comparer made on first use.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_script_function_decompiles() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let a = ctx.archives(&dir).unwrap().into_iter().filter(|a| a.label.ends_with("6f50e302767e8a04.rpf")).find(|a| a.label.contains("story000_script")).unwrap();
        let progs = crate::convert::programs(&ctx, &a).unwrap();
        assert_eq!(progs.len(), 745);
        let natives = HashMap::new();
        let t = std::time::Instant::now();
        let pk = Package::new(&progs, &natives).unwrap();
        let solved = t.elapsed();
        let (n, done, gotos) = pk.counts();
        println!("{n} functions, {done} as code ({gotos} with a goto), {} as listings; solved {} shapes in {solved:?}", n - done, pk.solved.len());
        // why the listings are listings: the first words of each reason, its offset left out
        let mut why: BTreeMap<String, usize> = BTreeMap::new();
        for p in 0..pk.progs.len() {
            for f in 0..pk.funcs[p].len() {
                if let Err(e) = pk.function(p, f) {
                    let e = e.to_string();
                    let e = e.split_once(' ').filter(|x| x.0.starts_with("+0x")).map_or(e.as_str(), |x| x.1);
                    let k = e.split(['(', ':']).next().unwrap_or(e).trim().to_string();
                    *why.entry(k).or_default() += 1;
                }
            }
        }
        let mut why: Vec<_> = why.into_iter().collect();
        why.sort_by_key(|x| std::cmp::Reverse(x.1));
        for (w, c) in why.iter().take(12) {
            println!("{c:8}  {w}");
        }
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        for k in pk.solved.keys() {
            *kinds.entry(format!("{k:?}").split('(').next().unwrap().to_string()).or_default() += 1;
        }
        println!("solved by kind: {kinds:?}");
        assert!(n >= 569_893, "{n} functions");
        assert!(n - done <= 7_800, "{} listings", n - done);
        // the speech request's defaults (`native`, 48391b87), as read by hand for V35: +10 -1, +14 0xA7D938A5, +1C 4,
        // +20 2, the ped's 16 bytes at +24, +34 2, +38 2, +3C..3F 1 1 1 0, +40 0
        let native = &pk.names[pk.by_hash[&0x4839_1B87]];
        assert_eq!(pk.program(native, Some(0x1BB42)).unwrap(), "void f_1bb42(arg0)  // +0x1bb42
{
    arg0.f_8 = 0;
    initobj(&local_0, 4);
    arg0.f_c = local_0;
    arg0.f_10 = -1;
    arg0.f_14 = -1478936411;
    arg0.f_18 = 0;
    arg0.f_1c = 4;
    arg0.f_20 = 2;
    initobj(&arg0.f_24, 16);
    arg0.f_34 = 2;
    arg0.f_38 = 2;
    arg0.f_3c = 1;
    arg0.f_3e = 1;
    arg0.f_3d = 1;
    arg0.f_3f = 0;
    arg0.f_40 = 0;
    initobj(&arg0.f_44, 4);
    return;
}

");
        // a builtin's value in a condition (V47): an entity compared with a null one, 2 + 2 cells in and 1 out
        let headerdata = &pk.names[pk.by_hash[&0xB6CB_0CEB]];
        assert_eq!(pk.program(headerdata, Some(0xCC66D)).unwrap(), "var f_cc66d(arg0, arg1)  // +0xcc66d
{
    initobj(&local_0, 16);
    if (builtin21_m4(arg0, local_0)) {
        return 0;
    }
    return native_3c07510(arg0);
}

");
        let f = pk.program("015c2a29d83811da", Some(0x29ee)).unwrap();
        assert_eq!(f, "var f_29ee(arg0, arg1, arg2, arg3, arg4, arg5)  // +0x29ee
{
    if (!arg5) {
        local_0 = static_10;
        if (!local_0) {
            t1 = new T17();
            local_0 = t1;
            static_10 = local_0;
        }
        arg5 = local_0;
    }
    local_1 = arg2;
    local_2 = arg2 + arg3 - 1;
    while (true) {
        if (local_1 > local_2) {
            return ~local_1;
        }
        local_3 = local_1 + (local_2 - local_1 >> 1);
        local_4 = arg5->T22_v0(arg1[local_3], arg4);
        if (local_4) {
            if (local_4 < 0) {
                local_1 = local_3 + 1;
            } else {
                local_2 = local_3 - 1;
            }
            continue;
        }
        break;
    }
    return local_3;
}

");
    }

    /// With VICERPF_GAME_DIR: constants read as names (V48): with the user's name list, the executable's strings
    /// and the English text labels, discoverables f_2a429 names its characters and its floats, conciergeguesthelp shows a label's text, and the package's
    /// shares are printed (they only go up).
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn constants_read_as_names() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let a = ctx.archives(&dir).unwrap().into_iter().find(|a| a.label.ends_with("script_story000_master.rpf")).unwrap();
        let progs = crate::convert::programs(&ctx, &a).unwrap();
        let consts = crate::convert::script_consts(&ctx, &dir.join("game_scarlett_master.exe"));
        let natives = HashMap::new();
        let pk = Package::new(&progs, &natives).unwrap().with_consts(&consts);
        let f = pk.program("discoverables", Some(0x2a429)).unwrap();
        for want in ["joaat(\"Jason\")", "joaat(\"Lucia\")", "-1.0f, -1.0f", "180.0f"] {
            assert!(f.contains(want), "{want} in\n{f}");
        }
        let help = pk.program("conciergeguesthelp", None).unwrap();
        assert!(help.contains("1323359517 /* \"Interrupt\" */"), "a text label in conciergeguesthelp");
        let (mut named, mut labels, mut floats) = (0, 0, 0);
        for n in &pk.names {
            let t = pk.program(n, None).unwrap();
            named += t.matches("joaat(\"").count();
            labels += t.matches(" /* \"").count();
            floats += t.split(['(', ' ', ',', ')', ';']).filter(|w| w.len() > 1 && w.ends_with('f') && w[..w.len() - 1].parse::<f32>().is_ok()).count();
        }
        println!("constants: {named} joaat names, {labels} text labels, {floats} floats ({} names, {} labels in the dictionary)", consts.joaat.len(), consts.labels.len());
        assert!(named > 100_000 && labels > 10_000, "{named} {labels}");
    }
}
