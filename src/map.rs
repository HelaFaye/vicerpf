//! The world map: every entity of the game's map files (`.zmap`, on PS5 `.pmap`, PSO resources) as one index, `map.bin` in the
//! vicerpf data folder, which `vicerpf map build` writes and the desktop window's map draws.
//!
//! An entity is an item of a map file's entity array with a `<position>`; its archetype is the joaat in
//! `_0xA023A02C` (in ss_07_hd_11_104_154.zmap, 0xEA2C0718 is ss_07_coastal_01_dtl). Its layer comes from the map
//! file's name: `_slod` (super low detail), `_lod`, `_hd`, else other.
//!
//! map.bin: "VRMAP1\0\0", u32 file count, each file as u16 length and its path (UTF-8), u32 entity count, then
//! 20 bytes an entity: f32 x, y, z, u32 archetype, u32 file (index; the top byte is the layer: 0 hd, 1 lod,
//! 2 slod, 3 other).

use crate::psin::Dict;
use crate::Ctx;
use anyhow::{ensure, Context, Result};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

pub const MAGIC: &[u8; 8] = b"VRMAP1\0\0";

/// One entity: position, archetype (joaat of its name).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Entity {
    pub pos: [f32; 3],
    pub archetype: u32,
}

/// The layer of a map file by its name: 0 hd, 1 lod, 2 slod, 3 other.
pub fn layer(name: &str) -> u8 {
    let n = name.to_ascii_lowercase();
    if n.contains("_slod") {
        2
    } else if n.contains("_lod") {
        1
    } else if n.contains("_hd") {
        0
    } else {
        3
    }
}

/// What an entity's item has in `pso::to_xml`: its place and its archetype.
const TAGS: [&str; 2] = ["position", "_0xA023A02C"];

/// The entity of an item, from the texts of its `TAGS`: None without a place.
fn entity([place, archetype]: [Option<&str>; 2]) -> Option<Entity> {
    let v: Vec<f32> = place?.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    if v.len() != 3 || v.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let archetype = archetype.and_then(|h| u32::from_str_radix(h.trim().trim_start_matches("0x"), 16).ok()).unwrap_or(0);
    Some(Entity { pos: [v[0], v[1], v[2]], archetype })
}

/// The entities of a map file's XML (`pso::to_xml`): each `<Item>` that has a `<position>`.
#[cfg(test)]
fn entities(xml: &str) -> Vec<Entity> {
    xml.split("<Item type=").skip(1).filter_map(|item| entity(TAGS.map(|t| tag(item, t)))).collect()
}

/// The text of the first `<name>...</name>` in `s`.
#[cfg(test)]
fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let a = s.find(&open)? + open.len();
    Some(&s[a..a + s[a..].find("</")?])
}

/// Where map.bin lives.
pub fn index_path() -> Option<PathBuf> {
    vicerpf_core::names::Names::data_dir().map(|d| d.join("map.bin"))
}

/// map.bin's bytes for `files` (path, layer, entities).
pub fn encode(files: &[(String, u8, Vec<Entity>)]) -> Result<Vec<u8>> {
    ensure!(files.len() < 1 << 24, "more map files than map.bin holds");
    let mut out = MAGIC.to_vec();
    out.extend((files.len() as u32).to_le_bytes());
    for (p, _, _) in files {
        out.extend((p.len() as u16).to_le_bytes());
        out.extend(p.as_bytes());
    }
    let n: usize = files.iter().map(|f| f.2.len()).sum();
    out.extend((n as u32).to_le_bytes());
    for (i, (_, l, es)) in files.iter().enumerate() {
        for e in es {
            for v in e.pos {
                out.extend(v.to_le_bytes());
            }
            out.extend(e.archetype.to_le_bytes());
            out.extend((i as u32 | (*l as u32) << 24).to_le_bytes());
        }
    }
    Ok(out)
}

/// The files and entities of map.bin's bytes: (files, [(entity, file, layer)]).
pub fn decode(b: &[u8]) -> Result<(Vec<String>, Vec<(Entity, u32, u8)>)> {
    ensure!(b.starts_with(MAGIC), "not a vicerpf map index");
    let mut at = 8;
    let u32_at = |at: &mut usize| -> Result<u32> {
        let v = u32::from_le_bytes(b.get(*at..*at + 4).context("map.bin ends early")?.try_into()?);
        *at += 4;
        Ok(v)
    };
    let nf = u32_at(&mut at)? as usize;
    let mut files = Vec::with_capacity(nf);
    for _ in 0..nf {
        let l = u16::from_le_bytes(b.get(at..at + 2).context("map.bin ends early")?.try_into()?) as usize;
        files.push(String::from_utf8(b.get(at + 2..at + 2 + l).context("map.bin ends early")?.to_vec())?);
        at += 2 + l;
    }
    let n = u32_at(&mut at)? as usize;
    let mut es = Vec::with_capacity(n);
    for r in b.get(at..at + 20 * n).context("map.bin ends early")?.chunks_exact(20) {
        let f = |i: usize| f32::from_le_bytes(r[i..i + 4].try_into().unwrap());
        let w = u32::from_le_bytes(r[16..20].try_into().unwrap());
        es.push((Entity { pos: [f(0), f(4), f(8)], archetype: u32::from_le_bytes(r[12..16].try_into().unwrap()) }, w & 0xFF_FFFF, (w >> 24) as u8));
    }
    Ok((files, es))
}

/// What `edit` does to an entity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Edit {
    /// to this position
    Move([f32; 3]),
    /// a copy of it at this position, with an ID of its own (its archetype's name64 kept)
    Copy([f32; 3]),
    /// taken out (`<Item delete="1">`)
    Delete,
}

/// A map file's XML (`pso::to_xml`, maybe edited before) with `what` done to the entity at `pos` (within
/// 5 cm) whose archetype is `archetype`. A copy goes at the end of the entities, without the extensions
/// of the one it copies (an added item cannot hold items of its own yet).
pub fn edit(xml: &str, pos: [f32; 3], archetype: u32, what: Edit) -> Result<String> {
    let x = roxmltree::Document::parse(xml).context("reading the map file's XML")?;
    let arr = x.root_element().children().find(|n| matches!(n.tag_name().name(), "entities" | "_0xCCAB9307")).context("the XML has no entities")?;
    let text = |n: roxmltree::Node, k: &str| n.children().find(|c| c.tag_name().name() == k).and_then(|c| c.text()).unwrap_or("").trim().to_string();
    let at = |s: &str| -> Option<[f32; 3]> {
        let v: Vec<f32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (v.len() == 3).then(|| [v[0], v[1], v[2]])
    };
    let items: Vec<_> = arr.children().filter(|n| n.is_element()).collect();
    let hit = items
        .iter()
        .find(|n| {
            n.attribute("delete").is_none()
                && u32::from_str_radix(text(**n, "_0xA023A02C").trim_start_matches("0x"), 16).ok() == Some(archetype)
                && at(&text(**n, "position")).is_some_and(|p| (0..3).all(|i| (p[i] - pos[i]).abs() < 0.05))
        })
        .with_context(|| format!("no entity {archetype:08X} at {:.2}, {:.2}, {:.2} in this map file", pos[0], pos[1], pos[2]))?;
    let r = hit.range();
    let item = &xml[r.clone()];
    let place = |s: &str, to: [f32; 3]| -> Result<String> {
        let (a, b) = (s.find("<position>").context("an entity without a position")? + 10, s.find("</position>").context("an entity without a position")?);
        Ok(format!("{}{}, {}, {}{}", &s[..a], to[0], to[1], to[2], &s[b..]))
    };
    let lod_dist = text(*hit, "_0xBF74DFA7").parse::<f32>().ok().filter(|d| *d > 0.0).unwrap_or(0.0);
    Ok(match what {
        Edit::Move(to) => grow(&format!("{}{}{}", &xml[..r.start], place(item, to)?, &xml[r.end..]), to, lod_dist)?,
        Edit::Delete => format!("{}{}{}", &xml[..r.start], item.replacen("<Item ", "<Item delete=\"1\" ", 1), &xml[r.end..]),
        Edit::Copy(to) => {
            let mut c = place(item, to)?;
            // a new ID: the old one with its bits turned by the position, so two copies differ
            let id = |c: &mut String, tag: &str| -> Result<()> {
                let open = format!("<{tag} hex=\"1\">");
                if let Some(a) = c.find(&open).map(|a| a + open.len()) {
                    let b = a + c[a..].find('<').context("an ID without an end")?;
                    let v = u64::from_str_radix(&c[a..b], 16).context("an ID that is not hex")?;
                    let k = to.iter().fold(0x1F1A_A318_53D5_F761u64, |k, f| k.rotate_left(21) ^ f.to_bits() as u64);
                    c.replace_range(a..b, &format!("{:016x}", v ^ k));
                }
                Ok(())
            };
            // _0xC8A7B90A stays: it is the archetype's name64 (its bytes reversed), which the game looks
            // the model up by; a copy with another value is not drawn (V11, 2026-12-19)
            id(&mut c, "ID")?;
            if let (Some(a), Some(b)) = (c.find("<Extensions n=\""), c.find("</Extensions>")) {
                c.replace_range(a..b + 13, "<Extensions n=\"0\" />");
            }
            let last = items.last().unwrap().range().end;
            let n = arr.attribute_node("n").context("the entities without n")?.range_value();
            let indent = &xml[xml[..r.start].rfind('\n').map_or(0, |i| i + 1)..r.start];
            grow(&format!("{}{}{}\n{indent}{c}{}", &xml[..n.start], items.len() + 1, &xml[n.end..last], &xml[last..]), to, lod_dist)?
        }
    })
}

/// How far around an entity's position its model may reach, for the map file's boxes.
// shortcut: one size for every model (a billboard is about 25 m tall); the archetype's own bounds would be tighter
const REACH: f32 = 30.0;

/// The map file's two boxes grown to hold an entity at `p`: the box of its entities (the game does not draw an
/// entity outside it) and the box it is streamed in from (that box and the entity's LOD distance).
fn grow(xml: &str, p: [f32; 3], lod_dist: f32) -> Result<String> {
    let mut out = xml.to_string();
    let r = REACH + lod_dist;
    for (tags, d, low) in [
        (["entitiesExtentsMin", "_0x1C75BCF1"], REACH, true),
        (["entitiesExtentsMax", "_0x6D074437"], REACH, false),
        (["streamingExtentsMin", "_0xDD22821F"], r, true),
        (["streamingExtentsMax", "_0xA22EA335"], r, false),
    ] {
        let x = roxmltree::Document::parse(&out).context("reading the map file's XML")?;
        let Some(n) = x.root_element().children().find(|c| tags.contains(&c.tag_name().name())) else { continue };
        let Some(t) = n.first_child().filter(|t| t.is_text()) else { continue };
        let mut v: Vec<f32> = t.text().unwrap_or("").split(',').filter_map(|s| s.trim().parse().ok()).collect();
        if v.len() < 3 {
            continue;
        }
        for i in 0..3 {
            v[i] = if low { v[i].min(p[i] - d) } else { v[i].max(p[i] + d) };
        }
        if v.len() > 3 {
            v[3] = v[0]; // the game's files repeat x in the fourth lane
        }
        let s = v.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(", ");
        let range = t.range();
        out.replace_range(range, &s);
    }
    Ok(out)
}

/// `vicerpf map export`: every entity of map.bin (`index`) as a line of CSV, after a header: its world
/// position, its model's name (empty when `name` has none), the model's joaat, its layer and its map file.
/// Returns the number of entities.
pub fn export(index: &[u8], name: impl Fn(u32) -> Option<String>, out: &mut impl std::io::Write) -> Result<usize> {
    let (files, es) = decode(index)?;
    writeln!(out, "x,y,z,model,model_hash,layer,map_file")?;
    for (e, f, l) in &es {
        let model = name(e.archetype).unwrap_or_default();
        let layer = ["hd", "lod", "slod", "other"].get(*l as usize).copied().unwrap_or("other");
        let file = files.get(*f as usize).context("an entity of a map file map.bin does not list")?;
        writeln!(out, "{},{},{},{model},0x{:08X},{layer},{file}", e.pos[0], e.pos[1], e.pos[2], e.archetype)?;
    }
    Ok(es.len())
}

/// `vicerpf map build <game>`: every map file of the package read once into map.bin (or `out`).
pub fn build(ctx: &Ctx, game: &Path, out: Option<&Path>) -> Result<()> {
    // the name in TAGS, and no other: the executable's strings are not the same in every build (the PS5's has `Position`)
    let named = |h: u32| (h == vicerpf_core::hash::joaat(TAGS[0])).then(|| TAGS[0].to_string());
    let ext = ctx.exe.platform.ext("map");
    let mut files = Vec::new();
    let mut failed = 0;
    // four at a time and behind other programs, so a game can run beside it
    let four = rayon::ThreadPoolBuilder::new().num_threads(4).stack_size(8 << 20).start_handler(|_| crate::below_normal()).build()?;
    for a in ctx.archives(game)? {
        let maps: Vec<_> = a.entries.iter().filter(|e| e.virt > 0 && ctx.name(e).ends_with(&ext)).collect();
        if maps.is_empty() {
            continue;
        }
        let read = maps
            .par_iter()
            .map(|e| {
                let dict = Dict(&named);
                let name = ctx.name(e);
                let es = a.read(&ctx.exe, e).and_then(|d| crate::pso::items(&d, e.virt, &dict, TAGS)).map(|x| x.unwrap_or_default().iter().filter_map(|i| entity(i.each_ref().map(Option::as_deref))).collect::<Vec<_>>());
                (format!("{}/{name}", a.label), layer(&name), es)
            });
        let done: Vec<_> = four.install(|| read.collect());
        for (p, l, es) in done {
            match es {
                Ok(es) if !es.is_empty() => files.push((p, l, es)),
                Ok(_) => {}
                Err(e) => {
                    eprintln!("{p}: {e:#}");
                    failed += 1;
                }
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let bytes = encode(&files)?;
    let path = match out {
        Some(p) => p.to_path_buf(),
        None => index_path().context("no vicerpf data folder")?,
    };
    crate::put_new(&path, &bytes, true)?;
    let n: usize = files.iter().map(|f| f.2.len()).sum();
    let per = |l: u8| files.iter().filter(|f| f.1 == l).map(|f| f.2.len()).sum::<usize>();
    println!("{} map files, {n} entities (hd {}, lod {}, slod {}, other {}), {failed} map files not read -> {} ({} MB)", files.len(), per(0), per(1), per(2), per(3), path.display(), bytes.len() >> 20);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Entities come from the items with a position, their archetype from _0xA023A02C; map.bin goes out and back.
    #[test]
    fn a_map_file_gives_its_entities_and_the_index_comes_back() {
        let xml = r#"<x><_0xCCAB9307 n="2"><Item type="_0xCE501483"><position>-1485.451, 101.749695, 1.334652</position><_0xA023A02C>0xEA2C0718</_0xA023A02C></Item><Item type="_0xCE501483"><rotation>0, 0, 0, 1</rotation></Item><Item type="_0xCE501483"><position>1, 2, 3</position></Item></_0xCCAB9307></x>"#;
        let es = entities(xml);
        assert_eq!(es, vec![Entity { pos: [-1485.451, 101.749695, 1.334652], archetype: 0xEA2C0718 }, Entity { pos: [1.0, 2.0, 3.0], archetype: 0 }]);
        assert_eq!([layer("ss_07_hd_11_104_154.zmap"), layer("ss_09_slod1_24_1026_1529.zmap"), layer("ss_09_lod_1.zmap"), layer("x.zmap")], [0, 2, 1, 3]);
        let files = vec![("a.rpf/m_hd.zmap".to_string(), 0u8, es.clone()), ("b.rpf/m_slod1.zmap".to_string(), 2, vec![es[1]])];
        let (names, back) = decode(&encode(&files).unwrap()).unwrap();
        assert_eq!(names, ["a.rpf/m_hd.zmap", "b.rpf/m_slod1.zmap"]);
        assert_eq!(back, vec![(es[0], 0, 0), (es[1], 0, 0), (es[1], 1, 2)]);
        assert!(decode(b"nope").is_err());
        let mut csv = Vec::new();
        let n = export(&encode(&files).unwrap(), |h| (h == 0xEA2C0718).then(|| "ss_07_coastal_01_dtl".to_string()), &mut csv).unwrap();
        assert_eq!(n, 3);
        assert_eq!(String::from_utf8(csv).unwrap(), "x,y,z,model,model_hash,layer,map_file\n-1485.451,101.749695,1.334652,ss_07_coastal_01_dtl,0xEA2C0718,hd,a.rpf/m_hd.zmap\n1,2,3,,0x00000000,hd,a.rpf/m_hd.zmap\n1,2,3,,0x00000000,slod,b.rpf/m_slod1.zmap\n");
    }

    /// The map of a PS5 folder, whose map files are `.pmap`: an entity's place is found without the executable's strings.
    #[test]
    fn a_ps5_folder_gives_its_map() {
        use vicerpf_core::{exe::Exe, hash, platform::PS5, rpf};
        let dir = vicerpf_core::temp::folder("ps5-map").unwrap();
        let mut ctx = Ctx { exe: Exe::with_exts(&["rpf", "pmap"]), ..crate::modpack::tests::ctx() };
        ctx.exe.platform = &PS5;
        ctx.names.add("made_hd");
        // a list of one entity, at 1, 2, 3
        let entity = [1f32, 2.0, 3.0].iter().flat_map(|f| f.to_le_bytes()).chain(0x1234u32.to_le_bytes()).collect();
        let list = [1u32, 1, 1, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let types: [(u32, u32, &[_]); 2] = [(0xCE50_1483, 16, &[(hash::joaat("position"), 0, 50, 0, 0), (0xA023_A02C, 12, 74, 0, 0)]), (0xC1, 16, &[(0xCCAB_9307, 0, 92, 1, 0), (0x100, 0, 5, 0, 0xCE50_1483)])];
        let (file, virt) = crate::pso::resource::tests::resource(&types, (0xE1, &[]), &[(0xCE50_1483, entity), (0xC1, list)], 2);
        let p = dir.join("levels_concat.rpf");
        let cols = [(rpf::COL_LOC, 24), (rpf::COL_NAME, 8), (rpf::COL_TEXTURES, 8), (rpf::COL_LOC_RSC, 20), (rpf::COL_CHUNKS, 8)];
        vicerpf_core::write::resource_archive(&p, &cols, hash::name64("made_hd"), 1, virt as u32, &file);
        let mut b = std::fs::read(&p).unwrap();
        b[0x19] = PS5.letter;
        std::fs::write(&p, b).unwrap();
        let out = dir.join("map.bin");
        build(&ctx, &dir, Some(&out)).unwrap();
        let (files, es) = decode(&std::fs::read(out).unwrap()).unwrap();
        assert_eq!(files, ["levels_concat.rpf/made_hd.pmap"]);
        assert_eq!(es, [(Entity { pos: [1.0, 2.0, 3.0], archetype: 0x1234 }, 0, 0)]);
    }

    /// An entity found by its place and archetype is moved, copied (a new ID, its archetype's name64 kept, no extensions, n one more)
    /// or marked for deletion; another place is refused.
    #[test]
    fn an_entity_is_moved_copied_and_deleted() {
        let xml = "<x block=\"1\">\n  <_0xCCAB9307 n=\"2\">\n    <Item type=\"_0xCE501483\">\n      <ID hex=\"1\">00000000000000aa</ID>\n      <_0xC8A7B90A hex=\"1\">2f7f4175c20531f1</_0xC8A7B90A>\n      <Extensions n=\"1\">\n        <Item type=\"e\" />\n      </Extensions>\n      <position>1, 2, 3</position>\n      <_0xA023A02C>0xEA2C0718</_0xA023A02C>\n    </Item>\n    <Item type=\"_0xCE501483\">\n      <ID hex=\"1\">00000000000000bb</ID>\n      <position>4, 5, 6</position>\n      <_0xA023A02C>0x00000001</_0xA023A02C>\n    </Item>\n  </_0xCCAB9307>\n</x>\n";
        let m = edit(xml, [1.0, 2.0, 3.01], 0xEA2C0718, Edit::Move([1.0, 2.0, 28.5])).unwrap();
        assert_eq!(m, xml.replace("<position>1, 2, 3<", "<position>1, 2, 28.5<"));
        let d = edit(&m, [4.0, 5.0, 6.0], 1, Edit::Delete).unwrap();
        assert_eq!(d, m.replace("<Item type=\"_0xCE501483\">\n      <ID hex=\"1\">00000000000000bb", "<Item delete=\"1\" type=\"_0xCE501483\">\n      <ID hex=\"1\">00000000000000bb"));
        assert!(edit(&d, [4.0, 5.0, 6.0], 1, Edit::Delete).is_err(), "a deleted entity is not found again");
        let c = edit(&d, [1.0, 2.0, 28.5], 0xEA2C0718, Edit::Copy([7.0, 8.0, 9.0])).unwrap();
        assert!(c.contains("<_0xCCAB9307 n=\"3\">"), "{c}");
        let copy = &c[c.rfind("<Item type").unwrap()..];
        assert!(copy.contains("<position>7, 8, 9</position>") && copy.contains("<Extensions n=\"0\" />") && !copy.contains("00000000000000aa"), "{copy}");
        assert!(copy.contains("<_0xC8A7B90A hex=\"1\">2f7f4175c20531f1<"), "the archetype's name64 is kept: {copy}");
        assert!(roxmltree::Document::parse(&c).is_ok());
        assert!(edit(xml, [9.0, 9.0, 9.0], 0xEA2C0718, Edit::Delete).is_err());
    }

    /// An entity's _0xC8A7B90A is its archetype's name64 with the bytes reversed (ky_40_hd_8_60_90's billboard,
    /// whose copies were not drawn in the game while map copy changed it), so a copy keeps it.
    #[test]
    fn an_entitys_c8a7b90a_is_its_archetypes_name64_reversed() {
        use vicerpf_core::hash::{joaat, name64};
        assert_eq!(joaat("prefab_am_billboard_l_10a"), 0x3171_1506);
        assert_eq!(format!("{:016x}", name64("prefab_am_billboard_l_10a").swap_bytes()), "2f7f4175c20531f1");
    }

    #[test]
    fn a_moved_or_copied_entity_grows_the_map_files_boxes() {
        // the game skipped a copy placed outside its map file's box of entities (the twenty-third launch)
        let xml = "<x block=\"1\">\n  <_0xDD22821F>-500, -500, -100, -500</_0xDD22821F>\n  <_0xA22EA335>500, 500, 100, 500</_0xA22EA335>\n  <_0x1C75BCF1>-50, -50, 0, -50</_0x1C75BCF1>\n  <_0x6D074437>50, 50, 15, 50</_0x6D074437>\n  <_0xCCAB9307 n=\"1\">\n    <Item type=\"_0xCE501483\">\n      <ID hex=\"1\">00000000000000aa</ID>\n      <position>1, 2, 3</position>\n      <_0xA023A02C>0x00000001</_0xA023A02C>\n      <_0xBF74DFA7>600</_0xBF74DFA7>\n    </Item>\n  </_0xCCAB9307>\n</x>\n";
        let m = edit(xml, [1.0, 2.0, 3.0], 1, Edit::Move([-70.0, 2.0, 11.0])).unwrap();
        assert!(m.contains("<_0x1C75BCF1>-100, -50, -19, -100</_0x1C75BCF1>"), "{m}");
        assert!(m.contains("<_0x6D074437>50, 50, 41, 50</_0x6D074437>"), "{m}");
        assert!(m.contains("<_0xDD22821F>-700, -628, -619, -700</_0xDD22821F>"), "{m}");
        assert!(m.contains("<_0xA22EA335>560, 632, 641, 560</_0xA22EA335>"), "{m}");
        let c = edit(&m, [-70.0, 2.0, 11.0], 1, Edit::Copy([0.0, 0.0, 0.0])).unwrap();
        assert!(c.contains("<_0x1C75BCF1>-100, -50, -30, -100</_0x1C75BCF1>"), "{c}");
        let d = edit(&c, [0.0, 0.0, 0.0], 1, Edit::Delete).unwrap();
        assert!(d.contains("<_0x1C75BCF1>-100, -50, -30, -100</_0x1C75BCF1>"), "a delete leaves the boxes: {d}");
    }

    /// With VICERPF_GAME_DIR: an entity copied in its own map file when the last entity there has extensions
    /// (ky_40_hd_8_60_90: billboard prefab_am_billboard_l_10a). New items start as the last plain one, so the file is
    /// written and reads back as the edited XML.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn an_entity_is_copied_in_a_file_whose_last_entity_has_extensions() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let path = format!("{}/levels.rpf/levels/americas/map/environment/island_01/tr_tropics/tr_kyl/ky_metadata.rpf/ky_40_hd_8_60_90.zmap", dir.display());
        let (a, e) = ctx.open(&path).unwrap();
        let e = e.unwrap();
        let d = a.read(&ctx.exe, &e).unwrap();
        // the member names (position, Extensions) from the executable's strings, as `convert` writes them
        let names = crate::convert::joaat_names(&dir.join("game_scarlett_master.exe")).unwrap();
        let lookup = |h: u32| names.get(&h).cloned();
        let dict = crate::psin::Dict(&lookup);
        let x = crate::pso::to_xml(&d, e.virt, &dict).unwrap().unwrap();
        let last = x[..x.rfind("</_0xCCAB9307>").unwrap()].rfind("<Item type=\"_0xCE501483\">").unwrap();
        assert!(!x[last..].contains("<Extensions n=\"0\" />"), "the last entity has extensions");
        let at = [-2328.3533, -5819.5137, 1.24108];
        let y = edit(&x, at, vicerpf_core::hash::joaat("prefab_am_billboard_l_10a"), Edit::Copy([at[0], at[1], at[2] + 8.0])).unwrap();
        let g = crate::pso::apply(&d, e.virt, &y).unwrap();
        let virt = g.len() - (d.len() - e.virt as usize);
        assert_eq!(crate::pso::to_xml(&g, virt as u64, &dict).unwrap().unwrap(), y);
        println!("{}: {} bytes to {}, the copy read back", path, d.len(), g.len());
    }
}
