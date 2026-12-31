//! Files of GTA V that the player exported (`--gta5 <folder>`), for what a mod uses and does not have itself. They are
//! plain files, found by name: GTA V's own archives are encrypted and are not read.
//!
//! Most things in a mod are named by a 32-bit hash, so a file is found by the hash of its name. The folder can hold far
//! more than a mod needs. Its `.ytyp` files and its gtxd files are read whole, any other file only when it is asked for.

use crate::modpack;
use crate::ymap::{self, Archetype};
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use vicerpf_core::hash::joaat;

/// The kinds of file that are looked at. All others in the folder are passed over.
const KINDS: [&str; 6] = ["ydr", "ydd", "yft", "ytd", "ybn", "ytyp"];

pub struct Files {
    found: HashMap<(u32, &'static str), Vec<PathBuf>>,
    /// each archetype of the `.ytyp` files, with the file it is from
    types: HashMap<u32, Vec<(Archetype, PathBuf)>>,
    /// the `.ytd` that a `.ytd` goes on in, by the gtxd files
    parents: HashMap<u32, Vec<u32>>,
    /// files that do not read, with why
    pub broken: Vec<String>,
}

impl Files {
    pub fn open(dir: &Path) -> Result<Files> {
        ensure!(dir.is_dir(), "--gta5 {}: that is not a folder", dir.display());
        let mut all = modpack::files(dir)?;
        all.sort();
        let mut f = Files { found: HashMap::new(), types: HashMap::new(), parents: HashMap::new(), broken: Vec::new() };
        for (rel, path) in all {
            let low = rel.to_lowercase();
            let Some((stem, ext)) = low.rsplit('/').next().and_then(|n| n.rsplit_once('.')) else { continue };
            let Some(kind) = KINDS.iter().copied().find(|k| *k == ext).or(gtxd(&low).then_some("gtxd")) else { continue };
            if matches!(kind, "ytyp" | "gtxd") {
                if let Err(e) = f.add(kind, &path) {
                    f.broken.push(format!("{}: {e:#}", path.display()));
                }
            }
            f.found.entry((joaat(stem), kind)).or_default().push(path);
        }
        ensure!(!f.found.is_empty(), "--gta5 {}: it has none of the files this looks for (.{} and gtxd). Give the folder with the files you exported, not GTA V's own", dir.display(), KINDS.join(", ."));
        Ok(f)
    }

    /// Reads a `.ytyp` or a gtxd file, which is XML or the game's own binary form of it.
    fn add(&mut self, kind: &str, path: &Path) -> Result<()> {
        let d = std::fs::read(path)?;
        if kind == "gtxd" {
            let xml = if d.starts_with(crate::rbf::MAGIC) { crate::rbf::to_xml(&d)? } else { String::from_utf8(d).ok().context("it is not text: export it as XML")? };
            let pairs = parents(&xml)?;
            ensure!(!pairs.is_empty(), "it names no .ytd that goes on in another");
            for (child, parent) in pairs {
                let l = self.parents.entry(child).or_default();
                if !l.contains(&parent) {
                    l.push(parent);
                }
            }
            return Ok(());
        }
        let ymap::File::Types(t) = ymap::read(&d)? else { bail!("it is a .ymap by another name") };
        for a in t.archetypes {
            self.types.entry(a.name).or_default().push((a, path.to_path_buf()));
        }
        Ok(())
    }

    /// The file of this kind with that name. Two of one name have to be the same: nothing here says which one the game uses.
    pub fn find(&self, name: u32, kind: &'static str) -> Result<Option<&Path>> {
        let Some((first, more)) = self.found.get(&(name, kind)).and_then(|l| l.split_first()) else { return Ok(None) };
        if !more.is_empty() {
            let read = |p: &PathBuf| std::fs::read(p).with_context(|| p.display().to_string());
            let bytes = read(first)?;
            for p in more {
                ensure!(read(p)? == bytes, "{} and {}", first.display(), p.display());
            }
        }
        Ok(Some(first))
    }

    /// The first file of this kind with that name, for one that is only named and not read.
    pub fn first(&self, name: u32, kind: &'static str) -> Option<&Path> {
        self.found.get(&(name, kind))?.first().map(PathBuf::as_path)
    }

    /// The archetype with that name and the `.ytyp` it is from. It has to be the same in each `.ytyp` that has it.
    pub fn archetype(&self, name: u32) -> Result<Option<(&Archetype, &Path)>> {
        let Some(((first, from), more)) = self.types.get(&name).and_then(|l| l.split_first()) else { return Ok(None) };
        if !more.is_empty() {
            let text = format!("{first:?}");
            for (a, path) in more {
                ensure!(format!("{a:?}") == text, "{} and {}", from.display(), path.display());
            }
        }
        Ok(Some((first, from.as_path())))
    }

    /// The `.ytd` files a model that names `textures` can have its pictures from, by their names' joaat: that one, then the ones it goes on in.
    pub fn line(&self, textures: u32) -> Vec<u32> {
        let mut out = vec![textures];
        let mut i = 0;
        while i < out.len() {
            for p in self.parents.get(&out[i]).into_iter().flatten() {
                if !out.contains(p) {
                    out.push(*p);
                }
            }
            i += 1;
        }
        out
    }
}

/// Whether a file with this name, in lower case, says which `.ytd` goes on in which: gtxd.meta, gtxd.ymt, or one with
/// something in front, as in mph4_gtxd.ymt. A tool that exports it as XML can add .xml to that.
fn gtxd(name: &str) -> bool {
    [".meta", ".ymt", ".xml", ".meta.xml", ".ymt.xml"].iter().any(|e| name.strip_suffix(e).is_some_and(|n| n.ends_with("gtxd")))
}

/// Each child and its parent in a gtxd file, by the joaat of their names.
fn parents(xml: &str) -> Result<Vec<(u32, u32)>> {
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}'))?;
    let text = |n: &roxmltree::Node, tag: &str| n.children().find(|c| c.has_tag_name(tag)).and_then(|c| c.text()).map(|t| joaat(&t.trim().to_lowercase()));
    Ok(doc.descendants().filter_map(|n| Some((text(&n, "child")?, text(&n, "parent")?))).filter(|(c, p)| *c != 0 && *p != 0).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_files_are_found_by_the_hash_of_their_name() {
        let dir = std::env::temp_dir().join(format!("vicerpf-gta5files-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        let why = |d: &Path| Files::open(d).err().unwrap().to_string();
        assert!(why(&dir.join("no")).contains("not a folder"));
        std::fs::write(dir.join("x64a.rpf"), "RPF7").unwrap();
        assert!(why(&dir).contains("not GTA V's own"));
        for (at, text) in [("Bench.YDR", "one"), ("a/same.ytd", "x"), ("a/b/same.ytd", "x"), ("a/two.ytd", "old"), ("a/b/two.ytd", "new"), ("a/bad.ytyp", "-")] {
            std::fs::write(dir.join(at), text).unwrap();
        }
        let xml = "\u{feff}<?xml version=\"1.0\"?><CMapParentTxds><txdRelationships><Item><parent>Wood</parent><child>bench</child></Item>\
            <Item><parent>all</parent><child>wood</child></Item><Item><parent>bench</parent><child>all</child></Item></txdRelationships></CMapParentTxds>";
        std::fs::write(dir.join("a/gtxd.meta"), xml).unwrap();
        let f = Files::open(&dir).unwrap();
        assert_eq!(f.find(joaat("bench"), "ydr").unwrap(), Some(dir.join("Bench.YDR").as_path()), "whatever the case of its name");
        assert_eq!(f.find(joaat("bench"), "ytd").unwrap(), None);
        assert!(f.find(joaat("same"), "ytd").unwrap().is_some());
        let e = f.find(joaat("two"), "ytd").unwrap_err().to_string();
        assert_eq!(e.matches("two.ytd").count(), 2, "{e}");
        assert!(f.broken.len() == 1 && f.broken[0].contains("bad.ytyp"), "{:?}", f.broken);
        assert_eq!(f.line(joaat("bench")), ["bench", "wood", "all"].map(joaat), "each one once, also when they go round");
        assert_eq!(f.line(5), [5]);
        assert!(f.first(joaat("two"), "ytd").is_some() && f.first(joaat("two"), "ydr").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_gtxd_file_has_more_than_one_name_and_form() {
        for n in ["gtxd.meta", "gtxd.ymt", "gtxd.ymt.xml", "mph4_gtxd.ymt", "gtxd.xml"] {
            assert!(gtxd(n), "{n}");
        }
        for n in ["gtxd", "gtxd.txt", "gtxd_old.meta", "peds.ymt", "gtxd.ytd"] {
            assert!(!gtxd(n), "{n}");
        }
        let dir = std::env::temp_dir().join(format!("vicerpf-gta5gtxd-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let of = |child: &str, parent: &str| format!("<CMapParentTxds><txdRelationships><Item><parent>{parent}</parent><child>{child}</child></Item></txdRelationships></CMapParentTxds>");
        std::fs::write(dir.join("gtxd.ymt"), crate::rbf::apply(&format!("<rbf>{}</rbf>", of("a", "b"))).unwrap()).unwrap();
        std::fs::write(dir.join("mph4_gtxd.ymt.xml"), of("b", "c")).unwrap();
        std::fs::write(dir.join("x_gtxd.ymt"), [0x50, 0x53, 0x49, 0x4E, 0xFF]).unwrap();
        std::fs::write(dir.join("y_gtxd.meta"), "<a/>").unwrap();
        let f = Files::open(&dir).unwrap();
        assert_eq!(f.line(joaat("a")), ["a", "b", "c"].map(joaat));
        assert!(f.broken.len() == 2 && f.broken[0].contains("export it as XML") && f.broken[1].contains("names no .ytd"), "{:?}", f.broken);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
