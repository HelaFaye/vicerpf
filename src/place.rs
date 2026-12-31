//! GTA V placement (`.ymap` and `.ytyp`) as GTA VI's (`.zmap` and `.ztyp`, and a `.zmt` for the rooms of an interior),
//! at a new spot in the world.
//!
//! GTA VI's files are PSO resources, which name none of their fields and list the types of all their arrays, so a new
//! one starts as a small file of the player's own game. For a map and its models that is one with one item in it: the
//! item becomes the first of ours, and the others are copies of it. For an interior only its types are used.
//!
//! A position turns about the map's own middle and moves to the new spot. Both games store an outdoor entity's rotation
//! the wrong way round (from the world to the model), so without a turn it stays as it is. GTA VI finds a model and its
//! textures by the 64-bit hash of their names, which the 32-bit ones in the files of GTA V do not give: the names
//! themselves are needed, and they come from the names of the files beside the `.ymap` and the `.ytyp`.

use crate::interior;
use crate::psin::Dict;
use crate::ymap::{self, Archetype, Entity, Map, Types};
use crate::{hash, pso, ydr, Ctx};
use anyhow::{bail, ensure, Context, Result};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use vicerpf_core::{exe::Exe, rpf::Entry, write};

/// The files of the game that new ones start from, both with one item of the plainest kind.
pub(crate) const METADATA: &str = "levels.rpf/levels/americas/map/environment/island_01/city/north_beach/nb_metadata.rpf";
pub(crate) const ZMAP: &str = "nb_21_hd_13_500_500.zmap";
pub(crate) const ZTYP: &str = "nb_13_long_0.ztyp";
/// And those for an interior: a type file with one that has every part, a map file that places one with nothing behind
/// it, and a room file.
const INSIDE: [(&str, &str); 3] = [
    ("levels.rpf/levels/americas/interiors/unique/sb2_interiors_metadata.rpf", "sb27_ffd_2.ztyp"),
    (METADATA, "nb_17_interior_mapint_nb_17_parking_milo_.zmap"),
    ("levels.rpf/levels/americas/interiors/unique/sb2_interiors.rpf", "sb39_rfa_1_e1_bespoke.zmt"),
];

/// The most entities in one `.zmap`: the game's largest has 1,686.
const MOST: usize = 1500;

/// The largest number a file or the command line can give, in metres or degrees: more overflows further on.
const LARGEST: f32 = 1e6;

/// How far a thing is seen from when the file does not say (0), in metres.
pub const SEEN: f32 = 100.0;
/// The least distance an interior is loaded from.
const NEAREST: f32 = 120.0;
/// The most interiors, described and placed: each is a file of its own.
const INTERIORS: usize = 1000;
/// The most things, rooms, portals and sets in all interiors together.
const INSIDES: usize = 50_000;

// names of fields, as the XML shows them without a name list
const NAME: &str = "_0xE6E17F14";
const NAME64: &str = "_0x8BFB6095";
const PARENT: &str = "_0x6C0F9C8C";
const ENTITIES: &str = "_0xCCAB9307";
const ARCHETYPES: &str = "_0x018A3B1B";
const EXTENSIONS: &str = "_0xF17E7F28";
const ID: &str = "_0x1B60404D";
const GUID: &str = "_0x9A7B6E6D";
const FLAGS: &str = "_0x67D26872";
const LOD: &str = "_0xBF74DFA7";
/// a number that all things outside in one area share
const AREA: &str = "_0x7850BF1A";

/// Where a map goes: `from` is the point of the map that lands on `at`, and the map turns about it by `turn` degrees,
/// anticlockwise seen from above.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub from: [f32; 3],
    pub at: [f32; 3],
    pub turn: f32,
}

impl Spot {
    pub(crate) fn point(&self, p: [f32; 3]) -> [f32; 3] {
        let (s, c) = (self.turn as f64).to_radians().sin_cos();
        let d: [f64; 3] = std::array::from_fn(|i| p[i] as f64 - self.from[i] as f64);
        [d[0] * c - d[1] * s + self.at[0] as f64, d[0] * s + d[1] * c + self.at[1] as f64, d[2] + self.at[2] as f64].map(|v| v as f32)
    }

    /// The rotation to store for one stored in GTA V's file.
    fn stored(&self, q: [f32; 4]) -> [f32; 4] {
        let (s, c) = (self.turn as f64 / 2.0).to_radians().sin_cos();
        let [x, y, z, w] = q.map(|v| v as f64);
        unit([x * c - y * s, y * c + x * s, z * c - w * s, w * c + z * s])
    }

    /// The same as a matrix of four rows, the last the move: what a collision file's shapes go through.
    pub fn matrix(&self) -> [f32; 16] {
        let (s, c) = (self.turn as f64).to_radians().sin_cos();
        let (s, c) = (s as f32, c as f32);
        let o = self.point([0.0; 3]);
        [c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, o[0], o[1], o[2], 1.0]
    }
}

/// A rotation made as long as one is, or none when it has no length.
pub fn unit(q: [f64; 4]) -> [f32; 4] {
    let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    if n.is_finite() && n > 1e-6 { q.map(|v| (v / n) as f32) } else { [0.0, 0.0, 0.0, 1.0] }
}

pub type Box3 = ([f32; 3], [f32; 3]);

pub const NOTHING: Box3 = ([f32::MAX; 3], [f32::MIN; 3]);

pub fn join(a: Box3, b: Box3) -> Box3 {
    (std::array::from_fn(|i| a.0[i].min(b.0[i])), std::array::from_fn(|i| a.1[i].max(b.1[i])))
}

/// `v` turned back by a stored rotation, so from the model to the world.
pub(crate) fn turned(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let (u, w) = ([-q[0], -q[1], -q[2]], q[3]);
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross(u, v).map(|x| 2.0 * x);
    let s = cross(u, t);
    std::array::from_fn(|i| v[i] + w * t[i] + s[i])
}

/// The box around a thing of archetype `a` at `p`, with the stored rotation `q`.
pub(crate) fn around(a: &Archetype, scale: [f32; 2], p: [f32; 3], q: [f32; 4]) -> Box3 {
    (0..8).fold(NOTHING, |b, i| {
        let c: [f32; 3] = std::array::from_fn(|k| if i >> k & 1 == 0 { a.low[k] } else { a.high[k] } * scale[usize::from(k == 2)]);
        let v = turned(q, c);
        let v = std::array::from_fn(|k| p[k] + v[k]);
        join(b, (v, v))
    })
}

/// The box around the box `b` at `p`, with the stored rotation `q`.
fn boxed(b: Box3, p: [f32; 3], q: [f32; 4]) -> Box3 {
    (0..8).fold(NOTHING, |all, i| {
        let v = turned(q, std::array::from_fn(|k| if i >> k & 1 == 0 { b.0[k] } else { b.1[k] }));
        let v = std::array::from_fn(|k| p[k] + v[k]);
        join(all, (v, v))
    })
}

/// Whether each is a number, and none too large.
pub fn sane<'a>(v: impl IntoIterator<Item = &'a f32>) -> bool {
    v.into_iter().all(|v| v.abs() <= LARGEST)
}

/// What was not carried over, and why; each with how many.
#[derive(Default, Debug, PartialEq)]
pub struct Notes {
    /// archetypes in the `.ztyp`
    pub kinds: usize,
    /// entities in the `.zmap` files
    pub placed: usize,
    /// what the archetypes left out are, by the reason
    pub kinds_out: BTreeMap<&'static str, Vec<String>>,
    /// the entities left out, by the reason
    pub out: BTreeMap<&'static str, usize>,
    /// models that have no box in the `.ytyp`
    pub no_box: Vec<String>,
    /// models from a `.ydd`: each has to become a `.zdr` of its own
    pub shared: Vec<String>,
    /// texture dictionaries whose names are not known: the model's own name is written
    pub textures: Vec<String>,
    /// lights, ladders and other extras on models and entities
    pub extras: usize,
    /// archetypes and entities that had flags: what each does in GTA V is not looked at
    pub flags: [usize; 2],
    pub interiors: Vec<Room>,
    /// how many times an interior is placed
    pub instances: usize,
    /// how many of those had a scale of their own: the new one stands at its usual size
    pub scaled: usize,
}

/// An interior that was written.
#[derive(Debug, PartialEq)]
pub struct Room {
    /// what its `.zmt` is called, and what its collision has to be called too
    pub name: String,
    /// whether that is its name in GTA V
    pub known: bool,
    /// how many times it is placed
    pub placed: usize,
    pub rooms: usize,
    pub portals: usize,
    pub sets: usize,
    pub entities: usize,
    pub exits: usize,
    /// rooms that had no box and got the interior's
    pub rooms_without_box: usize,
    /// things in no room and no portal: they went to the first room, the outside
    pub loose: usize,
    /// what GTA V's has and this one does not, and how many of each
    pub dropped: Vec<(&'static str, usize)>,
}

/// A map at its new spot: the files, each a name and its bytes, as `mod pack` takes them.
pub struct Placed {
    pub files: Vec<(String, Vec<u8>)>,
    pub spot: Spot,
    pub notes: Notes,
}

/// A name's 64-bit hash as the files show it: its bytes, the lowest first.
pub fn hex64(name: &str) -> String {
    format!("{:016x}", hash::name64(name).swap_bytes())
}

pub fn hex32(name: &str) -> String {
    format!("0x{:08X}", hash::joaat(name))
}

pub fn list(v: &[f32]) -> String {
    v.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(", ")
}

/// Where the text of the first `tag` in `xml` is.
fn text(xml: &str, tag: &str) -> Option<std::ops::Range<usize>> {
    let mut from = 0;
    loop {
        let open = from + xml[from..].find(&format!("<{tag}"))? + 1 + tag.len();
        let rest = &xml[open..];
        if rest.starts_with('>') || rest.starts_with(" hex=") {
            let a = open + rest.find('>')? + 1;
            return Some(a..a + xml[a..].find("</")?);
        }
        from = open;
    }
}

fn set(xml: &mut String, tag: &str, value: &str) -> Result<()> {
    let at = text(xml, tag).with_context(|| format!("the game's file has no field {tag}"))?;
    xml.replace_range(at, value);
    Ok(())
}

/// A file of the game to start from: its data, its virtual size, and its XML in three parts: up to the one item of its
/// array `tag`, the item, and the rest.
struct Start<'a> {
    d: &'a [u8],
    virt: u64,
    tag: &'static str,
    before: String,
    item: String,
    after: String,
}

impl<'a> Start<'a> {
    fn new((d, virt): (&'a [u8], u64), tag: &'static str) -> Result<Start<'a>> {
        let xml = shown(d, virt)?;
        let open = format!("<{tag} n=\"1\">\n");
        let a = xml.find(&open).context("it does not have one item")? + open.len();
        let b = a + xml[a..].find(&format!("</{tag}>")).context("its array does not end")?;
        let b = xml[..b].rfind('\n').context("its array does not end")? + 1;
        let item = xml[a..b].to_string();
        ensure!(item.matches("<Item").count() == 1 && item.contains(&format!("<{EXTENSIONS} n=\"0\" />")), "its item has more inside than expected");
        Ok(Start { d, virt, tag, before: xml[..a].to_string(), item, after: xml[b..].to_string() })
    }

    /// The file with `items` in place of its one, as `mod pack` takes it. It has to read back as it was meant.
    fn finish(mut self, head: &[(&str, String)], items: &[String]) -> Result<Vec<u8>> {
        for (t, v) in head {
            // the fields of the file itself are before its array or after it, and `name` is in both
            let part = if text(&self.before, t).is_some() { &mut self.before } else { &mut self.after };
            set(part, t, v)?;
        }
        let one = format!("<{} n=\"1\">\n", self.tag);
        let before = self.before.replace(&one, &format!("<{} n=\"{}\">\n", self.tag, items.len()));
        let xml = [&before, &items.concat(), &self.after].map(String::as_str).concat();
        let made = pso::apply(self.d, self.virt, &xml)?;
        let phys = self.d.len() - self.virt as usize;
        let virt = made.len().checked_sub(phys).context("the file made is too short")?;
        ensure!(shown(&made, virt as u64)? == xml, "the file made does not read back as it was meant");
        Ok(wrapped(&made, virt, phys))
    }
}

fn wrapped(made: &[u8], virt: usize, phys: usize) -> Vec<u8> {
    [&b"VRES"[..], &[1, virt as u32, phys as u32].map(u32::to_le_bytes).concat(), made].concat()
}

/// What a file holds, whatever its layout: its XML without the root's block number and the spaces before a line.
fn values(xml: &str) -> String {
    xml.lines().skip(2).map(|l| l.trim_start().split(" block=\"").next().unwrap_or(l)).collect()
}

/// A file made whole from the XML, with the structures of the game's file `d`.
fn whole((d, virt): (&[u8], u64), xml: &str) -> Result<Vec<u8>> {
    let (made, virt) = pso::build::build(d, virt, xml)?;
    ensure!(values(&shown(&made, virt)?) == values(xml), "the file made does not read back as it was meant");
    Ok(wrapped(&made, virt as usize, 0))
}

/// The root of the game's file `d`: its opening lines, what is in it, and its end.
fn root((d, virt): (&[u8], u64)) -> Result<[String; 3]> {
    let xml = shown(d, virt)?;
    let a = xml.find("\n<_").and_then(|a| Some(a + 1 + xml[a + 1..].find('\n')? + 1)).context("it has no root")?;
    let b = xml.rfind("\n</").context("its root does not end")? + 1;
    ensure!(a <= b, "its root is empty");
    Ok([xml[..a].to_string(), xml[a..b].to_string(), xml[b..].to_string()])
}

/// The game's file `d` with other items in its array `tag`, and `head` in the fields before it.
fn refilled(d: (&[u8], u64), tag: &str, head: &[(&str, String)], items: &[String]) -> Result<Vec<u8>> {
    let [open, inner, close] = root(d)?;
    // two spaces before it: an array of the root, not one inside an item
    let a = format!("\n{inner}").find(&format!("\n  <{tag} n=\"")).context("it does not have the array")?;
    let line = a + inner[a..].find('\n').context("its array does not end")? + 1;
    let end = format!("\n  </{tag}>\n");
    let b = if inner[a..line].ends_with("/>\n") { line } else { a + inner[a..].find(&end).context("its array does not end")? + end.len() };
    let mut before = inner[..a].to_string();
    for (t, v) in head {
        set(&mut before, t, v)?;
    }
    whole(d, &[open, before, interior::array(tag, items), inner[b..].to_string(), close].concat())
}

/// A type file with only the archetype `of` of the game's file `d`, all it has, under the new name `name`. It shows the
/// model of the old one.
pub(crate) fn renamed(d: (&[u8], u64), of: &str, name: &str) -> Result<Vec<u8>> {
    let xml = shown(d.0, d.1)?;
    let old = hex64(of);
    // four spaces before it: an item of the root's array, not one inside an item
    let mut items = xml.split_inclusive("\n    </Item>\n").filter_map(|i| Some(&i[i.find("    <Item")?..]));
    let mut item = items.find(|i| own(i, NAME64).is_some_and(|r| i[r] == old)).with_context(|| format!("the game's file has no {of}"))?.to_string();
    call(&mut item, name)?;
    refilled(d, ARCHETYPES, &[], &[item])
}

/// Gives an archetype the name `name` and IDs of its own.
fn call(item: &mut String, name: &str) -> Result<()> {
    let id = format!("{name}/type");
    for (tag, v) in [(NAME64, hex64(name)), ("_0x66D9CB52", hex32(name)), (NAME, hex32(name)), (ID, hex64(&id))] {
        let at = own(item, tag).with_context(|| format!("the game's file has no field {tag}"))?;
        item.replace_range(at, &v);
    }
    if let Some(at) = own(item, GUID) {
        item.replace_range(at, &hash::name64(&id).to_string());
    }
    Ok(())
}

/// Where the text of the field `tag` of an item of the root's array is. What the item has inside, such as a light, can
/// have fields with the same tag, further in and before it.
fn own(item: &str, tag: &str) -> Option<std::ops::Range<usize>> {
    let a = item.find(&format!("\n      <{tag}"))?;
    text(&item[a..], tag).map(|r| a + r.start..a + r.end)
}

/// The XML without any names, so that a field is found whatever name list the player has.
fn shown(d: &[u8], virt: u64) -> Result<String> {
    pso::to_xml(d, virt, &Dict(&|_| None))?.context("it does not read as placement")
}

/// What an archetype is here, or why it can't be placed.
fn why_not(a: &Archetype, name: Option<&String>, asset: Option<&String>) -> Option<&'static str> {
    if let Some(i) = &a.interior {
        interior::why_not(a, i)
    } else if a.asset_kind == 4 {
        Some("interiors without a room")
    } else if a.asset_kind == 1 {
        Some("breakable models (.yft)")
    } else if a.asset_kind != 2 && a.asset_kind != 3 {
        Some("things without a model")
    } else if a.hours.is_some() {
        Some("models only there at some hours")
    } else if !sane(a.low.iter().chain(&a.high).chain(&a.centre).chain([&a.radius, &a.lod])) {
        Some("models with a box or a distance that is not a number or too large")
    } else if name.is_none() || asset.is_none() {
        Some("models whose name is not known: put their .ydr beside the .ytyp")
    } else {
        None
    }
}

/// How far `e` is seen from.
fn reach(e: &Entity, a: &Archetype) -> f32 {
    [e.lod, a.lod].into_iter().find(|v| *v > 0.0).unwrap_or(SEEN)
}

/// The distance to write for `e`: its own, or that its kind has (-1).
fn seen_from(e: &Entity, a: &Archetype) -> f32 {
    if e.lod > 0.0 || a.lod <= 0.0 { reach(e, a) } else { -1.0 }
}

type Kinds<'a> = BTreeMap<u32, std::result::Result<&'a Archetype, &'static str>>;

/// What `e` is, or why it can't be placed. `inside` is for one in an interior.
fn kind_of<'a>(kinds: &Kinds<'a>, e: &Entity, inside: bool) -> std::result::Result<&'a Archetype, &'static str> {
    let a = match kinds.get(&e.archetype) {
        None => return Err("things the .ytyp files do not describe (GTA V's own, or of another mod)"),
        Some(a) => (*a)?,
    };
    if a.interior.is_some() != e.interior.is_some() || (inside && a.interior.is_some()) {
        Err("interiors placed as a model, or the other way round")
    // 0 is the near model and 5 one without a far version; the rest are the far versions
    } else if e.level != 0 && e.level != 5 {
        Err("models for far away")
    } else if !sane(e.position.iter().chain(&e.rotation).chain(&e.scale).chain([&e.lod])) {
        Err("things with a position, a size or a distance that is not a number or too large")
    } else {
        Ok(a)
    }
}

/// Why the interior `i` is one too many, if it is. `so_far` is how many there are and how much is in them.
fn too_many(so_far: &mut [usize; 2], i: &ymap::Interior) -> Option<&'static str> {
    let now = [so_far[0] + 1, so_far[1] + interior::size(i)];
    if now[0] > INTERIORS {
        Some("interiors past the first 1000")
    } else if now[1] > INSIDES {
        Some("interiors with more in them than fits: 50000 things, rooms, portals and sets in all")
    } else {
        *so_far = now;
        None
    }
}

/// What the maps place: the entities of each `.zmap`, and the interiors.
type Sorted<'a> = (Vec<Vec<(usize, &'a Entity, &'a Archetype)>>, Vec<&'a Entity>);

fn sorted<'a>(maps: &'a [Map], kinds: &Kinds<'a>, notes: &mut Notes) -> Sorted<'a> {
    let (mut kept, mut milos) = (Vec::new(), Vec::new());
    for m in maps {
        let mut here = Vec::new();
        for (i, e) in m.entities.iter().enumerate() {
            let no = match kind_of(kinds, e, false) {
                Ok(a) if a.interior.is_none() => {
                    here.push((i, e, a));
                    continue;
                }
                Ok(_) if milos.len() < INTERIORS => {
                    milos.push(e);
                    continue;
                }
                Ok(_) => "interiors placed past the first 1000",
                Err(why) => why,
            };
            *notes.out.entry(no).or_default() += 1;
        }
        for (what, n) in &m.other {
            *notes.out.entry(what).or_default() += n;
        }
        kept.extend(here.chunks(MOST).map(<[_]>::to_vec));
    }
    (kept, milos)
}

/// An interior that is described, for the places it stands.
struct Shape {
    name: String,
    /// the portals that lead outside
    exits: usize,
    bounds: Box3,
    /// which of the notes is its
    note: usize,
}

/// The file that places the interior `s` as `e` says, the `k`th of them, seen from `far`: its name, and the fields of
/// its one item and of the file itself. `area` is what the things outside have in that field.
/// `parent` is the map outside that the interior belongs to; without one the interior's own map is its own.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn milo(set_name: &str, parent: Option<&str>, k: usize, s: &Shape, e: &Entity, far: f32, area: Option<&str>, spot: &Spot) -> (String, Vec<(&'static str, String)>, [(&'static str, String); 7]) {
    // the names the game's own have: the area, the interior, and `_milo_`
    let first = if k == 0 { set_name.to_string() } else { format!("{set_name}_{}", k + 1) };
    let file = format!("{first}_interior_{}_milo_", s.name);
    let (p, q) = (spot.point(e.position), spot.stored(back(e.rotation)));
    let b = boxed(s.bounds, p, q);
    let mut item = vec![
        (ID, hex64(&file)),
        ("_0x77DD4010", list(&back(q))),
        ("_0xC8A7B90A", hex64(&s.name)),
        ("_0x01166164", list(&p)),
        ("_0xA023A02C", hex32(&s.name)),
        (FLAGS, "1572992".into()),
        ("_0x9CA32637", "1".into()),
        ("_0x10FB7C42", "1".into()),
        ("_0xD89231BD", "-1".into()),
        (LOD, "-1".into()),
        ("_0x6C8F1715", "5".into()),
        ("_0x84799847", "-1".into()),
        ("_0x951BDD14", "0".into()),
        ("_0x8264E631", "0".into()),
        ("_0x330689B3", hex64(&s.name)),
        ("_0x1F837FB7", s.exits.to_string()),
    ];
    item.extend(area.map(|a| (AREA, a.to_string())));
    let seen = join(b, (p.map(|v| v - far), p.map(|v| v + far)));
    let head = [
        (NAME, hex32(&file)),
        (NAME64, hex64(&file)),
        (PARENT, hex32(parent.unwrap_or(&file))),
        ("_0xDD22821F", four(seen.0)),
        ("_0xA22EA335", four(seen.1)),
        ("_0x1C75BCF1", four(b.0)),
        ("_0x6D074437", four(b.1)),
    ];
    (file, item, head)
}

/// A corner of a map's box, whose fourth number the game's files give the value of x.
fn four(v: [f32; 3]) -> String {
    list(&[v[0], v[1], v[2], v[0]])
}

/// A rotation the other way round: a map stores a model's turned back, and an interior's as it is.
fn back(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

/// Places what `maps` hold, whose kinds `types` describe, starting from the two files of the game (data and virtual
/// size); `inside` are the three for interiors, needed when there are any. `set_name` names the new files; `known` gives
/// the name of a 32-bit hash. Without `from`, the map's middle is the point that lands on `at`, at its lowest height.
#[allow(clippy::too_many_arguments)]
pub fn place(zmap: (&[u8], u64), ztyp: (&[u8], u64), inside: Option<&[(Vec<u8>, u64); 3]>, maps: &[Map], types: &[Types], known: &HashMap<u32, String>, set_name: &str, from: Option<[f32; 3]>, at: [f32; 3], turn: f32) -> Result<Placed> {
    ensure!(!set_name.is_empty() && set_name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'), "--name {set_name}: use a to z, 0 to 9 and _");
    ensure!(sane(from.iter().flatten().chain(&at).chain([&turn])), "the spot has a number that is not one, or one past {LARGEST}");
    let name = |h: u32| known.get(&h);
    let shown = |h: u32| name(h).cloned().unwrap_or_else(|| format!("0x{h:08X}"));
    let mut notes = Notes::default();
    let mut kinds: Kinds = BTreeMap::new();
    let mut so_far = [0; 2];
    for a in types.iter().flat_map(|t| &t.archetypes) {
        if kinds.contains_key(&a.name) {
            continue; // the first of a name counts, as in the game
        }
        let no = why_not(a, name(a.name), name(a.asset)).or_else(|| too_many(&mut so_far, a.interior.as_ref()?));
        if let Some(why) = no {
            notes.kinds_out.entry(why).or_default().push(shown(a.name));
        }
        kinds.insert(a.name, no.map_or(Ok(a), Err));
    }

    let start = Start::new(ztyp, ARCHETYPES).with_context(|| format!("{ZTYP} of the game"))?;
    let mut items = Vec::new();
    for a in kinds.values().flatten().filter(|a| a.interior.is_none()) {
        let (n, asset) = (&known[&a.name], &known[&a.asset]);
        if a.low == a.high {
            notes.no_box.push(n.clone());
        }
        if a.asset_kind == 3 {
            notes.shared.push(n.clone());
        }
        let textures = match name(a.textures) {
            Some(t) => t,
            None if a.textures == 0 => asset,
            None => {
                notes.textures.push(shown(a.textures));
                asset
            }
        };
        notes.extras += a.extensions;
        notes.flags[0] += usize::from(a.flags != 0);
        let id = format!("{set_name}/{n}");
        let lod = if a.lod > 0.0 { a.lod } else { SEEN };
        let mut i = start.item.clone();
        for (tag, v) in [
            (NAME64, hex64(n)),
            ("_0x3594390A", hex64(textures)),
            ("_0x99D56B7B", hex64(asset)),
            // seen, solid, and of the kind that needs no more than that
            ("_0xC067A638", "128".into()),
            (FLAGS, "128".into()),
            ("_0x07D164A8", "1".into()),
            (LOD, lod.to_string()),
            ("_0x6C1523E4", "0".into()),
            ("_0xD9EF8236", list(&a.low)),
            ("_0xE78AA618", list(&a.high)),
            ("_0xD61872FF", list(&a.centre)),
            ("_0x82E8C5DE", a.radius.to_string()),
            ("_0xAD5D5B4C", (lod * 0.15).round().max(1.0).to_string()),
            ("_0x66D9CB52", hex32(n)),
            (NAME, hex32(n)),
            ("_0xD3C717FC", hex32(asset)),
            ("_0x069004B2", "2".into()),
            ("_0x9A77C7C5", hex32(asset)),
            (ID, hex64(&id)),
        ] {
            set(&mut i, tag, &v)?;
        }
        if text(&i, GUID).is_some() {
            set(&mut i, GUID, &hash::name64(&id).to_string())?;
        }
        items.push(i);
    }
    notes.kinds = items.len();
    let mut files = Vec::new();
    let mut insides: BTreeMap<u32, Shape> = BTreeMap::new();
    let mut unnamed = 0;
    let donor = |i: usize| inside.map(|d| (&d[i].0[..], d[i].1)).context("the game's files for an interior are missing");
    for a in kinds.values().flatten() {
        let Some(i) = &a.interior else { continue };
        let n = name(a.name).cloned().unwrap_or_else(|| loop {
            unnamed += 1;
            let n = format!("{set_name}_interior_{unnamed}");
            if !kinds.contains_key(&hash::joaat(&n)) {
                break n;
            }
        });
        let mut fit = |e: &Entity| match kind_of(&kinds, e, true) {
            Ok(a) => {
                notes.extras += e.extensions;
                notes.flags[1] += usize::from(e.flags != 0);
                Some((known[&a.name].clone(), seen_from(e, a)))
            }
            Err(why) => {
                *notes.out.entry(why).or_default() += 1;
                None
            }
        };
        let made = interior::convert(&n, a, i, &|t| format!("{set_name}/{n}/{t}"), &mut fit);
        let [open, _, close] = root(donor(2)?).with_context(|| format!("{} of the game", INSIDE[2].1))?;
        files.push((format!("{n}.zmt"), whole(donor(2)?, &[open, made.volumes, close].concat()).with_context(|| format!("{n}.zmt"))?));
        items.push(made.definition);
        notes.extras += a.extensions;
        notes.flags[0] += usize::from(a.flags != 0 || i.flags != 0);
        insides.insert(a.name, Shape { name: n.clone(), exits: made.exits, bounds: made.bounds, note: notes.interiors.len() });
        notes.interiors.push(Room {
            name: n,
            known: name(a.name).is_some(),
            placed: 0,
            rooms: i.rooms.len() - 1,
            portals: i.portals.len(),
            sets: i.sets.len(),
            entities: made.entities,
            exits: made.exits,
            rooms_without_box: made.no_box,
            loose: made.loose,
            dropped: made.dropped,
        });
    }
    ensure!(!items.is_empty(), "nothing in the .ytyp files can be placed: {}", why(&notes.kinds_out.iter().map(|(k, v)| (*k, v.len())).collect()));
    notes.textures.sort();
    notes.textures.dedup();
    let types = if insides.is_empty() { start.finish(&[], &items) } else { refilled(donor(0)?, ARCHETYPES, &[], &items) };
    files.insert(0, (format!("{set_name}.ztyp"), types.with_context(|| format!("{set_name}.ztyp"))?));

    let (kept, milos) = sorted(maps, &kinds, &mut notes);
    let all = kept.iter().flatten().fold(NOTHING, |b, (_, e, a)| join(b, around(a, e.scale, e.position, e.rotation)));
    let all = milos.iter().fold(all, |b, e| join(b, boxed(insides[&e.archetype].bounds, e.position, back(unit(e.rotation.map(f64::from))))));
    notes.placed = kept.iter().map(Vec::len).sum();
    notes.instances = milos.len();
    let none = || format!("nothing in the .ymap files can be placed: {}", why(&notes.out));
    let some = notes.placed + notes.instances > 0;
    ensure!(maps.is_empty() || some, none());
    let middle = if some { [(all.0[0] + all.1[0]) / 2.0, (all.0[1] + all.1[1]) / 2.0, all.0[2]] } else { [0.0; 3] };
    let spot = Spot { from: from.unwrap_or(middle), at, turn };

    let outside: Vec<String> = (0..kept.len()).map(|k| if kept.len() == 1 { set_name.to_string() } else { format!("{set_name}_{}", k + 1) }).collect();
    for (here, file) in kept.iter().zip(&outside) {
        let start = Start::new(zmap, ENTITIES).with_context(|| format!("{ZMAP} of the game"))?;
        let (mut things, mut seen, mut items) = (NOTHING, NOTHING, Vec::new());
        for (i, e, a) in here {
            let (p, q) = (spot.point(e.position), spot.stored(e.rotation));
            let b = around(a, e.scale, p, q);
            let far = reach(e, a);
            things = join(things, b);
            seen = join(join(seen, b), (p.map(|v| v - far), p.map(|v| v + far)));
            notes.extras += e.extensions;
            notes.flags[1] += usize::from(e.flags != 0);
            let n = &known[&a.name];
            let mut item = start.item.clone();
            for (tag, v) in [
                (ID, hex64(&format!("{file}/{i}"))),
                ("_0x77DD4010", list(&q)),
                ("_0xC8A7B90A", hex64(n)),
                ("_0x01166164", list(&p)),
                ("_0xA023A02C", hex32(n)),
                // the usual flags of a thing without a parent; 0x4 would take its collision away
                (FLAGS, "1573008".into()),
                ("_0x9CA32637", e.scale[0].to_string()),
                ("_0x10FB7C42", e.scale[1].to_string()),
                ("_0xD89231BD", "-1".into()),
                (LOD, seen_from(e, a).to_string()),
                ("_0xCA974BCD", "0".into()),
                ("_0xA687AC89", "0".into()),
                ("_0x3C852527", "0".into()),
                ("_0x2691F019", "0".into()),
                ("_0x78BDB785", "0".into()),
                ("_0x6C8F1715", "5".into()),
                ("_0x0DC5F270", "255".into()),
                ("_0x540CA436", "255".into()),
            ] {
                set(&mut item, tag, &v)?;
            }
            items.push(item);
        }
        let head = [
            (NAME, hex32(file)),
            (NAME64, hex64(file)),
            (PARENT, hex32(file)),
            ("_0xDD22821F", four(seen.0)),
            ("_0xA22EA335", four(seen.1)),
            ("_0x1C75BCF1", four(things.0)),
            ("_0x6D074437", four(things.1)),
        ];
        files.push((format!("{file}.zmap"), start.finish(&head, &items).with_context(|| format!("{file}.zmap"))?));
    }
    let area = if milos.is_empty() { None } else {
        let item = Start::new(zmap, ENTITIES).with_context(|| format!("{ZMAP} of the game"))?.item;
        text(&item, AREA).map(|r| item[r].to_string())
    };
    for (k, e) in milos.iter().enumerate() {
        let shape = &insides[&e.archetype];
        let kind = kinds[&e.archetype].ok();
        let sets: HashSet<u32> = kind.and_then(|a| a.interior.as_ref()).iter().flat_map(|i| &i.sets).map(|s| s.0).collect();
        // a set that is named twice is on once
        let mut seen = HashSet::new();
        let (on, not): (Vec<u32>, Vec<u32>) = e.interior.iter().flatten().copied().filter(|s| seen.insert(*s)).partition(|s| sets.contains(s));
        if !not.is_empty() {
            *notes.out.entry("sets that are on from the start but not in the interior").or_default() += not.len();
        }
        let far = kind.map_or(SEEN, |a| reach(e, a)).max(NEAREST);
        let (file, fields, head) = milo(set_name, outside.first().map(|s| s.as_str()), k, shape, e, far, area.as_deref(), &spot);
        let mut item = Start::new(donor(1)?, ENTITIES).with_context(|| format!("{} of the game", INSIDE[1].1))?.item;
        let none = "<_0x53DF8649 n=\"0\" />\n";
        ensure!(item.matches(none).count() == 1, "{} of the game has sets of its own", INSIDE[1].1);
        let on: Vec<String> = on.iter().map(|s| format!("<Item>0x{s:08X}</Item>\n")).collect();
        item = item.replace(none, &interior::array("_0x53DF8649", &on));
        for (tag, v) in &fields {
            set(&mut item, tag, v)?;
        }
        files.push((format!("{file}.zmap"), refilled(donor(1)?, ENTITIES, &head, &[item]).with_context(|| format!("{file}.zmap"))?));
        notes.extras += e.extensions;
        notes.flags[1] += usize::from(e.flags != 0);
        notes.scaled += usize::from(e.scale != [1.0; 2]);
        notes.interiors[shape.note].placed += 1;
    }
    Ok(Placed { files, spot, notes })
}

/// The reasons and how many each, in one line.
fn why(out: &BTreeMap<&'static str, usize>) -> String {
    if out.is_empty() {
        return "they are empty".into();
    }
    out.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", ")
}

/// `1 room`, `2 rooms`, `2 entities`.
fn many(n: usize, what: &str) -> String {
    match what.strip_suffix('y') {
        _ if n == 1 => format!("1 {what}"),
        Some(w) => format!("{n} {w}ies"),
        None => format!("{n} {what}s"),
    }
}

fn number(s: &str) -> Option<f32> {
    s.trim().parse().ok().filter(|v| sane([v]))
}

/// `x,y,z` from the command line.
pub fn spot(s: &str) -> std::result::Result<[f32; 3], String> {
    let v = s.split(',').map(number).collect::<Option<Vec<_>>>();
    v.and_then(|v| v.try_into().ok()).ok_or_else(|| format!("give three numbers with commas, none past {LARGEST}: 1013.2,147.5,0.8"))
}

/// A turn from the command line.
pub fn degrees(s: &str) -> std::result::Result<f32, String> {
    number(s).ok_or_else(|| format!("give the degrees as one number, not past {LARGEST}: 90"))
}

/// What `vicerpf gta5 place` was given.
pub struct Ask<'a> {
    pub files: &'a [PathBuf],
    pub game: &'a Path,
    pub name: &'a str,
    pub from: Option<[f32; 3]>,
    pub at: [f32; 3],
    pub turn: f32,
    pub out: &'a Path,
}

/// The entry shown as `name`: an archive keeps the hash of the name without its extension, and the type beside it.
pub(crate) fn entry<'a>(exe: &Exe, all: &'a [Entry], name: &str) -> Option<&'a Entry> {
    let (n, ty, _) = write::naming(exe, name);
    all.iter().find(|e| e.name == n && e.ty == ty)
}

/// The files of `game` to start from, each its archive and its name: their data and virtual size.
pub(crate) fn starts<const N: usize>(ctx: &Ctx, game: &Path, files: [(&str, &str); N]) -> Result<[(Vec<u8>, u64); N]> {
    let stock = |(archive, n): (&str, &str)| -> Result<(Vec<u8>, u64)> {
        let (a, _) = ctx.open(&game.join(archive).to_string_lossy().replace('\\', "/"))?;
        let e = entry(&ctx.exe, &a.entries, n).with_context(|| format!("this game has no {n} in {archive}"))?;
        let d = a.read(&ctx.exe, e).with_context(|| n.to_string())?;
        let virt = crate::modpack::virt_of(e, d.len())?;
        Ok((d, virt))
    };
    let l = files.into_iter().map(stock).collect::<Result<Vec<_>>>()?;
    l.try_into().map_err(|_| anyhow::anyhow!("a file is missing"))
}

/// `vicerpf gta5 place`: writes the `.ztyp` and the `.zmap` files to a folder, and says what was left out.
pub fn print(ctx: &Ctx, ask: &Ask) -> Result<()> {
    crate::mcp::out_allowed(ask.game, ask.out)?;
    let known = ymap::names(ask.files);
    let (mut maps, mut types) = (Vec::new(), Vec::new());
    for f in ask.files {
        let at = || f.display().to_string();
        match ymap::read(&std::fs::read(f).with_context(at)?).with_context(at)? {
            ymap::File::Map(m) => maps.push(m),
            ymap::File::Types(t) => types.push(t),
        }
    }
    if types.is_empty() {
        bail!("give the map's .ytyp too: it says which models the .ymap places");
    }
    let [m, t] = starts(ctx, ask.game, [(METADATA, ZMAP), (METADATA, ZTYP)])?;
    let inside = types.iter().flat_map(|t| &t.archetypes).any(|a| a.interior.is_some()).then(|| starts(ctx, ask.game, INSIDE)).transpose()?;
    let p = place((&m.0, m.1), (&t.0, t.1), inside.as_ref(), &maps, &types, &known, ask.name, ask.from, ask.at, ask.turn)?;
    let paths: Vec<PathBuf> = p.files.iter().map(|(n, _)| ask.out.join(n)).collect();
    let sizes: Vec<usize> = p.files.iter().map(|f| f.1.len()).collect();
    ydr::write_new(&paths.iter().map(PathBuf::as_path).zip(p.files.into_iter().map(|f| f.1)).collect::<Vec<_>>())?;
    let n = &p.notes;
    // with nothing placed there is no middle to go by
    let rooms: Vec<_> = n.interiors.iter().map(|i| serde_json::json!({ "name": i.name, "name_known": i.known, "placed": i.placed, "rooms": i.rooms, "portals": i.portals, "exits": i.exits, "entity_sets": i.sets, "entities": i.entities, "rooms_without_box": i.rooms_without_box, "in_no_room": i.loose, "dropped": i.dropped.iter().copied().collect::<BTreeMap<_, _>>() })).collect();
    let from = (n.placed + n.instances > 0).then_some(p.spot.from).or(ask.from);
    if ctx.json {
        println!("{}", serde_json::json!({ "files": paths.iter().zip(&sizes).map(|(p, n)| serde_json::json!({ "file": crate::shown(p), "bytes": n })).collect::<Vec<_>>(),
            "from": from, "at": p.spot.at, "turn": p.spot.turn, "archetypes": n.kinds, "entities": n.placed, "interiors": rooms, "interiors_placed": n.instances,
            "left_out": { "archetypes": n.kinds_out, "entities": n.out, "extensions": n.extras, "flags": { "archetypes": n.flags[0], "entities": n.flags[1] }, "interior_scales": n.scaled }, "no_box": n.no_box, "from_ydd": n.shared, "textures_not_known": n.textures }));
        return Ok(());
    }
    for (p, n) in paths.iter().zip(&sizes) {
        println!("{}: {n} bytes", p.display());
    }
    println!("  {} archetypes, {} entities", n.kinds, n.placed);
    for i in &n.interiors {
        println!("  interior {}: {}, {} ({} to the outside), {}, {}", i.name, many(i.rooms, "room"), many(i.portals, "portal"), i.exits, many(i.sets, "entity set"), many(i.entities, "entity"));
        if !i.known {
            println!("    its own name is not known, so it got this one");
        }
        if i.placed == 0 {
            println!("    none of the .ymap files places it");
        }
        println!("    its collision has to be {}.zbn: gta5 collision, without a spot. Add it to the same archive as {}.zmt, and vicerpf writes the list the game finds it by", i.name, i.name);
        if i.rooms_without_box > 0 {
            println!("    {} had no box and got the whole interior's", many(i.rooms_without_box, "room"));
        }
        if i.loose > 0 {
            println!("    {} in no room and no portal went with the outside", many(i.loose, "entity"));
        }
        for (what, n) in &i.dropped {
            println!("    not carried over: {what} ({n})");
        }
        if i.exits == 0 {
            println!("    no portal leads outside, so it is not seen from there");
        }
    }
    if n.instances > 0 {
        println!("  interiors placed: {}", n.instances);
    }
    if n.scaled > 0 {
        println!("  not carried over: the scale of {}, each stands at its usual size", many(n.scaled, "placed interior"));
    }
    if let Some(from) = from {
        println!("  the map's .ybn files go with it when they get the same spot: --from={} --at={} --turn={}", list(&from).replace(' ', ""), list(&p.spot.at).replace(' ', ""), p.spot.turn);
        println!("  collision inside a .ydr goes in the model's .zdr instead, without a spot: gta5 collision --into");
    }
    for (why, l) in &n.kinds_out {
        println!("  not in the .ztyp: {} {why} ({})", l.len(), l.join(", "));
    }
    for (why, c) in &n.out {
        println!("  not placed: {c} {why}");
    }
    if n.extras > 0 {
        println!("  not carried over: {} extras on models (lights, ladders, effects)", n.extras);
    }
    if n.flags != [0; 2] {
        println!("  not carried over: GTA V's flags on {} archetypes and {} entities", n.flags[0], n.flags[1]);
    }
    for (l, what) in [(&n.no_box, "have no box in the .ytyp, so the game may not draw them"), (&n.shared, "came from a .ydd: each needs a .zdr of its own"), (&n.textures, "are texture dictionaries without a file here: the models look for their textures under their own names")] {
        if !l.is_empty() {
            println!("  {} {what}: {}", l.len(), l.join(", "));
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::f32::consts::FRAC_1_SQRT_2;
    use crate::modpack::sized;
    use crate::pso::resource::tests::resource;

    /// Fields one after another as `resource` takes them: the name and the type. 82 is an array of `of`, whose
    /// description comes last. Type 79 is a 64-bit hash, 8 bytes that the XML shows as hex.
    fn fields(l: &[(&str, u8)], of: u32) -> (Vec<(u32, u32, u8, u16, u32)>, u32) {
        let (mut at, mut out) = (0u32, Vec::new());
        for &(n, ty) in l {
            let (size, step) = match ty { 49 | 51 | 52 | 82 => (16, 16), 22 | 23 | 79 => (8, 8), _ => (4, 4) };
            at = at.next_multiple_of(step);
            let n = u32::from_str_radix(&n[3..], 16).unwrap();
            out.push((n, at, ty, if ty == 82 { l.len() as u16 } else { 0 }, 0));
            at += size;
        }
        out.push((0x100, 0, 5, 0, of));
        (out, at.next_multiple_of(16))
    }

    /// A file with one item of nothing but zeros in its array, made here: the game's own are not in this repo.
    fn stock(item: &[(&str, u8)], top: &[(&str, u8)]) -> (Vec<u8>, u64) {
        let (i, isize) = fields(item, 0xC1);
        let (t, tsize) = fields(top, 0xB1);
        let mut root = vec![0; tsize as usize];
        let array = t.iter().find(|m| m.2 == 82).unwrap().1 as usize;
        root[array] = 1;
        root[array + 8] = 1;
        root[array + 10] = 1;
        resource(&[(0xA1, tsize, &t), (0xB1, isize, &i), (0xC1, 4, &[(0xC2, 0, 21, 0, 0)])], (0xE1, &[]), &[(0xB1, vec![0; isize as usize]), (0xA1, root)], 2)
    }

    pub(crate) fn zmap() -> (Vec<u8>, u64) {
        stock(
            &[(ID, 79), ("_0xC8A7B90A", 79), ("_0x77DD4010", 52), (EXTENSIONS, 82), ("_0x01166164", 49), ("_0xA023A02C", 74), (FLAGS, 21), ("_0x9CA32637", 33), ("_0x10FB7C42", 33),
                ("_0xD89231BD", 20), (LOD, 33), ("_0xCA974BCD", 33), ("_0xA687AC89", 21), ("_0x3C852527", 21), ("_0x2691F019", 21), ("_0x78BDB785", 21), ("_0x6C8F1715", 21), ("_0x0DC5F270", 21), ("_0x540CA436", 21), (AREA, 21)],
            &[(NAME, 74), (PARENT, 74), (NAME64, 79), ("_0xDD22821F", 51), ("_0xA22EA335", 51), ("_0x1C75BCF1", 51), ("_0x6D074437", 51), (ENTITIES, 82)],
        )
    }

    pub(crate) fn ztyp() -> (Vec<u8>, u64) {
        stock(
            &[(NAME64, 79), ("_0x3594390A", 79), ("_0x99D56B7B", 79), (ID, 79), ("_0xD9EF8236", 49), ("_0xE78AA618", 49), ("_0xD61872FF", 49), (EXTENSIONS, 82), (GUID, 23), ("_0xC067A638", 21), (FLAGS, 21),
                ("_0x07D164A8", 21), (LOD, 33), ("_0x6C1523E4", 21), ("_0x82E8C5DE", 33), ("_0xAD5D5B4C", 33), ("_0x66D9CB52", 74), (NAME, 74), ("_0xD3C717FC", 74), ("_0x069004B2", 21), ("_0x9A77C7C5", 74)],
            &[(ARCHETYPES, 82), (NAME, 74)],
        )
    }

    fn kind(name: &str) -> Archetype {
        let n = hash::joaat(name);
        Archetype { name: n, asset: n, asset_kind: 2, textures: 0, drawables: 0, physics: 0, clips: 0, low: [-1.0, -2.0, 0.0], high: [3.0, 2.0, 5.0], centre: [1.0, 0.0, 2.5], radius: 4.0, lod: 150.0, flags: 0, hours: None, extensions: 0, interior: None }
    }

    fn thing(name: &str, position: [f32; 3], rotation: [f32; 4]) -> Entity {
        Entity { archetype: hash::joaat(name), position, rotation, scale: [1.0, 1.0], flags: 0, parent: None, lod: 80.0, child_lod: 0.0, level: 5, children: 0, extensions: 0, interior: None }
    }

    fn known(l: &[&str]) -> HashMap<u32, String> {
        l.iter().map(|n| (hash::joaat(n), n.to_string())).collect()
    }

    fn run(entities: Vec<Entity>, archetypes: Vec<Archetype>, from: Option<[f32; 3]>, at: [f32; 3], turn: f32) -> Result<Placed> {
        let (m, t) = (zmap(), ztyp());
        let map = Map { entities, ..Map::default() };
        place((&m.0, m.1), (&t.0, t.1), None, &[map], &[Types { name: 0, archetypes }], &known(&["shed", "Fence", "shed_txd"]), "spot", from, at, turn)
    }

    /// A made file's fields before its items, and its items.
    pub(crate) fn back(f: &[u8], tag: &str) -> (String, Vec<String>) {
        let (virt, d) = sized(f).unwrap();
        let x = shown(d, virt).unwrap();
        let a = x.find(&format!("<{tag} n=")).unwrap();
        let b = x.find(&format!("</{tag}>")).unwrap();
        (format!("{}{}", &x[..a], &x[b..]), x[a..b].split("<Item").skip(1).map(str::to_string).collect())
    }

    pub(crate) fn numbers<const N: usize>(x: &str, tag: &str) -> [f32; N] {
        x[text(x, tag).unwrap()].split(',').map(|v| v.trim().parse().unwrap()).collect::<Vec<_>>().try_into().unwrap()
    }

    fn close(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.001)
    }

    #[test]
    fn a_kind_of_the_game_gets_a_second_name() {
        let p = run(vec![thing("shed", [0.0; 3], [0.0, 0.0, 0.0, 1.0])], vec![kind("shed"), kind("fence")], None, [0.0; 3], 0.0).unwrap();
        let (virt, d) = sized(&p.files[0].1).unwrap();
        let (_, old) = back(&p.files[0].1, ARCHETYPES);
        let old = old.iter().find(|i| i[text(i, NAME64).unwrap()] == hex64("Fence")).unwrap();
        let made = renamed((d, virt), "Fence", "spot_fence").unwrap();
        let (_, items) = back(&made, ARCHETYPES);
        assert_eq!(items.len(), 1);
        let of = |i: &str, t: &str| i[text(i, t).unwrap()].to_string();
        assert_eq!([NAME64, "_0x66D9CB52", NAME].map(|t| of(&items[0], t)), [hex64("spot_fence"), hex32("spot_fence"), hex32("spot_fence")]);
        assert_ne!(of(&items[0], ID), of(old, ID));
        assert_ne!(of(&items[0], GUID), of(old, GUID));
        // the model and everything else is that of the old one
        assert_eq!(of(&items[0], "_0x99D56B7B"), hex64("Fence"));
        let mut same = items[0].clone();
        for t in [NAME64, "_0x66D9CB52", NAME, ID, GUID] {
            set(&mut same, t, &of(old, t)).unwrap();
        }
        let lines = |s: &str| s.lines().map(|l| l.trim().to_string()).collect::<Vec<_>>();
        assert_eq!(lines(&same), lines(old));
        assert!(format!("{:#}", renamed((d, virt), "tree", "spot_tree").unwrap_err()).contains("has no tree"));
    }

    #[test]
    fn a_new_name_leaves_what_is_inside_alone() {
        let item = |[id64, a, b, id, guid]: [&str; 5]| {
            let inside = format!("        <Item type=\"_0x000000C1\">\n          <{NAME}>0x00000001</{NAME}>\n          <{ID} hex=\"1\">0000000000000002</{ID}>\n          <{GUID}>3</{GUID}>\n        </Item>\n");
            format!("    <Item type=\"_0x000000C0\">\n      <{EXTENSIONS} n=\"1\">\n{inside}      </{EXTENSIONS}>\n      <{NAME64} hex=\"1\">{id64}</{NAME64}>\n      <_0x66D9CB52>{a}</_0x66D9CB52>\n      <{NAME}>{b}</{NAME}>\n      <{ID} hex=\"1\">{id}</{ID}>\n      <{GUID}>{guid}</{GUID}>\n    </Item>\n")
        };
        let mut made = item(["0000000000000004", "0x00000005", "0x00000006", "0000000000000007", "8"]);
        call(&mut made, "spot_lamp").unwrap();
        let (long, short, id) = (hex64("spot_lamp"), hex32("spot_lamp"), "spot_lamp/type");
        assert_eq!(made, item([&long, &short, &short, &hex64(id), &hash::name64(id).to_string()]));
    }

    /// A thing that leans: its rotation as a file stores it.
    const LEANS: [f32; 4] = [0.18257418, 0.36514837, 0.5477226, 0.73029673];

    #[test]
    fn every_corner_lands_where_the_spot_puts_it() {
        let spot = Spot { from: [100.0, 200.0, 30.0], at: [-1000.0, 50.0, 2.0], turn: 35.0 };
        let p = run(vec![thing("shed", [110.0, 195.0, 31.0], LEANS), thing("fence", [90.0, 205.0, 30.0], [0.0, 0.0, 0.0, 1.0])], vec![kind("shed"), kind("fence")], Some(spot.from), spot.at, spot.turn).unwrap();
        assert_eq!((p.files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), p.spot, p.notes.kinds, p.notes.placed), (vec!["spot.ztyp", "spot.zmap"], spot, 2, 2));
        let (_, items) = back(&p.files[1].1, ENTITIES);
        for (item, old) in items.iter().zip([([110.0, 195.0, 31.0], LEANS), ([90.0, 205.0, 30.0], [0.0, 0.0, 0.0, 1.0])]) {
            let (at, q) = (numbers::<3>(item, "_0x01166164"), numbers::<4>(item, "_0x77DD4010"));
            for c in [[0.0; 3], [3.0, 0.0, 0.0], [0.0, 2.0, 0.0], [-1.0, -2.0, 5.0]] {
                let world = |p: [f32; 3], q| { let v = turned(q, c); std::array::from_fn(|i| p[i] + v[i]) };
                let (now, want): ([f32; 3], _) = (world(at, q), spot.point(world(old.0, old.1)));
                assert!(close(&now, &want), "{now:?}, not {want:?}");
            }
        }
        // the same as what collision goes through
        let c = crate::bound::place(&spot.matrix(), [110.0, 195.0, 31.0]);
        assert!(close(&c, &numbers::<3>(&items[0], "_0x01166164")), "{c:?}");
    }

    #[test]
    fn a_turn_is_anticlockwise_and_a_stored_rotation_the_other_way_round() {
        let spot = Spot { from: [0.0; 3], at: [0.0; 3], turn: 90.0 };
        assert!(close(&spot.point([1.0, 0.0, 0.0]), &[0.0, 1.0, 0.0]));
        assert!(close(&spot.stored([0.0, 0.0, 0.0, 1.0]), &[0.0, 0.0, -0.70710677, 0.70710677]));
        assert!(close(&Spot { turn: 0.0, ..spot }.stored(LEANS), &LEANS));
        assert_eq!(spot.stored([0.0; 4]), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn names_boxes_and_distances_are_written() {
        let mut shed = kind("shed");
        shed.textures = hash::joaat("shed_txd");
        let mut far = thing("shed", [0.0; 3], [0.0, 0.0, 0.0, 1.0]);
        far.lod = -1.0;
        let p = run(vec![thing("shed", [10.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]), far], vec![shed], Some([0.0; 3]), [500.0, 0.0, 0.0], 0.0).unwrap();
        let bytes = |n: &str| hash::name64(n).to_le_bytes().map(|b| format!("{b:02x}")).concat();
        let get = |x: &str, tag: &str| x[text(x, tag).unwrap()].to_string();
        let (types, a) = back(&p.files[0].1, ARCHETYPES);
        assert_eq!((a.len(), get(&types, NAME)), (1, "0x00000000".to_string()));
        assert_eq!([NAME64, "_0x3594390A", "_0x99D56B7B"].map(|t| get(&a[0], t)), [bytes("shed"), bytes("shed_txd"), bytes("shed")]);
        assert_eq!([NAME, "_0xD3C717FC", "_0x9A77C7C5"].map(|t| get(&a[0], t)), [(); 3].map(|_| hex32("shed")));
        assert_eq!((get(&a[0], GUID), get(&a[0], ID)), (hash::name64("spot/shed").to_string(), bytes("spot/shed")));
        assert_eq!((numbers::<3>(&a[0], "_0xD9EF8236"), numbers::<3>(&a[0], "_0xE78AA618"), numbers::<1>(&a[0], LOD)), ([-1.0, -2.0, 0.0], [3.0, 2.0, 5.0], [150.0]));

        let (map, e) = back(&p.files[1].1, ENTITIES);
        assert_eq!((get(&map, NAME), get(&map, NAME64)), (hex32("spot"), bytes("spot")));
        assert_eq!((get(&e[0], "_0xC8A7B90A"), get(&e[0], "_0xA023A02C")), (bytes("shed"), hex32("shed")));
        assert_ne!(get(&e[0], ID), get(&e[1], ID));
        // its own distance, and the archetype's
        assert_eq!((get(&e[0], LOD), get(&e[1], LOD)), ("80".to_string(), "-1".to_string()));
        assert_eq!((numbers::<4>(&map, "_0x1C75BCF1"), numbers::<4>(&map, "_0x6D074437")), ([499.0, -2.0, 0.0, 499.0], [513.0, 2.0, 5.0, 513.0]));
        assert_eq!((numbers::<4>(&map, "_0xDD22821F"), numbers::<4>(&map, "_0xA22EA335")), ([350.0, -150.0, -150.0, 350.0], [650.0, 150.0, 150.0, 650.0]));
    }

    #[test]
    fn without_a_point_the_middle_lands_on_the_spot() {
        let flat = [0.0, 0.0, 0.0, 1.0];
        let p = run(vec![thing("shed", [10.0, 0.0, 7.0], flat), thing("shed", [20.0, 10.0, 9.0], flat)], vec![kind("shed")], None, [1.0, 2.0, 3.0], 180.0).unwrap();
        // from 9 to 23, from -2 to 12, from 7 up
        assert_eq!(p.spot.from, [16.0, 5.0, 7.0]);
        let (_, e) = back(&p.files[1].1, ENTITIES);
        assert!(close(&numbers::<3>(&e[0], "_0x01166164"), &[7.0, 7.0, 3.0]));
    }

    #[test]
    fn what_is_left_out_is_counted_by_its_reason() {
        let flat = [0.0, 0.0, 0.0, 1.0];
        let with = |f: &dyn Fn(&mut Archetype), n: &str| { let mut a = kind(n); f(&mut a); a };
        let kinds = vec![kind("shed"), with(&|a| a.asset_kind = 1, "door"), with(&|a| a.asset_kind = 4, "house"), with(&|a| a.hours = Some(1), "Fence"), kind("nobody_knows"), with(&|a| a.lod = 1.0, "shed")];
        let mut far = thing("shed", [0.0; 3], flat);
        far.level = 2;
        let mut room = thing("house", [0.0; 3], flat);
        room.interior = Some(vec![]);
        let all = vec![thing("shed", [0.0; 3], flat), far, room, thing("door", [0.0; 3], flat), thing("fence", [0.0; 3], flat), thing("nobody_knows", [0.0; 3], flat), thing("v_stock", [0.0; 3], flat), thing("shed", [f32::NAN; 3], flat)];
        let n = run(all, kinds, None, [0.0; 3], 0.0).unwrap().notes;
        assert_eq!((n.kinds, n.placed, n.out.values().sum::<usize>(), n.out.len()), (1, 1, 7, 7), "{n:?}");
        assert_eq!(n.kinds_out.values().map(Vec::len).collect::<Vec<_>>(), [1; 4]);
        assert!(n.kinds_out.values().flatten().any(|s| *s == format!("0x{:08X}", hash::joaat("nobody_knows"))), "{n:?}");
    }

    #[test]
    fn a_large_map_is_split() {
        let l = (0..MOST + 1).map(|i| thing("shed", [i as f32, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0])).collect();
        let p = run(l, vec![kind("shed")], Some([0.0; 3]), [0.0; 3], 0.0).unwrap();
        assert_eq!(p.files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["spot.ztyp", "spot_1.zmap", "spot_2.zmap"]);
        assert_eq!([1, 2].map(|i| back(&p.files[i].1, ENTITIES).1.len()), [MOST, 1]);
    }

    #[test]
    fn what_cannot_be_placed_says_why() {
        let why = |r: Result<Placed>| format!("{:#}", r.err().expect("it was placed"));
        let flat = [0.0, 0.0, 0.0, 1.0];
        assert_eq!(why(run(vec![], vec![kind("nobody_knows")], None, [0.0; 3], 0.0)), "nothing in the .ytyp files can be placed: 1 models whose name is not known: put their .ydr beside the .ytyp");
        assert!(why(run(vec![thing("v_stock", [0.0; 3], flat)], vec![kind("shed")], None, [0.0; 3], 0.0)).starts_with("nothing in the .ymap files can be placed: 1 things the .ytyp files do not describe"));
        assert!(why(run(vec![], vec![kind("shed")], None, [f32::INFINITY, 0.0, 0.0], 0.0)).contains("not one"));
        let (m, t) = (zmap(), ztyp());
        let types = [Types { name: 0, archetypes: vec![kind("shed")] }];
        for name in ["", "My Map", "../x"] {
            assert!(why(place((&m.0, m.1), (&t.0, t.1), None, &[], &types, &known(&["shed"]), name, None, [0.0; 3], 0.0)).contains("use a to z"));
        }
        // a file of the game with other things in it than this one was written for
        assert!(why(place((&m.0, m.1), (&m.0, m.1), None, &[], &types, &known(&["shed"]), "spot", None, [0.0; 3], 0.0)).contains("does not have one item"));
    }

    #[test]
    fn an_entry_is_found_by_its_name_and_type() {
        let one = |name: &str, ty| Entry { name: hash::name64(name), hash32: None, ty: Some(ty), offset: 0, stored: 0, size: 0, cipher: None, chunks: vec![], chunk_fmt: 0, digest: None, virt: 0 };
        let (exe, all) = (Exe::with_exts(&["rpf", "ztyp", "zmap"]), [one("other", 2), one("spot", 1), one("spot", 2)]);
        for (name, at) in [("spot.zmap", Some(2)), ("spot.ztyp", Some(1)), ("other.ztyp", None), ("nowhere.zmap", None)] {
            assert_eq!(entry(&exe, &all, name).map(|e| all.iter().position(|x| std::ptr::eq(x, e)).unwrap()), at, "{name}");
        }
    }

    /// A map from the two files of a real game (VICERPF_GAME_DIR): they have every field that is written here.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn the_games_own_files_can_be_started_from() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let [m, t] = starts(&ctx, &dir, [(METADATA, ZMAP), (METADATA, ZTYP)]).unwrap();
        let map = Map { entities: vec![thing("shed", [1.0, 2.0, 3.0], [0.0, 0.0, 0.6, 0.8]), thing("Fence", [4.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0])], ..Map::default() };
        let types = [Types { name: 0, archetypes: vec![kind("shed"), kind("Fence")] }];
        let p = place((&m.0, m.1), (&t.0, t.1), None, &[map], &types, &known(&["shed", "Fence"]), "spot", Some([1.0, 2.0, 3.0]), [100.0, 200.0, 10.0], 0.0).unwrap();
        let (_, kinds) = back(&p.files[0].1, ARCHETYPES);
        let (_, things) = back(&p.files[1].1, ENTITIES);
        assert_eq!((kinds.len(), things.len()), (2, 2));
        assert_eq!(numbers::<3>(&things[1], "_0x01166164"), [103.0, 200.0, 10.0]);
        assert!(text(&kinds[0], ID).is_some() && text(&things[0], ID).is_some());

        // and an interior: beside a model, placed twice, with a thing in it and a set
        let inside = starts(&ctx, &dir, INSIDE).unwrap();
        let turned_right = [0.0, 0.0, -FRAC_1_SQRT_2, FRAC_1_SQRT_2];
        let mut milo = thing("flat", [1.0, 2.0, 3.0], turned_right);
        milo.interior = Some(vec![0x1234]);
        let again = Entity { interior: Some(vec![]), position: [50.0, 2.0, 3.0], rotation: [0.0, 0.0, 0.0, 1.0], ..thing("flat", [0.0; 3], [0.0; 4]) };
        let map = Map { entities: vec![thing("shed", [1.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0]), milo, again], ..Map::default() };
        let types = [Types { name: 0, archetypes: vec![kind("shed"), Archetype { asset_kind: 4, interior: Some(crate::interior::tests::flat()), ..kind("flat") }] }];
        let p = place((&m.0, m.1), (&t.0, t.1), Some(&inside), &[map], &types, &known(&["shed", "flat"]), "spot", Some([1.0, 2.0, 3.0]), [100.0, 200.0, 10.0], 0.0).unwrap();
        if let Some(out) = std::env::var_os("VICERPF_KEEP") {
            for (n, d) in &p.files {
                std::fs::write(Path::new(&out).join(n), d).unwrap();
                let (virt, d) = sized(d).unwrap();
                std::fs::write(Path::new(&out).join(format!("{n}.xml")), shown(d, virt).unwrap()).unwrap();
            }
        }
        assert_eq!(p.files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["spot.ztyp", "flat.zmt", "spot.zmap", "spot_interior_flat_milo_.zmap", "spot_2_interior_flat_milo_.zmap"]);
        assert_eq!((p.notes.kinds, p.notes.placed, p.notes.instances, p.notes.interiors[0].exits), (1, 1, 2, 1));
        let get = |x: &str, tag: &str| x[text(x, tag).unwrap()].to_string();
        let (head, one) = back(&p.files[3].1, ENTITIES);
        assert_eq!((get(&head, NAME), get(&head, PARENT)), (hex32("spot_interior_flat_milo_"), hex32("spot")));
        assert_eq!((numbers::<3>(&one[0], "_0x01166164"), get(&one.concat(), "_0x1F837FB7")), ([100.0, 200.0, 10.0], "1".to_string()));
        // stored as GTA V stores an interior's: what was +x now faces -y, so its box, -1 to 3 and -2 to 2, is so
        assert!(close(&numbers::<4>(&one[0], "_0x77DD4010"), &turned_right));
        assert!(close(&numbers::<3>(&format!("<a>{}</a>", get(&head, "_0x1C75BCF1").rsplit_once(',').unwrap().0), "a"), &[98.0, 197.0, 10.0]));
        assert!(one.iter().skip(1).any(|s| s.contains("0x00001234")), "{one:?}");
        let (_, two) = back(&p.files[4].1, ENTITIES);
        assert_eq!((two.len(), numbers::<3>(&two[0], "_0x01166164")), (1, [149.0, 200.0, 10.0]));
    }

    #[test]
    fn a_placed_interior_turns_with_the_map() {
        let spot = Spot { from: [100.0, 200.0, 30.0], at: [-1000.0, 50.0, 2.0], turn: 35.0 };
        let shape = Shape { name: "flat".into(), exits: 3, bounds: ([-1.0, -2.0, 0.0], [3.0, 2.0, 5.0]), note: 0 };
        // an interior's rotation is stored as it is, so the other way round from a model's
        let e = thing("flat", [110.0, 195.0, 31.0], super::back(LEANS));
        let (file, item, head) = milo("spot", Some("spot"), 0, &shape, &e, 150.0, Some("77"), &spot);
        let get = |l: &[(&str, String)], tag: &str| l.iter().find(|f| f.0 == tag).unwrap().1.clone();
        let v = |l: &[(&str, String)], tag: &str| get(l, tag).split(", ").map(|v| v.parse().unwrap()).collect::<Vec<f32>>();
        assert_eq!((file.as_str(), get(&item, ID), get(&item, AREA), get(&item, "_0x1F837FB7")), ("spot_interior_flat_milo_", hex64(&file), "77".into(), "3".into()));
        assert_eq!((get(&head, NAME), get(&head, PARENT)), (hex32(&file), hex32("spot")));

        // every corner of it is where the map's own spot puts it, and the boxes hold them all
        let (p, q) = (v(&item, "_0x01166164"), v(&item, "_0x77DD4010"));
        let (p, q): ([f32; 3], [f32; 4]) = (p.try_into().unwrap(), q.try_into().unwrap());
        let world = |p: [f32; 3], stored: [f32; 4], c| { let v = turned(super::back(stored), c); std::array::from_fn(|i| p[i] + v[i]) };
        let mut all = NOTHING;
        for i in 0..8 {
            let c = std::array::from_fn(|k| if i >> k & 1 == 0 { shape.bounds.0[k] } else { shape.bounds.1[k] });
            let (now, want): ([f32; 3], _) = (world(p, q, c), spot.point(world(e.position, e.rotation, c)));
            assert!(close(&now, &want), "{now:?}, not {want:?}");
            all = join(all, (want, want));
        }
        let (low, high) = (v(&head, "_0x1C75BCF1"), v(&head, "_0x6D074437"));
        assert!(close(&low[..3], &all.0) && close(&high[..3], &all.1) && low[3] == low[0] && high[3] == high[0], "{low:?} {high:?}");
        let (low, high) = (v(&head, "_0xDD22821F"), v(&head, "_0xA22EA335"));
        assert!(close(&low[..3], &p.map(|v| v - 150.0)) && close(&high[..3], &p.map(|v| v + 150.0)), "{low:?} {high:?}");

        // the second one has another name, and no field the game's file did not have
        let (file, item, _) = milo("spot", None, 1, &shape, &e, 150.0, None, &spot);
        assert_eq!((file.as_str(), item.iter().any(|f| f.0 == AREA)), ("spot_2_interior_flat_milo_", false));
    }

    /// What a value is in a file: its type, and the name of its structure.
    type Of = (u8, u32);
    /// A structure's fields: the name, what it is and, for an array, what it holds.
    type Fields = Vec<(u32, Of, Option<Of>)>;

    fn number_of(name: &str) -> u32 {
        u32::from_str_radix(name.strip_prefix("_0x").unwrap(), 16).unwrap()
    }

    /// What holds the value of `n`, as its text looks.
    fn looks(n: roxmltree::Node) -> Of {
        // an empty element is an empty text
        let Some(t) = n.text() else { return (68, 0) };
        let ty = match t.split(", ").count() {
            _ if n.has_attribute("hex") => if t.len() == 16 { 100 } else { 200 },
            _ if t.starts_with("0x") => 74,
            _ if t == "true" || t == "false" => 1,
            3 => 49,
            4 => 51,
            12 => 53,
            _ => match t.parse::<i128>() {
                Ok(v) if v < 0 => 20,
                Ok(v) if v > u32::MAX as i128 => 23,
                Ok(_) => 21,
                Err(_) => 33,
            },
        };
        (ty, 0)
    }

    /// One that holds both.
    fn both(a: Of, b: Of) -> Of {
        if a == b { a } else { *[(33, 0), (23, 0), (20, 0)].iter().find(|t| [a, b].contains(t)).unwrap_or_else(|| panic!("{a:?} and {b:?}")) }
    }

    /// Adds the structure of `n` and those in it to `all`.
    fn learn(n: roxmltree::Node, all: &mut BTreeMap<u32, Fields>) -> Of {
        let ty = number_of(n.attribute("type").unwrap());
        let mut value = |c: roxmltree::Node| if c.has_attribute("type") { learn(c, all) } else { looks(c) };
        let fields: Fields = n.children().filter(|c| c.is_element()).map(|c| {
            let name = number_of(c.tag_name().name());
            if !c.has_attribute("n") {
                return (name, value(c), None);
            }
            // archetypes are of more than one kind, so the array holds references
            let l: Vec<Of> = c.children().filter(|c| c.is_element()).map(&mut value).collect();
            (name, (82, 0), if name == number_of(ARCHETYPES) { Some((7, 0)) } else { l.into_iter().reduce(both) })
        }).collect();
        match all.get_mut(&ty) {
            None => {
                all.insert(ty, fields);
            }
            Some(old) => {
                assert_eq!(old.iter().map(|f| f.0).collect::<Vec<_>>(), fields.iter().map(|f| f.0).collect::<Vec<_>>());
                for (o, f) in old.iter_mut().zip(fields) {
                    o.1 = both(o.1, f.1);
                    o.2 = match (o.2, f.2) { (Some(a), Some(b)) => Some(both(a, b)), (a, b) => a.or(b) };
                }
            }
        }
        (5, ty)
    }

    /// A file that holds what `xml` says, with the structures that `like` shows: the game's own are not in this repo.
    fn donor(like: &str, xml: &str) -> (Vec<u8>, u64) {
        fn size(all: &BTreeMap<u32, Fields>, t: Of) -> u32 {
            match t.0 {
                5 => all[&t.1].iter().map(|f| size(all, f.1)).sum(),
                1 => 1,
                20 | 21 | 33 | 74 => 4,
                23 | 100 => 8,
                53 => 48,
                _ => 16,
            }
        }
        let (x, mut all) = (roxmltree::Document::parse(like).unwrap(), BTreeMap::new());
        let (_, top) = learn(x.root_element(), &mut all);
        let made: Vec<_> = all.iter().map(|(name, l)| {
            let (mut at, mut fields, mut held) = (0, Vec::new(), Vec::new());
            for &(n, t, of) in l {
                fields.push((n, at, t.0, if t.0 == 82 { (l.len() + held.len()) as u16 } else { 0 }, t.1));
                if t.0 == 82 {
                    let of = of.unwrap_or((21, 0));
                    held.push((0x100, 0, of.0, 0, of.1));
                }
                at += size(&all, t);
            }
            fields.extend(held);
            (*name, at, fields)
        }).collect();
        let structs: Vec<_> = made.iter().map(|m| (m.0, m.1, &m.2[..])).collect();
        let (d, virt) = resource(&structs, (0xE1, &[]), &[(top, vec![0; size(&all, (5, top)) as usize])], 1);
        pso::build::build(&d, virt, xml).unwrap()
    }

    /// The three files an interior starts from, made from what `house` becomes, and an archetype beside it.
    fn inside(house: &Archetype) -> [(Vec<u8>, u64); 3] {
        let made = interior::convert("flat", house, house.interior.as_ref().unwrap(), &|t| t.to_string(), &mut |_| Some(("shed".into(), 30.0)));
        let t = ztyp();
        let mut shed = Start::new((&t.0, t.1), ARCHETYPES).unwrap().item;
        set(&mut shed, GUID, &u64::MAX.to_string()).unwrap();
        let types = format!("<_0x000000A2 type=\"_0x000000A2\">{}<{NAME}>0x00000000</{NAME}></_0x000000A2>", interior::array(ARCHETYPES, &[shed, made.definition]));
        let rooms = format!("<_0x000000A4 type=\"_0x000000A4\">{}</_0x000000A4>", made.volumes);

        let shape = Shape { name: "flat".into(), exits: 1, bounds: made.bounds, note: 0 };
        let spot = Spot { from: [0.0; 3], at: [0.0; 3], turn: 0.0 };
        let (_, item, head) = milo("spot", Some("spot"), 0, &shape, &thing("flat", [0.0; 3], [0.0, 0.0, 0.0, 1.0]), 150.0, Some("5"), &spot);
        let lines = |l: &[(&str, String)]| l.iter().map(|(t, v)| format!("<{t}{}>{v}</{t}>\n", if v.len() == 16 && !v.contains(',') { " hex=\"1\"" } else { "" })).collect::<String>();
        let map = |sets: &str| format!("<_0x000000A3 type=\"_0x000000A3\">{}<{ENTITIES} n=\"1\"><Item type=\"_0x000000B3\">{}<{EXTENSIONS} n=\"0\" />{sets}</Item></{ENTITIES}></_0x000000A3>", lines(&head), lines(&item));
        [
            donor(&types, &types),
            donor(&map("<_0x53DF8649 n=\"1\"><Item>0x00000001</Item></_0x53DF8649>"), &map("<_0x53DF8649 n=\"0\" />")),
            donor(&rooms, &rooms),
        ]
    }

    /// The whole way: from a map and its kinds to the files, with a turn.
    #[test]
    fn an_interior_is_placed_with_what_is_in_it() {
        let mut i = crate::interior::tests::flat();
        for e in i.entities.iter_mut().chain(i.sets.iter_mut().flat_map(|s| &mut s.1).map(|e| &mut e.1)) {
            e.archetype = hash::joaat("shed");
        }
        i.entities[0].flags = 1;
        i.entities[2].archetype = hash::joaat("nobody_knows");
        let house = Archetype { asset_kind: 4, flags: 1, interior: Some(i), ..kind("flat") };
        let mut long = house.clone();
        long.name = 1;
        let l = &mut long.interior.as_mut().unwrap().entities;
        *l = vec![l[0].clone(); 4001];
        let (m, t, inside) = (zmap(), ztyp(), inside(&house));
        let run = |entities: Vec<Entity>, archetypes: Vec<Archetype>| {
            let maps = [Map { entities, ..Map::default() }];
            let maps = if maps[0].entities.is_empty() { &[][..] } else { &maps[..] };
            place((&m.0, m.1), (&t.0, t.1), Some(&inside), maps, &[Types { name: 0, archetypes }], &known(&["shed", "flat"]), "spot", Some([10.0, 20.0, 30.0]), [100.0, 200.0, 3.0], 90.0).unwrap()
        };

        // the first has a set of its own on, twice, and one it does not have; its rotation is twice as long as one is
        let first = Entity { interior: Some(vec![0x1234, 0x9999, 0x1234]), flags: 1, ..thing("flat", [10.0, 20.0, 30.0], [0.0, 0.0, 0.0, 2.0]) };
        let second = Entity { interior: Some(vec![]), scale: [2.0, 1.0], ..thing("flat", [15.0, 20.0, 30.0], [0.0, 0.0, 0.0, 1.0]) };
        let p = run(vec![first, second], vec![kind("shed"), house.clone(), long]);
        assert_eq!(p.files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["spot.ztyp", "flat.zmt", "spot_interior_flat_milo_.zmap", "spot_2_interior_flat_milo_.zmap"]);
        let n = &p.notes;
        assert_eq!((n.kinds, n.placed, n.instances, n.scaled, n.flags), (1, 0, 2, 1, [1, 2]));
        assert_eq!(n.out, BTreeMap::from([("things the .ytyp files do not describe (GTA V's own, or of another mod)", 1), ("sets that are on from the start but not in the interior", 1)]));
        assert_eq!(n.kinds_out, BTreeMap::from([("interiors with more than 4000 things in one list", vec!["0x00000001".to_string()])]));
        assert_eq!((n.interiors.len(), n.interiors[0].placed, n.interiors[0].entities, n.interiors[0].exits), (1, 2, 7, 1));

        // eight things less the one nobody knows, and the two rooms
        assert_eq!(back(&p.files[0].1, ARCHETYPES).1.concat().matches("_0xCE501483").count(), 7);
        assert_eq!(back(&p.files[1].1, crate::interior::ROOM_LIST).1.concat().matches("<_0x138E7D5A>").count(), 2);
        for (k, at, sets) in [(2, [100.0, 200.0, 3.0], 1), (3, [100.0, 205.0, 3.0], 0)] {
            let (head, one) = back(&p.files[k].1, ENTITIES);
            assert!(close(&numbers::<3>(&one[0], "_0x01166164"), &at), "{one:?}");
            assert!(close(&numbers::<4>(&one[0], "_0x77DD4010"), &[0.0, 0.0, FRAC_1_SQRT_2, FRAC_1_SQRT_2]), "{one:?}");
            // what the game's outdoor file has there, not the 5 of the interior's
            assert_eq!((&one[0][text(&one[0], AREA).unwrap()], &head[text(&head, PARENT).unwrap()]), ("0", &hex32(p.files[k].0.trim_end_matches(".zmap"))[..]));
            assert_eq!(one[1..].iter().filter(|s| s.contains("0x00001234")).count(), sets);
            assert_eq!(one.len(), 1 + sets);
            // -1 to 3 and -2 to 2 before the turn
            assert!(close(&numbers::<4>(&head, "_0x1C75BCF1")[..3], &[at[0] - 2.0, at[1] - 1.0, 3.0]), "{head}");
        }

        // it belongs to the map outside, and to the first of them when they are split
        for (sheds, outside) in [(1, "spot"), (MOST + 1, "spot_1")] {
            let mut all = vec![thing("shed", [10.0, 20.0, 30.0], [0.0, 0.0, 0.0, 1.0]); sheds];
            all.push(Entity { interior: Some(vec![]), ..thing("flat", [10.0, 20.0, 30.0], [0.0, 0.0, 0.0, 1.0]) });
            let files = run(all, vec![kind("shed"), house.clone()]).files;
            let head = back(&files.iter().find(|f| f.0.contains("_milo_")).unwrap().1, ENTITIES).0;
            assert_eq!(head[text(&head, PARENT).unwrap()], hex32(outside)[..]);
            assert!(files.iter().any(|f| f.0 == format!("{outside}.zmap")));
        }

        // the number of one without a known name counts only those
        let n = run(vec![], vec![kind("shed"), house.clone(), Archetype { name: u32::MAX, ..house.clone() }]).notes;
        assert_eq!(n.interiors.iter().map(|i| (i.name.as_str(), i.known)).collect::<Vec<_>>(), [("flat", true), ("spot_interior_1", false)]);
        // and a name the map has already is not given again
        let n = run(vec![], vec![kind("shed"), kind("spot_interior_1"), Archetype { name: 2, ..house.clone() }]).notes;
        assert_eq!(n.interiors[0].name, "spot_interior_2");

        // one past the most that are described
        let mut bare = house;
        bare.interior.as_mut().unwrap().entities.clear();
        let l = (0..=INTERIORS as u32).map(|n| Archetype { name: n + 1, ..bare.clone() }).chain([kind("shed")]).collect();
        let n = run(vec![], l).notes;
        assert_eq!((n.interiors.len(), n.kinds_out.into_iter().map(|k| (k.0, k.1.len())).collect::<Vec<_>>()), (INTERIORS, vec![("interiors past the first 1000", 1)]));
    }

    #[test]
    fn interiors_have_a_limit() {
        let flat = crate::interior::tests::flat;
        // `n` things in three sets, since one list holds less
        let with = |n: usize| { let mut i = flat(); let e = i.entities[0].clone(); i.sets = (0..3).map(|s| (s, vec![(1, e.clone()); n / 3])).collect(); i };
        let house = |i| Archetype { asset_kind: 4, interior: Some(i), ..kind("flat") };
        assert_eq!(why_not(&house(with(9000)), None, None), None);
        assert_eq!(why_not(&house(with(10_000)), None, None), Some("interiors with more than 10000 things, rooms, portals and sets"));
        let list = |n: usize| { let mut i = flat(); let e = i.entities[0].clone(); i.entities = vec![e; n]; i };
        assert_eq!([4000, 4001].map(|n| why_not(&house(list(n)), None, None)), [None, Some("interiors with more than 4000 things in one list")]);
        assert_eq!(why_not(&house(with(3 * 4001)), None, None), Some("interiors with more than 10000 things, rooms, portals and sets"));
        let mut one = with(3 * 4001);
        one.sets.truncate(1);
        assert_eq!(why_not(&house(one), None, None), Some("interiors with more than 4000 things in one list"));

        let mut so_far = [0; 2];
        assert_eq!((0..6).filter(|_| too_many(&mut so_far, &with(9000)).is_none()).count(), 5);
        // one that is left out leaves room for a smaller one
        assert_eq!(too_many(&mut so_far, &flat()), None);
        let mut so_far = [0; 2];
        assert_eq!((0..INTERIORS + 5).filter(|_| too_many(&mut so_far, &flat()).is_none()).count(), INTERIORS);

        let (house, mut notes) = (house(flat()), Notes::default());
        let mut e = thing("flat", [0.0; 3], [0.0, 0.0, 0.0, 1.0]);
        e.interior = Some(vec![]);
        let maps = [Map { entities: vec![e; INTERIORS + 5], ..Map::default() }];
        let (kept, milos) = sorted(&maps, &BTreeMap::from([(house.name, Ok(&house))]), &mut notes);
        assert_eq!((kept.len(), milos.len(), notes.out), (0, INTERIORS, BTreeMap::from([("interiors placed past the first 1000", 5)])));
    }

    #[test]
    fn one_of_a_thing_is_not_many() {
        assert_eq!([many(1, "room"), many(0, "room"), many(1, "entity"), many(2, "entity")], ["1 room", "0 rooms", "1 entity", "2 entities"]);
    }

    #[test]
    fn a_spot_is_three_numbers() {
        assert_eq!(spot("1013.2, -147.5,0"), Ok([1013.2, -147.5, 0.0]));
        for bad in ["", "1,2", "1,2,3,4", "1,2,x", "1,2,inf", "3e38,0,0", "0,-1000001,0"] {
            assert!(spot(bad).is_err(), "{bad}");
        }
        assert_eq!(degrees("-90.5"), Ok(-90.5));
        for bad in ["", "x", "nan", "inf", "3e38"] {
            assert!(degrees(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn numbers_too_large_are_left_out() {
        let flat = [0.0, 0.0, 0.0, 1.0];
        let one = |f: &dyn Fn(&mut Entity)| { let mut e = thing("shed", [0.0; 3], flat); f(&mut e); e };
        let all = vec![one(&|_| ()), one(&|e| e.position[1] = 3e38), one(&|e| e.rotation[0] = f32::INFINITY), one(&|e| e.scale[1] = -2e6), one(&|e| e.lod = f32::MAX), one(&|e| e.position[2] = 1e6)];
        let p = run(all, vec![kind("shed")], None, [0.0; 3], 0.0).unwrap();
        assert_eq!((p.notes.placed, p.notes.out.values().copied().collect::<Vec<_>>()), (2, vec![4]));
        assert!(p.spot.from.iter().all(|v| v.is_finite()));
        let bad: [&dyn Fn(&mut Archetype); 5] = [&|a| a.low[0] = -3e38, &|a| a.high[1] = f32::NAN, &|a| a.centre[2] = f32::INFINITY, &|a| a.radius = 2e6, &|a| a.lod = f32::MAX];
        for f in bad {
            let mut a = kind("shed");
            f(&mut a);
            let e = format!("{:#}", run(vec![], vec![a], None, [0.0; 3], 0.0).err().expect("it was placed"));
            assert!(e.ends_with("1 models with a box or a distance that is not a number or too large"), "{e}");
        }
        for (from, at, turn) in [(Some([3e38, 0.0, 0.0]), [0.0; 3], 0.0), (None, [0.0, 0.0, -2e6], 0.0), (None, [0.0; 3], f32::NAN)] {
            assert!(run(vec![], vec![kind("shed")], from, at, turn).is_err());
        }
    }

    #[test]
    fn flags_of_gta5_are_counted() {
        let (mut shed, mut a, mut far) = (kind("shed"), thing("shed", [0.0; 3], [0.0, 0.0, 0.0, 1.0]), thing("shed", [0.0; 3], [0.0, 0.0, 0.0, 1.0]));
        (shed.flags, a.flags, far.flags, far.level) = (32, 1572864, 1, 2);
        let all = vec![a, thing("shed", [0.0; 3], [0.0, 0.0, 0.0, 1.0]), far];
        // what is left out as a whole is not counted twice
        assert_eq!(run(all, vec![shed, kind("Fence")], None, [0.0; 3], 0.0).unwrap().notes.flags, [1, 1]);
    }
}
