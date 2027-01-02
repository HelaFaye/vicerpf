//! A whole GTA V `handling.meta` as one patch of GTA VI's `vehiclehandling.zmt` (`vicerpf gta5 handling --game`):
//! which GTA VI car each GTA V car goes on, and which are left out with why. The values themselves are `gta5::values`.
//!
//! A GTA VI car is an `Item type="_0x90779A14"` under `/_0xC182020B/_0xD7D2768D`: `_0x93DB5464` is its name (a text,
//! or `0x...` when the file only has the hash), `_0x49A01A86` its parent, `_0x41C8DEC7` its own records by type.
//! What a car has no record for, it takes from its parent. The names there are nearly all hashes: a guess needs the
//! text, which comes from the vehicle list vicerpf has built in, so it works the same with no name list.

use crate::gta5::{values, Value};
use anyhow::{anyhow, ensure, Context, Result};
use roxmltree::Node;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use vicerpf_core::hash::joaat;

pub(crate) const ENTRY: &str = "data.rpf/data/vehiclehandling.zmt";

/// Kinds of vehicle, as bits: a few are two (a seashark is a bike and a boat in GTA V).
const BIKE: u8 = 1;
const BOAT: u8 = 2;
const AIR: u8 = 4;
const TRAILER: u8 = 8;
const CAR: u8 = 16;

fn kind_words(k: u8) -> String {
    [(BIKE, "a bike"), (BOAT, "a boat"), (AIR, "an aircraft"), (TRAILER, "a trailer"), (CAR, "a car")].iter().filter(|w| k & w.0 != 0).map(|w| w.1).collect::<Vec<_>>().join(" and ")
}

fn is_a(name: &str, kind: u8) -> String {
    if kind == 0 { format!("the file doesn't mark what {name} is") } else { format!("{name} is {}", kind_words(kind)) }
}

/// Whether a GTA V vehicle's values may go on a GTA VI one. Kind 0 isn't known: a guess takes it for a car, and a pair
/// is up to the user. A bike's go on a bike, or on a boat when it is a boat
/// too. GTA VI's file doesn't tell a trailer from a car except by name, so a trailer goes on one that isn't called a
/// trailer only when the name is the same or the user paired them.
fn fits(five: u8, six: u8, guess: bool) -> bool {
    if five == 0 {
        return !guess || six & CAR != 0;
    }
    if five & BIKE != 0 {
        return six & BIKE != 0 || five & six & BOAT != 0;
    }
    five & six != 0 || (!guess && five & TRAILER != 0 && six & CAR != 0)
}

/// A name's hash; a name that shows as a hash is that hash.
fn key(name: &str) -> u32 {
    shown_hash(name).unwrap_or_else(|| joaat(name))
}

fn shown_hash(name: &str) -> Option<u32> {
    let h = name.strip_prefix("_0x").or_else(|| name.strip_prefix("0x")).filter(|h| h.len() == 8)?;
    u32::from_str_radix(h, 16).ok()
}

/// A name without the number at its end, and that number.
fn split_number(name: &str) -> (&str, Option<u64>) {
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
    (base, name[base.len()..].parse().ok())
}

/// Whether two names that aren't the same are near enough for a guess: GTA VI's begins with the whole GTA V one, of
/// 7 letters or more, or they differ only in the number at the end.
fn alike(five: &str, six: &str) -> bool {
    let (five, six) = (five.to_ascii_lowercase(), six.to_ascii_lowercase());
    let base = split_number(&five).0;
    (five.chars().filter(|c| c.is_alphabetic()).count() >= 7 && six.starts_with(&five)) || (!base.is_empty() && base == split_number(&six).0)
}

fn child<'a, 'i>(n: &Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(tag))
}

/// The text in a tag. A comment inside it splits it in two, so the parts are joined.
pub(crate) fn text(n: &Node, tag: &str) -> String {
    let t: String = child(n, tag).iter().flat_map(|c| c.children()).filter(|t| t.is_text()).filter_map(|t| t.text()).collect();
    t.trim().to_string()
}

struct Five<'a, 'i> {
    name: String,
    item: Node<'a, 'i>,
    kind: u8,
}

/// What the file marks it as, 0 for nothing: many GTA V files give a car no mark, and some a bike.
fn kind_five(item: &Node) -> u8 {
    let types = child(item, "SubHandlingData").map_or(0, |s| {
        s.children().filter_map(|i| i.attribute("type")).fold(0, |k, t| {
            k | match t {
                "CCarHandlingData" => CAR,
                "CBikeHandlingData" => BIKE,
                "CBoatHandlingData" => BOAT,
                "CFlyingHandlingData" => AIR,
                "CTrailerHandlingData" => TRAILER,
                _ => 0,
            }
        })
    });
    // a bike, a boat or an aircraft can have a car's data beside its own
    if types & !CAR != 0 { types & !CAR } else { types }
}

fn is_handling(n: &Node) -> bool {
    n.has_tag_name("Item") && n.attribute("type") == Some("CHandlingData")
}

/// The items that should each be a car: every `CHandlingData`, and an item of another type or none that isn't inside
/// one and doesn't hold one.
pub(crate) fn items<'a, 'i>(doc: &'a roxmltree::Document<'i>) -> Vec<Node<'a, 'i>> {
    let holds = |n: &Node| n.descendants().any(|d| is_handling(&d));
    doc.descendants().filter(|n| n.has_tag_name("Item")).filter(|n| is_handling(n) || (n.ancestors().skip(1).filter(|a| a.has_tag_name("Item")).all(|a| !is_handling(&a) && holds(&a)) && !holds(n))).collect()
}

/// A GTA VI car. One name is in the game's file twice, and a path by name finds both: they count as one car here.
struct Six {
    name: String,
    parents: Vec<u32>,
    records: HashSet<String>,
    mass: Option<f64>,
}

struct Cars {
    /// in the file's order
    order: Vec<u32>,
    by_hash: HashMap<u32, Six>,
}

impl Cars {
    fn read(xml: &str) -> Result<Cars> {
        let doc = roxmltree::Document::parse(xml).context("reading GTA VI's handling")?;
        let list = Some(doc.root_element()).filter(|r| r.has_tag_name("_0xC182020B")).and_then(|r| child(&r, "_0xD7D2768D")).context("GTA VI's handling isn't laid out as this version of vicerpf knows it")?;
        let mut cars = Cars { order: Vec::new(), by_hash: HashMap::new() };
        for item in list.children().filter(|n| n.attribute("type") == Some("_0x90779A14")) {
            let name = text(&item, "_0x93DB5464");
            // the name goes into a path between quotes
            if name.is_empty() || name.contains('\'') {
                continue;
            }
            let car = cars.by_hash.entry(key(&name)).or_insert_with(|| {
                cars.order.push(key(&name));
                Six { name: name.clone(), parents: Vec::new(), records: HashSet::new(), mass: None }
            });
            let parent = text(&item, "_0x49A01A86");
            if !parent.is_empty() && key(&parent) != 0 {
                car.parents.push(key(&parent));
            }
            for r in child(&item, "_0x41C8DEC7").iter().flat_map(|r| r.children()) {
                let Some(t) = r.attribute("type") else { continue };
                if t == "_0xB4E0F8B0" {
                    car.mass = car.mass.or(text(&r, "_0x23762435").parse().ok());
                }
                car.records.insert(t.to_string());
            }
        }
        ensure!(!cars.order.is_empty(), "GTA VI's handling has no cars this version of vicerpf knows");
        Ok(cars)
    }

    /// Gives the cars that are only a hash their name, out of `names`.
    fn name(&mut self, names: impl Iterator<Item = String>) {
        for n in names.filter(|n| shown_hash(n).is_none() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) {
            if let Some(c) = self.by_hash.get_mut(&joaat(&n)).filter(|c| shown_hash(&c.name).is_some()) {
                c.name = n;
            }
        }
    }

    /// The car, its parent, its parent's parent and so on, each once.
    fn line(&self, hash: u32) -> Vec<&Six> {
        let (mut seen, mut todo, mut line) = (HashSet::new(), std::collections::VecDeque::from([hash]), Vec::new());
        while let Some(h) = todo.pop_front() {
            if let Some(c) = self.by_hash.get(&h).filter(|_| seen.insert(h)) {
                line.push(c);
                todo.extend(&c.parents);
            }
        }
        line
    }

    fn kind(&self, hash: u32) -> u8 {
        let line = self.line(hash);
        let any = |t: &str| line.iter().any(|c| c.records.contains(t));
        let mut k = 0;
        if any("_0x53C1E998") {
            k |= BIKE;
        }
        if any("_0x8E179807") {
            k |= BOAT;
        }
        // cars share a base with aircraft, so only the car's own record tells
        if line.first().is_some_and(|c| c.records.contains("_0x76C01D33")) {
            k |= AIR;
        }
        let name = line.first().map_or(String::new(), |c| c.name.to_ascii_lowercase());
        match k {
            0 if name.starts_with("trailer") || name.ends_with("trailer") => TRAILER,
            0 => CAR,
            k => k,
        }
    }

    /// The names of the other cars that take any of `to`'s own `records`, straight or through their parents. A car with
    /// its own record of that type, or with one from a nearer parent, doesn't.
    fn heirs(&self, to: u32, records: &HashSet<&str>) -> Vec<String> {
        let six = &self.by_hash[&to];
        let takes = |h: u32| {
            let line = self.line(h);
            records.iter().any(|&t| line.iter().find(|c| c.records.contains(t)).is_some_and(|&c| std::ptr::eq(c, six)))
        };
        self.order.iter().filter(|&&h| h != to && takes(h)).map(|h| self.by_hash[h].name.clone()).collect()
    }

    /// Its own mass, or the one it takes from a parent.
    fn mass(&self, hash: u32) -> Option<f64> {
        self.line(hash).iter().find_map(|c| c.mass)
    }
}

/// A GTA V car whose values go on a GTA VI one.
#[derive(Debug)]
pub struct Match {
    pub from: String,
    pub to: String,
    pub guess: bool,
    pub set: Vec<(&'static str, String)>,
    /// the records the GTA VI car doesn't have, each with the fields that would go in it
    pub without: Vec<(&'static str, Vec<&'static str>)>,
    /// other GTA VI cars that take a changed record from this one, so they change too
    pub also: Vec<String>,
    /// nothing says what kind of vehicle the GTA V one is
    pub unmarked: bool,
}

/// A GTA V car that was left out.
#[derive(Debug)]
pub struct Skip {
    pub from: String,
    /// a fixed word for programs
    pub why: &'static str,
    pub reason: String,
    pub candidates: Vec<String>,
}

#[derive(Debug)]
pub struct Converted {
    pub patch: serde_json::Value,
    pub matched: Vec<Match>,
    pub skipped: Vec<Skip>,
    /// fields that no car's could be carried over, with why
    pub left: Vec<(String, &'static str)>,
}

/// Every car of the GTA V `meta` on the car GTA VI has for it. `xml` is GTA VI's `vehiclehandling.zmt` as XML. `pairs`
/// (`NAME=GTA6NAME`) go before a same name, and a same name before a guess; `exact` leaves the guesses out.
pub fn convert(meta: &str, xml: &str, exact: bool, pairs: &[String]) -> Result<Converted> {
    let doc = roxmltree::Document::parse(meta.trim_start_matches('\u{feff}')).context("reading the handling.meta")?;
    let items = items(&doc);
    ensure!(items.iter().any(is_handling), "no CHandlingData item in it: not a GTA V handling.meta");
    let mut fives: Vec<Five> = Vec::new();
    // the items that are no car to convert: they are listed too, so the counts add up to the file's
    let mut others: Vec<Skip> = Vec::new();
    for item in items {
        let name = text(&item, "handlingName");
        if !is_handling(&item) {
            let reason = item.attribute("type").map_or("it has no type, a car's is CHandlingData".to_string(), |t| format!("its type is {t}, a car's is CHandlingData"));
            others.push(Skip { from: name, why: "not_handling", reason, candidates: Vec::new() });
            continue;
        }
        if name.is_empty() {
            others.push(Skip { from: name, why: "no_name", reason: "it has no handlingName".into(), candidates: Vec::new() });
            continue;
        }
        let car = Five { name, item, kind: kind_five(&item) };
        // the last of two cars with the same name counts
        match fives.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&car.name)) {
            Some(c) => {
                let old = std::mem::replace(c, car);
                others.push(Skip { from: old.name, why: "twice", reason: "in the file more than once, the last one counts".into(), candidates: Vec::new() });
            }
            None => fives.push(car),
        }
    }
    let mut cars = Cars::read(xml)?;
    // a GTA V name with the same hash is the name too
    cars.name(crate::catalog::vehicle_names().map(str::to_string).chain(fives.iter().map(|c| c.name.to_ascii_lowercase())));
    let cars = cars;
    // what the file doesn't mark, GTA VI's car of the same name can tell
    for f in fives.iter_mut().filter(|f| f.kind == 0 && cars.by_hash.contains_key(&key(&f.name))) {
        f.kind = cars.kind(key(&f.name));
    }
    let fives = fives;

    // pairs are checked whole before anything else
    let mut paired: HashMap<usize, u32> = HashMap::new();
    for p in pairs {
        let (from, to) = p.split_once('=').map(|(a, b)| (a.trim(), b.trim())).filter(|(a, b)| !a.is_empty() && !b.is_empty()).with_context(|| format!("--pair {p}: write it as NAME=GTA6NAME"))?;
        let i = fives.iter().position(|c| c.name.eq_ignore_ascii_case(from)).with_context(|| format!("--pair {p}: the handling.meta has no car {from}"))?;
        ensure!(cars.by_hash.contains_key(&key(to)), "--pair {p}: GTA VI has no car {to}");
        ensure!(!paired.values().any(|&h| h == key(to)), "--pair {p}: another pair is for {to} already");
        ensure!(paired.insert(i, key(to)).is_none(), "--pair {p}: another pair is for {from} already");
    }

    let mut out: Vec<Option<std::result::Result<(Match, Vec<serde_json::Value>), Skip>>> = fives.iter().map(|_| None).collect();
    // who has each GTA VI car, and whether its values went on
    let mut taken: HashMap<u32, (String, bool)> = HashMap::new();
    let mut left: Vec<(String, &'static str)> = Vec::new();
    let mut put = |i: usize, to: u32, guess: bool, taken: &mut HashMap<u32, (String, bool)>| {
        let r = one(&fives[i], &cars, to, guess, &mut left);
        // a guess that failed leaves the car for the next one
        if r.is_ok() || !guess {
            taken.insert(to, (fives[i].name.clone(), r.is_ok()));
        }
        r
    };
    let skip = |i: usize, why, reason, candidates| Skip { from: fives[i].name.clone(), why, reason, candidates };
    let has_already = |to: u32, taken: &HashMap<u32, (String, bool)>| {
        let (by, done) = &taken[&to];
        let to = &cars.by_hash[&to].name;
        if *done { format!("{to} has {by}'s values already") } else { format!("GTA VI's {to} is kept for {by}, which is left out too (see its line)") }
    };
    for i in 0..fives.len() {
        if let Some(&to) = paired.get(&i) {
            out[i] = Some(put(i, to, false, &mut taken));
        }
    }
    for i in 0..fives.len() {
        let to = key(&fives[i].name);
        if out[i].is_none() && cars.by_hash.contains_key(&to) {
            out[i] = Some(if taken.get(&to).is_some_and(|t| t.1) {
                Err(skip(i, "taken", has_already(to, &taken), vec![cars.by_hash[&to].name.clone()]))
            } else {
                put(i, to, false, &mut taken)
            });
        }
    }
    // the car with no number goes first, then the lowest number
    let mut rest: Vec<usize> = (0..fives.len()).filter(|&i| out[i].is_none()).collect();
    rest.sort_by_key(|&i| split_number(&fives[i].name).1.map_or(0, |n| n.saturating_add(1)));
    for i in rest {
        let car = &fives[i];
        let near: Vec<u32> = if exact { Vec::new() } else { cars.order.iter().copied().filter(|h| shown_hash(&cars.by_hash[h].name).is_none() && alike(&car.name, &cars.by_hash[h].name)).collect() };
        let fit: Vec<u32> = near.iter().copied().filter(|&h| fits(car.kind, cars.kind(h), true)).collect();
        let free: Vec<u32> = fit.iter().copied().filter(|h| !taken.contains_key(h)).collect();
        let name = |h: &u32| cars.by_hash[h].name.clone();
        out[i] = Some(match (&near[..], &fit[..], &free[..]) {
            ([], ..) => Err(skip(i, "no_match", "GTA VI has no car of that name".into(), Vec::new())),
            (_, [], _) => {
                let is: Vec<_> = near.iter().map(|h| format!("{} is {}", name(h), kind_words(cars.kind(*h)))).collect();
                Err(skip(i, "kind", format!("not the same kind: {}, GTA VI's {}", is_a(&car.name, car.kind), is.join(", ")), near.iter().map(name).collect()))
            }
            (_, all, []) => Err(skip(i, "taken", all.iter().map(|&h| has_already(h, &taken)).collect::<Vec<_>>().join(", "), all.iter().map(name).collect())),
            // with two that fit, one of them being taken doesn't make the other one right
            (_, [_, _, ..], free) => {
                let names: Vec<_> = free.iter().map(name).collect();
                let has: String = fit.iter().filter(|h| taken.contains_key(h)).map(|&h| format!(", {}", has_already(h, &taken))).collect();
                Err(skip(i, "several", format!("could be {}{has}: pick one with --pair {}={}", names.join(" or "), car.name, names[0]), names))
            }
            (_, &[to], _) => match (num(&text_mass(&car.item)), cars.mass(to)) {
                _ if values(&car.item).is_err() => Err(skip(i, "bad_number", format!("{:#}", values(&car.item).err().unwrap()), vec![name(&to)])),
                (Some(a), Some(b)) if b > 0.0 && a.max(b) / a.min(b) <= 2.0 => put(i, to, true, &mut taken),
                (Some(a), Some(b)) => Err(skip(i, "mass", format!("too far apart in mass for a guess: {} has {a}, GTA VI's {} has {b}", car.name, name(&to)), vec![name(&to)])),
                _ => Err(skip(i, "mass", format!("no mass to check the guess {} by", name(&to)), vec![name(&to)])),
            },
        });
    }

    let (mut ops, mut matched, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
    for r in out.into_iter().flatten() {
        match r {
            Ok((m, o)) => {
                matched.push(m);
                ops.extend(o);
            }
            Err(s) => skipped.push(s),
        }
    }
    skipped.extend(others);
    Ok(Converted { patch: serde_json::json!({ "patches": ops }), matched, skipped, left })
}

/// The GTA VI cars that the handling of `car` in the GTA V `meta` can go on, the best one first. `xml` is as in `convert`.
pub(crate) fn takers(meta: &str, xml: &str, car: &str) -> Result<Vec<String>> {
    let c = convert(meta, xml, false, &[])?;
    let to = c.matched.into_iter().find(|m| m.from.eq_ignore_ascii_case(car)).map(|m| m.to);
    let near = c.skipped.into_iter().find(|s| s.from.eq_ignore_ascii_case(car)).and_then(|s| s.candidates.into_iter().next());
    let doc = roxmltree::Document::parse(meta.trim_start_matches('\u{feff}')).context("reading the handling.meta")?;
    // the last of two with the same name counts, as in `convert`
    let item = items(&doc).into_iter().rfind(|i| is_handling(i) && text(i, "handlingName").eq_ignore_ascii_case(car)).with_context(|| format!("the handling.meta has no car {car}"))?;
    let mut cars = Cars::read(xml)?;
    cars.name(crate::catalog::vehicle_names().map(str::to_string).chain([car.to_ascii_lowercase()]));
    let kind = match kind_five(&item) {
        0 if cars.by_hash.contains_key(&key(car)) => cars.kind(key(car)),
        k => k,
    };
    let (set, _) = values(&item)?;
    let six = |h: &u32| &cars.by_hash[h];
    let mut all: Vec<String> = cars.order.iter().filter(|h| shown_hash(&six(h).name).is_none() && fits(kind, cars.kind(**h), true) && set.iter().any(|v| six(h).records.contains(v.record))).map(|h| six(h).name.clone()).collect();
    all.sort();
    let first = to.or_else(|| near.or_else(|| Some("banshee".into())).filter(|n| all.contains(n)));
    if let Some(first) = first {
        all.retain(|n| *n != first);
        all.insert(0, first);
    }
    Ok(all)
}

fn text_mass(item: &Node) -> String {
    child(item, "fMass").and_then(|m| m.attribute("value")).unwrap_or("").to_string()
}

fn num(t: &str) -> Option<f64> {
    t.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// One GTA V car on the GTA VI car `to`: the match and its changes, or why not.
fn one(five: &Five, cars: &Cars, to: u32, guess: bool, left: &mut Vec<(String, &'static str)>) -> std::result::Result<(Match, Vec<serde_json::Value>), Skip> {
    let six = &cars.by_hash[&to];
    let skip = |why, reason| Skip { from: five.name.clone(), why, reason, candidates: vec![six.name.clone()] };
    let kind = cars.kind(to);
    if !fits(five.kind, kind, guess) {
        return Err(skip("kind", format!("not the same kind: {}, GTA VI's {} is {}", is_a(&five.name, five.kind), six.name, kind_words(kind))));
    }
    let (all, not) = values(&five.item).map_err(|e| skip("bad_number", format!("{e:#}")))?;
    if all.is_empty() {
        return Err(skip("no_fields", "it has no field GTA VI has too".into()));
    }
    let (set, lacks): (Vec<Value>, Vec<Value>) = all.into_iter().partition(|v| six.records.contains(v.record));
    if set.is_empty() {
        let from = cars.line(to).get(1).map_or(String::new(), |p| format!(", it uses {}'s", p.name));
        return Err(skip("no_records", format!("GTA VI's {} has no values of its own{from}", six.name)));
    }
    for (f, why) in not {
        if !left.iter().any(|l| l.0 == f) {
            left.push((f, why));
        }
    }
    let mut without: Vec<(&'static str, Vec<&'static str>)> = Vec::new();
    for v in lacks {
        match without.iter_mut().find(|w| w.0 == v.record) {
            Some(w) => w.1.push(v.field),
            None => without.push((v.record, vec![v.field])),
        }
    }
    let also = cars.heirs(to, &set.iter().map(|v| v.record).collect());
    // the whole path: with //Item every change would look through the whole file
    let ops = set.iter().map(|v| serde_json::json!({ "xpath": format!("/_0xC182020B/_0xD7D2768D/Item[_0x93DB5464='{}']/_0x41C8DEC7/Item[@type='{}']/{}", six.name, v.record, v.path), "set": v.value })).collect();
    Ok((Match { from: five.name.clone(), to: six.name.clone(), guess, set: set.into_iter().map(|v| (v.field, v.value)).collect(), without, also, unmarked: five.kind == 0 }, ops))
}

/// Puts `patch` in `file` once it fits `entry`, the game's file. If it can't, nothing is left: no file, and no folder
/// that wasn't there.
fn write_patch(file: &Path, patch: &serde_json::Value, entry: &[u8]) -> Result<()> {
    let dir = file.parent().unwrap();
    let new: Vec<_> = dir.ancestors().take_while(|d| !d.as_os_str().is_empty() && !d.exists()).collect();
    let part = crate::mods::partial(file);
    let wrote = std::fs::create_dir_all(dir)
        .with_context(|| dir.display().to_string())
        .and_then(|_| {
            let text = serde_json::to_string_pretty(patch)?;
            crate::mods::new_file(&part).and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes())).with_context(|| part.display().to_string())
        })
        .and_then(|_| crate::patch::apply(&part, entry, entry.to_vec(), 0, ENTRY).context("the patch does not fit the game's file, nothing was written"))
        .and_then(|_| crate::mods::patiently(|| std::fs::rename(&part, file)).with_context(|| file.display().to_string()));
    if wrote.is_err() {
        let _ = std::fs::remove_file(&part);
        // only an empty folder goes
        for d in new {
            let _ = std::fs::remove_dir(d);
        }
    }
    wrote
}

/// `vicerpf gta5 handling --game`: writes the patch into the mod folder `out` and lists what went where. The patch is put
/// on the game's entry in memory first, so one that `mod check` would refuse is never left there.
pub fn print(ctx: &crate::Ctx, game: &Path, meta: &Path, out: &Path, exact: bool, pairs: &[String]) -> Result<()> {
    crate::mcp::out_allowed(game, out)?;
    let file = out.join("data.rpf").join("data").join("vehiclehandling.zmt.patch.json");
    ensure!(!file.exists(), "{} is there already: give another folder", file.display());
    let text = crate::gta5::meta_text(meta)?;
    let (a, e) = ctx.open(&format!("{}/{ENTRY}", game.to_string_lossy().replace('\\', "/")))?;
    let entry = a.read(&ctx.exe, &e.with_context(|| format!("no {ENTRY} in {}", game.display()))?)?;
    let xml = crate::pso::to_xml(&entry, 0, &crate::psin::Dict(&|_| None))?.with_context(|| format!("{ENTRY} does not convert to XML"))?;
    let c = convert(&text, &xml, exact, pairs).with_context(|| meta.display().to_string())?;
    drop(xml);
    if !c.matched.is_empty() {
        write_patch(&file, &c.patch, &entry)?;
    }
    let (shown, result) = report(&c, meta, &file, ctx.json);
    print!("{shown}");
    result
}

/// What to show, and the command's result. With no car converted there is no file, but the list still says why.
fn report(c: &Converted, meta: &Path, file: &Path, as_json: bool) -> (String, Result<()>) {
    let none = c.matched.is_empty();
    let file = (!none).then_some(file);
    let shown = if as_json { format!("{}\n", json(c, file)) } else { listing(c, file) };
    let result = if none { Err(anyhow!("{}: none of its {} cars could be converted, nothing was written", meta.display(), c.skipped.len())) } else { Ok(()) };
    (shown, result)
}

/// `file` is the patch, if there is one.
fn json(c: &Converted, file: Option<&Path>) -> serde_json::Value {
    use serde_json::json;
    json!({
        "file": file.map(crate::shown),
        "matched": c.matched.iter().map(|m| json!({
            "from": m.from, "to": m.to, "guess": m.guess, "kind_unknown": m.unmarked,
            "fields": m.set.iter().map(|(f, v)| json!({ "field": f, "value": v })).collect::<Vec<_>>(),
            "left_out_records": m.without.iter().map(|(r, f)| json!({ "record": r, "fields": f })).collect::<Vec<_>>(),
            "also_changes": m.also,
        })).collect::<Vec<_>>(),
        "skipped": c.skipped.iter().map(|s| json!({ "from": s.from, "why": s.why, "reason": s.reason, "candidates": s.candidates })).collect::<Vec<_>>(),
        "left_out": c.left.iter().map(|(f, why)| json!({ "field": f, "why": why })).collect::<Vec<_>>(),
    })
}

fn listing(c: &Converted, file: Option<&Path>) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    let guesses = c.matched.iter().filter(|m| m.guess).count();
    let all = c.matched.len() + c.skipped.len();
    let _ = match file {
        Some(f) => writeln!(o, "{}: {} of {all} cars converted, {guesses} of them by a guess", f.display(), c.matched.len()),
        None => writeln!(o, "none of {all} cars converted, nothing was written"),
    };
    for m in &c.matched {
        let _ = write!(o, "  {} -> {}, {} fields", m.from, m.to, m.set.len());
        if m.guess {
            o.push_str(" (a guess: the names are alike)");
        } else if m.unmarked {
            let _ = write!(o, ", {}", is_a(&m.from, 0));
        }
        if !m.without.is_empty() {
            let f: Vec<_> = m.without.iter().flat_map(|w| w.1.iter().copied()).collect();
            let _ = write!(o, ", without {}: {} has no record of its own for them", f.join(", "), m.to);
        }
        if let [first @ .., last] = &m.also[..] {
            let names = if first.is_empty() { last.clone() } else { format!("{} and {last}", first.join(", ")) };
            let _ = write!(o, ", also changes {names}, which {} its values", if first.is_empty() { "uses" } else { "use" });
        }
        o.push('\n');
    }
    if !c.skipped.is_empty() {
        let _ = writeln!(o, "left out, {}:", c.skipped.len());
    }
    // one line for each reason; cars that could be the same ones share the first car's line
    let mut groups: Vec<(&Skip, Vec<&str>)> = Vec::new();
    for s in &c.skipped {
        match groups.iter_mut().find(|(g, _)| g.why == s.why && if s.why == "several" { g.candidates == s.candidates } else { g.reason == s.reason }) {
            Some(g) => g.1.push(&s.from),
            None => groups.push((s, vec![&s.from])),
        }
    }
    for (s, names) in groups {
        let mut who: Vec<String> = names.iter().filter(|n| !n.is_empty()).map(|n| n.to_string()).collect();
        if who.len() < names.len() {
            who.push(format!("{} with no name", names.len() - who.len()));
        }
        let _ = writeln!(o, "  {}: {}", who.join(", "), s.reason);
    }
    if !c.left.is_empty() {
        let _ = writeln!(o, "fields left out of every car, {}:", c.left.len());
        for (f, why) in &c.left {
            let _ = writeln!(o, "  {f}: {why}");
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A GTA V car of `mass` with a field for each of GTA VI's four records; `sub` is its kind's type, if any.
    fn five(name: &str, mass: &str, sub: &[&str]) -> String {
        let sub: String = sub.iter().map(|s| format!("<Item type=\"{s}\" />")).collect();
        format!("<Item type=\"CHandlingData\"><handlingName>{name}</handlingName><fMass value=\"{mass}\" /><fBrakeForce value=\"0.5\" /><fInitialDriveMaxFlatVel value=\"90\" /><fSuspensionRaise value=\"0.1\" /><fMadeUp value=\"1\" /><SubHandlingData>{sub}<Item type=\"NULL\" /></SubHandlingData></Item>")
    }

    fn meta(cars: &[String]) -> String {
        format!("\u{feff}<CHandlingDataMgr><HandlingData>{}</HandlingData></CHandlingDataMgr>", cars.concat())
    }

    const ALL: &[&str] = &["_0xB4E0F8B0", "_0xEDF48412", "_0x6FDD2F18", "_0xC746F5ED"];

    fn six(name: &str, parent: &str, mass: &str, records: &[&str]) -> String {
        let r: String = records
            .iter()
            .map(|r| {
                let inside = match *r {
                    "_0xB4E0F8B0" => format!("<_0x23762435>{mass}</_0x23762435>"),
                    "_0xEDF48412" => "<_0xE490391B>1</_0xE490391B>".into(),
                    "_0x6FDD2F18" => "<_0xB52D7A76>1</_0xB52D7A76>".into(),
                    "_0xC746F5ED" => "<_0xA7494918><Item><_0x72D22009>0</_0x72D22009></Item><Item><_0x72D22009>0</_0x72D22009></Item></_0xA7494918>".into(),
                    _ => String::new(),
                };
                format!("<Item type=\"{r}\">{inside}</Item>")
            })
            .collect();
        format!("<Item type=\"_0x90779A14\"><_0x93DB5464>{name}</_0x93DB5464><_0x49A01A86>{parent}</_0x49A01A86><_0x41C8DEC7>{r}</_0x41C8DEC7></Item>")
    }

    fn car(name: &str) -> String {
        six(name, "0x00000000", "1000", ALL)
    }

    fn game(cars: &[String]) -> String {
        format!("<_0xC182020B><_0xD7D2768D>{}</_0xD7D2768D></_0xC182020B>", cars.concat())
    }

    fn with(records: &[&'static str], more: &[&'static str]) -> Vec<&'static str> {
        [records, more].concat()
    }

    /// Each car as `from>to`, `from~to` for a guess, or `from!why`.
    fn run(fives: &[String], sixes: &[String], exact: bool, pairs: &[&str]) -> (Vec<String>, Converted) {
        let pairs: Vec<_> = pairs.iter().map(|p| p.to_string()).collect();
        let c = convert(&meta(fives), &game(sixes), exact, &pairs).unwrap();
        let mut l: Vec<_> = c.matched.iter().map(|m| format!("{}{}{}", m.from, if m.guess { '~' } else { '>' }, m.to)).collect();
        l.extend(c.skipped.iter().map(|s| format!("{}!{}", s.from, s.why)));
        (l, c)
    }

    fn plain(n: &str) -> String {
        five(n, "1000", &[])
    }

    #[test]
    fn a_same_name_matches_in_any_case_and_by_hash() {
        let hash = format!("0x{:08x}", joaat("hidden"));
        let (l, c) = run(&[plain("ROADER"), plain("HIDDEN"), plain("GONE")], &[car("Roader"), car(&hash)], false, &[]);
        assert_eq!(l, ["ROADER>Roader", "HIDDEN>hidden", "GONE!no_match"]);
        // a name that isn't known stays a hash, and a pair can give it
        assert_eq!(run(&[plain("ROADER")], &[car(&hash)], false, &[&format!("ROADER={hash}")]).0, [format!("ROADER>{hash}")]);
        // the path has GTA VI's spelling: a path's text is compared as it is
        assert_eq!(c.patch["patches"][0], serde_json::json!({ "xpath": "/_0xC182020B/_0xD7D2768D/Item[_0x93DB5464='Roader']/_0x41C8DEC7/Item[@type='_0xB4E0F8B0']/_0x23762435", "set": "1000" }));
        assert_eq!(c.matched[0].set.len(), 4);
        assert_eq!(c.left, [("fMadeUp".to_string(), "no GTA VI field known for it")]);
    }

    /// The list the window shows for one car's handling: the best one first, and only cars it can go on.
    #[test]
    fn the_cars_a_handling_can_go_on() {
        let xml = game(&[car("banshee"), car("roadster"), car("0x12345678"), six("bare", "0x00000000", "1000", &[]), car("asea")]);
        let of = |c: &str| takers(&meta(&[plain("ROADSTER"), plain("ROADSTE"), plain("NOBODY")]), &xml, c).unwrap();
        // the same name, then a name that is alike, then the one a new car is built on
        assert_eq!(of("roadster"), ["roadster", "asea", "banshee"]);
        assert_eq!(of("ROADSTE"), ["roadster", "asea", "banshee"]);
        assert_eq!(of("nobody"), ["banshee", "asea", "roadster"]);
        assert!(takers(&meta(&[plain("ONE")]), &xml, "two").unwrap_err().to_string().contains("has no car two"));
    }

    #[test]
    fn a_guess_needs_the_whole_name_of_7_letters() {
        // 6 letters aren't enough, nor 7 characters with a number in them
        let (l, c) = run(&[plain("ROADSTE"), plain("GLIDER"), plain("GLIDE7X")], &[car("roadster"), car("gliderxl"), car("glide7xl")], false, &[]);
        assert_eq!(l, ["ROADSTE~roadster", "GLIDER!no_match", "GLIDE7X!no_match"]);
        assert!(listing(&c, Some(Path::new("p"))).contains("  ROADSTE -> roadster, 4 fields (a guess: the names are alike)\n"));
    }

    #[test]
    fn a_guess_can_differ_in_the_number() {
        assert_eq!(run(&[plain("zip3"), plain("zap")], &[car("zip"), car("zap9"), car("zipp")], false, &[]).0, ["zip3~zip", "zap~zap9"]);
        // two names that are only a hash or a number aren't alike
        assert_eq!(run(&[plain("12"), plain("0xAAAAAAAB")], &[car("34"), car("0xaaaaaaa1")], false, &[]).0, ["12!no_match", "0xAAAAAAAB!no_match"]);
    }

    #[test]
    fn a_guess_knows_the_games_names_behind_their_hashes() {
        let hash = |n: &str| car(&format!("0x{:08X}", joaat(n)));
        let (l, c) = run(&[plain("COMET"), plain("BUCCANEE"), plain("como")], &[hash("comet7"), hash("buccaneer"), hash("como7")], false, &[]);
        assert_eq!(l, ["COMET~comet7", "BUCCANEE~buccaneer", "como!no_match"]);
        assert!(c.patch["patches"][0]["xpath"].as_str().unwrap().contains("/Item[_0x93DB5464='comet7']/"));
    }

    #[test]
    fn two_that_fit_are_named_not_picked() {
        let (l, c) = run(&[plain("domi2"), plain("domi3")], &[car("domi7"), car("domi9")], false, &[]);
        assert_eq!(l, ["domi2!several", "domi3!several"]);
        assert_eq!(c.skipped[0].candidates, ["domi7", "domi9"]);
        assert_eq!(c.skipped[0].reason, "could be domi7 or domi9: pick one with --pair domi2=domi7");
        assert!(listing(&c, Some(Path::new("p"))).contains("  domi2, domi3: could be domi7 or domi9: pick"));
        // one of the two being taken doesn't settle it
        let (l, c) = run(&[plain("domi2"), plain("domi3")], &[car("domi7"), car("domi9")], false, &["domi2=domi7"]);
        assert_eq!(l, ["domi2>domi7", "domi3!several"]);
        assert_eq!(c.skipped[0].reason, "could be domi9, domi7 has domi2's values already: pick one with --pair domi3=domi9");
        assert_eq!(c.skipped[0].candidates, ["domi9"]);
        // the kind is looked at before the count
        assert_eq!(run(&[plain("domi2")], &[car("domi7"), six("domi9", "", "1000", &with(ALL, &["_0x8E179807"]))], false, &[]).0, ["domi2~domi7"]);
    }

    #[test]
    fn a_guess_needs_masses_within_twice() {
        let sixes = [car("aaa9"), car("bbb9"), car("ccc9"), car("ddd9")];
        let fives = [five("aaa", "2000", &[]), five("bbb", "2001", &[]), five("ccc", "499", &[]), five("ddd", "500", &[])];
        assert_eq!(run(&fives, &sixes, false, &[]).0, ["aaa~aaa9", "ddd~ddd9", "bbb!mass", "ccc!mass"]);
        // the same name needs no such check, and a mass can be the parent's
        assert_eq!(run(&[five("aaa9", "9000", &[])], &sixes, false, &[]).0, ["aaa9>aaa9"]);
        let child = six("eee9", "aaa9", "", &["_0xEDF48412"]);
        assert_eq!(run(&[five("eee", "2001", &[])], &[car("aaa9"), child.clone()], false, &[]).0, ["eee!mass"]);
        assert_eq!(run(&[five("eee", "900", &[])], &[car("aaa9"), child], false, &[]).0, ["eee~eee9"]);
    }

    #[test]
    fn of_several_guesses_the_lowest_number_gets_the_car() {
        let (l, c) = run(&[plain("como10"), plain("como5"), plain("como"), plain("como3")], &[car("como7")], false, &[]);
        assert_eq!(l, ["como~como7", "como10!taken", "como5!taken", "como3!taken"]);
        assert_eq!(c.skipped[0].reason, "como7 has como's values already");
        assert_eq!(run(&[plain("como10"), plain("como5")], &[car("como7")], false, &[]).0, ["como5~como7", "como10!taken"]);
        // a car of the same name goes before any guess
        assert_eq!(run(&[plain("como"), plain("como7")], &[car("como7")], false, &[]).0, ["como7>como7", "como!taken"]);
    }

    #[test]
    fn a_bikes_values_go_on_no_car() {
        let bike6 = |n: &str| six(n, "bikebase", "1000", ALL);
        let base = six("bikebase", "0x00000000", "1000", &["_0x53C1E998"]);
        let bike5 = |n: &str| five(n, "1000", &["CBikeHandlingData"]);
        let car5 = |n: &str| five(n, "1000", &["CCarHandlingData"]);
        // the kind comes from a parent, that the file may give by its hash
        assert_eq!(run(&[bike5("moto")], &[base.clone(), six("moto", &format!("0x{:08X}", joaat("bikebase")), "1000", ALL)], false, &[]).0, ["moto>moto"]);
        assert_eq!(run(&[bike5("moto"), car5("vroom")], &[base.clone(), car("moto"), bike6("vroom")], false, &[]).0, ["moto!kind", "vroom!kind"]);
        assert_eq!(run(&[bike5("moto"), car5("vroom")], &[base.clone(), car("moto2"), bike6("vroom2")], false, &[]).0, ["moto!kind", "vroom!kind"]);
        assert_eq!(run(&[bike5("moto"), car5("vroom")], &[base.clone(), car("roader"), bike6("chop")], false, &["moto=roader", "vroom=chop"]).0, ["moto!kind", "vroom!kind"]);
        // a water bike is a boat in GTA VI
        let ski = five("ski", "1000", &["CBikeHandlingData", "CBoatHandlingData"]);
        let boat = six("ski", "", "1000", &with(ALL, &["_0x8E179807"]));
        assert_eq!(run(&[ski.clone()], &[boat], false, &[]).0, ["ski>ski"]);
        assert_eq!(run(&[ski, five("fly", "1000", &["CBikeHandlingData", "CFlyingHandlingData"])], &[car("ski"), six("fly", "", "1000", &with(ALL, &["_0x76C01D33"]))], false, &[]).0, ["ski!kind", "fly!kind"]);
    }

    #[test]
    fn a_car_the_file_does_not_mark_is_what_gta_vi_says_it_is() {
        let bike6 = |n: &str| six(n, "", "1000", &with(ALL, &["_0x53C1E998"]));
        let sixes = [bike6("sanchez"), bike6("chopper"), car("banshee"), car("roader2")];
        // GTA VI's sanchez is a bike, so this one is too, whatever it is paired with
        let (l, c) = run(&[plain("SANCHEZ")], &sixes, false, &["SANCHEZ=banshee"]);
        assert_eq!(l, ["SANCHEZ!kind"]);
        assert_eq!(c.skipped[0].reason, "not the same kind: SANCHEZ is a bike, GTA VI's banshee is a car");
        let (l, c) = run(&[plain("SANCHEZ")], &sixes, false, &["SANCHEZ=chopper"]);
        assert_eq!((&l[..], c.matched[0].unmarked), (&["SANCHEZ>chopper".to_string()][..], false));
        // with nothing to tell by, a pair goes through and the line says so
        for to in ["banshee", "chopper"] {
            let (l, c) = run(&[plain("MYTHING")], &sixes, false, &[&format!("MYTHING={to}")]);
            assert_eq!((l, c.matched[0].unmarked), (vec![format!("MYTHING>{to}")], true));
            assert!(listing(&c, None).contains(&format!("  MYTHING -> {to}, 4 fields, the file doesn't mark what MYTHING is\n")));
            assert_eq!(json(&c, None)["matched"][0]["kind_unknown"], true);
        }
        // a marked one needs no such words, and a car's mark beside a bike's doesn't make it a car
        let (_, c) = run(&[five("MYTHING", "1000", &["CCarHandlingData"])], &sixes, false, &["MYTHING=banshee"]);
        assert!(!c.matched[0].unmarked);
        assert_eq!(run(&[five("MYTHING", "1000", &["CCarHandlingData", "CBikeHandlingData"])], &sixes, false, &["MYTHING=banshee"]).0, ["MYTHING!kind"]);
        // a guess goes on a car only
        let (l, c) = run(&[plain("chopper7"), plain("roader")], &sixes, false, &[]);
        assert_eq!(l, ["roader~roader2", "chopper7!kind"]);
        assert_eq!(c.skipped[0].reason, "not the same kind: the file doesn't mark what chopper7 is, GTA VI's chopper is a bike");
    }

    #[test]
    fn cars_that_use_a_changed_cars_values_are_named() {
        let own = |n: &str, parent: &str, r: &[&str]| six(n, parent, "1000", r);
        let sixes = [
            car("base"),
            own("bare", "base", &[]),
            own("whole", "base", ALL),
            own("grand", "bare", &[]),
            own("under", "whole", &[]),
            own("part", "base", &ALL[..3]),
            own("kid", "part", &[]),
            car("other"),
        ];
        let also = |c: &Converted, n: &str| c.matched.iter().find(|m| m.to == n).unwrap().also.join(" ");
        // `whole` has all of its own, so neither it nor `under` changes; `part` and `kid` take one record of the four
        let (_, c) = run(&[plain("base")], &sixes, false, &[]);
        assert_eq!(also(&c, "base"), "bare grand part kid");
        assert!(listing(&c, None).contains("  base -> base, 4 fields, also changes bare, grand, part and kid, which use its values\n"));
        assert_eq!(json(&c, None)["matched"][0]["also_changes"], serde_json::json!(["bare", "grand", "part", "kid"]));
        // converted in the same run: `whole` takes nothing from `base`, `part` gets its own three and still takes the fourth
        let (l, c) = run(&[plain("base"), five("whole", "1100", &[]), five("part", "1200", &[])], &sixes, false, &[]);
        assert_eq!(l, ["base>base", "whole>whole", "part>part"]);
        assert_eq!([also(&c, "base"), also(&c, "whole"), also(&c, "part")], ["bare grand part kid", "under", "kid"]);
        assert!(listing(&c, None).contains("also changes under, which uses its values\n"));
        let masses: Vec<_> = c.patch["patches"].as_array().unwrap().iter().filter(|p| p["xpath"].as_str().unwrap().ends_with("_0x23762435")).map(|p| p["set"].as_str().unwrap()).collect();
        assert_eq!(masses, ["1000", "1100", "1200"]);
        assert_eq!(c.matched[2].without, [("_0xC746F5ED", vec!["fSuspensionRaise"])]);
        // only a record that is written counts: with a mass alone, the cars with their own mass stay as they are
        let mass = "<Item type=\"CHandlingData\"><handlingName>base</handlingName><fMass value=\"900\" /></Item>".to_string();
        assert_eq!(also(&run(&[mass], &sixes, false, &[]).1, "base"), "bare grand");
        assert_eq!(also(&run(&[plain("other")], &sixes, false, &[]).1, "other"), "");
    }

    #[test]
    fn boats_aircraft_and_trailers_stay_with_their_own() {
        let boat5 = |n: &str| five(n, "1000", &["CBoatHandlingData"]);
        let air5 = |n: &str| five(n, "1000", &["CFlyingHandlingData"]);
        let trailer5 = |n: &str| five(n, "1000", &["CTrailerHandlingData"]);
        let air6 = six("plane", "", "1000", &with(ALL, &["_0x76C01D33"]));
        // a parent's aircraft record doesn't make a car one
        assert_eq!(run(&[boat5("amphi"), air5("plane"), plain("roader")], &[car("amphi"), air6.clone(), six("roader", "plane", "1000", ALL)], false, &[]).0, ["plane>plane", "roader>roader", "amphi!kind"]);
        assert_eq!(run(&[five("plane", "1000", &["CCarHandlingData"])], &[air6], false, &[]).0, ["plane!kind"]);
        // a trailer goes on the same name or a pair, but a guess needs the word in the name
        assert_eq!(run(&[trailer5("graintrail"), trailer5("tanker"), trailer5("hauling"), trailer5("box")], &[car("graintrailer"), car("tanker"), car("haulingbig"), car("crate")], false, &["box=crate"]).0, ["graintrail~graintrailer", "tanker>tanker", "box>crate", "hauling!kind"]);
        assert_eq!(run(&[plain("freight")], &[car("freighttrailer")], false, &[]).0, ["freight!kind"]);
    }

    #[test]
    fn parents_in_a_ring_end() {
        assert_eq!(run(&[plain("aaa")], &[six("aaa", "bbb", "1000", ALL), six("bbb", "aaa", "1000", ALL)], false, &[]).0, ["aaa>aaa"]);
    }

    #[test]
    fn a_car_without_a_record_leaves_its_fields_out() {
        let sixes = [six("cop", "sedan", "", &[]), car("sedan"), six("jet", "", "1000", &["_0xB4E0F8B0", "_0xEDF48412"])];
        let (l, c) = run(&[plain("COP"), plain("JET")], &sixes, false, &[]);
        assert_eq!(l, ["JET>jet", "COP!no_records"]);
        assert_eq!(c.skipped[0].reason, "GTA VI's cop has no values of its own, it uses sedan's");
        assert_eq!(c.matched[0].set.iter().map(|s| s.0).collect::<Vec<_>>(), ["fMass", "fBrakeForce"]);
        assert_eq!(c.matched[0].without, [("_0x6FDD2F18", vec!["fInitialDriveMaxFlatVel"]), ("_0xC746F5ED", vec!["fSuspensionRaise"])]);
        assert_eq!(c.patch["patches"].as_array().unwrap().len(), 2);
        assert!(listing(&c, Some(Path::new("p"))).contains("JET -> jet, 2 fields, without fInitialDriveMaxFlatVel, fSuspensionRaise: jet has"));
    }

    #[test]
    fn exact_leaves_the_guesses_out() {
        assert_eq!(run(&[plain("como"), plain("roader")], &[car("como7"), car("roader")], true, &[]).0, ["roader>roader", "como!no_match"]);
    }

    #[test]
    fn a_pair_goes_before_a_same_name_and_a_guess() {
        let fives = [plain("roader"), plain("como"), plain("como2")];
        let sixes = [car("roader"), car("como7"), car("other")];
        assert_eq!(run(&fives, &sixes, true, &["COMO=Roader"]).0, ["como>roader", "roader!taken", "como2!no_match"]);
        assert_eq!(run(&fives, &sixes, false, &["roader=other", "como2=como7"]).0, ["roader>other", "como2>como7", "como!taken"]);
        let err = |p: &[&str]| convert(&meta(&fives), &game(&sixes), false, &p.iter().map(|p| p.to_string()).collect::<Vec<_>>()).unwrap_err().to_string();
        assert!(err(&["nope=roader"]).contains("the handling.meta has no car nope"));
        assert!(err(&["como=nope"]).contains("GTA VI has no car nope"));
        assert!(err(&["como"]).contains("NAME=GTA6NAME"));
        assert!(err(&["como=roader", "como2=roader"]).contains("another pair is for roader already"));
        assert!(err(&["como=roader", "como=other"]).contains("another pair is for como already"));
    }

    #[test]
    fn a_bad_number_skips_only_its_car() {
        let (l, c) = run(&[five("roader", "heavy", &[]), plain("como")], &[car("roader"), car("como")], false, &[]);
        assert_eq!(l, ["como>como", "roader!bad_number"]);
        assert_eq!(c.skipped[0].reason, "fMass: \"heavy\" is not a number");
        // too large for the game's f32, and no mass at all; a guess with one says so too
        let (l, c) = run(&[five("roader", "1e39", &[]), five("como", "-5", &[]), five("domi", "0", &[]), plain("zip")], &[car("roader"), car("como"), car("domi9"), car("zip")], false, &[]);
        assert_eq!(l, ["zip>zip", "roader!bad_number", "como!bad_number", "domi!bad_number"]);
        assert_eq!(c.skipped.iter().map(|s| s.reason.as_str()).collect::<Vec<_>>(), ["fMass: \"1e39\" is too large", "fMass: \"-5\" is not a mass, it has to be more than 0", "fMass: \"0\" is not a mass, it has to be more than 0"]);
        assert_eq!(c.skipped[2].candidates, ["domi9"]);
    }

    #[test]
    fn the_last_of_two_with_one_name_counts() {
        let (l, c) = run(&[five("ROADER", "1100", &[]), five("roader", "1200", &[])], &[car("roader")], false, &[]);
        assert_eq!(l, ["roader>roader", "ROADER!twice"]);
        assert_eq!((c.matched[0].set[0].1.as_str(), c.skipped[0].why), ("1200", "twice"));
        assert!(listing(&c, None).contains("  ROADER: in the file more than once, the last one counts\n"));
    }

    #[test]
    fn every_item_of_the_file_is_counted() {
        let untyped = plain("NOTYPE").replacen(" type=\"CHandlingData\"", "", 1);
        let other = plain("ODD").replacen("CHandlingData", "CThing", 1);
        let c = run(&[plain("ROADER"), plain(""), plain(""), untyped, other, plain("roader")], &[car("roader")], false, &[]).1;
        assert_eq!(c.skipped.iter().map(|s| (s.from.as_str(), s.why)).collect::<Vec<_>>(), [("", "no_name"), ("", "no_name"), ("NOTYPE", "not_handling"), ("ODD", "not_handling"), ("ROADER", "twice")]);
        let l = listing(&c, None);
        assert!(l.contains(" of 6 cars converted") || l.contains("none of 6 cars"), "{l}");
        assert!(l.contains("left out, 5:\n  2 with no name: it has no handlingName\n  NOTYPE: it has no type, a car's is CHandlingData\n  ODD: its type is CThing, a car's is CHandlingData\n"), "{l}");
        // a list around the cars is no car
        let wrapped = format!("<Item><Cars>{}{}</Cars></Item>", plain("roader"), "<Item />");
        assert_eq!(run(&[wrapped], &[car("roader")], false, &[]).0, ["roader>roader", "!not_handling"]);
        // no car at all is another file
        assert!(convert("<a><Item type=\"CThing\" /></a>", &game(&[car("roader")]), false, &[]).unwrap_err().to_string().contains("not a GTA V handling.meta"));
        assert_eq!(run(&[plain("")], &[car("roader")], false, &[]).0, ["!no_name"]);
    }

    #[test]
    fn a_comment_does_not_cut_a_name() {
        assert_eq!(run(&[plain("ROA<!-- was RODE -->DER")], &[car("roa"), car("roader")], false, &[]).0, ["ROADER>roader"]);
    }

    #[test]
    fn with_no_car_converted_the_list_comes_before_the_error() {
        let (_, c) = run(&[plain("gone"), plain("lost"), five("roader", "heavy", &[])], &[car("roader")], false, &[]);
        let (list, r) = report(&c, Path::new("my.meta"), Path::new("p"), false);
        assert_eq!(list.lines().collect::<Vec<_>>()[..4], ["none of 3 cars converted, nothing was written", "left out, 3:", "  gone, lost: GTA VI has no car of that name", "  roader: fMass: \"heavy\" is not a number"]);
        assert_eq!(r.unwrap_err().to_string(), "my.meta: none of its 3 cars could be converted, nothing was written");
        let (j, r) = report(&c, Path::new("my.meta"), Path::new("p"), true);
        let j: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert_eq!((&j["file"], j["skipped"].as_array().unwrap().len(), r.is_err()), (&serde_json::Value::Null, 3, true));
        let (_, c) = run(&[plain("roader")], &[car("roader")], false, &[]);
        let (list, r) = report(&c, Path::new("my.meta"), Path::new("p"), false);
        assert!(list.starts_with("p: 1 of 1 cars") && r.is_ok());
    }

    #[test]
    fn a_car_kept_for_one_that_is_left_out_says_so() {
        let (l, c) = run(&[plain("cop"), plain("cop2")], &[six("cop", "sedan", "", &[]), car("sedan")], false, &[]);
        assert_eq!(l, ["cop!no_records", "cop2!taken"]);
        assert_eq!(c.skipped[1].reason, "GTA VI's cop is kept for cop, which is left out too (see its line)");
    }

    #[test]
    fn a_patch_that_does_not_fit_leaves_no_folder() {
        let top = std::env::temp_dir().join(format!("vicerpf-handling-put-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir(&top).unwrap();
        let patch = serde_json::json!({ "patches": [{ "xpath": "/a/b", "set": "1" }] });
        let file = top.join("mod").join("data").join("x.patch.json");
        assert!(write_patch(&file, &patch, b"not the game's file").is_err());
        assert!(top.exists() && !top.join("mod").exists());
        // a folder that was there stays, with what is in it
        std::fs::create_dir(top.join("mod")).unwrap();
        assert!(write_patch(&file, &patch, b"not the game's file").is_err());
        assert!(top.join("mod").exists() && !top.join("mod").join("data").exists());
        // a file of somebody's own beside it stays
        std::fs::create_dir(top.join("mod").join("data")).unwrap();
        let own = file.with_extension("json.part");
        std::fs::write(&own, b"mine").unwrap();
        assert!(write_patch(&file, &patch, b"not the game's file").is_err());
        assert!(std::fs::read(&own).unwrap() == b"mine" && std::fs::read_dir(top.join("mod").join("data")).unwrap().count() == 1);
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn the_json_has_what_the_list_has() {
        let (_, c) = run(&[plain("como"), plain("gone")], &[six("como7", "", "1000", &ALL[..3])], false, &[]);
        let j = json(&c, Some(Path::new("p")));
        assert_eq!(j["matched"][0], serde_json::json!({ "from": "como", "to": "como7", "guess": true, "kind_unknown": true, "also_changes": [], "fields": [{ "field": "fMass", "value": "1000" }, { "field": "fBrakeForce", "value": "0.5" }, { "field": "fInitialDriveMaxFlatVel", "value": "36.666668" }], "left_out_records": [{ "record": "_0xC746F5ED", "fields": ["fSuspensionRaise"] }] }));
        assert_eq!(j["skipped"][0], serde_json::json!({ "from": "gone", "why": "no_match", "reason": "GTA VI has no car of that name", "candidates": [] }));
        assert!(listing(&c, Some(Path::new("p"))).starts_with("p: 1 of 2 cars converted, 1 of them by a guess\n"));
    }
}
