//! Patch mods: `<entry>.patch.json`, a list of changes to one entry, applied in load order on top of what
//! the mods before did. Two mods can each add to one list, which a whole `.xml` of each cannot (the later
//! one wins). The changes:
//!
//! - `{"xpath": "...", "add": "<Item>...</Item>"}`: the XML put inside each element the path finds, last
//!   (in a PSO's sorted map, at its key's place);
//!   `replace` puts it in their place, `remove: true` takes them out, `set` changes their text. A path
//!   that ends in `/@name` names an attribute: `set` gives it a value, `remove` takes it out.
//! - `{"offset": 64, "find": "01 00", "replace": "02 00"}`: bytes of the entry, at that offset.
//! - `{"find": "...", "replace": "..."}`: text of a text entry, found exactly once (or `count` times).
//!
//! `set` takes `expect` too: the value or text it must find first.
//!
//! XPath works on the XML `convert` writes for PSIN files, PSO resources and RBF0 files, and on XML
//! files of the game. `"sha256"` (the entry's, as the patch was made against it) refuses the patch
//! when the entry has changed: after a game update, or under another mod's whole file. A byte or text
//! patch must have it.
//!
//! The XPath is a subset: `/a/b`, `//b`, `*`, and `[2]`, `[last()]`, `[@k]`, `[@k='v']`, `[k]` (a child),
//! `[k='v']` (a child's text) and `[text()='v']` on a step. A name or value matches the one in the XML, or its
//! joaat when the XML has a hash there (`_0x1234ABCD`), so a PSO's names can be written as `convert`
//! shows them with the executable's names.

use crate::pso::MapKey;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::path::Path;
use std::rc::Rc;
use vicerpf_core::hash::joaat;

pub const SUFFIX: &str = ".patch.json";

/// The entry a patch file is for: `a/global.patch.json` -> `a/global`.
pub fn stem(f: &str) -> Option<&str> {
    let n = f.len().checked_sub(SUFFIX.len())?;
    f.get(n..)?.eq_ignore_ascii_case(SUFFIX).then(|| &f[..n])
}

/// What is not changed is borrowed from the XML read: an entry of the game has hundreds of thousands of these.
#[derive(Clone, Debug)]
enum Node<'x> {
    El(El<'x>),
    Text(Cow<'x, str>),
    Comment(Cow<'x, str>),
}

#[derive(Clone, Debug, Default)]
struct El<'x> {
    name: Cow<'x, str>,
    attrs: Vec<(Cow<'x, str>, Cow<'x, str>)>,
    kids: Vec<Node<'x>>,
    /// a PSO map with items: how its keys are read (`mark_maps`)
    map: Option<Rc<MapKey>>,
    /// an item `append` put in a map
    added: bool,
}

/// `s` as the XML has it, or a copy of what its entities stand for.
fn lent<'x>(s: &roxmltree::StringStorage<'x>) -> Cow<'x, str> {
    match s {
        roxmltree::StringStorage::Borrowed(s) => Cow::Borrowed(s),
        roxmltree::StringStorage::Owned(s) => Cow::Owned(s.to_string()),
    }
}

impl<'x> El<'x> {
    fn read(n: roxmltree::Node<'_, 'x>) -> El<'x> {
        let text = |c: roxmltree::Node<'_, 'x>| c.text_storage().map(lent).unwrap_or_default();
        let kids = n
            .children()
            .filter_map(|c| {
                if c.is_element() {
                    Some(Node::El(El::read(c)))
                } else if c.is_text() {
                    Some(Node::Text(text(c)))
                } else if c.is_comment() {
                    Some(Node::Comment(text(c)))
                } else {
                    None
                }
            })
            .collect();
        El { name: n.tag_name().name().into(), attrs: n.attributes().map(|a| (a.name().into(), lent(a.value_storage()))).collect(), kids, ..El::default() }
    }

    /// With text of its own, for the XML a patch gives, which goes in an entry's.
    fn owned(self) -> El<'static> {
        let own = |s: Cow<'_, str>| -> Cow<'static, str> { Cow::Owned(s.into_owned()) };
        let kids = self.kids.into_iter().map(|k| match k {
            Node::El(e) => Node::El(e.owned()),
            Node::Text(t) => Node::Text(own(t)),
            Node::Comment(c) => Node::Comment(own(c)),
        });
        El { name: own(self.name), attrs: self.attrs.into_iter().map(|(k, v)| (own(k), own(v))).collect(), kids: kids.collect(), map: self.map, added: self.added }
    }

    /// The text as it is, the spaces around it too.
    fn whole(&self) -> String {
        self.kids.iter().filter_map(|k| if let Node::Text(t) = k { Some(&**t) } else { None }).collect()
    }

    fn text(&self) -> String {
        self.whole().trim().to_string()
    }

    fn elements(&self) -> impl Iterator<Item = &El<'x>> {
        self.kids.iter().filter_map(|k| if let Node::El(e) = k { Some(e) } else { None })
    }

    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|a| same(k, &a.0)).map(|a| &*a.1)
    }

    /// `mark`: with `new="1"` on the items `append` put in maps, as `Adds::Marked` has them.
    fn write(&self, mark: bool, out: &mut String) {
        out.push('<');
        out.push_str(&self.name);
        for (k, v) in &self.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            esc(v, true, out);
            out.push('"');
        }
        if mark && self.added && self.attr("new").is_none() {
            out.push_str(" new=\"1\"");
        }
        if self.kids.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for k in &self.kids {
            match k {
                Node::El(e) => e.write(mark, out),
                Node::Text(t) => esc(t, false, out),
                Node::Comment(c) => {
                    out.push_str("<!--");
                    out.push_str(c);
                    out.push_str("-->");
                }
            }
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }

    /// `new` put inside, last: before the whitespace that ends this element, each on a line of the
    /// indentation its last element has. In a map whose keys are in order (a sorted map must stay
    /// sorted), an item goes at its key's place instead, and a key the map has is refused, unless the
    /// map has a key more than once already. Gives what to tell about items whose place is not known.
    fn append(&mut self, new: &[El<'x>]) -> Result<Vec<String>> {
        let mut notes = Vec::new();
        for e in new {
            let mut e = e.clone();
            let mut before = None;
            if let Some(m) = &self.map {
                e.added = true;
                // an item that is taken out holds no place, and its key is free
                let items: Vec<(usize, &El)> = self.elements().enumerate().filter(|x| !x.1.deleted()).collect();
                let key = |e: &El| m.read(&e.key()?);
                match (items.iter().map(|x| key(x.1)).collect::<Option<Vec<i128>>>(), key(&e)) {
                    (Some(keys), Some(k)) => {
                        if let Some(n) = m.place(&keys, k) {
                            let repeats = (1..keys.len()).any(|i| keys[i] == keys[i - 1]);
                            ensure!(repeats || !keys.contains(&k), "<{}> has the key {} already: replace that item instead", self.name, e.key().unwrap_or_default());
                            before = items.get(n).map(|x| x.0);
                        }
                    }
                    _ => notes.push(format!("<{}>: the item with the key {:?} goes last, as the keys there do not tell its place", self.name, e.key().unwrap_or_default())),
                }
            }
            match before {
                Some(n) => {
                    let j = self.kids.iter().enumerate().filter(|(_, c)| matches!(c, Node::El(_))).nth(n).unwrap().0;
                    let indent = match j.checked_sub(1).map(|i| &self.kids[i]) {
                        Some(Node::Text(t)) if t.trim().is_empty() => Some(Node::Text(t.clone())),
                        _ => None,
                    };
                    self.kids.splice(j..j, std::iter::once(Node::El(e)).chain(indent));
                }
                None => self.push(e),
            }
        }
        Ok(notes)
    }

    /// `e` put inside, last.
    fn push(&mut self, e: El<'x>) {
        let tail = matches!(self.kids.last(), Some(Node::Text(t)) if t.trim().is_empty()).then(|| self.kids.pop().unwrap());
        let indent = self.kids.iter().rev().skip_while(|k| !matches!(k, Node::El(_))).nth(1).and_then(|k| if let Node::Text(t) = k { t.trim().is_empty().then(|| t.clone()) } else { None });
        if let Some(i) = indent {
            self.kids.push(Node::Text(i));
        }
        self.kids.push(Node::El(e));
        self.kids.extend(tail);
    }

    /// A map item's key as the XML has it: its first value.
    fn key(&self) -> Option<String> {
        self.elements().next().map(El::text)
    }

    fn deleted(&self) -> bool {
        matches!(self.attr("delete"), Some("1" | "true"))
    }

    /// The items `append` put in maps, as `Adds::Last` has them for the writer. Gives what to tell about those that
    /// are not at their key's place.
    fn settle(&mut self, notes: &mut Vec<String>) {
        if self.map.is_some() {
            let last = self.elements().filter(|e| !e.added).count();
            let out: Vec<usize> = self.elements().enumerate().filter(|(i, e)| e.added && *i < last).map(|x| x.0).collect();
            if !out.is_empty() {
                let (mut n, mut moved) = (0, Vec::new());
                self.kids.retain(|k| {
                    let Node::El(e) = k else { return true };
                    n += 1;
                    if e.added {
                        moved.push(e.clone());
                    }
                    !e.added
                });
                let keys: Vec<String> = moved.iter().filter_map(El::key).collect();
                notes.push(format!("<{}>: the items with these keys go last, not at their keys' places, where the file can not take them: {}", self.name, keys.join(", ")));
                moved.into_iter().for_each(|e| self.push(e));
            }
        }
        for k in &mut self.kids {
            if let Node::El(e) = k {
                e.settle(notes);
            }
        }
    }

    /// How many elements have `n`: the arrays and maps.
    fn lists(&self) -> usize {
        self.attrs.iter().any(|a| a.0 == "n") as usize + self.elements().map(El::lists).sum::<usize>()
    }

    /// Marks the elements that have `n` by `maps` (`pso::maps`), in order.
    fn mark_maps(&mut self, maps: &mut impl Iterator<Item = Option<Rc<MapKey>>>) {
        if self.attrs.iter().any(|a| a.0 == "n") {
            self.map = maps.next().flatten();
        }
        for k in &mut self.kids {
            if let Node::El(e) = k {
                e.mark_maps(maps);
            }
        }
    }
}

/// How the writer is given the items added to maps. It takes an array's added items to be the last ones, or those with
/// `new="1"`, and only when the array has more items than before.
#[derive(Clone, Copy)]
enum Adds {
    /// at their places, with `new="1"`
    Marked,
    /// at their places without it: for a map that lost as many items as it got
    Placed,
    /// after the others, as in builds before this one
    Last,
}

fn esc(s: &str, attr: bool, out: &mut String) {
    let mut from = 0;
    for (i, b) in s.bytes().enumerate() {
        let to = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' if attr => "&quot;",
            _ => continue,
        };
        out.push_str(&s[from..i]);
        out.push_str(to);
        from = i + 1;
    }
    out.push_str(&s[from..]);
}

/// The hash the XML has instead of a name or value.
fn hashed(xml: &str) -> Option<u32> {
    xml.strip_prefix("_0x").or_else(|| xml.strip_prefix("0x")).filter(|h| h.len() == 8).and_then(|h| u32::from_str_radix(h, 16).ok())
}

/// A name or value the patch gives against the XML's: the same, or the XML's is the joaat of it.
fn same(patch: &str, xml: &str) -> bool {
    patch == xml || hashed(xml).is_some_and(|h| joaat(patch) == h)
}

/// A name or value of a path, which is held against every element: its joaat is made once.
struct Want {
    text: String,
    joaat: u32,
}

impl Want {
    fn new(text: &str) -> Want {
        Want { text: text.to_string(), joaat: joaat(text) }
    }

    /// `same`
    fn is(&self, xml: &str) -> bool {
        self.text == xml || hashed(xml) == Some(self.joaat)
    }
}

/// An XML document: what comes before its root element (declaration, comments), the root under an
/// unnamed node (so a path's first step finds it as a child), and what comes after.
#[derive(Clone)]
struct Doc<'x> {
    head: &'x str,
    top: El<'x>,
    tail: &'x str,
    /// what `change` has to tell about the items it added
    notes: Vec<String>,
}

impl<'x> Doc<'x> {
    fn parse(xml: &'x str) -> Result<Doc<'x>> {
        let d = roxmltree::Document::parse(xml).context("reading the XML")?;
        let root = d.root_element();
        let r = root.range();
        Ok(Doc { head: &xml[..r.start], top: El { kids: vec![Node::El(El::read(root))], ..El::default() }, tail: &xml[r.end..], notes: Vec::new() })
    }

    fn write(&self) -> String {
        self.written(false)
    }

    /// `mark` as in `El::write`
    fn written(&self, mark: bool) -> String {
        let mut s = self.head.to_string();
        self.top.elements().next().unwrap().write(mark, &mut s);
        s + self.tail
    }

    fn at(&self, path: &[usize]) -> &El<'x> {
        path.iter().fold(&self.top, |e, &i| match &e.kids[i] {
            Node::El(k) => k,
            _ => unreachable!(),
        })
    }

    fn at_mut(&mut self, path: &[usize]) -> &mut El<'x> {
        path.iter().fold(&mut self.top, |e, &i| match &mut e.kids[i] {
            Node::El(k) => k,
            _ => unreachable!(),
        })
    }
}

/// The elements inside `fragment` (several may be given one after the other).
fn fragment(s: &str) -> Result<Vec<El<'static>>> {
    let wrapped = format!("<r>{s}</r>");
    let d = roxmltree::Document::parse(&wrapped).context("reading the XML to put in")?;
    let v: Vec<El> = d.root_element().children().filter(|c| c.is_element()).map(|c| El::read(c).owned()).collect();
    ensure!(!v.is_empty(), "no element in the XML to put in");
    Ok(v)
}

enum Pred {
    Pos(usize),
    Last,
    Attr(Want, Option<Want>),
    Has(Want),
    Child(Want, Want),
    Text(Want),
}

struct Step {
    deep: bool,
    name: Want,
    preds: Vec<Pred>,
}

fn unquote(s: &str) -> Option<String> {
    let s = s.trim();
    let q = s.chars().next().filter(|c| *c == '\'' || *c == '"')?;
    (s.len() >= 2 && s.ends_with(q)).then(|| s[1..s.len() - 1].to_string())
}

fn pred(p: &str) -> Result<Pred> {
    let p = p.trim();
    if let Ok(n) = p.parse::<usize>() {
        ensure!(n > 0, "[0]: positions count from 1");
        return Ok(Pred::Pos(n));
    }
    if p == "last()" {
        return Ok(Pred::Last);
    }
    let (k, v) = match p.split_once('=') {
        Some((k, v)) => (k.trim(), Some(unquote(v).with_context(|| format!("[{p}]: the value is not in quotes"))?)),
        None => (p, None),
    };
    Ok(match (k.strip_prefix('@'), v) {
        (Some(a), v) => Pred::Attr(Want::new(a), v.as_deref().map(Want::new)),
        (None, Some(v)) if k == "text()" => Pred::Text(Want::new(&v)),
        (None, v) if !k.is_empty() && !k.contains(['(', '[', '/', ' ', '\'', '"']) => match v {
            Some(v) => Pred::Child(Want::new(k), Want::new(&v)),
            None => Pred::Has(Want::new(k)),
        },
        _ => bail!("[{p}]: not a test this XPath has (a position, last(), @name, @name='v', name, name='v' or text()='v')"),
    })
}

/// The steps of `path`, and the attribute it ends in.
fn parse_path(path: &str) -> Result<(Vec<Step>, Option<String>)> {
    ensure!(path.starts_with('/'), "{path}: a path starts at the root, with / or //");
    let mut s = path;
    let mut steps = Vec::new();
    while !s.is_empty() {
        let deep = s.starts_with("//");
        s = &s[if deep { 2 } else { 1 }..];
        if let Some(a) = s.strip_prefix('@') {
            ensure!(!deep && !a.is_empty() && !a.contains(['/', '[']) && !steps.is_empty(), "{path}: an attribute (/@name) can only end the path");
            return Ok((steps, Some(a.to_string())));
        }
        let end = s.find(['[', '/']).unwrap_or(s.len());
        let name = &s[..end];
        ensure!(!name.is_empty(), "{path}: a step has no name (use * for any element)");
        s = &s[end..];
        let mut preds = Vec::new();
        while let Some(rest) = s.strip_prefix('[') {
            let mut quote = None;
            let close = rest
                .char_indices()
                .find(|&(_, c)| {
                    match (quote, c) {
                        (None, '\'' | '"') => quote = Some(c),
                        (Some(q), _) if c == q => quote = None,
                        (None, ']') => return true,
                        _ => {}
                    }
                    false
                })
                .map(|x| x.0)
                .with_context(|| format!("{path}: a [ is not closed"))?;
            preds.push(pred(&rest[..close])?);
            s = &rest[close + 1..];
        }
        ensure!(s.is_empty() || s.starts_with('/'), "{path}: {s} is not a step");
        steps.push(Step { deep, name: Want::new(name), preds });
    }
    Ok((steps, None))
}

/// What `s` finds inside `e` (and with `//` inside each element under it), as paths of child indices from the top; `p` is
/// the path of `e`. A path is only made for an element that is found.
fn find<'a, 'x>(e: &'a El<'x>, p: &mut Vec<usize>, s: &Step, out: &mut Vec<(Vec<usize>, &'a El<'x>)>) {
    let kids = || e.kids.iter().enumerate().filter_map(|(i, k)| if let Node::El(k) = k { Some((i, k)) } else { None });
    let mut cand: Vec<(usize, &El)> = kids().filter(|(_, k)| s.name.text == "*" || s.name.is(&k.name)).collect();
    for pr in &s.preds {
        match pr {
            Pred::Pos(n) => cand = cand.get(n - 1).copied().into_iter().collect(),
            Pred::Last => cand = cand.last().copied().into_iter().collect(),
            Pred::Attr(k, v) => cand.retain(|(_, e)| e.attrs.iter().find(|a| k.is(&a.0)).is_some_and(|a| v.as_ref().is_none_or(|v| v.is(&a.1)))),
            Pred::Has(k) => cand.retain(|(_, e)| e.elements().any(|e| k.is(&e.name))),
            Pred::Child(k, v) => cand.retain(|(_, e)| e.elements().any(|e| k.is(&e.name) && v.is(&e.text()))),
            Pred::Text(v) => cand.retain(|(_, e)| v.is(&e.text())),
        }
    }
    out.extend(cand.into_iter().map(|(i, k)| ([&p[..], &[i]].concat(), k)));
    if s.deep {
        for (i, k) in kids() {
            p.push(i);
            find(k, p, s, out);
            p.pop();
        }
    }
}

/// The elements `steps` find, in document order, as paths of child indices from the top.
fn select(doc: &Doc, steps: &[Step]) -> Vec<Vec<usize>> {
    let mut ctx = vec![(Vec::new(), &doc.top)];
    for s in steps {
        let mut next = Vec::new();
        for (p, e) in &ctx {
            find(e, &mut p.clone(), s, &mut next);
        }
        next.sort_by(|a, b| a.0.cmp(&b.0));
        next.dedup_by(|a, b| a.0 == b.0);
        ctx = next;
    }
    ctx.into_iter().map(|x| x.0).collect()
}

/// Whether `path` finds something in `xml`.
pub fn finds(xml: &str, path: &str) -> Result<bool> {
    Ok(!select(&Doc::parse(xml)?, &parse_path(path)?.0).is_empty())
}

/// One XPath change to `doc`; `count`: a PSO array's `n` follows the items it holds.
fn change(doc: &mut Doc, op: &Value, count: bool) -> Result<()> {
    let path = op["xpath"].as_str().context("xpath is not text")?;
    let (steps, attr) = parse_path(path)?;
    let found = select(doc, &steps);
    ensure!(!found.is_empty(), "{path} finds nothing in the entry");
    let what: Vec<&str> = ["add", "replace", "remove", "set"].into_iter().filter(|k| !op[*k].is_null()).collect();
    ensure!(what.len() == 1, "{path}: give one of add, replace, remove and set");
    let text = |k: &str| op[k].as_str().with_context(|| format!("{k} is not text"));
    let recount = |e: &mut El| {
        if count && e.attr("n").is_some() {
            let n = e.elements().count().to_string();
            e.attrs.iter_mut().find(|a| a.0 == "n").unwrap().1 = n.into();
        }
    };
    ensure!(op["expect"].is_null() || op["expect"].is_string(), "{path}: expect is not text: put it in quotes");
    if let Some(a) = attr {
        for p in found {
            let e = doc.at_mut(&p);
            match what[0] {
                "set" => match e.attrs.iter_mut().find(|x| same(&a, &x.0)) {
                    Some(x) => {
                        ensure!(op["expect"].as_str().is_none_or(|w| w == x.1), "{path}: the value is {:?}, not the {:?} the patch expects", x.1, op["expect"].as_str().unwrap_or_default());
                        x.1 = text("set")?.to_string().into()
                    }
                    None => {
                        ensure!(op["expect"].is_null(), "{path}: <{}> has no attribute {a}, and the patch expects one", e.name);
                        e.attrs.push((a.clone().into(), text("set")?.to_string().into()))
                    }
                },
                "remove" => {
                    let n = e.attrs.len();
                    e.attrs.retain(|x| !same(&a, &x.0));
                    ensure!(e.attrs.len() < n, "{path}: <{}> has no attribute {a}", e.name);
                }
                w => bail!("{path}: an attribute takes set or remove, not {w}"),
            }
        }
        return Ok(());
    }
    // the last first: a change does not move what is before it
    for p in found.into_iter().rev() {
        let (parent, i) = p.split_at(p.len() - 1);
        match what[0] {
            "add" => {
                let e = doc.at_mut(&p);
                let notes = e.append(&fragment(text("add")?)?)?;
                recount(e);
                doc.notes.extend(notes);
            }
            "replace" => {
                ensure!(!parent.is_empty(), "{path}: the root element cannot be replaced");
                let mut new = fragment(text("replace")?)?;
                let added = doc.at(&p).added;
                new.iter_mut().for_each(|e| e.added = added);
                let e = doc.at_mut(parent);
                drop(e.kids.splice(i[0]..=i[0], new.into_iter().map(Node::El)));
                recount(e);
            }
            "remove" => {
                ensure!(op["remove"] == Value::Bool(true), "{path}: remove takes true");
                ensure!(!parent.is_empty(), "{path}: the root element cannot be removed");
                let e = doc.at_mut(parent);
                e.kids.remove(i[0]);
                // and the line it was on
                if i[0] > 0 && matches!(&e.kids[i[0] - 1], Node::Text(t) if t.trim().is_empty()) {
                    e.kids.remove(i[0] - 1);
                }
                recount(e);
            }
            _ => {
                let e = doc.at_mut(&p);
                ensure!(e.elements().next().is_none(), "{path}: <{}> holds elements, so set cannot change its text; use replace", e.name);
                ensure!(op["expect"].as_str().is_none_or(|w| w == e.text() || w == e.whole()), "{path}: the text is {:?}, not the {:?} the patch expects", e.whole(), op["expect"].as_str().unwrap_or_default());
                e.kids = vec![Node::Text(text("set")?.to_string().into())];
            }
        }
    }
    Ok(())
}

/// Whether `op` was made for `doc`, an entry as an earlier build showed it: it puts in or expects the hex of a value
/// that has `hex="1"` there.
fn for_older(doc: &Doc, op: &Value) -> bool {
    let is = |k: &str, f: fn(&str) -> bool| op[k].as_str().is_some_and(f);
    let marked = |s: &str| s.contains("hex=\"1\"") || s.contains("hex='1'");
    let digits = |s: &str| s.trim().len() >= 8 && s.trim().len() % 2 == 0 && s.trim().bytes().all(|b| b.is_ascii_hexdigit());
    is("add", marked) || is("replace", marked) || (is("set", digits) || is("expect", digits)) && op["xpath"].as_str().and_then(|p| parse_path(p).ok()).is_some_and(|(steps, _)| {
        let found = select(doc, &steps);
        !found.is_empty() && found.iter().all(|p| doc.at(p).attr("hex") == Some("1"))
    })
}

/// The lists that the XML takes an item out of or puts one in at its place, each as the names from the root down to it.
fn moved(xml: &str) -> Vec<Vec<String>> {
    let Ok(d) = roxmltree::Document::parse(xml) else { return Vec::new() };
    let mut lists: Vec<Vec<String>> = Vec::new();
    for n in d.descendants().filter(|n| ["delete", "new"].iter().any(|a| matches!(n.attribute(*a), Some("1" | "true")))) {
        let mut names: Vec<String> = n.ancestors().skip(1).filter(|a| a.is_element()).map(|a| a.tag_name().name().to_string()).collect();
        names.reverse();
        if !lists.contains(&names) {
            lists.push(names);
        }
    }
    lists
}

/// Whether the path of `op` certainly does not go through `list` (of `moved`): they part at a name. Not certain, so
/// false: a `//`, a test that is no number, and a path to the list itself or to what holds it.
fn apart(op: &Value, list: &[String]) -> bool {
    // a name and its hash are one name, whichever of the two has which
    let hash = |n: &str| n.strip_prefix("_0x").or_else(|| n.strip_prefix("0x")).filter(|h| h.len() == 8).and_then(|h| u32::from_str_radix(h, 16).ok()).unwrap_or_else(|| joaat(n));
    op["xpath"].as_str().and_then(|p| parse_path(p).ok()).is_some_and(|(steps, _)| {
        steps.iter().all(|s| !s.deep && s.preds.iter().all(|p| matches!(p, Pred::Pos(_)))) && steps.iter().zip(list).any(|(s, n)| s.name.text != "*" && hash(&s.name.text) != hash(n))
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Form {
    Pso,
    Rbf,
    Text,
}

fn hexbytes(s: &str) -> Result<Vec<u8>> {
    let h: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    ensure!(h.is_ascii() && h.len() % 2 == 0, "{s}: not hex bytes");
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).with_context(|| format!("{s}: not hex bytes"))).collect()
}

/// `f` as a closure whose `Doc` borrows from the XML it is given.
fn lends<F: for<'x> Fn(&'x str, std::ops::Range<usize>, Option<(&[u8], u64)>) -> Result<Doc<'x>>>(f: F) -> F {
    f
}

/// `bytes` (the entry `name`, `virt` bytes of it virtual) with the patch file `file` applied; `original` is
/// what its `sha256` is checked against: the game's entry, or the whole file of a mod that replaces it.
/// Gives the bytes and their virtual size.
pub fn apply(file: &Path, original: &[u8], mut bytes: Vec<u8>, mut virt: u64, name: &str) -> Result<(Vec<u8>, u64)> {
    let text = crate::unconvert::utf8(&std::fs::read(file).with_context(|| format!("reading {}", file.display()))?, file)?;
    let p: Value = serde_json::from_str(&text).with_context(|| format!("reading {}", file.display()))?;
    let ops = p["patches"].as_array().with_context(|| format!("{}: no \"patches\" list", file.display()))?;
    let have: String = Sha256::digest(original).iter().map(|b| format!("{b:02x}")).collect();
    match p["sha256"].as_str() {
        Some(w) if !w.eq_ignore_ascii_case(&have) => bail!(
            "{}: made for a {name} whose SHA-256 is {w}, but this one's is {have}: the game was updated, or another mod's whole file replaces it. Make the patch again against it",
            file.display()
        ),
        None if ops.iter().any(|o| o["xpath"].is_null()) => bail!("{}: a byte or text patch needs the SHA-256 of the entry it was made for; this {name}'s is {have} (\"sha256\": \"{have}\")", file.display()),
        _ => {}
    }
    let mut i = 0;
    while i < ops.len() {
        let at = |i: usize| format!("{}: patch {}", file.display(), i + 1);
        let op = &ops[i];
        if !op["xpath"].is_null() {
            // a run of XPath changes: the entry as XML once, all of them, and back
            let form = if bytes.starts_with(b"PSIN") || crate::convert::pso_resource(&bytes) {
                Form::Pso
            } else if bytes.starts_with(crate::rbf::MAGIC) {
                Form::Rbf
            } else if crate::texttable::is_table(&bytes) {
                bail!("{}: {name} is a text table: its labels change through {name}.json, whose edits merge with other mods'", at(i))
            } else if std::str::from_utf8(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).is_ok_and(|s| s.trim_start().starts_with('<')) {
                Form::Text
            } else {
                bail!("{}: {name} is not XML, nor a PSIN, PSO or RBF0 file that converts to it: only byte patches apply to it", at(i))
            };
            let bom = form == Form::Text && bytes.starts_with(b"\xEF\xBB\xBF");
            let run = &ops[i..i + ops[i..].iter().take_while(|o| !o["xpath"].is_null()).count()];
            // `xml`, which shows the PSO `pso` (its bytes and virtual size), with the changes `part` of the run
            let changed = lends(|xml, part, pso| {
                let mut doc = Doc::parse(xml).with_context(|| at(i))?;
                if let Some((d, virt)) = pso.filter(|_| run[part.clone()].iter().any(|o| !o["add"].is_null())) {
                    doc.top.mark_maps(&mut crate::pso::maps(d, virt, doc.top.lists()).into_iter());
                }
                for (k, op) in run.iter().enumerate().take(part.end).skip(part.start) {
                    change(&mut doc, op, form == Form::Pso).with_context(|| at(i + k))?;
                }
                Ok(doc)
            });
            let shown = |d: &[u8], virt: u64| crate::pso::to_xml(d, virt, &crate::psin::Dict(&|_: u32| None))?.with_context(|| format!("{}: {name}'s data does not convert to XML", at(i)));
            let xml = match form {
                Form::Pso => shown(&bytes, virt)?,
                Form::Rbf => crate::rbf::to_xml(&bytes).with_context(|| at(i))?,
                Form::Text => String::from_utf8_lossy(&bytes[if bom { 3 } else { 0 }..]).into_owned(),
            };
            let new = match form {
                Form::Pso => {
                    // the new bytes, and the lists that lost or got items where the patch itself says so (`moved`). The changes
                    // are made once, so a path finds the same item whichever way the writer then takes the added ones.
                    // Only a run with changes after `part` asks for the lists
                    let put = |d: &[u8], virt: u64, xml: &str, part: std::ops::Range<usize>| -> Result<(Vec<u8>, Vec<Vec<String>>)> {
                        let more = part.end < run.len();
                        let doc = changed(xml, part, Some((d, virt)))?;
                        let (mut tried, mut last) = (Vec::new(), None);
                        for adds in [Adds::Marked, Adds::Placed, Adds::Last] {
                            let mut notes = doc.notes.clone();
                            let x = match adds {
                                Adds::Marked => doc.written(true),
                                Adds::Placed => doc.write(),
                                Adds::Last => {
                                    let mut doc = doc.clone();
                                    doc.top.settle(&mut notes);
                                    doc.write()
                                }
                            };
                            if tried.contains(&x) {
                                continue;
                            }
                            match crate::pso::apply(d, virt, &x) {
                                Ok(new) => {
                                    notes.iter().for_each(|n| eprintln!("note: {}: {n}", file.display()));
                                    return Ok((new, if more { moved(&doc.write()) } else { Vec::new() }));
                                }
                                Err(e) => last = Some(e),
                            }
                            tried.push(x);
                        }
                        Err(last.unwrap()).with_context(|| format!("{}: the changed XML", file.display()))
                    };
                    // the entry as earlier builds showed it, where that is not as `xml`
                    let before = |d: &[u8], virt: u64, xml: &str| -> Vec<String> { (1..=3).filter_map(|b| crate::pso::to_xml_before(d, virt, b).ok().flatten()).filter(|x| x != xml).collect() };
                    put(&bytes, virt, &xml, 0..run.len()).map(|x| x.0).or_else(|e| {
                        // a change made with an earlier build may name what that build showed as hex. Only those changes are
                        // made in that form, as another one's path can find something else there
                        let forms = before(&bytes, virt, &xml);
                        let old: Vec<bool> = {
                            let docs: Vec<Doc> = forms.iter().filter_map(|x| Doc::parse(x).ok()).collect();
                            run.iter().map(|op| docs.iter().any(|doc| for_older(doc, op))).collect()
                        };
                        if !old.contains(&true) || e.downcast_ref::<crate::pso::FifteenInPlace>().is_some() {
                            return Err(e);
                        }
                        let (mut d, mut v, mut from) = (bytes.clone(), virt, 0);
                        for part in old.chunk_by(|a, b| a == b) {
                            let r = from..from + part.len();
                            let xml = shown(&d, v)?;
                            let step = |x: &str| put(&d, v, x, r.clone());
                            let (new, lists) = step(&xml).or_else(|e: anyhow::Error| {
                                let forms = if part[0] { before(&d, v, &xml) } else { Vec::new() };
                                forms.iter().filter(|x| Doc::parse(x).is_ok_and(|doc| run[r.clone()].iter().all(|op| for_older(&doc, op)))).find_map(|x| step(x).ok()).ok_or(e)
                            })?;
                            // the entry is read again for the next part, where an item taken out is gone and a new pair of a
                            // map is at its key's place: `Item[2]` would be another item than the patch means.
                            // A later path that stays out of that list finds what it means
                            if let Some(k) = run[r.end..].iter().position(|op| lists.iter().any(|l| !apart(op, l))) {
                                let hex = i + old.iter().position(|&o| o).unwrap() + 1;
                                return Err(e.context(format!(
                                    "{}: the patches up to {} take an item out (delete=\"1\") or put one in (new=\"1\") of a list that patch {} goes through, or may go through, and patch {hex} gives a value as the hex an earlier build showed. Both in one file could change the wrong items. Write patch {hex} for the entry as `vicerpf convert` shows it now, as text and not hex",
                                    file.display(),
                                    i + r.end,
                                    i + r.end + k + 1
                                )));
                            }
                            if v > 0 {
                                v = (v + new.len() as u64).saturating_sub(d.len() as u64);
                            }
                            (d, from) = (new, r.end);
                        }
                        Ok(d)
                    })?
                }
                Form::Rbf => crate::rbf::apply(&changed(&xml, 0..run.len(), None)?.write()).with_context(|| format!("{}: the changed XML", file.display()))?,
                Form::Text => [if bom { &b"\xEF\xBB\xBF"[..] } else { b"" }, changed(&xml, 0..run.len(), None)?.write().as_bytes()].concat(),
            };
            i += run.len();
            // a PSO resource keeps its physical block: what it grows by is virtual
            if virt > 0 {
                virt = (virt + new.len() as u64).saturating_sub(bytes.len() as u64);
            }
            bytes = new;
            continue;
        }
        let find = op["find"].as_str().with_context(|| format!("{}: give xpath, or find and replace", at(i)))?;
        let repl = op["replace"].as_str().with_context(|| format!("{}: replace is not text", at(i)))?;
        if let Some(off) = op.get("offset") {
            let off = off.as_u64().with_context(|| format!("{}: offset is not a number", at(i)))? as usize;
            let (f, r) = (hexbytes(find).with_context(|| at(i))?, hexbytes(repl).with_context(|| at(i))?);
            ensure!(f.len() == r.len(), "{}: find and replace are of different lengths ({} and {} bytes)", at(i), f.len(), r.len());
            let got = bytes.get(off..off + f.len()).with_context(|| format!("{}: offset {off} is past the end of {name} ({} bytes)", at(i), bytes.len()))?;
            ensure!(got == f, "{}: the bytes at offset {off} are {}, not {find}", at(i), got.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "));
            bytes[off..off + f.len()].copy_from_slice(&r);
        } else {
            let s = std::str::from_utf8(&bytes).map_err(|_| anyhow::anyhow!("{}: {name} is not text: give an offset and hex bytes", at(i)))?;
            let want = op.get("count").map_or(Some(1), Value::as_u64).with_context(|| format!("{}: count is not a number", at(i)))? as usize;
            let n = s.matches(find).count();
            ensure!(n == want, "{}: {find:?} is in {name} {n} times; it must be there {want}", at(i));
            bytes = s.replace(find, repl).into_bytes();
        }
        i += 1;
    }
    Ok((bytes, virt))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "<?xml version=\"1.0\"?>\n<!-- a list -->\n<root>\n  <List n=\"1\">\n    <Item type=\"A\"><Name>one</Name></Item>\n  </List>\n  <Other k=\"v\">x</Other>\n</root>\n";

    fn patch(dir: &Path, n: &str, v: Value) -> std::path::PathBuf {
        let p = dir.join(format!("{n}{SUFFIX}"));
        std::fs::write(&p, v.to_string()).unwrap();
        p
    }

    fn tmp(n: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("vicerpf-patch-{n}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Two mods each add an item to one list: both are there, after the game's own, with `n` counting
    /// them for a PSO; the rest of the file is as it was.
    #[test]
    fn two_patches_add_to_one_list() {
        let d = tmp("list");
        let a = patch(&d, "a", serde_json::json!({"patches": [{"xpath": "/root/List", "add": "<Item type=\"A\"><Name>two</Name></Item>"}]}));
        let b = patch(&d, "b", serde_json::json!({"patches": [{"xpath": "//List[Item/Name='one']", "add": "<Item type=\"A\"><Name>three</Name></Item>"}]}));
        let b2 = patch(&d, "b2", serde_json::json!({"patches": [{"xpath": "//List[Item]", "add": "<Item type=\"A\"><Name>three</Name></Item>"}]}));
        assert!(format!("{:#}", apply(&b, LIST.as_bytes(), LIST.as_bytes().to_vec(), 0, "x").unwrap_err()).contains("[Item/Name='one']"), "a child path in a test is refused");
        let (once, _) = apply(&a, LIST.as_bytes(), LIST.as_bytes().to_vec(), 0, "x").unwrap();
        let (twice, _) = apply(&b2, LIST.as_bytes(), once, 0, "x").unwrap();
        let s = String::from_utf8(twice).unwrap();
        assert_eq!(
            s,
            "<?xml version=\"1.0\"?>\n<!-- a list -->\n<root>\n  <List n=\"1\">\n    <Item type=\"A\"><Name>one</Name></Item>\n    <Item type=\"A\"><Name>two</Name></Item>\n    <Item type=\"A\"><Name>three</Name></Item>\n  </List>\n  <Other k=\"v\">x</Other>\n</root>\n"
        );
        // with `n` kept (a PSO array)
        let mut doc = Doc::parse(LIST).unwrap();
        change(&mut doc, &serde_json::json!({"xpath": "/root/List", "add": "<Item/><Item/>"}), true).unwrap();
        assert!(doc.write().contains("<List n=\"3\">"));
        change(&mut doc, &serde_json::json!({"xpath": "/root/List/Item[1]", "remove": true}), true).unwrap();
        assert!(doc.write().contains("<List n=\"2\">\n    <Item/>\n    <Item/>\n  </List>"), "{}", doc.write());
        let _ = std::fs::remove_dir_all(d);
    }

    /// Patches made for the XML that showed a text, and a list of it, as hex still set them.
    #[test]
    fn a_patch_of_text_as_hex() {
        let d = tmp("texthex");
        let data = crate::pso::tests::texts();
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let shown = |d: &[u8]| crate::pso::to_xml(d, 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap();
        let mut i = 0;
        let mut run = |patches: Value| {
            i += 1;
            let p = patch(&d, &format!("p{i}"), serde_json::json!({ "patches": patches }));
            apply(&p, &data, data.clone(), 0, "cars.zmt").map(|r| r.0)
        };
        let (one, three) = (hex(&crate::pso::tests::short("vrcar1")), "03000000030000000100000000000000");
        let e = run(serde_json::json!([{ "xpath": "/*/_0x00000061", "set": one }])).unwrap();
        assert_eq!(shown(&e), shown(&data).replacen(">base_game/vehicleinfo<", ">vrcar1<", 1));
        let e = run(serde_json::json!([{ "xpath": "/*/_0xBDA5F9F5", "set": three, "expect": "04000000040000000100000000000000" }])).unwrap();
        assert_eq!(shown(&e), shown(&data).replace("n=\"4\"", "n=\"3\"").replace("    <Item></Item>\n", ""));
        // as text now, and an error that is the one of the XML this build shows
        let e = run(serde_json::json!([{ "xpath": "/*/_0x00000061", "set": "vrcar1", "expect": "base_game/vehicleinfo" }])).unwrap();
        assert_eq!(shown(&e), shown(&data).replacen(">base_game/vehicleinfo<", ">vrcar1<", 1));
        assert!(format!("{:#}", run(serde_json::json!([{ "xpath": "/*/Nope", "remove": true }])).unwrap_err()).contains("finds nothing"));
        // hex of the 24 bytes that 0.9.9 showed
        let data = crate::pso::tests::wide();
        let old = format!("{}{}", hex(&crate::pso::tests::far(2, 0, 21)), "0".repeat(16));
        assert!(crate::pso::tests::WIDE_099.contains(&old));
        let p = patch(&d, "wide", serde_json::json!({ "patches": [{ "xpath": "/*/_0x00000061", "set": format!("{one}{}", "0".repeat(16)), "expect": old }] }));
        assert_eq!(shown(&apply(&p, &data, data.clone(), 0, "cars.zmt").unwrap().0), shown(&data).replacen(">base_game/vehicleinfo<", ">vrcar1<", 1));
        let _ = std::fs::remove_dir_all(d);
    }

    /// The hex of 15 characters in place is refused with that reason only, also beside a patch that puts an item in.
    #[test]
    fn hex_of_15_characters_is_refused_with_its_reason() {
        let d = tmp("hex15");
        let data = crate::pso::tests::text_and_items();
        let hex = format!("{}8f", "%ROOT%/pack/sq/".bytes().map(|b| format!("{b:02x}")).collect::<String>());
        let set = serde_json::json!({ "xpath": "/*/_0xBDA5F9F5/Item", "replace": format!("<Item hex=\"1\">{hex}</Item>") });
        let delete = serde_json::json!({ "xpath": "/*/_0x0000004C/Item[1]/@delete", "set": "1" });
        let five = serde_json::json!({ "xpath": "/*/_0x0000004C/Item[2]/_0x00000062", "set": "5" });
        for (n, patches) in [("one", vec![set.clone()]), ("three", vec![delete, set, five])] {
            let p = patch(&d, n, serde_json::json!({ "patches": patches }));
            let e = format!("{:#}", apply(&p, &data, data.clone(), 0, "cars.zmt").unwrap_err());
            assert!(e.contains("%ROOT%/pack/sq/") && e.contains("take hex=\"1\" away") && !e.contains("earlier build"), "{n}: {e}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    /// A reference (type 66) as text, as the hex of an earlier build, and one that was null.
    #[test]
    fn a_patch_of_a_pointed_text() {
        let d = tmp("pointed");
        let data = crate::pso::tests::named();
        let shown = |d: &[u8]| crate::pso::to_xml(d, 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap();
        let mut i = 0;
        let mut run = |patches: Value| {
            i += 1;
            let p = patch(&d, &format!("p{i}"), serde_json::json!({ "patches": patches }));
            apply(&p, &data, data.clone(), 0, "cars.zmt").map(|r| shown(&r.0))
        };
        let x = shown(&data);
        for t in ["r32", "averylongcar15x"] {
            let e = run(serde_json::json!([{ "xpath": "/*/_0x00000061", "set": t, "expect": "banshee" }])).unwrap();
            assert_eq!(e, x.replacen(">banshee<", &format!(">{t}<"), 1));
        }
        for expect in ["0200000000000000", "banshee"] {
            let e = run(serde_json::json!([{ "xpath": "/*/_0x00000061", "set": "0200800000000000", "expect": expect }])).unwrap();
            assert_eq!(e, x.replacen(">banshee<", ">car_b<", 1), "{expect}");
        }
        // without `expect`: null and the middle of a text are references too, and what points elsewhere is refused
        for t in ["0000000000000000", "0200100000000000"] {
            let e = run(serde_json::json!([{ "xpath": "/*/_0x00000061", "set": t }])).unwrap();
            assert_eq!(e, x.replacen(">banshee<", &format!(" hex=\"1\">{t}<"), 1));
        }
        for t in ["0100000000000000", "0900000000000000"] {
            let e = format!("{:#}", run(serde_json::json!([{ "xpath": "/*/_0x00000061", "set": t }])).unwrap_err());
            assert!(e.contains("_0x00000061") && e.contains("16 hex digits mean a reference"), "{e}");
        }
        let e = run(serde_json::json!([{ "xpath": "/*/_0x00000063/Item[3]", "replace": "<Item>r32</Item>" }, { "xpath": "/*/_0x00000063", "add": "<Item>car_c</Item>" }])).unwrap();
        assert_eq!(e, x.replace(" hex=\"1\">0200700000000000</Item>", ">r32</Item>\n    <Item>car_c</Item>").replace("n=\"3\"", "n=\"4\""));
        let _ = std::fs::remove_dir_all(d);
    }

    /// A patch that fails is not tried on the older form, where its path finds another list.
    #[test]
    fn a_failed_text_does_not_change_a_hash() {
        let d = tmp("nohash");
        let data = crate::pso::tests::text_and_hashes();
        let e = |v: Value| format!("{:#}", apply(&patch(&d, "p", serde_json::json!({ "patches": [v] })), &data, data.clone(), 0, "cars.zmt").unwrap_err());
        for t in ["vrcar1/vehicleinfo", "00112233445566778899"] {
            let e = e(serde_json::json!({ "xpath": "//Item[1]", "set": t }));
            assert!(e.contains("no block of characters"), "{e}");
        }
        // hex that is no text, in one value
        let e = e(serde_json::json!({ "xpath": "/*/_0xBDA5F9F5/Item", "replace": "<Item hex=\"1\">000102030405060708090a0b0c0d0ee8</Item>" }));
        assert!(e.contains("a text of 104 bytes"), "{e}");
        let _ = std::fs::remove_dir_all(d);
    }

    /// One change made for the older form does not take the others there.
    #[test]
    fn only_old_changes_use_the_older_form() {
        let d = tmp("mixed");
        let data = crate::pso::tests::text_and_hashes();
        let run = |v: Value| apply(&patch(&d, "p", serde_json::json!({ "patches": v })), &data, data.clone(), 0, "cars.zmt").map(|r| crate::pso::to_xml(&r.0, 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap());
        let list = "01000000010000000100000000000000";
        let hex = serde_json::json!({ "xpath": "/*/_0xBDA5F9F5", "set": list, "expect": list });
        let first = |t: &str| serde_json::json!({ "xpath": "//Item[1]", "set": t });
        for (v, n) in [(serde_json::json!([hex, first("vrcar1/vehicleinfo")]), 2), (serde_json::json!([first("vrcar1/vehicleinfo"), hex]), 1)] {
            let e = format!("{:#}", run(v).unwrap_err());
            assert!(e.contains("no block of characters"), "{n}: {e}");
        }
        let e = format!("{:#}", run(serde_json::json!([hex, first("vrcar1"), { "xpath": "/*/Nope", "remove": true }])).unwrap_err());
        assert!(e.contains("patch 3") && e.contains("finds nothing"), "{e}");
        let was = crate::pso::to_xml(&data, 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap();
        let hash = serde_json::json!({ "xpath": "/*/_0x00000062/Item", "set": "0x9ABCDEF0" });
        for v in [serde_json::json!([hex, first("vrcar1"), hash]), serde_json::json!([first("vrcar1"), hex, hash, hex])] {
            assert_eq!(run(v).unwrap(), was.replace("<Item>a<", "<Item>vrcar1<").replace("0x12345678", "0x9ABCDEF0"));
        }
        let _ = std::fs::remove_dir_all(d);
    }

    /// A change for the older form splits the run, and the entry is read again in between: an item taken out or put in
    /// before that would move the ones the later changes name.
    #[test]
    fn a_split_run_does_not_move_items() {
        let d = tmp("split");
        let data = crate::pso::tests::text_and_items();
        let run = |v: Value| apply(&patch(&d, "p", serde_json::json!({ "patches": v })), &data, data.clone(), 0, "cars.zmt").map(|r| crate::pso::to_xml(&r.0, 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap());
        let list = "01000000010000000100000000000000";
        let hex = serde_json::json!({ "xpath": "/*/_0xBDA5F9F5", "set": list, "expect": list });
        let text = serde_json::json!({ "xpath": "/*/_0xBDA5F9F5/Item", "set": "b" });
        let delete = serde_json::json!({ "xpath": "/*/_0x0000004C/Item[1]/@delete", "set": "1" });
        let five = serde_json::json!({ "xpath": "/*/_0x0000004C/Item[2]/_0x00000062", "set": "5" });
        let was = crate::pso::to_xml(&data, 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap();
        let item = |n: u32| format!("    <Item type=\"_0x000000A1\">\n      <_0x00000062>{n}</_0x00000062>\n    </Item>\n");
        assert!(was.contains(&[item(10), item(20), item(30)].concat()), "{was}");
        let want = was.replace(&[item(10), item(20)].concat(), &item(5)).replace("n=\"3\"", "n=\"2\"");
        // with the text as it is shown now, or with nothing after the one that takes an item out
        assert_eq!(run(serde_json::json!([delete, text, five])).unwrap(), want.replace("<Item>a<", "<Item>b<"));
        assert_eq!(run(serde_json::json!([hex, five, delete])).unwrap(), want);
        let new = |at: &str| serde_json::json!({ "xpath": "/*/_0x0000004C/Item[1]", "replace": format!("<Item new=\"1\" type=\"_0x000000A1\"><_0x00000062>1</_0x00000062></Item>{at}") });
        for (v, n) in [
            (serde_json::json!([delete, hex, five]), "patches up to 1 "),
            (serde_json::json!([hex, five, delete, hex, five]), "patches up to 3 "),
            (serde_json::json!([new(item(10).trim()), hex, five]), "patches up to 1 "),
        ] {
            let e = format!("{:#}", run(v).unwrap_err());
            assert!(e.contains(n) && e.contains("as text and not hex"), "{e}");
        }
        // the later changes are in another list
        let less = was.replace(&item(10), "").replace("n=\"3\"", "n=\"2\"");
        assert_eq!(run(serde_json::json!([delete, hex])).unwrap(), less);
        let b = serde_json::json!({ "xpath": "/*/_0xBDA5F9F5/Item[1]", "set": "b" });
        assert_eq!(run(serde_json::json!([delete, hex, b])).unwrap(), less.replace("<Item>a<", "<Item>b<"));
        // or it is not certain that they are: any depth, a test, what holds the list, the list itself
        for later in [
            serde_json::json!({ "xpath": "//_0x00000062", "set": "5" }),
            serde_json::json!({ "xpath": "/*/_0xBDA5F9F5[Item='a']/Item", "set": "b" }),
            serde_json::json!({ "xpath": "/*", "add": "<a/>" }),
            serde_json::json!({ "xpath": "/*/_0x0000004C", "add": "<Item type=\"_0x000000A1\"><_0x00000062>40</_0x00000062></Item>" }),
        ] {
            let e = format!("{:#}", run(serde_json::json!([delete, hex, later])).unwrap_err());
            assert!(e.contains("patches up to 1 ") && e.contains("that patch 3 goes through"), "{later}: {e}");
        }
        // an added item goes last, and moves none
        let add = serde_json::json!({ "xpath": "/*/_0x0000004C", "add": "<Item type=\"_0x000000A1\"><_0x00000062>40</_0x00000062></Item>" });
        let all = was.replace(&[item(20), item(30)].concat(), &[item(5), item(30), item(40)].concat()).replace("n=\"3\"", "n=\"4\"");
        assert_eq!(run(serde_json::json!([add, hex, five])).unwrap(), all);
        let _ = std::fs::remove_dir_all(d);
    }

    /// `expect` takes a text with the spaces around it, as it is shown, or without them.
    #[test]
    fn expect_with_outer_spaces() {
        let d = tmp("spaces");
        let data = crate::pso::tests::texts();
        let run = |data: &[u8], v: Value| apply(&patch(&d, "p", serde_json::json!({ "patches": [v] })), data, data.to_vec(), 0, "cars.zmt").map(|r| r.0);
        let spaced = run(&data, serde_json::json!({ "xpath": "/*/_0x00000061", "set": " two  cars " })).unwrap();
        for (expect, ok) in [(" two  cars ", true), ("two  cars", true), ("two cars", false), ("  two  cars ", false)] {
            let r = run(&spaced, serde_json::json!({ "xpath": "/*/_0x00000061", "set": "vrcar1", "expect": expect }));
            assert_eq!(r.is_ok(), ok, "{expect:?}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    /// replace, set, attributes, positions and hashed names.
    #[test]
    fn the_other_changes() {
        let mut doc = Doc::parse(LIST).unwrap();
        let mut c = |v: Value| change(&mut doc, &v, false);
        c(serde_json::json!({"xpath": "//Other/@k", "set": "w & \"q\""})).unwrap();
        c(serde_json::json!({"xpath": "//Other", "set": "<y>"})).unwrap();
        c(serde_json::json!({"xpath": "/root/List/Item[last()]/@type", "remove": true})).unwrap();
        c(serde_json::json!({"xpath": "/*/List/*[Name='one']", "replace": "<New/>"})).unwrap();
        assert!(c(serde_json::json!({"xpath": "/root/Nope", "remove": true})).unwrap_err().to_string().contains("finds nothing"));
        assert!(c(serde_json::json!({"xpath": "/root/Other", "add": "<a/>", "set": "b"})).is_err());
        assert!(c(serde_json::json!({"xpath": "/root/List", "set": "b"})).unwrap_err().to_string().contains("holds elements"));
        assert_eq!(doc.write(), "<?xml version=\"1.0\"?>\n<!-- a list -->\n<root>\n  <List n=\"1\">\n    <New/>\n  </List>\n  <Other k=\"w &amp; &quot;q&quot;\">&lt;y&gt;</Other>\n</root>\n");
        // a PSO's hashed names, by the names they are hashes of
        let h = format!("<_0x{:08X} type=\"_0x{:08X}\"><_0x{:08X}>1</_0x{:08X}></_0x{:08X}>", joaat("CThing"), joaat("CThing"), joaat("health"), joaat("health"), joaat("CThing"));
        let mut doc = Doc::parse(&h).unwrap();
        change(&mut doc, &serde_json::json!({"xpath": "/CThing[@type='CThing']/health", "set": "200"}), true).unwrap();
        assert!(doc.write().contains(">200<"));
        for bad in ["root", "/root[", "/root[@k=v]", "/root/@k/x", "/root[contains(a)]", "/root[0]"] {
            assert!(parse_path(bad).is_err(), "{bad}");
        }
    }

    /// An `expect` written as a number is refused, not passed over: the values in a file are text.
    #[test]
    fn an_expect_that_is_not_text_is_refused() {
        for path in ["//Other", "//Other/@k"] {
            let mut doc = Doc::parse(LIST).unwrap();
            let e = change(&mut doc, &serde_json::json!({"xpath": path, "expect": 10, "set": "20"}), false).unwrap_err().to_string();
            assert!(e.contains(path) && e.contains("put it in quotes"), "{e}");
            let e = change(&mut doc, &serde_json::json!({"xpath": path, "expect": "10", "set": "20"}), false).unwrap_err().to_string();
            assert!(e.contains("not the \"10\" the patch expects"), "{e}");
        }
    }

    /// A byte patch with a letter outside ASCII among its hex digits is refused.
    #[test]
    fn hex_with_another_letter_is_refused() {
        let d = tmp("hex");
        let orig = b"ABCD hello";
        let sum: String = Sha256::digest(orig).iter().map(|b| format!("{b:02x}")).collect();
        for (n, op) in [("f", serde_json::json!({"offset": 1, "find": "4\u{e9}1", "replace": "62 63"})), ("r", serde_json::json!({"offset": 1, "find": "42 43", "replace": "6\u{e9}2"}))] {
            let p = patch(&d, n, serde_json::json!({"sha256": sum, "patches": [op]}));
            let e = format!("{:#}", apply(&p, orig, orig.to_vec(), 0, "x").unwrap_err());
            assert!(e.contains("not hex bytes"), "{e}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    /// A patch whose original changed is refused with the reason; byte and text patches need the hash.
    #[test]
    fn a_changed_original_is_refused() {
        let d = tmp("guard");
        let orig = b"\x01\x02\x03\x04 hello";
        let sum: String = Sha256::digest(orig).iter().map(|b| format!("{b:02x}")).collect();
        let bytes = patch(&d, "bytes", serde_json::json!({"sha256": sum, "patches": [{"offset": 1, "find": "02 03", "replace": "AA BB"}, {"find": "hello", "replace": "world"}]}));
        assert!(apply(&bytes, orig, orig.to_vec(), 0, "x").unwrap_err().to_string().contains("not text"), "the bytes are not UTF-8");
        let orig = b"ABCD hello";
        let sum: String = Sha256::digest(orig).iter().map(|b| format!("{b:02x}")).collect();
        let bytes = patch(&d, "bytes", serde_json::json!({"sha256": sum, "patches": [{"offset": 1, "find": "42 43", "replace": "62 63"}, {"find": "hello", "replace": "world"}]}));
        assert_eq!(apply(&bytes, orig, orig.to_vec(), 0, "x").unwrap().0, b"AbcD world");
        let e = apply(&bytes, b"ABCD hullo", b"ABCD hullo".to_vec(), 0, "x.meta").unwrap_err().to_string();
        assert!(e.contains("made for a x.meta whose SHA-256 is") && e.contains("the game was updated"), "{e}");
        let unguarded = patch(&d, "u", serde_json::json!({"patches": [{"find": "hello", "replace": "world"}]}));
        assert!(apply(&unguarded, orig, orig.to_vec(), 0, "x").unwrap_err().to_string().contains(&format!("\"sha256\": \"{sum}\"")));
        let wrong = patch(&d, "w", serde_json::json!({"sha256": sum, "patches": [{"offset": 0, "find": "00", "replace": "01"}]}));
        assert!(apply(&wrong, orig, orig.to_vec(), 0, "x").unwrap_err().to_string().contains("are 41, not 00"));
        assert_eq!(stem("a/b/global.PATCH.json"), Some("a/b/global"));
        assert_eq!(stem("a/global.json"), None);
        let _ = std::fs::remove_dir_all(d);
    }

    /// Two patches add an item to the Brief tab's index list of the map screen (an RBF0 file), through
    /// unconvert as a mod install applies them (VICERPF_GAME_DIR).
    #[test]
    #[ignore]
    fn two_patches_add_to_a_game_list() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (a, e) = ctx.open(&format!("{}/data.rpf/data/ui/ui_content.rpf/map_scripted/screens/map_scripted_main.zmt", dir.display())).unwrap();
        let data = a.read(&ctx.exe, &e.unwrap()).unwrap();
        let d = tmp("game");
        let add = |n: &str, label: &str| {
            let item = format!("<Item type=\"UIText\"><Name>TXT_{n}</Name><Text>{label}</Text></Item>");
            patch(&d, n, serde_json::json!({"patches": [{"xpath": "//Item[Name='SP_Index']/Children", "add": item}]}))
        };
        let files = vec![(SUFFIX.to_string(), add("a", "PROG_WEAPONS")), (SUFFIX.to_string(), add("b", "PROG_VEHICLES"))];
        let out = crate::unconvert::entry(&[], &vicerpf_core::platform::XBOX_SERIES, &data, "map_scripted_main.zmt", 0, &files).unwrap();
        let x = crate::rbf::to_xml(&out).unwrap();
        let (i, j) = (x.find("<Name>TXT_a</Name>").unwrap(), x.find("<Name>TXT_b</Name>").unwrap());
        assert!(x.find("BRF_INDX_OBJ").unwrap() < i && i < j, "after the game's own items, in load order");
        assert_eq!(crate::rbf::to_xml(&data).unwrap().matches("<Item").count() + 2, x.matches("<Item").count());
        let _ = std::fs::remove_dir_all(d);
    }

    /// A patch adds a copy of an entity to a map file's entities (a PSO resource's array): the array is one
    /// longer, `n` says so, and the virtual block grows by the item (VICERPF_GAME_DIR).
    #[test]
    #[ignore]
    fn a_patch_adds_to_a_pso_array() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let path = "levels.rpf/levels/americas/map/environment/island_01/city/suburbs_south/ss_metadata.rpf/ss_07_hd_11_104_154.zmap";
        let (a, e) = ctx.open(&format!("{}/{path}", dir.display())).unwrap();
        let e = e.unwrap();
        let data = a.read(&ctx.exe, &e).unwrap();
        let xml = crate::pso::to_xml(&data, e.virt, &crate::psin::Dict(&|_: u32| None)).unwrap().unwrap();
        let doc = Doc::parse(&xml).unwrap();
        let (steps, _) = parse_path("/*/_0xCCAB9307/Item[1]").unwrap();
        let mut item = String::new();
        doc.at(&select(&doc, &steps)[0]).write(false, &mut item);
        let d = tmp("pso");
        let p = patch(&d, "a", serde_json::json!({"patches": [{"xpath": "/*/_0xCCAB9307", "add": item}]}));
        let out = crate::unconvert::entry(&[], &vicerpf_core::platform::XBOX_SERIES, &data, "ss_07_hd_11_104_154.zmap", e.virt, &[(SUFFIX.to_string(), p)]).unwrap();
        assert!(out.len() > data.len());
        let back = crate::pso::to_xml(&out, e.virt + (out.len() - data.len()) as u64, &crate::psin::Dict(&|_: u32| None)).unwrap().unwrap();
        assert!(xml.contains("<_0xCCAB9307 n=\"30\">") && back.contains("<_0xCCAB9307 n=\"31\">"));
        assert_eq!(back.matches(item.lines().nth(1).unwrap().trim()).count(), 2, "the copy is there beside the original");
        let _ = std::fs::remove_dir_all(d);
    }

    /// Each kind of path against a plain reading of what it means, on an XML with lists in lists and names as hashes.
    #[test]
    fn paths_find_the_same_as_a_plain_search() {
        let h = |t: &str| format!("_0x{:08X}", joaat(t));
        let item = |n: u32, name: &str, inner: &str| format!("<Item k=\"{}\"><{}>{name}</{}><Size>{}</Size>{inner}</Item>", n % 3, h("Name"), h("Name"), n % 4);
        let list = |from: u32, inner: &str| format!("<List n=\"5\">{}<!-- c --></List>", (from..from + 5).map(|n| item(n, if n % 2 == 0 { "one" } else { "0x5F1C1A2B" }, inner)).collect::<String>());
        let x = format!("<root><List>{}</List>{}<Other k=\"1\"> one </Other></root>", item(9, &h("two"), &list(0, &list(20, ""))), list(5, ""));
        let doc = Doc::parse(&x).unwrap();
        let mut all = Vec::new();
        fn every<'a, 'x>(e: &'a El<'x>, p: Vec<usize>, all: &mut Vec<(Vec<usize>, &'a El<'x>)>) {
            all.push((p.clone(), e));
            for (i, k) in e.kids.iter().enumerate() {
                if let Node::El(k) = k {
                    every(k, [&p[..], &[i]].concat(), all);
                }
            }
        }
        every(&doc.top, Vec::new(), &mut all);
        // the elements of `path`'s steps, each the slow way: every element of the document is tried under every one before
        let plain = |steps: &[(bool, &str, &dyn Fn(usize, usize, &El) -> bool)]| -> Vec<Vec<usize>> {
            let mut ctx = vec![Vec::new()];
            for (deep, name, test) in steps {
                let named = |e: &El| *name == "*" || same(name, &e.name);
                ctx = all
                    .iter()
                    .filter(|(p, e)| {
                        let Some((_, parent)) = p.split_last() else { return false };
                        let under = ctx.iter().any(|c: &Vec<usize>| if *deep { parent.starts_with(c) } else { parent == &c[..] });
                        let like: Vec<&Vec<usize>> = all.iter().filter(|(q, e)| q.split_last().is_some_and(|q| q.1 == parent) && named(e)).map(|a| &a.0).collect();
                        under && named(e) && test(like.iter().position(|q| *q == p).unwrap(), like.len(), e)
                    })
                    .map(|a| a.0.clone())
                    .collect();
            }
            ctx
        };
        let any = |_: usize, _: usize, _: &El| true;
        let child = |e: &El, k: &str, v: &str| e.elements().any(|c| same(k, &c.name) && same(v, &c.text()));
        let find = |p: &str| select(&doc, &parse_path(p).unwrap().0);
        let cases: [(&str, Vec<Vec<usize>>); 12] = [
            ("/root/List", plain(&[(false, "root", &any), (false, "List", &any)])),
            ("//Item", plain(&[(true, "Item", &any)])),
            ("//Item[2]", plain(&[(true, "Item", &|i, _, _| i == 1)])),
            ("//Item[last()]", plain(&[(true, "Item", &|i, n, _| i + 1 == n)])),
            ("//Item[@k]", plain(&[(true, "Item", &|_, _, e| e.attr("k").is_some())])),
            ("//Item[@k='1']", plain(&[(true, "Item", &|_, _, e| e.attr("k") == Some("1"))])),
            ("//Item[List]//Size", plain(&[(true, "Item", &|_, _, e| e.elements().any(|c| c.name == "List")), (true, "Size", &any)])),
            ("//Item[Name='one']/Size", plain(&[(true, "Item", &|_, _, e| child(e, "Name", "one")), (false, "Size", &any)])),
            ("//Item[Name='two']", plain(&[(true, "Item", &|_, _, e| child(e, "Name", "two"))])),
            ("//*[text()='one']", plain(&[(true, "*", &|_, _, e| e.text() == "one")])),
            ("//List//List//Item", plain(&[(true, "List", &any), (true, "List", &any), (true, "Item", &any)])),
            ("//Nothing", Vec::new()),
        ];
        for (p, want) in cases {
            assert_eq!(find(p), want, "{p}");
            assert!(want.is_empty() == (p == "//Nothing"), "{p}");
        }
        // a test after a test counts what the first one left
        let two = find("//Item[Name='one'][2]");
        assert!(!two.is_empty() && two.iter().all(|p| child(doc.at(p), "Name", "one")), "{two:?}");
        assert!(two.len() < find("//Item[Name='one']").len());
    }

    /// What is written has the text it was read from, also where a value holds what XML writes another way.
    #[test]
    fn values_are_written_as_xml_needs_them() {
        let x = "<r a=\"&lt;&amp;&quot;'&gt;\"><b>&amp;amp; \"\u{e9}\" &lt;b&gt;&amp;</b><!-- <c> & --><d/><e k=\"\">\u{4e16}&gt;</e></r>";
        let doc = Doc::parse(x).unwrap();
        assert_eq!(doc.write(), x);
        let mut s = String::new();
        esc("a\"&", false, &mut s);
        esc("a\"&", true, &mut s);
        assert_eq!(s, "a\"&amp;a&quot;&amp;");
    }

    /// The items put in maps are marked as they are written, one that is marked already once, and the document stays unmarked.
    #[test]
    fn added_items_are_marked_as_they_are_written() {
        let x = "<r><M n=\"3\"><Item>1</Item><Item new=\"1\">2</Item><Item k=\"&lt;\"><V/></Item></M></r>";
        let mut doc = Doc::parse(x).unwrap();
        doc.at_mut(&[0, 0, 1]).added = true;
        doc.at_mut(&[0, 0, 2]).added = true;
        assert_eq!(doc.written(true), x.replace("k=\"&lt;\"", "k=\"&lt;\" new=\"1\""));
        assert_eq!(doc.write(), x);
        // one inside another, both added
        let mut doc = Doc::parse("<r><Item><M><Item/></M></Item></r>").unwrap();
        doc.at_mut(&[0, 0]).added = true;
        doc.at_mut(&[0, 0, 0, 0]).added = true;
        assert_eq!(doc.written(true), "<r><Item new=\"1\"><M><Item new=\"1\"/></M></Item></r>");
    }

    /// What the XML has in another form comes out as one text: CDATA, and lines that end as Windows ends them.
    #[test]
    fn cdata_and_windows_lines_are_written_as_text() {
        let x = "<r>\r\n  <a><![CDATA[1 < 2]]> &amp;\r\nmore</a>\r\n  <b k=\"1\">x</b>\r\n</r>";
        let doc = Doc::parse(x).unwrap();
        assert_eq!((doc.at(&[0, 1]).whole(), doc.at(&[0, 3]).attr("k")), ("1 < 2 &\nmore".into(), Some("1")));
        let y = doc.write();
        assert_eq!(y, "<r>\n  <a>1 &lt; 2 &amp;\nmore</a>\n  <b k=\"1\">x</b>\n</r>");
        assert_eq!(Doc::parse(&y).unwrap().write(), y);
    }

    /// Two mods each add a colour to the UI colour table, a map sorted by joaat: both keys go in at
    /// their places and the table reads back sorted, with 1,012 colours.
    #[test]
    #[ignore]
    fn two_patches_add_to_the_colour_table() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (a, e) = ctx.open(&format!("{}/data.rpf/aeedada88c420773.zmt", dir.display())).unwrap();
        let e = e.unwrap();
        let data = a.read(&ctx.exe, &e).unwrap();
        let xml = crate::pso::to_xml(&data, e.virt, &crate::psin::Dict(&|_: u32| None)).unwrap().unwrap();
        let doc = Doc::parse(&xml).unwrap();
        let (steps, _) = parse_path("/*/_0x2B020DDD/Item[1]").unwrap();
        let mut item = String::new();
        doc.at(&select(&doc, &steps)[0]).write(false, &mut item);
        let first = item.lines().nth(1).unwrap().trim().to_string();
        let d = tmp("colours");
        let ps: Vec<_> = [0x8000_0001u32, 0x0000_0002].iter().enumerate().map(|(i, k)| {
            let new = item.replace(&first, &format!("<_0x6098A50E>0x{k:08X}</_0x6098A50E>"));
            (SUFFIX.to_string(), patch(&d, &format!("m{i}"), serde_json::json!({"patches": [{"xpath": "/*/_0x2B020DDD", "add": new}]})))
        }).collect();
        let out = crate::unconvert::entry(&[], &vicerpf_core::platform::XBOX_SERIES, &data, "aeedada88c420773.zmt", e.virt, &ps).unwrap();
        let back = crate::pso::to_xml(&out, e.virt + (out.len() - data.len()) as u64, &crate::psin::Dict(&|_: u32| None)).unwrap().unwrap();
        assert!(back.contains("<_0x2B020DDD n=\"1012\">"));
        let keys: Vec<u32> = back.lines().filter_map(|l| l.trim().strip_prefix("<_0x6098A50E>0x")).map(|k| u32::from_str_radix(&k[..8], 16).unwrap()).collect();
        assert!(keys.contains(&0x8000_0001) && keys.contains(&2));
        assert!(keys[..1012].windows(2).all(|w| w[0] < w[1]), "the map's keys are in order");
        let _ = std::fs::remove_dir_all(d);
    }
}
