//! GTA V's placement files: a `.ymap` (what stands where) and a `.ytyp` (the kinds of thing that can stand there, and
//! the interiors: rooms, portals and what is inside).
//!
//! Both are resources of version 2 that say what is in them: a table of structures (each field's name hash, offset and
//! type), a table of blocks, and the block the file starts with. A pointer is a block's number (from 1, the low 12 bits)
//! and an offset in it (the 20 bits above). Fields are looked up by name, so one a file does not have reads as nothing.

use crate::world::R;
use crate::ytd;
use anyhow::{bail, ensure, Context, Result};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::Path;

/// The resource version of a `.ymap` and a `.ytyp`.
pub const MAP: u32 = 2;

/// The most items and bytes of text read from one file, what two lists share counted twice. A small file has a lower
/// limit: its own size. GTA V's own files have a few thousand.
const MOST: usize = 1 << 20;

/// Where a structure is, and which.
#[derive(Clone, Copy)]
struct At {
    kind: u32,
    at: usize,
}

struct Field {
    at: usize,
    kind: u8,
    /// for a list: the field that describes its items
    items: usize,
    /// for a structure: which
    of: u32,
}

struct Kind {
    size: usize,
    fields: Vec<Field>,
    /// the first field of each name, by its place in `fields`
    named: HashMap<u32, usize>,
}

struct Block {
    kind: u32,
    at: usize,
    len: usize,
}

struct Meta<'a> {
    r: R<'a>,
    kinds: HashMap<u32, Kind>,
    blocks: Vec<Block>,
    root: At,
    items: Cell<usize>,
}

/// joaat of a name as it is written: GTA V hashes the names of structures and fields with their capitals.
fn key(name: &str) -> u32 {
    let h = name.bytes().fold(0u32, |h, c| {
        let h = h.wrapping_add(c as u32);
        let h = h.wrapping_add(h << 10);
        h ^ (h >> 6)
    });
    let h = h.wrapping_add(h << 3);
    let h = h ^ (h >> 11);
    h.wrapping_add(h << 15)
}

impl<'a> Meta<'a> {
    fn new(d: &'a [u8]) -> Result<Meta<'a>> {
        let r = R { d, virt: d.len() };
        let u16 = |o: usize| -> Result<usize> { Ok(r.u16(o)? as usize) };
        let mut kinds = HashMap::new();
        let list = r.ptr(0x20)?.context("it does not say what its structures are")?;
        // structures can point at the same rows, so a small file could describe billions of fields
        let mut described = 0;
        for s in (0..u16(0x48)?).map(|i| list + 32 * i) {
            let (mut fields, mut named) = (Vec::new(), HashMap::new());
            let n = u16(s + 0x1E)?;
            described += 16 * n;
            ensure!(described <= d.len(), "its structures have more fields than the file has room for: it is damaged");
            if n > 0 {
                let rows = r.ptr(s + 0x10)?.context("a structure without its fields")?;
                for (i, f) in (0..n).map(|i| (i, rows + 16 * i)) {
                    named.entry(r.u32(f)?).or_insert(i);
                    fields.push(Field { at: r.u32(f + 4)? as usize, kind: r.u8(f + 8)?, items: u16(f + 10)?, of: r.u32(f + 12)? });
                }
            }
            kinds.insert(r.u32(s)?, Kind { size: r.u32(s + 0x18)? as usize, fields, named });
        }
        let list = r.ptr(0x30)?.context("it has no data")?;
        let mut blocks = Vec::new();
        for b in (0..u16(0x4C)?).map(|i| list + 16 * i) {
            let (kind, len) = (r.u32(b)?, r.u32(b + 4)? as usize);
            let at = match r.ptr(b + 8)? {
                Some(at) => at,
                None => {
                    ensure!(len == 0, "a block of {len} bytes without its data");
                    0
                }
            };
            ensure!(len <= d.len() - at.min(d.len()), "a block goes past the end of the data");
            blocks.push(Block { kind, at, len });
        }
        let first = (r.u32(0x1C)? as usize).checked_sub(1).and_then(|i| blocks.get(i)).context("it does not say where it starts")?;
        let root = At { kind: first.kind, at: first.at };
        Ok(Meta { r, kinds, blocks, root, items: Cell::new(0) })
    }

    fn is(&self, s: At, name: &str) -> bool {
        s.kind == key(name)
    }

    /// The field `name` of `s`, and where its value is.
    fn field(&self, s: At, name: &str) -> Option<(&Field, usize)> {
        let k = self.kinds.get(&s.kind)?;
        k.named.get(&key(name)).map(|&i| (&k.fields[i], s.at.saturating_add(k.fields[i].at)))
    }

    /// A number, a hash or a set of flags, whatever its width; 0 when the file has no such field.
    fn u32(&self, s: At, name: &str) -> Result<u32> {
        let Some((f, at)) = self.field(s, name) else { return Ok(0) };
        Ok(match f.kind {
            0x01 | 0x11 | 0x60 => self.r.u8(at)? as u32,
            0x10 => self.r.u8(at)? as i8 as u32,
            0x12 => self.r.i16(at)? as u32,
            0x13 | 0x64 => self.r.u16(at)? as u32,
            0x14 | 0x15 | 0x4A | 0x62 | 0x63 | 0x65 => self.r.u32(at)?,
            k => bail!("{name} is not a number (type 0x{k:X})"),
        })
    }

    fn floats<const N: usize>(&self, s: At, name: &str) -> Result<[f32; N]> {
        let mut v = [0.0; N];
        let Some((f, at)) = self.field(s, name) else { return Ok(v) };
        ensure!(matches!((f.kind, N), (0x21, 1) | (0x33, 3) | (0x34, 4)), "{name} is not {N} number{} (type 0x{:X})", if N == 1 { "" } else { "s" }, f.kind);
        for (i, v) in v.iter_mut().enumerate() {
            *v = self.r.f32(at + 4 * i)?;
            ensure!(v.is_finite(), "{name} holds a number that is not one");
        }
        Ok(v)
    }

    fn f32(&self, s: At, name: &str) -> Result<f32> {
        Ok(self.floats::<1>(s, name)?[0])
    }

    /// `n` items of `size` bytes from the pointer at `at`: the kind of the block and where the first is.
    fn target(&self, at: usize, n: usize, size: usize) -> Result<At> {
        let p = self.r.u32(at)? as usize;
        let b = (p & 0xFFF).checked_sub(1).and_then(|i| self.blocks.get(i)).with_context(|| format!("0x{p:X} at 0x{at:X} is not a pointer into a block"))?;
        let o = p >> 12;
        ensure!(n.checked_mul(size).and_then(|k| k.checked_add(o)).is_some_and(|end| end <= b.len), "0x{p:X} at 0x{at:X} points past its block's end");
        Ok(At { kind: b.kind, at: b.at + o })
    }

    /// `n` items of `size` bytes from the pointer at `at`: where each is. A block holds up to 16 KB, and a longer list goes
    /// on in the one after it.
    fn run(&self, at: usize, n: usize, size: usize) -> Result<Vec<At>> {
        let first = self.target(at, 1, size)?;
        let mut i = (self.r.u32(at)? as usize & 0xFFF) - 1;
        let (mut out, mut o) = (Vec::new(), first.at - self.blocks[i].at);
        loop {
            let b = &self.blocks[i];
            let fit = ((b.len - o) / size).min(n - out.len());
            out.extend((0..fit).map(|k| At { kind: b.kind, at: b.at + o + k * size }));
            if out.len() == n {
                return Ok(out);
            }
            (i, o) = (i + 1, 0);
            ensure!(self.blocks.get(i).is_some_and(|b| b.kind == first.kind && b.len >= size), "a list of {n} at 0x{at:X} points past its block's end");
        }
    }

    /// Counts `n` more items or bytes of text. Lists can share theirs, so a small file could ask for any number.
    fn spend(&self, n: usize) -> Result<()> {
        self.items.set(self.items.get() + n);
        let most = MOST.min(self.r.d.len());
        ensure!(self.items.get() <= most, "it holds more than {most} items: it is damaged");
        Ok(())
    }

    /// The list `name` of `s`: the field that describes its items, and where each is. None when it is empty.
    fn list(&self, s: At, name: &str, size: impl Fn(&Field) -> usize) -> Result<Option<(&Field, Vec<At>)>> {
        let Some((f, at)) = self.field(s, name) else { return Ok(None) };
        ensure!(f.kind == 0x52, "{name} is not a list (type 0x{:X})", f.kind);
        let n = self.r.u16(at + 8)? as usize;
        if n == 0 {
            return Ok(None);
        }
        self.spend(n)?;
        let item = self.kinds[&s.kind].fields.get(f.items).with_context(|| format!("{name} does not say what its items are"))?;
        Ok(Some((item, self.run(at, n, size(item).max(1)).with_context(|| name.to_string())?)))
    }

    /// How many items the list `name` has.
    fn count(&self, s: At, name: &str) -> Result<usize> {
        // at least a byte each, so a count has to have something behind it
        let size = |f: &Field| match f.kind {
            0x05 => self.kinds.get(&f.of).map_or(1, |k| k.size.max(1)),
            0x07 => 8,
            _ => 1,
        };
        Ok(self.list(s, name, size)?.map_or(0, |l| l.1.len()))
    }

    /// The structures of the list `name`, held in it or pointed at.
    fn structs(&self, s: At, name: &str) -> Result<Vec<At>> {
        let size = |k: u32| self.kinds.get(&k).map_or(0, |k| k.size);
        let Some((item, l)) = self.list(s, name, |i| if i.kind == 0x07 { 8 } else { size(i.of) })? else { return Ok(Vec::new()) };
        match item.kind {
            0x05 => {
                ensure!(size(item.of) > 0, "{name} holds a structure the file does not describe (0x{:08X})", item.of);
                Ok(l.into_iter().map(|i| At { kind: item.of, at: i.at }).collect())
            }
            0x07 => l
                .into_iter()
                .enumerate()
                .map(|(i, p)| {
                    let t = self.target(p.at, 0, 0).with_context(|| format!("{name} {i}"))?;
                    ensure!(size(t.kind) > 0, "{name} {i} is a structure the file does not describe (0x{:08X})", t.kind);
                    // its last byte has to be in the block too
                    self.target(p.at, 1, size(t.kind)).with_context(|| format!("{name} {i}"))
                })
                .collect(),
            k => bail!("{name} is not a list of structures (type 0x{k:X})"),
        }
    }

    /// The numbers or hashes of the list `name`.
    fn numbers(&self, s: At, name: &str) -> Result<Vec<u32>> {
        let Some((item, l)) = self.list(s, name, |_| 4)? else { return Ok(Vec::new()) };
        ensure!(matches!(item.kind, 0x14 | 0x15 | 0x4A), "{name} is not a list of numbers (type 0x{:X})", item.kind);
        l.iter().map(|i| self.r.u32(i.at)).collect()
    }

    /// The points of the list `name`, 16 bytes each.
    fn points(&self, s: At, name: &str) -> Result<Vec<[f32; 3]>> {
        let Some((item, l)) = self.list(s, name, |_| 16)? else { return Ok(Vec::new()) };
        ensure!(item.kind == 0x33, "{name} is not a list of points (type 0x{:X})", item.kind);
        l.iter().map(|i| self.r.f3(i.at)).collect()
    }

    fn text(&self, s: At, name: &str) -> Result<String> {
        let Some((f, at)) = self.field(s, name) else { return Ok(String::new()) };
        ensure!(f.kind == 0x44, "{name} is not text (type 0x{:X})", f.kind);
        let n = self.r.u16(at + 8)? as usize;
        if n == 0 {
            return Ok(String::new());
        }
        self.spend(n)?;
        Ok(String::from_utf8_lossy(self.r.bytes(self.target(at, n, 1)?.at, n)?).trim_end_matches('\0').to_string())
    }
}

/// One thing that stands somewhere: in the world, or in an interior by the interior's own axes.
#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    /// joaat of its archetype's name
    pub archetype: u32,
    pub position: [f32; 3],
    /// As the file has it. For all but an interior's own entry in a `.ymap` it is the turn from the world to the
    /// model, the other way round from the model's: GTA VI's map files have the same.
    pub rotation: [f32; 4],
    pub scale: [f32; 2],
    pub flags: u32,
    /// the entity shown instead of this one from further away, by its place in the parent `.ymap` (or this one)
    pub parent: Option<u32>,
    /// -1: the archetype's own
    pub lod: f32,
    pub child_lod: f32,
    /// 0 the full model, 1 to 4 and 6 stand-ins for further away, 5 a full model without a stand-in
    pub level: u32,
    pub children: u32,
    /// lights, ladders, particles and the like
    pub extensions: usize,
    /// set for an interior: the entity sets that are on
    pub interior: Option<Vec<u32>>,
}

/// A `.ymap`.
#[derive(Debug, Default)]
pub struct Map {
    /// 0 in files some tools write: the game goes by the file's name
    pub name: u32,
    pub parent: u32,
    pub entities: Vec<Entity>,
    /// what else is in it, and how much of it
    pub other: BTreeMap<&'static str, usize>,
}

#[derive(Debug, Clone)]
pub struct Room {
    pub name: String,
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub flags: u32,
    /// joaat of the name of its light and colour settings
    pub timecycle: u32,
    pub floor: u32,
    /// `exteriorVisibiltyDepth`, -1 when it has none
    pub outside_depth: i32,
    /// the entities in it, by their place in the interior's list
    pub entities: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct Portal {
    /// The rooms it joins, by number; 0 is outside
    pub rooms: [u32; 2],
    pub flags: u32,
    /// which mirror goes first when several are in sight
    pub mirror: u32,
    /// how much of a sound it keeps back
    pub sound: u32,
    pub opacity: u32,
    pub corners: Vec<[f32; 3]>,
    pub entities: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct Interior {
    pub entities: Vec<Entity>,
    pub rooms: Vec<Room>,
    pub portals: Vec<Portal>,
    /// entities that a script turns on and off together: the set's name, and each one with its room
    pub sets: Vec<(u32, Vec<(u32, Entity)>)>,
    pub flags: u32,
    /// how many places in it have a light and colour of their own
    pub zones: usize,
}

#[derive(Debug, Clone)]
pub struct Archetype {
    pub name: u32,
    /// joaat of the name of the file (or of the entry of `drawables`) that has the model
    pub asset: u32,
    /// 0 none, 1 a `.yft`, 2 a `.ydr`, 3 in a `.ydd`, 4 no model of its own (an interior)
    pub asset_kind: u32,
    pub textures: u32,
    pub drawables: u32,
    pub physics: u32,
    pub clips: u32,
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub centre: [f32; 3],
    pub radius: f32,
    pub lod: f32,
    pub flags: u32,
    /// the hours it is there, a bit each, for a model that comes and goes with the time of day
    pub hours: Option<u32>,
    pub extensions: usize,
    pub interior: Option<Interior>,
}

/// A `.ytyp`.
#[derive(Debug, Default)]
pub struct Types {
    pub name: u32,
    pub archetypes: Vec<Archetype>,
}

/// What a placement file is.
pub enum File {
    Map(Map),
    Types(Types),
}

fn entity(m: &Meta, s: At) -> Result<Entity> {
    let archetype = m.u32(s, "archetypeName")?;
    ensure!(archetype != 0, "it has no archetype");
    ensure!(m.field(s, "position").is_some() && m.field(s, "rotation").is_some(), "it has no position");
    Ok(Entity {
        archetype,
        position: m.floats(s, "position")?,
        rotation: m.floats(s, "rotation")?,
        scale: [m.f32(s, "scaleXY")?, m.f32(s, "scaleZ")?],
        flags: m.u32(s, "flags")?,
        parent: Some(m.u32(s, "parentIndex")?).filter(|&p| p != u32::MAX),
        lod: m.f32(s, "lodDist")?,
        child_lod: m.f32(s, "childLodDist")?,
        level: m.u32(s, "lodLevel")?,
        children: m.u32(s, "numChildren")?,
        extensions: m.count(s, "extensions")?,
        interior: if m.is(s, "CMloInstanceDef") { Some(m.numbers(s, "defaultEntitySets")?) } else { None },
    })
}

fn entities(m: &Meta, s: At) -> Result<Vec<Entity>> {
    m.structs(s, "entities")?.into_iter().enumerate().map(|(i, e)| entity(m, e).with_context(|| format!("entity {i}"))).collect()
}

fn map(m: &Meta, s: At) -> Result<Map> {
    let mut other = BTreeMap::new();
    let mut add = |what, n: usize| {
        if n > 0 {
            *other.entry(what).or_insert(0) += n;
        }
    };
    add("parked car", m.count(s, "carGenerators")?);
    add("occluder", m.count(s, "boxOccluders")? + m.count(s, "occludeModels")?);
    add("light and colour zone", m.count(s, "timeCycleModifiers")?);
    // these three are structures of their own, with the lists inside
    for (field, list, what) in [("instancedData", "GrassInstanceList", "grass patch"), ("instancedData", "PropInstanceList", "prop patch"), ("LODLightsSOA", "direction", "far light"), ("DistantLODLightsSOA", "position", "far light")] {
        if let Some((f, at)) = m.field(s, field).filter(|f| f.0.kind == 0x05) {
            add(what, m.count(At { kind: f.of, at }, list)?);
        }
    }
    Ok(Map { name: m.u32(s, "name")?, parent: m.u32(s, "parent")?, entities: entities(m, s)?, other })
}

fn interior(m: &Meta, s: At) -> Result<Interior> {
    let entities = entities(m, s)?;
    let known = |what: &str, list: Vec<u32>| -> Result<Vec<u32>> {
        ensure!(list.iter().all(|&e| (e as usize) < entities.len()), "{what} has an entity the interior does not have");
        Ok(list)
    };
    let mut rooms = Vec::new();
    for (i, r) in m.structs(s, "rooms")?.into_iter().enumerate() {
        rooms.push(Room {
            name: m.text(r, "name")?,
            low: m.floats(r, "bbMin")?,
            high: m.floats(r, "bbMax")?,
            flags: m.u32(r, "flags")?,
            timecycle: m.u32(r, "timecycleName")?,
            floor: m.u32(r, "floorId")?,
            // spelled like that in the files
            outside_depth: if m.field(r, "exteriorVisibiltyDepth").is_some() { m.u32(r, "exteriorVisibiltyDepth")? as i32 } else { -1 },
            entities: known(&format!("room {i}"), m.numbers(r, "attachedObjects")?)?,
        });
    }
    let mut portals = Vec::new();
    for (i, p) in m.structs(s, "portals")?.into_iter().enumerate() {
        let joins = [m.u32(p, "roomFrom")?, m.u32(p, "roomTo")?];
        ensure!(joins.iter().all(|&r| (r as usize) < rooms.len()), "portal {i} joins rooms {} and {}, and there are {}", joins[0], joins[1], rooms.len());
        portals.push(Portal {
            rooms: joins,
            flags: m.u32(p, "flags")?,
            mirror: m.u32(p, "mirrorPriority")?,
            sound: m.u32(p, "audioOcclusion")?,
            opacity: m.u32(p, "opacity")?,
            corners: m.points(p, "corners")?,
            entities: known(&format!("portal {i}"), m.numbers(p, "attachedObjects")?)?,
        });
    }
    let mut sets = Vec::new();
    for (i, e) in m.structs(s, "entitySets")?.into_iter().enumerate() {
        let (rooms, list) = (m.numbers(e, "locations")?, self::entities(m, e).with_context(|| format!("entity set {i}"))?);
        ensure!(rooms.len() == list.len(), "entity set {i} has {} entities and the rooms of {}", list.len(), rooms.len());
        sets.push((m.u32(e, "name")?, rooms.into_iter().zip(list).collect()));
    }
    Ok(Interior { entities, rooms, portals, sets, flags: m.u32(s, "mloFlags")?, zones: m.count(s, "timeCycleModifiers")? })
}

fn archetype(m: &Meta, s: At) -> Result<Archetype> {
    let name = m.u32(s, "name")?;
    ensure!(name != 0, "it has no name");
    Ok(Archetype {
        name,
        asset: m.u32(s, "assetName")?,
        asset_kind: m.u32(s, "assetType")?,
        textures: m.u32(s, "textureDictionary")?,
        drawables: m.u32(s, "drawableDictionary")?,
        physics: m.u32(s, "physicsDictionary")?,
        clips: m.u32(s, "clipDictionary")?,
        low: m.floats(s, "bbMin")?,
        high: m.floats(s, "bbMax")?,
        centre: m.floats(s, "bsCentre")?,
        radius: m.f32(s, "bsRadius")?,
        lod: m.f32(s, "lodDist")?,
        flags: m.u32(s, "flags")?,
        hours: if m.is(s, "CTimeArchetypeDef") { Some(m.u32(s, "timeFlags")?) } else { None },
        extensions: m.count(s, "extensions")?,
        interior: if m.is(s, "CMloArchetypeDef") { Some(interior(m, s)?) } else { None },
    })
}

/// Reads a `.ymap` or a `.ytyp`.
pub fn read(d: &[u8]) -> Result<File> {
    let (v, _) = ytd::blocks(d)?;
    let version = u32::from_le_bytes(d[4..8].try_into()?);
    ensure!(version == MAP, "a resource of version {version}: give a .ymap or a .ytyp");
    let m = Meta::new(&v)?;
    let s = m.root;
    if m.is(s, "CMapData") {
        return Ok(File::Map(map(&m, s)?));
    }
    ensure!(m.is(s, "CMapTypes"), "it holds a structure 0x{:08X}, which is not a .ymap's or a .ytyp's", s.kind);
    let list = m.structs(s, "archetypes")?;
    let archetypes = list.into_iter().enumerate().map(|(i, a)| archetype(&m, a).with_context(|| format!("archetype {i}"))).collect::<Result<_>>()?;
    Ok(File::Types(Types { name: m.u32(s, "name")?, archetypes }))
}

/// What a ped's `.ymt` says of one of its drawables: what it can be worn with.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Clothes {
    /// Bits. Two drawables that both have some have to share one.
    pub inclusions: u32,
    /// Bits. Two drawables that share one are never worn together.
    pub exclusions: u32,
}

impl Clothes {
    pub fn goes_with(&self, other: &Clothes) -> bool {
        self.exclusions & other.exclusions == 0 && (self.inclusions == 0 || other.inclusions == 0 || self.inclusions & other.inclusions != 0)
    }
}

/// Reads a ped's `.ymt`, which is built like a `.ymap`: what it says of each drawable, by its component (0 the head to 11)
/// and its number.
pub fn clothes(d: &[u8]) -> Result<HashMap<(usize, usize), Clothes>> {
    let (v, _) = ytd::blocks(d)?;
    let version = u32::from_le_bytes(d[4..8].try_into()?);
    ensure!(version == MAP, "a resource of version {version}, which is not a ped's .ymt");
    let m = Meta::new(&v)?;
    ensure!(m.is(m.root, "CPedVariationInfo"), "it holds a structure 0x{:08X}, which is not a ped's .ymt's", m.root.kind);
    let mut out = HashMap::new();
    for i in m.structs(m.root, "compInfos")? {
        let is = (m.u32(i, "pedXml_compIdx")? as usize, m.u32(i, "pedXml_drawblIdx")? as usize);
        out.entry(is).or_insert(Clothes { inclusions: m.u32(i, "inclusions")?, exclusions: m.u32(i, "exclusions")? });
    }
    Ok(out)
}

/// The names that `files` and the files beside them have, by their hash: the only ones there are, since a `.ymap` and a
/// `.ytyp` hold hashes.
pub fn names(files: &[std::path::PathBuf]) -> HashMap<u32, String> {
    let mut names = HashMap::new();
    let mut know = |p: &Path| {
        if let Some(s) = p.file_name().and_then(|n| n.to_str()).map(|n| n.split('.').next().unwrap_or(n).to_ascii_lowercase()) {
            names.insert(vicerpf_core::hash::joaat(&s), s);
        }
    };
    for f in files {
        know(f);
        let dir = f.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            know(&e.path());
        }
    }
    names
}

/// Writes `head` and then its lists, item by item: a file can hold a million entities, too many for one tree of values.
fn object<W: Write>(w: &mut W, head: serde_json::Value, lists: &mut [(&str, &mut dyn FnMut(&mut W) -> Result<()>)]) -> Result<()> {
    let head = head.to_string();
    write!(w, "{}", &head[..head.len() - 1])?;
    for (name, list) in lists {
        write!(w, ",\"{name}\":")?;
        list(w)?;
    }
    write!(w, "}}")?;
    Ok(())
}

fn array<W: Write, T>(w: &mut W, items: &[T], mut one: impl FnMut(&mut W, &T) -> Result<()>) -> Result<()> {
    write!(w, "[")?;
    for (i, t) in items.iter().enumerate() {
        if i > 0 {
            write!(w, ",")?;
        }
        one(w, t)?;
    }
    write!(w, "]")?;
    Ok(())
}

/// What `gta5 map --json` prints for `f`, on one line.
fn json<W: Write>(w: &mut W, f: &Path, file: &File, name: &dyn Fn(u32) -> String) -> Result<()> {
    let entity = |e: &Entity| serde_json::json!({ "archetype": name(e.archetype), "position": e.position, "rotation": e.rotation, "scale": e.scale, "flags": e.flags,
        "parent": e.parent, "lod": e.lod, "child_lod": e.child_lod, "level": e.level, "children": e.children, "extensions": e.extensions, "interior": e.interior.as_ref().map(|s| s.iter().map(|&h| name(h)).collect::<Vec<_>>()) });
    match file {
        File::Map(m) => {
            let head = serde_json::json!({ "file": crate::shown(f), "kind": "map", "name": (m.name != 0).then(|| name(m.name)), "parent": (m.parent != 0).then(|| name(m.parent)), "other": m.other });
            object(w, head, &mut [("entities", &mut |w| array(w, &m.entities, |w, e| Ok(write!(w, "{}", entity(e))?)))])?;
        }
        File::Types(t) => {
            let one = |w: &mut W, a: &Archetype| {
                let mut head = serde_json::json!({ "name": name(a.name), "asset": name(a.asset), "asset_kind": a.asset_kind, "textures": name(a.textures), "drawables": name(a.drawables), "physics": name(a.physics), "clips": name(a.clips),
                    "low": a.low, "high": a.high, "centre": a.centre, "radius": a.radius, "lod": a.lod, "flags": a.flags, "hours": a.hours, "extensions": a.extensions });
                let Some(i) = &a.interior else {
                    head["interior"] = serde_json::Value::Null;
                    return Ok(write!(w, "{head}")?);
                };
                object(w, head, &mut [("interior", &mut |w| {
                    object(w, serde_json::json!({ "flags": i.flags, "zones": i.zones, "portals": i.portals.iter().map(|p| serde_json::json!({ "rooms": p.rooms, "flags": p.flags, "mirror": p.mirror, "sound": p.sound, "opacity": p.opacity, "corners": p.corners, "entities": p.entities })).collect::<Vec<_>>() }), &mut [
                        ("entities", &mut |w| array(w, &i.entities, |w, e| Ok(write!(w, "{}", entity(e))?))),
                        ("rooms", &mut |w| array(w, &i.rooms, |w, r| Ok(write!(w, "{}", serde_json::json!({ "name": r.name, "low": r.low, "high": r.high, "flags": r.flags, "timecycle": name(r.timecycle), "floor": r.floor as i32, "outside_depth": r.outside_depth, "entities": r.entities }))?))),
                        ("sets", &mut |w| array(w, &i.sets, |w, (n, l)| object(w, serde_json::json!({ "name": name(*n) }), &mut [("entities", &mut |w| array(w, l, |w, (r, e)| Ok(write!(w, "{}", serde_json::json!({ "room": r, "entity": entity(e) }))?)))]))),
                    ])
                })])
            };
            object(w, serde_json::json!({ "file": crate::shown(f), "kind": "types", "name": name(t.name) }), &mut [("archetypes", &mut |w| array(w, &t.archetypes, one))])?;
        }
    }
    writeln!(w)?;
    Ok(())
}

/// `vicerpf gta5 map`: what a `.ymap` places, or what a `.ytyp` describes. A name shows when a file beside it, or
/// another file given, has it; the files hold only its hash.
pub fn print(files: &[std::path::PathBuf], json: bool) -> Result<()> {
    let names = names(files);
    let name = |h: u32| names.get(&h).cloned().unwrap_or_else(|| format!("0x{h:08X}"));
    let plural = |n: usize, what: &str| match n { 1 => format!("1 {what}"), _ if what == "entity" => format!("{n} entities"), _ => format!("{n} {what}s") };
    for f in files {
        let at = || f.display().to_string();
        let file = read(&std::fs::read(f).with_context(at)?).with_context(at)?;
        if json {
            let mut w = std::io::BufWriter::new(std::io::stdout().lock());
            self::json(&mut w, f, &file, &name)?;
            w.flush()?;
            continue;
        }
        match file {
            File::Map(m) => {
                println!("{}: {}", at(), plural(m.entities.len(), "entity"));
                let mut kinds: BTreeMap<u32, (usize, bool)> = BTreeMap::new();
                for e in &m.entities {
                    let k = kinds.entry(e.archetype).or_default();
                    *k = (k.0 + 1, k.1 || e.interior.is_some());
                }
                let mut kinds: Vec<_> = kinds.into_iter().collect();
                kinds.sort_by_key(|k| std::cmp::Reverse(k.1 .0));
                for (k, (n, inside)) in kinds {
                    println!("  {n:5} {}{}", name(k), if inside { " (an interior)" } else { "" });
                }
                for (what, n) in &m.other {
                    println!("  also: {}", plural(*n, what));
                }
            }
            File::Types(t) => {
                println!("{}: {}", at(), plural(t.archetypes.len(), "archetype"));
                for a in &t.archetypes {
                    let kind = match a.asset_kind { 1 => ".yft", 2 => ".ydr", 3 => ".ydd", _ => "no model" };
                    println!("  {} ({kind}), textures {}, seen from {} m", name(a.name), if a.textures == 0 { "none".into() } else { name(a.textures) }, a.lod);
                    if let Some(i) = &a.interior {
                        println!("    an interior: {}, {}, {}, {}", plural(i.entities.len(), "entity"), plural(i.rooms.len(), "room"), plural(i.portals.len(), "portal"), plural(i.sets.len(), "entity set"));
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A placement file built up from structures, for tests. Every structure gets a block of its own.
    #[derive(Default)]
    pub struct Made {
        kinds: Vec<(u32, usize, Vec<[u32; 4]>)>,
        blocks: Vec<(u32, Vec<u8>)>,
    }

    /// A field's value.
    pub enum V {
        N(u32),
        F(Vec<f32>),
        /// text
        T(&'static str),
        /// structures pointed at
        P(Vec<u32>),
        /// structures held in the list: the name, each one's bytes
        S(&'static str, Vec<Vec<u8>>),
        /// numbers
        L(Vec<u32>),
        /// points
        C(Vec<[f32; 3]>),
    }

    impl Made {
        /// Adds a block and gives the pointer to it.
        fn block(&mut self, kind: u32, b: Vec<u8>) -> u32 {
            self.blocks.push((kind, b));
            self.blocks.len() as u32
        }

        /// Adds a structure `name` with these fields, one after another, 16 bytes each, and gives the pointer to it.
        pub fn put(&mut self, name: &str, fields: Vec<(&str, V)>) -> u32 {
            let (mut rows, mut b) = (Vec::<[u32; 4]>::new(), Vec::new());
            let bytes = |l: &[u32]| l.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
            let floats = |l: &[f32]| l.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
            for (f, v) in fields {
                let at = b.len() as u32;
                // the type; for a list also its items' type, and how many
                let of = if let V::S(name, _) = &v { key(name) } else { 0 };
                let (kind, item, data, n) = match v {
                    V::N(n) => (0x15, 0, bytes(&[n]), 0),
                    V::F(x) => (match x.len() { 1 => 0x21, 3 => 0x33, _ => 0x34 }, 0, floats(&x), 0),
                    V::T(t) => (0x44, 0x10, t.bytes().collect(), t.len()),
                    V::P(p) => (0x52, 0x07, p.iter().flat_map(|&p| (p as u64).to_le_bytes()).collect(), p.len()),
                    V::S(_, s) => (0x52, 0x05, s.concat(), s.len()),
                    V::L(l) => (0x52, 0x15, bytes(&l), l.len()),
                    V::C(c) => (0x52, 0x33, c.iter().flat_map(|c| floats(&[c[0], c[1], c[2], 0.0])).collect(), c.len()),
                };
                if item > 0 {
                    rows.push([0x100, 0, item, of]);
                    let p = if n > 0 { self.block(if of > 0 { of } else { item }, data) } else { 0 };
                    b.extend(bytes(&[p, 0, n as u32 * 0x10001]));
                } else {
                    b.extend(data);
                }
                // a list's items are described by the row before it
                rows.push([key(f), at, kind | (rows.len().saturating_sub(1) as u32) << 16, 0]);
                b.resize(b.len().next_multiple_of(16), 0);
            }
            if !self.kinds.iter().any(|k| k.0 == key(name)) {
                self.kinds.push((key(name), b.len(), rows));
            }
            self.block(key(name), b)
        }

        /// The file, which starts with the structure at `root`.
        pub fn file(self, root: u32) -> Vec<u8> {
            let mut d = vec![0u8; 0x70];
            let ptr = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
            let add = |d: &mut Vec<u8>, b: &[u8]| {
                d.resize(d.len().next_multiple_of(16), 0);
                d.extend(b);
                d.len() - b.len()
            };
            let mut kinds = Vec::new();
            for (name, size, rows) in &self.kinds {
                let at = add(&mut d, &rows.iter().flatten().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>());
                kinds.extend(name.to_le_bytes());
                kinds.extend([0; 12]);
                kinds.extend(ptr(at));
                kinds.extend((*size as u32).to_le_bytes());
                kinds.extend([0; 2]);
                kinds.extend((rows.len() as u16).to_le_bytes());
            }
            let mut blocks = Vec::new();
            for (kind, b) in &self.blocks {
                let at = add(&mut d, b);
                blocks.extend(kind.to_le_bytes());
                blocks.extend((b.len() as u32).to_le_bytes());
                blocks.extend(ptr(at));
            }
            let (k, b) = (add(&mut d, &kinds), add(&mut d, &blocks));
            d[0x1C..0x20].copy_from_slice(&root.to_le_bytes());
            d[0x20..0x28].copy_from_slice(&ptr(k));
            d[0x30..0x38].copy_from_slice(&ptr(b));
            d[0x48..0x4A].copy_from_slice(&(self.kinds.len() as u16).to_le_bytes());
            d[0x4C..0x4E].copy_from_slice(&(self.blocks.len() as u16).to_le_bytes());
            ytd::resource(MAP, d, Vec::new())
        }
    }

    /// An entity's fields: archetype, position, and its parent's number.
    pub fn thing(archetype: u32, at: [f32; 3], parent: u32) -> Vec<(&'static str, V)> {
        vec![("archetypeName", V::N(archetype)), ("flags", V::N(32)), ("position", V::F(at.to_vec())), ("rotation", V::F(vec![0.0, 0.0, 0.6, 0.8])),
            ("scaleXY", V::F(vec![1.5])), ("scaleZ", V::F(vec![2.0])), ("parentIndex", V::N(parent)), ("lodDist", V::F(vec![500.0])), ("lodLevel", V::N(5)), ("extensions", V::P(vec![]))]
    }

    fn both<T>(a: Vec<T>, b: Vec<T>) -> Vec<T> {
        a.into_iter().chain(b).collect()
    }

    fn a_map() -> (Made, u32) {
        let mut m = Made::default();
        let a = m.put("CEntityDef", thing(0x1234, [1.0, 2.0, 3.0], u32::MAX));
        let b = m.put("CEntityDef", thing(0x1234, [4.0, 5.0, 6.0], 0));
        let i = m.put("CMloInstanceDef", both(thing(0x99, [7.0, 8.0, 9.0], u32::MAX), vec![("defaultEntitySets", V::L(vec![0xAB]))]));
        let car = m.put("CCarGen", vec![("position", V::F(vec![0.0; 3]))]);
        let root = m.put("CMapData", vec![("name", V::N(7)), ("parent", V::N(0)), ("entities", V::P(vec![a, b, i])), ("carGenerators", V::P(vec![car, car]))]);
        (m, root)
    }

    /// An interior of two rooms (outside and `hall`), one door, two entities and a set of one.
    fn an_interior(room_entity: u32, portal_to: u32) -> Vec<u8> {
        let mut m = Made::default();
        let a = m.put("CEntityDef", thing(0x11, [0.0; 3], u32::MAX));
        let b = m.put("CEntityDef", thing(0x22, [1.0; 3], u32::MAX));
        let out = m.put("CMloRoomDef", vec![("name", V::T("limbo")), ("bbMin", V::F(vec![0.0; 3])), ("bbMax", V::F(vec![0.0; 3])), ("floorId", V::N(0)), ("exteriorVisibiltyDepth", V::N(u32::MAX)), ("attachedObjects", V::L(vec![]))]);
        let hall = m.put("CMloRoomDef", vec![("name", V::T("hall")), ("bbMin", V::F(vec![-1.0, -2.0, -3.0])), ("bbMax", V::F(vec![1.0, 2.0, 3.0])), ("floorId", V::N(2)), ("exteriorVisibiltyDepth", V::N(3)), ("attachedObjects", V::L(vec![0, room_entity]))]);
        let door = m.put("CMloPortalDef", vec![("roomFrom", V::N(1)), ("roomTo", V::N(portal_to)), ("mirrorPriority", V::N(4)), ("opacity", V::N(100)), ("audioOcclusion", V::N(6)), ("corners", V::C(vec![[0.0; 3], [0.0, 0.0, 2.0], [1.0, 0.0, 2.0], [1.0, 0.0, 0.0]])), ("attachedObjects", V::L(vec![0]))]);
        let set = m.put("CMloEntitySet", vec![("name", V::N(0x33)), ("locations", V::L(vec![1])), ("entities", V::P(vec![b]))]);
        let of = |name: u32, asset: u32| vec![("name", V::N(name)), ("assetName", V::N(name)), ("assetType", V::N(asset)), ("lodDist", V::F(vec![150.0])), ("textureDictionary", V::N(0x77))];
        let plain = m.put("CBaseArchetypeDef", of(0x11, 2));
        let timed = m.put("CTimeArchetypeDef", both(of(0x22, 2), vec![("timeFlags", V::N(0xFF))]));
        let house = m.put("CMloArchetypeDef", both(of(0x99, 4), vec![("entities", V::P(vec![a, b])), ("rooms", V::P(vec![out, hall])), ("portals", V::P(vec![door])), ("entitySets", V::P(vec![set]))]));
        let root = m.put("CMapTypes", vec![("name", V::N(5)), ("archetypes", V::P(vec![plain, timed, house]))]);
        m.file(root)
    }

    fn refused(d: &[u8]) -> String {
        format!("{:#}", read(d).err().expect("it was read"))
    }

    #[test]
    fn names_are_hashed_with_their_capitals() {
        // the hashes GTA V's own files have
        assert_eq!((key("CMapData"), key("CMapTypes"), key("CEntityDef")), (0xD3593FA6, 0xD98BB561, 0xCE501483));
        // two fields that GTA VI's files have under the same hash
        assert_eq!((key("opacity"), key("exteriorVisibiltyDepth")), (0xD9394F28, 0x20F3D23E));
    }

    #[test]
    fn a_map_gives_what_stands_where() {
        let (m, root) = a_map();
        let File::Map(m) = read(&m.file(root)).unwrap() else { panic!("not a map") };
        assert_eq!((m.name, m.parent, m.entities.len()), (7, 0, 3));
        let e = &m.entities[1];
        assert_eq!((e.archetype, e.position, e.rotation, e.scale), (0x1234, [4.0, 5.0, 6.0], [0.0, 0.0, 0.6, 0.8], [1.5, 2.0]));
        assert_eq!((e.flags, e.parent, e.lod, e.level, e.interior.clone()), (32, Some(0), 500.0, 5, None));
        assert_eq!((m.entities[0].parent, m.entities[2].interior.clone()), (None, Some(vec![0xAB])));
        assert_eq!(m.other, BTreeMap::from([("parked car", 2)]));
    }

    #[test]
    fn types_give_models_and_interiors() {
        let File::Types(t) = read(&an_interior(1, 0)).unwrap() else { panic!("not types") };
        assert_eq!(t.archetypes.iter().map(|a| (a.name, a.asset_kind, a.textures, a.lod, a.hours)).collect::<Vec<_>>(), [(0x11, 2, 0x77, 150.0, None), (0x22, 2, 0x77, 150.0, Some(0xFF)), (0x99, 4, 0x77, 150.0, None)]);
        let i = t.archetypes[2].interior.as_ref().unwrap();
        assert_eq!(i.entities.iter().map(|e| e.archetype).collect::<Vec<_>>(), [0x11, 0x22]);
        assert_eq!(i.rooms.iter().map(|r| (r.name.as_str(), r.high, r.entities.clone())).collect::<Vec<_>>(), [("limbo", [0.0; 3], vec![]), ("hall", [1.0, 2.0, 3.0], vec![0, 1])]);
        assert_eq!((i.portals[0].rooms, i.portals[0].corners[2], i.portals[0].entities.clone()), ([1, 0], [1.0, 0.0, 2.0], vec![0]));
        assert_eq!(i.rooms.iter().map(|r| (r.floor, r.outside_depth)).collect::<Vec<_>>(), [(0, -1), (2, 3)]);
        assert_eq!((i.portals[0].mirror, i.portals[0].opacity, i.portals[0].sound), (4, 100, 6));
        assert_eq!((i.sets[0].0, i.sets[0].1[0].0, i.sets[0].1[0].1.archetype), (0x33, 1, 0x22));
    }

    /// 0 is a depth of its own, so a file without the field must not read as 0.
    #[test]
    fn a_room_without_a_depth_has_none() {
        let mut m = Made::default();
        let room = m.put("CMloRoomDef", vec![("name", V::T("limbo")), ("floorId", V::N(1))]);
        let house = m.put("CMloArchetypeDef", vec![("name", V::N(0x99)), ("assetType", V::N(4)), ("rooms", V::P(vec![room]))]);
        let root = m.put("CMapTypes", vec![("name", V::N(5)), ("archetypes", V::P(vec![house]))]);
        let File::Types(t) = read(&m.file(root)).unwrap() else { panic!("not types") };
        let i = t.archetypes[0].interior.as_ref().unwrap();
        assert_eq!(i.rooms.iter().map(|r| (r.floor, r.outside_depth)).collect::<Vec<_>>(), [(1, -1)]);
    }

    #[test]
    fn numbers_of_things_that_are_not_there_are_refused() {
        assert!(refused(&an_interior(2, 0)).contains("room 1 has an entity the interior does not have"));
        assert!(refused(&an_interior(1, 2)).contains("portal 0 joins rooms 1 and 2, and there are 2"));
    }

    /// 3 parked cars, a list held in the block before the root's: `cut` bytes of it are in a block of their own.
    fn cars(cut: Option<usize>, kind: Option<u32>) -> Vec<u8> {
        let mut m = Made::default();
        m.put("CCarGen", vec![("position", V::F(vec![0.0; 3]))]);
        let root = m.put("CMapData", vec![("name", V::N(7)), ("carGenerators", V::S("CCarGen", vec![vec![0; 16]; 3]))]);
        let Some(cut) = cut else { return m.file(root) };
        let i = root as usize - 2;
        let rest = m.blocks[i].1.split_off(cut);
        let of = kind.unwrap_or(m.blocks[i].0);
        m.blocks.insert(i + 1, (of, rest));
        m.file(root + 1)
    }

    #[test]
    fn a_long_list_goes_on_in_the_next_block() {
        for cut in [None, Some(16), Some(32)] {
            let File::Map(m) = read(&cars(cut, None)).unwrap() else { panic!("not a map") };
            assert_eq!(m.other, BTreeMap::from([("parked car", 3)]), "{cut:?}");
        }
        // into a block of something else, and past the last one
        assert!(refused(&cars(Some(16), Some(1))).contains("past its block's end"));
        let mut m = Made::default();
        m.put("CCarGen", vec![("position", V::F(vec![0.0; 3]))]);
        let l = m.put("CMapData", vec![("name", V::N(7)), ("carGenerators", V::S("CCarGen", vec![vec![0; 16]; 3]))]);
        let list = l as usize - 2;
        m.blocks[list].1.truncate(32);
        assert!(refused(&m.file(l)).contains("past its block's end"));
    }

    #[test]
    fn entities_go_on_in_the_next_block_in_order() {
        let mut m = Made::default();
        let all: Vec<u32> = (0..5).map(|i| m.put("CEntityDef", thing(0x1234, [i as f32, 0.0, 0.0], u32::MAX))).collect();
        let root = m.put("CMapData", vec![("name", V::N(7)), ("entities", V::P(all))]);
        let i = root as usize - 2;
        let rest = m.blocks[i].1.split_off(24);
        m.blocks.insert(i + 1, (7, rest));
        let File::Map(m) = read(&m.file(root + 1)).unwrap() else { panic!("not a map") };
        assert_eq!(m.entities.iter().map(|e| e.position[0]).collect::<Vec<_>>(), [0.0, 1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn json_is_one_line_with_everything_read() {
        let show = |d: &[u8]| {
            let mut w = Vec::new();
            json(&mut w, Path::new("a"), &read(d).unwrap(), &|h| format!("{h:X}")).unwrap();
            assert_eq!(w.iter().filter(|&&c| c == b'\n').count(), 1);
            serde_json::from_slice::<serde_json::Value>(&w).unwrap()
        };
        let (m, root) = a_map();
        let v = show(&m.file(root));
        assert_eq!((&v["kind"], &v["name"], &v["parent"], &v["other"]["parked car"]), (&"map".into(), &"7".into(), &serde_json::Value::Null, &2.into()));
        assert_eq!((v["entities"].as_array().unwrap().len(), &v["entities"][1]["position"], &v["entities"][2]["interior"][0]), (3, &serde_json::json!([4.0, 5.0, 6.0]), &"AB".into()));
        let v = show(&an_interior(1, 0));
        let a = v["archetypes"].as_array().unwrap();
        assert_eq!((a.len(), &a[0]["interior"], &a[1]["hours"], &a[2]["name"]), (3, &serde_json::Value::Null, &255.into(), &"99".into()));
        let i = &a[2]["interior"];
        assert_eq!((&i["entities"][1]["archetype"], &i["rooms"][1]["name"], &i["rooms"][1]["entities"], &i["portals"][0]["rooms"]), (&"22".into(), &"hall".into(), &serde_json::json!([0, 1]), &serde_json::json!([1, 0])));
        assert_eq!((&i["rooms"][0]["outside_depth"], &i["portals"][0]["opacity"]), (&(-1).into(), &100.into()));
        assert_eq!((&i["sets"][0]["name"], &i["sets"][0]["entities"][0]["room"], &i["sets"][0]["entities"][0]["entity"]["archetype"]), (&"33".into(), &1.into(), &"22".into()));
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let (mut m, root) = a_map();
        // the entities point at a block that is not there, then past the end of theirs
        for (p, says) in [(0xFFFu32, "is not a pointer into a block"), (0xFFFFF001, "points past its block's end")] {
            let at = m.blocks[root as usize - 1].1.chunks(16).position(|c| c[8] == 3).unwrap() * 16;
            m.blocks[root as usize - 1].1[at..at + 4].copy_from_slice(&p.to_le_bytes());
            let made = Made { kinds: m.kinds.clone(), blocks: m.blocks.clone() };
            let e = refused(&made.file(root));
            assert!(e.contains(says), "{e}");
        }
        assert!(refused(&a_map().0.file(99)).contains("it does not say where it starts"));
        assert!(refused(&a_map().0.file(1)).contains("which is not a .ymap's or a .ytyp's"));
        let mut other = a_map().0.file(root);
        other[4..8].copy_from_slice(&ytd::YTD.to_le_bytes());
        assert!(refused(&other).contains("give a .ymap or a .ytyp"));
    }

    #[test]
    fn structures_held_in_a_list_are_read() {
        // the other way a list can have its structures: one after another, not pointed at
        let mut m = Made::default();
        m.put("CEntityDef", thing(1, [1.0, 2.0, 3.0], u32::MAX));
        let a = m.blocks[m.blocks.len() - 1].1.clone();
        m.put("CEntityDef", thing(2, [4.0, 5.0, 6.0], 0));
        let b = m.blocks[m.blocks.len() - 1].1.clone();
        let car = m.put("CCarGen", vec![("position", V::F(vec![0.0; 3]))]);
        let cars = vec![m.blocks[car as usize - 1].1.clone(); 3];
        let root = m.put("CMapData", vec![("entities", V::S("CEntityDef", vec![a, b])), ("carGenerators", V::S("CCarGen", cars))]);
        let d = m.file(root);
        let File::Map(f) = read(&d).unwrap() else { panic!("not a map") };
        assert_eq!(f.entities.iter().map(|e| (e.archetype, e.position, e.parent)).collect::<Vec<_>>(), [(1, [1.0, 2.0, 3.0], None), (2, [4.0, 5.0, 6.0], Some(0))]);
        assert_eq!(f.other, BTreeMap::from([("parked car", 3)]));
        // a fourth car, which is not there
        let mut d = ytd::blocks(&d).unwrap().0;
        let at = d.windows(8).position(|w| w == [3, 0, 0, 0, 3, 0, 3, 0]).map_or_else(|| d.windows(4).position(|w| w == [3, 0, 3, 0]).unwrap(), |i| i + 4);
        d[at] = 4;
        let e = refused(&ytd::resource(MAP, d, Vec::new()));
        assert!(e.contains("carGenerators") && e.contains("past its block's end"), "{e}");
    }

    /// A ped's `.ymt` with these drawables: component, number, inclusions, exclusions.
    pub fn a_wardrobe(of: &[[u32; 4]]) -> Vec<u8> {
        let mut m = Made::default();
        let infos = of.iter().map(|&[c, n, inclusions, exclusions]| m.put("CComponentInfo", vec![("inclusions", V::N(inclusions)), ("exclusions", V::N(exclusions)), ("pedXml_compIdx", V::N(c)), ("pedXml_drawblIdx", V::N(n))])).collect();
        let root = m.put("CPedVariationInfo", vec![("compInfos", V::P(infos))]);
        m.file(root)
    }

    #[test]
    fn a_peds_ymt_says_what_goes_together() {
        let all = clothes(&a_wardrobe(&[[3, 0, 0, 7], [3, 1, 7, 0], [11, 0, 2, 2], [11, 2, 0, 0], [6, 0, 4, 0], [3, 0, 9, 9]])).unwrap();
        let with = |a: (usize, usize), b: (usize, usize)| (all[&a].goes_with(&all[&b]), all[&b].goes_with(&all[&a]));
        assert_eq!((all.len(), all[&(3, 0)]), (5, Clothes { inclusions: 0, exclusions: 7 }), "the first of two is taken");
        assert_eq!(with((3, 0), (11, 0)), (false, false), "they share an exclusion");
        assert_eq!(with((3, 0), (11, 2)), (true, true), "one has none");
        assert_eq!(with((3, 1), (11, 0)), (true, true), "they share an inclusion");
        assert_eq!(with((11, 0), (6, 0)), (false, false), "both have inclusions, and none is the same");
        assert_eq!(with((3, 0), (6, 0)), (true, true), "one has no inclusions");
        let (map, root) = a_map();
        assert!(clothes(&map.file(root)).unwrap_err().to_string().ends_with("which is not a ped's .ymt's"));
        assert_eq!(clothes(&ytd::resource(ytd::YTD, vec![0; 0x70], Vec::new())).unwrap_err().to_string(), "a resource of version 13, which is not a ped's .ymt");
    }

    #[test]
    fn a_block_that_is_not_in_the_file_is_refused() {
        let (m, root) = a_map();
        let d = ytd::blocks(&m.file(root)).unwrap().0;
        let list = u64::from_le_bytes(d[0x30..0x38].try_into().unwrap()) as usize - 0x5000_0000;
        for (o, v, says) in [(4, 0x00FF_FFFFu32, "past the end of the data"), (8, 0, "without its data")] {
            let mut d = d.clone();
            d[list + o..][..4].copy_from_slice(&v.to_le_bytes());
            if o == 8 {
                d[list + 12..][..4].copy_from_slice(&[0; 4]);
            }
            let e = refused(&ytd::resource(MAP, d, Vec::new()));
            assert!(e.contains(says), "{e}");
        }
    }

    #[test]
    fn lists_that_share_their_items_do_not_run_on() {
        let mut m = Made::default();
        let e = m.put("CEntityDef", thing(1, [0.0; 3], u32::MAX));
        let house = m.put("CMloArchetypeDef", vec![("name", V::N(1)), ("entities", V::P(vec![e; 60_000]))]);
        let root = m.put("CMapTypes", vec![("archetypes", V::P(vec![house; 1_000]))]);
        assert!(refused(&m.file(root)).contains("items: it is damaged"));
    }

    #[test]
    fn structures_that_share_their_fields_do_not_run_on() {
        // 3,000 structures of the same 3,000 fields: 150 KB of file, and 9 million fields
        let (mut m, root) = a_map();
        let rows = m.kinds.len();
        m.kinds.push((1, 16, vec![[5, 0, 0x15, 0]; 3_000]));
        let mut d = ytd::blocks(&m.file(root)).unwrap().0;
        let u64_at = |d: &[u8], o: usize| u64::from_le_bytes(d[o..o + 8].try_into().unwrap());
        let list = (u64_at(&d, 0x20) - 0x5000_0000) as usize;
        let one = d[list + 32 * rows..][..32].to_vec();
        d.resize(d.len().next_multiple_of(16), 0);
        let at = 0x5000_0000 + d.len() as u64;
        (0..3_000).for_each(|_| d.extend(&one));
        d[0x20..0x28].copy_from_slice(&at.to_le_bytes());
        d[0x48..0x4A].copy_from_slice(&3_000u16.to_le_bytes());
        assert!(refused(&ytd::resource(MAP, d, Vec::new())).contains("more fields than the file has room for"));
    }

    #[test]
    fn rooms_that_share_a_name_do_not_run_on() {
        // 3,000 rooms with the same name of 3,000 letters: 30 KB of file, and 9 MB of names
        let mut m = Made::default();
        let long: &'static str = "a".repeat(3_000).leak();
        let room = m.put("CMloRoomDef", vec![("name", V::T(long))]);
        let house = m.put("CMloArchetypeDef", vec![("name", V::N(1)), ("rooms", V::P(vec![room; 3_000]))]);
        let root = m.put("CMapTypes", vec![("archetypes", V::P(vec![house]))]);
        assert!(refused(&m.file(root)).contains("items: it is damaged"));
    }
}
