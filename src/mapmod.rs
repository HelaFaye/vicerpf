//! A GTA V map mod as one pack of GTA VI: `gta5 addon-map`. Every model of the mod becomes new props under names of their
//! own, each of its parts one prop with one picture, and the pack places them, with the mod's collision, at a new spot. No
//! model of the game changes. An interior comes as its models and its collision, not as rooms.

use crate::carwrite::Mesh;
use crate::groundcut::{Face, Ground, Near, Pits, TooLarge, tops};
use crate::gta5files::Files;
use crate::model::Geometry;
use crate::newped::{archive, archive_with, item, named, pack_installed, pack_texts, write_folder};
use crate::place::{self, Box3, Spot};
use crate::psin::Dict;
use crate::rooms::Shape;
use crate::texture::{self, Image, Px, Texture};
use crate::world::R;
use crate::ymap::{self, Archetype, Entity, Map, Types};
use crate::{Ctx, bound, gta5prop, modpack, plainground, ydr, ytd, zbn};
use anyhow::{Context, Result, bail, ensure};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use vicerpf_core::hash::{joaat, name64};
use vicerpf_core::rpf::Archive;
use vicerpf_core::write;

/// The pack's name: a folder of one letter, as the game's own.
const PACK: &str = "v";
const PACK_FILE: &str = "own/rpf/pack/v/v.rpf";
/// What a note starts with that says you could fall through the map.
const FALLS: &str = "WARNING: ";
/// Where it goes in a mods folder.
pub(crate) const IN_MODS: &str = "rpf/pack/v/v.rpf";
const INSTALL: &str = "package/appdata0.rpf/install.dat.patch.json";
const MANIFEST: &str = "package/vicerpf-mod.json";
/// Where the pictures of props go.
const STORE: &str = "package/pack/core_restofworld/data/ttdb/props/ttdb_props.ttpf";

/// The prop every new one is built on: one part, one picture, no moving parts.
const PROPS: &str = "levels.rpf/levels/americas/props/building/am_fixtures.rpf";
const PROP: &str = "prop_am_aircon_int_02a";
/// Archives of the game the new ones are made after: one with maps and type files, one with collision.
const MAPS: &str = "levels.rpf/levels/americas/map/environment/island_01/tr_tropics/tr_kyl/ky_metadata.rpf";
const COLLISION: &str = "levels.rpf/levels/americas/map/environment/island_01/city/venetian_islands/vi_merged.rpf";

/// A ceiling lamp of the game, white, its origin at the ceiling. It lights 5 m around. Then its box, how far away it is
/// seen, and its type file. That one stays loaded, so the game doesn't wait for it before it fills a map: a lamp placed
/// under its own name can be missing until the map loads again. A map waits for a type file of ours, so the lamp gets a
/// second name in one.
const LAMP: &str = "prop_am_light_flush_bowl_04a";
const LAMP_BOX: Box3 = ([-0.25, -0.25, -0.15], [0.25, 0.25, 0.0]);
const LAMP_SEEN: f32 = 60.0;
const LAMP_TYPES: (&str, &str) = ("levels.rpf/levels/americas/props/lighting/am_lights_int_ceiling_metadata.rpf", "am_lights_int_ceiling.ztyp");

/// How far above a light of the mod its lamp's ceiling can be. In two real mods it is 0.03 to 0.45 m. The ceiling is any
/// part of the light's own model, so the housing of a street or wall lamp counts as one too.
const CEILING: f32 = 1.0;
/// The most lamps that are hung without being asked for, at the mod's lights and in its rooms.
const MOST_LAMPS: usize = 128;

/// The prop's texture parameters: colour, normal map, and the one for shine. All three are changed.
const DIFFUSE: u32 = 0xC8E8_C282;
const BUMP: u32 = 0x1E77_BF4C;
const SHINE: u32 = 0xC6F4_6E79;
/// A picture of the game with no shine: its two hashes.
const NO_SHINE: (u64, u32) = (0xC519_947B_DA59_7C29, 0xF160_81FC);
/// The flat normal map, a new picture.
const FLAT: &str = "vr_flat_n";
/// The colour of a part whose picture the mod does not have.
const GREY: [u8; 3] = [150, 150, 145];
/// Where a model's root points to its collision.
const INSIDE: usize = 0xC8;

/// The least distance a model is seen from, in metres.
const SEEN: f32 = 60.0;
/// Some mods write a distance of millions of metres, for always. No place in the game is further away than this.
const FURTHEST: f32 = 20_000.0;

/// How far past the models a mod's ground may reach before the command says so, in metres.
const FAR: f32 = 50.0;

/// A model may have this many square metres of floor with nothing under them. With more it counts as one you fall through
/// when they are over half of its floor.
const BARE: f32 = 20.0;
/// A map too large to look through gets its spot to go to from a square of this many metres, and so many are tried.
const PART: f32 = 100.0;
const PARTS: usize = 4;

/// The sizes the game's own pictures of props have.
const SIZES: [(u32, u32); 12] = [
    (1024, 1024), (512, 512), (1024, 512), (256, 256), (128, 128), (2048, 1024), (2048, 2048), (256, 128), (256, 512), (128, 256), (1024, 256), (128, 512),
];
/// The most pixels of a picture that is read.
const MOST_PIXELS: u64 = 8192 * 8192;

/// The most things a mod may place, and the most props they may become.
const MOST_PLACED: usize = 100_000;

/// The most models of a kind that is not converted yet that are named. `--json` has them all.
const MOST_NAMED: usize = 40;

/// The most collision files a map gets, and the most bytes of collision in them and in its props. An interior that is
/// placed many times has its own copy at each place.
const MOST_GROUND: (usize, u64) = (4096, 512 << 20);

/// Shaders whose picture is see-through or lies on another surface, for a file that does not say so itself (see
/// `shows_through`). A prop's picture is solid, so these would be black or flat panes.
const SEE_THROUGH: [&str; 35] = [
    "decal", "normal_decal", "spec_decal", "normal_spec_decal", "decal_dirt", "decal_normal_only", "normal_decal_pxm", "decal_glue", "decal_emissive_only",
    "decal_emissivenight_only", "decal_shadow_only", "mirror_decal", "mirror_default", "glass", "glass_env", "glass_pv", "glass_pv_env", "glass_spec",
    "glass_normal_spec_reflect", "glass_reflect", "glass_emissive", "glass_breakable", "alpha", "normal_alpha", "spec_alpha", "normal_spec_alpha", "reflect_alpha",
    "normal_reflect_alpha", "spec_reflect_alpha", "normal_spec_reflect_alpha", "emissive_alpha", "emissive_additive_alpha", "emissivenight_alpha", "cutout_fence", "water_fountain",
];

/// Whether a part with this shader is see-through, has holes or lies on another surface. None: when its picture does.
fn shows_through(s: &ydr::Shader) -> Option<bool> {
    match s.bucket {
        _ if SEE_THROUGH.iter().any(|n| joaat(n) == s.name) => Some(true),
        2 | 6 | 7 => Some(true),
        1 | 3 => None,
        _ => Some(false),
    }
}

/// What `gta5 addon-map` is asked.
pub struct Ask<'a> {
    pub folder: &'a Path,
    pub game: &'a Path,
    /// a folder with files of GTA V, for what the mod does not have
    pub gta5: Option<&'a Path>,
    pub name: &'a str,
    pub at: [f32; 3],
    pub from: Option<[f32; 3]>,
    pub turn: f32,
    /// folders and files of the mod to leave out, by name
    pub skip: &'a [String],
    /// where to hang a lamp of the game, in GTA VI. Without any, one hangs at each light of the mod that is under a ceiling,
    /// and more where its rooms are dark
    pub lamps: &'a [[f32; 3]],
    pub no_lamps: bool,
    /// keep the ground that is far from the models too
    pub whole_ground: bool,
    pub out: &'a Path,
}

/// What `addon` has to say about the map it made.
pub struct Added {
    pub refuse: Vec<Refuse>,
    /// a spot on its floor under the open sky, in whole metres
    pub go: Option<[f32; 3]>,
    pub lacks: Lacks,
}

/// What a map that was made lacks, for the window to say.
#[derive(Clone, Copy, Default)]
pub struct Lacks {
    /// whether collision of the mod is left out because it has no place
    pub lost: bool,
    /// square metres of ground that show nothing, when that is much
    pub unseen: Option<f32>,
    /// square metres of ground that got a plain surface, when that is much
    pub plain: Option<f32>,
}

/// Something wrong with a map that was made, for which the window does not take it.
#[derive(Debug)]
pub struct Refuse {
    pub why: Why,
    /// as in the notes
    pub text: String,
    /// its numbers, for `--json`
    more: serde_json::Value,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Why {
    /// a collision file does not convert
    Unreadable,
    /// no model is near a collision file
    NotNear,
    /// a collision file reaches far past the models
    TooFar,
    /// models have floors with no collision under them
    BareFloor,
    /// the floors could not be looked at
    NotChecked,
}

impl Refuse {
    fn json(&self) -> serde_json::Value {
        let why = match self.why {
            Why::Unreadable => "unreadable",
            Why::NotNear => "not_near",
            Why::TooFar => "too_far",
            Why::BareFloor => "bare_floor",
            Why::NotChecked => "not_checked",
        };
        let mut out = self.more.clone();
        out["why"] = why.into();
        out["text"] = self.text.as_str().into();
        out
    }
}

/// Close up, the maps place only models of GTA V.
#[derive(Debug)]
pub struct OnlyStock(String);

impl std::fmt::Display for OnlyStock {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for OnlyStock {}

#[cfg(test)]
pub(crate) fn only_stock() -> anyhow::Error {
    OnlyStock("the maps place nothing that can be built".into()).into()
}

/// What was left out, by why, and how many.
type Left = BTreeMap<String, usize>;

/// The files of a mod by their names' joaat. The first of a name counts.
#[derive(Default)]
struct Mod {
    models: BTreeMap<u32, (String, PathBuf)>,
    collision: BTreeMap<String, PathBuf>,
    textures: Vec<(u32, PathBuf)>,
    /// the `.ytd` files that one goes on in, nearest first, where GTA V's files say so
    lines: HashMap<u32, Vec<u32>>,
    /// the collision that GTA V's `.ytyp` files name for a model of the mod, when no `.ytyp` of the mod has it
    physics: HashMap<u32, u32>,
    /// models of a kind that is not converted yet, `.ydd`, and the file each is in
    others: HashMap<u32, String>,
    maps: Vec<Map>,
    types: HashMap<u32, Archetype>,
    /// files that do not read, with why
    broken: Vec<(String, String)>,
    /// the collision files that `--skip` leaves out
    skipped: Vec<String>,
    counts: [usize; 6],
}

impl Mod {
    fn read(folder: &Path, skip: &[String]) -> Result<Mod> {
        let mut files = modpack::files(folder).with_context(|| folder.display().to_string())?;
        files.sort();
        let mut skipped = Vec::new();
        for s in skip.iter().map(|s| s.to_lowercase()) {
            let n = files.len();
            files.retain(|(rel, _)| {
                let low = rel.to_lowercase();
                let out = low.split('/').any(|p| p == s);
                if out && low.ends_with(".ybn") {
                    skipped.push(low.rsplit('/').next().unwrap_or(&low).to_string());
                }
                !out
            });
            ensure!(files.len() < n, "--skip {s}: {} has no folder or file of that name", folder.display());
        }
        let mut m = Mod { skipped, ..Mod::default() };
        let mut packed = 0;
        let mut breakable = Vec::new();
        for (rel, path) in files {
            let low = rel.to_lowercase();
            let Some((stem, ext)) = low.rsplit('/').next().and_then(|n| n.rsplit_once('.')) else { continue };
            let hash = joaat(stem);
            let kind = match ext {
                "ydr" => {
                    m.models.entry(hash).or_insert((stem.to_string(), path));
                    0
                }
                "ybn" => {
                    m.collision.entry(stem.to_string()).or_insert(path);
                    1
                }
                "ytd" => {
                    if !m.textures.iter().any(|t| t.0 == hash) {
                        m.textures.push((hash, path));
                    }
                    4
                }
                "yft" => {
                    breakable.push((hash, (stem.to_string(), path)));
                    continue;
                }
                "ydd" => {
                    m.others.entry(hash).or_insert(format!("{stem}.{ext}"));
                    continue;
                }
                "ymap" | "ytyp" => {
                    match std::fs::read(&path).map_err(Into::into).and_then(|b| ymap::read(&b)) {
                        Ok(ymap::File::Map(x)) => m.maps.push(x),
                        Ok(ymap::File::Types(t)) => t.archetypes.into_iter().for_each(|a| {
                            m.types.entry(a.name).or_insert(a);
                        }),
                        Err(e) => m.broken.push((rel.clone(), format!("{e:#}"))),
                    }
                    if ext == "ymap" { 2 } else { 3 }
                }
                "rpf" | "oiv" => {
                    packed += 1;
                    continue;
                }
                _ => continue,
            };
            m.counts[kind] += 1;
        }
        // a .ydr of the same name counts before it
        for (hash, x) in breakable {
            if let std::collections::btree_map::Entry::Vacant(e) = m.models.entry(hash) {
                e.insert(x);
                m.counts[5] += 1;
            }
        }
        if m.maps.is_empty() {
            let why = match (m.broken.first(), packed) {
                (Some((f, e)), _) => format!("no map file of it reads: {f}: {e}"),
                (None, 0) => "it has no .ymap file, which says where the models stand".to_string(),
                (None, _) => "it has no .ymap file. Take the files out of its .rpf or .oiv first, and give that folder".to_string(),
            };
            bail!("{}: {why}", folder.display());
        }
        Ok(m)
    }

    /// Takes what the maps use and the mod does not have from GTA V's files. Gives the files it took, and what to say about
    /// those it could not choose between. What the mod has itself stays the mod's.
    fn fill(&mut self, stock: &Files) -> Result<(Vec<PathBuf>, Vec<String>)> {
        let (mut taken, mut clash, mut unread, mut unclear) = (Vec::new(), BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        let mut find = |name: u32, kind: &'static str| match stock.find(name, kind) {
            Ok(p) => p.map(Path::to_path_buf),
            Err(e) => {
                let l = if e.is::<std::io::Error>() { &mut unread } else { &mut clash };
                l.insert(format!("{e:#}"));
                None
            }
        };
        // two `.ytyp` files that differ, and on which models
        let mut twice: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut solid: HashSet<u32> = self.collision.keys().map(|s| joaat(s)).collect();
        let mut todo: Vec<u32> = self.maps.iter().flat_map(|x| &x.entities).filter(|e| full(e)).map(|e| e.archetype).collect();
        // the parts of interiors that are on somewhere
        let on: HashSet<u32> = self.maps.iter().flat_map(|x| &x.entities).filter_map(|e| e.interior.as_ref()).flatten().copied().collect();
        // the models of the mod itself, before any of GTA V's
        let own: HashSet<u32> = self.models.keys().chain(self.others.keys()).copied().collect();
        let mut seen = HashSet::new();
        while let Some(name) = todo.pop() {
            if !seen.insert(name) {
                continue;
            }
            // the `.ytyp` it is in, when that is GTA V's, and the `.ytd` and `.ybn` that names
            let (mut from, mut theirs) = (None, (0, 0));
            if let Entry::Vacant(place) = self.types.entry(name) {
                match stock.archetype(name) {
                    // GTA V's could name other files or say it is only there at night, so of a model of the mod it only gives the pictures and collision
                    Ok(Some((a, _))) if own.contains(&name) => theirs = (a.textures, a.physics),
                    Ok(Some((a, path))) => {
                        place.insert(a.clone());
                        from = Some(path.to_path_buf());
                    }
                    Ok(None) => {}
                    Err(e) => twice.entry(format!("{e:#}")).or_default().push(format!("0x{name:08X}")),
                }
            }
            let a = self.types.get(&name);
            if a.is_some_and(|a| a.hours.is_some()) {
                continue;
            }
            if let Some(i) = a.and_then(|a| a.interior.as_ref()) {
                todo.extend(i.entities.iter().chain(i.sets.iter().filter(|s| on.contains(&s.0)).flat_map(|s| s.1.iter().map(|x| &x.1))).filter(|e| full(e)).map(|e| e.archetype));
            }
            let (interior, drawables, physics) = a.map_or((false, 0, theirs.1), |a| (a.interior.is_some(), a.drawables, a.physics));
            // a .ytyp says when a model can break, and then it is the .yft that is shown
            let kinds = if a.is_some_and(|a| a.asset_kind == 1) { ["yft", "ydr"] } else { ["ydr", "yft"] };
            // without a .ytyp, the .ytd most likely has the model's name
            let textures = a.map_or(name, |a| a.textures);
            let model = self.shows(name);
            // the mod's own model can be in a .ydd
            let has = self.models.contains_key(&model) || self.others.contains_key(&model) || drawables != 0 && self.others.contains_key(&drawables);
            if !interior && !has {
                if let Some(p) = kinds.into_iter().find_map(|k| find(model, k)) {
                    self.models.insert(model, (low_stem(&p), p.clone()));
                    taken.push(p);
                } else if let Some(p) = stock.first(drawables, "ydd").filter(|_| drawables != 0) {
                    self.others.insert(model, p.file_name().map_or(String::new(), |n| n.to_string_lossy().to_lowercase()));
                }
            }
            if !interior && !self.models.contains_key(&model) {
                continue;
            }
            taken.extend(from);
            if theirs.1 != 0 {
                self.physics.insert(model, theirs.1);
            }
            // an interior's collision can have the interior's name
            for h in [physics, if interior { name } else { 0 }] {
                if h != 0 && !solid.contains(&h) {
                    if let Some(p) = find(h, "ybn") {
                        solid.insert(h);
                        self.collision.insert(low_stem(&p), p.clone());
                        taken.push(p);
                    }
                }
            }
            if interior {
                continue;
            }
            for first in [textures, theirs.0].into_iter().filter(|t| *t != 0) {
                for t in stock.line(first) {
                    if self.lines.get(&textures).is_some_and(|l| l.contains(&t)) {
                        continue;
                    }
                    self.lines.entry(textures).or_default().push(t);
                    if self.textures.iter().any(|x| x.0 == t) {
                        continue;
                    }
                    // most models need nothing of the ones further on, so two that differ there are no reason to stop
                    let p = if t == first {
                        find(t, "ytd")
                    } else {
                        stock.find(t, "ytd").unwrap_or_else(|e| {
                            unclear.insert(if e.is::<std::io::Error>() {
                                format!("a picture file of the --gta5 folder does not read, so it is not used: {e:#}")
                            } else {
                                format!("the --gta5 folder has pictures that don't agree, so none of them are used: {e:#}. Keep the one your game uses and move the other out")
                            });
                            None
                        }).map(Path::to_path_buf)
                    };
                    if let Some(p) = p {
                        self.textures.push((t, p.clone()));
                        taken.push(p);
                    }
                }
            }
        }
        let unread: Vec<String> = unread.into_iter().collect();
        ensure!(unread.is_empty(), "these files of the --gta5 folder do not read: {}", some(&unread));
        clash.extend(twice.into_iter().map(|(two, models)| format!("{two} (on {})", some(&models))));
        let clash: Vec<String> = clash.into_iter().collect();
        ensure!(clash.is_empty(), "the --gta5 folder has files that don't agree: {}. Keep the one your game uses, which is the one from the newest update, and move the other out", some(&clash));
        taken.sort();
        taken.dedup();
        Ok((taken, unclear.into_iter().collect()))
    }

    /// The model file an archetype shows.
    fn shows(&self, archetype: u32) -> u32 {
        self.types.get(&archetype).map_or(archetype, |a| if a.asset != 0 { a.asset } else { archetype })
    }
}

/// Stops when one of the folders is in the other, or they are the same: GTA V's files would then count as the mod's own,
/// and nothing would say that the map has them in it.
fn keep_apart(folder: &Path, gta5: &Path) -> Result<()> {
    let (a, b) = match (folder.canonicalize(), gta5.canonicalize()) {
        (Ok(a), Ok(b)) => (a, b),
        _ => (std::path::absolute(folder)?, std::path::absolute(gta5)?),
    };
    ensure!(!a.starts_with(&b) && !b.starts_with(&a), "the mod's folder {} and the --gta5 folder {} are the same, or one is inside the other. Give GTA V's files a folder of their own, outside the mod's", folder.display(), gta5.display());
    Ok(())
}

/// The name of a file without its ending, in lower case.
fn low_stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Whether an entity is a full model, and not a stand-in for one that is far away.
fn full(e: &Entity) -> bool {
    matches!(e.level, 0 | 5)
}

/// A model of the mod at its place in GTA V, its rotation the way a map stores it.
struct Stand {
    model: u32,
    archetype: u32,
    position: [f32; 3],
    rotation: [f32; 4],
    scale: [f32; 2],
    lod: f32,
}

/// An interior at its place: its archetype, where it is, and how far it is turned, in degrees.
struct Room {
    archetype: u32,
    position: [f32; 3],
    yaw: f32,
}

fn back(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

/// The turn `b`, then `a`.
fn after(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let ([x, y, z, w], [p, q, r, s]) = (a.map(f64::from), b.map(f64::from));
    place::unit([w * p + x * s + y * r - z * q, w * q - x * r + y * s + z * p, w * r + x * q - y * p + z * s, w * s - x * p - y * q - z * r])
}

/// All that the mod's maps place, the things in its interiors too, and the interiors. Then GTA V's models that are not in
/// the mod, and the files of the ones that are not converted yet, with how often each is placed.
fn stands(m: &Mod, left: &mut Left) -> Result<(Vec<Stand>, Vec<Room>, BTreeSet<u32>, BTreeMap<String, usize>)> {
    let (mut out, mut rooms, mut later) = (Vec::new(), Vec::new(), BTreeMap::new());
    let mut foreign = BTreeMap::<u32, usize>::new();
    let mut add = |e: &Entity, position: [f32; 3], rotation: [f32; 4], least: f32, left: &mut Left| {
        let mut no = |why: &str| *left.entry(why.to_string()).or_default() += 1;
        if !full(e) {
            return no("stand-ins for models that are far away");
        }
        let archetype = m.types.get(&e.archetype);
        if archetype.is_some_and(|a| a.hours.is_some()) {
            return no("models only there at some hours");
        }
        let model = m.shows(e.archetype);
        if !m.models.contains_key(&model) {
            let file = m.others.get(&model).or_else(|| m.others.get(&archetype?.drawables));
            if file.is_some() || archetype.is_some_and(|a| a.asset_kind == 3) {
                *later.entry(file.cloned().unwrap_or_else(|| format!("0x{model:08X}"))).or_default() += 1;
                return no("models in a .ydd, which this command does not convert yet");
            }
            return *foreign.entry(e.archetype).or_default() += 1;
        }
        if !position.iter().chain(&rotation).chain(&e.scale).all(|v| v.is_finite() && v.abs() < 1e6) {
            return no("things whose place is not a number");
        }
        out.push(Stand { model, archetype: e.archetype, position, rotation, scale: e.scale, lod: [e.lod, least, SEEN].into_iter().fold(0.0, f32::max).min(FURTHEST) });
    };
    // an interior is stored once and placed many times, so a small file can ask for more than fits in memory
    let mut asked = 0usize;
    let mut more = |n: usize| {
        asked += n;
        ensure!(asked <= MOST_PLACED, TooLarge(format!("the maps place more than {MOST_PLACED} things: leave some out with --skip")));
        Ok(())
    };
    for e in m.maps.iter().flat_map(|x| &x.entities) {
        more(1)?;
        let Some((a, i)) = m.types.get(&e.archetype).and_then(|a| Some((a, a.interior.as_ref()?))) else {
            add(e, e.position, place::unit(e.rotation.map(f64::from)), 0.0, left);
            continue;
        };
        // an interior stores its own turn as it is, and what is in it the other way round
        let q = place::unit(e.rotation.map(f64::from));
        let on: HashSet<u32> = e.interior.iter().flatten().copied().collect();
        let on = |set: u32| on.contains(&set);
        more(i.entities.len() + i.sets.len() + i.sets.iter().map(|s| s.1.len()).sum::<usize>())?;
        for c in i.entities.iter().chain(i.sets.iter().filter(|s| on(s.0)).flat_map(|s| s.1.iter().map(|x| &x.1))) {
            let v = place::turned(back(q), c.position);
            let p = std::array::from_fn(|k| e.position[k] + v[k]);
            add(c, p, after(place::unit(c.rotation.map(f64::from)), back(q)), a.lod, left);
        }
        if let n @ 1.. = i.sets.iter().filter(|s| !on(s.0)).map(|s| s.1.len()).sum::<usize>() {
            *left.entry("things in parts of an interior that are off at the start".into()).or_default() += n;
        }
        let [x, y, z, w] = q.map(f64::from);
        let yaw = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z)).to_degrees() as f32;
        rooms.push(Room { archetype: a.name, position: e.position, yaw });
    }
    if !foreign.is_empty() {
        *left.entry(format!("things of {} models that are GTA V's own and not in the mod", foreign.len())).or_default() += foreign.values().sum::<usize>();
    }
    Ok((out, rooms, foreign.keys().map(|&a| m.shows(a)).collect(), later))
}

/// The archetypes that the mod's maps place, those of its interiors too.
fn placed(m: &Mod) -> HashSet<u32> {
    let outside = || m.maps.iter().flat_map(|x| &x.entities).map(|e| e.archetype);
    let mut placed: HashSet<u32> = outside().collect();
    for i in outside().collect::<HashSet<u32>>().iter().filter_map(|a| m.types.get(a)?.interior.as_ref()) {
        placed.extend(i.entities.iter().chain(i.sets.iter().flat_map(|s| s.1.iter().map(|x| &x.1))).map(|e| e.archetype));
    }
    placed
}

/// The models of the mod that no map of it places.
fn idle(m: &Mod) -> Vec<&str> {
    let shown: HashSet<u32> = placed(m).iter().map(|&a| m.shows(a)).collect();
    // hi@x is x once more, for close by, and so is x_hi
    let again = |stem: &str| stem.strip_prefix("hi@").or_else(|| stem.strip_suffix("_hi")).is_some_and(|s| m.models.contains_key(&joaat(s)));
    m.models.iter().filter(|(h, (stem, _))| !shown.contains(*h) && !again(stem)).map(|(_, x)| x.0.as_str()).collect()
}

const STOCK: &str = "GTA V's own models that it places, by the joaat of their names";

const EXPORT: &str = "Export them from your own GTA V into a folder and give that with --gta5";

/// The files that are not converted yet, the one that is placed most first.
fn later_note(later: &BTreeMap<String, usize>) -> Option<String> {
    let mut l: Vec<_> = later.iter().collect();
    l.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    let l: Vec<String> = l.into_iter().map(|(f, n)| format!("{f} ({n})")).collect();
    (!l.is_empty()).then(|| format!("models in a .ydd that are left out, and how often the maps place each: {}", first(&l, MOST_NAMED)))
}

/// The first eight of `l`, and how many more there are.
fn some(l: &[String]) -> String {
    first(l, 8)
}

/// The first `n` of `l`, and how many more there are.
fn first(l: &[String], n: usize) -> String {
    let more = l.len().saturating_sub(n);
    format!("{}{}", l[..l.len() - more].join(", "), if more > 0 { format!(" and {more} more") } else { String::new() })
}

/// Where a picture comes from: the model's own dictionary, or the number of a `.ytd`.
type Source = std::result::Result<usize, u32>;

/// The pictures of the mod that its models name.
struct Pictures {
    /// how many of the `.ytd` files are the mod's own. They come before GTA V's
    mods: usize,
    /// by the lower-case name: each `.ytd` that has it, and the texture
    stored: HashMap<String, Vec<(usize, Texture)>>,
    /// the name of the PNG made of each, None for one that does not decode
    made: HashMap<(Source, String), Option<(String, bool)>>,
    files: BTreeMap<String, Vec<u8>>,
    /// the names of those that solid parts of the models need and the mod does not have
    lacking: BTreeSet<String>,
}

impl Pictures {
    /// The name of the picture `texture`, and whether it has holes, of the model `model`, whose own dictionary is `own`. `prefer` is the joaat of
    /// the `.ytd` its archetype names, which is looked at first. When the picture isn't there or in one that goes on from it, any `.ytd` of the mod
    /// will do, because a mod often has no `.ytyp`. One of GTA V's won't: that is there for another model, and its picture can be another one.
    fn get(&mut self, set: &str, m: &Mod, model: u32, own: &[Texture], prefer: u32, texture: &str) -> Option<(String, bool)> {
        let low = texture.to_lowercase();
        let (source, t) = match own.iter().find(|t| t.name.to_lowercase() == low) {
            Some(t) => (Err(model), t),
            None => {
                let l = self.stored.get(&low)?;
                let from = |of: u32| l.iter().find(|(i, _)| m.textures[*i].0 == of);
                let (i, t) = from(prefer).or_else(|| m.lines.get(&prefer)?.iter().find_map(|t| from(*t))).or(l.first().filter(|(i, _)| *i < self.mods))?;
                (Ok(*i), t)
            }
        };
        let key = (source, low);
        if let Some(n) = self.made.get(&key) {
            return n.clone();
        }
        let name = format!("{set}_t{}_d", self.files.len() + 1);
        let name = picture(t).ok().map(|(png, holes)| {
            self.files.insert(name.clone(), png);
            (name, holes)
        });
        self.made.insert(key, name.clone());
        name
    }

    /// The picture a part gets, or why the part is left out. `got` is what `get` found for `texture`, and `through` what the part's shader says.
    /// A solid part without its picture is plain grey: a wall of GTA V's own pictures is better grey than a hole.
    fn choose(&mut self, set: &str, got: Option<(String, bool)>, through: Option<bool>, texture: &str) -> Result<std::result::Result<String, &'static str>> {
        Ok(match (got, through) {
            (_, Some(true)) | (Some((_, true)), None) => Err("of glass, decals and other see-through parts"),
            (Some((name, _)), _) => Ok(name),
            (None, None) => Err("whose picture is not in the mod, or does not decode"),
            (None, Some(false)) => {
                self.lacking.insert(texture.to_lowercase());
                Ok(self.plain(set)?)
            }
        })
    }

    /// The name of the plain grey picture.
    fn plain(&mut self, set: &str) -> Result<String> {
        let name = format!("{set}_plain_d");
        if !self.files.contains_key(&name) {
            self.files.insert(name.clone(), rgb_png(128, 128, &GREY.repeat(128 * 128))?);
        }
        Ok(name)
    }
}

/// The smallest size of the game's own that holds `w` x `h`; both are at most 2048.
fn fit(w: u32, h: u32) -> (u32, u32) {
    SIZES.into_iter().filter(|s| s.0 >= w && s.1 >= h).min_by_key(|s| s.0 * s.1).unwrap_or((2048, 2048))
}

/// `img` as RGB of 8 bits each, at `w` x `h`, going over its edges as a repeated picture does.
fn resized(img: &Image, w: u32, h: u32) -> Vec<u8> {
    let (iw, ih) = (img.width as usize, img.height as usize);
    let at = |x: usize, y: usize| -> [f32; 3] {
        let i = y * iw + x;
        match img.kind {
            Px::Rgba8 => [0, 1, 2].map(|c| img.px[4 * i + c] as f32),
            Px::Grey16 => [img.px[2 * i + 1] as f32; 3],
            Px::Rgba16 => [0, 1, 2].map(|c| img.px[8 * i + 2 * c + 1] as f32),
        }
    };
    // the two pixels a point lies between, and how far it is from the first
    let step = |n: u32, of: usize, to: u32| {
        let p = (n as f32 + 0.5) * of as f32 / to as f32 - 0.5;
        let a = p.floor();
        ((a as i64).rem_euclid(of as i64) as usize, (a as i64 + 1).rem_euclid(of as i64) as usize, p - a)
    };
    let across: Vec<_> = (0..w).map(|x| step(x, iw, w)).collect();
    let mut out = Vec::with_capacity(3 * w as usize * h as usize);
    for y in 0..h {
        let (y0, y1, fy) = step(y, ih, h);
        for &(x0, x1, fx) in &across {
            let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
            out.extend((0..3).map(|k| ((a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy).round() as u8));
        }
    }
    out
}

/// Whether more than one pixel in a hundred of `img` is more see-through than solid.
fn holes(img: &Image) -> bool {
    let px = img.px.chunks_exact(4);
    matches!(img.kind, Px::Rgba8) && px.clone().filter(|p| p[3] < 128).count() * 100 > px.len()
}

fn rgb_png(w: u32, h: u32, px: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()?.write_image_data(px)?;
    Ok(out)
}

/// A texture as the PNG of a prop's picture: solid, and in one of the game's sizes. Also whether it had holes.
fn picture(t: &Texture) -> Result<(Vec<u8>, bool)> {
    ensure!(t.width > 0 && t.height > 0 && t.width as u64 * t.height as u64 <= MOST_PIXELS, "{} x {} pixels", t.width, t.height);
    let mut img = texture::pixels(t, &texture::level0(t)?)?;
    while img.width > 2048 || img.height > 2048 {
        img = texture::half(&img, false);
    }
    let (w, h) = fit(img.width, img.height);
    Ok((rgb_png(w, h, &resized(&img, w, h))?, holes(&img)))
}

/// One part of a model as a prop of its own.
struct Piece {
    name: String,
    picture: String,
    blocks: Vec<u8>,
    virt: usize,
    /// where its zero point is in the model
    offset: [f32; 3],
    /// from its own zero point
    bounds: Box3,
    centre: [f32; 3],
    radius: f32,
    /// the bytes the model's collision takes, when it is in this one
    solid: Option<u64>,
    /// what it shows, in the model
    faces: Vec<Face>,
}

/// Where the collision that goes into a model comes from.
#[derive(Debug, PartialEq)]
enum Solid<'a> {
    /// the model file itself
    Model,
    /// the `.ybn` that an archetype names: its name and path
    File(&'a str, &'a Path),
    /// the model file has some, but its archetypes say that the model has none
    Unused,
    None,
}

/// The collision of a model that `types` show, None for a thing placed without an archetype. One model can have more
/// than one archetype, and the props of it are the same for all, so any of them is enough. `inside` says that the model
/// file has some.
fn solid_of<'a>(m: &'a Mod, types: &[Option<&Archetype>], inside: bool) -> Solid<'a> {
    if inside && types.iter().any(|a| a.is_none_or(|a| a.physics != 0 && (a.physics == a.name || a.physics == a.asset))) {
        return Solid::Model;
    }
    let named: HashSet<u32> = types.iter().flatten().map(|a| a.physics).collect();
    match m.collision.iter().find(|(s, _)| named.contains(&joaat(s))) {
        Some((stem, path)) => Solid::File(stem, path),
        // GTA V's own props name a group there that has no file of its own, as in prop_roadcone for all the cones
        None if inside && named.iter().any(|n| *n != 0) => Solid::Model,
        None if inside => Solid::Unused,
        None => Solid::None,
    }
}

/// The same for `model`, which can also have the collision that GTA V has for it. A `.yft` stands on what is inside it,
/// and its archetypes don't say so.
fn solid_for<'a>(m: &'a Mod, model: u32, types: &[Option<&Archetype>], inside: bool) -> Solid<'a> {
    if inside && m.models.get(&model).is_some_and(|x| x.1.extension().is_some_and(|e| e.eq_ignore_ascii_case("yft"))) {
        return Solid::Model;
    }
    match solid_of(m, types, inside) {
        Solid::None => match m.collision.iter().find(|(s, _)| m.physics.get(&model) == Some(&joaat(s))) {
            Some((stem, path)) => Solid::File(stem, path),
            None => Solid::None,
        },
        solid => solid,
    }
}

/// The collision in `made`, a file of GTA VI.
fn ground_of(made: &[u8]) -> Result<Vec<bound::Mesh>> {
    let (virt, blocks) = modpack::resource_file(made.to_vec());
    bound::meshes(&blocks, virt.unwrap_or(blocks.len() as u64) as usize)
}

/// The box around some collision.
fn ground_box(ground: &[bound::Mesh]) -> Box3 {
    ground.iter().flat_map(|x| &x.positions).fold(place::NOTHING, |b, p| place::join(b, (*p, *p)))
}

/// How far two boxes are from each other along the axis where that is most, 0 when they touch.
fn apart(a: Box3, b: Box3) -> f32 {
    (0..3).map(|k| (a.0[k] - b.1[k]).max(b.0[k] - a.1[k])).fold(0.0, f32::max)
}

/// Stops before more collision is made than fits in memory. `files` has the bytes of each file, once for each place: first
/// of the mod's own files, then of the made ones. `in_props` is what the collision inside the props takes.
fn not_too_much(files: impl Iterator<Item = u64>, in_props: u64) -> Result<()> {
    let (n, bytes) = files.fold((0, in_props), |(n, b), s| (n + 1, b.saturating_add(s)));
    let (most, room) = MOST_GROUND;
    ensure!(n <= most, TooLarge(format!("the map would get {n} collision files, and {most} is the most: leave some out with --skip")));
    ensure!(bytes <= room, TooLarge(format!("the map would get more than {} MB of collision, which is the most: leave some out with --skip", room >> 20)));
    Ok(())
}

/// Where the point `p` of a model is in GTA V, when it stands at `s`.
fn there(s: &Stand, p: [f32; 3]) -> [f32; 3] {
    let v = place::turned(s.rotation, [p[0] * s.scale[0], p[1] * s.scale[0], p[2] * s.scale[1]]);
    std::array::from_fn(|k| s.position[k] + v[k])
}

/// Where it lands in GTA VI.
fn put(s: &Stand, spot: &Spot, p: [f32; 3]) -> [f32; 3] {
    spot.point(there(s, p))
}

fn plus(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| a[k] + b[k])
}

/// The triangles of a part of a model.
fn faces(g: &Geometry) -> impl Iterator<Item = Face> + '_ {
    let corner = move |i: u32| g.positions.get(i as usize).copied().filter(|p| p.iter().all(|c| c.is_finite()));
    g.indices.chunks_exact(3).filter_map(move |t| Some([corner(t[0])?, corner(t[1])?, corner(t[2])?]))
}

/// The floors of a model at all its places.
struct Floor {
    model: String,
    /// their square metres, how many of those have nothing under them, and how many have nothing close under them
    size: [f32; 3],
}

/// Gives `see` what you can stand on: the collision `held` of the map, and what is in the props.
fn stood_on(stands: &[Stand], spot: &Spot, props: &BTreeMap<u32, Vec<Piece>>, held: &[Face], mut see: impl FnMut(&Face) -> Result<()>) -> Result<()> {
    held.iter().try_for_each(&mut see)?;
    for (model, l) in props {
        for p in l.iter().filter(|p| p.solid.is_some()) {
            let at = R { d: &p.blocks, virt: p.virt }.ptr(INSIDE)?.context("its collision is gone")?;
            let own = bound::meshes_at(&p.blocks, p.virt, at)?;
            for s in stands.iter().filter(|s| s.model == *model) {
                let there = own.iter().map(|o| bound::Mesh {
                    positions: o.positions.iter().map(|v| put(s, spot, plus(*v, p.offset))).collect(),
                    triangles: Vec::new(),
                    prims: o.prims.iter().map(|q| bound::Prim { radius: q.radius * s.scale[0].abs(), ..*q }).collect(),
                });
                tops(&there.collect::<Vec<_>>()).iter().try_for_each(&mut see)?;
            }
        }
    }
    Ok(())
}

/// The floors that `props` show, over the collision `held` of the map and what is in the props.
fn floors(m: &Mod, stands: &[Stand], spot: &Spot, props: &BTreeMap<u32, Vec<Piece>>, held: &[Face]) -> Result<Vec<Floor>> {
    let mut ground = Ground::default();
    stood_on(stands, spot, props, held, |f| ground.add(f))?;
    let (mut out, mut of, mut shown) = (Vec::new(), Vec::new(), Vec::new());
    for (model, l) in props.iter().filter(|x| !x.1.is_empty()) {
        for s in stands.iter().filter(|s| s.model == *model) {
            of.push(out.len());
            shown.push(l.iter().flat_map(|p| &p.faces).map(move |f| f.map(|v| put(s, spot, v))));
        }
        out.push(Floor { model: m.models[model].0.clone(), size: [0.0; 3] });
    }
    for (i, size) in of.into_iter().zip(ground.under(shown)?) {
        out[i].size = plus(out[i].size, size);
    }
    Ok(out)
}

/// The map as the rooms are looked for in. `unseen` is what is left out of the props, such as glass.
fn shape(stands: &[Stand], spot: &Spot, props: &BTreeMap<u32, Vec<Piece>>, unseen: &HashMap<u32, Vec<Face>>, held: &[Face], around: Box3) -> Result<Shape> {
    fill(Shape::new(around), stands, spot, props, unseen, held)
}

fn fill(mut out: Shape, stands: &[Stand], spot: &Spot, props: &BTreeMap<u32, Vec<Piece>>, unseen: &HashMap<u32, Vec<Face>>, held: &[Face]) -> Result<Shape> {
    stood_on(stands, spot, props, held, |f| out.hold(f))?;
    for s in stands {
        for f in props.get(&s.model).into_iter().flatten().flat_map(|p| &p.faces) {
            out.show(&f.map(|v| put(s, spot, v)), false)?;
        }
        for f in unseen.get(&s.model).into_iter().flatten() {
            out.show(&f.map(|v| put(s, spot, v)), true)?;
        }
    }
    Ok(out)
}

/// A spot on the floor of a map that is too large to look through: the parts of it that show the most are tried on their own.
fn go_in_part(stands: &[Stand], spot: &Spot, props: &BTreeMap<u32, Vec<Piece>>, unseen: &HashMap<u32, Vec<Face>>, held: &[Face], around: Box3) -> Option<[f32; 3]> {
    let mut parts: HashMap<[i32; 2], usize> = HashMap::new();
    for s in stands {
        for f in props.get(&s.model).into_iter().flatten().flat_map(|p| &p.faces) {
            let p = put(s, spot, f[0]);
            *parts.entry([p[0], p[1]].map(|v| (v / PART).floor() as i32)).or_default() += 1;
        }
    }
    let mut l: Vec<_> = parts.into_iter().map(|(c, n)| (std::cmp::Reverse(n), c)).collect();
    l.sort_unstable();
    l.iter().take(PARTS).find_map(|(_, c)| {
        let [x, y] = c.map(|v| v as f32 * PART);
        let part = Shape::part(([x, y, around.0[2]], [x + PART, y + PART, around.1[2]]));
        fill(part, stands, spot, props, unseen, held).ok()?.rooms().go()
    })
}

/// Whether so much of the ground shows nothing that a player sees it: 20 square metres, and a twentieth of it.
fn much([all, none]: [f32; 2]) -> bool {
    none >= 20.0 && none >= all * 0.05
}

/// What to say about the floors: those you fall through, and those with a gap.
fn gaps(floors: &[Floor]) -> (Option<Refuse>, Option<String>) {
    let (falls, rest): (Vec<_>, Vec<_>) = floors.iter().filter(|f| f.size[1] >= 1.0).partition(|f| f.size[1] > BARE && f.size[1] * 2.0 > f.size[0]);
    let say = |l: &[&Floor]| some(&l.iter().map(|f| format!("{} ({:.0} of {:.0} square metres)", f.model, f.size[1], f.size[0])).collect::<Vec<_>>());
    let refuse = (!falls.is_empty()).then(|| Refuse {
        why: Why::BareFloor,
        text: format!("the mod has no collision under the floors of these models, so you can fall through them: {}", say(&falls)),
        more: serde_json::json!({ "models": falls.iter().map(|f| {
            let mut one = floor_sizes(f.size);
            one["name"] = f.model.as_str().into();
            one
        }).collect::<Vec<_>>() }),
    });
    (refuse, (!rest.is_empty()).then(|| format!("some floor or roof has no collision right under it: {}", say(&rest))))
}

/// Square metres of floor for `--json`.
fn floor_sizes([all, bare, close]: [f32; 3]) -> serde_json::Value {
    serde_json::json!({ "all": all, "bare": bare, "bare_30cm": close })
}

/// Points the prop's three texture parameters at its own pictures.
fn paint(blocks: &mut [u8], virt: usize, picture: &str) -> Result<()> {
    let mut spots = Vec::new();
    {
        let r = R { d: blocks, virt };
        let ptr = |o: usize| r.ptr(o)?.with_context(|| format!("no pointer at 0x{o:X}"));
        let shader = ptr(ptr(ptr(0x10)? + 0x10)?)?;
        let (names, values) = (ptr(shader + 0x20)?, ptr(shader + 0x10)?);
        let found = (0..r.u8(names + 1)? as usize).map(|i| Ok((r.u32(names + 8 + 8 * i)?, values + 8 * i))).collect::<Result<Vec<_>>>()?;
        for (slot, long, short) in [(DIFFUSE, name64(picture), joaat(picture)), (BUMP, name64(FLAT), joaat(FLAT)), (SHINE, NO_SHINE.0, NO_SHINE.1)] {
            let value = found.iter().find(|f| f.0 == slot).with_context(|| format!("it has no texture parameter 0x{slot:08X}"))?.1;
            let record = ptr(ptr(value)? + 0x30)?;
            ensure!(record >= 8 && record + 16 <= r.d.len() && !spots.iter().any(|s: &(usize, u64, u32)| s.0 == record), "its texture parameters are of another make");
            spots.push((record, long, short));
        }
    }
    for (o, long, short) in spots {
        blocks[o + 8..o + 16].copy_from_slice(&long.to_le_bytes());
        blocks[o - 8..o - 4].copy_from_slice(&short.to_le_bytes());
    }
    Ok(())
}

/// The box around a mesh, the middle of it, and how far its corners are from there.
fn around(mesh: &Mesh) -> (Box3, [f32; 3], f32) {
    let b = mesh.vertices.iter().map(|v| v.position.map(|c| c as f32)).fold(place::NOTHING, |b, p| place::join(b, (p, p)));
    let c: [f32; 3] = std::array::from_fn(|k| (b.0[k] + b.1[k]) / 2.0);
    let far = |p: [f64; 3]| (0..3).map(|k| (p[k] - c[k] as f64).powi(2)).sum::<f64>().sqrt() as f32;
    (b, c, mesh.vertices.iter().map(|v| far(v.position)).fold(0.0, f32::max))
}

/// Gives a prop its picture and the box of `mesh`, and takes the stock collision out. Gives what `around` does.
fn finish(blocks: &mut [u8], virt: usize, picture: &str, mesh: &Mesh) -> Result<(Box3, [f32; 3], f32)> {
    paint(blocks, virt, picture).with_context(|| format!("{PROP} of the game"))?;
    let (bounds, centre, radius) = around(mesh);
    for (o, f) in [(0x20, [centre[0], centre[1], centre[2], radius]), (0x30, [bounds.0[0], bounds.0[1], bounds.0[2], 0.0]), (0x40, [bounds.1[0], bounds.1[1], bounds.1[2], 0.0])] {
        // the fourth number of the box's corners stays as it was
        let n = if o == 0x20 { 4 } else { 3 };
        blocks[o..o + 4 * n].copy_from_slice(&f[..n].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    }
    blocks[INSIDE..INSIDE + 8].fill(0);
    Ok((bounds, centre, radius))
}

/// The name of a model's props, before their number.
fn stem(set: &str, model: &str) -> String {
    let plain = model.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_');
    if plain && set.len() + model.len() < 56 { format!("{set}_{model}") } else { format!("{set}_{:08x}", joaat(model)) }
}

/// The `.ytd` a model has its pictures from first, by its name's joaat. Without a `.ytyp` that says it, that is the one with the model's name.
fn prefers(model: u32, archetypes: &[Option<&Archetype>]) -> u32 {
    archetypes.iter().flatten().map(|a| a.textures).find(|t| *t != 0).unwrap_or(model)
}

/// The props of a model, the collision file that went into them, by the joaat of its name, and the triangles that are in
/// none of them. As in GTA V, a collision file that an archetype names goes with the model wherever that stands.
#[allow(clippy::too_many_arguments)]
fn pieces(set: &str, m: &Mod, model: u32, archetypes: &[Option<&Archetype>], donor: &(Vec<u8>, u64), pictures: &mut Pictures, left: &mut Left, notes: &mut Vec<String>) -> Result<(Vec<Piece>, Option<u32>, Vec<Face>)> {
    let (name, path) = &m.models[&model];
    let d = std::fs::read(path)?;
    let read = ydr::read_prop(&d, name)?;
    let (v, p) = ytd::blocks(&d)?;
    let own = read.pictures(&v, &p);
    if read.apart > 0 {
        notes.push(format!("{name}: {} of its parts have a model of their own, as a car's wheels do, and those are left out", read.apart));
    }
    let inside = !read.collision.triangles.is_empty() || !read.collision.left.is_empty();
    let (mut solid, mut lies) = (None, None);
    match solid_for(m, model, archetypes, inside) {
        Solid::Model => solid = Some((d.clone(), None)),
        Solid::File(stem, path) => {
            let d = std::fs::read(path)?;
            lies = zbn::convert(&d, &bound::IDENTITY).and_then(|x| ground_of(&x.0)).ok().map(|g| (stem, ground_box(&g)));
            solid = Some((d, Some(joaat(stem))));
        }
        Solid::Unused => notes.push(format!("{name}: it has collision inside, but its .ytyp says it has none, so you walk through it")),
        Solid::None => {}
    }
    let textures = prefers(model, archetypes);
    let mut from = None;
    let stem = stem(set, name);
    let (mut out, mut rest) = (Vec::new(), Vec::new());
    for (i, g) in read.drawable.geometries.iter().enumerate() {
        let mut no = |why: &str| *left.entry(format!("triangles {why}")).or_default() += g.indices.len() / 3;
        let through = read.shaders.get(g.shader).and_then(Option::as_ref).map_or(Some(false), shows_through);
        if through == Some(true) {
            no("of glass, decals and other see-through parts");
            rest.extend(faces(g));
            continue;
        }
        let Some(texture) = read.maps.get(g.shader).and_then(|s| s.0.as_ref()) else {
            no("without a picture");
            rest.extend(faces(g));
            continue;
        };
        let got = pictures.get(set, m, model, &own, textures, texture);
        let picture = match pictures.choose(set, got, through, texture)? {
            Ok(name) => name,
            Err(why) => {
                no(why);
                rest.extend(faces(g));
                continue;
            }
        };
        let parts = match gta5prop::join(std::slice::from_ref(g)).and_then(|x| if x.0.triangles.is_empty() { Ok(Vec::new()) } else { gta5prop::split(x.0) }) {
            Ok(l) => l,
            Err(e) => {
                notes.push(format!("{name}, part {}: left out: {e:#}", i + 1));
                rest.extend(faces(g));
                continue;
            }
        };
        for (offset, mesh) in parts {
            let shown = mesh.triangles.iter().map(|t| t.map(|v| plus(mesh.vertices[v as usize].position.map(|c| c as f32), offset)));
            let mut blocks = match gta5prop::put(&donor.0, donor.1 as usize, &mesh) {
                Ok((b, _)) => b,
                Err(e) => {
                    notes.push(format!("{name}, part {}: left out: {e:#}", i + 1));
                    rest.extend(shown);
                    continue;
                }
            };
            let mut virt = donor.1 as usize;
            let (bounds, centre, radius) = finish(&mut blocks, virt, &picture, &mesh)?;
            let mut has = None;
            if let Some((d, file)) = solid.take() {
                let mut to = bound::IDENTITY;
                to[12..15].copy_from_slice(&offset.map(|c| 0.0 - c));
                match zbn::inside(&blocks, virt, &d, &to) {
                    Ok((b, v, _)) => (has, blocks, virt, from) = (Some((b.len() - blocks.len()) as u64), b, v, file),
                    Err(e) => notes.push(format!("{name}: its own collision is left out, so you fall through it: {e:#}")),
                }
            }
            let faces = shown.collect();
            out.push(Piece { name: format!("{stem}_{}", out.len() + 1), picture: picture.clone(), blocks, virt, offset, bounds, centre, radius, solid: has, faces });
        }
    }
    if solid.is_some() {
        notes.push(format!("{name}: none of its parts could be converted, so its collision is left out too"));
    }
    if let (Some((stem, ground)), true) = (lies, out.iter().any(|p| p.solid.is_some())) {
        let shape = out.iter().fold(place::NOTHING, |b, p| place::join(b, (plus(p.bounds.0, p.offset), plus(p.bounds.1, p.offset))));
        let far = apart(ground, shape);
        if far > FAR {
            notes.push(format!("{stem}.ybn is {far:.0} m away from its model {name}, so you may fall through that: it can be made for a fixed spot of the GTA V map"));
        }
    }
    Ok((out, from, rest))
}

/// A collision file of the mod: its name and path, where it goes, and whether it is ground, not an interior's.
type Solids = Vec<(String, PathBuf, Spot, bool)>;

/// Whether the collision in `d` was made for its place on the GTA V map and not around a model's own zero point: its middle
/// is among the models, which are in `map`, and it is far from GTA V's zero point.
fn on_the_map(d: &[u8], spot: Spot, map: Box3) -> Result<bool> {
    let g = zbn::reaches(d, &spot.matrix())?;
    let zero = spot.point([0.0; 3]);
    let middle = |k: usize| (g.0[k] + g.1[k]) / 2.0;
    Ok((0..3).all(|k| (map.0[k]..=map.1[k]).contains(&middle(k))) && apart(g, (zero, zero)) > FAR)
}

/// The collision files of the mod, each at its spot: the ground's where the map is, an interior's with the interior. Those
/// of `used` are in their models already. `map` is the box of the models at `spot`. Then the names of those left out.
fn solids(m: &Mod, rooms: &[Room], used: &HashSet<u32>, spot: Spot, map: Box3, left: &mut Left) -> (Solids, Vec<String>) {
    let of = |inside: bool| -> HashSet<u32> {
        let kind = m.types.values().filter(|a| a.interior.is_some() == inside);
        kind.flat_map(|a| if inside { vec![a.name, a.physics] } else { vec![a.physics] }).filter(|h| *h != 0).collect()
    };
    let (interiors, mut models) = (of(true), of(false));
    models.extend(m.physics.values());
    // a building's collision can have a type of its own, without a model and in no map
    let placed = placed(m);
    let mut of_models: HashSet<u32> = m.physics.values().copied().collect();
    let shows = |a: &Archetype| m.models.contains_key(&a.asset) || [a.asset, a.drawables].iter().any(|h| m.others.contains_key(h));
    of_models.extend(m.types.values().filter(|a| placed.contains(&a.name) || shows(a)).map(|a| a.physics));
    let (mut out, mut lost) = (Vec::new(), Vec::new());
    for (stem, path) in &m.collision {
        let hash = joaat(stem);
        if stem.strip_prefix("hi@").is_some_and(|s| m.collision.contains_key(s)) {
            continue; // the same ground once more
        }
        if interiors.contains(&hash) {
            let here = rooms.iter().filter(|r| r.archetype == hash || m.types[&r.archetype].physics == hash);
            let n = out.len();
            out.extend(here.map(|r| (stem.clone(), path.clone(), Spot { from: [0.0; 3], at: spot.point(r.position), turn: spot.turn + r.yaw }, false)));
            if out.len() == n {
                *left.entry("collision files of interiors that no map places".into()).or_default() += 1;
                lost.push(format!("{stem}.ybn"));
            }
        } else if used.contains(&hash) {
        } else if models.contains(&hash)
            // one that does not read goes on, so that it is named
            && (of_models.contains(&hash) || std::fs::read(path).is_ok_and(|d| on_the_map(&d, spot, map).is_ok_and(|on| !on)))
        {
            *left.entry("collision files of models that are not in the map, could not be converted or have other collision already".into()).or_default() += 1;
            lost.push(format!("{stem}.ybn"));
        } else {
            out.push((stem.clone(), path.clone(), spot, true));
        }
    }
    (out, lost)
}

/// The files `set`_lamps.ztyp and `set`_lamps.zmap: the game's lamp under a name of ours, and one at each of `spots`.
/// `zmap` and `ztyp` are files of the game to start from, `stock` is the one that has the lamp.
fn lamps(zmap: &(Vec<u8>, u64), ztyp: &(Vec<u8>, u64), stock: &(Vec<u8>, u64), set: &str, spots: &[[f32; 3]]) -> Result<[(String, Vec<u8>); 2]> {
    let (ours, set) = (format!("{set}_vr_lamp"), format!("{set}_lamps"));
    let name = joaat(&ours);
    let (low, high) = LAMP_BOX;
    let lamp = Archetype {
        name, asset: name, asset_kind: 2, textures: 0, drawables: 0, physics: 0, clips: 0, low, high, centre: [0.0, 0.0, low[2] / 2.0], radius: 0.4, lod: LAMP_SEEN,
        flags: 0, hours: None, extensions: 0, interior: None,
    };
    let at = |p: &[f32; 3]| Entity {
        archetype: name, position: *p, rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 2], flags: 0, parent: None, lod: LAMP_SEEN, child_lod: 0.0, level: 5, children: 0,
        extensions: 0, interior: None,
    };
    let map = Map { entities: spots.iter().map(at).collect(), ..Map::default() };
    let types = Types { archetypes: vec![lamp], ..Types::default() };
    let known = HashMap::from([(name, ours.clone())]);
    let made = place::place((&zmap.0, zmap.1), (&ztyp.0, ztyp.1), None, &[map], &[types], &known, &set, Some([0.0; 3]), [0.0; 3], 0.0)?;
    // the type file made with it has only the box, the game's own entry also has the light
    let types = place::renamed((&stock.0, stock.1), LAMP, &ours)?;
    let mut maps = made.files.into_iter().filter(|f| f.0.ends_with(".zmap"));
    match (maps.next(), maps.next()) {
        (Some(one), None) => Ok([(format!("{set}.ztyp"), types), one]),
        _ => bail!("the lamps don't fit in one map file"),
    }
}

/// A plain grey surface over the ground of `held` that shows nothing in `shape`, which gets it too: its props, and the files
/// that place them, seen from `lod` metres. `zmap` and `ztyp` are files of the game to start from.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn plain_ground(set: &str, held: &[Face], shape: &mut Shape, lod: f32, donor: &(Vec<u8>, u64), zmap: &(Vec<u8>, u64), ztyp: &(Vec<u8>, u64), had: &HashMap<u32, String>, picture: &str) -> Result<(Vec<Piece>, Vec<(String, Vec<u8>)>)> {
    let surface = plainground::surface(held, &shape.bare())?;
    let (mut out, mut known) = (Vec::new(), HashMap::new());
    let (mut types, mut map) = (Types::default(), Map::default());
    let set = format!("{set}_vr_ground");
    for (offset, g) in plainground::parts(&surface) {
        let mesh = gta5prop::join(std::slice::from_ref(&g))?.0;
        if mesh.triangles.is_empty() {
            continue;
        }
        let virt = donor.1 as usize;
        let mut blocks = gta5prop::put(&donor.0, virt, &mesh)?.0;
        let (bounds, centre, radius) = finish(&mut blocks, virt, picture, &mesh)?;
        let own = format!("{set}_{}", out.len() + 1);
        let name = joaat(&own);
        ensure!(!had.contains_key(&name) && known.insert(name, own.clone()).is_none(), "two props get the hash 0x{name:08X}: give another --name");
        types.archetypes.push(Archetype {
            name, asset: name, asset_kind: 2, textures: 0, drawables: 0, physics: 0, clips: 0, low: bounds.0, high: bounds.1, centre, radius, lod, flags: 32, hours: None,
            extensions: 0, interior: None,
        });
        map.entities.push(Entity {
            archetype: name, position: offset, rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 2], flags: 32, parent: None, lod: lod + radius, child_lod: 0.0, level: 5, children: 0,
            extensions: 0, interior: None,
        });
        out.push(Piece { name: own, picture: picture.into(), blocks, virt, offset, bounds, centre, radius, solid: None, faces: Vec::new() });
    }
    if out.is_empty() {
        return Ok((out, Vec::new()));
    }
    let made = place::place((&zmap.0, zmap.1), (&ztyp.0, ztyp.1), None, &[map], &[types], &known, &set, Some([0.0; 3]), [0.0; 3], 0.0)?;
    ensure!(made.notes.placed == out.len(), "only {} of its {} parts can be placed", made.notes.placed, out.len());
    surface.iter().try_for_each(|f| shape.cover(f))?;
    Ok((out, made.files))
}

/// The point of the model right above `p`, when it is at most `CEILING` up.
fn ceiling(geometries: &[Geometry], p: [f32; 3]) -> Option<[f32; 3]> {
    let corners = |g: &Geometry, t: &[u32]| Some([*g.positions.get(t[0] as usize)?, *g.positions.get(t[1] as usize)?, *g.positions.get(t[2] as usize)?]);
    let height = |[a, b, c]: [[f32; 3]; 3]| {
        let side = |a: [f32; 3], b: [f32; 3]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        let (x, y, z) = (side(b, c), side(c, a), side(a, b));
        let all = x + y + z;
        // a wall has no size seen from below
        ((x >= 0.0 && y >= 0.0 && z >= 0.0 || x <= 0.0 && y <= 0.0 && z <= 0.0) && all.abs() > 1e-6).then(|| (x * a[2] + y * b[2] + z * c[2]) / all)
    };
    let hits = geometries.iter().flat_map(|g| g.indices.chunks_exact(3).filter_map(move |t| height(corners(g, t)?)));
    hits.filter(|z| (0.0..=CEILING).contains(&(z - p[2]))).min_by(f32::total_cmp).map(|z| [p[0], p[1], z])
}

/// Where a model's lights get a lamp. One more than `MOST_LAMPS` is enough to know there are too many,
/// and only the lights with a ceiling count.
fn under_ceilings(geometries: &[Geometry], lights: &[[f32; 3]]) -> Vec<[f32; 3]> {
    lights.iter().filter_map(|&p| ceiling(geometries, p)).take(MOST_LAMPS + 1).collect()
}

/// The pictures these models name, in lower case, and where the lights of each get a lamp.
fn wanted<'a>(m: &Mod, models: impl Iterator<Item = &'a u32>) -> (BTreeSet<String>, BTreeMap<u32, Vec<[f32; 3]>>) {
    let (mut wanted, mut lights) = (BTreeSet::new(), BTreeMap::new());
    for h in models {
        // one that does not read is reported when its props are made
        if let Ok(x) = std::fs::read(&m.models[h].1).map_err(anyhow::Error::from).and_then(|d| ydr::read_prop(&d, "")) {
            lights.insert(*h, under_ceilings(&x.drawable.geometries, &x.lights));
            wanted.extend(x.maps.into_iter().filter_map(|t| t.0).map(|t| t.to_lowercase()));
        }
    }
    (wanted, lights)
}

/// Where the mod's own lamps hang, in GTA V: `lights` has the points of each model. Two within 1 m are one.
fn hung(stands: &[Stand], lights: &BTreeMap<u32, Vec<[f32; 3]>>) -> Vec<[f32; 3]> {
    let mut out: Vec<[f32; 3]> = Vec::new();
    for s in stands {
        for l in lights.get(&s.model).into_iter().flatten() {
            let p = there(s, *l);
            if out.len() <= MOST_LAMPS && !out.iter().any(|q| (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f32>() < 1.0) {
                out.push(p);
            }
        }
    }
    out
}

/// `n` of `what`.
fn many(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// `vicerpf gta5 addon-map`: the mod in `ask.folder` as a pack and a package in the folder `ask.out`. Gives what is
/// wrong with it, and where to go to see it. An `OnlyStock` when there is no map to make.
pub fn addon(ctx: &Ctx, ask: &Ask) -> Result<Added> {
    let (game, set, out) = (ask.game, ask.name, ask.out);
    ensure!((1..=24).contains(&set.len()) && set.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'), "--name {set}: use 1 to 24 of a to z, 0 to 9 and _");
    crate::mcp::out_allowed(game, out)?;
    ensure!(!out.exists() || out.is_dir() && std::fs::read_dir(out)?.next().is_none(), "{} is there already: give -o a new folder", out.display());
    if let Some(dir) = ask.gta5 {
        keep_apart(ask.folder, dir)?;
    }
    let build = crate::mods::game_build(game)?;
    let mut m = Mod::read(ask.folder, ask.skip)?;
    let mut left = Left::new();
    let mut notes: Vec<String> = m.broken.iter().map(|(f, e)| format!("{f} does not read: {e}")).collect();
    let mut from_gta5 = Vec::new();
    // `fill` puts GTA V's after these
    let mods = m.textures.len();
    if let Some(dir) = ask.gta5 {
        let stock = Files::open(dir)?;
        let (taken, unclear) = m.fill(&stock)?;
        from_gta5 = taken;
        notes.extend(unclear);
        if !stock.broken.is_empty() {
            notes.push(format!("these files of the --gta5 folder do not read: {}", some(&stock.broken)));
        }
    }
    let (stands, rooms, missing, later) = stands(&m, &mut left)?;
    notes.extend(later_note(&later));
    let idle: Vec<String> = idle(&m).into_iter().map(String::from).collect();
    let missing: Vec<String> = missing.into_iter().map(|h| format!("0x{h:08X}")).collect();
    let idle_note = (!idle.is_empty()).then(|| {
        format!("no map of the mod places {}, so that is left out. If it takes the place of a model of GTA V, export the .ymap of GTA V that has it into the mod's folder and run this again", some(&idle))
    });
    notes.extend(idle_note);
    if stands.is_empty() {
        let why = nothing(&left, &notes, &missing);
        return Err(if missing.is_empty() { anyhow::anyhow!(why) } else { OnlyStock(why).into() });
    }
    if !missing.is_empty() {
        notes.push(format!("{STOCK}: {}. {EXPORT} to have them too", some(&missing)));
    }

    // the pictures the models name, then the props
    let mut models: BTreeMap<u32, (usize, Vec<u32>)> = BTreeMap::new();
    for s in &stands {
        let (n, l) = models.entry(s.model).or_default();
        *n += 1;
        if !l.contains(&s.archetype) {
            l.push(s.archetype);
        }
    }
    let (wanted, lights) = wanted(&m, models.keys());
    let mut pictures = Pictures { mods, stored: HashMap::new(), made: HashMap::new(), files: BTreeMap::new(), lacking: BTreeSet::new() };
    for (i, (_, path)) in m.textures.iter().enumerate() {
        let read = std::fs::read(path).map_err(anyhow::Error::from).and_then(|d| ytd::blocks(&d)).and_then(|(v, p)| ytd::dictionary(&v, &p, 0));
        match read {
            Ok((l, _)) => {
                for t in l {
                    let low = t.name.to_lowercase();
                    if wanted.contains(&low) {
                        pictures.stored.entry(low).or_default().push((i, t));
                    }
                }
            }
            Err(e) => notes.push(format!("{} does not read: {e:#}", path.display())),
        }
    }
    let [donor] = place::starts(ctx, game, [(PROPS, &format!("{PROP}.zdr"))])?;
    let mut props: BTreeMap<u32, Vec<Piece>> = BTreeMap::new();
    let (mut used, mut unseen) = (HashSet::new(), HashMap::new());
    let (mut all, mut in_props) = (0, 0);
    for (&model, (times, archetypes)) in &models {
        let archetypes: Vec<_> = archetypes.iter().map(|a| m.types.get(a)).collect();
        match pieces(set, &m, model, &archetypes, &donor, &mut pictures, &mut left, &mut notes) {
            Ok((l, file, rest)) => {
                all += times * l.len();
                ensure!(all <= MOST_PLACED, TooLarge(format!("the map would place more than {MOST_PLACED} props: leave some out with --skip")));
                // models that name the same file have a copy each
                in_props += l.iter().filter_map(|p| p.solid).sum::<u64>();
                not_too_much(std::iter::empty(), in_props)?;
                props.insert(model, l);
                used.extend(file);
                unseen.insert(model, rest);
            }
            Err(e) => notes.push(format!("{}: left out: {e:#}", m.models[&model].0)),
        }
    }
    let mut count: usize = props.values().map(Vec::len).sum();
    ensure!(count > 0, "no model of the mod could be converted. {} {}", listed(&left), notes.join(". "));

    // where they stand
    let mut known = HashMap::new();
    let (mut types, mut map) = (Types::default(), Map::default());
    for (model, l) in &props {
        let lod = stands.iter().filter(|s| s.model == *model).map(|s| s.lod).fold(SEEN, f32::max);
        for p in l {
            let name = joaat(&p.name);
            ensure!(known.insert(name, p.name.clone()).is_none(), "two props get the hash 0x{name:08X}: give another --name");
            types.archetypes.push(Archetype {
                name, asset: name, asset_kind: 2, textures: 0, drawables: 0, physics: 0, clips: 0, low: p.bounds.0, high: p.bounds.1, centre: p.centre,
                radius: p.radius, lod, flags: 32, hours: None, extensions: 0, interior: None,
            });
        }
    }
    for s in &stands {
        for p in props.get(&s.model).into_iter().flatten() {
            // seen from everywhere that the model is
            let out = p.offset.iter().map(|c| c * c).sum::<f32>().sqrt() * s.scale[0].abs().max(s.scale[1].abs());
            map.entities.push(Entity {
                archetype: joaat(&p.name), position: there(s, p.offset), rotation: s.rotation, scale: s.scale, flags: 32, parent: None, lod: s.lod + out, child_lod: 0.0,
                level: 5, children: 0, extensions: 0, interior: None,
            });
        }
    }
    let [zmap, ztyp] = place::starts(ctx, game, [(place::METADATA, place::ZMAP), (place::METADATA, place::ZTYP)])?;
    let mut placed = place::place((&zmap.0, zmap.1), (&ztyp.0, ztyp.1), None, &[map], &[types], &known, set, ask.from, ask.at, ask.turn)?;
    let spot = placed.spot;
    for (why, n) in &placed.notes.out {
        *left.entry(why.to_string()).or_default() += n;
    }
    let b = stands.iter().flat_map(|s| props.get(&s.model).into_iter().flatten().map(move |p| (s, p))).fold(place::NOTHING, |b, (s, p)| {
        (0..8).fold(b, |b, i| {
            let v = put(s, &spot, std::array::from_fn(|k| p.offset[k] + if i >> k & 1 == 0 { p.bounds.0[k] } else { p.bounds.1[k] }));
            place::join(b, (v, v))
        })
    });
    let mut solid: Vec<Vec<u8>> = Vec::new();
    let (grounds, lost) = solids(&m, &rooms, &used, spot, b, &mut left);
    if !lost.is_empty() {
        notes.push(format!("this collision is left out, so you may fall through what it is for: {}", some(&lost)));
    }
    // one that is gone is reported below
    not_too_much(grounds.iter().map(|g| std::fs::metadata(&g.1).map_or(0, |f| f.len())), in_props)?;
    // a mod's ground can be a changed copy of GTA V's, of a whole block. What is near the models is what they need
    let cut = !ask.whole_ground && grounds.iter().any(|g| g.3);
    // one that does not read is reported below
    let boxes = grounds.iter().filter(|g| cut && g.3).filter_map(|(_, path, spot, _)| zbn::reaches(&std::fs::read(path).ok()?, &spot.matrix()).ok());
    let mut near = Near::new(boxes.collect());
    for s in stands.iter().filter(|_| cut) {
        // you can stand on glass too, so what is left out counts, but only where the mod shows something
        let shown = props.get(&s.model).into_iter().flatten().flat_map(|p| &p.faces).map(|f| (f, false));
        for (f, left_out) in shown.chain(unseen.get(&s.model).into_iter().flatten().map(|f| (f, true))) {
            let f = f.map(|v| put(s, &spot, v));
            let added = if left_out { near.add_in(&f, &b) } else { near.add(&f) };
            added.context("the mod's ground can't be cut to its models: --whole-ground keeps all of it")?;
        }
    }
    let mut whole = Vec::new();
    if cut {
        // a yard with nothing in its middle would be a pit
        let mut pits = Pits::default();
        for (_, path, spot, _) in grounds.iter().filter(|g| g.3) {
            if let Some(l) = std::fs::read(path).ok().and_then(|d| zbn::tops(&d, &spot.matrix()).ok()) {
                near.sort(&l, &mut pits).context("the mod's ground can't be cut to its models: --whole-ground keeps all of it")?;
                whole.extend(l);
            }
        }
        near.fill(&pits);
    }
    let (mut held, mut ground, mut gone) = (Vec::new(), (0.0, 0.0), 0);
    let (mut bad, mut refuse) = (HashSet::new(), Vec::new());
    for (stem, path, spot, own) in &grounds {
        let of = |why: Why, text: String| Refuse { why, text, more: serde_json::json!({ "file": format!("{stem}.ybn") }) };
        // an interior can be placed many times
        if bad.contains(path) {
            continue;
        }
        let made = std::fs::read(path).map_err(anyhow::Error::from).and_then(|d| match cut && *own {
            true => zbn::convert_near(&d, &spot.matrix(), &near),
            false => zbn::convert(&d, &spot.matrix()).map(|x| (Some(x.0), zbn::Cut::default())),
        });
        if let Ok((_, c)) = &made {
            (ground, gone) = ((ground.0 + c.all, ground.1 + c.kept), gone + c.gone);
        }
        match made {
            Ok((None, _)) => {
                refuse.push(of(Why::NotNear, format!("{stem}.ybn is left out, because no model of the mod is within about 1 m of it. The floor it is for can be one of GTA V's own models")));
                bad.insert(path);
            }
            Ok((Some(made), _)) => {
                let g = ground_of(&made)?;
                held.extend(tops(&g));
                let g = ground_box(&g);
                let past = (0..2).map(|k| (b.0[k] - g.0[k]).max(g.1[k] - b.1[k])).fold(0.0, f32::max);
                if past > FAR {
                    let mut far = of(Why::TooFar, format!("{stem}.ybn reaches {past:.0} m past the models. If it is GTA V's own ground, leave it out with --skip {stem}.ybn"));
                    far.more["past"] = past.into();
                    refuse.push(far);
                }
                solid.push(made);
                // a small .ybn can unpack to a big one
                not_too_much(solid.iter().map(|d| d.len() as u64), in_props)?;
            }
            Err(e) => {
                refuse.push(of(Why::Unreadable, format!("{stem}.ybn is left out, so you fall through what it was for: {e:#}")));
                bad.insert(path);
            }
        }
    }
    if gone > 0 {
        notes.push(format!(
            "{:.0} of the mod's {:.0} square metres of ground and walls are in: the part within about 1 m of its models, and yards with this ground on most sides. Past that is GTA VI's own ground. --whole-ground keeps all of it",
            ground.1, ground.0
        ));
    }
    let with = props.values().flatten().filter(|p| p.solid.is_some()).count();
    if solid.is_empty() && with == 0 {
        notes.push("the mod has no collision that fits, so you may fall through its floors".into());
    }
    let floor = floors(&m, &stands, &spot, &props, &held).unwrap_or_else(|e| {
        refuse.push(Refuse { why: Why::NotChecked, text: format!("the floors were not checked, so you may fall through some: {e:#}"), more: serde_json::json!({}) });
        Vec::new()
    });
    let (falls, gap) = gaps(&floor);
    refuse.extend(falls);
    notes.extend(refuse.iter().map(|r| if r.why == Why::TooFar { r.text.clone() } else { format!("{FALLS}{}", r.text) }));
    notes.extend(gap);
    if !m.skipped.is_empty() && floor.iter().any(|f| f.size[1] >= 1.0) {
        notes.push(format!("--skip leaves out this collision, which can be what those floors stood on: {}", some(&m.skipped)));
    }

    // the archives
    let open = |a: &str| Ok::<_, anyhow::Error>(ctx.open(&format!("{}/{a}", game.display()))?.0);
    let file = |name: &str, bytes: &[u8]| {
        let (virt, blocks) = modpack::resource_file(bytes.to_vec());
        named(ctx, name, blocks, virt)
    };
    let mut spots = ask.lamps.to_vec();
    let (own, mut in_rooms) = (spots.is_empty() && !ask.no_lamps, 0);
    if own {
        spots = hung(&stands, &lights).into_iter().map(|p| spot.point(p)).collect();
    }
    let (mut bare, mut plain, mut covered) = (None, Vec::new(), 0.0);
    let go = match shape(&stands, &spot, &props, &unseen, &held, b) {
        Ok(mut s) => {
            let [all, none] = s.unseen();
            let lod = stands.iter().map(|s| s.lod).fold(SEEN, f32::max);
            let made = whole.iter().try_for_each(|f| s.leave_out(f)).and_then(|()| pictures.plain(set)).and_then(|picture| plain_ground(set, &held, &mut s, lod, &donor, &zmap, &ztyp, &known, &picture));
            match made {
                Ok((l, files)) => {
                    (count, placed.notes.placed) = (count + l.len(), placed.notes.placed + l.len());
                    placed.files.extend(files);
                    plain = l;
                }
                Err(e) => notes.push(format!("its ground that shows nothing did not get a plain surface: {e:#}")),
            }
            // when it stops part way nothing is covered
            let rest = if plain.is_empty() { none } else { s.unseen()[1] };
            covered = none - rest;
            if much([all, covered]) {
                notes.push(format!("the mod shows nothing on {covered:.0} of the {all:.0} square metres you can walk on, so that got a plain grey surface. That is most likely when a mod only changes the buildings"));
            }
            bare = Some([all, rest]);
            let rooms = s.rooms();
            if own {
                let more = rooms.lamps(&spots);
                in_rooms = more.len().min(MOST_LAMPS.saturating_sub(spots.len()));
                spots.extend(more);
            }
            rooms.go()
        }
        Err(e) => {
            notes.push(format!("its rooms were not looked for, so some can be dark: {e:#}"));
            e.is::<TooLarge>().then(|| go_in_part(&stands, &spot, &props, &unseen, &held, b)).flatten()
        }
    };
    // next to a plain surface a little is left on the tops of walls
    let unseen_much = bare.filter(|b| much(*b) && b[1] * 4.0 > covered);
    if let Some([all, none]) = unseen_much {
        notes.push(format!("{none:.0} of the {all:.0} square metres you can walk on show nothing, so buildings can stand above GTA VI's own ground there. That is most likely when a mod only changes the buildings"));
    }
    if own && spots.len() > MOST_LAMPS {
        spots.truncate(MOST_LAMPS);
        notes.push(format!("the map has room for more than {MOST_LAMPS} lamps, and only {MOST_LAMPS} are in, so some of it is dark"));
    }
    if !spots.is_empty() {
        let [stock] = place::starts(ctx, game, [LAMP_TYPES])?;
        placed.files.extend(lamps(&zmap, &ztyp, &stock, set, &spots).context("the lamps")?);
        for p in ask.lamps.iter().filter(|p| (0..3).any(|k| p[k] < b.0[k] - 1.0 || p[k] > b.1[k] + 1.0)) {
            notes.push(format!("the lamp at {} is outside the map: --lamp takes a point of GTA VI", p.map(|c| format!("{c}")).join(",")));
        }
    }
    let of = |ext: &str| placed.files.iter().filter(move |f| f.0.ends_with(ext)).map(|f| file(&f.0, &f.1)).collect::<Vec<_>>();
    let maps = open(MAPS)?;
    let like = crate::maprows::untagged(ctx, &maps)?.with_context(|| format!("{MAPS} has no type file to go by"))?;
    let changes: Vec<write::Change> = props.values().flatten().chain(&plain).map(|p| named(ctx, &format!("{}.zdr", p.name), p.blocks.clone(), Some(p.virt as u64))).collect();
    let (on_map, types) = (of(".zmap"), of(".ztyp"));
    let (map_files, type_files) = (on_map.len(), types.len());
    let mut inside = vec![
        (format!("{set}_props"), "props", archive(ctx, &open(PROPS)?, &format!("{set}_props"), changes, Some(name64(PROP))).context("the archive of props")?),
        (format!("{set}_metadata"), "map", archive(ctx, &maps, &format!("{set}_metadata"), of(".ztyp"), Some(like)).context("the archive of type files")?),
        // a map's row names its type file, or its models never load
        (format!("{set}_map"), "map", archive_with(ctx, &maps, &format!("{set}_map"), on_map, types, None).context("the archive of maps")?),
    ];
    if !solid.is_empty() {
        let l = solid.iter().enumerate().map(|(i, b)| file(&format!("{set}_{}.zbn", i + 1), b)).collect();
        inside.push((format!("{set}_col"), "map", archive(ctx, &open(COLLISION)?, &format!("{set}_col"), l, None).context("the archive of collision")?));
    }
    let sizes: Vec<(String, usize)> = [count, type_files, map_files, solid.len()].iter().zip(&inside).map(|(n, i)| (i.0.clone(), *n)).collect();
    let items = |which: &str| inside.iter().filter(|i| i.1 == which).map(|i| item(&format!("{}.rpf", i.0), "RPF_FILE")).collect::<String>();
    let texts = pack_texts(PACK, &[("props", items("props")), ("map", items("map"))], &[("GROUP_DEFAULT", &["props", "map"])]);
    let mut entries: Vec<write::Change> = texts.into_iter().map(|(n, t)| named(ctx, &n, t.into_bytes(), None)).collect();
    entries.extend(inside.into_iter().map(|(n, _, b)| named(ctx, &format!("data/{n}.rpf"), b, None)));
    let pattern: Archive = open("pack/core_licenses/core_licenses_data.rpf")?;
    let mut files = BTreeMap::from([(PACK_FILE.to_string(), archive(ctx, &pattern, PACK, entries, None)?)]);

    // the package
    let (a, e) = ctx.open(&format!("{}/appdata0.rpf/install.dat", game.display()))?;
    let xml = crate::convert::psin_xml(&a.read(&ctx.exe, &e.context("install.dat is not an entry")?)?, &Dict(&|_| None))?;
    let taken = "the game's install.dat already has a pack of maps made with vicerpf: uninstall that mod first";
    files.insert(INSTALL.into(), pack_installed(&xml, PACK, "map", taken)?.into_bytes());
    let lacking: Vec<String> = std::mem::take(&mut pictures.lacking).into_iter().collect();
    if !lacking.is_empty() {
        notes.push(format!("these pictures are not in the mod, or do not decode, so what they are on is plain grey: {}. If they are GTA V's own, export the .ytd that has them, and GTA V's gtxd file, into the folder you give with --gta5", some(&lacking)));
    }
    let shown: HashSet<&str> = props.values().flatten().chain(&plain).map(|p| p.picture.as_str()).collect();
    pictures.files.retain(|n, _| shown.contains(n.as_str()));
    // of what came from GTA V, only what is in the map
    let mut inside: HashSet<&Path> = props.iter().filter(|x| !x.1.is_empty()).map(|x| m.models[x.0].1.as_path()).collect();
    inside.extend(pictures.made.iter().filter(|(_, v)| v.as_ref().is_some_and(|v| shown.contains(v.0.as_str()))).filter_map(|(k, _)| Some(m.textures[k.0.ok()?].1.as_path())));
    inside.extend(grounds.iter().map(|g| &g.1).filter(|p| !bad.contains(p)).map(PathBuf::as_path));
    inside.extend(m.collision.iter().filter(|c| used.contains(&joaat(c.0))).map(|c| c.1.as_path()));
    from_gta5.retain(|p| inside.contains(p.as_path()) || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ytyp")));
    let used = pictures.files.len();
    files.extend(pictures.files.into_iter().map(|(n, b)| (format!("{STORE}/{n}.png"), b)));
    files.insert(format!("{STORE}/{FLAT}.png"), rgb_png(128, 128, &[188, 188, 255].repeat(128 * 128))?);
    let in_package: Vec<&str> = files.keys().filter_map(|f| f.strip_prefix("package/")).collect();
    let at = |v: [f32; 3]| v.map(|c| format!("{c}")).join(",");
    let manifest = serde_json::json!({
        "name": out.file_name().map_or(set.into(), |n| n.to_string_lossy()),
        "version": "1.0.0",
        "author": "",
        "description": format!("Adds the map {set} at {}", at(spot.at)),
        "build": build,
        "files": in_package,
        "pack": crate::mods::sha256(&files[PACK_FILE]),
    });
    files.insert(MANIFEST.into(), format!("{}\n", serde_json::to_string_pretty(&manifest)?).into_bytes());
    write_folder(out, &files, |tmp| {
        for (n, want) in &sizes {
            let (a, _) = ctx.open_unmapped(&format!("{}/data/{n}.rpf", tmp.join(PACK_FILE).display())).with_context(|| format!("reading back {n}"))?;
            ensure!(a.entries.len() == *want, "{n} does not read back as it was written: {} files, not {want}", a.entries.len());
        }
        Ok(())
    })?;

    if !from_gta5.is_empty() {
        notes.push("some of it is made from GTA V's own files. That is for your own game: don't share this map".into());
    }
    let from_above = bare.map(|[all, none]| serde_json::json!({ "all": all, "shows_nothing": none, "plain": covered }));
    if crate::quiet() {
    } else if ctx.json {
        crate::emit(&mut std::io::stdout(), serde_json::json!({
            "written": crate::shown(out), "name": set, "from": spot.from, "at": spot.at, "turn": spot.turn, "low": b.0, "high": b.1, "props": count, "placed": placed.notes.placed,
            "pictures": used, "collision": solid.len(), "solid_props": with, "ground": { "all": ground.0, "kept": ground.1, "from_above": from_above },
            "floor": floor_sizes(floor.iter().fold([0.0; 3], |a, f| plus(a, f.size))), "refuse": refuse.iter().map(Refuse::json).collect::<Vec<_>>(), "lamps": spots.len(), "lamps_in_rooms": in_rooms, "go": go, "left_out": left, "not_placed": idle, "not_converted": later, "missing_models": missing, "missing_pictures": lacking, "from_gta5": from_gta5.iter().map(crate::shown).collect::<Vec<_>>(), "notes": &notes,
        }))?;
    } else {
        let [models, ground, maps, types, textures, breakable] = m.counts;
        let and_yft = |n: usize| if n > 0 { format!(", {}", many(n, ".yft")) } else { String::new() };
        println!("read {}{}, {}, {}, {}, {}", many(models, ".ydr"), and_yft(breakable), many(ground, ".ybn"), many(maps, ".ymap"), many(types, ".ytyp"), many(textures, ".ytd"));
        if ask.gta5.is_some() {
            let of = |ext: &str| from_gta5.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))).count();
            println!("used {}{}, {}, {}, {} of GTA V from the --gta5 folder", many(of("ydr"), ".ydr"), and_yft(of("yft")), many(of("ybn"), ".ybn"), many(of("ytyp"), ".ytyp"), many(of("ytd"), ".ytd"));
        }
        println!("{set} is in {}: {}, placed {} times, {}, {}", out.display(), many(count, "new prop"), placed.notes.placed, many(used, "picture"), many(solid.len(), "collision file"));
        if with > 0 {
            println!("  {} with collision inside", many(with, "prop"));
        }
        println!("  in GTA VI it goes from {} to {}", b.0.map(|v| format!("{v:.1}")).join(","), b.1.map(|v| format!("{v:.1}")).join(","));
        println!("  the point {} of the GTA V map is now at {}, turned {} degrees", at(spot.from), at(spot.at), spot.turn);
        if !spots.is_empty() {
            let at = format!(": {} at the mod's own ceiling lights, {in_rooms} more in its rooms", spots.len() - in_rooms);
            println!("  {} of the game{}", many(spots.len(), "lamp"), if own { at } else { String::new() });
        }
        if let Some(p) = go {
            println!("  to see it, go to {}", p.map(|c| format!("{c}")).join(" "));
        }
        left.iter().for_each(|(why, n)| println!("  left out: {n} {why}"));
        notes.iter().for_each(|n| println!("  {n}"));
        println!("Put it in the game with the game closed: vicerpf mod install \"{}\" \"{}\"", game.display(), out.join("package").display());
    }
    Ok(Added { refuse, go, lacks: Lacks { lost: !lost.is_empty(), unseen: unseen_much.map(|m| m[1]), plain: bare.filter(|b| much([b[0], covered])).map(|_| covered) } })
}

/// Why there is no map to build. A map of GTA V's props alone ends here, so all of them are named.
fn nothing(left: &Left, notes: &[String], missing: &[String]) -> String {
    let stock = (!missing.is_empty()).then(|| format!("{STOCK}: {}. {EXPORT}", missing.join(", ")));
    let more: String = notes.iter().cloned().chain(stock).map(|n| format!(" {n}.")).collect();
    format!("the maps place nothing that can be built. {}{more}", listed(left))
}

/// What was left out, in one line.
fn listed(left: &Left) -> String {
    if left.is_empty() { String::new() } else { format!("Left out: {}.", left.iter().map(|(why, n)| format!("{n} {why}")).collect::<Vec<_>>().join(", ")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ymap::Interior;
    use crate::ymap::tests::{Made, V, thing};

    /// A quarter turn anticlockwise, as an interior's own place stores it.
    const QUARTER: [f32; 4] = [0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2];

    fn entity(archetype: &str, position: [f32; 3], rotation: [f32; 4], level: u32) -> Entity {
        Entity { archetype: joaat(archetype), position, rotation, scale: [1.0; 2], flags: 32, parent: None, lod: 80.0, child_lod: 0.0, level, children: 0, extensions: 0, interior: None }
    }

    fn archetype(name: &str, asset: &str, interior: Option<Interior>) -> Archetype {
        Archetype {
            name: joaat(name), asset: joaat(asset), asset_kind: 2, textures: 0, drawables: 0, physics: joaat(name), clips: 0, low: [-1.0; 3], high: [1.0; 3], centre: [0.0; 3],
            radius: 2.0, lod: 90.0, flags: 32, hours: None, extensions: 0, interior,
        }
    }

    fn a_mod(models: &[&str], types: Vec<Archetype>, entities: Vec<Entity>) -> Mod {
        Mod {
            models: models.iter().map(|n| (joaat(n), (n.to_string(), PathBuf::from(format!("{n}.ydr"))))).collect(),
            types: types.into_iter().map(|a| (a.name, a)).collect(),
            maps: vec![Map { entities, ..Map::default() }],
            ..Mod::default()
        }
    }

    fn near(a: &[f32], b: &[f32]) {
        assert!(a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4), "{a:?} is not {b:?}");
    }

    #[test]
    fn a_lamp_hangs_where_it_was_asked_for() {
        use crate::place::tests::{back, numbers, zmap, ztyp};
        let spots = [[-2370.5, -5665.5, 5.75], [12.0, 3.5, 40.0]];
        // the game's file, with a lamp of ours in place of the game's
        let (n, a) = (joaat(LAMP), archetype(LAMP, LAMP, None));
        let (map, types) = (zmap(), ztyp());
        let p = place::place((&map.0, map.1), (&types.0, types.1), None, &[], &[Types { archetypes: vec![a], ..Types::default() }], &HashMap::from([(n, LAMP.to_string())]), "stock", None, [0.0; 3], 0.0).unwrap();
        let (virt, d) = modpack::sized(&p.files[0].1).unwrap();
        let [(kinds, kind), (name, made)] = lamps(&map, &types, &(d.to_vec(), virt), "there", &spots).unwrap();
        assert_eq!([kinds.as_str(), name.as_str()], ["there_lamps.ztyp", "there_lamps.zmap"]);
        let (_, items) = back(&kind, "_0x018A3B1B");
        assert!(items.len() == 1 && items[0].contains(&place::hex64("there_vr_lamp")) && items[0].contains(&place::hex64(LAMP)), "{items:?}");
        let (_, items) = back(&made, "_0xCCAB9307");
        assert_eq!(items.len(), 2);
        for (item, p) in items.iter().zip(spots) {
            near(&numbers::<3>(item, "_0x01166164"), &p);
            near(&numbers::<4>(item, "_0x77DD4010"), &[0.0, 0.0, 0.0, 1.0]);
            assert!(item.contains(&place::hex64("there_vr_lamp")), "{item}");
        }
    }

    #[test]
    fn the_mods_own_lights_get_a_lamp_under_the_ceiling() {
        // a floor at 0, a ceiling at 2.5, a roof at 9, and a wall through the light
        let flat = |z: f32| [[0.0, 0.0, z], [4.0, 0.0, z], [4.0, 4.0, z], [0.0, 4.0, z]];
        let positions: Vec<[f32; 3]> = [flat(0.0), flat(9.0), flat(2.5)].concat().into_iter().chain([[1.0, 0.0, 0.0], [1.0, 4.0, 0.0], [1.0, 4.0, 3.0]]).collect();
        let indices = (0..3).flat_map(|k| [0, 1, 2, 0, 3, 2].map(|i| i + 4 * k)).chain([12, 13, 14, 0, 1, 99]).collect();
        let g = [Geometry { positions, uvs: None, more_uvs: Vec::new(), normals: Vec::new(), indices, shader: 0, joints: Vec::new(), weights: Vec::new() }];
        assert_eq!(ceiling(&g, [1.0, 3.0, 2.05]), Some([1.0, 3.0, 2.5]));
        assert_eq!(ceiling(&g, [3.0, 1.0, 2.05]), Some([3.0, 1.0, 2.5]));
        assert_eq!([[1.0, 3.0, 1.0], [1.0, 3.0, 2.6], [5.0, 3.0, 2.3]].map(|p| ceiling(&g, p)), [None; 3], "too low, above it, beside it");
        // more lights without a ceiling than there can be lamps, then two with one
        let mut far = vec![[5.0, 3.0, 2.3]; MOST_LAMPS + 1];
        far.extend([[1.0, 3.0, 2.05], [3.0, 1.0, 2.05]]);
        assert_eq!(under_ceilings(&g, &far), [[1.0, 3.0, 2.5], [3.0, 1.0, 2.5]]);
        assert_eq!(under_ceilings(&g, &[[1.0, 3.0, 2.05]; 1000]).len(), MOST_LAMPS + 1);
        // a quarter turn, twice as wide; the second light is within 1 m of the first
        let stand = |x: f32| Stand { model: 7, archetype: 7, position: [x, 0.0, 5.0], rotation: back(QUARTER), scale: [2.0, 1.0], lod: 50.0 };
        let lights = BTreeMap::from([(7, vec![[1.0, 0.0, 2.5], [1.2, 0.0, 2.5]])]);
        let l = hung(&[stand(10.0), stand(20.0)], &lights);
        assert_eq!(l.len(), 2);
        near(&l[0], &[10.0, 2.0, 7.5]);
        near(&l[1], &[20.0, 2.0, 7.5]);
        let many: Vec<Stand> = (0..1000).map(|i| stand(i as f32 * 10.0)).collect();
        assert_eq!(hung(&many, &lights).len(), MOST_LAMPS + 1);
    }

    #[test]
    fn what_the_maps_place() {
        let mut timed = archetype("lamp", "lamp", None);
        timed.hours = Some(0xFF);
        let m = a_mod(&["wall", "lamp"], vec![archetype("house", "wall", None), timed], vec![
            entity("house", [1.0, 2.0, 3.0], back(QUARTER), 0),
            entity("wall", [4.0, 5.0, 6.0], [0.0, 0.0, 0.0, 1.0], 5),
            entity("house", [1.0, 2.0, 3.0], back(QUARTER), 2),
            entity("lamp", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 5),
            entity("prop_of_the_game", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 5),
            entity("prop_of_the_game", [9.0; 3], [0.0, 0.0, 0.0, 1.0], 5),
        ]);
        let mut left = Left::new();
        let (l, rooms, ..) = stands(&m, &mut left).unwrap();
        assert_eq!(l.iter().map(|s| (s.model, s.archetype)).collect::<Vec<_>>(), [(joaat("wall"), joaat("house")), (joaat("wall"), joaat("wall"))]);
        near(&l[0].rotation, &back(QUARTER)); // outside it stays as the file has it
        near(&[l[0].lod, l[1].lod], &[80.0, 80.0]);
        assert!(rooms.is_empty());
        let mut always = entity("wall", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 5);
        always.lod = 5e6;
        let far = a_mod(&["wall"], vec![], vec![always]);
        near(&[stands(&far, &mut Left::new()).unwrap().0[0].lod], &[FURTHEST]);
        assert_eq!(left.values().collect::<Vec<_>>(), [&1, &1, &2], "{left:?}");
        assert!(left.contains_key("things of 1 models that are GTA V's own and not in the mod"));
    }

    #[test]
    fn a_solid_part_without_its_picture_is_plain() {
        let mut p = Pictures { mods: 0, stored: HashMap::new(), made: HashMap::new(), files: BTreeMap::new(), lacking: BTreeSet::new() };
        let own = |holes| Some(("t".to_string(), holes));
        assert_eq!(p.choose("my", own(false), None, "a").unwrap(), Ok("t".into()));
        assert_eq!(p.choose("my", own(true), Some(false), "a").unwrap(), Ok("t".into()));
        assert!(p.choose("my", own(true), None, "a").unwrap().is_err());
        assert!(p.choose("my", None, Some(true), "a").unwrap().is_err());
        assert!(p.choose("my", None, None, "a").unwrap().is_err(), "it could have holes");
        assert!(p.files.is_empty() && p.lacking.is_empty());
        for _ in 0..2 {
            assert_eq!(p.choose("my", None, Some(false), "Brick").unwrap(), Ok("my_plain_d".into()));
        }
        assert_eq!((p.files.len(), p.lacking), (1, BTreeSet::from(["brick".to_string()])));
    }

    #[test]
    fn it_names_what_the_maps_and_the_mod_lack_of_each_other() {
        let inside = Interior {
            entities: vec![entity("chair", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0), entity("stock_lamp", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0)],
            rooms: Vec::new(), portals: Vec::new(), flags: 0, zones: 0,
            sets: vec![(joaat("off"), vec![(0, entity("table", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0)), (0, entity("stock_sofa", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0))])],
        };
        // the shell replaces a model that only GTA V's own map places
        let models = ["chair", "table", "wall", "hi@wall", "wall_hi", "shell"];
        let types = || vec![archetype("bar", "bar", Some(inside.clone())), archetype("house", "wall", None)];
        let first = vec![entity("bar", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0), entity("house", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0), entity("stock_tree", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 5),
            entity("stock_far", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 1)]; // a stand-in, left out also when the mod has it
        let mut m = a_mod(&models, types(), first);
        let stock = BTreeSet::from([joaat("stock_lamp"), joaat("stock_tree")]);
        assert_eq!((idle(&m), stands(&m, &mut Left::new()).unwrap().2), (vec!["shell"], stock.clone()));
        // with GTA V's map in the folder it has its place
        m.maps.push(Map { entities: vec![entity("shell", [7.0, 8.0, 9.0], [0.0, 0.0, 0.0, 1.0], 0)], ..Map::default() });
        let (l, _, missing, _) = stands(&m, &mut Left::new()).unwrap();
        assert!(idle(&m).is_empty() && missing == stock);
        assert!(l.iter().any(|s| s.model == joaat("shell") && s.position == [7.0, 8.0, 9.0]));
        let l: Vec<String> = (0..10).map(|i| i.to_string()).collect();
        assert_eq!([some(&l), some(&l[..2])], ["0, 1, 2, 3, 4, 5, 6, 7 and 2 more", "0, 1"]);
        let end = nothing(&Left::new(), &["no map".into()], &l);
        assert!(end.contains(" no map. GTA V's own models") && end.contains(": 0, 1, 2, 3, 4, 5, 6, 7, 8, 9. Export"), "{end}");
        assert!(!nothing(&Left::new(), &[], &[]).contains("GTA V"));
    }

    /// The names of these files, in order.
    fn names(l: &[PathBuf]) -> Vec<String> {
        l.iter().map(|p| p.file_name().unwrap().to_string_lossy().to_lowercase()).collect::<BTreeSet<_>>().into_iter().collect()
    }

    #[test]
    fn gta_vs_files_do_not_change_what_the_mod_has() {
        let d = std::env::temp_dir().join(format!("vicerpf-mapmod-own-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("old")).unwrap();
        let mut made = Made::default();
        let of = |name: &str, asset: &str, drawables: &str, textures: &str, physics: &str| {
            vec![("name", V::N(joaat(name))), ("assetName", V::N(joaat(asset))), ("assetType", V::N(2)), ("lodDist", V::F(vec![50.0])), ("textureDictionary", V::N(joaat(textures))),
                ("drawableDictionary", V::N(joaat(drawables))), ("physicsDictionary", V::N(joaat(physics)))]
        };
        // joaat("") is 0
        let l = vec![made.put("CBaseArchetypeDef", of("wall", "other", "", "walls", "wall_col")), made.put("CBaseArchetypeDef", of("vase", "vase", "vases", "woods", "")),
            made.put("CBaseArchetypeDef", of("tree", "tree", "", "woods", "tree_col")), made.put("CBaseArchetypeDef", of("bench", "bench", "", "woods", "")),
            made.put("CBaseArchetypeDef", of("seat", "bench", "", "woods", ""))];
        let root = made.put("CMapTypes", vec![("name", V::N(5)), ("archetypes", V::P(l))]);
        std::fs::write(d.join("props.ytyp"), made.file(root)).unwrap();
        std::fs::write(d.join("gtxd.meta"), "<a><Item><parent>big</parent><child>walls</child></Item><Item><parent>big</parent><child>woods</child></Item></a>").unwrap();
        // the tree has no model, only collision, and there are two of the car and of the pictures further on
        for f in ["other.ydr", "vase.ydr", "bench.ydr", "tree_col.ybn", "wall_col.ybn", "walls.ytd", "wall.ytd", "woods.ytd", "car.yft", "old/car.yft", "big.ytd", "old/big.ytd"] {
            std::fs::write(d.join(f), f).unwrap();
        }
        let stock = Files::open(&d).unwrap();
        let of = |placed: &[&str]| {
            let mut m = a_mod(&["wall"], Vec::new(), placed.iter().map(|n| entity(n, [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0)).collect());
            m.others.insert(joaat("vases"), "vases.ydd".into());
            m
        };
        let mut m = of(&["wall", "vase", "tree"]);
        let (taken, unclear) = m.fill(&stock).unwrap();
        assert_eq!(names(&taken), ["wall.ytd", "wall_col.ybn", "walls.ytd"], "only pictures and collision for the mod's own wall");
        assert!(unclear.len() == 1 && unclear[0].matches("big.ytd").count() == 2, "{unclear:?}");
        assert_eq!(m.collision.keys().collect::<Vec<_>>(), ["wall_col"]);
        let mut left = Left::new();
        let (l, _, _, later) = stands(&m, &mut left).unwrap();
        assert_eq!(l.iter().map(|s| s.model).collect::<Vec<_>>(), [joaat("wall")]);
        assert_eq!(later, [("vases.ydd".to_string(), 1)].into(), "by the name of its file");
        assert_eq!(left.iter().find(|x| x.0.contains(".ydd")).unwrap().1, &1, "the vase: {left:?}");
        // the wall has no .ytyp of the mod, so the file inside still counts and its pictures come from its own .ytd first
        let wall: Vec<_> = l.iter().map(|s| m.types.get(&s.archetype)).collect();
        assert_eq!((wall[0].is_none(), solid_for(&m, joaat("wall"), &wall, true)), (true, Solid::Model));
        // without collision inside it has GTA V's, and that is never ground
        assert_eq!(solid_for(&m, joaat("wall"), &wall, false), Solid::File("wall_col", &d.join("wall_col.ybn")));
        assert_eq!(solid_for(&m, joaat("vase"), &[None], false), Solid::None);
        assert!(solids(&m, &[], &HashSet::new(), Spot { from: [0.0; 3], at: [0.0; 3], turn: 0.0 }, place::NOTHING, &mut Left::new()).0.is_empty());
        assert_eq!(m.lines[&prefers(joaat("wall"), &wall)], ["wall", "walls", "big"].map(joaat));
        // GTA V's own models keep their archetypes, whichever of two that show the same file comes first
        for placed in [["bench", "seat"], ["seat", "bench"]] {
            let mut m = of(&placed);
            m.fill(&stock).unwrap();
            assert!(placed.iter().all(|n| m.types.contains_key(&joaat(n))), "{placed:?}");
        }
        // the mod's own .ytd of a name is the one that counts
        let mut m = of(&["wall", "bench"]);
        m.textures.push((joaat("woods"), PathBuf::from("woods.ytd")));
        assert_eq!(names(&m.fill(&stock).unwrap().0), ["bench.ydr", "props.ytyp", "wall.ytd", "wall_col.ybn", "walls.ytd"]);
        assert_eq!(m.textures.iter().filter(|t| t.0 == joaat("woods")).count(), 1);
        assert_eq!(m.lines[&prefers(joaat("bench"), &[m.types.get(&joaat("bench"))])], ["woods", "big"].map(joaat));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_the_mod_lacks_comes_from_gta_vs_files() {
        let d = std::env::temp_dir().join(format!("vicerpf-mapmod-gta5-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("old")).unwrap();
        let ytyp = |asset: &str, drawables: u32| {
            let mut made = Made::default();
            let of = |name: &str, asset: &str, kind: u32, drawables: u32, physics: &str| {
                vec![("name", V::N(joaat(name))), ("assetName", V::N(joaat(asset))), ("assetType", V::N(kind)), ("lodDist", V::F(vec![50.0])), ("textureDictionary", V::N(joaat("woods"))),
                    ("drawableDictionary", V::N(drawables)), ("physicsDictionary", V::N(joaat(physics)))]
            };
            let l = vec![made.put("CBaseArchetypeDef", of("bench", asset, 2, 0, "bench_col")), made.put("CBaseArchetypeDef", of("tree", "tree", 3, drawables, "tree")), made.put("CBaseArchetypeDef", of("wall", "other", 2, 0, "wall")),
                made.put("CBaseArchetypeDef", of("cone", "cone", 1, 0, "cone")), made.put("CBaseArchetypeDef", of("post", "post", 2, 0, "post")), made.put("CBaseArchetypeDef", of("gate", "gate", 1, 0, "gate")),
                made.put("CBaseArchetypeDef", of("cup", "cup", 3, joaat("cups"), ""))];
            let root = made.put("CMapTypes", vec![("name", V::N(5)), ("archetypes", V::P(l))]);
            made.file(root)
        };
        std::fs::write(d.join("props.ytyp"), ytyp("bench_a", 9)).unwrap();
        std::fs::write(d.join("gtxd.meta"), "<a><Item><parent>mapdetail</parent><child>woods</child></Item></a>").unwrap();
        // the wall is the mod's, nothing names the chair, and the lamp is only a file
        for f in ["Bench_A.ydr", "bench_col.ybn", "woods.ytd", "mapdetail.ytd", "wall.ydr", "chair.ydr", "lamp.ydr", "lamp.ytd", "car.yft", "far.ydr", "off.ydr", "cone.ydr", "cone.yft", "post.ydr", "post.yft", "cups.ydd"] {
            std::fs::write(d.join(f), f).unwrap();
        }
        let at = |name: &str, level: u32| entity(name, [0.0; 3], [0.0, 0.0, 0.0, 1.0], level);
        let inside = Interior { entities: vec![at("lamp", 0)], rooms: Vec::new(), portals: Vec::new(), flags: 0, zones: 0, sets: vec![(7, vec![(0, at("off", 0))])] };
        let made = || {
            let types = vec![archetype("wall", "wall", None), archetype("bar", "bar", Some(inside.clone()))];
            a_mod(&["wall"], types, vec![at("wall", 0), at("bench", 0), at("tree", 5), at("bar", 0), at("car", 0), at("far", 1), at("gone", 0), at("cone", 0), at("post", 0), at("gate", 0), at("cup", 0)])
        };
        let mut m = made();
        let (taken, unclear) = m.fill(&Files::open(&d).unwrap()).unwrap();
        assert_eq!(names(&taken), ["bench_a.ydr", "bench_col.ybn", "car.yft", "cone.yft", "lamp.ydr", "lamp.ytd", "mapdetail.ytd", "post.ydr", "props.ytyp", "woods.ytd"].map(String::from), "the cone is one that can break");
        assert!(unclear.is_empty());
        assert_eq!(m.models[&joaat("wall")].1, PathBuf::from("wall.ydr"), "the mod's own stays");
        assert_eq!(m.shows(joaat("wall")), joaat("wall"));
        assert_eq!(m.lines[&joaat("woods")], ["woods", "mapdetail"].map(joaat));
        let mut left = Left::new();
        let (l, _, missing, later) = stands(&m, &mut left).unwrap();
        assert_eq!(l.iter().map(|s| s.model).collect::<BTreeSet<_>>(), ["wall", "bench_a", "lamp", "car", "cone", "post"].map(joaat).into());
        assert_eq!(missing, BTreeSet::from([joaat("gone"), joaat("gate")]), "the gate can break, and its file is not there");
        assert_eq!(left.iter().find(|x| x.0.contains(".ydd")).unwrap().1, &2, "{left:?}");
        assert_eq!(later, [("cups.ydd".to_string(), 1), (format!("0x{:08X}", joaat("tree")), 1)].into(), "the tree is only in a .ytyp");
        assert_eq!(later_note(&BTreeMap::new()), None);
        let many: BTreeMap<String, usize> = (0..42).map(|i| (format!("m{i:02}.ydd"), i)).collect();
        let note = later_note(&many).unwrap();
        assert!(note.contains("each: m41.ydd (41), m40.ydd (40), ") && note.ends_with("m02.ydd (2) and 2 more"), "{note}");
        // two that differ stop it, but only when the maps use them
        std::fs::write(d.join("old/chair.ydr"), "another").unwrap();
        assert!(made().fill(&Files::open(&d).unwrap()).is_ok());
        std::fs::write(d.join("old/lamp.ydr"), "another").unwrap();
        std::fs::write(d.join("old/props.ytyp"), ytyp("bench_b", 9)).unwrap();
        let e = made().fill(&Files::open(&d).unwrap()).unwrap_err().to_string();
        assert!(e.matches("lamp.ydr").count() == 2 && e.matches("props.ytyp").count() == 2 && !e.contains("chair"), "{e}");
        assert!(e.contains(&format!("(on 0x{:08X})", joaat("bench"))), "only the model they differ on: {e}");
        // one that can't be read is not one that differs
        let stock = Files::open(&d).unwrap();
        std::fs::remove_file(d.join("old/lamp.ydr")).unwrap();
        let e = made().fill(&stock).unwrap_err().to_string();
        assert!(e.contains("do not read") && e.contains("lamp.ydr") && !e.contains("agree"), "{e}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn gta_vs_files_stay_out_of_the_mods_folder() {
        let d = std::env::temp_dir().join(format!("vicerpf-mapmod-apart-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        for f in ["mod/gta5", "mod2"] {
            std::fs::create_dir_all(d.join(f)).unwrap();
        }
        let ok = |a: &str, b: &str| keep_apart(&d.join(a), &d.join(b)).is_ok();
        assert!(ok("mod", "mod2") && ok("mod2", "mod") && ok("mod2", "mod/gta5"), "a name that starts the same is another folder");
        assert!(!ok("mod", "mod/gta5") && !ok("mod/gta5", "mod") && !ok("mod", "mod") && !ok("mod", "mod2/../mod/gta5"));
        // folders that are not there
        assert!(ok("no", "none") && !ok("no", "no/gta5"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_picture_comes_from_the_nearest_ytd() {
        use vicerpf_core::platform::XBOX_SERIES;
        let t = |width: u32| Texture { name: "wood".into(), width, height: 4, depth: 1, kind: 1, levels: 1, format: (XBOX_SERIES.format)(28), tile_mode: 5, platform: &XBOX_SERIES, data: Vec::new(), at: 0 };
        let mut m = a_mod(&[], Vec::new(), Vec::new());
        m.textures = [1, 2, 3].map(|h| (h, PathBuf::new())).into();
        m.lines.insert(9, vec![9, 3, 2]);
        let mut p = Pictures { mods: 1, stored: HashMap::from([("wood".into(), vec![(0, t(4)), (1, t(8)), (2, t(16))])]), made: HashMap::new(), files: BTreeMap::new(), lacking: BTreeSet::new() };
        for (prefer, from) in [(2, 1), (9, 2), (7, 0)] {
            _ = p.get("my", &m, 5, &[], prefer, "Wood");
            assert!(p.made.contains_key(&(Ok(from), "wood".into())), "{prefer}");
        }
        // with none in the mod, GTA V's count only for the models that lead to them
        (p.mods, p.made) = (0, HashMap::new());
        _ = p.get("my", &m, 5, &[], 7, "Wood");
        assert!(p.made.is_empty());
        _ = p.get("my", &m, 5, &[], 9, "Wood");
        assert!(p.made.contains_key(&(Ok(2), "wood".into())));
    }

    #[test]
    fn an_interior_turns_what_is_in_it() {
        let inside = Interior {
            entities: vec![entity("chair", [2.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], 0)],
            rooms: Vec::new(), portals: Vec::new(), flags: 0, zones: 0,
            sets: vec![(joaat("on"), vec![(0, entity("table", [0.0, 1.0, 0.0], back(QUARTER), 0))]), (joaat("off"), vec![(0, entity("chair", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0))])],
        };
        let mut place = entity("bar", [10.0, 20.0, 30.0], QUARTER, 0);
        place.interior = Some(vec![joaat("on")]);
        let mut m = a_mod(&["chair", "table"], vec![archetype("bar", "bar", Some(inside))], vec![place]);
        let mut left = Left::new();
        let (l, rooms, ..) = stands(&m, &mut left).unwrap();
        assert_eq!(l.len(), 2);
        // two metres along x become two along y, and the chair turns with the room
        near(&l[0].position, &[10.0, 22.0, 31.0]);
        near(&place::turned(l[0].rotation, [1.0, 0.0, 0.0]), &[0.0, 1.0, 0.0]);
        // the table is a quarter turn round in the room, so half a turn in all
        near(&l[1].position, &[9.0, 20.0, 30.0]);
        near(&place::turned(l[1].rotation, [1.0, 0.0, 0.0]), &[-1.0, 0.0, 0.0]);
        near(&[rooms[0].yaw, l[0].lod], &[90.0, 90.0]);
        assert_eq!(left.values().sum::<usize>(), 1, "{left:?}");

        // its collision goes with it, and other ground where the map goes
        for n in ["bar", "ground", "hi@ground", "door", "wall"] {
            m.collision.insert(n.into(), PathBuf::from(n));
        }
        for n in ["door", "wall"] {
            m.types.insert(joaat(n), archetype(n, n, None));
            m.models.insert(joaat(n), (n.into(), PathBuf::from(n)));
        }
        let spot = Spot { from: [10.0, 20.0, 30.0], at: [100.0, 200.0, 5.0], turn: 90.0 };
        // the wall's is in its model, and the door is in no map
        let (l, _) = solids(&m, &rooms, &HashSet::from([joaat("wall")]), spot, place::NOTHING, &mut left);
        assert_eq!(left.values().sum::<usize>(), 2, "{left:?}");
        assert_eq!(l.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["bar", "ground"]);
        near(&l[0].2.at, &[100.0, 200.0, 5.0]);
        near(&[l[0].2.turn], &[180.0]);
        assert_eq!(l[1].2, spot);
    }

    #[test]
    fn a_building_whose_collision_has_a_type_of_its_own_keeps_it() {
        let d = std::env::temp_dir().join(format!("vicerpf-mapmod-named-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // one floor on the GTA V map, one around a zero point, one beside the map
        let floors = [("house_col", [500.0, 900.0, 30.0]), ("shed_col", [0.0, 0.0, 1.0]), ("next_col", [580.0, 900.0, 30.0])];
        let mut m = a_mod(&["house"], Vec::new(), vec![entity("house", [500.0, 900.0, 30.0], [0.0, 0.0, 0.0, 1.0], 0)]);
        for (n, at) in floors {
            let path = d.join(format!("{n}.ybn"));
            std::fs::write(&path, crate::zbn::tests::box_at(at, [8.0, 6.0, 0.1])).unwrap();
            m.collision.insert(n.into(), path);
            // the type names the file, has no model and is in no map
            let kind = archetype(n, n, None);
            m.types.insert(kind.name, kind);
        }
        let spot = Spot { from: [500.0, 900.0, 30.0], at: [-2000.0, -5000.0, 4.0], turn: 90.0 };
        let map = ([-2010.0, -5010.0, 2.0], [-1990.0, -4990.0, 12.0]);
        let go = |m: &Mod, spot: Spot, map: Box3| {
            let mut left = Left::new();
            let (l, lost) = solids(m, &[], &HashSet::new(), spot, map, &mut left);
            assert_eq!(lost.len(), left.values().sum::<usize>());
            (l.into_iter().map(|x| x.0).collect::<Vec<_>>(), left.values().sum::<usize>())
        };
        assert_eq!(go(&m, spot, map), (vec!["house_col".to_string()], 2));
        let (low, high) = zbn::reaches(&std::fs::read(&m.collision["house_col"]).unwrap(), &spot.matrix()).unwrap();
        // the floor is in the middle of the house, a quarter turn round with it
        assert!((0..3).all(|k| (low[k] - [-2006.0, -5008.0, 3.9][k]).abs() < 0.01 && (high[k] - [-1994.0, -4992.0, 4.1][k]).abs() < 0.01), "{low:?} {high:?}");

        // a map at GTA V's zero point can't tell the two, so both stay out
        let home = Spot { from: [0.0; 3], ..spot };
        assert_eq!(go(&m, home, map), (Vec::new(), 3));
        // one that a map places, or that has a model, is that model's
        m.maps[0].entities.push(entity("house_col", [500.0, 900.0, 30.0], [0.0, 0.0, 0.0, 1.0], 0));
        assert_eq!(go(&m, spot, map), (Vec::new(), 3));
        m.maps[0].entities.pop();
        m.models.insert(joaat("house_col"), ("house_col".into(), PathBuf::from("house_col.ydr")));
        assert_eq!(go(&m, spot, map), (Vec::new(), 3));
        // a file that does not read is named later on, not only counted
        m.models.remove(&joaat("house_col"));
        std::fs::write(&m.collision["house_col"], b"no").unwrap();
        assert_eq!(go(&m, spot, map), (vec!["house_col".to_string()], 2));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_small_mod_can_not_ask_for_too_much() {
        let inside = Interior { entities: vec![entity("chair", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0); 1000], rooms: Vec::new(), portals: Vec::new(), flags: 0, zones: 0, sets: Vec::new() };
        let of = |n: usize| a_mod(&["chair"], vec![archetype("bar", "bar", Some(inside.clone()))], vec![entity("bar", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0); n]);
        assert_eq!(stands(&of(99), &mut Left::new()).unwrap().0.len(), 99_000);
        assert!(stands(&of(60_000), &mut Left::new()).is_err());

        // empty rooms are cheap, but the collision of each is a file of its own
        let empty = Interior { entities: Vec::new(), ..inside };
        let mut m = a_mod(&[], vec![archetype("bar", "bar", Some(empty))], vec![entity("bar", [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0); 5000]);
        m.collision.insert("bar".into(), PathBuf::from("bar"));
        let rooms = stands(&m, &mut Left::new()).unwrap().1;
        let (l, _) = solids(&m, &rooms, &HashSet::new(), Spot { from: [0.0; 3], at: [0.0; 3], turn: 0.0 }, place::NOTHING, &mut Left::new());
        assert_eq!(l.len(), 5000);
        assert!(not_too_much(l.iter().map(|_| 100), 0).unwrap_err().is::<TooLarge>());
        assert!(not_too_much([1 << 20; 512].into_iter(), 0).is_ok() && not_too_much([1 << 20; 513].into_iter(), 0).unwrap_err().is::<TooLarge>());
        assert!(not_too_much([u64::MAX; 2].into_iter(), 0).is_err());
        // the copies inside the props count too
        assert!(not_too_much([1 << 20; 256].into_iter(), 256 << 20).is_ok() && not_too_much([1 << 20; 256].into_iter(), 257 << 20).is_err());
        assert!(not_too_much(std::iter::empty(), 513 << 20).is_err());
    }

    #[test]
    fn it_warns_of_floors_with_nothing_under_them() {
        let of = |n: &str, all: f32, bare: f32| Floor { model: n.to_string(), size: [all, bare, all] };
        // little of it, or less than half
        let (falls, gap) = gaps(&[of("table", 12.0, 12.0), of("roof", 1600.0, 600.0), of("room", 90.0, 0.0), of("step", 9.0, 0.4)]);
        assert!(falls.is_none(), "{falls:?}");
        assert_eq!(gap.unwrap(), "some floor or roof has no collision right under it: table (12 of 12 square metres), roof (600 of 1600 square metres)");
        let (falls, gap) = gaps(&[of("table", 12.0, 12.0), of("yard", 1600.0, 900.0)]);
        let falls = falls.unwrap();
        assert!(falls.text.contains("yard") && !falls.text.contains("table") && gap.unwrap().contains("table"));
        // for scripts: which rule, and its numbers
        let models = serde_json::json!([{ "name": "yard", "all": 1600.0, "bare": 900.0, "bare_30cm": 1600.0 }]);
        assert_eq!(falls.json(), serde_json::json!({ "why": "bare_floor", "text": falls.text, "models": models }));
        // what is only further down than 30 cm is no reason
        assert!(matches!(gaps(&[of("room", 90.0, 0.0)]), (None, None)));
    }

    /// A model that is a floor of 10 m by 10 m, with nothing in it to stand on.
    fn a_floor() -> Piece {
        let p = [[-5.0, -5.0, 0.0], [5.0, -5.0, 0.0], [5.0, 5.0, 0.0], [-5.0, 5.0, 0.0]];
        let faces = vec![[p[0], p[1], p[2]], [p[0], p[2], p[3]]];
        Piece { name: "floor_1".into(), picture: String::new(), blocks: Vec::new(), virt: 0, offset: [0.0; 3], bounds: (p[0], p[2]), centre: [0.0; 3], radius: 8.0, solid: None, faces }
    }

    #[test]
    fn a_large_map_gets_its_spot_from_the_part_with_the_most_in_it() {
        let model = joaat("floor");
        let at = |x: f32| Stand { model, archetype: model, position: [x, 50.0, 2.0], rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 2], lod: 60.0 };
        let mut props = BTreeMap::from([(model, vec![a_floor()])]);
        let spot = Spot { from: [0.0; 3], at: [0.0; 3], turn: 0.0 };
        // one far off, and three together
        let stands = [at(-5000.0), at(30.0), at(40.0), at(50.0)];
        let around = ([-5005.0, 45.0, 2.0], [55.0, 55.0, 2.0]);
        let held = |x: f32| a_floor().faces.into_iter().map(move |f| f.map(|v| [v[0] + x, v[1] + 50.0, 2.0]));
        let go = |props: &_, held: &[Face]| go_in_part(&stands, &spot, props, &HashMap::new(), held, around);
        let all: Vec<Face> = [-5000.0, 30.0, 40.0, 50.0].into_iter().flat_map(held).collect();
        let [x, y, z] = go(&props, &all).unwrap();
        assert!((26.0..=54.0).contains(&x) && (46.0..=54.0).contains(&y) && z == 3.0, "{x} {y} {z}");
        // with nothing to stand on there, the next part is tried
        assert!(go(&props, &all[..2]).unwrap()[0] < -4990.0);
        assert_eq!(go(&props, &[]), None);
        props.clear();
        assert_eq!(go(&props, &all), None);
    }

    #[test]
    fn a_floor_is_looked_for_where_the_model_stands() {
        let m = a_mod(&["floor"], Vec::new(), Vec::new());
        let model = joaat("floor");
        let at = |x: f32, scale: [f32; 2]| Stand { model, archetype: model, position: [x, 0.0, 2.0], rotation: [0.0, 0.0, 0.0, 1.0], scale, lod: 60.0 };
        let props = BTreeMap::from([(model, vec![a_floor()])]);
        let spot = Spot { from: [0.0; 3], at: [100.0, 0.0, 0.0], turn: 90.0 };
        let near = |stands: &[Stand], held: &[Face]| {
            let l = floors(&m, stands, &spot, &props, held).unwrap();
            assert_eq!((l.len(), l[0].model.as_str()), (1, "floor"));
            (l[0].size[0].round(), l[0].size[1].round())
        };
        assert_eq!(near(&[at(0.0, [1.0; 2])], &[]), (100.0, 100.0));
        // so ground left out with --skip does not go unnoticed
        let (falls, _) = gaps(&floors(&m, &[at(0.0, [1.0; 2])], &spot, &props, &[]).unwrap());
        assert_eq!(falls.unwrap().why, Why::BareFloor);
        // ground under the first of two, 20 m apart along y after the turn
        let g = a_floor().faces.iter().map(|f| f.map(|v| [v[0] + 100.0, v[1], 1.5])).collect::<Vec<_>>();
        assert_eq!(near(&[at(0.0, [1.0; 2])], &g), (100.0, 0.0));
        assert_eq!(near(&[at(0.0, [1.0; 2]), at(20.0, [1.0; 2])], &g), (200.0, 100.0));
        // twice as wide
        let (all, bare) = near(&[at(0.0, [2.0, 1.0])], &g);
        assert!(all == 400.0 && (285.0..315.0).contains(&bare), "{all} {bare}");
    }

    #[test]
    fn a_part_away_from_the_models_zero_point_stands_where_it_was() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let s = Stand { model: 1, archetype: 1, position: [10.0, 20.0, 5.0], rotation: [0.0, 0.0, half, half], scale: [2.0, 3.0], lod: 60.0 };
        let spot = Spot { from: [10.0, 20.0, 5.0], at: [0.0; 3], turn: 30.0 };
        let (offset, p) = ([130.0, -40.0, 7.0], [1.0, 2.0, 3.0]);
        let part = Stand { position: there(&s, offset), ..s };
        let (a, b) = (put(&s, &spot, plus(offset, p)), put(&part, &spot, p));
        assert!((0..3).all(|k| (a[k] - b[k]).abs() < 1e-3), "{a:?} {b:?}");
        assert!((there(&s, offset)[2] - 26.0).abs() < 1e-3);
    }

    #[test]
    fn any_archetype_of_a_model_can_give_its_collision() {
        let mut m = a_mod(&["wall"], Vec::new(), Vec::new());
        m.collision.insert("floor".into(), PathBuf::from("floor.ybn"));
        let of = |name: &str, physics: u32| Archetype { physics, ..archetype(name, "wall", None) };
        let (bare, own, named) = (of("a", 0), of("wall", joaat("wall")), of("b", joaat("floor")));
        let file = Solid::File("floor", Path::new("floor.ybn"));
        assert_eq!(solid_of(&m, &[Some(&bare), Some(&named)], false), file);
        assert_eq!(solid_of(&m, &[Some(&named), Some(&bare)], true), file);
        assert_eq!(solid_of(&m, &[Some(&bare), Some(&own)], true), Solid::Model);
        assert_eq!(solid_of(&m, &[None], true), Solid::Model);
        // the .ytyp can name the model file and not the archetype
        assert_eq!(solid_of(&m, &[Some(&of("b", joaat("wall")))], true), Solid::Model);
        assert_eq!(solid_of(&m, &[Some(&bare)], true), Solid::Unused);
        assert_eq!(solid_of(&m, &[Some(&Archetype { asset: 0, ..of("a", 0) })], true), Solid::Unused);
        assert_eq!(solid_of(&m, &[Some(&own), None], false), Solid::None);
        // GTA V's own props name a group that has no file
        let group = of("a", joaat("walls"));
        assert_eq!(solid_of(&m, &[Some(&group)], true), Solid::Model);
        assert_eq!(solid_of(&m, &[Some(&group), Some(&named)], true), file, "a file that is there comes first");
        assert_eq!(solid_of(&m, &[Some(&group)], false), Solid::None);
        // a .yft that can break has its own, whatever its archetype names
        assert_eq!(solid_for(&m, joaat("wall"), &[Some(&bare)], true), Solid::Unused);
        m.models.insert(joaat("wall"), ("wall".into(), PathBuf::from("wall.YFT")));
        assert_eq!(solid_for(&m, joaat("wall"), &[Some(&bare)], true), Solid::Model);
        assert_eq!(solid_for(&m, joaat("wall"), &[Some(&bare)], false), Solid::None);
        let a = ([0.0; 3], [2.0; 3]);
        assert_eq!([apart(a, ([1.0; 3], [9.0; 3])), apart(a, ([1.0, 1.0, 62.0], [2.0, 2.0, 63.0])), apart(([1.0, 1.0, 62.0], [2.0, 2.0, 63.0]), a)], [0.0, 60.0, 60.0]);
    }

    #[test]
    fn what_is_see_through_is_known_by_its_shader() {
        let of = |name: &str, bucket: u8| shows_through(&ydr::Shader { name: joaat(name), bucket, textures: Vec::new(), body: false });
        assert_eq!([of("cutout_um", 3), of("trees", 3), of("default", 1)], [None; 3]);
        assert_eq!([of("decal_tnt", 2), of("glass", 0), of("cutout_fence", 3)], [Some(true); 3]);
        assert_eq!([of("default", 0), of("one_nobody_knows", 0)], [Some(false); 2]);
        let img = |alpha: u8| Image { width: 10, height: 10, kind: Px::Rgba8, px: (0..100).flat_map(|i| [9, 9, 9, if i < 5 { alpha } else { 255 }]).collect() };
        assert!(holes(&img(0)) && !holes(&img(200)));
    }

    #[test]
    fn a_folder_without_maps_says_why() {
        let d = std::env::temp_dir().join(format!("vicerpf-mapmod-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("stream")).unwrap();
        std::fs::write(d.join("dlc.rpf"), b"RPF7").unwrap();
        let why = |d: &Path| format!("{:#}", Mod::read(d, &[]).err().unwrap());
        assert!(why(&d).contains("out of its .rpf"), "{}", why(&d));
        std::fs::write(d.join("a.ymap"), b"nothing").unwrap();
        assert!(why(&d).contains("a.ymap"), "{}", why(&d));
        let mut made = Made::default();
        let e = made.put("CEntityDef", thing(joaat("wall"), [1.0, 2.0, 3.0], u32::MAX));
        let root = made.put("CMapData", vec![("name", V::N(7)), ("parent", V::N(0)), ("entities", V::P(vec![e])), ("carGenerators", V::P(vec![]))]);
        std::fs::write(d.join("stream").join("B.YMAP"), made.file(root)).unwrap();
        for f in ["Wall.ydr", "stream/wall.ydr", "wall.ybn", "wall.ytd", "old.ydd", "wall.yft", "cone.yft"] {
            std::fs::write(d.join(f), b"").unwrap();
        }
        assert!(Mod::read(&d, &["strea".into()]).is_err());
        assert_eq!(Mod::read(&d, &["Wall.ydr".into(), "a.ymap".into()]).unwrap().counts, [0, 1, 1, 0, 1, 2], "the wall and the cone, each a .yft");
        // only collision is kept in mind, by its name
        assert_eq!(Mod::read(&d, &["WALL.ybn".into(), "wall.ytd".into()]).unwrap().skipped, ["wall.ybn"]);
        assert_eq!(Mod::read(&d, &["wall.ytd".into()]).unwrap().skipped, [""; 0]);
        let m = Mod::read(&d, &[]).unwrap();
        assert_eq!((m.maps.len(), m.models.len(), m.collision.len(), m.textures.len(), m.others.len(), m.broken.len()), (1, 2, 1, 1, 1, 1));
        assert!(m.models[&joaat("wall")].1.to_string_lossy().to_lowercase().ends_with(".ydr"), "a .ydr before the .yft of its name");
        assert_eq!(stands(&m, &mut Left::new()).unwrap().0.len(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Each part of a `.yft` goes by its own shader, and the parts with a model of their own are counted.
    #[test]
    fn a_yft_is_taken_apart_like_a_model() {
        let d = std::env::temp_dir().join(format!("vicerpf-mapmod-yft-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (path, gate) = (d.join("gate.yft"), joaat("gate"));
        std::fs::write(&path, crate::yft::tests::see_through_in_part()).unwrap();
        let mut m = a_mod(&[], Vec::new(), Vec::new());
        m.models.insert(gate, ("gate".to_string(), path));
        let (names, lights) = wanted(&m, [gate].iter());
        assert_eq!((names, lights), (["paint", "tyre"].map(String::from).into(), [(gate, Vec::new())].into()));
        let mut pictures = Pictures { mods: 0, stored: HashMap::new(), made: HashMap::new(), files: BTreeMap::new(), lacking: BTreeSet::new() };
        let (mut left, mut notes) = (Left::new(), Vec::new());
        // no prop of the game to put it in, so the part that is not see-through goes no further than its picture
        let (made, _, rest) = pieces("set", &m, gate, &[None], &(Vec::new(), 0), &mut pictures, &mut left, &mut notes).unwrap();
        assert_eq!((made.len(), rest.len()), (0, 2), "{notes:?}");
        assert_eq!(left, [("triangles of glass, decals and other see-through parts".to_string(), 1)].into());
        assert_eq!(pictures.lacking, ["paint".to_string()].into());
        assert!(notes[0].starts_with("gate: 4 of its parts have a model of their own"), "{notes:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn pictures_get_a_size_of_the_game() {
        assert_eq!([fit(1024, 1024), fit(600, 300), fit(4, 4), fit(64, 512), fit(2048, 8), fit(900, 2000)], [(1024, 1024), (1024, 512), (128, 128), (128, 512), (2048, 1024), (2048, 2048)]);
        let img = Image { width: 2, height: 1, kind: Px::Rgba8, px: vec![200, 0, 0, 0, 0, 100, 0, 255] };
        assert_eq!(resized(&img, 2, 1), [200, 0, 0, 0, 100, 0]); // the same size, without its alpha
        let wide = resized(&img, 4, 1);
        assert_eq!(wide[..3], [150, 25, 0]); // its left edge goes over into the right one
        assert_eq!(wide.len(), 12);
        let deep = Image { width: 1, height: 1, kind: Px::Grey16, px: vec![0xFF, 0x80] };
        assert_eq!(resized(&deep, 1, 1), [0x80; 3]);
    }

    #[test]
    fn the_prop_gets_its_own_pictures() {
        let mut d = vec![0u8; 0x400];
        let ptr = |d: &mut Vec<u8>, at: usize, to: usize| d[at..at + 8].copy_from_slice(&(0x5000_0000 + to as u64).to_le_bytes());
        for (at, to) in [(0x10, 0x40), (0x50, 0x80), (0x80, 0xA0), (0xC0, 0x100), (0xB0, 0x140)] {
            ptr(&mut d, at, to);
        }
        d[0x101] = 3;
        for (i, slot) in [SHINE, DIFFUSE, BUMP].into_iter().enumerate() {
            d[0x108 + 8 * i..][..4].copy_from_slice(&slot.to_le_bytes());
            ptr(&mut d, 0x140 + 8 * i, 0x180 + 0x40 * i);
            ptr(&mut d, 0x1B0 + 0x40 * i, 0x280 + 0x40 * i);
        }
        let n = d.len();
        paint(&mut d, n, "my_map_t1_d").unwrap();
        let of = |d: &[u8], i: usize| {
            let o = 0x280 + 0x40 * i;
            (u64::from_le_bytes(d[o + 8..o + 16].try_into().unwrap()), u32::from_le_bytes(d[o - 8..o - 4].try_into().unwrap()))
        };
        assert_eq!([of(&d, 0), of(&d, 1), of(&d, 2)], [NO_SHINE, (name64("my_map_t1_d"), joaat("my_map_t1_d")), (name64(FLAT), joaat(FLAT))]);
        // two parameters with one record would paint the normal map over the picture
        ptr(&mut d, 0x1F0, 0x280);
        assert!(paint(&mut d, n, "x").is_err());
        d[0x101] = 1;
        assert!(paint(&mut d, n, "x").is_err());
    }

    #[test]
    fn names_of_props() {
        assert_eq!(stem("bar", "v_1_wall"), "bar_v_1_wall");
        assert_eq!(stem("bar", "wall (2)"), format!("bar_{:08x}", joaat("wall (2)")));
        assert_eq!(stem("bar", &"x".repeat(60)).len(), 12);
    }
}
