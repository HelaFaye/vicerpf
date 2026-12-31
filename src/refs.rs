//! `vicerpf refs`: which entries mention a name, and which names an entry mentions.
//!
//! `refs build` reads every entry once (resources: their virtual block, where references live; AWC
//! audio and entries over the size limit are skipped) and records each known name it finds, keyed by
//! the name's name64 (the hash entries are named by):
//!
//! - text: a string (`names::tokens`, with each of its `names::variants`) whose name64 is a known name;
//! - joaat: an aligned u32 equal to the joaat of a name in the name list;
//! - name64: an aligned u64 equal to an entry's name, named or not.
//!
//! A u32 matches some name of a million by chance about once in 4,000 values, so joaat hits are
//! listed for `refs <name>` (one name: chance hits are rare) but left out of an entry's own list
//! unless asked for; so are the text matches of names shorter than `SHORT` characters, which random bytes
//! in a model spell now and then. The index is one file beside the name list: the entry paths, the
//! archives and name list it was built from (as `search`'s index records them, so a query says when
//! they changed), then (name64, entry, kind) records sorted by name64, read through a memory map.

use crate::{model, Ctx};
use anyhow::{bail, ensure, Context, Result};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use vicerpf_core::{hash, names};

/// The version is in the magic: an index of another is refused.
const MAGIC: &[u8; 8] = b"VRPFREF2";
const HEADER: usize = 40;
/// A text match of a name shorter than this many characters is left out of an entry's `uses` (without `--all`).
const SHORT: usize = 6;
/// A text match of a name that more entries than this have says nothing about which one is meant, so it is
/// left out of an entry's `uses` too (one word of a model found a `standing.zmt` in each of 52 folders).
const SHARED: usize = 8;
const KINDS: [&str; 3] = ["text", "joaat", "name64"];

/// The refs index of the game folder `dir`, in the folder of the name list `names`.
pub fn index_path(names: Option<&Path>, dir: &Path) -> Result<PathBuf> {
    let base = names.and_then(|p| p.parent()).context("no data folder: pass --names")?;
    let key = std::fs::canonicalize(dir).with_context(|| dir.display().to_string())?.to_string_lossy().to_ascii_lowercase();
    Ok(base.join("index").join(format!("{:016x}.refs", hash::name64(&key))))
}

/// The name64 of a name as entries are named: lowercase, without the extension.
fn key_of(name: &str) -> u64 {
    let n = name.rsplit('/').next().unwrap_or(name);
    hash::name64(n.rsplit_once('.').map_or(n, |(stem, _)| stem))
}

/// The joaat an entry's name is referred to by: of its last part without the extension.
fn joaat_of(n: &str) -> u32 {
    hash::joaat(n.rsplit('/').next().unwrap_or(n).rsplit_once('.').map_or(n, |s| s.0))
}

pub fn build(ctx: &Ctx, dir: &Path, max_mb: u64) -> Result<()> {
    let t0 = std::time::Instant::now();
    let stamp = crate::package::stamps(ctx.names.path.as_deref(), dir)?.join("\n");
    let archives = ctx.archives(dir)?;
    let jobs: Vec<_> = archives.iter().flat_map(|a| a.entries.iter().filter(|e| !a.is_archive(e)).map(move |e| (a, e))).collect();
    let paths: Vec<String> = jobs.iter().map(|(a, e)| format!("{}/{}", a.label, ctx.name(e))).collect();
    // the known names: name64 of every entry (named or not) and every listed name, joaat of listed names
    let mut known64: HashSet<u64> = jobs.iter().map(|(_, e)| e.name).collect();
    let mut joaats: HashMap<u32, u64> = HashMap::new();
    for n in ctx.names.all() {
        let k = key_of(n);
        known64.insert(k);
        joaats.entry(joaat_of(n)).or_insert(k);
    }
    eprintln!("{} entries, {} known names; reading ...", jobs.len(), known64.len());
    let mut recs: Vec<(u64, u32, u8)> = jobs
        .par_iter()
        .enumerate()
        .flat_map_iter(|(id, (a, e))| {
            let mut found: HashSet<(u64, u8)> = HashSet::new();
            if e.size <= max_mb << 20 {
                if let Ok(d) = a.read(&ctx.exe, e) {
                    // the names in a plugin's text of the entry count as the entry's own
                    if let Some(t) = crate::search::plugin_text(ctx, &ctx.name(e), &d) {
                        names::tokens(t.as_bytes(), |t| {
                            names::variants(t, |v| {
                                let k = hash::name64(v);
                                if known64.contains(&k) {
                                    found.insert((k, 0));
                                }
                            })
                        });
                    }
                    if !d.starts_with(b"ADAT") {
                        let d = if e.virt > 0 { &d[..(e.virt as usize).min(d.len())] } else { &d[..] };
                        names::tokens(d, |t| {
                            names::variants(t, |v| {
                                let k = hash::name64(v);
                                if known64.contains(&k) {
                                    found.insert((k, 0));
                                }
                            })
                        });
                        for w in d.chunks_exact(4) {
                            if let Some(&k) = joaats.get(&u32::from_le_bytes(w.try_into().unwrap())) {
                                found.insert((k, 1));
                            }
                        }
                        for w in d.chunks_exact(8) {
                            let v = u64::from_le_bytes(w.try_into().unwrap());
                            if known64.contains(&v) {
                                found.insert((v, 2));
                            }
                        }
                    }
                }
            }
            // an entry does not refer to itself
            found.into_iter().filter(move |&(k, _)| k != e.name).map(move |(k, kind)| (k, id as u32, kind))
        })
        .collect();
    recs.par_sort_unstable();
    let path = index_path(ctx.names.path.as_deref(), dir)?;
    write_index(&path, &stamp, &paths, &recs)?;
    println!("{} references from {} entries in {:.0?}: {}", recs.len(), jobs.len(), t0.elapsed(), path.display());
    Ok(())
}

/// The index file at `path`: the entry paths and the stamp (what it was built from), then `recs`.
fn write_index(path: &Path, stamp: &str, paths: &[String], recs: &[(u64, u32, u8)]) -> Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    crate::write_whole(path, |f| records(f, stamp, paths, recs), |_| Ok(()))
}

fn records(f: &mut impl Write, stamp: &str, paths: &[String], recs: &[(u64, u32, u8)]) -> Result<()> {
    let names_blob = paths.join("\n");
    f.write_all(MAGIC)?;
    f.write_all(&(paths.len() as u64).to_le_bytes())?;
    f.write_all(&(names_blob.len() as u64).to_le_bytes())?;
    f.write_all(&(recs.len() as u64).to_le_bytes())?;
    f.write_all(&(stamp.len() as u64).to_le_bytes())?;
    f.write_all(stamp.as_bytes())?;
    f.write_all(names_blob.as_bytes())?;
    for (k, id, kind) in recs {
        f.write_all(&k.to_le_bytes())?;
        f.write_all(&(*id | (*kind as u32) << 30).to_le_bytes())?;
    }
    Ok(())
}

struct Index {
    map: memmap2::Mmap,
    paths: Vec<String>,
    recs: usize,
    at: usize,
    /// What the index was built from (`package::stamps`).
    stamp: String,
}

impl Index {
    fn open(ctx: &Ctx, dir: &Path) -> Result<Index> {
        let path = index_path(ctx.names.path.as_deref(), dir)?;
        let ix = Index::open_file(&path, dir)?;
        if ix.stale(ctx, dir)? {
            eprintln!("an archive or the name list changed since the reference index was built: `vicerpf refs {} build` brings it up to date", dir.display());
        }
        Ok(ix)
    }
    /// Whether the archives or the name list are no longer those the index was built from.
    fn stale(&self, ctx: &Ctx, dir: &Path) -> Result<bool> {
        Ok(crate::package::stamps(ctx.names.path.as_deref(), dir)?.join("\n") != self.stamp)
    }
    fn open_file(path: &Path, dir: &Path) -> Result<Index> {
        let f = std::fs::File::open(&path).with_context(|| format!("no reference index for {}: run `vicerpf refs {} build`", dir.display(), dir.display()))?;
        // SAFETY: the file is only replaced by renaming a new one over it, never written in place
        let map = unsafe { memmap2::Mmap::map(&f)? };
        ensure!(map.len() >= HEADER && map.starts_with(&MAGIC[..7]), "{} is not a reference index", path.display());
        ensure!(map.starts_with(MAGIC), "the reference index {} is of another version of vicerpf: run `vicerpf refs {} build`", path.display(), dir.display());
        let rd = |o: usize| u64::from_le_bytes(map[o..o + 8].try_into().unwrap()) as usize;
        let (n, blob, recs, stamp) = (rd(8), rd(16), rd(24), rd(32));
        ensure!(HEADER.saturating_add(stamp).saturating_add(blob) <= map.len(), "the reference index is damaged: run `vicerpf refs {} build`", dir.display());
        let stamp = std::str::from_utf8(&map[HEADER..HEADER + stamp])?.to_string();
        let at = HEADER + stamp.len();
        let paths: Vec<String> = std::str::from_utf8(&map[at..at + blob])?.split('\n').map(String::from).collect();
        ensure!(paths.len() == n && map.len() == at + blob + recs * 12, "the reference index is damaged: run `vicerpf refs {} build`", dir.display());
        Ok(Index { at: at + blob, map, paths, recs, stamp })
    }
    fn rec(&self, i: usize) -> (u64, usize, u8) {
        let o = self.at + i * 12;
        let v = u32::from_le_bytes(self.map[o + 8..o + 12].try_into().unwrap());
        (u64::from_le_bytes(self.map[o..o + 8].try_into().unwrap()), (v & 0x3FFF_FFFF) as usize, (v >> 30) as u8)
    }
    /// The records for `key` (binary search).
    fn by_key(&self, key: u64) -> Vec<(usize, u8)> {
        let (mut lo, mut hi) = (0, self.recs);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.rec(mid).0 < key { lo = mid + 1 } else { hi = mid }
        }
        (lo..self.recs).map(|i| self.rec(i)).take_while(|r| r.0 == key).map(|r| (r.1, r.2)).collect()
    }
}

/// Whether a text match of the entry `path`'s name is likely chance: random bytes spell a short name now and then.
fn chance(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |s| s.0).chars().count() < SHORT
}

/// Whether the entry `path`, one of `sharing` that have the name a model's text spelt, is left out of its `uses`.
fn left_out(kind: u8, path: &str, sharing: usize) -> bool {
    kind == 0 && (chance(path) || sharing > SHARED)
}

/// `vicerpf refs <dir> <what>`: entries that mention `what` (a name, an entry's path, a name64, or a 32-bit
/// hash as the joaat of a listed name), and when it is an entry, the entries it mentions.
pub fn query(ctx: &Ctx, dir: &Path, what: &str, all: bool, out: &mut dyn Write) -> Result<()> {
    let ix = Index::open(ctx, dir)?;
    let entry = ix.paths.iter().position(|p| p.eq_ignore_ascii_case(what.trim_start_matches('/')));
    let value = what.strip_prefix("0x").and_then(|h| u64::from_str_radix(h, 16).ok()).filter(|_| entry.is_none());
    // the name64 keys whose entries are listed: a 32-bit value is the joaat of the listed names that have it
    let keys: Vec<u64> = match value {
        Some(h) if h <= u32::MAX as u64 => ctx.names.all().filter(|n| joaat_of(n) as u64 == h).map(key_of).collect(),
        Some(h) => vec![h],
        None => vec![key_of(what)],
    };
    let mut users: Vec<(usize, u8)> = keys.iter().flat_map(|&k| ix.by_key(k)).collect();
    users.sort_by(|a, b| ix.paths[a.0].cmp(&ix.paths[b.0]).then(a.1.cmp(&b.1)));
    users.dedup_by_key(|u| u.0);
    for (id, kind) in &users {
        if ctx.json {
            writeln!(out, "{}", serde_json::json!({ "used_by": ix.paths[*id], "as": KINDS[*kind as usize] }))?;
        } else {
            writeln!(out, "used by  {}  ({})", ix.paths[*id], KINDS[*kind as usize])?;
        }
    }
    // a hash no listed name has: the entries whose text writes it, from the full-text index when there is one
    let mut written = 0;
    if let (true, Some(h)) = (users.is_empty(), value.filter(|_| keys.is_empty())) {
        for (path, line) in crate::search::mentions_of(ctx.names.path.as_deref(), dir, h) {
            written += 1;
            if ctx.json {
                writeln!(out, "{}", serde_json::json!({ "used_by": path, "as": "text", "line": line }))?;
            } else {
                writeln!(out, "used by  {path}  (text, full-text index): {line}")?;
            }
        }
    }
    let mut uses = 0;
    if let Some(id) = entry {
        // names this entry mentions that are entries: a scan of the records (sorted by name, not entry), and
        // the paths that have those names, both in parallel: they are most of a query's time
        let mine: Vec<(u64, u8)> = (0..ix.recs).into_par_iter().filter_map(|i| Some(ix.rec(i)).filter(|r| r.1 == id && (r.2 != 1 || all)).map(|r| (r.0, r.2))).collect();
        let wanted: HashSet<u64> = mine.iter().map(|m| m.0).collect();
        let mut by_name: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, k) in ix.paths.par_iter().enumerate().filter_map(|(i, p)| Some(key_of(p)).filter(|k| wanted.contains(k)).map(|k| (i, k))).collect::<Vec<_>>() {
            by_name.entry(k).or_default().push(i);
        }
        let mut seen = HashSet::new();
        for (k, kind) in mine {
            if !seen.insert(k) {
                continue;
            }
            let same = by_name.get(&k).map_or(&[][..], Vec::as_slice);
            for &t in same.iter().filter(|&&t| all || !left_out(kind, &ix.paths[t], same.len())) {
                uses += 1;
                if ctx.json {
                    writeln!(out, "{}", serde_json::json!({ "uses": ix.paths[t], "as": KINDS[kind as usize] }))?;
                } else {
                    writeln!(out, "uses     {}  ({})", ix.paths[t], KINDS[kind as usize])?;
                }
            }
        }
    }
    // a model: the textures its shaders name, every map, and where each is held
    let mut textures = None;
    if let Some(id) = entry.filter(|&id| ["dr", "dd", "ft"].iter().any(|x| ix.paths[id].ends_with(&ctx.exe.platform.ext(x)))) {
        let ms = ctx.open(&format!("{}/{}", dir.display(), ix.paths[id])).and_then(|(a, e)| {
            let e = e.context("not an entry")?;
            model::maps(&a.read(&ctx.exe, &e)?, e.virt as usize)
        });
        // a model that does not decode keeps the lists above, and says so
        let decoded = ms.is_ok();
        let ms = ms.unwrap_or_else(|err| {
            eprintln!("{}: its textures cannot be listed: {err:#}", ix.paths[id]);
            Vec::new()
        });
        let stores = model::Stores::open(dir);
        // dictionaries come from the full-text index (`search`), which has their textures' hashes; None without it
        let dicts = |hs: &[u64]| match crate::search::dictionaries(ctx.exe.platform, ctx.names.path.as_deref(), dir, hs) {
            Ok(d) => d.into_iter().map(Some).collect(),
            Err(_) => vec![None; hs.len()],
        };
        let list = model_textures(&ms, |h| stores.file(h), dicts);
        for (h, maps, store, dicts) in &list {
            let name = ctx.names.get(*h);
            let maps: Vec<String> = maps.iter().map(|&m| map_name(m)).collect();
            let store = store.map(|p| p.strip_prefix(dir).unwrap_or(p).to_string_lossy().replace('\\', "/"));
            if ctx.json {
                writeln!(out, "{}", serde_json::json!({ "texture": format!("{h:016x}"), "name": name, "maps": maps, "store": store, "dictionaries": dicts }))?;
            } else {
                let at: Vec<String> = store.map(|s| format!("store {s}")).into_iter().chain(dicts.iter().flatten().map(|d| format!("dictionary {d}"))).collect();
                let name = name.map_or(format!("{h:016x}"), |n| format!("{n} ({h:016x})"));
                let none = if dicts.is_some() { "in no store or dictionary".to_string() } else { format!("in no store (for dictionaries: `vicerpf search {} build`)", dir.display()) };
                writeln!(out, "texture  {name}  [{}]  {}", maps.join(", "), if at.is_empty() { none } else { at.join(", ") })?;
            }
        }
        textures = decoded.then_some(list.len());
    }
    if !ctx.json {
        let tex = textures.map_or(String::new(), |n| format!("; its shaders name {n} texture{}", if n == 1 { "" } else { "s" }));
        writeln!(out, "{} entries use it{}{tex}", users.len() + written, if entry.is_some() { format!("; it uses {uses}{}", if all { "" } else { " (--all adds joaat matches and text matches of short or widely shared names)" }) } else { String::new() })?;
    }
    if users.is_empty() && written == 0 && uses == 0 && entry.is_none() && !keys.iter().any(|&k| ix.paths.iter().any(|p| key_of(p) == k)) {
        bail!("{what}: no entry mentions it{}", if keys.is_empty() && value.is_some() { " (no name in the list has this joaat; the text it is written in is searched by `vicerpf search <game> <hash>`)" } else { "" });
    }
    Ok(())
}

/// What a shader parameter's name hash is called, for the four documented (docs/FORMAT.md, Models).
fn map_name(h: u32) -> String {
    match h {
        0xC8E8_C282 => "DiffuseTex".into(),
        0x1E77_BF4C => "BumpTex".into(),
        0xC6F4_6E79 => "SpecularTex".into(),
        0x2C8D_7182 => "TintPaletteTex".into(),
        _ => format!("0x{h:08X}"),
    }
}

/// The textures the shaders name (each once, with the maps that name it), with the store file and the
/// dictionaries that hold it; `dicts` is asked once for all of them.
fn model_textures<'a, D>(maps: &[(u64, Vec<u32>)], store: impl Fn(u64) -> Option<&'a Path>, dicts: impl Fn(&[u64]) -> Vec<D>) -> Vec<(u64, Vec<u32>, Option<&'a Path>, D)> {
    let hashes: Vec<u64> = maps.iter().map(|m| m.0).collect();
    maps.iter().zip(dicts(&hashes)).map(|((h, m), d)| (*h, m.clone(), store(*h), d)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model with two textures, one named by two maps: a row each, with its store and its dictionary.
    #[test]
    fn a_models_textures_and_where_they_are() {
        let store = PathBuf::from("data/ttdb/a.ttpf");
        let got = model_textures(&[(0xAB, vec![1, 2]), (0xCD, vec![3])], |h| (h == 0xAB).then_some(store.as_path()), |hs| hs.iter().map(|&h| if h == 0xAB { vec!["x.rpf/t.ztd".to_string()] } else { Vec::new() }).collect());
        assert_eq!(got, [(0xAB, vec![1, 2], Some(store.as_path()), vec!["x.rpf/t.ztd".to_string()]), (0xCD, vec![3], None, Vec::new())]);
        assert_eq!(map_name(0x1E77_BF4C), "BumpTex");
        assert_eq!(map_name(7), "0x00000007");
    }

    /// Random bytes spell the short names of sound packs; a model's own names are not chance.
    #[test]
    fn short_names_are_chance_matches() {
        assert!(chance("audio.rpf/sfx/core.dispatch.x/5c.awc"));
        assert!(chance("audio.rpf/sfx/69.awc") && chance("a.rpf/ab"));
        assert!(!chance("levels.rpf/vehicles/picador.zft") && !chance("a.rpf/abcdef.awc"));
        assert!(!chance("a.rpf/0123456789abcdef.zmt"));
        // one word matching a name that dozens of entries have is left out; a joaat match is never judged here
        assert!(left_out(0, "a.rpf/b/standing.zmt", SHARED + 1) && !left_out(0, "a.rpf/b/standing.zmt", SHARED));
        assert!(!left_out(1, "a.rpf/b/standing.zmt", 52) && left_out(0, "a.rpf/ab", 1));
    }

    /// A small index in a temp folder, and the questions of this unit's findings put to it: a 32-bit hash is
    /// the joaat of the names that have it, a hash no name has is looked for in the full-text index, an index
    /// of another version is refused, and one built from other archives or another name list says so.
    #[test]
    fn a_hash_is_looked_up_as_a_joaat_and_a_stale_index_says_so() {
        let game = std::env::temp_dir().join(format!("vicerpf-refs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&game);
        std::fs::create_dir_all(&game).unwrap();
        let names = game.join("names.txt");
        std::fs::write(&names, "picador\n").unwrap();
        let ctx = Ctx { exe: vicerpf_core::exe::Exe::empty(), names: vicerpf_core::names::Names::load(Some(names.clone())).unwrap(), failed: Default::default(), json: false, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() };
        let path = index_path(Some(&names), &game).unwrap();
        let stamp = crate::package::stamps(Some(&names), &game).unwrap().join("\n");
        let paths: Vec<String> = ["a.rpf/cars.meta", "a.rpf/other.meta"].map(String::from).to_vec();
        // cars.meta holds the joaat of picador, other.meta its text
        let mut recs = vec![(key_of("picador"), 0, 1), (key_of("picador"), 1, 0)];
        recs.sort();
        write_index(&path, &stamp, &paths, &recs).unwrap();
        let ask = |ctx: &Ctx, what: &str| {
            let mut out = Vec::new();
            let r = query(ctx, &game, what, false, &mut out);
            (r.map(|_| ()).map_err(|e| format!("{e:#}")), String::from_utf8(out).unwrap())
        };
        let (r, out) = ask(&ctx, "0x59E0FBF3");
        assert!(r.is_ok() && out == "used by  a.rpf/cars.meta  (joaat)\nused by  a.rpf/other.meta  (text)\n2 entries use it\n", "{out}");
        // the name gives the same two, and a value no name has is an error that says why
        assert_eq!(ask(&ctx, "picador").1, out);
        let (r, out) = ask(&ctx, "0x3D3FA7D9");
        assert!(r.unwrap_err().contains("no name in the list has this joaat") && out == "0 entries use it\n");
        // the index knows what it was built from
        assert!(!Index::open_file(&path, &game).unwrap().stale(&ctx, &game).unwrap());
        std::fs::write(game.join("a.rpf"), b"x").unwrap();
        assert!(Index::open_file(&path, &game).unwrap().stale(&ctx, &game).unwrap(), "an archive appeared");
        std::fs::remove_file(game.join("a.rpf")).unwrap();
        // an index of another version is refused with what to do, and one cut short is damaged
        let mut old = std::fs::read(&path).unwrap();
        old[7] = b'1';
        std::fs::write(&path, &old).unwrap();
        let e = format!("{:#}", Index::open_file(&path, &game).err().unwrap());
        assert!(e.contains("another version") && e.contains("refs") && e.contains("build"), "{e}");
        old[7] = b'2';
        old.truncate(old.len() - 5);
        std::fs::write(&path, &old).unwrap();
        assert!(format!("{:#}", Index::open_file(&path, &game).err().unwrap()).contains("damaged"));
        std::fs::remove_dir_all(&game).unwrap();
    }

    /// The joaat a name is referred to by, and the keys of a 32-bit value.
    #[test]
    fn a_name_is_referred_to_by_its_last_part() {
        assert_eq!(joaat_of("a/b/picador.zft"), hash::joaat("picador"));
        assert_eq!(joaat_of("picador"), hash::joaat("picador"));
    }
}
