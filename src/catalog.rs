//! `vicerpf catalog items <game>`: every item the game names, by kind (`items`); `catalog peds`: the peds' base
//! fragments by kind (`peds`).
//! `vicerpf catalog weapons <game>`: the game's weapons from their metadata, `<weapon>/weaponinfo.zmt` of packs.rpf's
//! `packs/base/data/weapons/weapon_metadata.rpf`: each one's display name and base model.
//!
//! weaponinfo.zmt is PSIN data whose field names are not known; these were found from the data (docs/FORMAT.md,
//! "Weapons"): 0xBA466B50 holds the label, a key of the text table `idb_weapon` (0x63701876 is "Duke 1922"), and
//! 0x873EF899 the joaat of a model's name, the weapon's base model (the shortest) and its parts' (grips, barrels,
//! magazines), all in data.rpf's `models/weapons.rpf`. A weapon whose data names no label is not one a player
//! holds (vehicle weapons, animals, damage kinds such as drowning) and is listed with that reason.

use crate::Ctx;
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use vicerpf_core::hash::joaat;

const LABEL: &str = "_0xBA466B50";
const MODEL: &str = "_0x873EF899";

/// One weapon of the catalog.
pub struct Weapon {
    /// Its folder in weapon_metadata.rpf (weapon_pistol_service).
    pub id: String,
    pub label: Option<String>,
    /// Its base model's name (w_pi_duke_01), a `.zdr` or `.zft` in models/weapons.rpf (with _hi and _mid after it).
    pub model: Option<String>,
    /// That model's entry in models/weapons.rpf: the `_hi` one where there is one.
    pub entry: Option<String>,
}

/// The hex values (`0x` and 8 digits) of the elements named `tag` in `xml`, in order.
fn values(xml: &str, tag: &str) -> Vec<u32> {
    let open = format!("<{tag}>0x");
    xml.match_indices(&open).filter_map(|(i, _)| u32::from_str_radix(xml.get(i + open.len()..i + open.len() + 8)?, 16).ok()).collect()
}

/// The display name and base model of a weapon, from its weaponinfo XML.
fn weapon(id: &str, xml: &str, labels: &HashMap<u32, String>, models: &HashMap<u32, String>) -> Weapon {
    let label = values(xml, LABEL).into_iter().find_map(|h| labels.get(&h).cloned());
    let model = values(xml, MODEL).into_iter().filter_map(|h| models.get(&h)).min_by_key(|m| (m.len(), m.as_str())).cloned();
    Weapon { id: id.to_string(), label, model, entry: None }
}

/// The weapons of the game folder `game`, sorted by id.
pub fn weapons(ctx: &Ctx, exe: &Path, game: &Path) -> Result<Vec<Weapon>> {
    let ext = |x: &str| ctx.exe.platform.ext(x);
    let (table, e) = open_top(ctx, game, "data", &format!("data/lang/american_final.rpf/idb_weapon{}", ext("ldbmt")))?;
    let labels: HashMap<u32, String> = crate::texttable::entries(&table.read(&ctx.exe, &e.context("idb_weapon is not an entry")?)?)?.context("idb_weapon is not a text table")?.into_iter().collect();
    let (ma, _) = open_top(ctx, game, "data", "models/weapons.rpf")?;
    // the models' names without the level of detail after them (w_pi_duke_01_hi.zft: w_pi_duke_01), which is the
    // name the metadata gives, and each one's entry (the _hi one before the others)
    let mut models: HashMap<u32, String> = HashMap::new();
    let mut entries: HashMap<String, String> = HashMap::new();
    for e in &ma.entries {
        let n = ctx.name(e);
        let Some(stem) = n.strip_suffix(&ext("ft")).or_else(|| n.strip_suffix(&ext("dr"))) else { continue };
        let base = stem.trim_end_matches("_hi").trim_end_matches("_mid").to_string();
        if stem.ends_with("_hi") || !entries.contains_key(&base) {
            entries.insert(base.clone(), n.clone());
        }
        models.insert(joaat(&base), base);
    }
    let (meta, _) = open_top(ctx, game, "packs", "packs/base/data/weapons/weapon_metadata.rpf")?;
    let names = xml_names(exe)?;
    let lookup = |h: u32| names.get(&h).cloned();
    let dict = crate::psin::Dict(&lookup);
    let mut out = Vec::new();
    for e in &meta.entries {
        let name = ctx.name(e);
        let Some(id) = name.strip_suffix(&ext("mt")).and_then(|n| n.strip_suffix("/weaponinfo")) else { continue };
        let xml = crate::convert::psin_xml(&meta.read(&ctx.exe, e)?, &dict).with_context(|| format!("{name}"))?;
        let mut w = weapon(id, &xml, &labels, &models);
        w.entry = w.model.as_ref().and_then(|m| entries.get(m).cloned());
        out.push(w);
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// The model `name` as its file in `dir` (`convert::glb_file`): `convert` makes the glb of the entry `entry` in the folder
/// it is given and says where, and it is moved from there.
fn model_file(dir: &Path, name: &str, entry: &str, convert: impl FnOnce(&Path) -> Result<PathBuf>) -> Result<()> {
    let to = crate::convert::glb_file(dir, name)?;
    std::fs::rename(convert(&dir.join(".convert"))?, &to).with_context(|| format!("{name}: no glb from {entry}"))
}

/// `vicerpf catalog weapons`: a line a weapon (JSON with --json), then the counts; with `glb`, each named weapon's
/// model converted into that folder as `<id>.glb` (its textures in it), to make its picture from.
pub fn run(ctx: &Ctx, exe: &Path, game: &Path, glb: Option<&Path>) -> Result<()> {
    let ws = weapons(ctx, exe, game)?;
    if let Some(dir) = glb {
        let arch = open_top(ctx, game, "data", "models/weapons.rpf")?.0.label;
        for w in ws.iter().filter(|w| w.label.is_some()) {
            let Some(entry) = &w.entry else { continue };
            model_file(dir, &w.id, entry, |tmp| {
                crate::convert::run(ctx, exe, &format!("{}/{arch}/{entry}", game.display()), tmp, false, false, false, None)?;
                Ok(tmp.join(&arch).join(format!("{}.glb", crate::safe(entry))))
            })?;
        }
        let _ = std::fs::remove_dir_all(dir.join(".convert"));
    }
    for w in &ws {
        if ctx.json {
            println!("{}", serde_json::json!({ "id": w.id, "label": w.label, "model": w.model, "entry": w.entry, "reason": w.label.is_none().then_some("no label: not a weapon a player holds (a vehicle weapon, an animal or a kind of damage)") }));
        } else {
            match &w.label {
                Some(l) => println!("{}  {l}  {}", w.id, w.model.as_deref().unwrap_or("(no model named)")),
                None => println!("{}  (no label: not a weapon a player holds)", w.id),
            }
        }
    }
    let named = ws.iter().filter(|w| w.label.is_some()).count();
    let modelled = ws.iter().filter(|w| w.label.is_some() && w.model.is_some()).count();
    if ctx.json {
        println!("{}", serde_json::json!({ "weapons": ws.len(), "named": named, "with_model": modelled }));
    } else {
        println!("{} weapons: {named} with a name ({modelled} of them with a model), {} without (not held by a player)", ws.len(), ws.len() - named);
    }
    Ok(())
}

/// `vicerpf catalog items`: every item the game names, from the `idb_*` text tables of data.rpf's
/// `data/lang/american_final.rpf` (idb_weapon, idb_vehicle, idb_clothing, idb_shop_menu ...): the kind (the table's
/// name after idb_), the item's hash and its display name; then the count of each kind.
pub fn items(ctx: &Ctx, game: &Path) -> Result<()> {
    let (lang, _) = open_top(ctx, game, "data", "data/lang/american_final.rpf")?;
    let ext = ctx.exe.platform.ext("ldbmt");
    let mut counts: Vec<(String, usize)> = Vec::new();
    let mut tables: Vec<(String, &vicerpf_core::rpf::Entry)> = lang.entries.iter().filter_map(|e| { let n = ctx.name(e); n.strip_prefix("idb_").and_then(|k| k.strip_suffix(&ext)).map(|k| (k.to_string(), e)) }).collect();
    tables.sort_by(|a, b| a.0.cmp(&b.0));
    for (kind, e) in tables {
        let mut list = crate::texttable::entries(&lang.read(&ctx.exe, e)?)?.with_context(|| format!("idb_{kind} is not a text table"))?;
        list.sort_by(|a, b| a.1.cmp(&b.1));
        for (h, label) in &list {
            if ctx.json {
                println!("{}", serde_json::json!({ "kind": kind, "hash": format!("0x{h:08X}"), "label": label }));
            } else {
                println!("{kind}  0x{h:08X}  {label}");
            }
        }
        counts.push((kind, list.len()));
    }
    let total: usize = counts.iter().map(|c| c.1).sum();
    if ctx.json {
        println!("{}", serde_json::json!({ "items": total, "kinds": counts.iter().map(|(k, n)| (k.clone(), *n)).collect::<std::collections::BTreeMap<_, _>>() }));
    } else {
        println!("{total} items of {} kinds: {}", counts.len(), counts.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", "));
    }
    Ok(())
}

/// The kind of a ped by its fragment's name in metaped_fragments.rpf: the prefix the game's names follow.
fn ped_kind(name: &str) -> &'static str {
    const KINDS: [(&str, &str); 9] = [("crm_", "mammal"), ("crb_", "bird"), ("crf_", "fish"), ("crr_", "reptile"), ("cra_", "amphibian"), ("crc_", "crustacean"), ("cri_", "insect or spider"), ("a_c_", "animal"), ("ambient_", "human body")];
    KINDS.iter().find(|(p, _)| name.starts_with(p)).map_or("other", |k| k.1)
}

/// `vicerpf catalog peds`: the peds' base fragments of packs.rpf's `packs/base/models/metaped_fragments.rpf` (a ped
/// is one of them dressed with parts its kits list), each with its kind; with `glb`, each one converted into that
/// folder as `<name>.glb` to make its picture from.
pub fn peds(ctx: &Ctx, exe: &Path, game: &Path, glb: Option<&Path>) -> Result<()> {
    let (a, _) = open_top(ctx, game, "packs", "packs/base/models/metaped_fragments.rpf")?;
    let ext = ctx.exe.platform.ext("ft");
    let mut names: Vec<String> = a.entries.iter().map(|e| ctx.name(e)).filter(|n| n.ends_with(&ext)).collect();
    names.sort();
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for n in &names {
        let (stem, kind) = (n.trim_end_matches(&ext), ped_kind(n));
        *counts.entry(kind).or_default() += 1;
        if ctx.json {
            println!("{}", serde_json::json!({ "name": stem, "kind": kind }));
        } else {
            println!("{stem}  {kind}");
        }
        if let Some(dir) = glb {
            model_file(dir, stem, n, |tmp| {
                crate::convert::run(ctx, exe, &format!("{}/{}/{n}", game.display(), a.label), tmp, false, false, false, None)?;
                Ok(tmp.join(&a.label).join(format!("{}.glb", crate::safe(n))))
            })?;
        }
    }
    if let Some(dir) = glb {
        let _ = std::fs::remove_dir_all(dir.join(".convert"));
    }
    if ctx.json {
        println!("{}", serde_json::json!({ "peds": names.len(), "kinds": counts }));
    } else {
        println!("{} peds: {}", names.len(), counts.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", "));
    }
    Ok(())
}

/// The archives under levels.rpf's `levels/americas/<group>/` (props, interiors), nested ones included, as
/// (the folder after `<group>/`, the archive's file stem, the archive); `_metadata` archives (the archetypes) left out.
fn level_archives(ctx: &Ctx, game: &Path, group: &str) -> Result<Vec<(String, String, vicerpf_core::rpf::Archive)>> {
    let (top, _) = ctx.open(&format!("{}/levels.rpf", game.display()))?;
    let mut all = Vec::new();
    ctx.nested_all(top, &mut all);
    let key = format!("/levels/americas/{group}/");
    let mut out: Vec<_> = all
        .into_iter()
        .filter_map(|a| {
            let (folder, stem) = level_place(&a.label, &key)?;
            Some((folder, stem, a))
        })
        .collect();
    out.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    Ok(out)
}

/// An archive's (folder after `key`, file stem) when it lies directly in a folder under `key` and is not a `_metadata` one.
fn level_place(label: &str, key: &str) -> Option<(String, String)> {
    let (folder, file) = label.split_once(key)?.1.rsplit_once('/')?;
    let stem = file.strip_suffix(".rpf")?;
    (!stem.ends_with("_metadata") && !folder.contains(".rpf")).then(|| (folder.to_string(), stem.to_string()))
}

/// `vicerpf catalog props`: every prop model (`.zft` fragment or `.zdr` drawable) of the archives under levels.rpf's
/// `levels/americas/props/<category>/`, with its category and archive; with `glb`, each one converted into that folder
/// as `<name>.glb` to make its picture from.
pub fn props(ctx: &Ctx, exe: &Path, game: &Path, glb: Option<&Path>) -> Result<()> {
    let pf = ctx.exe.platform;
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    let mut n = 0;
    for (category, archive, a) in level_archives(ctx, game, "props")? {
        let mut models: Vec<String> = a.entries.iter().map(|e| ctx.name(e)).filter(|m| m.ends_with(&pf.ext("ft")) || m.ends_with(&pf.ext("dr"))).collect();
        models.sort();
        for m in &models {
            let (stem, kind) = m.rsplit_once('.').map_or((m.as_str(), ""), |(s, x)| (s, if x == pf.ext("ft").trim_start_matches('.') { "fragment" } else { "drawable" }));
            if ctx.json {
                println!("{}", serde_json::json!({ "name": stem, "category": category, "archive": archive, "kind": kind }));
            } else {
                println!("{stem}  {category}  {archive}  {kind}");
            }
            if let Some(dir) = glb {
                model_file(dir, stem, m, |tmp| {
                    crate::convert::run(ctx, exe, &format!("{}/{m}", a.label), tmp, false, false, false, None)?;
                    Ok(crate::modpack::files(tmp)?.into_iter().find(|(r, _)| r.ends_with(&format!("{}.glb", crate::safe(m)))).with_context(|| format!("no glb from {m}"))?.1)
                })?;
                let _ = std::fs::remove_dir_all(dir.join(".convert"));
            }
        }
        *counts.entry(category).or_default() += models.len();
        n += models.len();
    }
    if ctx.json {
        println!("{}", serde_json::json!({ "props": n, "categories": counts }));
    } else {
        println!("{n} props in {} categories: {}", counts.len(), counts.iter().map(|(k, c)| format!("{c} {k}")).collect::<Vec<_>>().join(", "));
    }
    Ok(())
}

/// `vicerpf catalog interiors`: every interior, an archive under levels.rpf's `levels/americas/interiors/<kind>/`
/// (unique or instanced), with its count of models; with `glb`, all its models in one `<name>.glb` in that folder,
/// to make its picture from.
pub fn interiors(ctx: &Ctx, exe: &Path, game: &Path, glb: Option<&Path>) -> Result<()> {
    let pf = ctx.exe.platform;
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    let mut n = 0;
    for (kind, name, a) in level_archives(ctx, game, "interiors")? {
        let models = a.entries.iter().filter(|e| ctx.name(e).ends_with(&pf.ext("dr"))).count();
        if ctx.json {
            println!("{}", serde_json::json!({ "name": name, "kind": kind, "models": models }));
        } else {
            println!("{name}  {kind}  {models} models");
        }
        if let Some(dir) = glb {
            std::fs::create_dir_all(dir)?;
            if let Err(e) = crate::convert::all_models(ctx, exe, &a, &name, dir) {
                eprintln!("{name}: no picture: {e:#}");
            }
        }
        *counts.entry(kind).or_default() += 1;
        n += 1;
    }
    if ctx.json {
        println!("{}", serde_json::json!({ "interiors": n, "kinds": counts }));
    } else {
        println!("{n} interiors: {}", counts.iter().map(|(k, c)| format!("{c} {k}")).collect::<Vec<_>>().join(", "));
    }
    Ok(())
}

/// One entry of `catalog export`, in the form ViceHook's runtime catalogs (W18) use: `key` is the id the game takes
/// for it (8 hex digits for a joaat, 16 for a name64), `id` its internal name where known, `label` the joaat of its
/// text (8 hex digits) and `name` that text in English; a part's and a paint's `slot` is the joaat of its slot,
/// `models` the vehicles whose vehicleinfo names it (none for a common part) and `values` a step's sizes.
#[derive(Debug, PartialEq)]
pub struct Item {
    pub kind: &'static str,
    pub key: String,
    pub id: String,
    pub label: String,
    pub name: String,
    pub slot: String,
    pub models: Vec<String>,
    pub values: Vec<(String, f64)>,
}

/// The kinds `catalog export` writes, in order.
pub const KINDS: [&str; 8] = ["weapon", "vehicle", "ped", "clothing", "kit", "part", "paint", "shopitem"];

/// The member of a vehicle's metadata that holds its item key, and of a part record its label.
const VEHICLE_ITEM: &str = "_0x73B59518";

/// The groups of the item database (catalog_sp.zmt) the export takes, as the game reads them at runtime.
const GROUPS: [(u32, &str); 3] = [(0xE68A_4A98, "weapon"), (0xC228_6F01, "clothing"), (0xB9B4_0A57, "kit")];

/// `rest` inside the top archive `top` of `game` (`packs`, `data`): `top.rpf`, else the PS5 build's `top_concat.rpf`.
pub(crate) fn open_top(ctx: &Ctx, game: &Path, top: &str, rest: &str) -> Result<(vicerpf_core::rpf::Archive, Option<vicerpf_core::rpf::Entry>)> {
    ctx.open(&format!("{}/{top}.rpf/{rest}", game.display())).or_else(|first| ctx.open(&format!("{}/{top}_concat.rpf/{rest}", game.display())).map_err(|_| first))
}

/// The `idb_*` text tables of 1.0.2.1, found by their names' hashes so no name list is needed.
const IDB: [&str; 22] = ["ammo", "bundle", "clothing", "commodity", "consumable", "container", "core_item", "cosmetic", "currency", "document", "fee", "narration", "phone_mod", "shop_menu", "tool", "valuable", "vehicle", "vehicle_weaponspec", "vehiclemod", "weapon", "weapon_decoration", "weapon_mod"];

/// `idb_<table>` for the entry name hash of a table of IDB.
pub(crate) fn idb_name(hash: u64) -> Option<String> {
    IDB.iter().map(|t| format!("idb_{t}")).find(|n| vicerpf_core::hash::name64(n) == hash)
}

/// The vehicle folders of vehicle_metadata.rpf, so they are found with no name list (src/catalog_vehicles.txt).
const VEHICLES: &str = include_str!("catalog_vehicles.txt");

/// The names of VEHICLES.
pub(crate) fn vehicle_names() -> impl Iterator<Item = &'static str> {
    VEHICLES.lines().filter(|l| !l.starts_with('#') && !l.is_empty())
}

/// The `idb_*` text tables of american_final.rpf (data.rpf, or the PS5 build's data_concat.rpf) as (table, key -> text):
/// those of IDB and any other the name list names.
fn idbs(ctx: &Ctx, game: &Path) -> Result<Vec<(String, HashMap<u32, String>)>> {
    let (lang, _) = open_top(ctx, game, "data", "data/lang/american_final.rpf")?;
    let ext = ctx.exe.platform.ext("ldbmt");
    let known: HashMap<u64, &str> = IDB.iter().map(|t| (vicerpf_core::hash::name64(&format!("idb_{t}")), *t)).collect();
    let mut out = Vec::new();
    for e in &lang.entries {
        let n = ctx.name(e);
        let Some(table) = n.strip_prefix("idb_").and_then(|t| t.strip_suffix(&ext)).or_else(|| known.get(&e.name).copied()) else { continue };
        let list = crate::texttable::entries(&lang.read(&ctx.exe, e)?)?.with_context(|| format!("idb_{table} is not a text table"))?;
        out.push((table.to_string(), list.into_iter().collect()));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// The vehicles of vehicle_metadata.rpf (`meta`): each folder with a vehicleinfo and that entry, sorted by name, the
/// folder named by the name list or by VEHICLES.
pub(crate) fn vehicle_folders<'a>(ctx: &Ctx, meta: &'a vicerpf_core::rpf::Archive) -> Vec<(String, &'a vicerpf_core::rpf::Entry)> {
    let info = format!("/vehicleinfo{}", ctx.exe.platform.ext("mt"));
    let built_in: HashMap<u64, &str> = vehicle_names().map(|v| (vicerpf_core::hash::name64(&format!("{v}/vehicleinfo")), v)).collect();
    let mut vs: Vec<(String, &vicerpf_core::rpf::Entry)> = meta
        .entries
        .iter()
        .filter_map(|e| ctx.name(e).strip_suffix(&info).map(str::to_string).or_else(|| built_in.get(&e.name).map(|v| v.to_string())).map(|f| (f, e)))
        .collect();
    vs.sort_by(|a, b| a.0.cmp(&b.0));
    vs.dedup_by(|b, a| a.0 == b.0);
    vs
}

/// A hash as the XML shows it: `0x` and 8 hex digits, or the name the hash has when the dictionary knows it.
fn hash_value(v: &str) -> Option<u32> {
    match v.strip_prefix("0x") {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => Some(joaat(v)),
    }
}

/// The members this file looks for in XML by name, as the Xbox build's executable spells them.
const MEMBERS: [&str; 5] = ["name", "slot", "width", "kEY", "Group"];

/// `joaat_names`, with MEMBERS as they are written there: joaat ignores case, and the PS5 build's executable spells some
/// another way (`Name`) or does not have them.
fn xml_names(exe: &Path) -> Result<HashMap<u32, String>> {
    let mut names = crate::convert::joaat_names(exe)?;
    names.extend(MEMBERS.map(|t| (joaat(t), t.to_string())));
    Ok(names)
}

/// The (key, group) of each item of the item database's XML: a `<kEY>` with a `<Group>` after it in the same item.
fn catalog_items(xml: &str) -> Vec<(u32, u32)> {
    let (key_tag, group_tag) = ("<kEY>", "<Group>");
    let value = |at: usize| xml[at..].split('<').next().and_then(hash_value);
    let mut out = Vec::new();
    for (i, _) in xml.match_indices(group_tag) {
        let Some(k) = xml[..i].rfind(key_tag) else { continue };
        // the key belongs to this item when no other item starts between them
        if xml[k..i].contains("<Item") {
            continue;
        }
        if let (Some(key), Some(group)) = (value(k + key_tag.len()), value(i + group_tag.len())) {
            out.push((key, group));
        }
    }
    out
}

/// The part records of a vehicle part catalogue's XML (items of type 0x0CAEF606): (part id, slot, label), the label 0
/// where the record gives none.
fn part_records(xml: &str) -> Vec<(u32, u32, u32)> {
    let first = |chunk: &str, tag: &str| -> Option<u32> {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        let i = chunk.find(&open)? + open.len();
        hash_value(&chunk[i..i + chunk[i..].find(&close)?])
    };
    let mut chunks = xml.split("<Item type=\"_0x0CAEF606\">");
    chunks.next();
    chunks
        .filter_map(|c| {
            let c = &c[..c.find("<Item type=").unwrap_or(c.len())];
            Some((first(c, "name")?, first(c, "slot")?, first(c, VEHICLE_ITEM).unwrap_or(0)))
        })
        .collect()
}

/// Every hex value (`0x` and 8 digits) of `xml` that is a value, not part of a member's name (`_0x51019114`).
fn hex_values(xml: &str) -> impl Iterator<Item = u32> + '_ {
    let b = xml.as_bytes();
    xml.match_indices("0x").filter_map(move |(i, _)| {
        let h = b.get(i + 2..i + 10)?;
        let ok = (i == 0 || b[i - 1] != b'_') && h.iter().all(u8::is_ascii_hexdigit) && !b.get(i + 10).is_some_and(u8::is_ascii_hexdigit);
        ok.then(|| u32::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()).flatten()
    })
}

/// The steps of a vehicle metadata file's XML: each part record (0x0CAEF606) whose `_0x61E1E572` names a record of
/// type 0x9A172293 in the same file, with that record's numbers as (member, value), the member in lower case hex
/// (`3d37e0df`) or by its name (`width`).
fn step_records(xml: &str) -> Vec<(u32, Vec<(String, f64)>)> {
    let hex = |v: &str| v.strip_prefix("0x").and_then(|h| u32::from_str_radix(h, 16).ok());
    let mut steps = Vec::new();
    let mut records: HashMap<u32, Vec<(String, f64)>> = HashMap::new();
    for c in xml.split("<Item type=\"").skip(1) {
        let c = &c[..c.find("<Item type=").unwrap_or(c.len())];
        let Some(name) = c.find("<name>").and_then(|i| c[i + 6..].split('<').next()).and_then(hex) else { continue };
        if c.starts_with("_0x0CAEF606\"") {
            if let Some(r) = c.find("<_0x61E1E572 n=\"1\">").and_then(|i| c[i..].split("<Item>").nth(1)).and_then(|t| t.split('<').next()).and_then(hex) {
                steps.push((name, r));
            }
        } else if c.starts_with("_0x9A172293\"") {
            // `<member>number</member>`, one a line; a member with attributes (`hex="1"`) is bytes, not a number
            let v = c.lines().filter_map(|l| {
                let l = l.trim().strip_prefix('<')?;
                let (tag, rest) = l.split_once('>')?;
                let n: f64 = rest.split('<').next()?.parse().ok()?;
                (tag != "name" && !tag.contains(' ')).then(|| (tag.strip_prefix("_0x").map_or(tag.to_string(), str::to_ascii_lowercase), n))
            });
            records.insert(name, v.collect());
        }
    }
    steps.into_iter().filter_map(|(id, r)| Some((id, records.get(&r)?.clone()))).collect()
}

/// Every entry of the kinds `catalog export` writes (KINDS), from the files the game reads them from at runtime:
/// - weapon, clothing and kit: the items of those groups of the item database (`catalog_sp.zmt` of story000.rpf),
///   keyed by their item key, which is also their text's label, named from the `idb_*` tables where one has it;
/// - vehicle: each folder of vehicle_metadata.rpf with a vehicleinfo, keyed by the name64 of its name, labelled with
///   the item key its metadata holds;
/// - ped: each kit file of character_kits_streamed.rpf (the game's ped models), keyed by the name64 of its name;
/// - part and paint: the records of vehicle_metadata.rpf's common_vehicle and lights_and_vehicleinfo (the part
///   catalogue, 4709429e5ea758d5 at runtime), keyed by their part id, with their slot and label (also from data.rpf's
///   common_vehicle, which labels more of them); a paint is a part of a slot paint1_premix to paint5_premix;
/// - shopitem: idb_shop_menu.
pub fn export_items(ctx: &Ctx, exe: &Path, game: &Path) -> Result<Vec<Item>> {
    let hex8 = |h: u32| format!("{h:08x}");
    let item = |kind, key: String, id: String, label: String, name: String| Item { kind, key, id, label, name, slot: String::new(), models: Vec::new(), values: Vec::new() };
    let tables = idbs(ctx, game)?;
    let text = |h: u32| tables.iter().find_map(|(_, m)| m.get(&h).cloned()).unwrap_or_default();
    let mut out = Vec::new();
    let names = xml_names(exe)?;
    let lookup = |h: u32| names.get(&h).cloned();
    let dict = crate::psin::Dict(&lookup);
    // weapons, clothing and kits: the item database, by group
    let items = database_items(ctx, game, &dict)?;
    for (g, kind) in GROUPS {
        out.extend(items.iter().filter(|i| i.1 == g).map(|&(k, _)| item(kind, hex8(k), String::new(), hex8(k), text(k))));
    }
    // vehicles: a folder of vehicle_metadata.rpf with a vehicleinfo each, labelled with the item key it holds
    let vehicles: HashMap<u32, String> = tables.iter().find(|t| t.0 == "vehicle").map(|t| t.1.clone()).unwrap_or_default();
    let (meta, _) = open_top(ctx, game, "packs", "packs/base/data/vehicles/vehicle_metadata.rpf")?;
    let mt = ctx.exe.platform.ext("mt");
    let xml_of = |a: &vicerpf_core::rpf::Archive, e: &vicerpf_core::rpf::Entry, what: &str| -> String {
        // a file that does not read is kept, without what it would give
        a.read(&ctx.exe, e).and_then(|d| crate::pso::to_xml(&d, e.virt, &dict)).map(Option::unwrap_or_default).unwrap_or_else(|err| {
            eprintln!("warning: {what}: {err:#}");
            String::new()
        })
    };
    // the models naming each hex value, for a part's `models`
    let mut named: HashMap<u32, Vec<String>> = HashMap::new();
    let folders = vehicle_folders(ctx, &meta);
    for (folder, e) in &folders {
        let (folder, xml) = (folder.clone(), xml_of(&meta, e, folder));
        for h in hex_values(&xml) {
            let v = named.entry(h).or_default();
            if v.last() != Some(&folder) {
                v.push(folder.clone());
            }
        }
        let key = values(&xml, VEHICLE_ITEM).into_iter().find(|h| vehicles.contains_key(h));
        let (label, name) = key.map_or((String::new(), String::new()), |h| (hex8(h), vehicles[&h].clone()));
        out.push(item("vehicle", format!("{:016x}", vicerpf_core::hash::name64(&folder)), folder, label, name));
    }
    // peds: the kit files, the game's ped models
    let (kits, _) = open_top(ctx, game, "packs", "packs/base/data/character_kits_streamed.rpf")?;
    let kit = ctx.exe.platform.ext("kit");
    // keyed by the entry's own name64, which is the model's, so a kit the name list does not name keeps its key
    let mut peds: Vec<(u64, String)> = kits.entries.iter().filter(|e| ctx.name(e).ends_with(&kit)).map(|e| {
        let n = ctx.name(e);
        let stem = n.strip_suffix(&kit).unwrap_or(&n);
        let named = !(stem.len() == 16 && stem.bytes().all(|b| b.is_ascii_hexdigit()));
        (e.name, if named { stem.to_string() } else { String::new() })
    }).collect();
    peds.sort();
    out.extend(peds.into_iter().map(|(h, p)| item("ped", format!("{h:016x}"), p, String::new(), String::new())));
    // parts and paints: the part catalogue
    let mut parts: std::collections::BTreeMap<u32, (u32, u32)> = std::collections::BTreeMap::new();
    for f in ["common_vehicle", "lights_and_vehicleinfo"] {
        // by its name's hash, so no name list is needed
        let e = meta.entries.iter().find(|e| e.name == vicerpf_core::hash::name64(f)).with_context(|| format!("vehicle_metadata.rpf has no {f}{mt}"))?;
        for (id, slot, label) in part_records(&xml_of(&meta, e, f)) {
            let p = parts.entry(id).or_insert((slot, label));
            if p.1 == 0 {
                p.1 = label;
            }
        }
    }
    if let Ok((d, Some(e))) = open_top(ctx, game, "data", &format!("data/vehicles/common_vehicle{mt}")) {
        for (id, _, label) in part_records(&xml_of(&d, &e, "data/vehicles/common_vehicle")) {
            if let Some(p) = parts.get_mut(&id).filter(|p| p.1 == 0) {
                p.1 = label;
            }
        }
    }
    // the step presets (wheel sizes, rim sizes, widths ...) of every other file of vehicle_metadata.rpf; a step keeps
    // the members that differ between the steps of its slot, which are its sizes
    let mut steps: HashMap<u32, Vec<(String, f64)>> = HashMap::new();
    for e in meta.entries.iter().filter(|e| !folders.iter().any(|f| std::ptr::eq(f.1, *e))) {
        if let Ok(Some(xml)) = meta.read(&ctx.exe, e).and_then(|d| crate::pso::to_xml(&d, e.virt, &dict)) {
            steps.extend(step_records(&xml));
        }
    }
    let mut by_slot: HashMap<u32, Vec<u32>> = HashMap::new();
    for id in steps.keys() {
        if let Some(p) = parts.get(id) {
            by_slot.entry(p.0).or_default().push(*id);
        }
    }
    for ids in by_slot.values() {
        let first = steps[&ids[0]].clone();
        let differ: Vec<String> = first.iter().filter(|(m, v)| ids.iter().any(|i| steps[i].iter().find(|s| &s.0 == m).map(|s| s.1) != Some(*v))).map(|(m, _)| m.clone()).collect();
        for i in ids {
            steps.get_mut(i).unwrap().retain(|m| differ.contains(&m.0));
        }
    }
    let paints: Vec<u32> = (1..=5).map(|i| joaat(&format!("paint{i}_premix"))).collect();
    for (id, (slot, label)) in parts {
        let kind = if paints.contains(&slot) { "paint" } else { "part" };
        let (label, name) = if label == 0 { (String::new(), String::new()) } else { (hex8(label), text(label)) };
        let (models, values) = (named.get(&id).cloned().unwrap_or_default(), if by_slot.contains_key(&slot) { steps.remove(&id).unwrap_or_default() } else { Vec::new() });
        out.push(Item { slot: hex8(slot), models, values, ..item(kind, hex8(id), String::new(), label, name) });
    }
    // shop items: idb_shop_menu
    if let Some((_, m)) = tables.iter().find(|t| t.0 == "shop_menu") {
        let mut v: Vec<(&u32, &String)> = m.iter().collect();
        v.sort();
        out.extend(v.into_iter().map(|(&h, t)| item("shopitem", hex8(h), String::new(), hex8(h), t.clone())));
    }
    Ok(out)
}

/// The archives of levels.rpf that hold the vehicles' models, found by their names' hashes (src/catalog_vehicle_archives.txt).
const VEHICLE_ARCHIVES: &str = include_str!("catalog_vehicle_archives.txt");

/// The names of the archives in levels.rpf/levels/americas/vehicles, without `.rpf`.
pub(crate) fn vehicle_archives() -> impl Iterator<Item = &'static str> {
    VEHICLE_ARCHIVES.lines().filter(|l| !l.starts_with('#') && !l.is_empty())
}

/// The prop archives of levels.rpf (levels/americas/props/<x>.rpf) whose props are weapons' models, from vicerpf's own
/// name list.
const WEAPON_PROPS: [&str; 7] = ["tools/am_tools", "furniture/am_kitchen_utensils", "recreational/am_sport", "level_design/am_ld_mission", "level_design/am_ld_pickups", "level_design/am_ld_ped", "electronics/am_electronics"];

/// The weapons' model names, so their parts are found with no name list (src/catalog_weapon_models.txt).
const WEAPON_MODELS: &str = include_str!("catalog_weapon_models.txt");

/// The vehicles' wheel models, so their `_hi` models are taken with no name list (src/catalog_wheels.txt).
const WHEEL_MODELS: &str = include_str!("catalog_wheels.txt");

/// The longest side `catalog glb` leaves a texture at.
const THUMB_SIDE: u32 = 512;

/// The texts of the elements named `tag` in `xml`: `0x...` or a name the dictionary knows.
fn texts<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}>");
    xml.match_indices(&open).filter_map(|(i, _)| xml[i + open.len()..].split('<').next()).collect()
}

/// The vehicle model entry of the catalog key `key` (the name64 of its vehicle_metadata folder): `<folder>_hi.zft` in
/// one of the vehicle archives of levels.rpf.
fn vehicle_model(ctx: &Ctx, game: &Path, key: u64) -> Result<(String, Vec<String>)> {
    let (meta, _) = open_top(ctx, game, "packs", "packs/base/data/vehicles/vehicle_metadata.rpf")?;
    let folder = vehicle_folders(ctx, &meta).into_iter().map(|f| f.0).find(|f| vicerpf_core::hash::name64(f) == key).with_context(|| format!("no vehicle has the key {key:016x}"))?;
    vehicle_archives()
        .map(|a| (format!("{}/levels.rpf/levels/americas/vehicles/{a}.rpf/{folder}_hi{}", game.display(), ctx.exe.platform.ext("ft")), a))
        .find(|(p, _)| matches!(ctx.open(p), Ok((_, Some(_)))))
        // the names `convert` finds the vehicle's wheels and paint by
        .map(|(p, _)| (p, WHEEL_MODELS.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).map(str::to_string).collect()))
        .with_context(|| format!("vehicle {folder} ({key:016x}) has no model {folder}_hi in the vehicle archives"))
}

/// The metapeds archives of packs.rpf's `packs/base/models/`, which hold the drawables (`.zdd`) peds are dressed with.
pub(crate) const METAPEDS: [&str; 33] = ["a", "animals", "b", "c", "cutscene_a_f", "cutscene_g_l", "cutscene_m_r", "cutscene_s_z", "d", "e", "f", "g", "h", "hair", "hand", "head_fb", "head_fo", "head_fr", "head_mb", "head_mo", "head_mr", "j", "l", "m", "n", "p", "player", "r", "s", "t", "u", "v", "w"];

/// The joaat hash in the child `tag` of a kit's record, written as 0x and hex digits or as the name itself.
pub(crate) fn kit_hash(n: roxmltree::Node, tag: &str) -> Option<u32> {
    kit_text_hash(n.children().find(|c| c.has_tag_name(tag))?.text()?)
}

/// The joaat hash a kit's text is: 0x and hex digits, or a name.
fn kit_text_hash(t: &str) -> Option<u32> {
    t.strip_prefix("0x").map_or(Some(joaat(t)), |h| u32::from_str_radix(h, 16).ok())
}

/// The name64 of the first drawable under a kit's record (0x41ACF8EB, written as its 8 bytes), None for 0.
fn kit_drawable(n: roxmltree::Node) -> Option<u64> {
    let t = n.descendants().find(|c| c.has_tag_name("_0x41ACF8EB"))?.text()?;
    let b: Vec<u8> = (0..t.len()).step_by(2).filter_map(|i| u8::from_str_radix(t.get(i..i + 2)?, 16).ok()).collect();
    Some(u64::from_le_bytes(b.try_into().ok()?)).filter(|&d| d != 0)
}

/// A kit's parts (0xF795E8BA) by the joaat of their names (0x65121749).
fn kit_parts<'a, 'i>(doc: &'a roxmltree::Document<'i>) -> HashMap<u32, roxmltree::Node<'a, 'i>> {
    let mut parts = HashMap::new();
    for n in doc.descendants().filter(|n| n.attribute("type") == Some("_0xF795E8BA")) {
        if let Some(k) = kit_hash(n, "_0x65121749") {
            parts.entry(k).or_insert(n);
        }
    }
    parts
}

/// The drawable of a kit's part, by name64. A part lists its shapes (0xEBACF18C, each with its name in 0x3EADDCD7): the
/// one asked for, or `Base`, or the first with a drawable. A part with none is a style of another part (0x080EEC39),
/// which can be a style of a third, and takes that one's.
fn part_drawable(parts: &HashMap<u32, roxmltree::Node>, key: u32, shape: u32) -> Option<u64> {
    let mut at = key;
    // no chain is longer than the kit has parts, unless it is a ring
    for _ in 0..parts.len() {
        let p = *parts.get(&at)?;
        let shapes: Vec<_> = p.children().find(|c| c.has_tag_name("_0xEBACF18C")).into_iter().flat_map(|l| l.children().filter(|c| c.is_element())).collect();
        let named = |h: u32| shapes.iter().find(|s| kit_hash(**s, "_0x3EADDCD7") == Some(h)).and_then(|s| kit_drawable(*s));
        if let Some(d) = named(shape).or_else(|| named(joaat("Base"))).or_else(|| shapes.iter().find_map(|s| kit_drawable(*s))) {
            return Some(d);
        }
        at = kit_hash(p, "_0x080EEC39")?;
    }
    None
}

/// The drawables a kit wears, by name64. The kit's outfits (0x9BCF5F90) are lists (0xFB5BB20D) of parts by the joaat of
/// their names. The one worn is the first tagged as a `character`, or else the first. A person's names more outfits of
/// the kit in its list, a head and a body, which are worn too. None is something the kit does not have, or a part of an
/// animal with no drawable; a character's part with none (a skin tone, makeup, no hat) is left out. With them, whether
/// the kit is a person's: it has a `character`.
fn kit_drawables(xml: &str) -> Result<(Vec<Option<u64>>, bool)> {
    let doc = roxmltree::Document::parse(xml).context("the kit's XML")?;
    let parts = kit_parts(&doc);
    let lists: Vec<_> = doc.descendants().find(|n| n.has_tag_name("_0x9BCF5F90")).into_iter().flat_map(|o| o.descendants().filter(|n| n.has_tag_name("_0xFB5BB20D"))).collect();
    // a tag is its name (0x6098A50E) and its values (0x063FA3F2)
    let is_character = |l: &roxmltree::Node| {
        let tags = l.parent().and_then(|o| o.children().find(|c| c.has_tag_name("_0x12F85293")));
        tags.into_iter().flat_map(|t| t.children()).any(|t| kit_hash(t, "_0x6098A50E") == Some(joaat("kittype")) && t.descendants().filter_map(|v| v.text()).any(|v| kit_text_hash(v) == Some(joaat("character"))))
    };
    let character = lists.iter().position(is_character);
    let mut out = Vec::new();
    let mut worn = std::collections::HashSet::new();
    let mut todo: Vec<_> = lists.get(character.unwrap_or(0)).into_iter().copied().collect();
    while let Some(list) = todo.pop() {
        if !worn.insert(list.id()) {
            continue;
        }
        for i in list.children().filter(|i| i.is_element()) {
            let Some(key) = kit_hash(i, "_0x65121749") else {
                out.push(None);
                continue;
            };
            let other = || lists.iter().find(|l| l.parent().and_then(|o| kit_hash(o, "_0x65121749")) == Some(key));
            if parts.contains_key(&key) {
                let d = part_drawable(&parts, key, kit_hash(i, "_0x3EADDCD7").unwrap_or(0));
                out.extend((d.is_some() || character.is_none()).then_some(d));
            } else if let Some(o) = other() {
                todo.push(*o);
            } else {
                out.push(None);
            }
        }
    }
    Ok((out, character.is_some()))
}

/// The drawable of a player kit's part `key`, by name64. A shop's item is a part with no drawable of its own: it names
/// the part it is a style of. None when the kit has no such part.
fn item_drawable(xml: &str, key: u32) -> Result<Option<u64>> {
    let doc = roxmltree::Document::parse(xml).context("the kit's XML")?;
    Ok(part_drawable(&kit_parts(&doc), key, joaat("Base")))
}

/// The drawables of the ped `key` (a kit of character_kits_streamed.rpf by its name64): what `kit_drawables` says it
/// wears, as paths of the metapeds archives. An animal's are its body, head, eyes, teeth and fur; a person's their body,
/// head, hair and clothes. A ped with something missing gets no model rather than some of one. With them, whether it is
/// a person.
fn ped_drawables(ctx: &Ctx, exe: &Path, game: &Path, key: u64) -> Result<(Vec<String>, bool)> {
    let xml = kit_xml(ctx, exe, game, key)?.with_context(|| format!("no ped has the key {key:016x}"))?;
    let (worn, person) = kit_drawables(&xml)?;
    let want: Vec<u64> = worn.into_iter().collect::<Option<_>>().filter(|w: &Vec<u64>| !w.is_empty()).with_context(|| format!("ped {key:016x}: its kit has no outfit, or names a part that is not in it"))?;
    Ok((metaped_paths(ctx, game, &want).with_context(|| format!("ped {key:016x}"))?, person))
}

/// Refuses a ped's model with nothing to see in it. Some kits wear only a hidden polygon of two triangles, and one
/// person's is a mask and nothing under it (26 cm). The fewest triangles in a real one are 899, and a baby is 63 cm.
fn has_a_body(glb: &[u8], person: bool) -> Result<()> {
    let len = u32::from_le_bytes(glb[12..16].try_into()?) as usize;
    let j: serde_json::Value = serde_json::from_slice(&glb[20..20 + len])?;
    let (mut triangles, mut lo, mut hi) = (0, [f64::MAX; 3], [f64::MIN; 3]);
    for p in j["meshes"].as_array().into_iter().flatten().flat_map(|m| m["primitives"].as_array().into_iter().flatten()) {
        let accessor = |v: &serde_json::Value| v.as_u64().map_or(&serde_json::Value::Null, |i| &j["accessors"][i as usize]);
        triangles += accessor(&p["indices"])["count"].as_u64().unwrap_or(0) / 3;
        let at = accessor(&p["attributes"]["POSITION"]);
        for k in 0..3 {
            lo[k] = lo[k].min(at["min"][k].as_f64().unwrap_or(f64::MAX));
            hi[k] = hi[k].max(at["max"][k].as_f64().unwrap_or(f64::MIN));
        }
    }
    let side = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max);
    anyhow::ensure!(triangles >= 100 && (!person || side >= 0.4), "its kit has no body to draw: {triangles} triangles, {:.0} cm at most", side * 100.0);
    Ok(())
}

/// The entry that holds the skeleton of the ped `key`: the fragment (0x93124EBD) its definition in metapeds names.
fn ped_skeleton(ctx: &Ctx, game: &Path, key: u64) -> Result<String> {
    let (a, e) = open_top(ctx, game, "packs", &format!("packs/base/data/metapeds{}", ctx.exe.platform.ext("mt")))?;
    let xml = crate::convert::psin_xml(&a.read(&ctx.exe, &e.context("metapeds is not an entry")?)?, &crate::psin::Dict(&|_| None)).context("metapeds")?;
    let want = definition_fragment(&xml, key).with_context(|| format!("ped {key:016x} has no definition in metapeds"))?;
    let rest = "packs/base/models/metaped_fragments.rpf";
    let (a, _) = open_top(ctx, game, "packs", rest)?;
    let ext = ctx.exe.platform.ext("ft");
    let name = a.entries.iter().filter(|e| e.name == want).map(|e| ctx.name(e)).find(|n| n.ends_with(&ext)).with_context(|| format!("ped {key:016x}: its skeleton {want:016x} is not in metaped_fragments.rpf"))?;
    let top = if ctx.open(&format!("{}/packs.rpf/{rest}", game.display())).is_ok() { "packs" } else { "packs_concat" };
    Ok(format!("{}/{top}.rpf/{rest}/{name}", game.display()))
}

/// The name64 of the fragment in the definition (0xEB66D086) of metapeds whose key (0xE91FA78E) is `key`. Both are
/// written as their 8 bytes.
fn definition_fragment(xml: &str, key: u64) -> Option<u64> {
    let field = |item: &str, tag: &str| {
        let t = item.split_once(&format!("<{tag} hex=\"1\">"))?.1.split_once('<')?.0;
        u64::from_str_radix(t, 16).ok().filter(|_| t.len() == 16).map(u64::swap_bytes)
    };
    xml.split("<Item type=\"_0xEB66D086\">").skip(1).find(|i| field(i, "_0xE91FA78E") == Some(key)).and_then(|i| field(i, "_0x93124EBD"))
}

/// The item database's items (`catalog_sp`), sorted, each with its group.
fn database_items(ctx: &Ctx, game: &Path, dict: &crate::psin::Dict) -> Result<Vec<(u32, u32)>> {
    let path = format!("{}/pack/story000/story000.rpf/data/itemdatabase/catalog_sp.rpf/catalog_sp{}", game.display(), ctx.exe.platform.ext("mt"));
    let (a, e) = ctx.open(&path)?;
    let xml = crate::convert::psin_xml(&a.read(&ctx.exe, &e.with_context(|| format!("{path} is not an entry"))?)?, dict).context("catalog_sp")?;
    let mut items = catalog_items(&xml);
    anyhow::ensure!(!items.is_empty(), "catalog_sp has no items this version can read");
    items.sort();
    items.dedup();
    Ok(items)
}

/// The drawable of the clothing item `key` (its catalog key), as a path of the metapeds archives: a part of one of the
/// two playable characters' kits, by `item_drawable`.
fn clothing_drawable(ctx: &Ctx, exe: &Path, game: &Path, key: u32) -> Result<Vec<String>> {
    // the kits have parts that are no clothing item too: heads, hair, nails
    let names = xml_names(exe)?;
    let lookup = |h: u32| names.get(&h).cloned();
    let clothing = GROUPS.iter().find(|g| g.1 == "clothing").map(|g| g.0);
    anyhow::ensure!(database_items(ctx, game, &crate::psin::Dict(&lookup))?.iter().any(|i| i.0 == key && Some(i.1) == clothing), "no clothing item has the key {key:08x}");
    for kit in ["player_story000_00", "player_story000_01"] {
        let xml = kit_xml(ctx, exe, game, vicerpf_core::hash::name64(kit))?.with_context(|| format!("the game has no kit {kit}"))?;
        if let Some(d) = item_drawable(&xml, key)? {
            return metaped_paths(ctx, game, &[d]).with_context(|| format!("clothing {key:08x}"));
        }
    }
    anyhow::bail!("clothing {key:08x}: neither player kit has a part with that key and a drawable (most items' models are not followed yet)")
}

/// The kit of character_kits_streamed.rpf with the name64 `key`, as XML. None when there is no such kit.
fn kit_xml(ctx: &Ctx, exe: &Path, game: &Path, key: u64) -> Result<Option<String>> {
    let (kits, _) = open_top(ctx, game, "packs", "packs/base/data/character_kits_streamed.rpf")?;
    let Some(e) = kits.entries.iter().find(|e| e.name == key) else { return Ok(None) };
    let names = xml_names(exe)?;
    let lookup = |h: u32| names.get(&h).cloned();
    crate::pso::to_xml(&kits.read(&ctx.exe, e)?, e.virt, &crate::psin::Dict(&lookup))?.with_context(|| format!("the kit {key:016x} is not PSO data")).map(Some)
}

/// The drawables `want` (by name64) as paths of the metapeds archives, in that order, each once. An error when one is
/// in none of them.
pub(crate) fn metaped_paths(ctx: &Ctx, game: &Path, want: &[u64]) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for m in METAPEDS {
        let rest = format!("packs/base/models/metapeds_{m}.rpf");
        let Ok((a, _)) = open_top(ctx, game, "packs", &rest) else { continue };
        let top = if ctx.open(&format!("{}/packs.rpf/{rest}", game.display())).is_ok() { "packs" } else { "packs_concat" };
        found.extend(a.entries.iter().filter(|e| want.contains(&e.name) && ctx.name(e).ends_with(&ctx.exe.platform.ext("dd"))).map(|e| (e.name, format!("{}/{top}.rpf/{rest}/{}", game.display(), ctx.name(e)))));
    }
    found.sort_by_key(|f| want.iter().position(|&w| w == f.0));
    found.dedup_by_key(|f| f.0);
    let distinct = want.iter().collect::<std::collections::HashSet<_>>().len();
    anyhow::ensure!(found.len() == distinct, "{} of its {distinct} drawables are not in the metapeds archives", distinct - found.len());
    Ok(found.into_iter().map(|f| f.1).collect())
}

/// The models (joaat hashes) of a weaponinfo's default parts for the item `key`, in slot order: see `weapon_parts`.
fn default_parts(xml: &str, key: u32) -> Result<Vec<u32>> {
    let hash = |t: &str| t.strip_prefix("0x").map_or(Some(joaat(t)), |h| u32::from_str_radix(h, 16).ok());
    let parts: HashMap<u32, u32> = xml
        .split("<Item type=\"_0x85492DC3\">")
        .skip(1)
        .filter_map(|r| Some((hash(texts(r, "_0xACEC22BE").first()?)?, hash(texts(r, MODEL).first()?)?)))
        .collect();
    let doc = roxmltree::Document::parse(xml).context("its weaponinfo's XML")?;
    let typed = |n: &roxmltree::Node, t: &str| n.attribute("type") == Some(t);
    fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &str) -> Option<roxmltree::Node<'a, 'i>> {
        n.children().find(|c| c.has_tag_name(tag))
    }
    // the first slot list: each slot (0xFFDDC90C) its options (0xC87176C1 items), each an id and a condition
    let is_slots = |n: &roxmltree::Node| n.has_tag_name("_0xD566F590") && n.children().any(|c| typed(&c, "_0xFFDDC90C"));
    // one weaponinfo can hold several items (the hammer's wrenches and mallet): the item's record (0xBC92474A, id the
    // key) names its build (0x20FA4150), a record 0x5AD6772F with that id and its own slot list; else the first list
    let id_of = |n: roxmltree::Node| child(n, "_0xACEC22BE").and_then(|t| t.text()).and_then(|t| hash(t));
    let build = doc.descendants().filter(|n| typed(n, "_0xBC92474A")).find(|n| id_of(*n) == Some(key)).and_then(|n| child(n, "_0x20FA4150")?.text()).and_then(|t| hash(t));
    let list = build
        .and_then(|b| doc.descendants().find(|n| typed(n, "_0x5AD6772F") && id_of(*n) == Some(b)))
        .and_then(|b| b.children().find(|c| is_slots(c)))
        .or_else(|| doc.descendants().find(|n| is_slots(n)))
        .context("it has no model (no parts listed: unarmed, or an item that is not drawn)")?;
    let slots: Vec<Vec<(u32, Option<roxmltree::Node>)>> = list
        .children()
        .filter(|c| typed(c, "_0xFFDDC90C"))
        .map(|slot| {
            child(slot, "_0xC87176C1")
                .into_iter()
                .flat_map(|o| o.children().filter(|c| c.is_element()))
                .filter_map(|o| Some((hash(child(o, "_0xCAC8083D")?.text()?)?, child(o, "_0x86C3D806").filter(|c| c.attribute("null").is_none()))))
                .collect()
        })
        .collect();
    // the tags set by default: the own tag of each slot's first option that is one of the weapon's parts (a shared
    // attachment, such as a scope, is not on by default)
    let tag = |n: roxmltree::Node| child(n, "_0x285CCECA").and_then(|t| t.text()).and_then(|t| hash(t));
    let tags: std::collections::HashSet<u32> = slots.iter().filter_map(|s| s.first().filter(|o| parts.contains_key(&o.0))?.1.filter(|c| typed(c, "_0x38D9AD3A")).and_then(tag)).collect();
    // a condition: a tag (0x38D9AD3A), any of (0xFED5F24B), all of (0xE6B9CF20) or not (0x53EB52D6); others fail
    fn holds(n: roxmltree::Node, tags: &std::collections::HashSet<u32>, depth: usize) -> bool {
        let items = || n.children().find(|c| c.has_tag_name("_0xD566F590")).into_iter().flat_map(|l| l.children().filter(|c| c.is_element()));
        match n.attribute("type") {
            _ if depth > 16 => false,
            Some("_0x38D9AD3A") => n.children().find(|c| c.has_tag_name("_0x285CCECA")).and_then(|t| t.text()).and_then(|t| u32::from_str_radix(t.trim_start_matches("0x"), 16).ok()).is_some_and(|t| tags.contains(&t)),
            Some("_0xFED5F24B") => items().any(|c| holds(c, tags, depth + 1)),
            Some("_0xE6B9CF20") => items().all(|c| holds(c, tags, depth + 1)),
            Some("_0x53EB52D6") => !n.children().find(|c| c.has_tag_name("_0x86C3D806")).is_some_and(|c| holds(c, tags, depth + 1)),
            _ => false,
        }
    }
    // each slot's first option that holds; a shared attachment there (not one of the weapon's parts) leaves it empty
    let mut models: Vec<u32> = Vec::new();
    for slot in &slots {
        if let Some(&m) = slot.iter().find(|(_, c)| c.is_none_or(|c| holds(c, &tags, 0))).and_then(|(id, _)| parts.get(id)) {
            if !models.contains(&m) {
                models.push(m);
            }
        }
    }
    Ok(models)
}

/// The model entries of the weapon of catalog key `key` (its item key, also its text's label), its root first: the
/// weaponinfo whose label is the key holds the weapon's parts (records 0x85492DC3: part id 0xACEC22BE, model
/// 0x873EF899) and its slots (records 0xFFDDC90C, their options 0xCAC8083D). A slot whose first option is one of the
/// weapon's own parts has it by default; one whose first option is a shared attachment (a scope, a light, a muzzle
/// device) is left empty. Each model is the `_hi` one where there is one, in data.rpf's models/weapons.rpf.
fn weapon_parts(ctx: &Ctx, exe: &Path, game: &Path, key: u32) -> Result<Vec<String>> {
    let names = xml_names(exe)?;
    let known: HashMap<u32, String> = ctx.names.all().chain(WEAPON_MODELS.lines().filter(|l| !l.starts_with('#') && !l.is_empty())).map(|n| (joaat(n), n.to_string())).collect();
    let lookup = |h: u32| names.get(&h).cloned();
    let dict = crate::psin::Dict(&lookup);
    let hash = |t: &str| t.strip_prefix("0x").map_or(Some(joaat(t)), |h| u32::from_str_radix(h, 16).ok());
    // a model of models/weapons.rpf, or a prop that a melee or thrown weapon uses (a wrench, a gas can, a volleyball)
    let entry = |m: u32| -> Option<String> {
        let name = names.get(&m).or(known.get(&m))?;
        let archives = std::iter::once("data.rpf/models/weapons.rpf".to_string()).chain(WEAPON_PROPS.iter().map(|a| format!("levels.rpf/levels/americas/props/{a}.rpf")));
        archives
            .flat_map(|a| [format!("{name}_hi"), name.clone()].into_iter().flat_map(move |n| ["ft", "dr"].map(|x| (a.clone(), n.clone(), x))))
            .map(|(a, n, x)| format!("{}/{a}/{n}{}", game.display(), ctx.exe.platform.ext(x)))
            .find(|p| matches!(ctx.open(p), Ok((_, Some(_)))))
    };
    let (meta, _) = open_top(ctx, game, "packs", "packs/base/data/weapons/weapon_metadata.rpf")?;
    for e in &meta.entries {
        let Ok(xml) = meta.read(&ctx.exe, e).and_then(|d| crate::convert::psin_xml(&d, &dict)) else { continue };
        // the item's label, or its item record (0xBC92474A) by id
        let item = xml.split("<Item type=\"_0xBC92474A\">").skip(1).any(|c| texts(c, "_0xACEC22BE").first().and_then(|t| hash(t)) == Some(key));
        if !item && !texts(&xml, LABEL).iter().any(|t| hash(t) == Some(key)) {
            continue;
        }
        let models = default_parts(&xml, key).with_context(|| format!("weapon {key:08x}"))?;
        anyhow::ensure!(!models.is_empty(), "weapon {key:08x} has no parts in its slots");
        let found: Vec<String> = models.iter().filter_map(|&m| entry(m)).collect();
        if found.len() < models.len() {
            let missing: Vec<String> = models.iter().filter(|&&m| entry(m).is_none()).map(|m| names.get(m).or(known.get(m)).cloned().unwrap_or_else(|| format!("{m:08x} (no name)"))).collect();
            anyhow::bail!("weapon {key:08x}: models/weapons.rpf and the weapon props have no {}", missing.join(", "));
        }
        return Ok(found);
    }
    anyhow::bail!("no weapon has the key {key:08x}")
}

/// `vicerpf catalog glb <game> <kind> <key> -o <file>`: the model of one entry of `catalog export` (kind vehicle,
/// weapon, ped or clothing, by its key) as one .glb to make a thumbnail from: `convert`'s glTF of it (a vehicle with
/// its wheels and paint; a weapon's default parts put together by `assemble`; what a ped wears; a clothing item's
/// one), cut down by `thumb`.
pub fn glb_one(ctx: &mut Ctx, exe: &Path, game: &Path, kind: &str, key: &str, out: &Path) -> Result<()> {
    let mut person = false;
    let entries = match kind {
        "vehicle" => {
            let (p, names) = vehicle_model(ctx, game, u64::from_str_radix(key, 16).ok().filter(|_| key.len() == 16).with_context(|| format!("a vehicle's key is 16 hex digits, not {key}"))?)?;
            for n in names {
                ctx.names.add(&n);
            }
            vec![p]
        }
        "weapon" => weapon_parts(ctx, exe, game, u32::from_str_radix(key, 16).ok().filter(|_| key.len() == 8).with_context(|| format!("a weapon's key is 8 hex digits, not {key}"))?)?,
        "ped" => {
            let (worn, p) = ped_drawables(ctx, exe, game, u64::from_str_radix(key, 16).ok().filter(|_| key.len() == 16).with_context(|| format!("a ped's key is 16 hex digits, not {key}"))?)?;
            person = p;
            worn
        }
        "clothing" => clothing_drawable(ctx, exe, game, u32::from_str_radix(key, 16).ok().filter(|_| key.len() == 8).with_context(|| format!("a clothing item's key is 8 hex digits, not {key}"))?)?,
        "kit" | "part" | "paint" | "shopitem" => anyhow::bail!("catalog glb writes vehicle, weapon, ped and clothing models; {kind} has none yet"),
        k => anyhow::bail!("no catalog kind {k}: vehicle, weapon, ped or clothing"),
    };
    if person {
        let stem = |e: &str| e.rsplit(['/', '.']).nth(1).unwrap_or_default().to_string();
        let unnamed = entries.iter().map(|e| stem(e)).filter(|s| s.len() == 16 && u64::from_str_radix(s, 16).is_ok()).count();
        if unnamed > 0 {
            eprintln!("{unnamed} of the {} parts have no name in the name list: some of their textures are found by the part's name, so they can be missing", entries.len());
        }
    }
    let skeleton = if kind == "ped" { Some(ped_skeleton(ctx, game, u64::from_str_radix(key, 16)?)?) } else { None };
    // each model's own name and its archive's (`models/weapons`, `w_pi_duke_01_hi`), so the glTF's nodes and meshes are
    // named as they are with a name list
    for e in &entries {
        let rel = e.strip_prefix(&format!("{}/", game.display())).unwrap_or(e);
        let parts: Vec<&str> = rel.split(".rpf/").collect();
        for n in parts.iter().skip(1).take(parts.len().saturating_sub(2)) {
            ctx.names.add(n);
        }
        if let Some(stem) = parts.last().and_then(|f| f.rsplit_once('.')).map(|f| f.0) {
            ctx.names.add(stem);
        }
    }
    let tmp = out.with_extension("vicerpf-glb-work");
    let _ = std::fs::remove_dir_all(&tmp);
    let r = (|| {
        let mut glbs = Vec::new();
        if let Some(skeleton) = &skeleton {
            // a ped's parts in one glTF on its skeleton, as `convert --join` writes them
            let archive = entries[0].rsplit_once('/').context("a drawable in no archive")?.0;
            crate::convert::run(ctx, exe, archive, &tmp, false, false, false, Some((&entries, skeleton)))?;
            glbs.push(std::fs::read(walk_glb(&tmp).with_context(|| format!("{archive}: convert wrote no glb"))?)?);
        } else {
            for (i, entry) in entries.iter().enumerate() {
                let dir = tmp.join(i.to_string());
                crate::convert::run(ctx, exe, entry, &dir, false, false, false, None)?;
                glbs.push(std::fs::read(walk_glb(&dir).with_context(|| format!("{entry}: convert wrote no glb"))?)?);
            }
        }
        let glb = thumb(&if glbs.len() == 1 { glbs.remove(0) } else { assemble(&glbs)? })?;
        if kind == "ped" {
            has_a_body(&glb, person).with_context(|| format!("ped {key}"))?;
        }
        if let Some(d) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d)?;
        }
        crate::write_whole(out, |f| Ok(std::io::Write::write_all(f, &glb)?), |_| Ok(()))?;
        eprintln!("{} ({} bytes) from {}", out.display(), glb.len(), entries.join(", "));
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

/// The glTF binaries of a weapon's parts, its root first, as one: each part is put where its root bone `AAP_<x>` meets the
/// bone `WAP_<x>` of a part already placed (frame on the root's WAP_Frame, barrel on the frame's WAP_Barrel). A part
/// with no place stays out.
fn assemble(glbs: &[Vec<u8>]) -> Result<Vec<u8>> {
    use serde_json::{json, Value};
    type M = [f32; 16];
    let mul = |a: &M, b: &M| -> M {
        let mut r = [0.0; 16];
        for c in 0..4 {
            for row in 0..4 {
                r[c * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[c * 4 + k]).sum();
            }
        }
        r
    };
    // a node's own matrix (glTF's column-major), from `matrix` or its translation, rotation and scale
    let local = |n: &Value| -> M {
        let f = |k: &str, d: &[f32]| -> Vec<f32> { n[k].as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect()).unwrap_or_else(|| d.to_vec()) };
        if n.get("matrix").is_some() {
            return f("matrix", &[0.0; 16]).try_into().unwrap_or([1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.]);
        }
        let (t, q, s) = (f("translation", &[0.0; 3]), f("rotation", &[0.0, 0.0, 0.0, 1.0]), f("scale", &[1.0; 3]));
        let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
        [
            (1.0 - 2.0 * (y * y + z * z)) * s[0], 2.0 * (x * y + z * w) * s[0], 2.0 * (x * z - y * w) * s[0], 0.0,
            2.0 * (x * y - z * w) * s[1], (1.0 - 2.0 * (x * x + z * z)) * s[1], 2.0 * (y * z + x * w) * s[1], 0.0,
            2.0 * (x * z + y * w) * s[2], 2.0 * (y * z - x * w) * s[2], (1.0 - 2.0 * (x * x + y * y)) * s[2], 0.0,
            t[0], t[1], t[2], 1.0,
        ]
    };
    struct Part {
        j: Value,
        bin: Vec<u8>,
        world: HashMap<String, M>,
    }
    let mut parts = Vec::new();
    for g in glbs {
        anyhow::ensure!(g.len() >= 20 && &g[..4] == b"glTF", "not a glTF binary");
        let u = |o: usize| u32::from_le_bytes(g[o..o + 4].try_into().unwrap()) as usize;
        let jl = u(12);
        let j: Value = serde_json::from_slice(&g[20..20 + jl])?;
        let bin = if g.len() > 28 + jl { g[28 + jl..28 + jl + u(20 + jl)].to_vec() } else { Vec::new() };
        // every named node's place in the part
        let nodes = j["nodes"].as_array().cloned().unwrap_or_default();
        let mut parent = vec![None; nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            for c in n["children"].as_array().into_iter().flatten().filter_map(|c| c.as_u64()) {
                if let Some(p) = parent.get_mut(c as usize) {
                    *p = Some(i);
                }
            }
        }
        let mut world = HashMap::new();
        for (i, n) in nodes.iter().enumerate() {
            let (mut m, mut at, mut steps) = (local(n), parent[i], 0);
            while let (Some(p), true) = (at, steps < 256) {
                m = mul(&local(&nodes[p]), &m);
                at = parent[p];
                steps += 1;
            }
            if let Some(name) = n["name"].as_str() {
                world.entry(name.to_string()).or_insert(m);
            }
        }
        parts.push(Part { j, bin, world });
    }
    // where each part goes: the root where it is; another under the first placed part with its WAP_ bone
    let id: M = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];
    let mut place: Vec<Option<M>> = vec![None; parts.len()];
    place[0] = Some(id);
    let aap = |p: &Part| p.world.keys().find(|k| k.starts_with("AAP_")).map(|k| k[4..].to_string());
    loop {
        let mut moved = false;
        for i in 1..parts.len() {
            if place[i].is_some() {
                continue;
            }
            let Some(x) = aap(&parts[i]) else { continue };
            // bone names differ in case between parts (AAP_Pgrip, WAP_PGrip)
            let wap = format!("wap_{}", x.to_ascii_lowercase());
            let at = (0..parts.len()).find_map(|k| Some(mul(&place[k]?, parts[k].world.iter().find(|(n, _)| n.eq_ignore_ascii_case(&wap))?.1)));
            if let Some(m) = at {
                place[i] = Some(m);
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    for i in (0..place.len()).filter(|&i| place[i].is_none()) {
        eprintln!("note: part {i} has no place: {}", aap(&parts[i]).map_or("no AAP_ bone".to_string(), |x| format!("no WAP_{x} bone")));
    }
    // one glTF: each placed part's arrays after the ones before, its scene's nodes under a node at its place
    let keys = ["accessors", "bufferViews", "meshes", "materials", "textures", "images", "samplers", "nodes", "skins"];
    let mut out: HashMap<&str, Vec<Value>> = keys.iter().map(|k| (*k, Vec::new())).collect();
    let (mut bin, mut roots) = (Vec::new(), Vec::new());
    for (p, m) in parts.iter().zip(&place) {
        let Some(m) = m else { continue };
        let base: HashMap<&str, u64> = keys.iter().map(|k| (*k, out[k].len() as u64)).collect();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let shift_bin = bin.len() as u64;
        bin.extend_from_slice(&p.bin);
        let add = |v: &mut Value, k: &str| {
            if let Some(x) = v.as_u64() {
                *v = (x + base[k]).into();
            }
        };
        let arr = |k: &str| p.j[k].as_array().cloned().unwrap_or_default();
        for mut a in arr("accessors") {
            add(&mut a["bufferView"], "bufferViews");
            out.get_mut("accessors").unwrap().push(a);
        }
        for mut v in arr("bufferViews") {
            v["byteOffset"] = (v["byteOffset"].as_u64().unwrap_or(0) + shift_bin).into();
            out.get_mut("bufferViews").unwrap().push(v);
        }
        for mut me in arr("meshes") {
            for pr in me["primitives"].as_array_mut().into_iter().flatten() {
                if let Some(a) = pr["attributes"].as_object_mut() {
                    a.values_mut().for_each(|v| add(v, "accessors"));
                }
                if pr.get("indices").is_some() {
                    add(&mut pr["indices"], "accessors");
                }
                if pr.get("material").is_some() {
                    add(&mut pr["material"], "materials");
                }
            }
            out.get_mut("meshes").unwrap().push(me);
        }
        for mut ma in arr("materials") {
            for t in ["normalTexture", "occlusionTexture", "emissiveTexture"] {
                if ma.get(t).is_some() {
                    add(&mut ma[t]["index"], "textures");
                }
            }
            for t in ["baseColorTexture", "metallicRoughnessTexture"] {
                if ma["pbrMetallicRoughness"].get(t).is_some() {
                    add(&mut ma["pbrMetallicRoughness"][t]["index"], "textures");
                }
            }
            out.get_mut("materials").unwrap().push(ma);
        }
        for mut t in arr("textures") {
            if t.get("source").is_some() {
                add(&mut t["source"], "images");
            }
            if t.get("sampler").is_some() {
                add(&mut t["sampler"], "samplers");
            }
            out.get_mut("textures").unwrap().push(t);
        }
        for mut im in arr("images") {
            add(&mut im["bufferView"], "bufferViews");
            out.get_mut("images").unwrap().push(im);
        }
        out.get_mut("samplers").unwrap().extend(arr("samplers"));
        for mut n in arr("nodes") {
            for k in ["mesh", "skin"] {
                if n.get(k).is_some() {
                    add(&mut n[k], if k == "mesh" { "meshes" } else { "skins" });
                }
            }
            for c in n["children"].as_array_mut().into_iter().flatten() {
                add(c, "nodes");
            }
            out.get_mut("nodes").unwrap().push(n);
        }
        for mut sk in arr("skins") {
            for c in sk["joints"].as_array_mut().into_iter().flatten() {
                add(c, "nodes");
            }
            for k in ["inverseBindMatrices", "skeleton"] {
                if sk.get(k).is_some() {
                    add(&mut sk[k], if k == "skeleton" { "nodes" } else { "accessors" });
                }
            }
            out.get_mut("skins").unwrap().push(sk);
        }
        let scene: Vec<Value> = p.j["scenes"][p.j["scene"].as_u64().unwrap_or(0) as usize]["nodes"].as_array().cloned().unwrap_or_default().into_iter().filter_map(|n| n.as_u64()).map(|n| json!(n + base["nodes"])).collect();
        out.get_mut("nodes").unwrap().push(json!({ "name": format!("part{}", roots.len()), "matrix": m.to_vec(), "children": scene }));
        roots.push(json!(out["nodes"].len() - 1));
    }
    let mut j = json!({ "asset": { "version": "2.0", "generator": "vicerpf" }, "scene": 0, "scenes": [{ "nodes": roots }], "buffers": [{ "byteLength": bin.len() }] });
    for k in keys {
        if !out[k].is_empty() {
            j[k] = out.remove(k).unwrap().into();
        }
    }
    glb_bytes(&j, bin)
}

/// A glTF binary of the JSON `j` and the buffer `bin`.
pub(crate) fn glb_bytes(j: &serde_json::Value, mut bin: Vec<u8>) -> Result<Vec<u8>> {
    let mut js = serde_json::to_vec(j)?;
    while js.len() % 4 != 0 {
        js.push(b' ');
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let mut g = Vec::with_capacity(28 + js.len() + bin.len());
    g.extend_from_slice(b"glTF");
    g.extend_from_slice(&2u32.to_le_bytes());
    g.extend_from_slice(&((28 + js.len() + bin.len()) as u32).to_le_bytes());
    g.extend_from_slice(&(js.len() as u32).to_le_bytes());
    g.extend_from_slice(b"JSON");
    g.extend_from_slice(&js);
    g.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    g.extend_from_slice(b"BIN\0");
    g.extend_from_slice(&bin);
    Ok(g)
}

/// The first .glb below `dir`.
fn walk_glb(dir: &Path) -> Option<std::path::PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = walk_glb(&p) {
                return Some(f);
            }
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("glb")) {
            return Some(p);
        }
    }
    None
}

/// A glTF binary cut down for a thumbnail: no glass (materials that blend), no skins or animations, each material's
/// base colour texture alone, its picture at most THUMB_SIDE pixels a side, and only the bytes still used.
pub(crate) fn thumb(glb: &[u8]) -> Result<Vec<u8>> {
    use serde_json::{json, Value};
    anyhow::ensure!(glb.len() >= 20 && &glb[..4] == b"glTF", "not a glTF binary");
    let u32_at = |o: usize| u32::from_le_bytes(glb[o..o + 4].try_into().unwrap()) as usize;
    let jl = u32_at(12);
    let mut j: Value = serde_json::from_slice(&glb[20..20 + jl])?;
    let bin = if glb.len() > 28 + jl { &glb[28 + jl..28 + jl + u32_at(20 + jl)] } else { &[][..] };
    let arr = |j: &Value, k: &str| j[k].as_array().cloned().unwrap_or_default();
    let (views, accessors, materials) = (arr(&j, "bufferViews"), arr(&j, "accessors"), arr(&j, "materials"));
    let glass = |m: &Value| m.as_u64().and_then(|m| materials.get(m as usize)).is_some_and(|m| m["alphaMode"] == "BLEND");
    // meshes without glass; a mesh left with no primitive goes, and its nodes lose it
    let mut mesh_of = Vec::new();
    let mut meshes = Vec::new();
    for mut m in arr(&j, "meshes") {
        let prims: Vec<Value> = m["primitives"].as_array().cloned().unwrap_or_default().into_iter().filter(|p| !glass(&p["material"])).map(|mut p| {
            if let Some(a) = p["attributes"].as_object_mut() {
                a.retain(|k, _| !k.starts_with("JOINTS_") && !k.starts_with("WEIGHTS_"));
            }
            p
        }).collect();
        mesh_of.push((!prims.is_empty()).then_some(meshes.len()));
        if !prims.is_empty() {
            m["primitives"] = prims.into();
            meshes.push(m);
        }
    }
    let mut nodes = arr(&j, "nodes");
    for n in &mut nodes {
        if let Some(o) = n.as_object_mut() {
            o.remove("skin");
            match o.get("mesh").and_then(|m| m.as_u64()).and_then(|m| mesh_of.get(m as usize).copied().flatten()) {
                Some(m) => {
                    o.insert("mesh".into(), m.into());
                }
                None => {
                    o.remove("mesh");
                }
            }
        }
    }
    // the bytes still used: each accessor of a primitive left, each base colour picture (made smaller)
    let mut out_bin: Vec<u8> = Vec::new();
    let mut out_views: Vec<Value> = Vec::new();
    // a buffer view of `bytes` at the end of the new buffer, with the old view's target and stride
    fn put(out_bin: &mut Vec<u8>, out_views: &mut Vec<Value>, bytes: &[u8], old: Option<&Value>) -> usize {
        while out_bin.len() % 4 != 0 {
            out_bin.push(0);
        }
        let mut v = json!({ "buffer": 0, "byteOffset": out_bin.len(), "byteLength": bytes.len() });
        for k in ["target", "byteStride"] {
            if let Some(t) = old.and_then(|o| o.get(k)) {
                v[k] = t.clone();
            }
        }
        out_bin.extend_from_slice(bytes);
        out_views.push(v);
        out_views.len() - 1
    }
    let view_bytes = |v: &Value| -> Option<&[u8]> {
        let (o, l) = (v["byteOffset"].as_u64().unwrap_or(0) as usize, v["byteLength"].as_u64()? as usize);
        bin.get(o..o + l)
    };
    let mut new_acc: HashMap<usize, usize> = HashMap::new();
    let mut out_acc: Vec<Value> = Vec::new();
    let mut view_map: HashMap<usize, usize> = HashMap::new();
    for m in &mut meshes {
        for p in m["primitives"].as_array_mut().unwrap() {
            let mut refs: Vec<&mut Value> = Vec::new();
            for (k, v) in p.as_object_mut().into_iter().flatten() {
                match k.as_str() {
                    "attributes" => refs.extend(v.as_object_mut().into_iter().flat_map(|a| a.values_mut())),
                    "indices" => refs.push(v),
                    _ => {}
                }
            }
            for r in refs {
                let Some(old) = r.as_u64().map(|x| x as usize) else { continue };
                let n = *new_acc.entry(old).or_insert_with(|| {
                    let mut a = accessors[old].clone();
                    if let Some(v) = a["bufferView"].as_u64().map(|x| x as usize) {
                        let nv = *view_map.entry(v).or_insert_with(|| put(&mut out_bin, &mut out_views, view_bytes(&views[v]).unwrap_or_default(), Some(&views[v])));
                        a["bufferView"] = nv.into();
                    }
                    out_acc.push(a);
                    out_acc.len() - 1
                });
                *r = n.into();
            }
        }
    }
    // materials: their base colour texture alone, pointing at a new texture of a new image
    let (textures, images) = (arr(&j, "textures"), arr(&j, "images"));
    let (mut out_tex, mut out_img): (Vec<Value>, Vec<Value>) = (Vec::new(), Vec::new());
    let mut img_map: HashMap<usize, usize> = HashMap::new();
    let mut out_mat = Vec::new();
    for mut m in materials.clone() {
        if let Some(o) = m.as_object_mut() {
            for k in ["normalTexture", "occlusionTexture", "emissiveTexture"] {
                o.remove(k);
            }
        }
        let mut pbr = m["pbrMetallicRoughness"].clone();
        if let Some(o) = pbr.as_object_mut() {
            o.remove("metallicRoughnessTexture");
            let t = o.get("baseColorTexture").and_then(|t| t["index"].as_u64()).and_then(|t| textures.get(t as usize)).and_then(|t| t["source"].as_u64()).map(|s| s as usize);
            let png = t.and_then(|s| images.get(s)).and_then(|i| i["bufferView"].as_u64()).and_then(|v| view_bytes(&views[v as usize]));
            match (t, png) {
                (Some(s), Some(png)) => {
                    let ni = *img_map.entry(s).or_insert_with(|| {
                        let v = put(&mut out_bin, &mut out_views, &smaller(png), None);
                        out_img.push(json!({ "bufferView": v, "mimeType": "image/png" }));
                        out_tex.push(json!({ "source": out_img.len() - 1 }));
                        out_img.len() - 1
                    });
                    o.insert("baseColorTexture".into(), json!({ "index": ni }));
                }
                _ => {
                    o.remove("baseColorTexture");
                }
            }
            m["pbrMetallicRoughness"] = pbr;
        }
        out_mat.push(m);
    }
    let o = j.as_object_mut().context("glTF JSON is not an object")?;
    for k in ["skins", "animations", "samplers"] {
        o.remove(k);
    }
    o.insert("meshes".into(), meshes.into());
    o.insert("nodes".into(), nodes.into());
    o.insert("accessors".into(), out_acc.into());
    o.insert("bufferViews".into(), out_views.into());
    o.insert("materials".into(), out_mat.into());
    o.insert("textures".into(), out_tex.into());
    o.insert("images".into(), out_img.into());
    o.insert("buffers".into(), json!([{ "byteLength": out_bin.len() }]));
    glb_bytes(&j, out_bin)
}

/// A PNG halved until its longest side is THUMB_SIDE or less; one that does not read as 8-bit RGBA stays as it is.
fn smaller(png: &[u8]) -> Vec<u8> {
    let Ok(mut img) = crate::texture::read_png(png) else { return png.to_vec() };
    if img.kind != crate::texture::Px::Rgba8 || img.width.max(img.height) <= THUMB_SIDE {
        return png.to_vec();
    }
    while img.width.max(img.height) > THUMB_SIDE {
        img = crate::texture::half(&img, false);
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, img.width, img.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    match enc.write_header().and_then(|mut w| w.write_image_data(&img.px)) {
        Ok(()) => out,
        Err(_) => png.to_vec(),
    }
}

/// A CSV field: in quotes, with its quotes doubled, when it holds a comma, a quote or a line break.
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

/// `vicerpf catalog export <game> --out DIR`: `<kind>.json` (a list of objects) and `<kind>.csv` for each kind, then
/// the counts.
pub fn export(ctx: &Ctx, exe: &Path, game: &Path, dir: &Path) -> Result<()> {
    let items = export_items(ctx, exe, game)?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let mut counts = Vec::new();
    for kind in KINDS {
        let list: Vec<&Item> = items.iter().filter(|i| i.kind == kind).collect();
        let slots = matches!(kind, "part" | "paint");
        let json: Vec<serde_json::Value> = list
            .iter()
            .map(|i| {
                let mut j = serde_json::json!({ "kind": i.kind, "key": i.key, "id": i.id, "label": i.label, "name": i.name });
                if slots {
                    j["slot"] = i.slot.clone().into();
                    j["models"] = i.models.clone().into();
                    if !i.values.is_empty() {
                        j["values"] = i.values.iter().map(|(m, v)| (m.clone(), serde_json::json!(v))).collect::<serde_json::Map<_, _>>().into();
                    }
                }
                j
            })
            .collect();
        crate::put_new(&dir.join(format!("{kind}.json")), (serde_json::to_string_pretty(&json)? + "\n").as_bytes(), true)?;
        let head = if slots { "kind,key,id,label,name,slot,models,values\n" } else { "kind,key,id,label,name\n" };
        // a part's models and values are each one field, `banshee;deviant` and `3d37e0df=0.7`
        let extra = |i: &Item| {
            let values: Vec<String> = i.values.iter().map(|(m, v)| format!("{m}={v}")).collect();
            format!(",{},{},{}", i.slot, i.models.join(";"), values.join(";"))
        };
        let csv: String = std::iter::once(head.to_string())
            .chain(list.iter().map(|i| format!("{},{},{},{},{}{}\n", i.kind, i.key, csv_field(&i.id), i.label, csv_field(&i.name), if slots { extra(i) } else { String::new() })))
            .collect();
        crate::put_new(&dir.join(format!("{kind}.csv")), csv.as_bytes(), true)?;
        counts.push(format!("{kind} {}", list.len()));
    }
    println!("{} entries into {}: {}", items.len(), dir.display(), counts.join(", "));
    Ok(())
}

#[cfg(test)]
mod tests {

    /// A model comes out as the file of its own name in the folder, whatever it is made as, and a second model does not
    /// take it.
    #[test]
    fn a_model_is_moved_to_the_file_of_its_name() {
        let dir = std::env::temp_dir().join(format!("vicerpf-model-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let one = |name: &str, bytes: &str| {
            super::model_file(&dir, name, "made.zdr", |tmp| {
                std::fs::create_dir_all(tmp)?;
                std::fs::write(tmp.join("made.zdr.glb"), bytes)?;
                Ok(tmp.join("made.zdr.glb"))
            })
        };
        one("w_pi_model", "1").unwrap();
        one("a/model", "2").unwrap();
        let e = format!("{:#}", one("a_model", "3").unwrap_err());
        assert!(e.contains("already the file of a/model"), "{e}");
        assert!(format!("{:#}", super::model_file(&dir, "none", "none.zdr", |tmp| Ok(tmp.join("none.zdr.glb"))).unwrap_err()).contains("none: no glb from none.zdr"));
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
        assert_eq!((read("w_pi_model.glb"), read("a_model.glb")), ("1".into(), "2".into()));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3); // the two and `.convert`
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_level_archive_gives_its_folder_and_name() {
        use super::level_place;
        let k = "/levels/americas/props/";
        assert_eq!(level_place("levels.rpf/levels/americas/props/furniture/am_ornaments.rpf", k), Some(("furniture".into(), "am_ornaments".into())));
        assert_eq!(level_place("levels.rpf/levels/americas/props/furniture/am_furniture_dining_metadata.rpf", k), None);
        assert_eq!(level_place("levels.rpf/levels/americas/props/furniture/a.rpf/b.rpf", k), None);
        assert_eq!(level_place("levels.rpf/levels/americas/vehicles/car.rpf", k), None);
    }

    #[test]
    fn the_item_database_gives_each_items_key_and_group() {
        let xml = r#"<Item type="_0x0C33237D"><kEY>0x0056054D</kEY></Item>
            <Item type="_0x00000101"><_0x063FA3F2 type="_0x78A842AD"><kEY>0x01B42DD9</kEY>
            <_0x7A5C560D>0xE4524324</_0x7A5C560D><Group>0xE68A4A98</Group></_0x063FA3F2></Item>
            <Item type="_0x00000101"><kEY>shirt</kEY><Group>0xC2286F01</Group></Item>
            <Item type="_0x00000101"><kEY>0x0008A1AE</kEY><Item type="_0x1"/><Group>0xC2286F01</Group></Item>"#;
        // the last group's key is another item's, so it is not taken
        assert_eq!(super::catalog_items(xml), [(0x01B4_2DD9, 0xE68A_4A98), (super::joaat("shirt"), 0xC228_6F01)]);
    }

    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn the_package_has_items_of_every_kind() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let items = super::export_items(&ctx, &dir.join("game_scarlett_master.exe"), &dir).unwrap();
        // 1.0.2.1 has these many, in the order of KINDS
        let counts = super::KINDS.map(|k| items.iter().filter(|i| i.kind == k).count());
        assert_eq!(counts, [131, 327, 2715, 4859, 1452, 51953, 830, 1396]);
        // parts of the players' kits that are no clothing item
        for key in [0xDDE9_3772, 0xBDD6_67CD, 0xFE41_A91E] {
            let e = super::clothing_drawable(&ctx, &dir.join("game_scarlett_master.exe"), &dir, key).unwrap_err();
            assert!(e.to_string().contains("no clothing item"), "{key:08x}: {e:#}");
        }
    }

    /// An executable that spells a member another way, or does not have it, as the PS5's.
    #[test]
    fn members_are_named_as_they_are_looked_for() {
        let path = std::env::temp_dir().join(format!("vicerpf-members-{}.bin", std::process::id()));
        std::fs::write(&path, b"\0Name\0Probability\0").unwrap();
        let names = xml_names(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        for t in ["name", "kEY", "Probability"] {
            assert_eq!(names[&joaat(t)], t);
        }
    }

    #[test]
    fn a_part_record_gives_its_id_slot_and_label() {
        let xml = r#"<Item type="_0x77F2B89E"><name>0x1E1E7A56</name></Item>
            <Item type="_0x0CAEF606"><name>0x00022AE1</name><slot>0x45080836</slot><_0x73B59518>0x17B2EB72</_0x73B59518>
              <elements n="1"><Item>0x1E1E7A56</Item></elements></Item>
            <Item type="_0x0CAEF606"><name>0xB8F23806</name><slot>windows</slot><elements n="0" /></Item>"#;
        assert_eq!(super::part_records(xml), [(0x0002_2AE1, 0x4508_0836, 0x17B2_EB72), (0xB8F2_3806, super::joaat("windows"), 0)]);
    }

    /// A weapon's default parts: each slot's first option that holds, with the tags of the default parts; a shared
    /// attachment (the scope) is not on, so the mount it needs stays off and the rear sight that needs none is on.
    #[test]
    fn a_weapons_default_parts_follow_its_slots() {
        let part = |id: u32, model: u32| format!(r#"<Item type="_0x85492DC3"><_0xACEC22BE>0x{id:08X}</_0xACEC22BE><_0x873EF899>0x{model:08X}</_0x873EF899></Item>"#);
        let tag = |t: u32| format!(r#"<_0x86C3D806 type="_0x38D9AD3A"><_0x285CCECA>0x{t:08X}</_0x285CCECA></_0x86C3D806>"#);
        let opt = |id: u32, cond: &str| format!(r#"<Item type="_0x19962073"><_0xCAC8083D>0x{id:08X}</_0xCAC8083D>{cond}</Item>"#);
        let slot = |opts: &[String]| format!(r#"<Item type="_0xFFDDC90C"><_0xC87176C1 n="{}">{}</_0xC87176C1></Item>"#, opts.len(), opts.concat());
        let null = r#"<_0x86C3D806 null="1" />"#;
        let optic = r#"<_0x86C3D806 type="_0xFED5F24B"><_0xD566F590 n="1"><Item type="_0x38D9AD3A"><_0x285CCECA>0x0000000F</_0x285CCECA></Item></_0xD566F590></_0x86C3D806>"#;
        let rear = r#"<_0x86C3D806 type="_0xE6B9CF20"><_0xD566F590 n="2"><Item type="_0x38D9AD3A"><_0x285CCECA>0x0000000C</_0x285CCECA></Item><Item type="_0x53EB52D6"><_0x86C3D806 type="_0xFED5F24B"><_0xD566F590 n="1"><Item type="_0x38D9AD3A"><_0x285CCECA>0x0000000F</_0x285CCECA></Item></_0xD566F590></_0x86C3D806></Item></_0xD566F590></_0x86C3D806>"#;
        let slots = [
            slot(&[opt(1, null)]),
            slot(&[opt(2, &tag(0xA)), opt(3, &tag(0xB))]),
            slot(&[opt(99, &tag(0xF))]),
            slot(&[opt(4, optic)]),
            slot(&[opt(5, &tag(0xC))]),
            slot(&[opt(6, rear)]),
        ];
        let xml = format!(r#"<x><_0xD566F590 n="6">{}</_0xD566F590>{}</x>"#, slots.concat(), [(1, 100), (2, 200), (3, 300), (4, 400), (5, 500), (6, 600)].map(|(i, m)| part(i, m)).concat());
        assert_eq!(super::default_parts(&xml, 0x1234).unwrap(), [100, 200, 500, 600]);
        // an item with a build of its own takes that build's slots
        let own = format!(r#"<x><Item type="_0xBC92474A"><_0xACEC22BE>0x00001234</_0xACEC22BE><_0x20FA4150>0x00000B02</_0x20FA4150></Item><Item type="_0x5AD6772F"><_0xACEC22BE>0x00000B01</_0xACEC22BE><_0xD566F590 n="1">{}</_0xD566F590></Item><Item type="_0x5AD6772F"><_0xACEC22BE>0x00000B02</_0xACEC22BE><_0xD566F590 n="1">{}</_0xD566F590></Item>{}</x>"#, slot(&[opt(1, null)]), slot(&[opt(3, null)]), [(1, 100), (3, 300)].map(|(i, m)| part(i, m)).concat());
        assert_eq!(super::default_parts(&own, 0x1234).unwrap(), [300]);
    }

    /// A glTF binary of `j` and `bin`, for the tests.
    fn glb_of(j: serde_json::Value, bin: &[u8]) -> Vec<u8> {
        super::glb_bytes(&j, bin.to_vec()).unwrap()
    }

    /// The JSON of a glTF binary.
    fn json_of(g: &[u8]) -> serde_json::Value {
        let n = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
        serde_json::from_slice(&g[20..20 + n]).unwrap()
    }

    /// `thumb` takes out glass, skins and every texture but the base colour, and halves a big picture to 512.
    #[test]
    fn a_thumbnail_glb_keeps_the_base_colour_alone() {
        use serde_json::json;
        let img = crate::texture::Image { width: 1024, height: 8, kind: crate::texture::Px::Rgba8, px: vec![200; 1024 * 8 * 4] };
        let mut png = Vec::new();
        let mut enc = png::Encoder::new(&mut png, img.width, img.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&img.px).unwrap();
        let pos: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.].iter().flat_map(|f| f.to_le_bytes()).collect();
        let mut bin = pos.clone();
        let at = bin.len();
        bin.extend_from_slice(&png);
        let j = json!({
            "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }],
            "nodes": [{ "mesh": 0, "skin": 0 }],
            "skins": [{ "joints": [0] }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "JOINTS_0": 0 }, "material": 0 }, { "attributes": { "POSITION": 0 }, "material": 1 }] }],
            "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } }, "normalTexture": { "index": 0 } }, { "alphaMode": "BLEND" }],
            "textures": [{ "source": 0 }],
            "images": [{ "bufferView": 1, "mimeType": "image/png" }],
            "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": pos.len() }, { "buffer": 0, "byteOffset": at, "byteLength": png.len() }],
            "buffers": [{ "byteLength": bin.len() }]
        });
        let out = super::thumb(&glb_of(j, &bin)).unwrap();
        let j = json_of(&out);
        assert_eq!(j["meshes"][0]["primitives"].as_array().unwrap().len(), 1);
        assert!(j.get("skins").is_none() && j["nodes"][0].get("skin").is_none());
        assert!(j["meshes"][0]["primitives"][0]["attributes"].get("JOINTS_0").is_none());
        assert!(j["materials"][0].get("normalTexture").is_none());
        // the picture, as it is now in the buffer: 512 wide
        let v = &j["bufferViews"][j["images"][0]["bufferView"].as_u64().unwrap() as usize];
        let n = u32::from_le_bytes(out[12..16].try_into().unwrap()) as usize;
        let o = 28 + n + v["byteOffset"].as_u64().unwrap() as usize;
        let small = crate::texture::read_png(&out[o..o + v["byteLength"].as_u64().unwrap() as usize]).unwrap();
        assert_eq!((small.width, small.height), (512, 4));
    }

    /// A kit's first outfit gives its parts' drawables by name64 (stored as 8 bytes), in the outfit's order, None for a
    /// part with no drawable (0); the other outfits' parts are left out. The parts are as the tiger's kit has them.
    #[test]
    fn a_kits_first_outfit_gives_its_drawables() {
        let part = |name: &str, d: &str| format!(r#"<Item type="_0xF795E8BA"><_0x65121749>{name}</_0x65121749><_0xEBACF18C n="1"><Item type="_0x37E52277"><_0xE7CB9E1B><_0x41ACF8EB hex="1">{d}</_0x41ACF8EB></_0xE7CB9E1B></Item></_0xEBACF18C></Item>"#);
        let outfit = |names: &[&str]| format!(r#"<Item><_0xFB5BB20D n="{}">{}</_0xFB5BB20D></Item>"#, names.len(), names.iter().map(|n| format!(r#"<Item type="_0x67E54CB2"><_0x65121749>{n}</_0x65121749></Item>"#)).collect::<String>());
        let xml = format!(
            r#"<_0x8DCB4CF5><_0x05269A03><Item><_0x593BC9C3>{}{}{}{}</_0x593BC9C3></Item></_0x05269A03><_0x9BCF5F90>{}{}</_0x9BCF5F90></_0x8DCB4CF5>"#,
            part("crm_tiger_bengal_m_00_body_00", "40efe9e508e2a260"),
            part("0x8B980FD7", "f0073e646b0cf8f8"),
            part("crm_tiger_bengal_m_00_collar_03_bil_fun", "0000000000000000"),
            part("crm_tiger_bengal_m_00_eye_00", "1111111111111111"),
            outfit(&["crm_tiger_bengal_m_00_head_00", "crm_tiger_bengal_m_00_collar_03_bil_fun", "crm_tiger_bengal_m_00_body_00"]),
            outfit(&["crm_tiger_bengal_m_00_eye_00"]),
        );
        // head_00 is the part written by its joaat
        assert_eq!(super::joaat("crm_tiger_bengal_m_00_head_00"), 0x8B98_0FD7);
        assert_eq!(super::kit_drawables(&xml).unwrap(), (vec![Some(0xF8F8_0C6B_643E_07F0), None, Some(vicerpf_core::hash::name64("crm_tiger_bengal_m_00_body_00"))], false));
    }

    /// A person wears the kit's character, not its first outfit, with the head and body it names by their ids. A part
    /// that is a style of a style takes the drawable at the end, a part with none is left out, and a ring of styles ends.
    #[test]
    fn a_person_wears_the_kits_character_with_its_head_and_body() {
        let part = |key: u32, of: u32, d: &str| format!(r#"<Item type="_0xF795E8BA"><_0x65121749>0x{key:08X}</_0x65121749><_0x080EEC39>0x{of:08X}</_0x080EEC39><_0xEBACF18C><Item><_0x3EADDCD7>Base</_0x3EADDCD7><_0x41ACF8EB hex="1">{d}</_0x41ACF8EB></Item></_0xEBACF18C></Item>"#);
        let outfit = |key: u32, kind: &str, names: &[u32]| {
            let list: String = names.iter().map(|n| format!("<Item><_0x65121749>0x{n:08X}</_0x65121749><_0x3EADDCD7>Base</_0x3EADDCD7></Item>")).collect();
            format!("<Item><_0x65121749>0x{key:08X}</_0x65121749><_0x12F85293><Item><_0x6098A50E>0x2D497CDB</_0x6098A50E><_0x063FA3F2><Item>{kind}</Item></_0x063FA3F2></Item></_0x12F85293><_0xFB5BB20D>{list}</_0xFB5BB20D></Item>")
        };
        let kit = |character: &[u32]| {
            format!(
                "<k>{}{}{}{}{}{}{}<_0x9BCF5F90>{}{}{}{}</_0x9BCF5F90></k>",
                part(1, 0, "0100000000000000"),
                part(2, 0, "0200000000000000"),
                part(3, 4, "0000000000000000"),
                part(4, 5, "0000000000000000"),
                part(5, 0, "0500000000000000"),
                part(6, 0, "0000000000000000"),
                part(7, 7, "0000000000000000"),
                outfit(0xA1, "HEAD", &[1]),
                outfit(0xA2, "HEAD", &[5]),
                outfit(0xA3, "0xBF43786B", &[2]),
                outfit(0xA4, "0x4F31C2D3", character),
            )
        };
        let (mut got, person) = super::kit_drawables(&kit(&[0xA1, 3, 6, 7, 0xA3, 0xA4])).unwrap();
        assert!(person);
        got.sort();
        assert_eq!(got, [Some(1), Some(2), Some(5)]);
        // something the kit does not have
        assert_eq!(super::kit_drawables(&kit(&[3, 9])).unwrap().0, [Some(5), None]);
    }

    /// A ped's model with next to no triangles is refused, and a person's no bigger than a mask; a small fish is not.
    #[test]
    fn a_ped_with_no_body_is_refused() {
        let model = |triangles: u32, side: f64| {
            let j = serde_json::json!({"asset": {"version": "2.0"}, "accessors": [{"count": 3, "min": [0.0, 0.5, 0.0], "max": [0.01, 0.5 + side, 0.01]}, {"count": 3 * triangles}],
                "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}]});
            glb_of(j, &[])
        };
        for (triangles, side, person, whole) in [(2, 0.01, true, false), (2, 0.01, false, false), (2274, 0.08, false, true), (6540, 0.26, true, false), (19988, 0.63, true, true)] {
            assert_eq!(super::has_a_body(&model(triangles, side), person).is_ok(), whole, "{triangles} {side} {person}");
        }
    }

    /// From the package: a person comes out whole and without their watch, a clothing item comes out, and a kit that wears
    /// only a hidden polygon, or a mask, is refused.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn the_package_gives_people_and_clothing() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        let exe = dir.join("game_scarlett_master.exe");
        let tmp = std::env::temp_dir().join(format!("vicerpf-people-{}", std::process::id()));
        let mut model = |kind: &str, key: &str| {
            let out = tmp.join(format!("{key}.glb"));
            super::glb_one(&mut ctx, &exe, &dir, kind, key, &out).map(|()| json_of(&std::fs::read(&out).unwrap()))
        };
        let person = model("ped", "10cb237f2557688d").unwrap();
        let names = |j: &serde_json::Value| j["meshes"].as_array().unwrap().iter().map(|m| m["name"].to_string()).collect::<Vec<_>>();
        assert!(names(&person).len() > 5, "{:?}", names(&person));
        // the watch lies at the feet, 1.02 m under the middle
        let low = person["accessors"].as_array().unwrap().iter().filter(|a| a["min"].as_array().is_some_and(|m| m.len() == 3)).filter(|a| a["max"][1].as_f64().unwrap() < -0.9).count();
        assert_eq!(low, 0, "{:?}", names(&person));
        assert_eq!(names(&model("clothing", "0211d64c").unwrap()).len(), 1);
        for key in ["5c23677fdad9f94a", "30a6255a6b11be68"] {
            let e = model("ped", key).unwrap_err();
            assert!(format!("{e:#}").contains("no body"), "{key}: {e:#}");
        }
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    /// A shop's item takes the drawable of the part it is a style of: its Base shape, or the first with a drawable.
    #[test]
    fn a_clothing_item_takes_the_drawable_of_its_base_part() {
        let shape = |name: &str, d: &str| format!(r#"<Item type="_0x37E52277"><_0x3EADDCD7>{name}</_0x3EADDCD7><_0xE7CB9E1B><_0x41ACF8EB hex="1">{d}</_0x41ACF8EB></_0xE7CB9E1B></Item>"#);
        let part = |key: &str, of: &str, shapes: &str| format!(r#"<Item type="_0xF795E8BA"><_0x65121749>{key}</_0x65121749><_0x080EEC39>{of}</_0x080EEC39><_0xEBACF18C>{shapes}</_0xEBACF18C></Item>"#);
        let xml = format!(
            "<k>{}{}{}{}{}</k>",
            part("0x00000001", "0x0000000A", ""),
            part("0x00000002", "0x0000000B", ""),
            part("0x00000003", "0x0000000C", ""),
            part("0x0000000A", "0x00000000", &(shape("0xDAFF4881", "0200000000000000") + &shape("Base", "0100000000000000"))),
            part("0x0000000B", "0x00000000", &(shape("0xDAFF4881", "0000000000000000") + &shape("0xDAFF4882", "0300000000000000"))),
        );
        let got = |k: u32| super::item_drawable(&xml, k).unwrap();
        // through its base part, without a Base, a base part the kit has not, its own drawable, no such part
        assert_eq!([got(1), got(2), got(3), got(0xA), got(9)], [Some(1), Some(3), None, Some(1), None]);
    }

    /// A ped's skeleton is the fragment its own definition names, not the next one's.
    #[test]
    fn a_ped_definition_names_its_skeleton() {
        let item = |key: &str, rest: &str| format!("<Item type=\"_0xEB66D086\">\n<_0xE91FA78E hex=\"1\">{key}</_0xE91FA78E>\n{rest}</Item>");
        let bone = |f: &str| format!("<_0x93124EBD hex=\"1\">{f}</_0x93124EBD>\n");
        let xml = item("e31e497f36e41a30", &bone("43803930f036c164")) + &item("0100000000000000", "") + &item("0200000000000000", &bone("b7339b00658b88c9"));
        let got = |k: u64| super::definition_fragment(&xml, k);
        assert_eq!([got(0x301ae4367f491ee3), got(1), got(2), got(3)], [Some(0x64c136f030398043), None, Some(0xc9888b65009b33b7), None]);
    }

    /// `assemble` puts a part where its AAP_ bone meets a WAP_ bone of the part before it, whatever the names' case.
    #[test]
    fn a_part_goes_on_its_attach_bone() {
        use serde_json::json;
        let root = json!({ "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }],
            "nodes": [{ "name": "Wpn_Root", "translation": [1.0, 0.0, 0.0], "children": [1] }, { "name": "WAP_PGrip", "translation": [0.0, 2.0, 0.0] }] });
        let grip = json!({ "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "name": "AAP_Pgrip" }] });
        let lost = json!({ "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "name": "AAP_Scope" }] });
        let j = json_of(&super::assemble(&[glb_of(root, &[]), glb_of(grip, &[]), glb_of(lost, &[])]).unwrap());
        let roots: Vec<u64> = j["scenes"][0]["nodes"].as_array().unwrap().iter().map(|n| n.as_u64().unwrap()).collect();
        assert_eq!(roots.len(), 2);
        let m = &j["nodes"][roots[1] as usize]["matrix"];
        assert_eq!([m[12].as_f64().unwrap(), m[13].as_f64().unwrap(), m[14].as_f64().unwrap()], [1.0, 2.0, 0.0]);
    }

    #[test]
    fn a_steps_sizes_and_the_values_naming_parts_are_read() {
        let xml = r#"<_0xD25FFB01 type="_0xD25FFB01" block="6">
    <Item type="_0x0CAEF606">
      <name>0x3459B82D</name>
      <slot>0x39D5E253</slot>
      <_0x61E1E572 n="1">
        <Item>0xD53BADDE</Item>
      </_0x61E1E572>
    </Item>
    <Item type="_0x9A172293">
      <name>0xD53BADDE</name>
      <_0xBA434B0E hex="1">00000000</_0xBA434B0E>
      <_0x3D37E0DF>0.7</_0x3D37E0DF>
      <width>-0.18</width>
      <_0x0341FF8F>false</_0x0341FF8F>
    </Item>
    <Item type="_0x0CAEF606"><name>0x1C038781</name><slot>0x39D5E253</slot><elements n="0" /></Item>"#;
        assert_eq!(super::step_records(xml), [(0x3459_B82D, vec![("3d37e0df".to_string(), 0.7), ("width".to_string(), -0.18)])]);
        let found: Vec<u32> = super::hex_values(xml).collect();
        assert_eq!(found, [0x3459_B82D, 0x39D5_E253, 0xD53B_ADDE, 0xD53B_ADDE, 0x1C03_8781, 0x39D5_E253]);
    }

    /// The tables and vehicles vicerpf knows by itself are found by their hashes.
    #[test]
    fn known_tables_and_vehicles_are_found_by_hash() {
        use vicerpf_core::hash::name64;
        assert_eq!(super::idb_name(name64("idb_weapon")).as_deref(), Some("idb_weapon"));
        assert_eq!(super::idb_name(name64("global")), None);
        let vehicles: Vec<&str> = super::vehicle_names().collect();
        assert_eq!(vehicles.len(), 327);
        assert!(vehicles.contains(&"banshee") && vehicles.contains(&"deviant"));
    }

    #[test]
    fn a_csv_field_is_quoted_when_it_must_be() {
        assert_eq!(super::csv_field("'72 Deviant"), "'72 Deviant");
        assert_eq!(super::csv_field("Shirt, Blue"), "\"Shirt, Blue\"");
        assert_eq!(super::csv_field("12\" Rims"), "\"12\"\" Rims\"");
    }

    #[test]
    fn a_ped_kind_comes_from_its_name() {
        use super::ped_kind;
        assert_eq!([ped_kind("crm_deer_agh_f_00.zft"), ped_kind("crb_owl_barnamerican_m_00.zft"), ped_kind("ambient_femalebody.zft"), ped_kind("cra_toad_cane_m_00.zft")], ["mammal", "bird", "human body", "amphibian"]);
    }

    use super::*;

    /// A weaponinfo's label and base model are read from their fields, the shortest model name the base.
    #[test]
    fn a_weapon_gets_its_label_and_base_model() {
        let xml = "<Item><_0xBA466B50>0x00000001</_0xBA466B50><_0x873EF899>0x00000002</_0x873EF899><_0x873EF899>0x00000003</_0x873EF899></Item>";
        let labels = HashMap::from([(1, "Duke 1922".to_string())]);
        let models = HashMap::from([(2, "w_pi_duke_01_mag_01".to_string()), (3, "w_pi_duke_01".to_string())]);
        let w = weapon("weapon_pistol_service", xml, &labels, &models);
        assert_eq!((w.label.as_deref(), w.model.as_deref()), (Some("Duke 1922"), Some("w_pi_duke_01")));
        assert!(weapon("weapon_drowning", "<Item/>", &labels, &models).label.is_none());
    }

    /// The lists read a PS5 folder: data_concat.rpf and packs_concat.rpf, and the PS5's extensions.
    #[test]
    fn a_ps5_folder_gives_its_lists() {
        use vicerpf_core::{exe::Exe, platform::PS5, rpf::{COL_LOC, COL_NAME}};
        let [rpf, pmt, pft, pldbmt] = [0, 1, 2, 3].map(Some);
        let dir = vicerpf_core::temp::folder("ps5-lists").unwrap();
        let mut exe = Exe::with_exts(&["rpf", "pmt", "pft", "pldbmt"]);
        exe.platform = &PS5;
        let mut ctx = Ctx { exe, ..crate::modpack::tests::ctx() };
        for n in ["idb_weapon", "w_pi_made_01_hi", "weapon_made/weaponinfo", "crb_made_m_00"] {
            ctx.names.add(n);
        }
        let archive = |name: &str, entries| {
            let p = dir.join(name);
            crate::modpack::tests::archive(&crate::modpack::tests::ctx(), &p, &[(COL_LOC, 24), (COL_NAME, 8)], entries);
            let mut b = std::fs::read(&p).unwrap();
            b[0x19] = PS5.letter;
            std::fs::write(p, &b).unwrap();
            b
        };
        // the label of the made-up text table, and the model
        let info = [0x7C40_7083, joaat("w_pi_made_01")].iter().flat_map(|h| h.to_le_bytes()).collect();
        let info = crate::pso::tests::psin(&[(0xC1, info)], &[(0xC1, 8, &[(0xBA46_6B50, 0, 74, 0, 0), (0x873E_F899, 4, 74, 0, 0)])], 1);
        let lang = archive("lang", vec![("idb_weapon", pldbmt, crate::texttable::tests::table())]);
        let models = archive("models", vec![("w_pi_made_01_hi", pft, vec![0; 16])]);
        let metadata = archive("metadata", vec![("weapon_made/weaponinfo", pmt, info)]);
        let peds = archive("peds", vec![("crb_made_m_00", pft, vec![0; 16])]);
        archive("data_concat.rpf", vec![("data/lang/american_final", rpf, lang), ("models/weapons", rpf, models)]);
        archive("packs_concat.rpf", vec![("packs/base/data/weapons/weapon_metadata", rpf, metadata), ("packs/base/models/metaped_fragments", rpf, peds)]);
        let exe = dir.join(PS5.exe);
        std::fs::write(&exe, b"").unwrap();

        let ws = weapons(&ctx, &exe, &dir).unwrap();
        let read: Vec<_> = ws.iter().map(|w| [Some(w.id.as_str()), w.label.as_deref(), w.model.as_deref(), w.entry.as_deref()]).collect();
        assert_eq!(read, [["weapon_made", "Cash", "w_pi_made_01", "w_pi_made_01_hi.pft"].map(Some)]);
        items(&ctx, &dir).unwrap();
        super::peds(&ctx, &exe, &dir, None).unwrap();
    }
}
