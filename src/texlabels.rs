//! Labels for texture store textures whose names the build left out (V48). A store keys each texture by the
//! name64 of its name, but for most vehicle textures no file holds the name. What the package does say is
//! where each one is used, so a texture gets a label from that:
//!
//! - Stickers and liveries: vehicle_metadata.rpf's `_common/stickers.zmt` and `_common/liverys.zmt` hold named
//!   records (a 32-bit name hash) that point at their textures by the 64-bit id. Every other file of that
//!   archive names the records it uses: a vehicle's folder (`jet/vehicleinfostr.zmt`) or a category file of
//!   `_common` (`rims_stickers_centercaps.zmt`). So a texture of one owner's sticker is `jet/sticker_3`, its
//!   stickers counted in the order the records come.
//! - Models: a texture a vehicle model names is `<model>/texture` (with `+N` when N more models use it).
//!
//! `vicerpf names textures` writes the labels beside the name list (`texture-labels.tsv`: hash, tab, label);
//! the viewer and `convert` show a label next to the hash, which stays: it is the store's key.

use crate::Ctx;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

const METADATA: &str = "packs.rpf/packs/base/data/vehicles/vehicle_metadata.rpf";
/// The archive that holds the vehicle model archives, and where they are in it.
const LEVELS: &str = "levels.rpf";
const MODELS: &str = "levels/americas/vehicles/";
/// Files that name the records of every vehicle: they don't say whose a record is.
const SHARED: [&str; 2] = ["lights_and_vehicleinfo", "common_vehicle"];

/// The records of a PSO file's XML (as `convert` writes it) that have a name and 64-bit fields: (name hash,
/// the fields' values). The XML gives such a field's bytes in file order, low first.
pub fn named_records(xml: &str) -> Vec<(u32, Vec<u64>)> {
    let mut out = Vec::new();
    for item in xml.split("<Item ").skip(1) {
        let item = item.split("</Item>").next().unwrap_or(item);
        // the `name` member, written by its name or, without the executable's strings, by its hash
        let hashed = format!("<_0x{:08X}>0x", vicerpf_core::hash::joaat("name"));
        let Some(name) = item.split("<name>0x").nth(1).or_else(|| item.split(hashed.as_str()).nth(1)).and_then(|r| u32::from_str_radix(r.get(..8)?, 16).ok()) else { continue };
        let ids: Vec<u64> = item
            .split("hex=\"1\">")
            .skip(1)
            .filter_map(|r| {
                let h = r.get(..16).filter(|h| r.as_bytes().get(16) == Some(&b'<') && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
                let b: Vec<u8> = (0..8).map(|k| u8::from_str_radix(&h[2 * k..2 * k + 2], 16).unwrap()).collect();
                Some(u64::from_le_bytes(b.try_into().unwrap()))
            })
            .collect();
        if !ids.is_empty() {
            out.push((name, ids));
        }
    }
    out
}

/// The owner a vehicle_metadata file stands for: its vehicle's folder, or for `_common` and the top its stem.
pub fn owner(entry: &str) -> String {
    let (dir, file) = entry.rsplit_once('/').unwrap_or(("", entry));
    let stem = file.split('.').next().unwrap_or(file);
    let dir = dir.rsplit('/').next().unwrap_or(dir);
    if dir.is_empty() || dir == "_common" { stem.to_string() } else { dir.to_string() }
}

/// Labels from records and their owners. `records`: (kind, name hash, texture ids) in file order; `uses`: owner ->
/// the record names it holds. Only `textures` (the stores' keys) get a label.
pub fn record_labels(records: &[(&str, u32, Vec<u64>)], uses: &BTreeMap<String, HashSet<u32>>, textures: &HashSet<u64>) -> HashMap<u64, String> {
    // each texture's owners, and per owner and kind its textures in record order
    let mut owners: HashMap<u64, BTreeSet<&str>> = HashMap::new();
    let mut order: HashMap<(&str, &str), Vec<u64>> = HashMap::new();
    for (owner, names) in uses {
        if SHARED.contains(&owner.as_str()) {
            continue;
        }
        for (kind, name, ids) in records {
            if !names.contains(name) {
                continue;
            }
            for &id in ids.iter().filter(|id| textures.contains(id)) {
                owners.entry(id).or_default().insert(owner);
                let list = order.entry((owner, kind)).or_default();
                if !list.contains(&id) {
                    list.push(id);
                }
            }
        }
    }
    let kind_of: HashMap<u64, &str> = records.iter().flat_map(|(k, _, ids)| ids.iter().map(move |&i| (i, *k))).collect();
    owners
        .into_iter()
        .map(|(id, os)| {
            let first = *os.iter().next().unwrap();
            let kind = kind_of[&id];
            let n = order[&(first, kind)].iter().position(|&x| x == id).unwrap() + 1;
            let more = if os.len() > 1 { format!(" (+{})", os.len() - 1) } else { String::new() };
            (id, format!("{first}/{kind}_{n}{more}"))
        })
        .collect()
}

/// Every label the package gives (see the module's notes).
pub fn build(ctx: &Ctx, game: &Path) -> Result<HashMap<u64, String>> {
    let stores = crate::model::Stores::open(game);
    let textures: HashSet<u64> = stores.hashes().collect();
    let none = |_: u32| None;
    let dict = crate::psin::Dict(&none);
    // stickers and liveries, and what names them
    let (a, _) = ctx.open(&format!("{}/{METADATA}", game.display())).with_context(|| format!("opening {METADATA}"))?;
    let mut records = Vec::new();
    let mut uses: BTreeMap<String, HashSet<u32>> = BTreeMap::new();
    let mut files = Vec::new();
    for e in a.entries.iter().filter(|e| !a.is_archive(e)) {
        let name = ctx.name(e);
        let Ok(d) = a.read(&ctx.exe, e) else { continue };
        // the two record files, by their names' hash (an entry is named by it, without the name list too)
        let kind = [("_common/stickers", "sticker"), ("_common/liverys", "livery")].into_iter().find(|(n, _)| e.name == vicerpf_core::hash::name64(n)).map(|x| x.1);
        match kind {
            Some(kind) => {
                let xml = crate::pso::to_xml(&d, e.virt, &dict)?.with_context(|| format!("{name}: not PSO data"))?;
                records.extend(named_records(&xml).into_iter().map(|(n, ids)| (kind, n, ids)));
            }
            _ => files.push((name, d)),
        }
    }
    let wanted: HashSet<u32> = records.iter().map(|r| r.1).collect();
    for (name, d) in files {
        let found: HashSet<u32> = d.chunks_exact(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).filter(|v| wanted.contains(v)).collect();
        if !found.is_empty() {
            uses.entry(owner(&name)).or_default().extend(found);
        }
    }
    let mut labels = record_labels(&records, &uses, &textures);
    // models: every vehicle model, and the textures it names
    let mut by_model: HashMap<u64, BTreeSet<String>> = HashMap::new();
    let (top, _) = ctx.open(&format!("{}/{LEVELS}", game.display())).with_context(|| format!("opening {LEVELS}"))?;
    let nested: Vec<String> = top.entries.iter().filter(|e| top.is_archive(e)).map(|e| ctx.name(e)).filter(|n| n.starts_with(MODELS) && !n[MODELS.len()..].contains('/')).collect();
    for rel in nested {
        let Ok((a, _)) = ctx.open(&format!("{}/{LEVELS}/{rel}", game.display())) else { continue };
        for e in a.entries.iter().filter(|e| !a.is_archive(e)) {
            let name = ctx.name(e);
            if !name.ends_with(".zft") && !name.ends_with(".zdd") && !name.ends_with(".zdr") {
                continue;
            }
            let Ok(d) = a.read(&ctx.exe, e) else { continue };
            let model = name.rsplit('/').next().unwrap_or(&name).split('.').next().unwrap_or(&name).to_string();
            for o in (0..d.len().saturating_sub(7)).step_by(4) {
                let v = u64::from_le_bytes(d[o..o + 8].try_into().unwrap());
                if textures.contains(&v) {
                    by_model.entry(v).or_default().insert(model.clone());
                }
            }
        }
    }
    for (id, models) in by_model {
        labels.entry(id).or_insert_with(|| {
            let first = models.iter().next().unwrap();
            if models.len() > 1 { format!("{first}/texture (+{})", models.len() - 1) } else { format!("{first}/texture") }
        });
    }
    Ok(labels)
}

/// Real names of store textures that the game builds from two words of other names (`caddy_livery`,
/// `freightcar_decal01`): every pair of the words of `known` names (words of 1 to 12 letters in at least three
/// names) joined by `_`, kept when a store holds its hash.
pub fn word_pairs<'a>(known: impl Iterator<Item = &'a str>, textures: &HashSet<u64>) -> Vec<String> {
    use rayon::prelude::*;
    let mut count: HashMap<String, usize> = HashMap::new();
    for n in known {
        let stem = n.rsplit('/').next().unwrap_or(n).split(['.', '+']).next().unwrap_or(n);
        for w in stem.split('_').filter(|w| (1..=12).contains(&w.len())) {
            *count.entry(w.to_ascii_lowercase()).or_default() += 1;
        }
    }
    let mut words: Vec<String> = count.into_iter().filter(|(_, c)| *c >= 3).map(|(w, _)| w).collect();
    words.sort();
    let mut found: Vec<String> = words
        .par_iter()
        .flat_map_iter(|a| {
            let mut out = Vec::new();
            let mut s = String::with_capacity(32);
            for b in &words {
                s.clear();
                s.push_str(a);
                s.push('_');
                s.push_str(b);
                if textures.contains(&vicerpf_core::hash::murmur3_lo(s.as_bytes())) {
                    out.push(s.clone());
                }
            }
            out.into_iter()
        })
        .collect();
    found.sort();
    found
}

/// Where the labels are kept: beside the name list.
pub fn path() -> Option<PathBuf> {
    vicerpf_core::names::Names::data_dir().map(|d| d.join("texture-labels.tsv"))
}

/// Writes the labels (hash, tab, label; sorted by hash).
pub fn save(labels: &HashMap<u64, String>, p: &Path) -> Result<()> {
    let sorted: BTreeMap<u64, &String> = labels.iter().map(|(k, v)| (*k, v)).collect();
    let text: String = sorted.into_iter().map(|(k, v)| format!("{k:016x}\t{v}\n")).collect();
    crate::put_new(p, text.as_bytes(), true)
}

/// The labels `names textures` wrote, read once (none when there is no file).
pub fn get() -> &'static HashMap<u64, String> {
    static L: std::sync::OnceLock<HashMap<u64, String>> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        let Some(text) = path().and_then(|p| std::fs::read_to_string(p).ok()) else { return HashMap::new() };
        text.lines().filter_map(|l| {
            let (h, label) = l.split_once('\t')?;
            Some((u64::from_str_radix(h, 16).ok()?, label.to_string()))
        }).collect()
    })
}

/// A texture's file stem in `convert`'s output: its name when the name list has it, else its label (if any)
/// before its hash, `jet.sticker_3.38bd28950eaed980`; `mod pack` reads the hash back from the last part.
pub fn stem(hash: u64, name: Option<&str>) -> String {
    if let Some(n) = name {
        return crate::safe(n);
    }
    match get().get(&hash) {
        Some(l) => format!("{}.{hash:016x}", crate::safe(&l.replace('/', ".").replace(' ', "").replace(['(', ')'], ""))),
        None => format!("{hash:016x}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sticker record and a livery record, as `convert` writes them, and a record without a name.
    #[test]
    fn records_and_owners_make_labels() {
        let xml = r#"<x><Item type="_0xED9CF5DF">
      <name>0x0E1B6C7C</name>
      <_0x3950A760 hex="1">2118404f0f579598</_0x3950A760>
      <_0xAA79DF8A hex="1">0000000000000000</_0xAA79DF8A>
    </Item><Item type="_0x1"><_0x2 hex="1">0100000000000000</_0x2></Item>
    <Item type="_0xED9CF5DF"><name>0x00000002</name><_0x3950A760 hex="1">0200000000000000</_0x3950A760></Item></x>"#;
        let r = named_records(xml);
        assert_eq!(r, vec![(0x0E1B_6C7C, vec![0x9895_570F_4F40_1821, 0]), (2, vec![2])]);
        assert_eq!(owner("jet/vehicleinfostr.zmt"), "jet");
        assert_eq!(owner("_common/rims_stickers_centercaps.zmt"), "rims_stickers_centercaps");
        assert_eq!(owner("lights_and_vehicleinfo.zmt"), "lights_and_vehicleinfo");
        let records: Vec<(&str, u32, Vec<u64>)> = r.into_iter().map(|(n, ids)| ("sticker", n, ids)).collect();
        let uses: BTreeMap<String, HashSet<u32>> = [
            ("jet".to_string(), HashSet::from([0x0E1B_6C7C, 2])),
            ("jet2".to_string(), HashSet::from([2])),
            (SHARED[0].to_string(), HashSet::from([0x0E1B_6C7C])),
        ]
        .into();
        let textures = HashSet::from([0x9895_570F_4F40_1821, 2]);
        let l = record_labels(&records, &uses, &textures);
        assert_eq!(l[&0x9895_570F_4F40_1821], "jet/sticker_1");
        assert_eq!(l[&2], "jet/sticker_2 (+1)");
        assert_eq!(l.len(), 2, "a zero id is not a texture: {l:?}");
    }

    /// With VICERPF_GAME_DIR: the labels of the package (stickers by their vehicle, textures by their models)
    /// and the texture names two words make, as counted on 1.0.2.1; Jet's own stickers among them.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn the_package_labels_its_textures() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        // owners and models are named by the entries' names: the user's name list
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
        let labels = build(&ctx, &dir).unwrap();
        let stickers = labels.values().filter(|l| l.contains("/sticker_")).count();
        let jet = labels.values().filter(|l| l.starts_with("jet/sticker_")).count();
        let models = labels.values().filter(|l| l.contains("/texture")).count();
        println!("{} labels: {stickers} stickers ({jet} of jet), {models} by model", labels.len());
        assert!(stickers >= 5_000 && models >= 2_400 && jet >= 15, "{stickers} {models} {jet}");
        assert_eq!(labels[&0xde78_2899_0753_1ad3], "jet/sticker_6");
        let textures: HashSet<u64> = crate::model::Stores::open(&dir).hashes().collect();
        let mut words = vicerpf_core::names::Names::default();
        for n in ["caddy_x_y", "livery_a_b", "a_livery_c", "livery_d", "caddy_z_q", "caddy_w_r"] {
            words.add(n);
        }
        let pairs = word_pairs(words.all(), &textures);
        assert!(pairs.contains(&"caddy_livery".to_string()), "{pairs:?}");
    }
}
