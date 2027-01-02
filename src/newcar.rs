//! A new car made from one the game has: the mod folder with its record, kit, layout, class items, handling, shown name
//! and models under a name of its own. The functions on bytes take one file each, so another source of cars can use them.

use crate::modpack::resource_file;
use crate::{catalog, lang, mods, pso, Ctx};
use anyhow::{bail, ensure, Context, Result};
use rayon::prelude::*;
use roxmltree::{Document, Node};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::Path;
use vicerpf_core::hash::{joaat, name64};
use vicerpf_core::rpf::{Archive, Entry};
use vicerpf_core::write;

/// The archive with every car's records.
pub const METADATA: &str = "packs.rpf/packs/base/data/vehicles/vehicle_metadata.rpf";
const HANDLING: &str = "data.rpf/data/vehiclehandling.zmt";
const TEXTS: &str = "data.rpf/data/lang/american_final.rpf";
const CLASSES: &str = "levels.rpf/levels/americas/vehicles/";

// item types
const CAR: &str = "_0xE59AA857";
const KIT: &str = "_0x78814510";
const LAYOUT: &str = "_0x51019114";
const PART: &str = "_0x0CAEF606";
const ELEMENT: &str = "_0x77F2B89E";
/// A wrap: its `data` names its picture, an item of the car's vehicleinfostr.
const WRAP: &str = "_0x44CC9D8C";
const CLASS_ITEMS: [&str; 2] = ["_0x35113883", "_0x06B510A2"];
// lists
const ITEMS: &str = "_0xB411FA7E";
const HANDLINGS: &str = "_0xD7D2768D";
const STOCK_CARS: &str = "_0x8FAF0800";
/// The files with car records the game reads, in vehiclecontent.
const CAR_FILES: &str = "_0xBDA5F9F5";
const CLASS_FILES: &str = "_0x7DF6A53C";
/// Two more lists of car names in vehiclecontent, by their paths under the root: the light files, and a priority list.
const NAMED_IN: [&str; 2] = ["_0x413E2BC6/Item/_0x478ACA9A", "_0x38C23167/Item/_0x2FD9EC14"];
/// Fields that name data the stock car shares, such as another car's or a sound: the new car keeps the stock car's name
/// in them, because nothing with its own name is there.
const KEPT: [&str; 3] = ["_0x907E59CD", "_0x1D2A64A8", "_0x30EEAC0E"];
/// The other files a car can have in its folder. Its record holds the hash of the path of each but the last.
const OTHER_FILES: [&str; 4] = ["vehicleinfostr", "hullinfo", "handlinginfo", "lights"];
// fields
const MODEL_NAME: &str = "_0x0B939623";
const TEXTURE_NAME: &str = "_0xC07308CA";
const CAR_HANDLING: &str = "_0xEC41BD9C";
const GAME_NAME: &str = "_0x120E5836";
const CLASS: &str = "_0x886C418D";
const KIT_CAR: &str = "_0x9629979A";
const LABEL: &str = "_0x73B59518";
const LAYOUT_KIT: &str = "_0x7204A391";
const HANDLING_NAME: &str = "_0x93DB5464";
const HANDLING_PARENT: &str = "_0x49A01A86";
const HANDLING_RECORDS: &str = "_0x41C8DEC7";
const LAYOUT_PARTS: &str = "_0xE89B8540";
const LAYOUT_COLOUR: &str = "_0x5BDC13E3";
const KIT_PARTS: &str = "_0x381BAF1B";
const ELEMENT_MODEL: &str = "_0x8605BF0E";

/// The game's number plates and their frames are parts in a file all cars share. A layout of a car names one of each, or
/// `NO_PLATE`, or none.
const PLATES: &str = "_common/plates";
const PLATE_SLOTS: [&str; 2] = ["0xA239AC32", "0xE6190438"];
const NO_PLATE: &str = "0x6ACCED78";

/// The hash of an item without a name, and of a field that names nothing.
const NO_NAME: &str = "0x00000000";

/// A field by its plain name, as the XML shows it without a name list.
fn tag(name: &str) -> String {
    format!("_0x{:08X}", joaat(name))
}

/// A name's hash as a field of text or a number shows it.
fn hash(name: &str) -> String {
    format!("0x{:08X}", joaat(name))
}

/// A model's name64 as its field shows it: the eight bytes as they are stored.
fn model_hex(name: &str) -> String {
    name64(name).to_le_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

fn kit_name(new: &str) -> String {
    format!("{new}_kit")
}

fn layout_name(new: &str) -> String {
    format!("{new}_layout")
}

/// The part that holds the car's body, and the element in it that names the model.
fn chassis_name(new: &str) -> String {
    format!("{new}_chassis")
}

fn body_name(new: &str) -> String {
    format!("{new}_body")
}

/// The new car's own name for an item the donor has as `old`, a hash as the XML shows it. None for an item without a name.
fn own_name(new: &str, old: &str) -> Option<u32> {
    let old = u32::from_str_radix(old.strip_prefix("0x")?, 16).ok().filter(|h| *h != 0)?;
    Some(joaat(&format!("{new}_{old:08x}")))
}

/// The text label of the new car's shown name, in its kit.
pub fn label(new: &str) -> String {
    format!("{new}_name")
}

/// Every text label the new car names: its kit's, and its own name, which its record's game name is.
fn labels(new: &str) -> [String; 2] {
    [new.to_string(), label(new)]
}

pub fn check_name(new: &str) -> Result<()> {
    let fits = (1..=15).contains(&new.len()) && new.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    ensure!(fits, "{new:?} can't be a car's name: use 1 to 15 of a-z, 0-9 and _");
    ensure!(crate::safe(new) == new, "{new:?} can't be a car's name: Windows keeps it for a device");
    let hash = new.strip_prefix("0x").is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()));
    ensure!(!hash, "{new:?} can't be a car's name: it reads as a number, not a name");
    Ok(())
}

/// A data file as XML with every name and hash as a number, so the same file reads the same with any name list.
/// `d` is an ordinary file, or a resource as a loose file (RSC8), as `Game::load` gives it.
fn xml(d: &[u8]) -> Result<String> {
    let (virt, body) = resource_file(d.to_vec());
    pso::to_xml(&body, virt.unwrap_or(0), &crate::psin::Dict(&|_: u32| None))?.context("not a data file vicerpf reads")
}

/// `d` with the edited `x` put in: a resource comes back as a loose one (RSC8), any other file as it is.
fn put(d: &[u8], x: &str) -> Result<Vec<u8>> {
    let (virt, body) = resource_file(d.to_vec());
    let Some(virt) = virt else { return pso::apply(d, 0, x) };
    ensure!(d.starts_with(b"RSC8"), "a sized resource file (VRES): give a loose one, as `cat --loose` writes it");
    let new = pso::apply(&body, virt, x)?;
    // the physical block keeps its length
    let virt = (virt + new.len() as u64).checked_sub(body.len() as u64).context("the changed resource is too short")?;
    write::loose_resource(&d[8..16], &new, Some(virt))
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(name))
}

fn text<'a>(n: Node<'a, '_>, name: &str) -> &'a str {
    child(n, name).and_then(|c| c.text()).unwrap_or("").trim()
}

/// The typed items of the root's list `list`.
fn items<'a, 'i>(doc: &'a Document<'i>, list: &str) -> Result<Vec<Node<'a, 'i>>> {
    let l = child(doc.root_element(), list).with_context(|| format!("it has no list {list}"))?;
    Ok(l.children().filter(Node::is_element).collect())
}

fn is(n: &Node, ty: &str) -> bool {
    n.attribute("type") == Some(ty)
}

/// Changes to parts of an XML text that don't overlap.
#[derive(Default)]
struct Edits(Vec<(Range<usize>, String)>);

impl Edits {
    /// Gives the field `name` of `item` a new text.
    fn set(&mut self, item: Node, name: &str, value: &str) -> Result<()> {
        let f = child(item, name).with_context(|| format!("the item has no field {name}"))?;
        let attrs: String = f.attributes().map(|a| format!(" {}=\"{}\"", a.name(), a.value())).collect();
        self.0.push((f.range(), format!("<{name}{attrs}>{value}</{name}>")));
        Ok(())
    }

    /// Gives each text in `item` that is a name in `names` the new one, but for those in a field of `KEPT`.
    fn names(&mut self, item: Node, names: &HashMap<&str, String>) {
        for t in item.descendants().filter(Node::is_text) {
            if let Some(new) = names.get(t.text().unwrap_or("").trim()) {
                if !t.ancestors().any(|a| KEPT.contains(&a.tag_name().name())) {
                    self.0.push((t.range(), new.clone()));
                }
            }
        }
    }

    /// Gives an `<Item>` of a plain list a new text.
    fn put(&mut self, item: Node, value: &str) {
        self.0.push((item.range(), format!("<Item>{value}</Item>")));
    }

    fn delete(&mut self, item: Node) {
        let at = item.range().start + 1 + item.tag_name().name().len();
        self.0.push((at..at, " delete=\"1\"".into()));
    }

    fn apply(mut self, text: &str) -> String {
        self.0.sort_by_key(|e| std::cmp::Reverse(e.0.start));
        let mut s = text.to_string();
        for (r, new) in self.0 {
            s.replace_range(r, &new);
        }
        s
    }
}

/// Puts `new` where the bytes of `old` are in `d`, at every fourth byte. Returns how often.
fn swap<const N: usize>(d: &mut [u8], old: [u8; N], new: [u8; N]) -> usize {
    let at: Vec<usize> = (0..d.len()).step_by(4).filter(|o| d[*o..].starts_with(&old)).collect();
    for o in &at {
        d[*o..*o + N].copy_from_slice(&new);
    }
    at.len()
}

/// Gives a file the new car's name wherever it has the donor's as a model or as a hash.
fn rename(d: &mut [u8], donor: &str, new: &str) -> usize {
    swap(d, name64(donor).to_le_bytes(), name64(new).to_le_bytes()) + swap(d, joaat(donor).to_le_bytes(), joaat(new).to_le_bytes())
}

/// A car's own file with its record, a kit and a layout, cut and renamed.
#[derive(Debug)]
pub struct Info {
    pub bytes: Vec<u8>,
    /// the class number the game sorts the car under
    pub class: u32,
    /// the pictures its wraps name, still under the donor's names
    pictures: HashSet<String>,
}

/// The car record of `donor` in its file.
fn car_record<'a, 'i>(list: &[Node<'a, 'i>], donor: &str) -> Option<Node<'a, 'i>> {
    list.iter().copied().find(|i| is(i, CAR) && text(*i, MODEL_NAME).eq_ignore_ascii_case(donor))
}

/// The texts of `fields` in the car record of `donor`, empty where it has none.
pub fn record(d: &[u8], donor: &str, fields: &[&str]) -> Result<Vec<String>> {
    let x = xml(d)?;
    let doc = Document::parse(&x)?;
    let car = car_record(&items(&doc, ITEMS)?, donor).with_context(|| format!("it has no car record of {donor}"))?;
    Ok(fields.iter().map(|f| text(car, f).to_string()).collect())
}

/// What a car with a body of its own has different from its donor.
#[derive(Default)]
pub struct Own {
    /// fields of the car record, with their new text
    pub record: Vec<(String, String)>,
    /// the body colour, ARGB
    pub colour: Option<u32>,
    /// the slots whose part the new body already has in it, as their hash: the layout loses it
    pub without: Vec<u32>,
    /// the shop loses every part that has a model, but for the chassis: they are made for the donor's body
    pub bare: bool,
    /// the car keeps the donor's wraps, under names of its own. They are made for the donor's body, so only a car with
    /// that body can have them
    pub wraps: bool,
    /// the types of record the changes in `handling` need: one the donor's handling lacks comes from its nearest parent
    pub records: Vec<&'static str>,
    /// changes to the new handling record
    pub handling: Vec<Value>,
}

/// The entries of the plain list `l` of an item, none where it has no such list.
fn entries<'a, 'i>(n: Node<'a, 'i>, l: &str) -> impl Iterator<Item = Node<'a, 'i>> {
    child(n, l).into_iter().flat_map(|c| c.children()).filter(Node::is_element)
}

/// The names of the wraps in a car's file, and of every item that names one of them, straight or through another item.
/// The game loads and drops their pictures with the car. A copy that shares a picture's name with its donor can be left
/// with the picture of a car that is gone, and the game crashes on it. So a new car has none of these under the donor's
/// names. A name of 0 is no name: every empty field reads the same.
fn wraps<'a>(list: &[Node<'a, '_>]) -> HashSet<&'a str> {
    let name = tag("name");
    let real = |n: &&str| !n.is_empty() && *n != NO_NAME;
    let mut out: HashSet<&str> = list.iter().filter(|i| is(i, WRAP)).map(|i| text(*i, &name)).filter(real).collect();
    loop {
        let named = |i: &Node| i.descendants().any(|f| f.is_element() && (f.parent() != Some(*i) || !f.has_tag_name(name.as_str())) && f.text().is_some_and(|t| out.contains(t.trim())));
        let own = |i: &Node| [CAR, KIT, LAYOUT].iter().any(|t| is(i, t));
        let more: Vec<&str> = list.iter().filter(|i| !own(i) && named(i)).map(|i| text(*i, &name)).filter(|n| real(n) && !out.contains(n)).collect();
        if more.is_empty() {
            return out;
        }
        out.extend(more);
    }
}

/// The items of `list` whose name is in `among` and that `from` names, straight or through another one of them, without
/// those in `keep`.
fn reached<'a, 'i>(list: &[Node<'a, 'i>], keep: &[Node<'a, 'i>], from: Vec<&'a str>, among: &HashSet<&str>) -> Vec<Node<'a, 'i>> {
    let name = tag("name");
    let (mut out, mut seen, mut todo) = (Vec::new(), HashSet::new(), from);
    while let Some(n) = todo.pop() {
        if !among.contains(n) || !seen.insert(n) {
            continue;
        }
        for i in list.iter().filter(|i| text(**i, &name) == n && !keep.contains(i)) {
            out.push(*i);
            todo.extend(texts(*i));
        }
    }
    out
}

/// Every text in an item.
fn texts<'a>(i: Node<'a, '_>) -> Vec<&'a str> {
    i.descendants().filter(Node::is_text).filter_map(|t| t.text()).map(str::trim).collect()
}

/// The new car's own names for `items`, by the names they have.
fn own_names<'a>(items: &[Node<'a, '_>], new: &str) -> HashMap<&'a str, String> {
    let name = tag("name");
    items.iter().filter_map(|i| { let old = text(*i, &name); Some((old, format!("0x{:08X}", own_name(new, old)?))) }).collect()
}

/// Gives the new car a chassis part and a body element of its own, which name its own model: the donor's name the
/// donor's. Returns where the two are in `list`.
fn own_body(e: &mut Edits, list: &[Node], layout: Node, donor: &str, new: &str, own: &Own) -> Result<[usize; 2]> {
    let (name, elements) = (tag("name"), tag("elements"));
    let of = |n: Node<'_, '_>, l: &str| -> Vec<String> { entries(n, l).map(|i| i.text().unwrap_or("").trim().to_string()).collect() };
    let worn = of(layout, LAYOUT_PARTS);
    let body = list.iter().position(|i| is(i, ELEMENT) && text(*i, ELEMENT_MODEL) == model_hex(donor)).with_context(|| format!("it has no element with the model of {donor}: pick another donor"))?;
    let body_id = text(list[body], &name);
    let part = list.iter().position(|i| is(i, PART) && worn.iter().any(|w| w == text(*i, &name)) && of(*i, &elements).iter().any(|x| x == body_id));
    let part = part.with_context(|| format!("its layout has no part with the body of {donor}: pick another donor"))?;
    e.set(list[body], &name, &hash(&body_name(new)))?;
    e.set(list[body], ELEMENT_MODEL, &model_hex(new))?;
    e.set(list[part], &name, &hash(&chassis_name(new)))?;
    for i in entries(list[part], &elements).filter(|i| i.text().unwrap_or("").trim() == body_id) {
        e.put(i, &hash(&body_name(new)));
    }
    if let Some(c) = own.colour {
        e.set(layout, LAYOUT_COLOUR, &c.to_string())?;
    }
    Ok([body, part])
}

/// The number plates and the frames in the game's shared file, each kind in the order of `PLATE_SLOTS`. A part without an
/// element draws nothing and is left out.
fn plate_parts(d: &[u8]) -> Result<[HashSet<String>; 2]> {
    let x = xml(d)?;
    let doc = Document::parse(&x)?;
    let list = items(&doc, ITEMS)?;
    let (name, slot) = (tag("name"), tag("slot"));
    let of = |s: &str| list.iter().filter(|i| is(i, PART) && text(**i, &slot) == s && entries(**i, &tag("elements")).next().is_some()).map(|i| text(*i, &name).to_string()).collect();
    Ok(PLATE_SLOTS.map(of))
}

/// What `layout` has to name to have a number plate, when it has none: the plate of the first of `others` with one, and
/// its frame when `layout` has no frame. The game takes a stock car's layout by chance, and only some have no plate. A
/// new car has just one.
fn plate_for<'a>(layout: Node, others: &[Node<'a, '_>], plates: &[HashSet<String>; 2]) -> Vec<&'a str> {
    fn of<'a>(l: Node<'a, '_>, kind: &HashSet<String>) -> Option<&'a str> {
        entries(l, LAYOUT_PARTS).filter_map(|i| i.text()).map(str::trim).find(|t| kind.contains(*t))
    }
    let [plate, frame] = plates;
    if of(layout, plate).is_some() {
        return Vec::new();
    }
    let Some((from, p)) = others.iter().find_map(|l| Some((*l, of(*l, plate)?))) else { return Vec::new() };
    let frame = if of(layout, frame).is_some() { None } else { of(from, frame) };
    [Some(p), frame].into_iter().flatten().collect()
}

/// `donor`'s vehicleinfo cut to its record, its first kit that has a layout and that kit's first layout, all three
/// under `new`'s names. Everything else in them stays the donor's, but for the wraps and what `own` changes. The wraps go,
/// or with `own.wraps` come along: each one the car, its kit or its layout names, and the parts it is in. A layout without
/// one of `plates` gets that of another layout of the kit.
pub fn info(d: &[u8], donor: &str, new: &str, own: Option<&Own>, plates: &[HashSet<String>; 2]) -> Result<Info> {
    let x = xml(d)?;
    let doc = Document::parse(&x)?;
    let list = items(&doc, ITEMS)?;
    let car = car_record(&list, donor).with_context(|| format!("it has no car record of {donor}"))?;
    let kits: Vec<_> = list.iter().copied().filter(|i| is(i, KIT) && text(*i, KIT_CAR) == model_hex(donor)).collect();
    ensure!(!kits.is_empty(), "it has no kit of {donor}: pick another car to copy");
    let name = tag("name");
    // In cometretro, declasse500, devanity, hermes, jugular and stallion a layout's label is the same value as the name of a
    // part with a wrap, and `Edits::names` would rename it. It is never the first layout, the one taken here.
    let layout = |kit: Node| list.iter().copied().find(|i| is(i, LAYOUT) && text(*i, LAYOUT_KIT) == text(kit, &name));
    let (kit, layout) = kits.iter().find_map(|k| Some((*k, layout(*k)?))).with_context(|| format!("it has no layout for a kit of {donor}: pick another car to copy"))?;

    let mut e = Edits::default();
    let mut keep = vec![car, kit, layout];
    // the parts the car loses, and the one that gets a new name
    let (wraps, mut without, mut chassis) = (wraps(&list), Vec::new(), None);
    // the items with a wrap that it keeps, and their new names
    let (mut wrapped, mut names) = (Vec::new(), HashMap::new());
    if let Some(own) = own {
        let [body, part] = own_body(&mut e, &list, layout, donor, new, own)?;
        keep.extend([list[body], list[part]]);
        if own.wraps {
            wrapped = reached(&list, &keep, keep.iter().flat_map(|i| texts(*i)).collect(), &wraps);
            names = own_names(&wrapped, new);
            // these two have a name of their own already
            names.retain(|n, _| ![body, part].iter().any(|i| text(list[*i], &name) == *n));
        }
        // the part stays, so a wrap in it goes on its own. A wrap in the body element stops the copy below.
        let body = text(list[body], &name);
        for i in entries(list[part], &tag("elements")) {
            let t = i.text().unwrap_or("").trim();
            if t != body && wraps.contains(t) && !names.contains_key(t) {
                e.delete(i);
            }
        }
        chassis = Some(text(list[part], &name));
        let slot = tag("slot");
        without.extend(list.iter().filter(|i| is(i, PART) && own.without.iter().any(|s| text(**i, &slot) == format!("0x{s:08X}"))).map(|i| text(*i, &name)));
        for (f, v) in &own.record {
            e.set(car, f, v)?;
        }
    }
    // Only the kit loses these. The layout has none to lose on the double, the one donor for this: its other parts there
    // have no element or are in the game's shared files, and those are rims, tyres and the like.
    let mut worn = Vec::new();
    if own.is_some_and(|o| o.bare) {
        worn.extend(list.iter().filter(|i| is(i, PART) && entries(**i, &tag("elements")).next().is_some()).map(|i| text(*i, &name)).filter(|n| !n.is_empty()));
    }
    let others: Vec<_> = list.iter().copied().filter(|i| is(i, LAYOUT) && text(*i, LAYOUT_KIT) == text(kit, &name)).collect();
    let plate = plate_for(layout, &others, plates);
    if let (Some(last), false) = (entries(layout, LAYOUT_PARTS).last(), plate.is_empty()) {
        let (end, n) = (last.range().end, entries(layout, LAYOUT_PARTS).count() + plate.len());
        e.0.push((end..end, plate.iter().map(|p| format!("<Item new=\"1\">{p}</Item>")).collect()));
        let list = child(layout, LAYOUT_PARTS).and_then(|l| l.attribute_node("n")).context("its layout has a list of parts without a length")?;
        e.0.push((list.range_value(), n.to_string()));
    }
    for (at, l) in [(kit, KIT_PARTS), (layout, LAYOUT_PARTS)] {
        for i in entries(at, l) {
            let t = i.text().unwrap_or("").trim();
            if at == layout && !plate.is_empty() && t == NO_PLATE {
                e.delete(i);
            } else if chassis == Some(t) {
                e.put(i, &hash(&chassis_name(new)));
            } else if wraps.contains(t) && !names.contains_key(t) || at == layout && without.contains(&t) || at == kit && worn.contains(&t) {
                e.delete(i);
            }
        }
    }
    let pictures = wrapped.iter().filter(|i| is(i, WRAP)).map(|i| text(*i, &tag("data")).to_string()).collect();
    keep.extend(&wrapped);
    keep.iter().for_each(|i| e.names(*i, &names));
    for i in &list {
        if !keep.contains(i) {
            e.delete(*i);
        }
    }
    for f in [MODEL_NAME, TEXTURE_NAME] {
        ensure!(child(car, f).is_some_and(|c| c.attribute("hex").is_none()), "the {f} of {donor} is not text: pick another car to copy");
        e.set(car, f, new)?;
    }
    e.set(car, CAR_HANDLING, &hash(new))?;
    e.set(car, GAME_NAME, &hash(new))?;
    e.set(kit, &name, &hash(&kit_name(new)))?;
    e.set(kit, KIT_CAR, &model_hex(new))?;
    e.set(kit, LABEL, &hash(&label(new)))?;
    e.set(layout, &name, &hash(&layout_name(new)))?;
    e.set(layout, LAYOUT_KIT, &hash(&kit_name(new)))?;
    e.set(layout, &tag("handling"), &hash(new))?;
    let class = own.and_then(|o| o.record.iter().find(|r| r.0 == CLASS)).map_or(text(car, CLASS), |r| &r.1);
    let class = class.parse().context("the car's class is not a number")?;
    let cut = put(d, &e.apply(&x))?;
    let made = xml(&cut)?;
    for i in items(&Document::parse(&made)?, ITEMS)? {
        if let Some(f) = i.descendants().find(|f| f.is_element() && f.text().is_some_and(|t| wraps.contains(t.trim()))) {
            bail!("the {} of {donor} names a wrap in {}, and it can't have a name of its own there: pick another car to copy", i.attribute("type").unwrap_or("item"), f.tag_name().name());
        }
    }
    // the handling and model names below the layout, and what the cut leaves in the file
    let mut bytes = cut.clone();
    rename(&mut bytes, donor, new);
    Ok(Info { bytes: put_back(&cut, bytes, &KEPT)?, class, pictures })
}

/// Gives `fields` of `d`, and everything in them, the text they have in `before`, the same file before `rename`.
fn put_back(before: &[u8], d: Vec<u8>, fields: &[&str]) -> Result<Vec<u8>> {
    let (old, x) = (xml(before)?, xml(&d)?);
    let texts = |x: &str| -> Result<Vec<Range<usize>>> {
        let doc = Document::parse(x)?;
        let own = doc.descendants().filter(|n| n.is_text() && n.ancestors().any(|a| fields.contains(&a.tag_name().name())));
        Ok(own.map(|n| n.range()).collect())
    };
    let (was, now) = (texts(&old)?, texts(&x)?);
    ensure!(was.len() == now.len(), "the new names change how the file reads: use another name");
    let mut e = Edits::default();
    e.0.extend(now.into_iter().zip(was).filter(|(n, w)| x[n.clone()] != old[w.clone()]).map(|(n, w)| (n, old[w].to_string())));
    if e.0.is_empty() {
        return Ok(d);
    }
    put(&d, &e.apply(&x))
}

/// A class file cut to the items of `donor`, under `new`'s name.
pub fn class(d: &[u8], donor: &str, new: &str) -> Result<Vec<u8>> {
    let x = xml(d)?;
    let doc = Document::parse(&x)?;
    let (name, own) = (tag("name"), model_hex(donor));
    let (mut e, mut kept) = (Edits::default(), Vec::new());
    for i in items(&doc, ITEMS)? {
        if text(i, &name) == own {
            e.set(i, &name, &model_hex(new))?;
            kept.push(i.attribute("type").unwrap_or(""));
        } else {
            e.delete(i);
        }
    }
    for t in CLASS_ITEMS {
        ensure!(kept.contains(&t), "it has no {t} of {donor}");
    }
    own_models(put(d, &e.apply(&x))?, donor, new)
}

/// One of the files the game loads and drops with a car, cut to the items under the car's own name and the pictures the
/// new car's wraps name, which get names of `new`. Any other item has a name the donor's own file also has, and the game
/// can keep the one of the two that is dropped first. Also returns the new names of the pictures, by their old ones.
fn own_items(d: &[u8], donor: &str, new: &str, pictures: &HashSet<String>) -> Result<(Vec<u8>, HashMap<String, String>)> {
    let x = xml(d)?;
    let doc = Document::parse(&x)?;
    let (name, own) = (tag("name"), model_hex(donor));
    let list = items(&doc, ITEMS)?;
    let mut e = Edits::default();
    let (mut keep, other): (Vec<_>, Vec<_>) = list.iter().copied().partition(|i| text(*i, &name) == own);
    ensure!(!keep.is_empty(), "it has no item of {donor}: pick another car to copy");
    if other.is_empty() {
        return Ok((d.to_vec(), HashMap::new()));
    }
    // a picture that names another item of the file takes it along
    let among: HashSet<_> = other.iter().map(|i| text(*i, &name)).filter(|n| !n.is_empty() && *n != NO_NAME).collect();
    let shown = reached(&list, &keep, among.iter().copied().filter(|n| pictures.contains(*n)).collect(), &among);
    let names = own_names(&shown, new);
    keep.extend(shown);
    keep.iter().for_each(|i| e.names(*i, &names));
    other.iter().filter(|i| !keep.contains(i)).for_each(|i| e.delete(*i));
    Ok((put(d, &e.apply(&x))?, names.into_iter().map(|(old, new)| (old.to_string(), new)).collect()))
}

/// Gives the wraps in a new car's file the new names of their pictures. A picture that isn't in the donor's own file keeps
/// its name.
fn own_pictures(d: &[u8], names: &HashMap<String, String>) -> Result<Vec<u8>> {
    let x = xml(d)?;
    let doc = Document::parse(&x)?;
    let data = tag("data");
    let mut e = Edits::default();
    for i in items(&doc, ITEMS)?.into_iter().filter(|i| is(i, WRAP)) {
        if let Some(n) = names.get(text(i, &data)) {
            e.set(i, &data, n)?;
        }
    }
    put(d, &e.apply(&x))
}

/// Gives the items of a light file names of the new car, where they have a plain name. The new car's parts go on naming
/// the donor's lights: the game always has those loaded. A light without a name stays without one.
fn own_lights(d: &mut [u8], new: &str) -> Result<()> {
    let x = xml(d)?;
    let doc = Document::parse(&x)?;
    let name = tag("name");
    for i in items(&doc, ITEMS)? {
        let old = text(i, &name);
        if let Some(n) = own_name(new, old) {
            swap(d, u32::from_str_radix(&old[2..], 16)?.to_le_bytes(), n.to_le_bytes());
        }
    }
    xml(d).context("it can't be read once its lights have names of the new car: pick another car to copy")?;
    Ok(())
}

/// The near, middle and far model of a car, as its class item lists them.
fn model_list(car: &str) -> Vec<u8> {
    ["_hi", "_mid", ""].iter().flat_map(|part| name64(&format!("{car}{part}")).to_le_bytes()).collect()
}

/// The class item of `donor` lists the car's three models by name. With the donor's names left in it the game draws only
/// the far model of `new`, at every distance.
fn own_models(d: Vec<u8>, donor: &str, new: &str) -> Result<Vec<u8>> {
    let kind: Vec<u8> = d.iter().skip(8).take(8).copied().collect();
    let (virt, mut body) = resource_file(d);
    let old = model_list(donor);
    let at: Vec<usize> = (0..body.len()).step_by(8).filter(|o| body[*o..].starts_with(&old)).collect();
    ensure!(at.len() == 1, "it lists the near, middle and far model of {donor} {} times, not once", at.len());
    body[at[0]..at[0] + old.len()].copy_from_slice(&model_list(new));
    match virt {
        Some(v) => write::loose_resource(&kind, &body, Some(v)),
        None => {
            pso::checksum(&mut body);
            Ok(body)
        }
    }
}

/// The name of the handling record `donor` uses, as its car record has it.
pub fn handling_name(donor: &Donor) -> Result<String> {
    Ok(record(&donor.info, &donor.name, &[CAR_HANDLING])?.remove(0))
}

/// The typed records of the handling item `i`.
fn kids<'a, 'i>(i: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    child(i, HANDLING_RECORDS).into_iter().flat_map(|l| l.children()).filter(Node::is_element)
}

/// The record of type `ty` that the handling item `of` takes from its nearest parent that has one.
fn inherited<'a, 'i>(list: &[Node<'a, 'i>], of: Node<'a, 'i>, ty: &str) -> Option<Node<'a, 'i>> {
    // one name can be there twice, and parents in a ring end
    let (mut seen, mut todo) = (HashSet::from([text(of, HANDLING_NAME)]), VecDeque::from([text(of, HANDLING_PARENT)]));
    while let Some(name) = todo.pop_front() {
        if name.is_empty() || name == NO_NAME || !seen.insert(name) {
            continue;
        }
        for i in list.iter().filter(|i| text(**i, HANDLING_NAME) == name) {
            if let Some(k) = kids(*i).find(|k| is(k, ty)) {
                return Some(k);
            }
            todo.push_back(text(*i, HANDLING_PARENT));
        }
    }
    None
}

/// A patch that adds the handling records named `record` again under `new`. `record` is what the car record of `donor`
/// has in `CAR_HANDLING`: for some stock cars it is not the car's own name. A record only holds what differs from its
/// parent. Of each type in `need` it doesn't have, the copy gets the whole one of the nearest parent that has it. A type no
/// parent has stays away.
pub fn handling_patch(d: &[u8], donor: &str, record: &str, need: &[&str], new: &str) -> Result<Value> {
    let x = xml(d)?;
    let doc = Document::parse(&x)?;
    let list = items(&doc, HANDLINGS)?;
    let types = |i: Node| kids(i).filter_map(|k| k.attribute("type")).map(str::to_string).collect::<Vec<_>>();
    // the game's file has the types in one order in every item
    let before = |a: &str, b: &str| {
        list.iter().any(|i| {
            let t = types(*i);
            t.iter().position(|t| t == a).is_some_and(|p| t[p..].iter().any(|t| t == b))
        })
    };
    ensure!(!list.iter().any(|i| text(*i, HANDLING_NAME) == hash(new)), "it already has a handling record named {new}: use another name");
    let mut patches = Vec::new();
    for i in list.iter().filter(|i| text(**i, HANDLING_NAME) == record) {
        let mut e = Edits::default();
        e.set(*i, HANDLING_NAME, &hash(new))?;
        let mut all: Vec<Node> = kids(*i).collect();
        let had = all.len();
        for t in need {
            if !all.iter().any(|k| is(k, t)) {
                if let Some(k) = inherited(&list, *i, t) {
                    let at = all.iter().position(|o| before(t, o.attribute("type").unwrap_or_default())).unwrap_or(all.len());
                    all.insert(at, k);
                }
            }
        }
        if let Some(l) = child(*i, HANDLING_RECORDS).filter(|_| all.len() > had) {
            let whole: String = all.iter().map(|k| &x[k.range()]).collect();
            e.0.push((l.range(), format!("<{HANDLING_RECORDS} n=\"{}\">{whole}</{HANDLING_RECORDS}>", all.len())));
        }
        let at = i.range().start;
        for (r, _) in &mut e.0 {
            *r = r.start - at..r.end - at;
        }
        let item = e.apply(&x[i.range()]);
        patches.push(json!({ "xpath": format!("/*/{HANDLINGS}"), "add": item }));
    }
    ensure!(!patches.is_empty(), "it has no handling record {record}, the one {donor} uses: pick another car to copy");
    Ok(json!({ "patches": patches }))
}

/// The first of the class files that has the items of `name` with its model. Each of `files` comes with its path.
fn first_class<T>(name: &str, files: impl Iterator<Item = (T, String, Result<Vec<u8>>)>) -> Result<(T, Vec<u8>)> {
    let mut why = Vec::new();
    for (of, path, d) in files {
        let d = d?;
        match class(&d, name, name) {
            Ok(_) => return Ok((of, d)),
            Err(e) => why.push(format!("{path}: {e:#}")),
        }
    }
    let why = if why.is_empty() { String::new() } else { format!(" ({})", why.join("; ")) };
    bail!("no class file under {CLASSES} has {name} with its model{why}: pick another car to copy")
}

/// The lists in `NAMED_IN` that have `car`, each by its path in the content list `d`. The path finds the list by the
/// car's name in it, so it still fits after another mod adds or removes a list.
fn named_in(d: &[u8], car: &str) -> Result<Vec<String>> {
    let x = xml(d)?;
    let doc = Document::parse(&x)?;
    let mut on = Vec::new();
    for (outer, inner) in NAMED_IN.iter().filter_map(|l| l.split_once("/Item/")) {
        let lists = child(doc.root_element(), outer).into_iter().flat_map(|l| l.children()).filter_map(|i| child(i, inner));
        let mut names = lists.flat_map(|l| l.children()).filter(Node::is_element).filter_map(|i| i.text()).map(str::trim);
        if let Some(n) = names.find(|n| n.eq_ignore_ascii_case(car) || *n == hash(car)) {
            on.push(format!("{outer}/Item/{inner}[Item='{n}']"));
        }
    }
    Ok(on)
}

/// A patch that puts `new` and its files on the game's lists of cars, car files and class files, and on `lists`, the
/// ones in `NAMED_IN` that have the donor.
pub fn content_patch(new: &str, lists: &[String]) -> Value {
    let add = |list: &str, item: &str| json!({ "xpath": format!("/*/{list}"), "add": format!("<Item>{item}</Item>") });
    let mut patches = vec![add(CAR_FILES, &format!("{new}/vehicleinfo")), add(CLASS_FILES, &format!("{new}/vehicleclass")), add(STOCK_CARS, new)];
    patches.extend(lists.iter().map(|l| add(l, new)));
    json!({ "patches": patches })
}

/// The cars the content list patch `d` adds, each by its folder.
pub fn cars_added(d: &[u8]) -> Vec<String> {
    let Ok(v) = serde_json::from_slice::<Value>(d) else { return Vec::new() };
    let mut out = Vec::new();
    for p in v["patches"].as_array().into_iter().flatten() {
        if !p["xpath"].as_str().is_some_and(|x| x.contains(CAR_FILES)) {
            continue;
        }
        let Some(add) = p["add"].as_str() else { continue };
        let whole = format!("<r>{add}</r>");
        let Ok(doc) = Document::parse(&whole) else { continue };
        let names = doc.root_element().children().filter_map(|i| i.text()?.trim().strip_suffix("/vehicleinfo").map(str::to_ascii_lowercase));
        out.extend(names);
    }
    out
}

/// Where in a mod the patch of the content list is.
pub fn content_file() -> String {
    format!("{METADATA}/vehiclecontent.zmt{}", crate::patch::SUFFIX)
}

/// What a car in the game is made of.
pub struct Donor {
    pub name: String,
    /// its vehicleinfo, a loose resource (RSC8) in the game
    pub info: Vec<u8>,
    pub class: Vec<u8>,
    /// the other files of its folder it has, by their name in `OTHER_FILES`
    pub other: Vec<(String, Vec<u8>)>,
    /// the lists in `NAMED_IN` that have it, by their paths
    pub lists: Vec<String>,
    /// the number plates and their frames of all cars, as `plate_parts` gives them
    pub plates: [HashSet<String>; 2],
    pub handling: Vec<u8>,
    /// each model as a loose file, by what its name has after the car's (`.zft`, `_mid.zft`, `_hi.zft`)
    pub models: Vec<(String, Vec<u8>)>,
}

/// A mod folder that isn't written yet.
pub struct Package {
    pub name: String,
    pub shown: String,
    pub class: u32,
    /// every file but the manifest, by its place in the folder
    pub files: BTreeMap<String, Vec<u8>>,
}

/// The mod for a car `new`, shown as `shown`, with everything `donor` has, but for what `own` changes.
pub fn package(donor: &Donor, new: &str, shown: &str, own: Option<&Own>) -> Result<Package> {
    check_name(new)?;
    ensure!(!shown.trim().is_empty() && !shown.contains(char::is_control), "the shown name is empty or has a line break or another control character: give --shown one line of text");
    let from = &donor.name;
    let mut info = info(&donor.info, from, new, own, &donor.plates).with_context(|| format!("{METADATA}/{from}/vehicleinfo.zmt"))?;
    let class = class(&donor.class, from, new).with_context(|| format!("the class file of {from}"))?;
    let mut files = BTreeMap::new();
    let pretty = |v: &Value| -> Result<Vec<u8>> { Ok((serde_json::to_string_pretty(v)? + "\n").into_bytes()) };
    files.insert(content_file(), pretty(&content_patch(new, &donor.lists))?);
    // each is stored as a file of its own kind: a car's own file is a resource, a class file an ordinary file like the
    // content list
    let mut own_files = Vec::new();
    for (file, bytes) in &donor.other {
        let at = || format!("{METADATA}/{from}/{file}.zmt");
        let lights = file == "lights";
        let mut bytes = bytes.clone();
        if lights {
            own_lights(&mut bytes, new).with_context(at)?;
        } else {
            let (cut, names) = own_items(&bytes, from, new, &info.pictures).with_context(at)?;
            bytes = cut;
            if !names.is_empty() {
                info.bytes = own_pictures(&info.bytes, &names).with_context(|| format!("{METADATA}/{from}/vehicleinfo.zmt"))?;
            }
        }
        let named = rename(&mut bytes, from, new) > 0;
        let path = |car: &str| joaat(&format!("{car}/{file}")).to_le_bytes();
        let known = swap(&mut info.bytes, path(from), path(new)) > 0;
        ensure!(lights || named && known, "{} does not have the name of its car, or the car's record does not name it: pick another car to copy", at());
        own_files.push((file.as_str(), bytes, format!("{from}/{file}.zmt")));
    }
    own_files.push(("vehicleinfo", info.bytes, format!("{from}/vehicleinfo.zmt")));
    own_files.push(("vehicleclass", class, "vehiclecontent.zmt".into()));
    for (file, bytes, like) in own_files {
        files.insert(format!("{METADATA}/{new}/{file}.zmt"), bytes);
        files.insert(format!("{METADATA}/{new}/{file}.zmt.like"), (like + "\n").into_bytes());
    }
    let need = own.map_or(&[][..], |o| &o.records[..]);
    let mut handling = handling_patch(&donor.handling, from, &handling_name(donor)?, need, new).context(HANDLING)?;
    if let (Some(own), Some(p)) = (own, handling["patches"].as_array_mut()) {
        p.extend(own.handling.iter().cloned());
    }
    files.insert(format!("{HANDLING}{}", crate::patch::SUFFIX), pretty(&handling)?);
    files.insert(format!("{TEXTS}/global.json"), pretty(&json!(labels(new).map(|l| (l, shown)).into_iter().collect::<BTreeMap<_, _>>()))?);
    for (rest, bytes) in &donor.models {
        files.insert(format!("stream/{new}{rest}"), bytes.clone());
    }
    Ok(Package { name: new.into(), shown: shown.into(), class: info.class, files })
}

/// Refuses an output folder that holds something, or a file.
pub(crate) fn check_out(out: &Path) -> Result<()> {
    if let Ok(m) = std::fs::symlink_metadata(out) {
        ensure!(m.is_dir(), "{} is a file: give -o a new folder", out.display());
        ensure!(std::fs::read_dir(out)?.next().is_none(), "{} already holds something: give -o a new folder, or empty that one yourself", out.display());
    }
    Ok(())
}

impl Package {
    pub fn json(&self, out: &Path, from: &str) -> Value {
        json!({ "mod": out.display().to_string(), "car": self.name, "from": from, "shown": self.shown, "class": self.class, "files": self.files.keys().collect::<Vec<_>>() })
    }

    /// Says what to do with the folder.
    pub fn next(&self, root: &Path, out: &Path) {
        println!("Put it in the game with: vicerpf mod install \"{}\" \"{}\"", root.display(), out.display());
    }

    fn manifest(&self, build: &str) -> Value {
        json!({
            "name": self.name,
            "version": "1.0.0",
            "author": "",
            "description": format!("Adds the car {}", self.name),
            "build": build,
            "cars": [{ "name": self.name, "shown": self.shown, "class": self.class }],
            "files": self.files.keys().collect::<Vec<_>>(),
        })
    }

    /// Writes the folder, all of it or nothing: it is made beside `out` and then gets its name.
    pub fn write(&self, out: &Path, build: &str) -> Result<()> {
        check_out(out)?;
        let mut name = out.file_name().with_context(|| format!("{}: not a folder's name", out.display()))?.to_os_string();
        name.push(format!(".partial-{}", std::process::id()));
        let tmp = out.with_file_name(name);
        let fill = || -> Result<()> {
            let manifest = (serde_json::to_string_pretty(&self.manifest(build))? + "\n").into_bytes();
            for (rel, bytes) in self.files.iter().map(|(f, b)| (f.as_str(), b)).chain([(mods::MANIFEST, &manifest)]) {
                let p = tmp.join(rel);
                std::fs::create_dir_all(p.parent().unwrap())?;
                std::fs::write(&p, bytes).with_context(|| format!("writing {}", p.display()))?;
            }
            if out.is_dir() {
                std::fs::remove_dir(out)?;
            }
            mods::patiently(|| std::fs::rename(&tmp, out)).with_context(|| format!("writing {}", out.display()))
        };
        let made = std::fs::create_dir_all(out.parent().unwrap()).and_then(|_| std::fs::create_dir(&tmp)).with_context(|| format!("making {}", tmp.display()));
        made?;
        let r = fill();
        if r.is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        r
    }
}

/// The label the nested archive `label` has when no name list knows it.
fn hashed(label: &str) -> Option<String> {
    let (top, path) = label.split_once('/')?;
    Some(format!("{top}/{:016x}.rpf", name64(path.strip_suffix(".rpf")?)))
}

/// The game's archives a car is read from.
pub struct Game<'a> {
    ctx: &'a Ctx,
    root: &'a Path,
    archives: Vec<Archive>,
}

impl<'a> Game<'a> {
    pub fn open(ctx: &'a Ctx, root: &'a Path) -> Result<Self> {
        let mut archives = ctx.archives(root)?;
        // without a name list a nested archive is labelled by its hash
        let known = catalog::vehicle_archives().map(|a| format!("{CLASSES}{a}.rpf")).chain([METADATA.to_string()]);
        let known: HashMap<String, String> = known.filter_map(|l| Some((hashed(&l)?, l))).collect();
        for a in &mut archives {
            if let Some(l) = known.get(&a.label.replace('\\', "/").to_ascii_lowercase()) {
                a.label = l.clone();
            }
        }
        Ok(Self { ctx, root, archives })
    }

    fn archive(&self, label: &str) -> Result<&Archive> {
        self.archives.iter().find(|a| a.label.replace('\\', "/").eq_ignore_ascii_case(label)).with_context(|| format!("{} has no {label}", self.root.display()))
    }

    /// Whether `e` is `stem` with the platform's extension for `rest` (`ft`: `.zft` on Xbox).
    fn is(&self, e: &Entry, stem: &str, rest: &str) -> bool {
        e.name == name64(stem) && e.ty.and_then(|t| self.ctx.exe.ext(t)).is_some_and(|x| x.trim_start_matches('.') == self.ctx.exe.platform.ext(rest)[1..].to_string())
    }

    fn find<'b>(&self, a: &'b Archive, stem: &str, rest: &str) -> Option<&'b Entry> {
        a.entries.iter().find(|e| self.is(e, stem, rest))
    }

    /// An entry's contents, a resource as a loose one, which says where its virtual block ends.
    fn load(&self, a: &Archive, e: &Entry) -> Result<Vec<u8>> {
        let d = a.read(&self.ctx.exe, e)?;
        if e.virt == 0 {
            return Ok(d);
        }
        write::loose_resource(&a.resource_location(&self.ctx.exe, e)?, &d, Some(e.virt))
    }

    fn read(&self, a: &Archive, stem: &str) -> Result<Vec<u8>> {
        let e = self.find(a, stem, "mt").with_context(|| format!("{} has no {stem}.zmt", a.label))?;
        self.load(a, e)
    }

    /// The names of the game's own cars.
    pub fn cars(&self) -> Result<Vec<String>> {
        let x = xml(&self.read(self.archive(METADATA)?, "vehiclecontent")?)?;
        let doc = Document::parse(&x)?;
        Ok(items(&doc, STOCK_CARS)?.iter().filter_map(|i| i.text()).map(|t| t.trim().to_ascii_lowercase()).collect())
    }

    /// Everything the car `name` is made of; an error names what it lacks.
    pub fn donor(&self, name: &str) -> Result<Donor> {
        let name = name.to_ascii_lowercase();
        let cars = self.cars()?;
        ensure!(cars.contains(&name), "{name} is not one of the game's {} cars: give a car's model name, like banshee", cars.len());
        let metadata = self.archive(METADATA)?;
        let info = self.read(metadata, &format!("{name}/vehicleinfo")).with_context(|| format!("{name} has no file of its own to copy: pick another car"))?;
        let files = self.archives.iter().filter_map(|a| {
            let label = a.label.replace('\\', "/").to_ascii_lowercase();
            let stem = label.strip_prefix(CLASSES).and_then(|l| l.strip_suffix(".rpf")).filter(|s| !s.contains('/'))?;
            self.find(a, &name, "ft")?;
            let e = self.find(a, stem, "mt")?;
            Some((a, format!("{}/{stem}.zmt", a.label), self.load(a, e)))
        });
        let (a, class) = first_class(&name, files)?;
        let ext = self.ctx.exe.platform.ext("ft");
        let mut models = Vec::new();
        for part in ["", "_mid", "_hi"] {
            let e = self.find(a, &format!("{name}{part}"), "ft").with_context(|| format!("{} has no {name}{part}{ext}: a car to copy needs all three models, so pick another", a.label))?;
            ensure!(e.virt > 0, "{name}{part}{ext} is not a resource");
            models.push((format!("{part}{ext}"), self.load(a, e)?));
        }
        let handling = self.read(self.archive("data.rpf")?, "data/vehiclehandling")?;
        let mut other = Vec::new();
        for f in OTHER_FILES {
            if let Some(e) = self.find(metadata, &format!("{name}/{f}"), "mt") {
                other.push((f.to_string(), self.load(metadata, e)?));
            }
        }
        let lists = named_in(&self.read(metadata, "vehiclecontent")?, &name)?;
        let plates = match self.find(metadata, PLATES, "mt") {
            Some(e) => plate_parts(&self.load(metadata, e)?).with_context(|| format!("{METADATA}/{PLATES}.zmt"))?,
            None => Default::default(),
        };
        Ok(Donor { name, info, class, other, lists, plates, handling, models })
    }

    /// Refuses a new name the game already uses for a car, a model, an item of its file or a text.
    pub fn check_new(&self, new: &str) -> Result<()> {
        check_name(new)?;
        ensure!(!self.cars()?.iter().any(|c| c == new), "the game has a car named {new}: use another name");
        let model = self.archives.iter().find(|a| ["", "_mid", "_hi"].iter().any(|p| self.find(a, &format!("{new}{p}"), "ft").is_some()));
        if let Some(a) = model {
            bail!("the game has a model named {new} ({}): use another name", a.label);
        }
        let metadata = self.archive(METADATA)?;
        let ids = [(KIT, kit_name(new)), (LAYOUT, layout_name(new)), (PART, chassis_name(new)), (ELEMENT, body_name(new))].map(|(t, n)| (t, joaat(&n).to_le_bytes(), n));
        let taken = metadata.entries.par_iter().map(|e| -> Result<Option<String>> {
            if !e.ty.and_then(|t| self.ctx.exe.ext(t)).is_some_and(|x| x.ends_with("mt")) {
                return Ok(None);
            }
            let d = metadata.read(&self.ctx.exe, e)?;
            let hit: Vec<_> = ids.iter().filter(|i| d.windows(4).any(|w| w == i.1)).collect();
            if hit.is_empty() {
                return Ok(None);
            }
            let x = xml(&self.load(metadata, e)?)?;
            let doc = Document::parse(&x)?;
            let name = tag("name");
            let has = |i: &&&(&str, [u8; 4], String)| doc.descendants().any(|n| is(&n, i.0) && text(n, &name) == hash(&i.2));
            Ok(hit.iter().find(has).map(|i| format!("{} already has an item with the hash of {}: use another name", self.ctx.name(e), i.2)))
        });
        if let Some(why) = taken.collect::<Result<Vec<_>>>()?.into_iter().flatten().next() {
            bail!("{why}");
        }
        let texts = lang::tables(self.ctx, self.root, "american")?;
        for own in labels(new) {
            if let Some((table, _)) = texts.iter().find(|(_, t)| t.iter().any(|(k, _)| *k == joaat(&own))) {
                bail!("the game's text table {table} already has the label {own}: use another name");
            }
        }
        Ok(())
    }
}

/// The cars the manifest `m` says its mod adds.
pub fn cars_of(m: &Value) -> impl Iterator<Item = &str> {
    m["cars"].as_array().into_iter().flatten().filter_map(|c| c["name"].as_str())
}

/// `car copy`: writes to `out` a mod that adds the game's car `donor` again as `new`. `installed` is a mods folder
/// whose mods may not have the name either.
pub fn copy(ctx: &Ctx, root: &Path, donor: &str, new: &str, shown: Option<&str>, installed: Option<&Path>, out: &Path) -> Result<()> {
    let game = start(ctx, root, new, installed, out)?;
    let from = game.donor(donor)?;
    game.check_new(new)?;
    let p = package(&from, new, shown.unwrap_or(new), Some(&Own { wraps: true, ..Own::default() }))?;
    p.write(out, &mods::game_build(root)?)?;
    if ctx.json {
        println!("{}", p.json(out, &from.name));
        return Ok(());
    }
    println!("{}: {new}, a copy of {}, shown as {}, {} files", out.display(), from.name, p.shown, p.files.len());
    p.next(root, out);
    Ok(())
}

/// The game a new car `new` is made from, after the checks that need no archive.
pub fn start<'a>(ctx: &'a Ctx, root: &'a Path, new: &str, installed: Option<&Path>, out: &Path) -> Result<Game<'a>> {
    check_name(new)?;
    crate::mcp::out_allowed(root, out)?;
    check_out(out)?;
    for m in installed.map(mods::manifests).transpose()?.into_iter().flatten() {
        let name = m["name"].as_str().unwrap_or("");
        ensure!(!cars_of(&m).any(|c| c.eq_ignore_ascii_case(new)) && !name.eq_ignore_ascii_case(new), "the installed mod {name} already uses the name {new}: use another name, or uninstall that mod first");
    }
    Game::open(ctx, root)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::modpack::tests::archive;
    use crate::pso::tests::{psin, short, to_text};
    use std::path::PathBuf;
    use vicerpf_core::exe::Exe;
    use vicerpf_core::rpf::{COL_LOC, COL_NAME};

    const RPF: Option<u8> = Some(0);
    const ZMT: Option<u8> = Some(11);

    fn num(tag: &str) -> u32 {
        u32::from_str_radix(tag.trim_start_matches("_").trim_start_matches("0x"), 16).unwrap()
    }

    /// `info` without a number plate to give.
    fn cut_info(d: &[u8], donor: &str, new: &str, own: Option<&Own>) -> Result<Info> {
        info(d, donor, new, own, &Default::default())
    }

    /// A data file whose root has the list `list` of `items` (type, bytes), each a block of its own.
    fn listed(list: &str, items: &[(&str, Vec<u8>)]) -> Vec<u8> {
        made(list, items, false)
    }

    /// Three types of handling record, in the game's order, each with a field `gta5::handling` writes.
    pub(crate) const MASS: [&str; 2] = ["_0xB4E0F8B0", "_0x23762435"];
    pub(crate) const SPEED: [&str; 2] = ["_0x6FDD2F18", "_0xB52D7A76"];
    pub(crate) const STEERING: [&str; 2] = ["_0xEDF48412", "_0xD9CD734B"];

    /// A handling item: name, number, parent, and its records, each a type and the value of its field.
    pub(crate) type Handled<'a> = (&'a str, u32, &'a str, &'a [([&'a str; 2], f32)]);

    /// A handling file with these items.
    pub(crate) fn handled(of: &[Handled]) -> Vec<u8> {
        let (mut items, mut more, first) = (Vec::new(), Vec::new(), of.len() + 4);
        for (name, v, parent, records) in of {
            let n = records.len() as u32;
            let list = if n == 0 { 0 } else { (first + more.len()) as u64 };
            let parent = if parent.is_empty() { 0 } else { joaat(parent) };
            items.push((HANDLED, [words(&[joaat(name), *v, parent, 0, n, n]), list.to_le_bytes().to_vec()].concat()));
            if n > 0 {
                let at = first + more.len() + 1;
                more.push((0x47, (0..n as usize).flat_map(|k| ((at + k) as u64).to_le_bytes()).collect()));
                more.extend(records.iter().map(|([t, _], f)| (num(t), [f.to_le_bytes(), 5u32.to_le_bytes()].concat())));
            }
        }
        with_more(HANDLINGS, &items, more, false)
    }

    /// `listed`, as a loose resource when `loose` is set.
    fn made(list: &str, items: &[(&str, Vec<u8>)], loose: bool) -> Vec<u8> {
        with_more(list, items, Vec::new(), loose)
    }

    /// `made`, with the blocks `more` after the items.
    fn with_more(list: &str, items: &[(&str, Vec<u8>)], more: Vec<(u32, Vec<u8>)>, loose: bool) -> Vec<u8> {
        let (name, n) = (joaat("name"), items.len() as u32);
        let car: &[_] = &[(num(MODEL_NAME), 0, 66, 0, 0), (num(TEXTURE_NAME), 8, 66, 0, 0), (num(CAR_HANDLING), 16, 74, 0, 0), (num(GAME_NAME), 20, 74, 0, 0), (num(CLASS), 24, 21, 0, 0), (0x71, 28, 21, 0, 0)];
        let kit: &[_] = &[(num(KIT_CAR), 0, 34, 0, 0), (name, 8, 74, 0, 0), (num(LABEL), 12, 74, 0, 0), (0x71, 16, 21, 0, 0)];
        let layout: &[_] = &[(name, 0, 74, 0, 0), (num(LAYOUT_KIT), 4, 74, 0, 0), (joaat("handling"), 8, 74, 0, 0), (0x71, 12, 21, 0, 0)];
        let class: &[_] = &[(name, 0, 34, 0, 0), (0x71, 8, 21, 0, 0)];
        let handling: &[_] = &[(num(HANDLING_NAME), 0, 74, 0, 0), (0x71, 4, 21, 0, 0), (num(HANDLING_PARENT), 8, 74, 0, 0), (num(HANDLING_RECORDS), 16, 92, 4, 0), (0x100, 0, 7, 0, 0)];
        let [mass, steering, speed]: [&[_]; 3] = [&[(num(MASS[1]), 0, 33, 0, 0), (0x71, 4, 21, 0, 0)], &[(num(STEERING[1]), 0, 33, 0, 0), (0x71, 4, 21, 0, 0)], &[(num(SPEED[1]), 0, 33, 0, 0), (0x71, 4, 21, 0, 0)]];
        let top: &[_] = &[(num(list), 0, 92, 1, 0), (0x100, 0, 7, 0, 0)];
        let refs = (0..n as u64).flat_map(|i| (i + 4).to_le_bytes()).collect();
        let root = [&n.to_le_bytes()[..], &n.to_le_bytes(), &1u64.to_le_bytes()].concat();
        let mut blocks = vec![(0x47, refs), (0xF1, root), (0x10, CHARS.to_vec())];
        blocks.extend(items.iter().map(|(t, b)| (num(t), b.clone())));
        blocks.extend(more);
        let named: &[_] = &[(name, 0, 74, 0, 0), (0x71, 4, 21, 0, 0), (0x72, 8, 74, 0, 0), (0x73, 12, 21, 0, 0)];
        let sorts = [(0xF1, 16, top), (num(NAMED), 16, named), (num(CAR), 32, car), (num(KIT), 24, kit), (num(LAYOUT), 16, layout), (num(CLASS_ITEMS[0]), 40, class), (num(CLASS_ITEMS[1]), 16, class), (num(HANDLED), 32, handling), (num(MASS[0]), 8, mass), (num(STEERING[0]), 8, steering), (num(SPEED[0]), 8, speed)];
        if loose {
            // the last region is the physical block
            blocks.push((0x10, vec![0; 16]));
            let (d, virt) = crate::pso::resource::tests::resource(&sorts, (0xE1, &[]), &blocks, 2);
            return write::loose_resource(&[5, 0, 0, 0, 0, 0, 0, 0], &d, Some(virt)).unwrap();
        }
        psin(&blocks, &sorts, 2)
    }

    /// The text that car records point at, in block 3.
    const CHARS: &[u8] = b"fast\0other\0";

    const HANDLED: &str = "_0x90779A14";

    /// The names of two lights. They are hashes, so nothing else in a file has the same bytes.
    const LIGHTS: [u32; 2] = [0x5A11_0C01, 0x5A11_0C02];

    /// An item with a plain name that names another one.
    const NAMED: &str = "_0xB07176AB";

    fn a_named(name: u32, other: u32) -> (&'static str, Vec<u8>) {
        (NAMED, words(&[name, 5, other, 6]))
    }

    fn words(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn a_car(name: &str, class: u32) -> (&'static str, Vec<u8>) {
        let at = CHARS.windows(name.len()).position(|w| w == name.as_bytes()).unwrap() as u64;
        (CAR, [to_text(3, at), to_text(3, at), words(&[joaat(name), joaat(name), class, 77])].concat())
    }

    fn a_kit(car: &str, name: &str) -> (&'static str, Vec<u8>) {
        (KIT, [&name64(car).to_le_bytes()[..], &words(&[joaat(name), joaat("shown"), 5, 0])].concat())
    }

    fn a_layout(name: &str, kit: &str) -> (&'static str, Vec<u8>) {
        (LAYOUT, words(&[joaat(name), joaat(kit), joaat("fast"), joaat(name)]))
    }

    fn a_class_item(k: usize, car: &str) -> (&'static str, Vec<u8>) {
        let models = if k == 0 { model_list(car) } else { Vec::new() };
        (CLASS_ITEMS[k], [&name64(car).to_le_bytes()[..], &words(&[joaat(car), 0]), &models].concat())
    }

    /// The donor `fast`: its first kit has no layout, its second has two.
    fn donor() -> Donor {
        let info = [a_kit("fast", "kit0"), a_car("other", 1), a_layout("l9", "kit9"), a_car("fast", 6), a_kit("fast", "kit1"), a_layout("l1", "kit1"), a_layout("l2", "kit1")];
        let class = [a_class_item(0, "other"), a_class_item(0, "fast"), a_class_item(1, "other"), a_class_item(1, "fast")];
        let model = |b: u8| [&b"RSC8\x50\x1F\0\0\x15\0\0\0\0\0\0\0"[..], &[b; 16]].concat();
        Donor {
            name: "fast".into(),
            info: listed(ITEMS, &info),
            class: listed(ITEMS, &class),
            other: Vec::new(),
            lists: named_in(&content(), "fast").unwrap(),
            plates: Default::default(),
            handling: handling(),
            models: vec![(".zft".into(), model(1)), ("_mid.zft".into(), model(2)), ("_hi.zft".into(), model(3))],
        }
    }

    fn handling() -> Vec<u8> {
        let own: &[_] = &[(MASS, 1000.0)];
        handled(&[("fast", 11, "", own), ("other", 12, "", own), ("fast", 13, "", own)])
    }

    /// The donor `fast` with a body: `donor()`'s, but its kit and layout list parts, and the file has the parts and their
    /// elements. `more` are fields (name, type, bytes) the car records get after their first 32 bytes.
    pub(crate) fn with_body(more: &[(u32, u8, Vec<u8>)], loose: bool) -> Donor {
        with_parts(more, loose, "fast", &["p_seat", "p_chassis", "p_roof"])
    }

    /// The car file of `with_body`, with a wrap in place of the element of the roof.
    fn with_wrap() -> Vec<u8> {
        wrapped(&[], &["e_seat", "e_body"])
    }

    /// `with_wrap`, with what the car records get and the elements of the chassis part.
    fn wrapped(more: &[(u32, u8, Vec<u8>)], chassis: &[&str]) -> Vec<u8> {
        body_file(more, false, "fast", &[&["p_seat", "p_chassis", "p_roof"]], WRAP, chassis)
    }

    /// `with_body`, with the model the body element names and the parts of the layout.
    fn with_parts(more: &[(u32, u8, Vec<u8>)], loose: bool, model: &str, worn: &[&str]) -> Donor {
        Donor { info: body_file(more, loose, model, &[worn], ELEMENT, &["e_seat", "e_body"]), ..donor() }
    }

    /// The car file of `with_parts`, with a layout for each of `worn`, where the item the roof names is a `roof` and the
    /// chassis part names `chassis`.
    fn body_file(more: &[(u32, u8, Vec<u8>)], loose: bool, model: &str, worn: &[&[&str]], roof: &'static str, chassis: &[&str]) -> Vec<u8> {
        let name = joaat("name");
        let mut car = vec![(num(MODEL_NAME), 0, 66, 0, 0), (num(TEXTURE_NAME), 8, 66, 0, 0), (num(CAR_HANDLING), 16, 74, 0, 0), (num(GAME_NAME), 20, 74, 0, 0), (num(CLASS), 24, 21, 0, 0), (0x71, 28, 21, 0, 0)];
        let mut tail = Vec::new();
        for (field, ty, bytes) in more {
            car.push((*field, 32 + tail.len() as u32, *ty, 0, 0));
            tail.extend(bytes);
        }
        tail.resize(tail.len().next_multiple_of(16), 0);
        let car_size = 32 + tail.len() as u32;
        // a list of hashes: count, room, where (block n)
        let mut lists: Vec<(u32, Vec<u8>)> = Vec::new();
        let kinds = ["p_spare", "p_chassis", "p_roof", "p_seat"];
        let first = 4 + 2 + 1 + worn.len() as u64 + kinds.len() as u64 + 3;
        let mut hashes = |l: &[&str]| -> Vec<u8> {
            lists.push((0x4A, words(&l.iter().map(|n| joaat(n)).collect::<Vec<_>>())));
            [&words(&[l.len() as u32, l.len() as u32])[..], &(first + lists.len() as u64 - 1).to_le_bytes()].concat()
        };
        let mut items = vec![a_car("other", 1), a_car("fast", 6)];
        items.iter_mut().for_each(|c| c.1.extend(&tail));
        items.push((KIT, [a_kit("fast", "kit1").1, hashes(&["p_chassis", "p_roof", "p_seat"])].concat()));
        for (i, l) in worn.iter().enumerate() {
            items.push((LAYOUT, [a_layout(&format!("l{}", i + 1), "kit1").1, hashes(l), words(&[0xFF11_2233, 0])].concat()));
        }
        // a part with the body that the layout doesn't have comes first
        for (n, slot, e) in [(kinds[0], "chassis", &["e_body"][..]), (kinds[1], "chassis", chassis), (kinds[2], "roof", &["e_roof"]), (kinds[3], "seat", &["e_seat"])] {
            items.push((PART, [words(&[joaat(n), joaat(slot)]), hashes(e), words(&[5, 0])].concat()));
        }
        for (n, m, ty) in [("e_seat", "seat", ELEMENT), ("e_body", model, ELEMENT), ("e_roof", "fast_roof", roof)] {
            items.push((ty, [&words(&[joaat(n), 5])[..], &name64(m).to_le_bytes()].concat()));
        }
        let kit: &[_] = &[(num(KIT_CAR), 0, 34, 0, 0), (name, 8, 74, 0, 0), (num(LABEL), 12, 74, 0, 0), (0x71, 16, 21, 0, 0), (num(KIT_PARTS), 24, 92, 5, 0), (0x100, 0, 74, 0, 0)];
        let layout: &[_] = &[(name, 0, 74, 0, 0), (num(LAYOUT_KIT), 4, 74, 0, 0), (joaat("handling"), 8, 74, 0, 0), (0x71, 12, 21, 0, 0), (num(LAYOUT_PARTS), 16, 92, 5, 0), (0x100, 0, 74, 0, 0), (num(LAYOUT_COLOUR), 32, 21, 0, 0)];
        let part: &[_] = &[(name, 0, 74, 0, 0), (joaat("slot"), 4, 74, 0, 0), (joaat("elements"), 8, 92, 3, 0), (0x100, 0, 74, 0, 0), (0x71, 24, 21, 0, 0)];
        let element: &[_] = &[(name, 0, 74, 0, 0), (0x71, 4, 21, 0, 0), (num(ELEMENT_MODEL), 8, 34, 0, 0)];
        // its picture is 5, as `PICTURE` has it
        let wrap: &[_] = &[(name, 0, 74, 0, 0), (joaat("data"), 4, 74, 0, 0), (num(ELEMENT_MODEL), 8, 34, 0, 0)];
        let top: &[_] = &[(num(ITEMS), 0, 92, 1, 0), (0x100, 0, 7, 0, 0)];
        let n = items.len() as u32;
        let root = [&words(&[n, n])[..], &1u64.to_le_bytes()].concat();
        let mut blocks = vec![(0x47, (0..n as u64).flat_map(|i| (i + 4).to_le_bytes()).collect()), (0xF1, root), (0x10, CHARS.to_vec())];
        blocks.extend(items.into_iter().map(|(t, b)| (num(t), b)));
        assert_eq!(blocks.len() as u64 + 1, first);
        blocks.extend(lists);
        let sorts = [(0xF1, 16, top), (num(CAR), car_size, &car[..]), (num(KIT), 40, kit), (num(LAYOUT), 40, layout), (num(PART), 32, part), (num(ELEMENT), 16, element), (num(WRAP), 16, wrap)];
        if loose {
            blocks.push((0x10, vec![0; 16]));
            let (d, virt) = crate::pso::resource::tests::resource(&sorts, (0xE1, &[]), &blocks, 2);
            write::loose_resource(&[5, 0, 0, 0, 0, 0, 0, 0], &d, Some(virt)).unwrap()
        } else {
            psin(&blocks, &sorts, 2)
        }
    }

    /// Some layouts of a stock car have no number plate, and the first one can be one of them.
    #[test]
    fn a_new_car_has_a_number_plate_when_a_layout_of_the_donor_has_one() {
        const CAR: [&str; 3] = ["p_seat", "p_chassis", "p_roof"];
        let plates = [["p_plate", "p_other"], ["p_frame", "p_edge"]].map(|l| l.iter().map(|n| hash(n)).collect::<HashSet<_>>());
        // what the new car's layout names, when the donor's layouts name `of` besides the car itself
        let made = |own: Option<&Own>, loose: bool, of: &[&[&str]]| -> Vec<String> {
            let all: Vec<Vec<&str>> = of.iter().map(|l| [&CAR[..], l].concat()).collect();
            let mut d = body_file(&[], loose, "fast", &all.iter().map(Vec::as_slice).collect::<Vec<_>>(), ELEMENT, &["e_seat", "e_body"]);
            swap(&mut d, joaat("p_none").to_le_bytes(), num(NO_PLATE).to_le_bytes());
            let new = info(&d, "fast", "vrcar1", own, &plates).unwrap().bytes;
            let x = xml(&new).unwrap();
            let doc = Document::parse(&x).unwrap();
            let layouts: Vec<_> = items(&doc, ITEMS).unwrap().into_iter().filter(|i| is(i, LAYOUT)).collect();
            assert_eq!(layouts.len(), 1);
            let names: Vec<_> = entries(layouts[0], LAYOUT_PARTS).map(|i| i.text().unwrap().to_string()).collect();
            assert_eq!(names[..3], [hash(CAR[0]), if own.is_some() { hash(&chassis_name("vrcar1")) } else { hash(CAR[1]) }, hash(CAR[2])]);
            names[3..].to_vec()
        };
        let own = Own::default();
        for (own, loose) in [(None, false), (Some(&own), false), (Some(&own), true)] {
            let is = |of: &[&[&str]], want: &[&str]| assert_eq!(made(own, loose, of), want.iter().map(|n| hash(n)).collect::<Vec<_>>(), "{of:?}");
            // none, only a frame, and the game's word for none
            is(&[&[], &["p_rim"], &["p_plate", "p_frame"], &["p_other"]], &["p_plate", "p_frame"]);
            is(&[&["p_edge", "p_rim"], &["p_frame", "p_plate"]], &["p_edge", "p_rim", "p_plate"]);
            is(&[&["p_none", "p_rim"], &["p_other"]], &["p_rim", "p_other"]);
            // it has one, or no layout has
            is(&[&["p_other"], &["p_plate", "p_frame"]], &["p_other"]);
            is(&[&["p_rim"], &["p_frame"]], &["p_rim"]);
            assert_eq!(made(own, loose, &[&["p_none"], &["p_rim"]]), [NO_PLATE]);
        }
    }

    /// A part without an element draws nothing, and the game has such ones for a car without a plate.
    #[test]
    fn plate_parts_are_those_with_an_element() {
        let mut d = body_file(&[], false, "fast", &[&["p_seat", "p_chassis"]], ELEMENT, &[]);
        assert_eq!(plate_parts(&d).unwrap(), [HashSet::new(), HashSet::new()]);
        for (slot, plate) in [("chassis", PLATE_SLOTS[0]), ("roof", PLATE_SLOTS[1])] {
            swap(&mut d, joaat(slot).to_le_bytes(), num(plate).to_le_bytes());
        }
        assert_eq!(plate_parts(&d).unwrap(), [HashSet::from([hash("p_spare")]), HashSet::from([hash("p_roof")])]);
    }

    /// The fields of `car`'s record in a car file, by their tag.
    pub(crate) fn fields_of(d: &[u8], car: &str) -> BTreeMap<String, String> {
        let x = xml(d).unwrap();
        let doc = Document::parse(&x).unwrap();
        let car = car_record(&items(&doc, ITEMS).unwrap(), car).unwrap();
        car.children().filter(Node::is_element).map(|f| (f.tag_name().name().to_string(), f.text().unwrap_or("").to_string())).collect()
    }

    /// Each item of `list` in a data file: its type and its fields' texts, the texts of a list with spaces between them.
    fn shown(d: &[u8], list: &str) -> Vec<(String, Vec<String>)> {
        let x = xml(d).unwrap();
        let doc = Document::parse(&x).unwrap();
        let one = |f: Node| {
            let of: Vec<_> = f.children().filter(Node::is_element).map(|i| i.text().unwrap_or("")).collect();
            if of.is_empty() { f.text().unwrap_or("").to_string() } else { of.join(" ") }
        };
        let fields = |i: &Node| i.children().filter(Node::is_element).map(one).collect();
        items(&doc, list).unwrap().iter().map(|i| (i.attribute("type").unwrap_or("").to_string(), fields(i))).collect()
    }

    pub(crate) fn why<T>(r: Result<T>) -> String {
        format!("{:#}", r.err().expect("refused"))
    }

    pub(crate) fn has(e: String, parts: &[&str]) {
        assert!(parts.iter().all(|p| e.contains(p)), "{e}");
    }

    #[test]
    fn a_car_file_is_cut_to_one_car_with_a_kit_that_has_a_layout() {
        let i = cut_info(&donor().info, "fast", "vrcar1", None).unwrap();
        assert_eq!(i.class, 6);
        let h = |n: &str| hash(n);
        let want = [
            (CAR, vec!["vrcar1".to_string(), "vrcar1".into(), h("vrcar1"), h("vrcar1"), "6".into(), "77".into()]),
            (KIT, vec![model_hex("vrcar1"), h("vrcar1_kit"), h("vrcar1_name"), "5".into()]),
            (LAYOUT, vec![h("vrcar1_layout"), h("vrcar1_kit"), h("vrcar1"), joaat("l1").to_string()]),
        ];
        assert_eq!(shown(&i.bytes, ITEMS), want.map(|(t, f)| (t.to_string(), f)));
        assert_eq!(model_hex("banshee"), "37de769e1fbe9248");
        // what a donor can lack
        let of = |items: &[(&str, Vec<u8>)]| why(cut_info(&listed(ITEMS, items), "fast", "x", None));
        has(of(&[a_car("other", 1)]), &["no car record of fast"]);
        has(of(&[a_car("fast", 1), a_kit("other", "k")]), &["no kit of fast", "pick another"]);
        has(of(&[a_car("fast", 1), a_kit("fast", "k"), a_layout("l", "k2")]), &["no layout", "pick another"]);
        has(why(cut_info(b"not a data file, but long enough to look at", "fast", "x", None)), &["not a PSIN file"]);
    }

    fn an_own() -> Own {
        let handling = json!({ "xpath": "//Item[_0x93DB5464='vrcar1']/_0x00000071", "set": "99" });
        Own { record: vec![(CLASS.into(), "3".into()), ("_0x00000071".into(), "78".into())], colour: Some(0xFFC8_1E1E), without: vec![joaat("roof")], bare: false, wraps: false, records: Vec::new(), handling: vec![handling] }
    }

    /// The new car's chassis part and body element have names of their own and its model, the kit and the layout name
    /// that part, the roof is off the layout, and nothing else of the donor's file is in the new one.
    #[test]
    fn a_car_with_a_body_gets_a_part_and_an_element_of_its_own() {
        let hashes = |n: &[&str]| n.iter().map(|n| hash(n)).collect::<Vec<_>>().join(" ");
        let want = |class: &str, last: &str, parts: &[&str], colour: u32| {
            [
                (CAR, vec!["vrcar1".to_string(), "vrcar1".into(), hash("vrcar1"), hash("vrcar1"), class.into(), last.into()]),
                (KIT, vec![model_hex("vrcar1"), hash("vrcar1_kit"), hash("vrcar1_name"), "5".into(), hashes(&["vrcar1_chassis", "p_roof", "p_seat"])]),
                (LAYOUT, vec![hash("vrcar1_layout"), hash("vrcar1_kit"), hash("vrcar1"), joaat("l1").to_string(), hashes(parts), colour.to_string()]),
                (PART, vec![hash("vrcar1_chassis"), hash("chassis"), hashes(&["e_seat", "vrcar1_body"]), "5".into()]),
                (ELEMENT, vec![hash("vrcar1_body"), "5".into(), model_hex("vrcar1")]),
            ]
            .map(|(t, f)| (t.to_string(), f))
        };
        for loose in [false, true] {
            let d = with_body(&[], loose).info;
            let i = cut_info(&d, "fast", "vrcar1", Some(&an_own())).unwrap();
            assert_eq!(i.class, 3);
            assert_eq!(shown(&i.bytes, ITEMS), want("3", "78", &["p_seat", "vrcar1_chassis"], 0xFFC8_1E1E), "{loose}");
            assert_eq!(i.bytes.starts_with(b"RSC8"), loose);
            // with nothing of its own but the body, the rest is the donor's
            let i = cut_info(&d, "fast", "vrcar1", Some(&Own::default())).unwrap();
            assert_eq!(i.class, 6);
            assert_eq!(shown(&i.bytes, ITEMS), want("6", "77", &["p_seat", "vrcar1_chassis", "p_roof"], 0xFF11_2233), "{loose}");
        }
    }

    /// The shop of a bare one keeps the chassis and the parts without a model, and the layout stays as it is.
    #[test]
    fn a_bare_one_has_no_shop_parts_with_a_model() {
        let d = with_body(&[], false).info;
        // the seat part loses its element
        let x = xml(&d).unwrap();
        let doc = Document::parse(&x).unwrap();
        let mut e = Edits::default();
        let seat = items(&doc, ITEMS).unwrap().into_iter().find(|i| is(i, PART) && text(*i, &tag("name")) == hash("p_seat")).unwrap();
        entries(seat, &tag("elements")).for_each(|i| e.delete(i));
        let d = put(&d, &e.apply(&x)).unwrap();
        let hashes = |n: &[&str]| n.iter().map(|n| hash(n)).collect::<Vec<_>>().join(" ");
        for (bare, want) in [(false, &["vrcar1_chassis", "p_roof", "p_seat"][..]), (true, &["vrcar1_chassis", "p_seat"])] {
            let made = shown(&cut_info(&d, "fast", "vrcar1", Some(&Own { bare, ..Own::default() })).unwrap().bytes, ITEMS);
            let of = |ty: &str| made.iter().find(|i| i.0 == ty).unwrap().1[4].clone();
            assert_eq!((of(KIT), of(LAYOUT)), (hashes(want), hashes(&["p_seat", "vrcar1_chassis", "p_roof"])), "{bare}");
        }
    }

    #[test]
    fn a_donor_without_a_body_of_its_own_is_refused() {
        let of = |d: Donor| why(cut_info(&d.info, "fast", "vrcar1", Some(&an_own())));
        has(of(with_parts(&[], false, "other", &["p_seat", "p_chassis"])), &["no element with the model of fast", "pick another donor"]);
        has(of(with_parts(&[], false, "fast", &["p_seat", "p_roof"])), &["no part with the body of fast", "pick another donor"]);
        let own = Own { record: vec![("_0x12345678".into(), "1".into())], ..Own::default() };
        has(why(cut_info(&with_body(&[], false).info, "fast", "vrcar1", Some(&own))), &["no field _0x12345678"]);
    }

    /// The game's own cars have their file as a resource: it stays one, and says where its virtual block ends.
    #[test]
    fn a_resource_is_cut_and_stays_a_resource() {
        let of = [a_kit("fast", "k"), a_car("other", 1), a_layout("l", "k"), a_car("fast", 6)];
        let d = made(ITEMS, &of, true);
        let i = cut_info(&d, "fast", "vrcar1", None).unwrap();
        let (was, now) = (write::read_loose(&d).unwrap(), write::read_loose(&i.bytes).unwrap());
        assert_eq!((i.class, now.1.len() as u64 - now.0), (6, was.1.len() as u64 - was.0));
        assert_eq!(i.bytes[4], d[4], "the version");
        assert_eq!(shown(&i.bytes, ITEMS), shown(&cut_info(&listed(ITEMS, &of), "fast", "vrcar1", None).unwrap().bytes, ITEMS));
        let p = package(&Donor { info: d, ..donor() }, "vrcar1", "x", None).unwrap();
        let like = |f: &str| String::from_utf8(p.files[&format!("{METADATA}/vrcar1/{f}.zmt.like")].clone()).unwrap();
        assert_eq!((like("vehicleinfo").as_str(), like("vehicleclass").as_str()), ("fast/vehicleinfo.zmt\n", "vehiclecontent.zmt\n"));
    }

    /// The car's other files come along under its name, and its record names them by the hash of their new path.
    #[test]
    fn the_other_files_of_the_car_get_its_name() {
        let paths = |car: &str| words(&OTHER_FILES[..3].iter().map(|f| joaat(&format!("{car}/{f}"))).collect::<Vec<_>>());
        let more: Vec<_> = paths("fast").chunks(4).enumerate().map(|(i, h)| (0x200 + i as u32, 74, h.to_vec())).collect();
        // resources, as the game has them: those have no checksum
        let file = |car: &str| made(ITEMS, &[a_class_item(1, car)], true);
        let lights = |of: &dyn Fn(u32) -> u32| made(ITEMS, &[a_named(of(LIGHTS[0]), of(LIGHTS[1])), a_named(of(LIGHTS[1]), 0x33)], true);
        let with = |bytes: &[u8], lights: Vec<u8>| OTHER_FILES.iter().map(|f| (f.to_string(), if *f == "lights" { lights.clone() } else { bytes.to_vec() })).collect::<Vec<_>>();
        let other = |bytes: &[u8]| with(bytes, lights(&|n| n));
        let d = Donor { other: other(&file("fast")), ..with_body(&more, false) };
        let p = package(&d, "vrcar1", "x", Some(&Own::default())).unwrap();
        // each light has a name of the new car, and so has every mention of it in the file
        for (f, want) in with(&file("vrcar1"), lights(&|n| joaat(&format!("vrcar1_{n:08x}")))) {
            assert_eq!(p.files[&format!("{METADATA}/vrcar1/{f}.zmt")], want, "{f}");
            assert_eq!(p.files[&format!("{METADATA}/vrcar1/{f}.zmt.like")], format!("fast/{f}.zmt\n").as_bytes());
        }
        let info = &p.files[&format!("{METADATA}/vrcar1/vehicleinfo.zmt")];
        let has_paths = |car: &str| info.windows(12).any(|w| w == paths(car));
        assert!(has_paths("vrcar1") && !has_paths("fast"));
        for old in [&name64("fast").to_le_bytes()[..], &joaat("fast").to_le_bytes()] {
            assert!(!info.windows(old.len()).any(|w| w == old), "nothing in it says the donor");
        }
        // a file or a record that does not name the car
        let of = |d: Donor| why(package(&d, "vrcar1", "x", Some(&Own::default())));
        has(of(Donor { other: other(&file("other")), ..with_body(&more, false) }), &["vehicleinfostr", "no item of fast", "pick another"]);
        has(of(Donor { other: other(&file("fast")), ..with_body(&[], false) }), &["vehicleinfostr", "pick another"]);
        // the lists it is put on: those the donor is on
        let [lights, first] = NAMED_IN;
        assert_eq!(named_in(&content(), "other").unwrap(), [format!("{lights}[Item='other']")]);
        assert_eq!(named_in(&content(), "slow").unwrap(), [""; 0]);
        assert_eq!(named_in(&donor().class, "fast").unwrap(), [""; 0], "a file without the lists");
        let c: Value = serde_json::from_slice(&p.files[&content_file()]).unwrap();
        let on: Vec<_> = c["patches"].as_array().unwrap().iter().filter(|p| p["add"] == "<Item>vrcar1</Item>").map(|p| p["xpath"].as_str().unwrap()).collect();
        assert_eq!(on, [format!("/*/{STOCK_CARS}"), format!("/*/{lights}[Item='fast']"), format!("/*/{first}[Item='{}']", hash("fast"))]);
    }

    /// The fields in `KEPT` still have the donor's name in a copy. A field next to them with the same hash has the new one.
    #[test]
    fn a_field_that_names_shared_data_keeps_the_donors_name() {
        let h = |n: &str| joaat(n).to_le_bytes().to_vec();
        let more = [(num(KEPT[1]), 74, h("fast")), (0x300, 74, h("fast")), (num(KEPT[2]), 74, h("other"))];
        for loose in [false, true] {
            let i = cut_info(&with_body(&more, loose).info, "fast", "vrcar1", Some(&Own::default())).unwrap();
            let f = fields_of(&i.bytes, "vrcar1");
            assert_eq!([&f[KEPT[1]], &f["_0x00000300"], &f[KEPT[2]]], [&hash("fast"), &hash("vrcar1"), &hash("other")], "{loose}");
            assert_eq!([&f[CAR_HANDLING], &f[GAME_NAME]], [&hash("vrcar1"); 2]);
            // a new car named like the shared data leaves it as it is
            let i = cut_info(&with_body(&more, loose).info, "fast", "other", Some(&Own::default()));
            assert_eq!(fields_of(&i.unwrap().bytes, "other")[KEPT[2]], hash("other"));
            // the same for a list of names
            let d = with_parts(&[], loose, "fast", &["p_chassis", "fast"]).info;
            let mut new = d.clone();
            rename(&mut new, "fast", "vrcar1");
            let names = |d: &[u8]| {
                let x = xml(d).unwrap();
                let doc = Document::parse(&x).unwrap();
                let l = doc.descendants().find(|n| n.has_tag_name(LAYOUT_PARTS)).unwrap();
                l.children().filter(Node::is_element).map(|i| i.text().unwrap().to_string()).collect::<Vec<_>>()
            };
            assert_eq!(names(&new), [hash("p_chassis"), hash("vrcar1")]);
            let back = put_back(&d, new, &[LAYOUT_PARTS]).unwrap();
            assert_eq!(names(&back), [hash("p_chassis"), hash("fast")]);
            assert!(shown(&back, ITEMS) != shown(&d, ITEMS), "the other fields keep the new name");
        }
    }

    /// Two loaded files with an item of the same name can leave the game with the one it drops first.
    #[test]
    fn a_file_dropped_with_the_car_keeps_only_the_items_under_its_name() {
        for loose in [false, true] {
            let d = made(ITEMS, &[a_named(0x11, 1), a_class_item(0, "fast"), a_class_item(0, "other"), a_named(0x22, 2)], loose);
            let c = own_items(&d, "fast", "vrcar1", &HashSet::new()).unwrap().0;
            assert_eq!(shown(&c, ITEMS), [(CLASS_ITEMS[0].to_string(), vec![model_hex("fast"), joaat("fast").to_string()])]);
            assert_eq!(c.starts_with(b"RSC8"), loose);
            // one with nothing else stays as it is, byte for byte
            let d = made(ITEMS, &[a_class_item(0, "fast")], loose);
            assert_eq!(own_items(&d, "fast", "vrcar1", &HashSet::new()).unwrap().0, d);
        }
        has(why(own_items(&listed(ITEMS, &[a_named(0x11, 1)]), "fast", "vrcar1", &HashSet::new())), &["no item of fast", "pick another"]);
    }

    /// A wrap goes, and so does each part that names it, straight or through another item, from the kit and the layout.
    #[test]
    fn a_new_car_has_no_wraps() {
        let x = |parts: &str| {
            let list = |l: &str| format!("<{l}>{}</{l}>", parts.split(' ').map(|p| format!("<Item>{p}</Item>")).collect::<String>());
            let named = |ty: &str, name: &str, of: &str| format!("<Item type=\"{ty}\"><{n}>{name}</{n}><a>7</a><b><Item>{of}</Item></b></Item>", n = tag("name"));
            [named(PART, "0x3", "0x2"), named("_0x57C88A9C", "0x2", "0x1"), named(WRAP, "0x1", "0x9"), named(PART, "0x4", "0x1"), named(PART, "0x5", "0x9"), named(PART, "", "0x1"), named(PART, NO_NAME, "0x1"), named(WRAP, NO_NAME, "0x9"), named(PART, "0x7", NO_NAME), format!("<Item type=\"{KIT}\"><{n}>0x6</{n}>{}</Item>", list(KIT_PARTS), n = tag("name"))].concat()
        };
        let x = format!("<r><{ITEMS}>{}</{ITEMS}></r>", x("0x3 0x4 0x5"));
        let doc = Document::parse(&x).unwrap();
        let mut gone: Vec<_> = wraps(&items(&doc, ITEMS).unwrap()).into_iter().collect();
        gone.sort();
        assert_eq!(gone, ["0x1", "0x2", "0x3", "0x4"]);
        // the file of a car: the wrap on its roof takes the part off both lists, with a body of its own or without
        let hashes = |n: &[&str]| n.iter().map(|n| hash(n)).collect::<Vec<_>>().join(" ");
        for (own, want) in [(None, ["p_chassis", "p_seat"]), (Some(Own::default()), ["vrcar1_chassis", "p_seat"])] {
            let i = cut_info(&with_wrap(), "fast", "vrcar1", own.as_ref()).unwrap();
            let all = shown(&i.bytes, ITEMS);
            let of = |ty: &str| all.iter().find(|i| i.0 == ty).unwrap().1[4].clone();
            assert_eq!(of(KIT), hashes(&want));
            assert_eq!(of(LAYOUT), hashes(&[want[1], want[0]]));
            assert!(!all.iter().any(|i| i.0 == WRAP));
        }
    }

    /// The chassis part stays in the new car, so a wrap it names itself goes from its list.
    #[test]
    fn a_wrap_on_the_chassis_goes_and_the_body_stays() {
        let i = cut_info(&wrapped(&[], &["e_seat", "e_roof", "e_body"]), "fast", "vrcar1", Some(&Own::default())).unwrap();
        let all = shown(&i.bytes, ITEMS);
        let of = |ty: &str, f: usize| all.iter().find(|i| i.0 == ty).unwrap().1[f].clone();
        let hashes = |n: &[&str]| n.iter().map(|n| hash(n)).collect::<Vec<_>>().join(" ");
        assert_eq!(of(PART, 2), hashes(&["e_seat", "vrcar1_body"]));
        assert_eq!((of(KIT, 4), of(LAYOUT, 4)), (hashes(&["vrcar1_chassis", "p_seat"]), hashes(&["p_seat", "vrcar1_chassis"])));
        // one that can't be taken out: here the car's record names it
        let d = wrapped(&[(0x300, 74, words(&[joaat("e_roof")]))], &["e_seat", "e_body"]);
        for own in [None, Some(Own::default())] {
            has(why(cut_info(&d, "fast", "vrcar1", own.as_ref())), &[CAR, "names a wrap in _0x00000300", "pick another car"]);
        }
    }

    /// The picture the wrap of `wrapped` names.
    const PICTURE: u32 = 5;

    fn with_wraps() -> Own {
        Own { wraps: true, ..Own::default() }
    }

    fn own_hash(old: u32) -> String {
        hash(&format!("vrcar1_{old:08x}"))
    }

    /// `car copy` keeps the wraps: the wrap, the part it is in and its picture have names of the new car in both files, and
    /// so has every place that names them. The other pictures in the donor's file stay out.
    #[test]
    fn a_copy_keeps_the_wraps_under_names_of_its_own() {
        let more = [(0x200, 74, words(&[joaat("fast/vehicleinfostr")]))];
        let hashes = |n: &[String]| n.join(" ");
        let (roof, wrap) = (own_hash(joaat("p_roof")), own_hash(joaat("e_roof")));
        for loose in [false, true] {
            let own_file = made(ITEMS, &[a_named(0x44, 1), a_class_item(1, "fast"), a_named(PICTURE, 0x33), a_named(0x55, PICTURE)], loose);
            // on the roof, and on the chassis too
            for (chassis, want) in [(&["e_seat", "e_body"][..], vec![hash("e_seat"), hash("vrcar1_body")]), (&["e_seat", "e_roof", "e_body"], vec![hash("e_seat"), wrap.clone(), hash("vrcar1_body")])] {
                let info = body_file(&more, loose, "fast", &[&["p_seat", "p_chassis", "p_roof"]], WRAP, chassis);
                let d = Donor { info, other: vec![("vehicleinfostr".into(), own_file.clone())], ..donor() };
                let p = package(&d, "vrcar1", "x", Some(&with_wraps())).unwrap();
                let file = |f: &str| shown(&p.files[&format!("{METADATA}/vrcar1/{f}.zmt")], ITEMS);
                let all = file("vehicleinfo");
                let of = |ty: &str| all.iter().filter(|i| i.0 == ty).map(|i| i.1.clone()).collect::<Vec<_>>();
                assert_eq!(of(KIT)[0][4], hashes(&[hash("vrcar1_chassis"), roof.clone(), hash("p_seat")]));
                assert_eq!(of(LAYOUT)[0][4], hashes(&[hash("p_seat"), hash("vrcar1_chassis"), roof.clone()]));
                let parts = of(PART);
                assert_eq!(parts.iter().map(|p| (p[0].clone(), p[1].clone(), p[2].clone())).collect::<Vec<_>>(), [(hash("vrcar1_chassis"), hash("chassis"), hashes(&want)), (roof.clone(), hash("roof"), wrap.clone())]);
                assert_eq!(of(WRAP), [[wrap.clone(), own_hash(PICTURE), model_hex("fast_roof")]]);
                let pictures = file("vehicleinfostr");
                assert_eq!(pictures.iter().map(|i| (i.0.as_str(), i.1[0].clone())).collect::<Vec<_>>(), [(CLASS_ITEMS[1], model_hex("vrcar1")), (NAMED, own_hash(PICTURE))], "{loose}");
                // a car with another body has none of it
                let p = package(&d, "vrcar1", "x", Some(&Own::default())).unwrap();
                let file = |f: &str| shown(&p.files[&format!("{METADATA}/vrcar1/{f}.zmt")], ITEMS);
                assert!(!file("vehicleinfo").iter().any(|i| i.0 == WRAP) && file("vehicleinfostr").len() == 1);
            }
        }
    }

    /// The car's record can name a wrap in a copy that keeps them, but not in a field that keeps the donor's names. A picture
    /// takes along what it names, and one that isn't in the donor's own file keeps its name.
    #[test]
    fn a_wrap_gets_its_new_name_wherever_the_copy_names_it() {
        let named = |field: u32| wrapped(&[(field, 74, words(&[joaat("e_roof")]))], &["e_seat", "e_body"]);
        let i = cut_info(&named(0x300), "fast", "vrcar1", Some(&with_wraps())).unwrap();
        assert_eq!(fields_of(&i.bytes, "vrcar1")["_0x00000300"], own_hash(joaat("e_roof")));
        assert_eq!(i.pictures, HashSet::from([format!("0x{PICTURE:08X}")]));
        has(why(cut_info(&named(num(KEPT[1])), "fast", "vrcar1", Some(&with_wraps()))), &[CAR, "names a wrap in", KEPT[1], "pick another car"]);
        // the picture 0x11 names 0x22, which names it back
        let d = made(ITEMS, &[a_class_item(1, "fast"), a_named(0x11, 0x22), a_named(0x22, 0x11), a_named(0x33, 0x11)], false);
        let (new, names) = own_items(&d, "fast", "vrcar1", &HashSet::from(["0x00000011".to_string(), "0x00000077".into()])).unwrap();
        let of: Vec<_> = shown(&new, ITEMS)[1..].iter().map(|i| (i.1[0].clone(), i.1[2].clone())).collect();
        assert_eq!(of, [(own_hash(0x11), own_hash(0x22)), (own_hash(0x22), own_hash(0x11))]);
        assert_eq!(names, HashMap::from([("0x00000011".into(), own_hash(0x11)), ("0x00000022".into(), own_hash(0x22))]));
        assert_eq!(own_pictures(&i.bytes, &names).unwrap(), i.bytes, "its picture is not one of these");
    }

    /// The bytes of an empty name are all over a file, so they never get another name.
    #[test]
    fn a_light_without_a_name_stays_as_it_is() {
        let [a, b] = LIGHTS;
        let mut d = made(ITEMS, &[a_named(a, 0), a_named(0, a), a_named(b, 0x33)], true);
        let new = |n: u32| joaat(&format!("vrcar1_{n:08x}"));
        own_lights(&mut d, "vrcar1").unwrap();
        assert_eq!(d, made(ITEMS, &[a_named(new(a), 0), a_named(0, new(a)), a_named(new(b), 0x33)], true));
    }

    #[test]
    fn a_class_file_is_cut_to_both_items_of_the_car() {
        let c = class(&donor().class, "fast", "vrcar1").unwrap();
        assert_eq!(shown(&c, ITEMS), CLASS_ITEMS.map(|t| (t.to_string(), vec![model_hex("vrcar1"), joaat("fast").to_string()])));
        has(why(class(&listed(ITEMS, &[a_class_item(0, "fast"), a_class_item(1, "other")]), "fast", "x")), &[CLASS_ITEMS[1], "fast"]);
        // the three models it lists are the new car's
        let there = |car: &str| c.windows(24).filter(|w| *w == model_list(car)).count();
        assert_eq!((there("vrcar1"), there("fast")), (1, 0));
        // and its checksum is that of the new bytes
        let mut again = c.clone();
        pso::checksum(&mut again);
        assert!(again == c && c.windows(4).any(|w| w == b"CHKS"), "the checksum holds");
        // a class file that is a resource stays one
        let items = [a_class_item(0, "other"), a_class_item(0, "fast"), a_class_item(1, "fast")];
        let d = made(ITEMS, &items, true);
        let c = class(&d, "fast", "vrcar1").unwrap();
        assert_eq!((&c[..8], write::read_loose(&c).unwrap().1.len()), (&d[..8], write::read_loose(&d).unwrap().1.len()));
        assert_eq!(shown(&c, ITEMS), CLASS_ITEMS.map(|t| (t.to_string(), vec![model_hex("vrcar1"), joaat("fast").to_string()])));
        assert_eq!(c.windows(24).filter(|w| *w == model_list("vrcar1")).count(), 1);
        let mut none = a_class_item(0, "fast");
        none.1[16..].fill(0);
        let bad = listed(ITEMS, &[none, a_class_item(1, "fast")]);
        has(why(class(&bad, "fast", "x")), &["model of fast 0 times"]);
        // the first file that fits is taken; without one the message has the reason for each
        let files = |l: &[&Vec<u8>]| l.iter().enumerate().map(|(n, d)| (n, format!("f{n}.zmt"), Ok(d.to_vec()))).collect::<Vec<_>>().into_iter();
        let other = listed(ITEMS, &[a_class_item(0, "other")]);
        assert_eq!(first_class("fast", files(&[&bad, &donor().class])).unwrap(), (1, donor().class));
        has(why(first_class("fast", files(&[&bad, &other]))), &["no class file", "f0.zmt: it lists", "model of fast 0 times", "f1.zmt: it has no", "pick another car"]);
    }

    #[test]
    fn every_handling_record_of_the_car_is_added_under_the_new_name() {
        let d = handling();
        let p = handling_patch(&d, "fast", &hash("fast"), &[], "vrcar1").unwrap();
        let items: Vec<&str> = p["patches"].as_array().unwrap().iter().map(|p| p["add"].as_str().unwrap()).collect();
        assert_eq!(items.len(), 2);
        for (i, v) in items.iter().zip(["11", "13"]) {
            assert!(i.contains(&hash("vrcar1")) && i.contains(&format!(">{v}<")) && !i.contains(&hash("fast")), "{i}");
        }
        has(why(handling_patch(&d, "slow", &hash("slow"), &[], "vrcar1")), &["no handling record 0x", "the one slow uses", "pick another"]);
        has(why(handling_patch(&d, "fast", &hash("fast"), &[], "other")), &["already has", "use another name"]);
    }

    /// A copy gets the whole records its handling needs and lacks from the nearest parent that has them, in the game's
    /// order. One that no parent has stays away, and so does one that is not asked for.
    #[test]
    fn a_missing_handling_record_comes_from_the_nearest_parent() {
        let need = [STEERING[0], SPEED[0], MASS[0]];
        let types = |own: &[_], parent: &[_], next: &[_], need: &[&str]| {
            // the last item only says in which order the types are
            let d = handled(&[("fast", 1, "p1", own), ("p1", 2, "p2", parent), ("p2", 3, "p1", next), ("order", 4, "", &[(MASS, 0.0), (SPEED, 0.0), (STEERING, 0.0)])]);
            let p = handling_patch(&d, "fast", &hash("fast"), need, "vrcar1").unwrap();
            assert_eq!(p["patches"].as_array().unwrap().len(), 1);
            let item = p["patches"][0]["add"].as_str().unwrap();
            let doc = Document::parse(item).unwrap();
            let r = doc.root_element();
            assert_eq!((text(r, HANDLING_NAME), text(r, HANDLING_PARENT)), (&*hash("vrcar1"), &*hash("p1")));
            let l: Vec<_> = kids(r).map(|k| (k.attribute("type").unwrap().to_string(), k.children().filter(Node::is_element).map(|f| f.text().unwrap().to_string()).collect::<Vec<_>>().join(" "))).collect();
            assert_eq!(child(r, HANDLING_RECORDS).unwrap().attribute("n").unwrap(), l.len().to_string());
            l
        };
        let is = |l: Vec<(String, String)>, want: &[([&str; 2], &str)]| assert_eq!(l, want.iter().map(|(t, v)| (t[0].to_string(), v.to_string())).collect::<Vec<_>>());
        // its own one stays, one comes from the parent, one from the parent's parent, and the nearest one counts
        is(types(&[(MASS, 1.0)], &[(MASS, 2.0), (STEERING, 2.0)], &[(SPEED, 3.0), (STEERING, 3.0)], &need), &[(MASS, "1 5"), (SPEED, "3 5"), (STEERING, "2 5")]);
        // no parent has the speed, and the two parents name each other
        is(types(&[(STEERING, 1.0)], &[], &[(MASS, 3.0)], &need), &[(MASS, "3 5"), (STEERING, "1 5")]);
        // an item with no records at all
        is(types(&[], &[(MASS, 2.0)], &[], &need), &[(MASS, "2 5")]);
        is(types(&[], &[(MASS, 2.0)], &[], &[]), &[]);
    }

    /// A stock car can use a handling record that does not have its name, also when there is one that does.
    #[test]
    fn a_copy_gets_the_handling_record_the_car_uses() {
        let with = |record: &str| {
            let (car, mut b) = a_car("fast", 6);
            b[16..20].copy_from_slice(&joaat(record).to_le_bytes());
            Donor { info: listed(ITEMS, &[(car, b), a_kit("fast", "kit1"), a_layout("l1", "kit1")]), ..donor() }
        };
        let p = package(&with("other"), "vrcar1", "x", None).unwrap();
        let patch: Value = serde_json::from_slice(&p.files[&format!("{HANDLING}{}", crate::patch::SUFFIX)]).unwrap();
        let items = patch["patches"].as_array().unwrap();
        let item = items[0]["add"].as_str().unwrap();
        assert_eq!(items.len(), 1);
        assert!(item.contains(&hash("vrcar1")) && item.contains(">12<") && !item.contains(&hash("other")), "{item}");
        let info = &p.files[&format!("{METADATA}/vrcar1/vehicleinfo.zmt")];
        assert_eq!(record(info, "vrcar1", &[CAR_HANDLING]).unwrap(), [hash("vrcar1")]);
        has(why(package(&with("none"), "vrcar1", "x", None)), &[&hash("none"), "the one fast uses", "pick another"]);
    }

    #[test]
    fn names_that_do_not_fit_are_refused() {
        for n in ["a", "vrcar1", "a_b_c", "123456789012345"] {
            check_name(n).unwrap();
        }
        for n in ["", "1234567890123456", "Car", "my car", "a-b", "a/b", "h\u{e9}"] {
            has(why(check_name(n)), &["1 to 15 of a-z, 0-9 and _"]);
            assert!(package(&donor(), n, "x", None).is_err());
        }
        for n in ["con", "aux", "nul", "com1"] {
            has(why(check_name(n)), &["Windows keeps it for a device"]);
        }
        for n in ["0x1", "0x12ab34cd"] {
            has(why(check_name(n)), &["it reads as a number"]);
        }
        for shown in ["", "  ", "two\nlines"] {
            has(why(package(&donor(), "vrcar1", shown, None)), &["--shown"]);
        }
    }

    #[test]
    fn the_folder_is_written_whole_and_never_over_another() {
        let dir = std::env::temp_dir().join(format!("vicerpf-newcar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = package(&donor(), "vrcar1", "The \"Fast\" One", None).unwrap();
        let m = "packs.rpf/packs/base/data/vehicles/vehicle_metadata.rpf";
        let mut want: Vec<String> = ["vehiclecontent.zmt.patch.json", "vrcar1/vehicleclass.zmt", "vrcar1/vehicleclass.zmt.like", "vrcar1/vehicleinfo.zmt", "vrcar1/vehicleinfo.zmt.like"].map(|f| format!("{m}/{f}")).into();
        want.extend(["data.rpf/data/vehiclehandling.zmt.patch.json", "data.rpf/data/lang/american_final.rpf/global.json", "stream/vrcar1.zft", "stream/vrcar1_mid.zft", "stream/vrcar1_hi.zft"].map(String::from));
        want.sort();
        assert_eq!(p.files.keys().cloned().collect::<Vec<_>>(), want);
        assert_eq!(p.files["data.rpf/data/lang/american_final.rpf/global.json"], b"{\n  \"vrcar1\": \"The \\\"Fast\\\" One\",\n  \"vrcar1_name\": \"The \\\"Fast\\\" One\"\n}\n");
        assert_eq!(cars_added(&p.files[&content_file()]), ["vrcar1"]);
        let count = || std::fs::read_dir(&dir).unwrap().count();
        // a new folder and an empty one
        std::fs::create_dir(dir.join("empty")).unwrap();
        for out in [dir.join("new"), dir.join("empty")] {
            p.write(&out, "1.0.2.1").unwrap();
            let (manifest, _) = (mods::manifest(&out).unwrap(), ());
            assert_eq!(manifest["cars"], json!([{ "name": "vrcar1", "shown": "The \"Fast\" One", "class": 6 }]));
            assert_eq!((manifest["build"].as_str(), manifest["files"].as_array().unwrap().len()), (Some("1.0.2.1"), 10));
            assert_eq!(std::fs::read(out.join("stream/vrcar1_hi.zft")).unwrap(), donor().models[2].1);
        }
        // one that holds something, and a file, stay as they are
        let full = dir.join("full");
        std::fs::create_dir(&full).unwrap();
        std::fs::write(full.join("mine.txt"), "mine").unwrap();
        std::fs::write(dir.join("file"), "mine").unwrap();
        has(why(p.write(&full, "1")), &["already holds something", "-o"]);
        has(why(p.write(&dir.join("file"), "1")), &["is a file", "-o"]);
        assert_eq!((std::fs::read_dir(&full).unwrap().count(), std::fs::read(dir.join("file")).unwrap(), count()), (1, b"mine".to_vec(), 4));
        // a stop in the middle leaves nothing
        let mut bad = package(&donor(), "vrcar1", "x", None).unwrap();
        bad.files.insert("stream/vrcar1.zft/below".into(), Vec::new());
        assert!(bad.write(&dir.join("half"), "1").is_err());
        assert_eq!(count(), 4);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A made-up game with the four files a new car changes, and the class file and models left out.
    fn game(dir: &Path) -> (Ctx, PathBuf) {
        let mut exts = vec![""; 12];
        (exts[0], exts[11]) = ("rpf", "zmt");
        let mut ctx = Ctx { exe: Exe::with_exts(&exts), ..crate::modpack::tests::ctx() };
        for n in ["packs/base/data/vehicles/vehicle_metadata", "data/lang/american_final"] {
            ctx.names.add(n);
        }
        let g = dir.join("game");
        std::fs::create_dir_all(&g).unwrap();
        std::fs::write(g.join("appxmanifest.xml"), r#"<Package><Identity Name="x" Version="1.0.2.1" /></Package>"#).unwrap();
        let cols = [(COL_LOC, 24), (COL_NAME, 8)];
        let made = |name: &str, entries: Vec<(&str, Option<u8>, Vec<u8>)>| {
            let p = dir.join(name);
            archive(&ctx, &p, &cols, entries);
            std::fs::read(p).unwrap()
        };
        let metadata = made("m.rpf", vec![("vehiclecontent", ZMT, content()), ("fast/vehicleinfo", ZMT, donor().info), ("other/vehicleinfo", ZMT, listed(ITEMS, &[a_car("other", 1), a_kit("other", "taken_kit")]))]);
        archive(&ctx, &g.join("packs.rpf"), &cols, vec![("packs/base/data/vehicles/vehicle_metadata", RPF, metadata)]);
        let texts = made("t.rpf", vec![("global", ZMT, crate::texttable::tests::table())]);
        archive(&ctx, &g.join("data.rpf"), &cols, vec![("data/vehiclehandling", ZMT, handling()), ("data/lang/american_final", RPF, texts)]);
        (ctx, g)
    }

    /// The content file: the stock cars, the car files and the class files, each a list of text.
    fn content() -> Vec<u8> {
        let lists: [&[&str]; 4] = [&["fast", "other"], &["fast/vehicleinfo", "x/y"], &["one/one", "two/two"], &["fast"]];
        let [(lights, light_names), (first, first_names)] = NAMED_IN.map(|l| l.split_once("/Item/").unwrap());
        let text: &[_] = &[(num(STOCK_CARS), 0, 92, 3, 0), (num(CAR_FILES), 16, 92, 3, 0), (num(CLASS_FILES), 32, 92, 3, 0), (0x100, 0, 68, 0, 0), (num(lights), 48, 92, 5, 0), (0x100, 0, 5, 0, 0xD1), (num(first), 64, 92, 7, 0), (0x100, 0, 5, 0, 0xD2)];
        let (light, prio): (&[_], &[_]) = (&[(num(light_names), 0, 92, 1, 0), (0x100, 0, 68, 0, 0)], &[(num(first_names), 0, 92, 1, 0), (0x100, 0, 74, 0, 0)]);
        let chars = b"fast/vehicleinfo\0".to_vec();
        let value = |t: &str| if t.len() < 15 { short(t) } else { crate::pso::tests::far(9, 0, t.len() as u16) };
        let mut blocks: Vec<(u32, Vec<u8>)> = lists.iter().map(|l| (0x44, l.iter().flat_map(|t| value(t)).collect())).collect();
        blocks.push((0x4A, joaat("fast").to_le_bytes().to_vec()));
        let array = |n: u32, b: u64| [&n.to_le_bytes()[..], &n.to_le_bytes(), &b.to_le_bytes()].concat();
        blocks.extend([(0xD1, [array(1, 10), array(1, 4)].concat()), (0xD2, array(1, 5))]);
        blocks.push((0xF2, [array(2, 1), array(2, 2), array(2, 3), array(2, 6), array(1, 7)].concat()));
        // the first list of light files has another car
        blocks.extend([(0x10, chars), (0x44, short("other"))]);
        psin(&blocks, &[(0xD1, 16, light), (0xD2, 16, prio), (0xF2, 80, text)], 8)
    }

    fn lines(d: &[u8], list: &str) -> Vec<String> {
        let x = xml(d).unwrap();
        let doc = Document::parse(&x).unwrap();
        if let Some((_, names)) = list.split_once("/Item/") {
            let lists = doc.descendants().filter(|n| n.has_tag_name(names));
            return lists.flat_map(|l| l.children()).filter_map(|i| i.first_child()?.text()).map(String::from).collect();
        }
        items(&doc, list).unwrap().iter().map(|i| i.text().unwrap_or("").to_string()).collect()
    }

    /// Two cars installed together, one removed: the other is whole, then without both nothing is left.
    #[test]
    fn two_cars_install_together_and_each_can_go() {
        let dir = std::env::temp_dir().join(format!("vicerpf-twocars-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = game(&dir);
        let root = dir.join("mods");
        let src = |n: &str| dir.join(format!("src-{n}"));
        let cars = ["vrcar1", "vrcar2"];
        for n in cars {
            package(&donor(), n, &format!("Shown {n}"), None).unwrap().write(&src(n), "1.0.2.1").unwrap();
        }
        let stock = mods::tests::snapshot(&g);
        // the stock lists with these cars' own lines after them, and their files and streamed models
        let check = |on: &[&str]| {
            let all = ctx.archives(&root.join("rpf")).unwrap();
            let read = |label: &str, stem: &str| {
                let a = all.iter().find(|a| a.label == label)?;
                a.entries.iter().find(|e| e.name == name64(stem)).map(|e| a.read(&ctx.exe, e).unwrap())
            };
            let with = |own: &[&str], file: &str| own.iter().map(|s| s.to_string()).chain(on.iter().map(|n| format!("{n}/{file}"))).collect::<Vec<_>>();
            let c = read(METADATA, "vehiclecontent").unwrap();
            let named = |own: &[&str]| own.iter().chain(on).map(|n| n.to_string()).collect::<Vec<_>>();
            assert_eq!(lines(&c, STOCK_CARS), named(&["fast", "other"]));
            assert_eq!(lines(&c, NAMED_IN[0]), named(&["other", "fast"]));
            assert_eq!(lines(&c, NAMED_IN[1]), named(&["fast"]).iter().map(|n| hash(n)).collect::<Vec<_>>());
            assert_eq!(lines(&c, CAR_FILES), with(&["fast/vehicleinfo", "x/y"], "vehicleinfo"));
            assert_eq!(lines(&c, CLASS_FILES), with(&["one/one", "two/two"], "vehicleclass"));
            let h = shown(&read("data.rpf", "data/vehiclehandling").unwrap(), HANDLINGS);
            assert_eq!((&h[..3], h.len()), (&shown(&handling(), HANDLINGS)[..], 3 + 2 * on.len()));
            let texts = crate::texttable::entries(&read(TEXTS, "global").unwrap()).unwrap().unwrap();
            let own = crate::texttable::entries(&crate::texttable::tests::table()).unwrap().unwrap();
            assert!(texts.len() == own.len() + 2 * on.len() && own.iter().all(|t| texts.contains(t)));
            for n in cars {
                let p = package(&donor(), n, "x", None).unwrap();
                let is_on = on.contains(&n);
                assert_eq!(h[3..].iter().filter(|i| i.1[0] == hash(n)).count(), 2 * is_on as usize);
                for l in labels(n) {
                    assert_eq!(texts.iter().any(|t| *t == (joaat(&l), format!("Shown {n}"))), is_on, "{l}");
                }
                for f in ["vehicleinfo", "vehicleclass"] {
                    assert_eq!(read(METADATA, &format!("{n}/{f}")), is_on.then(|| p.files[&format!("{METADATA}/{n}/{f}.zmt")].clone()), "{n}/{f}");
                }
                for (rest, bytes) in donor().models {
                    let f = root.join("loose").join(n).join("stream").join(format!("{n}{rest}"));
                    assert_eq!(std::fs::read(f).ok(), is_on.then_some(bytes));
                }
            }
        };
        let install = |n: &str| mods::install(&ctx, &g, &root, &src(n), false);
        for (first, last) in [("vrcar1", "vrcar2"), ("vrcar2", "vrcar1")] {
            install(first).unwrap();
            check(&[first]);
            install(last).unwrap();
            check(&[first, last]);
            mods::uninstall(&ctx, &g, &root, first).unwrap();
            check(&[last]);
            // the same mod again takes its own place
            install(last).unwrap();
            check(&[last]);
            mods::uninstall(&ctx, &g, &root, last).unwrap();
            let left: Vec<_> = crate::modpack::files(&root.join("rpf")).unwrap_or_default();
            assert!(!root.join("loose").exists() && left.iter().all(|f| !f.0.ends_with(".rpf")), "{left:?}");
        }
        assert!(mods::tests::snapshot(&g) == stock, "the game's files are as they were");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A car with values of its own, installed: the stock car's file is the same bytes and its records the same values.
    #[test]
    fn a_car_of_its_own_leaves_the_donor_as_it_was() {
        let dir = std::env::temp_dir().join(format!("vicerpf-owncar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = game(&dir);
        let (src, root) = (dir.join("src"), dir.join("mods"));
        let p = package(&with_body(&[], false), "vrcar1", "Mine", Some(&an_own())).unwrap();
        p.write(&src, "1.0.2.1").unwrap();
        assert_eq!(mods::manifest(&src).unwrap()["cars"][0]["class"], 3);
        mods::install(&ctx, &g, &root, &src, false).unwrap();
        let read = |at: &Path, label: &str, stem: &str| {
            let all = ctx.archives(at).unwrap();
            let a = all.iter().find(|a| a.label == label).unwrap();
            a.read(&ctx.exe, a.entries.iter().find(|e| e.name == name64(stem)).unwrap()).unwrap()
        };
        let rpf = root.join("rpf");
        for f in ["fast/vehicleinfo", "other/vehicleinfo"] {
            assert!(read(&rpf, METADATA, f) == read(&g, METADATA, f), "{f}");
        }
        assert_eq!(read(&rpf, METADATA, "vrcar1/vehicleinfo"), p.files[&format!("{METADATA}/vrcar1/vehicleinfo.zmt")]);
        let h = shown(&read(&rpf, "data.rpf", "data/vehiclehandling"), HANDLINGS);
        assert_eq!(h[..3], shown(&handling(), HANDLINGS));
        assert_eq!(h[3..].iter().map(|i| i.1.iter().map(|t| t.trim().to_string()).collect::<Vec<_>>()).collect::<Vec<_>>(), vec![vec![hash("vrcar1"), "99".into(), hash(""), String::new()]; 2]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A car or a streamed file that another mod has, one car too many, and a folder that is the person's own.
    #[test]
    fn an_install_that_clashes_is_refused_and_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("vicerpf-carclash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = game(&dir);
        let root = dir.join("mods");
        let install = |d: &Path| mods::install(&ctx, &g, &root, d, false);
        let car = |n: &str| {
            let d = dir.join(format!("src-{n}"));
            package(&donor(), n, "x", None).unwrap().write(&d, "1.0.2.1").unwrap();
            d
        };
        // the person's own loose folder is not taken, nor removed
        let own = root.join("loose/vrcar1/stream");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("mine.zft"), "mine").unwrap();
        let one = car("vrcar1");
        has(why(install(&one)), &["not from vicerpf", "Move that folder away"]);
        assert_eq!(std::fs::read(own.join("mine.zft")).unwrap(), b"mine");
        std::fs::remove_dir_all(root.join("loose")).unwrap();
        install(&one).unwrap();
        let before = mods::tests::snapshot(&root);
        let model = &donor().models[0].1;
        let same = mods::tests::a_mod(&dir, "samecar", &[(&content_file(), &serde_json::to_vec(&content_patch("vrcar1", &[])).unwrap())]);
        has(why(install(&same)), &["vrcar1 already adds a car named vrcar1", "uninstall that mod first"]);
        let file = mods::tests::a_mod(&dir, "samefile", &[("stream/VRCAR1.zft", model)]);
        has(why(install(&file)), &["vrcar1 already has the streamed file", "uninstall that mod first"]);
        let broken = mods::tests::a_mod(&dir, "broken", &[("stream/else.zft", b"no header")]);
        has(why(install(&broken)), &["stream/else.zft", "RSC8"]);
        // a mod may hold nothing but streamed files
        install(&mods::tests::a_mod(&dir, "models", &[("stream/else.zft", model)])).unwrap();
        assert_eq!(&std::fs::read(root.join("loose/models/stream/else.zft")).unwrap(), model);
        mods::uninstall(&ctx, &g, &root, "models").unwrap();
        assert!(!root.join("loose/models").exists());
        // 347 more fit, 348 don't: the small game has 2 of its own
        let many = |name: &str, n: usize| {
            let add: String = (0..n).map(|i| format!("<Item>c{i}/vehicleinfo</Item>")).collect();
            let p = json!({ "patches": [{ "xpath": format!("/*/{CAR_FILES}"), "add": add }] });
            mods::tests::a_mod(&dir, name, &[(&content_file(), &serde_json::to_vec(&p).unwrap())])
        };
        has(why(install(&many("toomany", 348))), &["room for 350 cars", "there would be 351", "uninstall"]);
        assert!(mods::tests::snapshot(&root) == before, "refused installs change nothing");
        install(&many("full", 347)).unwrap();
        has(why(install(&car("vrcar2"))), &["there would be 351"]);
        // the name of a car a mod adds is refused before the game is read
        let e = why(copy(&ctx, &g, "fast", "vrcar1", None, Some(&root), &dir.join("out")));
        has(e, &["the installed mod vrcar1", "use another name"]);
        assert!(!dir.join("out").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Every car of the game is copied in memory. Prints how many can be, and each reason with the cars it stops.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_stock_car_copies_or_says_why() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        // the archives inside others are found by their names
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let game = Game::open(&ctx, &dir).unwrap();
        game.check_new("vrcar1").unwrap();
        let cars = game.cars().unwrap();
        let (mut good, mut bad) = (0, BTreeMap::<String, Vec<&str>>::new());
        let (mut wrapped, mut elsewhere, mut plated) = (0, Vec::new(), Vec::new());
        for car in &cars {
            match game.donor(car).and_then(|d| Ok((package(&d, "vrcar1", "x", Some(&Own { wraps: true, ..Own::default() }))?, d))) {
                Ok((p, d)) => {
                    good += 1;
                    let file = |f: &str| p.files.get(&format!("{METADATA}/vrcar1/{f}.zmt")).map(|b| xml(b).unwrap());
                    let (old, new) = (xml(&d.info).unwrap(), file("vehicleinfo").unwrap());
                    let (old, new) = (Document::parse(&old).unwrap(), Document::parse(&new).unwrap());
                    let (old, new) = (items(&old, ITEMS).unwrap(), items(&new, ITEMS).unwrap());
                    // the kit and the layout have as many parts as the donor's, but for a number plate the layout got
                    let kit = *new.iter().find(|i| is(i, KIT)).unwrap();
                    let layout = *new.iter().find(|i| is(i, LAYOUT)).unwrap();
                    let count = |i: Node, l: &str| entries(i, l).count();
                    let name = tag("name");
                    let (k, on) = old.iter().filter(|i| is(i, KIT) && text(**i, KIT_CAR) == model_hex(car)).find_map(|k| {
                        let on: Vec<_> = old.iter().copied().filter(|l| is(l, LAYOUT) && text(*l, LAYOUT_KIT) == text(*k, &name)).collect();
                        (!on.is_empty()).then_some((*k, on))
                    }).unwrap();
                    assert_eq!(count(k, KIT_PARTS), count(kit, KIT_PARTS), "{car}: the kit of the copy has other parts");
                    let of = |l: Node| -> Vec<String> { entries(l, LAYOUT_PARTS).map(|i| i.text().unwrap_or("").to_string()).collect() };
                    let (plate, mut want) = (plate_for(on[0], &on, &d.plates), of(on[0]));
                    if !plate.is_empty() {
                        want.retain(|t| t != NO_PLATE);
                        want.extend(plate.iter().map(|t| t.to_string()));
                        assert_eq!(of(layout)[want.len() - plate.len()..], plate, "{car}: the plate is not at the end");
                        plated.push(car.as_str());
                    }
                    assert_eq!(want.len(), count(layout, LAYOUT_PARTS), "{car}: the layout of the copy has other parts");
                    // no name of a wrap or of a picture is in both cars
                    let donors = wraps(&old);
                    assert!(!new.iter().flat_map(|i| texts(*i)).any(|t| donors.contains(t)), "{car}: a wrap has the donor's name");
                    let named = |x: &str| -> HashSet<String> {
                        let x = Document::parse(x).unwrap();
                        items(&x, ITEMS).unwrap().iter().map(|i| text(*i, &tag("name")).to_string()).filter(|n| n.starts_with("0x") && n != NO_NAME).collect()
                    };
                    let theirs = d.other.iter().find(|o| o.0 == "vehicleinfostr").map(|o| named(&xml(&o.1).unwrap())).unwrap_or_default();
                    let ours = file("vehicleinfostr").map(|x| named(&x)).unwrap_or_default();
                    assert!(ours.is_disjoint(&theirs), "{car}: a picture has the donor's name");
                    let shows: Vec<_> = new.iter().filter(|i| is(i, WRAP)).map(|i| text(*i, &tag("data"))).collect();
                    wrapped += usize::from(!shows.is_empty());
                    assert!(!shows.iter().any(|n| theirs.contains(*n)), "{car}: a wrap names the donor's picture");
                    if shows.iter().any(|n| !ours.contains(*n)) {
                        elsewhere.push(car.as_str());
                    }
                }
                Err(e) => bad.entry(format!("{e:#}").replace(car.as_str(), "<car>")).or_default().push(car),
            }
        }
        println!("{good} of {} cars can be copied, {wrapped} of them with wraps", cars.len());
        println!("{} got a number plate from another layout: {}", plated.len(), plated.join(" "));
        println!("{} have a wrap whose picture isn't in their own file: {}", elsewhere.len(), elsewhere.join(" "));
        for (why, of) in &bad {
            println!("{} cars: {why}\n  {}", of.len(), of.join(" "));
        }
        assert!(good > 0);
    }

    /// Every car of the game finds the handling record it uses. Prints the cars whose record has another name.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_stock_car_finds_its_handling_record() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        // the archives inside others are found by their names
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let game = Game::open(&ctx, &dir).unwrap();
        let metadata = game.archive(METADATA).unwrap();
        let handling = game.read(game.archive("data.rpf").unwrap(), "data/vehiclehandling").unwrap();
        let cars = game.cars().unwrap();
        let mut bad = Vec::new();
        for car in &cars {
            let found = game.read(metadata, &format!("{car}/vehicleinfo")).and_then(|d| {
                let used = record(&d, car, &[CAR_HANDLING])?.remove(0);
                let n = handling_patch(&handling, car, &used, &[], "vrcar1")?["patches"].as_array().map_or(0, Vec::len);
                Ok((used, n))
            });
            match found {
                Ok((used, n)) if used != hash(car) || n != 1 => println!("{car} uses {used}, records: {n}"),
                Ok(_) => {}
                Err(e) => bad.push(format!("{car}: {e:#}")),
            }
        }
        println!("{} of {} cars find their record", cars.len() - bad.len(), cars.len());
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// With no name list the archives are found by their names' hashes, and the car installs in the same places.
    #[test]
    fn a_car_needs_no_name_list() {
        let dir = std::env::temp_dir().join(format!("vicerpf-nonames-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = game(&dir);
        let cols = [(COL_LOC, 24), (COL_NAME, 8)];
        let p = dir.join("c.rpf");
        archive(&ctx, &p, &cols, vec![("vehicles_cars_sport", ZMT, handling())]);
        archive(&ctx, &g.join("levels.rpf"), &cols, vec![("levels/americas/vehicles/vehicles_cars_sport", RPF, std::fs::read(&p).unwrap())]);
        let bare = Ctx { names: crate::Names::default(), ..game(&dir.join("other")).0 };
        assert!(!bare.archives(&g).unwrap().iter().any(|a| a.label == METADATA), "the list is empty");
        let small = Game::open(&bare, &g).unwrap();
        for label in [METADATA, "levels.rpf/levels/americas/vehicles/vehicles_cars_sport.rpf"] {
            assert_eq!(small.archive(label).unwrap().label, label);
        }
        assert_eq!(small.cars().unwrap(), ["fast", "other"]);
        small.check_new("vrcar1").unwrap();
        has(why(small.check_new("taken")), &["taken_kit", "use another name"]);
        let (src, root) = (dir.join("src"), dir.join("mods"));
        let p = package(&donor(), "vrcar1", "x", None).unwrap();
        p.write(&src, "1.0.2.1").unwrap();
        mods::install(&bare, &g, &root, &src, false).unwrap();
        let all = ctx.archives(&root.join("rpf")).unwrap();
        let a = all.iter().find(|a| a.label == METADATA).unwrap();
        let e = a.entries.iter().find(|e| e.name == name64("vrcar1/vehicleinfo")).unwrap();
        assert_eq!(a.read(&ctx.exe, e).unwrap(), p.files[&format!("{METADATA}/vrcar1/vehicleinfo.zmt")]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_copy_that_can_not_be_made_says_why_and_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("vicerpf-nocopy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = game(&dir);
        let out = dir.join("out");
        let copy = |from: &str, new: &str| why(copy(&ctx, &g, from, new, None, None, &out));
        has(copy("fast", "Bad Name"), &["1 to 15 of"]);
        has(copy("slow", "vrcar1"), &["slow is not one of the game's 2 cars", "like banshee"]);
        has(copy("fast", "vrcar1"), &["no class file", "pick another car"]);
        let game = Game::open(&ctx, &g).unwrap();
        has(why(game.check_new("other")), &["the game has a car named other"]);
        has(why(game.check_new("taken")), &["taken_kit", "use another name"]);
        game.check_new("vrcar1").unwrap();
        assert!(!out.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
