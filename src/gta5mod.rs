//! What a dropped GTA V mod is, for the window: the cars, peds, map or handling in it, or why it can't be added.
//! It only reads. Each thing it finds says which files of the mod the converters take.

use crate::gta5::{self, Kind};
use crate::gta5texts::*;
use crate::pedmod::{self, of_a_mac, split, stem};
use crate::carbody::{self, Wheels};
use crate::{addon, handling, newcar, ydd, ymap, ytd};
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use vicerpf_core::hash::joaat;

/// What a drop turned out to be.
#[derive(Debug, PartialEq)]
pub(crate) enum Found {
    Items(Vec<Item>),
    /// a mod for GTA VI, which is installed as it is
    GtaVi,
    /// nothing that can be added, and why
    No(String),
}

/// One thing a mod adds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    /// car, van, bike, ped, map or handling
    pub kind: &'static str,
    pub title: String,
    /// The name it gets in the game, which the player can change.
    pub name: String,
    /// The name the game shows, for a car.
    pub shown: String,
    /// What of GTA VI it is built on, and what else it could be.
    pub base: String,
    pub bases: &'static [&'static str],
    pub colour: Option<&'static str>,
    /// About how long it takes.
    pub secs: u32,
    /// Why this one can't be added, when another one of the mod can.
    pub why: Option<&'static str>,
    pub from: From,
}

impl Item {
    /// How many characters its name can have.
    pub fn most(&self) -> usize {
        if matches!(self.from, From::Vehicle { .. }) { 15 } else { 24 }
    }

    /// What the page gets of it, as number `n` of its list.
    pub fn json(&self, n: usize) -> serde_json::Value {
        let mut out = serde_json::json!({ "n": n, "kind": self.kind, "title": self.title, "name": self.name, "shown": self.shown, "base": self.base, "bases": self.bases, "secs": self.secs, "why": self.why, "most": self.most() });
        if let Some(c) = self.colour {
            out["colour"] = c.into();
        }
        if self.kind == "map" {
            out["place"] = PLACE.into();
            out["at"] = PLACE_AT.into();
            out["turn"] = 0.into();
            out["lamps"] = true.into();
        }
        out
    }
}

/// The files of a mod that something is made from, by the paths `gta5::take` takes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum From {
    /// `meta` is None for a body that replaces one of GTA V's cars, and nothing else of the mod is taken then
    Vehicle { meta: Option<String>, handling: Option<String>, yft: String, hi: Option<String>, model: String },
    /// `pedmod::at` of the ped
    Ped { at: String },
    Map { files: Vec<String> },
    /// `car` is None for a file with the handling of many cars
    Handling { meta: String, car: Option<String> },
}

/// Where a map goes: an open lawn, with room for a house.
pub(crate) const PLACE_AT: &str = "-2426.2 -5771.2 3.12";
const COLOUR: &str = "#c81e1e";
/// The game's cars that a car or van can be built on, the one for a car with two doors first.
const CARS: &[&str] = &["banshee", carbody::FOUR_DOORS, "boxville"];


/// The largest `.meta` that is read, and the largest program looked into.
const LARGEST_META: u64 = 4 << 20;
const LARGEST_PROGRAM: u64 = 64 << 20;
/// The most bytes of models unpacked at a time.
const AT_A_TIME: u64 = 512 << 20;
/// A `.meta` with the handling of more cars than this is one thing, not a long list.
const MOST_HANDLINGS: usize = 20;

/// GTA V's classes of vehicles that have no counterpart to build on.
const HEAVY: [&str; 5] = ["VC_INDUSTRIAL", "VC_COMMERCIAL", "VC_SERVICE", "VC_UTILITY", "VC_MILITARY"];

/// What is in the folder `path`, which has what was dropped.
pub(crate) fn find(path: &Path) -> Result<Found> {
    let (items, left_out) = gta5::walk(path)?;
    let mut mod_ = Mod { path, name: name_of_mod(path)?, files: items.iter().filter(|i| !of_a_mac(&i.path)).collect(), bytes: HashMap::new() };
    if mod_.files.iter().any(|i| ["vicerpf-mod.json", "vicemod.json"].contains(&split(&i.path).1.to_ascii_lowercase().as_str())) {
        return Ok(Found::GtaVi);
    }
    mod_.load()?;

    let mut taken = BTreeSet::new();
    let (mut out, other_cars) = mod_.vehicles(&mut taken)?;
    let all_peds = pedmod::peds(&items, &mod_.name);
    let (peds, clothes) = mod_.peds(&all_peds, &mut taken);
    out.extend(peds);
    let (map, no_map) = mod_.map(&mut taken);
    out.extend(map);
    // a body that no vehicles.meta names and no ped has: the mod puts it in the place of one of GTA V's cars
    let of_peds: HashSet<&str> = all_peds.iter().filter_map(|p| p.yft.as_deref()).collect();
    let replaces = mod_.of(".yft").any(|(i, _)| ours(i, crate::yft::YFT) && !of_peds.contains(i.path.as_str()));
    let mut unread = None;
    if out.is_empty() && replaces {
        (out, unread) = mod_.bodies(&of_peds, &mut taken)?;
    }
    if out.is_empty() && !replaces {
        out = mod_.handlings(&mut taken);
    }
    if !out.is_empty() {
        return Ok(match out[0].why {
            Some(why) if out.iter().all(|i| i.why.is_some()) => Found::No(why.into()),
            _ => Found::Items(out),
        });
    }

    let has = |ends: &[&str]| mod_.files.iter().any(|i| ends.iter().any(|e| split(&i.path).1.to_ascii_lowercase().ends_with(e)));
    let says = |what: &str| left_out.iter().any(|e| format!("{e:#}").contains(what));
    let models: Vec<_> = mod_.of(".ydr").filter(|(i, _)| ours(i, crate::ydr::YDR)).collect();
    let (scripts, others) = mod_.programs();
    if let Some(why) = no_map.filter(|_| !replaces) {
        return Ok(Found::No(why.into()));
    }
    let why = match unread {
        // one that can't be read could be the whole car
        Some(why) => why,
        _ if replaces => REPLACES_CAR,
        _ if !models.is_empty() && has(&[".ymap.xml"]) => XML_MAP,
        _ if models.iter().any(|(_, s)| s.starts_with("w_")) => WEAPON,
        _ if !models.is_empty() => REPLACES_MODEL,
        _ if clothes => CLOTHES,
        _ if other_cars || mod_.enhanced() => ENHANCED,
        _ if says("assword") => PASSWORD,
        _ if says("encrypted") => ENCRYPTED,
        _ if !left_out.is_empty() => DAMAGED,
        // the packages of other GTA VI mod tools (foreign.rs), too
        _ if others || mod_.has_gta6_archive() || has(&["mod.toml", "install.xml", "pack.json", "mod.json"]) => return Ok(Found::GtaVi),
        // the walk looks into these by their first bytes, so one that is a plain file is none
        _ if mod_.files.iter().any(|i| matches!(i.kind, Kind::File(_)) && [".zip", ".oiv", ".rpf"].iter().any(|e| stem(&i.path, e).is_some())) => DAMAGED,
        _ if has(&[".rar", ".7z"]) => PACKED,
        _ if has(&[".ymap.xml"]) => XML_MAP,
        _ if scripts || has(&[".cs", ".vb", "fxmanifest.lua", "__resource.lua"]) => SCRIPT,
        _ => NOTHING,
    };
    Ok(Found::No(why.into()))
}

/// Whether a file is a resource of this version, GTA V Legacy's.
fn ours(i: &gta5::Item, version: u32) -> bool {
    matches!(i.kind, Kind::Resource { version: v, .. } if v == version)
}

fn in_archive(path: &str) -> bool {
    split(path).0.split(['/', '\\']).any(|p| p.to_ascii_lowercase().ends_with(".rpf"))
}

/// How many folders two files have in common, from the top.
fn common(a: &str, b: &str) -> usize {
    split(a).0.split('/').zip(split(b).0.split('/')).take_while(|(a, b)| a == b).count()
}

/// The one of `paths` nearest to `to`, one outside an archive when two are as near. The first one wins.
fn nearest<'a>(paths: &[&'a str], to: &str) -> Option<&'a str> {
    paths.iter().copied().min_by_key(|p| (std::cmp::Reverse(common(p, to)), in_archive(p)))
}

/// The name of the mod in the folder `path`: the one file's or folder's in it, or the first of its files'.
fn name_of_mod(path: &Path) -> Result<String> {
    let mut all: Vec<_> = std::fs::read_dir(path).with_context(|| path.display().to_string())?.collect::<std::io::Result<_>>()?;
    all.sort_by_key(|e| e.file_name());
    let first = all.iter().find(|e| all.len() > 1 && stem(&e.file_name().to_string_lossy(), ".ymap").is_some()).or(all.first());
    let Some(e) = first else { return Ok(String::new()) };
    let name = e.file_name().to_string_lossy().into_owned();
    Ok(if e.path().is_dir() { name } else { name.rsplit_once('.').map_or(name.clone(), |n| n.0.to_string()) })
}

/// A car's name in the game, from its model's.
fn name_of_car(model: &str) -> String {
    let name = plain(model, 15);
    if newcar::check_name(&name).is_err() {
        return plain(&format!("car_{name}"), 15);
    }
    name
}

/// `name`, with a number after it when it is taken already. It is added to `taken`.
pub(crate) fn free(name: &str, max: usize, taken: &mut BTreeSet<String>) -> String {
    let mut out = name.to_string();
    let mut n = 2;
    while !taken.insert(out.clone()) {
        let end = format!("_{n}");
        out = format!("{}{end}", name[..name.len().min(max - end.len())].trim_end_matches('_'));
        n += 1;
    }
    out
}

/// A file's name as a title: `cool_man` is Cool Man.
fn title(s: &str) -> String {
    let words = s.split(['_', '-', ' ', '.']).filter(|w| !w.is_empty());
    words.map(|w| w.chars().enumerate().map(|(i, c)| if i == 0 { c.to_uppercase().to_string() } else { c.to_string() }).collect::<String>()).collect::<Vec<_>>().join(" ")
}

/// A vehicle as a vehicles.meta has it.
struct Vehicle {
    meta: String,
    model: String,
    handling: String,
    shown: String,
    ty: String,
    class: String,
}

struct Mod<'a> {
    path: &'a Path,
    name: String,
    /// every file but a Mac's own
    files: Vec<&'a gta5::Item>,
    /// the small files that say what the others are, by their paths
    bytes: HashMap<String, Vec<u8>>,
}

impl<'a> Mod<'a> {
    /// The files whose name ends in `end`, with their names without it in lower case.
    fn of(&self, end: &str) -> std::vec::IntoIter<(&'a gta5::Item, String)> {
        self.files.iter().filter_map(|i| Some((*i, stem(&i.path, end)?))).collect::<Vec<_>>().into_iter()
    }

    fn load(&mut self) -> Result<()> {
        let wanted = |i: &gta5::Item| {
            let is = |ends: &[&str]| ends.iter().any(|e| stem(&i.path, e).is_some());
            match i.kind {
                Kind::File(n) => (n <= LARGEST_META && is(&[".meta"])) || (n <= LARGEST_PROGRAM && is(&[".asi", ".dll"])),
                Kind::Resource { version, .. } => version == ymap::MAP && is(&[".ymap", ".ytyp"]),
                Kind::Archive => false,
            }
        };
        let want: Vec<String> = self.files.iter().filter(|i| wanted(i)).map(|i| i.path.clone()).collect();
        if !want.is_empty() {
            let got = gta5::take_readable(self.path, &want)?;
            self.bytes = want.into_iter().zip(got).filter_map(|(p, b)| Some((p, b?))).collect();
        }
        Ok(())
    }

    /// The `.meta` files as text, in the mod's order.
    fn metas(&self) -> Vec<(&'a str, String)> {
        self.of(".meta").filter_map(|(i, _)| Some((i.path.as_str(), gta5::text_of(self.bytes.get(&i.path)?, Path::new(&i.path)).ok()?))).collect()
    }

    /// The cars, vans and motorbikes, and whether there are some that only have a body for GTA V Enhanced.
    fn vehicles(&self, taken: &mut BTreeSet<String>) -> Result<(Vec<Item>, bool)> {
        let mut all: Vec<Vehicle> = Vec::new();
        let mut handlings: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        let metas = self.metas();
        for (path, text) in &metas {
            let Ok(doc) = roxmltree::Document::parse(text) else { continue };
            for v in addon::vehicles(&doc).unwrap_or_default() {
                let t = |f| v.text(f).to_string();
                all.push(Vehicle { meta: path.to_string(), model: t("modelName"), handling: t("handlingId"), shown: t("gameName"), ty: t("type"), class: t("vehicleClass") });
            }
            for h in names_of_handlings(&doc) {
                handlings.entry(h.to_ascii_lowercase()).or_default().push(path);
            }
        }
        all.sort_by_key(|v| in_archive(&v.meta));

        let mut bodies: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        let mut others = BTreeSet::new();
        for (i, s) in self.of(".yft") {
            if ours(i, crate::yft::YFT) {
                bodies.entry(s).or_default().push(&i.path);
            } else {
                others.insert(s);
            }
        }
        let (mut out, mut seen, mut enhanced) = (Vec::new(), BTreeSet::new(), false);
        for v in all {
            let model = v.model.to_ascii_lowercase();
            if model.is_empty() || seen.contains(&model) {
                continue;
            }
            let Some(yft) = bodies.get(&model).and_then(|b| nearest(b, &v.meta)) else {
                enhanced |= others.contains(&model);
                continue;
            };
            seen.insert(model.clone());
            let hi = bodies.get(&format!("{model}_hi")).and_then(|b| b.iter().find(|p| split(p).0 == split(yft).0)).map(|p| p.to_string());
            let handling = handlings.get(&v.handling.to_ascii_lowercase()).and_then(|h| nearest(h, &v.meta)).map(str::to_string);
            let class = v.class.to_ascii_uppercase();
            let (kind, base, bases): (_, _, &[&str]) = match v.ty.to_ascii_uppercase().as_str() {
                "VEHICLE_TYPE_BIKE" => ("bike", "double", &[]),
                _ if class == "VC_VAN" => ("van", "boxville", CARS),
                _ => ("car", "banshee", CARS),
            };
            let fits = ["VEHICLE_TYPE_BIKE", "VEHICLE_TYPE_CAR"].contains(&v.ty.to_ascii_uppercase().as_str()) && !HEAVY.contains(&class.as_str());
            let name = name_of_car(&model);
            let shown = if v.shown.bytes().any(|b| b.is_ascii_lowercase()) { v.shown.clone() } else { title(&v.model) };
            let from = From::Vehicle { meta: Some(v.meta), handling, yft: yft.into(), hi, model: v.model };
            out.push(Item { kind, title: shown.clone(), name: free(&name, 15, taken), shown, base: base.into(), bases, colour: Some(COLOUR), secs: 18, why: (!fits).then_some(TRUCK), from });
        }
        self.look_at_bodies(&mut out)?;
        Ok((out, enhanced))
    }

    /// The cars of a mod that only has bodies to put in the place of GTA V's. The wheels say what each one is, and it
    /// becomes a new car. One that can't be read, and a tuning part, is none. Also why, when one couldn't be read.
    fn bodies(&self, of_peds: &HashSet<&str>, taken: &mut BTreeSet<String>) -> Result<(Vec<Item>, Option<&'static str>)> {
        let mut all: Vec<_> = self.of(".yft").filter(|(i, _)| ours(i, crate::yft::YFT) && !of_peds.contains(i.path.as_str())).map(|(i, s)| (i.path.as_str(), s)).collect();
        all.sort_by_key(|(p, _)| in_archive(p));
        let mut seen = HashSet::new();
        let cars: Vec<_> = all.iter().filter(|(_, s)| !s.ends_with("_hi") && seen.insert(s)).collect();
        let (mut out, mut whole, mut unreadable) = (Vec::new(), 0, false);
        self.each_body(cars.iter().enumerate().map(|(n, c)| (n, c.0.to_string())).collect(), |n, b| {
            let wheels = carbody::by_wheels(b);
            if wheels.is_err() && ytd::blocks(b).is_err() {
                return;
            }
            whole += 1;
            unreadable |= wheels.is_err();
            let Ok(Some(wheels)) = wheels else { return };
            let (kind, base, bases): (_, _, &[&str]) = match wheels {
                Wheels::Bike => ("bike", "double", &[]),
                Wheels::Car { base, rear } => ("car", carbody::closest(base, &[if rear { carbody::FOUR_DOORS } else { CARS[0] }, "boxville"]).unwrap_or(CARS[0]), CARS),
                Wheels::Other => ("car", CARS[0], CARS),
            };
            let (yft, s) = cars[n];
            let hi = all.iter().find(|(p, h)| h.strip_suffix("_hi") == Some(s.as_str()) && split(p).0 == split(yft).0).map(|h| h.0.to_string());
            // the file's name is GTA V's, so what is made from it goes by another one
            let from = From::Vehicle { meta: None, handling: None, yft: yft.to_string(), hi, model: "car".into() };
            out.push(Item { kind, title: title(s), name: free(&name_of_car(s), 15, taken), shown: title(s), base: base.into(), bases, colour: Some(COLOUR), secs: 18, why: (wheels == Wheels::Other).then_some(TRUCK), from });
        })?;
        let damaged = whole < cars.len();
        Ok((out, damaged.then_some(DAMAGED).or(unreadable.then_some(UNREADABLE))))
    }

    /// A truck can say it is a car. Its body has wheels in the middle, which no vehicle it could be built on has. A car
    /// with doors at the back goes on the one that has them too.
    fn look_at_bodies(&self, cars: &mut [Item]) -> Result<()> {
        let left = cars.iter().enumerate().filter(|(_, c)| c.why.is_none()).filter_map(|(n, c)| match &c.from {
            From::Vehicle { yft, .. } => Some((n, yft.clone())),
            _ => None,
        }).collect();
        self.each_body(left, |n, b| {
            // one that doesn't read gets its reason when it is converted
            let Ok((v, _)) = ytd::blocks(b) else { return };
            let has = |name: &[u8]| v.windows(name.len()).any(|w| w == name);
            if has(b"wheel_lm") || has(b"wheel_rm") {
                cars[n].why = Some(TRUCK);
            } else if cars[n].kind == "car" && has(b"door_dside_r") && has(b"door_pside_r") {
                cars[n].base = carbody::FOUR_DOORS.into();
            }
        })
    }

    /// Gives `look` each of these files that can be read, with its number. It unpacks a few at a time.
    fn each_body(&self, mut left: Vec<(usize, String)>, mut look: impl FnMut(usize, &[u8])) -> Result<()> {
        let sizes: HashMap<&str, u64> = self.files.iter().rev().filter_map(|i| match i.kind {
            Kind::Resource { virt, phys, .. } => Some((i.path.as_str(), virt.saturating_add(phys))),
            _ => None,
        }).collect();
        while !left.is_empty() {
            let mut room = AT_A_TIME;
            let fit = left.iter().take_while(|(_, p)| {
                let size = sizes.get(p.as_str()).copied().unwrap_or(0);
                let fits = size <= room;
                room = room.saturating_sub(size);
                fits
            }).count().max(1);
            let now: Vec<_> = left.drain(..fit).collect();
            let want: Vec<String> = now.iter().map(|n| n.1.clone()).collect();
            for ((n, _), b) in now.iter().zip(gta5::take_readable(self.path, &want)?) {
                if let Some(b) = b {
                    look(*n, &b);
                }
            }
        }
        Ok(())
    }

    /// The whole peds, and whether there are clothes for one.
    fn peds(&self, all: &[pedmod::Found], taken: &mut BTreeSet<String>) -> (Vec<Item>, bool) {
        let has_map = self.of(".ymap").chain(self.of(".ytyp")).next().is_some();
        let (mut whole, mut clothes) = (Vec::new(), false);
        for f in all {
            // a map has models in a .ydd too
            if !f.pieces && has_map && f.yft.is_none() && f.ymt.is_none() {
                continue;
            }
            let head = || f.ydds.iter().filter_map(|y| stem(y, ".ydd")).any(|s| ydd::component(&s).is_some_and(|c| c.0 == 0));
            // the online characters' clothes: `mp_m_freemode_01^jbib_000_u.ydd`
            let online = ["mp_m_freemode_01", "mp_f_freemode_01"].iter().any(|n| f.name.starts_with(n)) || f.ydds.iter().any(|y| y.contains('^'));
            if !f.body || online || (f.pieces && f.yft.is_none() && !head()) {
                clothes = true;
            } else {
                whole.push(f);
            }
        }
        // a mod often has the same ped again in an archive
        whole.sort_by_key(|f| (in_archive(&f.ydds[0]), f.yft.is_none()));
        let mut seen = HashSet::new();
        whole.retain(|f| seen.insert((plain(&f.name, 24), f.size)));
        let out = whole.into_iter().map(|f| {
            let mut name = plain(&f.name, 24);
            if name.is_empty() {
                name = "ped".into();
            }
            // GTA V's names say it: `a_f_y_beach_01`
            let mut parts = f.name.split('_');
            let woman = matches!(parts.next(), Some("a" | "g" | "s" | "u" | "mp")) && parts.next() == Some("f");
            let base = if woman { WOMAN } else { MAN };
            Item { kind: "ped", title: title(&name), name: free(&name, 24, taken), shown: String::new(), base: base.into(), bases: &[MAN, WOMAN], colour: None, secs: 35, why: None, from: From::Ped { at: pedmod::at(f) } }
        }).collect();
        (out, clothes)
    }

    /// The map, or why the map files of the mod are none that can be added.
    fn map(&self, taken: &mut BTreeSet<String>) -> (Option<Item>, Option<&'static str>) {
        let models: HashSet<u32> = self.of(".ydr").filter(|(i, _)| ours(i, crate::ydr::YDR)).map(|(_, s)| joaat(&s)).collect();
        let (mut placed, mut types, mut maps, mut unread) = (Vec::new(), HashMap::new(), Vec::new(), false);
        for (i, s) in self.of(".ymap").chain(self.of(".ytyp")) {
            match self.bytes.get(&i.path).map(|b| ymap::read(b)) {
                Some(Ok(ymap::File::Map(m))) => {
                    maps.push((in_archive(&i.path), s));
                    placed.extend(m.entities.iter().map(|e| e.archetype));
                }
                Some(Ok(ymap::File::Types(t))) => t.archetypes.into_iter().for_each(|a| {
                    types.entry(a.name).or_insert(a);
                }),
                _ => unread = true,
            }
        }
        if maps.is_empty() {
            return (None, (unread && !self.enhanced() && self.of(".ymap").next().is_some()).then_some(DAMAGED));
        }
        // a building's rooms have things of their own, and so on
        let mut seen = HashSet::new();
        let mut own = false;
        while let Some(a) = placed.pop().filter(|_| !own) {
            if !seen.insert(a) {
                continue;
            }
            own = models.contains(&a);
            if let Some(t) = types.get(&a) {
                own |= models.contains(&t.asset);
                if let Some(i) = &t.interior {
                    placed.extend(i.entities.iter().map(|e| e.archetype));
                    placed.extend(i.sets.iter().flat_map(|s| &s.1).map(|e| e.1.archetype));
                }
            }
        }
        if !own {
            return (None, Some(match () {
                _ if !models.is_empty() => REPLACES_MODEL,
                _ if self.enhanced() => ENHANCED,
                _ => MOVES,
            }));
        }
        // one file of each name: a map that is there twice would stand there twice
        let mut files: BTreeMap<String, &gta5::Item> = BTreeMap::new();
        for (end, version) in [(".ymap", ymap::MAP), (".ytyp", ymap::MAP), (".ydr", crate::ydr::YDR), (".ydd", crate::ydr::YDR), (".yft", crate::yft::YFT), (".ybn", crate::zbn::YBN), (".ytd", ytd::YTD)] {
            for (i, s) in self.of(end).filter(|(i, _)| ours(i, version)) {
                let had = files.entry(format!("{s}{end}")).or_insert(i);
                if in_archive(&had.path) && !in_archive(&i.path) {
                    *had = i;
                }
            }
        }
        maps.sort();
        let given = plain(&self.name, 24);
        let base = if given.is_empty() || given == "dlc" { &maps[0].1 } else { &self.name };
        let mut name = plain(base, 24);
        if name.is_empty() {
            name = "map".into();
        }
        let from = From::Map { files: files.into_values().map(|i| i.path.clone()).collect() };
        (Some(Item { kind: "map", title: title(&name), name: free(&name, 24, taken), shown: String::new(), base: String::new(), bases: &[], colour: None, secs: 5, why: None, from }), None)
    }

    /// The handling of a mod that has nothing else.
    fn handlings(&self, taken: &mut BTreeSet<String>) -> Vec<Item> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        let mut metas = self.metas();
        metas.sort_by_key(|m| in_archive(m.0));
        for (path, text) in &metas {
            let Ok(doc) = roxmltree::Document::parse(text) else { continue };
            let names = names_of_handlings(&doc);
            let item = |title: String, name: String, car: Option<String>| Item { kind: "handling", title, name, shown: String::new(), base: String::new(), bases: &[], colour: None, secs: 10, why: None, from: From::Handling { meta: path.to_string(), car } };
            if names.len() > MOST_HANDLINGS {
                if seen.insert(String::new()) {
                    out.push(item(fill(MANY_CARS, &[("n", &names.len().to_string())]), free("handling", 24, taken), None));
                }
                continue;
            }
            for n in names {
                if seen.insert(n.to_ascii_lowercase()) {
                    let name = Some(plain(&n, 24)).filter(|p| !p.is_empty()).unwrap_or_else(|| "handling".into());
                    out.push(item(n.clone(), free(&name, 24, taken), Some(n)));
                }
            }
        }
        out
    }

    /// Whether the mod's models are all of another version than GTA V Legacy's.
    fn enhanced(&self) -> bool {
        let mut models = [(".ydr", crate::ydr::YDR), (".ydd", crate::ydr::YDR), (".yft", crate::yft::YFT)].into_iter().flat_map(|(end, v)| self.of(end).filter(|(i, _)| matches!(i.kind, Kind::Resource { .. })).map(move |(i, _)| ours(i, v))).peekable();
        models.peek().is_some() && models.all(|ours| !ours)
    }

    /// Whether there is a script for GTA V, and whether there is a plugin that isn't one.
    fn programs(&self) -> (bool, bool) {
        let hook = |b: &[u8]| b.windows(11).any(|w| w == b"ScriptHookV");
        let read = |end| self.of(end).filter_map(|(i, _)| self.bytes.get(&i.path)).map(|b| hook(b)).collect::<Vec<_>>();
        let (asi, dll) = (read(".asi"), read(".dll"));
        (asi.iter().chain(&dll).any(|h| *h), asi.iter().any(|h| !h))
    }

    /// Whether there is an archive that is not one of GTA V's, and not inside one.
    fn has_gta6_archive(&self) -> bool {
        // one in a zip is not unpacked to look: GTA VI's can be many GB
        let is = |i: &gta5::Item| std::fs::File::open(self.path.join(&i.path)).map_or(true, |mut f| {
            let mut head = [0; 4];
            f.read_exact(&mut head).is_ok() && &head == b"9FPR"
        });
        self.of(".rpf").any(|(i, _)| matches!(i.kind, Kind::File(n) if n >= 16) && !in_archive(&i.path) && is(i))
    }
}

/// The names in a handling.meta, none for any other file.
fn names_of_handlings(doc: &roxmltree::Document) -> Vec<String> {
    handling::items(doc).into_iter().map(|i| handling::text(&i, "handlingName")).filter(|n| !n.is_empty()).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::gta5::tests::archive;
    use crate::mods::tests::a_zip;
    use crate::ymap::tests::{thing, Made, V};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A folder with what was dropped, gone at the end of the test.
    struct Dropped(PathBuf);

    impl Drop for Dropped {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    type Files = Vec<(&'static str, Vec<u8>)>;

    fn dropped(files: &[(&str, Vec<u8>)]) -> Dropped {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("vicerpf-gta5mod-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (p, b) in files {
            let p = dir.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        }
        Dropped(dir)
    }

    fn found(files: &[(&str, Vec<u8>)]) -> Found {
        find(&dropped(files).0).unwrap()
    }

    fn items(files: &[(&str, Vec<u8>)]) -> Vec<Item> {
        match found(files) {
            Found::Items(i) => i,
            other => panic!("{other:?}"),
        }
    }

    #[track_caller]
    fn refused(files: &[(&str, Vec<u8>)], why: &str) {
        assert_eq!(found(files), Found::No(why.into()));
    }

    fn zipped(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let d = dropped(&[]);
        let z = d.0.join("a.zip");
        a_zip(&z, &files.iter().map(|(n, b)| (*n, b.as_slice())).collect::<Vec<_>>());
        std::fs::read(z).unwrap()
    }

    /// A resource of `version` that holds `text`.
    pub(crate) fn part(version: u32, text: &str) -> Vec<u8> {
        ytd::resource(version, text.as_bytes().to_vec(), vec![1])
    }

    /// An archive as GTA V's, of loose files.
    fn rpf(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let word = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let all: Vec<_> = files.iter().map(|(n, b)| match b.starts_with(&gta5::RSC7.to_le_bytes()) {
            true => {
                let v = word(b, 4);
                (*n, &b[..], Some((word(b, 8) | (v >> 4) << 28, word(b, 12) | v << 28)))
            }
            false => (*n, &b[..], None),
        }).collect();
        archive(&all)
    }

    pub(crate) fn vehicles(cars: &[(&str, &str, &str, &str)]) -> Vec<u8> {
        let one = |(model, name, ty, class): &(&str, &str, &str, &str)| format!("<Item><modelName>{model}</modelName><handlingId>{model}</handlingId><gameName>{name}</gameName><type>{ty}</type><vehicleClass>{class}</vehicleClass></Item>");
        format!("<CVehicleModelInfo__InitDataList><InitDatas>{}</InitDatas></CVehicleModelInfo__InitDataList>", cars.iter().map(one).collect::<String>()).into_bytes()
    }

    fn handling_of(cars: &[String]) -> Vec<u8> {
        let one = |c: &String| format!("<Item type=\"CHandlingData\"><handlingName>{c}</handlingName><fMass value=\"1500\"/></Item>");
        format!("<CHandlingDataMgr><HandlingData>{}</HandlingData></CHandlingDataMgr>", cars.iter().map(one).collect::<String>()).into_bytes()
    }

    const CAR: &str = "VEHICLE_TYPE_CAR";

    fn car(model: &'static str) -> Files {
        vec![("mod/data/vehicles.meta", vehicles(&[(model, "COOLCAR", CAR, "VC_SPORT")])), ("mod/data/handling.meta", handling_of(&[model.to_uppercase()]))]
    }

    /// A map file that places these archetypes.
    pub(crate) fn ymap_of(archetypes: &[u32]) -> Vec<u8> {
        let mut m = Made::default();
        let all = archetypes.iter().map(|a| m.put("CEntityDef", thing(*a, [1.0, 2.0, 3.0], u32::MAX))).collect();
        let root = m.put("CMapData", vec![("name", V::N(7)), ("parent", V::N(0)), ("entities", V::P(all))]);
        m.file(root)
    }

    /// A types file with the archetype `name`, whose model is `asset`.
    fn ytyp_of(name: u32, asset: u32) -> Vec<u8> {
        let mut m = Made::default();
        let a = m.put("CBaseArchetypeDef", vec![("name", V::N(name)), ("assetName", V::N(asset)), ("assetType", V::N(2)), ("lodDist", V::F(vec![150.0])), ("textureDictionary", V::N(0))]);
        let root = m.put("CMapTypes", vec![("name", V::N(5)), ("archetypes", V::P(vec![a]))]);
        m.file(root)
    }

    #[test]
    fn a_car_in_a_zip_is_found_with_its_files() {
        let mut files = car("coolcar");
        files.extend([("mod/stream/coolcar.yft", part(162, "chassis")), ("mod/stream/coolcar_hi.yft", part(162, "chassis")), ("mod/stream/coolcar.ytd", part(13, "")), ("__MACOSX/mod/data/._vehicles.meta", vec![0; 40])]);
        let got = items(&[("Cool Car v2.zip", zipped(&files))]);
        let at = |p: &str| format!("Cool Car v2.zip/mod/{p}");
        let from = From::Vehicle { meta: Some(at("data/vehicles.meta")), handling: Some(at("data/handling.meta")), yft: at("stream/coolcar.yft"), hi: Some(at("stream/coolcar_hi.yft")), model: "coolcar".into() };
        assert_eq!(got, [Item { kind: "car", title: "Coolcar".into(), name: "coolcar".into(), shown: "Coolcar".into(), base: "banshee".into(), bases: &["banshee", "feroci", "boxville"], colour: Some("#c81e1e"), secs: 18, why: None, from }]);
        let j = got[0].json(3);
        assert_eq!((&j["n"], &j["kind"], &j["colour"], &j["why"], j.get("at")), (&3.into(), &"car".into(), &"#c81e1e".into(), &serde_json::Value::Null, None));
        // how long its name can be, which is more for what is no vehicle
        assert_eq!(j["most"], 15);
        assert_eq!(Item { from: From::Ped { at: String::new() }, ..got[0].clone() }.json(0)["most"], 24);
    }

    #[test]
    fn a_van_a_motorbike_and_a_truck_are_told_apart() {
        let meta = vehicles(&[("myvan", "My Van", CAR, "VC_VAN"), ("mybike", "BIKE", "VEHICLE_TYPE_BIKE", "VC_MOTORCYCLE"), ("mytruck", "", CAR, "VC_INDUSTRIAL"), ("hidden", "", CAR, "VC_SPORT"), ("myboat", "", "VEHICLE_TYPE_BOAT", "VC_BOAT"), ("nobody", "", CAR, "VC_SPORT"), ("mysedan", "", CAR, "VC_SEDAN"), ("mybus", "", CAR, "VC_VAN")]);
        let doors = "door_dside_f door_dside_r door_pside_r";
        let files = [("m/vehicles.meta", meta), ("m/myvan.yft", part(162, "")), ("m/mybike.yft", part(162, "")), ("m/mytruck.yft", part(162, "")), ("m/hidden.yft", part(162, "wheel_lf wheel_lm1")), ("m/myboat.yft", part(162, "")), ("m/mysedan.yft", part(162, doors)), ("m/mybus.yft", part(162, doors))];
        let got: Vec<_> = items(&files).into_iter().map(|i| (i.kind, i.shown, i.base, i.bases.len(), i.why.is_some())).collect();
        let want = |k, s: &str, b: &str, n, w| (k, s.to_string(), b.to_string(), n, w);
        assert_eq!(got, [want("van", "My Van", "boxville", 3, false), want("bike", "Mybike", "double", 0, false), want("car", "Mytruck", "banshee", 3, true), want("car", "Hidden", "banshee", 3, true), want("car", "Myboat", "banshee", 3, true), want("car", "Mysedan", "feroci", 3, false), want("van", "Mybus", "boxville", 3, false)]);
        refused(&[("m/vehicles.meta", vehicles(&[("t", "", CAR, "VC_SERVICE")])), ("m/t.yft", part(162, ""))], TRUCK);
    }

    /// A mod with its files loose and in an archive has each car once, from outside the archive.
    #[test]
    fn a_car_that_is_there_twice_is_one() {
        let meta = vehicles(&[("coolcar", "", CAR, "VC_SPORT")]);
        let dlc = rpf(&[("vehicles.meta", meta.clone()), ("coolcar.yft", part(162, ""))]);
        let got = items(&[("mod/dlc.rpf", dlc.clone()), ("mod/loose/vehicles.meta", meta), ("mod/loose/coolcar.yft", part(162, ""))]);
        assert!(matches!(&got[..], [Item { from: From::Vehicle { meta, yft, .. }, .. }] if meta.as_deref() == Some("mod/loose/vehicles.meta") && yft == "mod/loose/coolcar.yft"), "{got:?}");
        let got = items(&[("dlc.rpf", dlc)]);
        assert!(matches!(&got[..], [Item { from: From::Vehicle { yft, .. }, .. }] if yft == "dlc.rpf/coolcar.yft"), "{got:?}");
    }

    /// A body with these wheels, 2.75 m between its axles or `base`.
    fn body(wheels: &[&str], base: f32) -> Vec<u8> {
        let at = |n: &str| [if n.contains("_l") { -0.75 } else { 0.75 }, if n.ends_with('f') { base } else { 0.0 }, 0.25];
        let mut bones = vec![("chassis", -1, [0.0; 3])];
        bones.extend(wheels.iter().map(|n| (*n, 0, at(n))));
        crate::yft::tests::only_bones(&bones)
    }

    const FOUR: [&str; 4] = ["wheel_lf", "wheel_lr", "wheel_rf", "wheel_rr"];

    /// A mod that replaces a car of GTA V has only the body, and that is a new car here.
    #[test]
    fn a_body_that_replaces_a_car_is_a_new_one() {
        let four = body(&FOUR, 2.75);
        let handling = handling_of(&["OLDCAR".into()]);
        // the more detailed file beside it, a tuning part, a handling that isn't used
        let files = [("m/x/oldcar_hi.yft", four.clone()), ("m/x/oldcar.yft", four.clone()), ("m/x/oldcar_bumper.yft", body(&[], 0.0)), ("m/x/oldcar.ytd", part(13, "")), ("m/handling.meta", handling)];
        let from = |yft: &str, hi: Option<&str>| From::Vehicle { meta: None, handling: None, yft: yft.into(), hi: hi.map(str::to_string), model: "car".into() };
        let item = |t: &str, n: &str, base: &str, from| Item { kind: "car", title: t.into(), name: n.into(), shown: t.into(), base: base.into(), bases: &["banshee", "feroci", "boxville"], colour: Some("#c81e1e"), secs: 18, why: None, from };
        assert_eq!(items(&files), [item("Oldcar", "oldcar", "banshee", from("m/x/oldcar.yft", Some("m/x/oldcar_hi.yft")))]);
        // twice: the loose one, whose folder has no more detailed one
        let dlc = rpf(&[("oldcar.yft", four.clone()), ("oldcar_hi.yft", four.clone())]);
        assert_eq!(items(&[("a.rpf", dlc.clone()), ("z/oldcar.yft", four.clone())]), [item("Oldcar", "oldcar", "banshee", from("z/oldcar.yft", None))]);
        assert_eq!(items(&[("a.rpf", dlc)]), [item("Oldcar", "oldcar", "banshee", from("a.rpf/oldcar.yft", Some("a.rpf/oldcar_hi.yft")))]);
        // the space between the axles picks what it is built on
        assert_eq!(items(&[("m/big_van.yft", body(&FOUR, 3.5))]), [item("Big Van", "big_van", "boxville", from("m/big_van.yft", None))]);
        // and so do doors at the back, but not on something as long as a van
        let doors = |base| body(&[&FOUR[..], &["door_dside_r", "door_pside_r"]].concat(), base);
        for (base, on) in [(2.4, "feroci"), (3.1, "feroci"), (3.5, "boxville")] {
            assert_eq!(items(&[("m/sedan.yft", doors(base))]), [item("Sedan", "sedan", on, from("m/sedan.yft", None))]);
        }
        // only the more detailed one, and only a part
        refused(&[("m/oldcar_hi.yft", four.clone())], REPLACES_CAR);
        refused(&[("m/oldcar_bumper.yft", body(&[], 0.0))], REPLACES_CAR);
        // one that can't be read could be the whole car, so it isn't called a part. Beside a car it is left out
        let broken = ("m/broken.yft", part(162, "wheel_lf"));
        refused(std::slice::from_ref(&broken), UNREADABLE);
        refused(&[("m/oldcar_bumper.yft", body(&[], 0.0)), broken.clone()], UNREADABLE);
        // a new download can only help with one that doesn't unpack
        let short = ("m/short.yft", four[..four.len() / 2].to_vec());
        refused(std::slice::from_ref(&short), DAMAGED);
        refused(&[broken.clone(), short.clone()], DAMAGED);
        assert_eq!(items(&[short, ("m/oldcar.yft", four.clone())]), [item("Oldcar", "oldcar", "banshee", from("m/oldcar.yft", None))]);
        assert_eq!(items(&[broken, ("m/oldcar.yft", four.clone())]), [item("Oldcar", "oldcar", "banshee", from("m/oldcar.yft", None))]);
        // with a new car in the mod it is left alone
        let mut both = car("coolcar");
        both.extend([("mod/coolcar.yft", part(162, "")), ("mod/replace/oldcar.yft", four)]);
        assert_eq!(items(&both).into_iter().map(|i| i.name).collect::<Vec<_>>(), ["coolcar"]);
    }

    #[test]
    fn bodies_are_told_apart_by_their_wheels() {
        let six = body(&[&FOUR[..], &["wheel_lm1", "wheel_rm1"]].concat(), 3.5);
        let got: Vec<_> = items(&[("m/a.yft", body(&FOUR, 2.75)), ("m/b.yft", body(&FOUR[..2], 1.4)), ("m/c.yft", six.clone())]).into_iter().map(|i| (i.kind, i.shown, i.base, i.bases.len(), i.why)).collect();
        let want = |k, s: &str, b: &str, n, w| (k, s.to_string(), b.to_string(), n, w);
        assert_eq!(got, [want("car", "A", "banshee", 3, None), want("bike", "B", "double", 0, None), want("car", "C", "banshee", 3, Some(TRUCK))]);
        refused(&[("m/c.yft", six)], TRUCK);
    }

    #[test]
    fn a_ped_is_found_whole() {
        let whole = |folder: &str| ["head_000_r", "uppr_000_u", "lowr_000_u"].map(|p| (format!("{folder}/{p}.ydd"), part(165, "")));
        let mut files: Vec<_> = whole("mod/cool_man").to_vec();
        files.extend([("mod/a_f_y_vr_01.ydd".into(), part(165, "")), ("mod/a_f_y_vr_01.yft".into(), part(162, ""))]);
        files.push(("mod/dlc.rpf".into(), rpf(&[("a_f_y_vr_01.ydd", part(165, "")), ("a_f_y_vr_01.yft", part(162, ""))])));
        let files: Vec<_> = files.iter().map(|(p, b)| (p.as_str(), b.clone())).collect();
        let mut got: Vec<_> = items(&files).into_iter().map(|i| (i.kind, i.title, i.name, i.base, i.from)).collect();
        got.sort_by(|a, b| a.2.cmp(&b.2));
        let want = |t: &str, n: &str, b: &str, at: &str| ("ped", t.to_string(), n.to_string(), b.to_string(), From::Ped { at: at.into() });
        assert_eq!(got, [want("A F Y Vr 01", "a_f_y_vr_01", "a woman", "mod/a_f_y_vr_01.ydd"), want("Cool Man", "cool_man", "a man", "mod/cool_man/")]);
    }

    #[test]
    fn clothes_are_no_ped() {
        refused(&[("mod/hair/hair_000_u.ydd", part(165, ""))], CLOTHES);
        refused(&[("mod/tops/uppr_000_u.ydd", part(165, ""))], CLOTHES);
        refused(&[("mod/mp_m_freemode_01_x/head_000_r.ydd", part(165, "")), ("mod/mp_m_freemode_01_x/uppr_000_u.ydd", part(165, ""))], CLOTHES);
        refused(&[("mod/mp_m_freemode_01^jbib_000_u.ydd", part(165, ""))], CLOTHES);
    }

    #[test]
    fn a_map_with_its_own_models_is_found() {
        let types = ytyp_of(joaat("my_wall"), joaat("my_house"));
        let files = [("My Map/stream/my_house.ydr", part(165, "")), ("My Map/stream/my_house.ytd", part(13, "")), ("My Map/a.ymap", ymap_of(&[joaat("my_wall")])), ("My Map/a.ytyp", types), ("My Map/dlc.rpf", rpf(&[("my_house.ydr", part(165, "")), ("a.ymap", ymap_of(&[joaat("my_wall")]))]))];
        let got = items(&files);
        let own = ["a.ymap", "a.ytyp", "stream/my_house.ydr", "stream/my_house.ytd"].map(|f| format!("My Map/{f}")).to_vec();
        assert_eq!(got, [Item { kind: "map", title: "My Map".into(), name: "my_map".into(), shown: String::new(), base: String::new(), bases: &[], colour: None, secs: 5, why: None, from: From::Map { files: own } }]);
        assert_eq!(got[0].json(0)["at"], "-2426.2 -5771.2 3.12");
        // a drop of loose files goes by the map file's name
        let loose = items(&[("a_model.ydr", part(165, "")), ("big_hall.ymap", ymap_of(&[joaat("a_model")]))]);
        assert_eq!((loose[0].name.as_str(), loose[0].title.as_str()), ("big_hall", "Big Hall"));
    }

    #[test]
    fn a_map_without_a_new_model_is_refused() {
        refused(&[("m/a.ymap", ymap_of(&[5]))], MOVES);
        refused(&[("m/a.ymap", ymap_of(&[5])), ("m/prop.ydr", part(165, ""))], REPLACES_MODEL);
        refused(&[("m/a.ymap", ymap_of(&[joaat("prop")])), ("m/prop.ydr", part(159, ""))], ENHANCED);
        refused(&[("m/a.ymap", part(2, "nothing"))], DAMAGED);
        refused(&[("m/a.ymap.xml", b"<CMapData/>".to_vec()), ("m/prop.ydr", part(165, ""))], XML_MAP);
        refused(&[("m/a.ymap.xml", b"<CMapData/>".to_vec())], XML_MAP);
    }

    #[test]
    fn handling_is_found_when_there_is_nothing_else() {
        let names = |n: usize| (0..n).map(|i| format!("CAR{i}")).collect::<Vec<_>>();
        let got = items(&[("m/handling.meta", handling_of(&names(2)))]);
        let from = |n: &str| From::Handling { meta: "m/handling.meta".into(), car: Some(n.into()) };
        assert_eq!(got.iter().map(|i| (i.kind, i.name.as_str(), i.from.clone())).collect::<Vec<_>>(), [("handling", "car0", from("CAR0")), ("handling", "car1", from("CAR1"))]);
        let got = items(&[("m/handling.meta", handling_of(&names(21)))]);
        assert!(matches!(&got[..], [Item { from: From::Handling { car: None, .. }, title, .. }] if title == "21 cars"), "{got:?}");
        // with a file of a car's body it only changes that car
        refused(&[("m/handling.meta", handling_of(&names(1))), ("m/car0.yft", body(&[], 0.0))], REPLACES_CAR);
    }

    #[test]
    fn what_cannot_be_added_says_why() {
        refused(&[("m/oldcar.yft", body(&[], 0.0)), ("m/oldcar.ytd", part(13, ""))], REPLACES_CAR);
        refused(&[("m/w_pi_pistol.ydr", part(165, ""))], WEAPON);
        refused(&[("m/prop_bench.ydr", part(165, ""))], REPLACES_MODEL);
        refused(&[("m/vehicles.meta", vehicles(&[("coolcar", "", CAR, "VC_SPORT")])), ("m/coolcar.yft", part(171, ""))], ENHANCED);
        let mut locked = rpf(&[("a.txt", vec![1; 20])]);
        locked[12..16].copy_from_slice(&0x0FFF_FFF9u32.to_le_bytes());
        refused(&[("dlc.rpf", locked)], ENCRYPTED);
        let whole = zipped(&[("a.txt", vec![7; 5000])]);
        refused(&[("a.zip", whole[..whole.len() / 2].to_vec())], DAMAGED);
        refused(&[("a.zip", b"<html>not found</html>".to_vec())], DAMAGED);
        refused(&[("dlc.rpf", b"<html>not found</html>".to_vec())], DAMAGED);
        // the bit that says a file has a password, in the file's own header and in the list at the end
        let mut secret = whole;
        let list = secret.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        secret[6] |= 1;
        secret[list + 8] |= 1;
        refused(&[("a.zip", secret)], PASSWORD);
        refused(&[("a.rar", b"Rar!\x1A\x07\x01\x00".to_vec())], PACKED);
        refused(&[("m/trainer.asi", b"MZ ScriptHookV.dll".to_vec())], SCRIPT);
        refused(&[("m/script.dll", b"MZ ScriptHookVDotNet3".to_vec())], SCRIPT);
        refused(&[("m/script.cs", b"using GTA;".to_vec())], SCRIPT);
        refused(&[("m/readme.txt", b"hello".to_vec())], NOTHING);
        refused(&[], NOTHING);
    }

    #[test]
    fn a_mod_for_gta_vi_is_known() {
        assert_eq!(found(&[("a.zip", zipped(&[("vicerpf-mod.json", b"{}".to_vec())]))]), Found::GtaVi);
        assert_eq!(found(&[("m/plugin.asi", b"MZ ViceHook".to_vec())]), Found::GtaVi);
        assert_eq!(found(&[("m/data.rpf", b"9FPR and the rest of it".to_vec())]), Found::GtaVi);
    }

    #[test]
    fn names_fit_the_game() {
        assert_eq!((plain("Cool Car (v2)", 24), plain("--\u{dc}n\u{ef}", 24), plain("a_long_name_here", 7), plain("dlc.rpf", 24)), ("cool_car_v2".into(), "n".into(), "a_long".into(), "dlc".into()));
        let mut taken = BTreeSet::new();
        assert_eq!([(); 3].map(|_| free("fifteen_letters", 15, &mut taken)), ["fifteen_letters", "fifteen_lette_2", "fifteen_lette_3"]);
        // a name that reads as a number, and one Windows keeps
        for (model, name) in [("0xabc", "car_0xabc"), ("con", "car_con")] {
            // in a zip: Windows has no file con.yft
            let got = items(&[("m.zip", zipped(&[("vehicles.meta", vehicles(&[(model, "", CAR, "VC_SPORT")])), (format!("{model}.yft").as_str(), part(162, ""))]))]);
            assert_eq!(got[0].name, name);
        }
    }
}
