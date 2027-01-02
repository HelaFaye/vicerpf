//! Finds the ped in a GTA V mod as it was downloaded: a `.ydd`, a folder, an archive (`dlc.rpf`), an `.oiv` package or a
//! `.zip`. GTA V has two forms of a ped. One is a single `man.ydd` with `man.yft` (its bones) and `man.ytd` (its textures)
//! next to it. The other is a folder `man` with a `.ydd` for each piece of clothing (`uppr_000_u.ydd`) and a `.ytd` for
//! each of its textures (`uppr_diff_000_a_uni.ytd`), and `man.yft` next to the folder. `man_p` has the hats and glasses. Both have a
//! `man.ymt` next to `man.yft`, which says what can be worn together.

use crate::gta5::{self, Item, Kind};
use crate::ydr::YDR;
use anyhow::{bail, ensure, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The most `.ydd` files of one ped. The ones of the game have up to some dozens.
const MOST_PIECES: usize = 512;
/// The most bytes the files of one ped have once inflated.
const MOST_LOADED: u64 = 2 << 30;
/// The most bytes and files of a mod that are read ahead.
const MOST_AHEAD: u64 = 512 << 20;
const MOST_FILES_AHEAD: usize = 2000;
/// The most peds an error lists.
const MOST_LISTED: usize = 20;

/// A ped of a mod, its files by the paths `gta5::take` takes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    /// Its name, in lower case.
    pub name: String,
    /// Where it is in the mod.
    pub folder: String,
    /// Its models, one or a file for each piece.
    pub ydds: Vec<String>,
    pub pieces: bool,
    /// It has more than hair, hats and glasses.
    pub body: bool,
    pub yft: Option<String>,
    /// What says which of its clothes go together.
    pub ymt: Option<String>,
    pub ytds: Vec<String>,
    /// The names of its models of hats and glasses, which are not used.
    pub hats: Vec<String>,
    /// The bytes of its files, as the mod gives their sizes.
    pub size: u64,
}

impl Found {
    fn files(&self) -> impl Iterator<Item = &String> {
        self.ydds.iter().chain(&self.yft).chain(&self.ymt).chain(&self.ytds)
    }
}

/// Files of a mod that were read ahead, by their paths.
pub(crate) type Ahead = Rc<BTreeMap<String, Vec<u8>>>;

/// Reads the files of the first of `peds` together, as many peds as there is room for, and says how many that are. Any file
/// takes a walk through the whole mod, so a walk for each ped takes long. When it fails there are no files, and each ped
/// reads its own and says what is wrong with them. The peds that are not `wanted` are passed over.
pub(crate) fn ahead(path: &Path, peds: &[Found], wanted: impl Fn(&Found) -> bool) -> (usize, Ahead) {
    let (mut n, mut size, mut files) = (0, 0u64, BTreeSet::new());
    for f in peds {
        if wanted(f) {
            size = size.saturating_add(f.size);
            if size > MOST_AHEAD || files.len() + f.files().count() > MOST_FILES_AHEAD {
                break;
            }
            files.extend(f.files().cloned());
        }
        n += 1;
    }
    let files: Vec<String> = files.into_iter().collect();
    let read = if files.is_empty() { Vec::new() } else { gta5::take(path, &files).unwrap_or_default() };
    // the first one has no room: it is passed over too, and reads its own
    (n.max(1), Rc::new(files.into_iter().zip(read).collect()))
}

/// The folder a file of a mod is in, and its name. A package's file has its source after its path.
pub(crate) fn split(path: &str) -> (&str, &str) {
    let path = path.strip_suffix(')').and_then(|p| p.rfind(" (content/")).map_or(path, |i| &path[..i]);
    path.rfind(['/', '\\']).map_or(("", path), |i| (&path[..i], &path[i + 1..]))
}

/// Whether a Mac put this file in a zip beside the real one: `__MACOSX/._man.ydd`.
pub(crate) fn of_a_mac(path: &str) -> bool {
    split(path).1.starts_with("._") || path.split(['/', '\\']).any(|p| p == "__MACOSX")
}

/// A file's name without its ending, in lower case, when it ends in `end`.
pub(crate) fn stem(path: &str, end: &str) -> Option<String> {
    split(path).1.to_ascii_lowercase().strip_suffix(end).map(str::to_string)
}

/// The peds in the files `items` of the mod `mod_name`.
pub(crate) fn peds(items: &[Item], mod_name: &str) -> Vec<Found> {
    // the bones and textures of each folder, by their ending. A mod can have one for Enhanced too: ours is first then
    let mut near: BTreeMap<(String, &'static str), Vec<(String, String)>> = BTreeMap::new();
    // the first one of each name, so a mod of many peds doesn't look through all of them for each ped
    let mut first: BTreeMap<(&str, &'static str, String), &str> = BTreeMap::new();
    for ours in [true, false] {
        for i in items.iter().filter(|i| !of_a_mac(&i.path)) {
            for (end, version) in [(".yft", crate::yft::YFT), (".ytd", crate::ytd::YTD), (".ymt", crate::ymap::MAP)] {
                let Some(s) = stem(&i.path, end) else { continue };
                if matches!(i.kind, Kind::Resource { version: v, .. } if v != version) != ours {
                    first.entry((split(&i.path).0, end, s.clone())).or_insert(&i.path);
                    near.entry((split(&i.path).0.to_string(), end)).or_default().push((s, i.path.clone()));
                }
            }
        }
    }
    let with = |folder: &str, end: &'static str| near.get(&(folder.to_string(), end)).map_or(&[][..], Vec::as_slice);
    let mut folders: BTreeMap<&str, BTreeMap<String, &str>> = BTreeMap::new();
    for i in items.iter().filter(|i| !of_a_mac(&i.path)) {
        if let (Some(s), true) = (stem(&i.path, ".ydd"), matches!(i.kind, Kind::File(_) | Kind::Resource { version: YDR, .. })) {
            folders.entry(split(&i.path).0).or_default().entry(s).or_insert(&i.path);
        }
    }
    let mut out = Vec::new();
    // the hats and glasses the mod has: the folder they are in, the ped they are for, their names
    let mut hats: Vec<(String, String, Vec<String>)> = Vec::new();
    let place = |folder: &str| folder.replace('\\', "/").to_ascii_lowercase();
    for (folder, ydds) in folders {
        // the hats and glasses of a ped of many pieces: `man_p/p_head_000.ydd`
        let (above, own) = split(folder);
        let whose = own.to_ascii_lowercase().strip_suffix("_p").map(str::to_string);
        let (worn, ydds): (Vec<_>, Vec<_>) = ydds.into_iter().partition(|(s, _)| whose.is_some() && s.starts_with("p_"));
        if let (Some(whose), false) = (whose, worn.is_empty()) {
            hats.push((place(above), whose, worn.into_iter().map(|h| h.0).collect()));
        }
        let (pieces, single): (Vec<_>, Vec<_>) = ydds.into_iter().partition(|(s, _)| crate::ydd::component(s).is_some());
        if !pieces.is_empty() {
            let name = if own.is_empty() { mod_name.to_ascii_lowercase() } else { own.to_ascii_lowercase() };
            let named = |end| [Some(folder), Some(above).filter(|_| !own.is_empty())].into_iter().flatten().find_map(|f| first.get(&(f, end, name.clone()))).map(|y| y.to_string());
            let inside = with(folder, ".yft");
            let ymt = named(".ymt");
            let yft = named(".yft").or_else(|| if let [one] = inside { Some(one.1.clone()) } else { None });
            // the chest or the legs: a mod can have only new hair for a ped of GTA V
            let body = pieces.iter().any(|(s, _)| crate::ydd::component(s).is_some_and(|c| c.0 == 3 || c.0 == 4));
            out.push(Found { name, folder: folder.into(), ydds: pieces.into_iter().map(|p| p.1.to_string()).collect(), pieces: true, body, yft, ymt, ytds: with(folder, ".ytd").iter().map(|t| t.1.clone()).collect(), hats: Vec::new(), size: 0 });
        }
        for (name, path) in single {
            let file = |end| first.get(&(folder, end, name.clone())).map(|f| f.to_string());
            out.push(Found { folder: folder.into(), ydds: vec![path.into()], pieces: false, body: !name.ends_with("_p"), yft: file(".yft"), ymt: file(".ymt"), ytds: file(".ytd").into_iter().collect(), hats: Vec::new(), size: 0, name });
        }
    }
    let names: BTreeSet<String> = out.iter().map(|f| f.name.clone()).collect();
    let (own, mut out): (Vec<_>, Vec<_>) = out.into_iter().partition(|f| !f.pieces && f.name.strip_suffix("_p").is_some_and(|n| names.contains(n)));
    hats.extend(own.into_iter().map(|h| (place(&h.folder), h.name.strip_suffix("_p").unwrap_or(&h.name).to_string(), vec![h.name])));
    // a ped by its place and name, by its name, and one of pieces by the folder they are in
    let mut whose: BTreeMap<(Option<String>, Option<String>), BTreeSet<usize>> = BTreeMap::new();
    for (i, f) in out.iter().enumerate() {
        let (at, name) = (place(&f.folder), Some(f.name.clone()));
        let mut keys = vec![(Some(at.clone()), name.clone()), (None, name.clone())];
        if f.pieces {
            keys.extend([(Some(place(split(&f.folder).0)), name), (Some(at), None)]);
        }
        for k in keys {
            whose.entry(k).or_default().insert(i);
        }
    }
    for (at, name, worn) in hats {
        let keys = [(Some(at.clone()), Some(name.clone())), (None, Some(name)), (Some(at), None)];
        // two peds can have the same name, one for each version of GTA V. With more it is not clear whose they are
        if let Some(peds) = keys.iter().find_map(|k| whose.get(k)).filter(|p| p.len() <= 2) {
            for &i in peds {
                let new: Vec<_> = worn.iter().filter(|w| !out[i].hats.contains(w)).cloned().collect();
                out[i].hats.extend(new);
            }
        }
    }
    let size = |k: &Kind| match k {
        Kind::File(n) => *n,
        Kind::Resource { virt, phys, .. } => virt.saturating_add(*phys),
        Kind::Archive => 0,
    };
    // of two files with one path the first is the one that is read
    let sizes: BTreeMap<&str, u64> = items.iter().rev().map(|i| (i.path.as_str(), size(&i.kind))).collect();
    for f in &mut out {
        f.size = f.files().filter_map(|p| sizes.get(p.as_str())).fold(0, |a, &b| a.saturating_add(b));
    }
    out
}

/// The peds of the mod `path`, and what it has of peds without a body.
fn both(path: &Path) -> Result<(Vec<Found>, Vec<Found>)> {
    let shown = path.display();
    ensure!(path.exists(), "{shown} is not there");
    let items = gta5::ls(path)?;
    // the last name of a path like `.` is not there: any will do, and --name gives a better one
    let mod_name = if path.is_dir() { path.file_name() } else { path.file_stem() }.map_or("ped".into(), |n| n.to_string_lossy());
    let (hats, all): (Vec<_>, Vec<_>) = peds(&items, &mod_name).into_iter().partition(|f| !f.body);
    if all.is_empty() && hats.is_empty() {
        let of = |legacy: bool| items.iter().any(|i| !of_a_mac(&i.path) && stem(&i.path, ".ydd").is_some() && (!legacy || matches!(i.kind, Kind::File(_) | Kind::Resource { version: YDR, .. })));
        ensure!(!of(true), "{shown} has only hats or glasses of a ped and not its body. A mod like that changes a ped of GTA V, and can't be made into one of its own");
        let enhanced = of(false);
        ensure!(!enhanced, "{shown} has .ydd files, but none of GTA V Legacy (resource version {YDR}): give the mod's version for Legacy, not the one for Enhanced");
        let closed = |p: &str| [".rar", ".7z"].iter().any(|e| stem(p, e).is_some());
        if let Some(i) = items.iter().find(|i| !of_a_mac(&i.path) && closed(&i.path)) {
            let what = if path.is_file() && closed(&path.to_string_lossy()) { "is".into() } else { format!("has no .ydd, but it has {},", i.path) };
            bail!("{shown} {what} a file vicerpf can't open: unpack it with 7-Zip first, and give the folder with what was in it");
        }
        bail!("{shown} has no .ydd, so there is no ped in it");
    }
    Ok((all, hats))
}

/// Whether `path` is a ped itself and not a mod with peds.
pub(crate) fn is_ydd(path: &Path) -> bool {
    path.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ydd"))
}

/// All peds of the mod `path` that have a body.
pub(crate) fn every(path: &Path) -> Result<Vec<Found>> {
    let (all, hats) = both(path)?;
    ensure!(!all.is_empty(), "{}", no_body(path, &hats));
    Ok(all)
}

fn no_body(path: &Path, hats: &[Found]) -> String {
    format!("{} has only hair, hats or glasses of a ped ({}) and not its body. A mod like that changes a ped of GTA V, and can't be made into one of its own", path.display(), list(hats))
}

/// The ped of the mod `path`, which has one, or the one called `pick`.
pub(crate) fn find(path: &Path, pick: Option<&str>) -> Result<Found> {
    let shown = path.display();
    let (mut all, hats) = both(path)?;
    if let Some(pick) = pick {
        // they can still be asked for: a ped's own name can end in _p
        all.extend(hats);
        let names = list(&all);
        let pick = pick.replace('\\', "/").to_ascii_lowercase();
        // where a ped is names that one, also when another has its name
        let exact = all.iter().any(|f| at(f) == pick);
        all.retain(|f| if exact { at(f) == pick } else { f.name == pick || at(f).trim_end_matches(".ydd").trim_end_matches('/') == pick });
        ensure!(!all.is_empty(), "{shown} has no ped {pick}: it has {names}");
    } else {
        ensure!(!all.is_empty(), "{}", no_body(path, &hats));
    }
    match all.len() {
        1 => Ok(all.remove(0)),
        n => bail!("{shown} has {n} peds, name one of them with --pick, or take all of them with --all: {}", list(&all)),
    }
}

/// Where a ped is, in lower case with `/`: its folder of pieces, or its `.ydd`.
pub(crate) fn at(f: &Found) -> String {
    let folder = f.folder.replace('\\', "/").to_ascii_lowercase();
    match () {
        _ if folder.is_empty() && f.pieces => f.name.clone(),
        _ if folder.is_empty() => format!("{}.ydd", f.name),
        _ if f.pieces => format!("{folder}/"),
        _ => format!("{folder}/{}.ydd", f.name),
    }
}

/// The names of some peds, with where they are when two have the same name.
fn list(all: &[Found]) -> String {
    let names: BTreeSet<&str> = all.iter().map(|f| f.name.as_str()).collect();
    let mut out: Vec<String> = all.iter().take(MOST_LISTED).map(|f| if names.len() == all.len() { f.name.clone() } else { at(f) }).collect();
    if all.len() > MOST_LISTED {
        out.push(format!("and {} more", all.len() - MOST_LISTED));
    }
    if out.is_empty() { "none".into() } else { out.join(", ") }
}

/// The files of a ped: read from the mod, or from the disk when the ped is a `.ydd` there.
pub(crate) struct Source {
    pub ped: Found,
    from: Option<PathBuf>,
    ahead: Ahead,
}

impl Source {
    pub fn new(path: &Path, pick: Option<&str>) -> Result<Self> {
        if !is_ydd(path) {
            let ped = [find(path, pick)?];
            let (_, files) = ahead(path, &ped, |_| true);
            let [ped] = ped;
            return Self::of(path, ped, files);
        }
        ensure!(pick.is_none(), "--pick names a ped of a mod with more than one, and {} is one ped", path.display());
        let near = |end| Some(path.with_extension(end)).filter(|p| p.exists()).map(|p| p.to_string_lossy().into_owned());
        let name = path.file_stem().context("the .ydd has no name")?.to_string_lossy().to_ascii_lowercase();
        let hats = Some(format!("{name}_p")).filter(|h| path.with_file_name(format!("{h}.ydd")).exists()).into_iter().collect();
        let ped = Found { name, folder: String::new(), ydds: vec![path.to_string_lossy().into()], pieces: false, body: true, yft: near("yft"), ymt: near("ymt"), ytds: near("ytd").into_iter().collect(), hats, size: 0 };
        Ok(Self { ped, from: None, ahead: Ahead::default() })
    }

    /// The ped `ped` that was found in the mod `path`, and the files of the mod that are read already.
    pub fn of(path: &Path, mut ped: Found, ahead: Ahead) -> Result<Self> {
        ensure!(ped.ydds.len() <= MOST_PIECES, "{} has {} .ydd files, more than {MOST_PIECES}", ped.name, ped.ydds.len());
        let mut from = Some(path.to_path_buf());
        // the folder of a ped of many pieces was given: its bones are next to that folder
        if ped.pieces && ped.folder.is_empty() && ped.yft.is_none() && path.is_dir() {
            let whole = std::path::absolute(path)?;
            let near = whole.with_file_name(format!("{}.yft", ped.name));
            if near.is_file() {
                let full = |p: &String| whole.join(p).to_string_lossy().into_owned();
                (ped.ydds, ped.ytds) = (ped.ydds.iter().map(full).collect(), ped.ytds.iter().map(full).collect());
                ped.yft = Some(near.to_string_lossy().into_owned());
                let ymt = near.with_extension("ymt");
                ped.ymt = ped.ymt.as_ref().map(full).or(ymt.is_file().then(|| ymt.to_string_lossy().into_owned()));
                from = None;
            }
        }
        Ok(Self { ped, from, ahead })
    }

    pub fn load(&self, files: &[String]) -> Result<Vec<Vec<u8>>> {
        let loaded: Vec<Vec<u8>> = match &self.from {
            Some(_) if files.iter().all(|f| self.ahead.contains_key(f)) => files.iter().map(|f| self.ahead[f].clone()).collect(),
            Some(from) => gta5::take(from, files)?,
            None => files.iter().map(|p| std::fs::read(p).with_context(|| p.clone())).collect::<Result<_>>()?,
        };
        let large = loaded.iter().map(|d| gta5::inflated(d)).fold(0, u64::saturating_add);
        ensure!(large <= MOST_LOADED, "the files of {} are larger than {} GB", self.ped.name, MOST_LOADED >> 30);
        Ok(loaded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(paths: &[&str]) -> Vec<Item> {
        paths.iter().map(|p| Item { path: p.to_string(), kind: Kind::Resource { version: if p.contains("enhanced") { 159 } else { YDR }, virt: 0, phys: 0 } }).collect()
    }

    #[test]
    fn a_ped_is_one_ydd_or_a_folder_of_pieces() {
        let found = peds(&items(&[
            "a/dlc.rpf (content/a/dlc.rpf)/p.rpf/Man.ydd", "a/dlc.rpf (content/a/dlc.rpf)/p.rpf/man.yft", "a/dlc.rpf (content/a/dlc.rpf)/p.rpf/man.ytd",
            "a/dlc.rpf (content/a/dlc.rpf)/p.rpf/man_p.ydd", "x\\cop.ydd (content/cop.ydd)", "x\\cop.ytd (content/tex/cop.ytd)",
            "s.rpf/guy.yft", "s.rpf/guy/uppr_000_u.ydd", "s.rpf/guy/head_000_r.ydd", "s.rpf/guy/uppr_diff_000_a_uni.ytd", "s.rpf/guy_p/p_head_000.ydd", "s.rpf/star/hair_000_r.ydd", "enhanced/new.ydd",
        ]), "mod");
        let of = |name: &str| found.iter().find(|f| f.name == name).unwrap();
        assert_eq!(found.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["man", "guy", "star", "cop"]);
        assert_eq!(found.iter().map(|f| f.body).collect::<Vec<_>>(), [true, true, false, true], "a mod can have only hair for a ped");
        assert_eq!((of("man").pieces, of("man").yft.as_deref()), (false, Some("a/dlc.rpf (content/a/dlc.rpf)/p.rpf/man.yft")));
        assert_eq!(of("cop").ytds, ["x\\cop.ytd (content/tex/cop.ytd)"]);
        let guy = of("guy");
        assert_eq!((guy.pieces, guy.yft.as_deref(), guy.ydds.len(), guy.ytds.len()), (true, Some("s.rpf/guy.yft"), 2, 1));
        assert_eq!((at(guy), at(of("cop"))), ("s.rpf/guy/".into(), "x/cop.ydd".into()));
        // what says which clothes go together is next to the bones
        let ymts = |paths: &[&str]| peds(&items(paths), "mod").iter().map(|f| f.ymt.clone().unwrap_or_default()).collect::<Vec<_>>();
        assert_eq!(ymts(&["s/Man.ydd", "s/man.ymt", "s/other.ydd", "t/other.ymt"]), ["s/man.ymt", ""]);
        assert_eq!(ymts(&["s/guy/head_000_r.ydd", "s/GUY.ymt", "s/other.ymt"]), ["s/GUY.ymt"]);
        // the hats and glasses are named, each with the ped they are for
        assert_eq!((of("man").hats.join(" "), guy.hats.join(" ")), ("man_p".into(), "p_head_000".into()));
        assert!(of("cop").hats.is_empty() && of("star").hats.is_empty());
        // also when they are not next to the ped as GTA V has them
        let hats = |paths: &[&str]| peds(&items(paths), "Mod").iter().map(|f| format!("{}: {}", f.name, f.hats.join(" "))).collect::<Vec<_>>();
        assert_eq!(hats(&["s/man.ydd", "s/Man_P/p_eyes_000.ydd", "s/Man_P/p_head_000.ydd"]), ["man: p_eyes_000 p_head_000"]);
        assert_eq!(hats(&["head_000_r.ydd", "guy_p\\p_head_000.ydd"]), ["mod: p_head_000"], "the pieces at the top of the mod");
        assert_eq!(hats(&["s/guy/head_000_r.ydd", "s/guy_p.ydd"]), ["guy: guy_p"]);
        assert_eq!(hats(&["a/man.ydd", "b/man_p.ydd", "b/other.ydd"]), ["man: man_p", "other: "]);
        assert_eq!(hats(&["a/man.ydd", "a/man_p.ydd", "b/man.ydd", "b/man_p/p_head_001.ydd"]), ["man: man_p", "man: p_head_001"], "each its own");
        assert_eq!(hats(&["a/man.ydd", "b/man.ydd", "c/man.ydd", "d/man_p.ydd"]), ["man: ", "man: ", "man: "], "it is not clear whose they are");
        let beside = hats(&["a/man.ydd", "b/man.ydd", "c/man.ydd", "d/man_p.ydd", "d/uppr_000_u.ydd"]);
        assert!(beside.len() == 4 && beside.iter().all(|h| h.ends_with(": ")), "nor are they those of the ped they lie next to: {beside:?}");
        assert_eq!(hats(&["a/man.ydd", "b/man.ydd", "c/man_p/p_head_000.ydd", "d/man_p/p_head_000.ydd"]), ["man: p_head_000", "man: p_head_000"], "each name once");
        // what a Mac adds to a zip is no ped, and the textures for Legacy are taken before the ones for Enhanced
        assert!(peds(&items(&["__MACOSX/z/._man.ydd", "z/._man.ydd", "__MACOSX/z/man.ydd"]), "mod").is_empty());
        let mut two = items(&["z/man.ydd", "z/man.ytd", "z/MAN.ytd"]);
        two[2].kind = Kind::Resource { version: crate::ytd::YTD, virt: 0, phys: 0 };
        assert_eq!(peds(&two, "mod")[0].ytds, ["z/MAN.ytd"]);
        // the folder of the pieces itself was given
        let own = peds(&items(&["head_000_r.ydd", "bones.yft"]), "Guy");
        assert_eq!((own[0].name.as_str(), own[0].yft.as_deref()), ("guy", Some("bones.yft")));
    }

    #[test]
    fn the_files_of_many_peds_are_read_together() {
        let zip = std::env::temp_dir().join(format!("vicerpf-ahead-{}.zip", std::process::id()));
        let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
        for (n, b) in [("a/one.ydd", "1"), ("a/one.ytd", "22"), ("a/two.ydd", "333"), ("a/three.ydd", "4444"), ("a/three.yft", "5")] {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, b.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        let mut found = every(&zip).unwrap();
        found.sort_by_key(|f| f.size);
        assert_eq!(found.iter().map(|f| (f.name.as_str(), f.size)).collect::<Vec<_>>(), [("one", 3), ("two", 3), ("three", 5)]);
        let names = |a: &Ahead| a.keys().cloned().collect::<Vec<_>>().join(" ");
        let (n, all) = ahead(&zip, &found, |f| f.name != "two");
        assert_eq!((n, names(&all)), (3, "a/one.ydd a/one.ytd a/three.ydd a/three.yft".into()), "but not the ones nobody wants");
        let of = |i: usize, a: &Ahead| Source::of(&zip, found[i].clone(), a.clone()).unwrap();
        let (one, two) = (of(0, &all), of(1, &all));
        assert_eq!(two.load(&two.ped.ydds).unwrap(), [b"333"], "what is not there comes from the mod");
        // as many as there is room for, and one that is too large by itself reads its own files
        let mut large = found.clone();
        large[1].size = MOST_AHEAD - 2;
        assert_eq!(names(&ahead(&zip, &large, |_| true).1), "a/one.ydd a/one.ytd");
        assert_eq!(ahead(&zip, &large, |_| true).0, 1);
        large[0].size = u64::MAX;
        assert_eq!((ahead(&zip, &large, |_| true).0, ahead(&zip, &large, |_| true).1.len()), (1, 0));
        // a file that can't be read is an error of its own ped only
        large = found.clone();
        large[0].ytds.push("a/gone.ytd".into());
        let (n, none) = ahead(&zip, &large, |_| true);
        assert_eq!((n, none.len()), (3, 0));
        assert_eq!(of(1, &none).load(&found[1].ydds).unwrap(), [b"333"]);
        std::fs::remove_file(&zip).unwrap();
        assert_eq!(one.load(&[found[0].ytds[0].clone(), found[0].ydds[0].clone()]).unwrap(), [b"22".to_vec(), b"1".to_vec()], "the mod is not read again");
        assert!(two.load(&found[1].ydds).is_err());
    }
}
