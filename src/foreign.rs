//! Other tools' mod packages, made into vicerpf mod folders that `mod install` takes like its own:
//!
//! - ragetools' `openrage-mod/1` (`mod.json` with `schema`, or the older `format: "openrage-gta6-mod"`):
//!   `archive_patches` (and the older `files`) by archive and row, `data/<device>/<path>` as
//!   `<device>.rpf/<path>`, `files/<path>` as that path, and `replacements` of those two kinds. Its `requires`,
//!   `conflicts`, `load_after` and `load_before` carry over.
//! - LML's `install.xml` (`EasyInstall`): each `FileReplacement`'s `GamePath` (the archive, then the row)
//!   takes its `FilePath`.
//! - forge9's `mod.toml`: each `[[replace]]` and `[[patch]]` names an entry of `target_archive` by index (`5/3`), and
//!   they count in the order of the text; a `file` replaces the entry and drops what is above it, and the `op`s
//!   (text, xml, bytes) of all its `[[patch]]`es become one `.patch.json` guarded by the first `base_sha256`.
//!
//! Keystone's `mod.json` and HorizonMods' `pack.json` carry no files for the game's archives (plugins for a
//! framework; files under `<game>/horizon/`), so they are refused with the reason.

use crate::{mods::unsafe_mod, Ctx};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Which kind of package `dir` holds, by its manifest: None for vicerpf's own or none known. Many programs have a
/// `mod.json`: it counts only when it has a field of one of these packages, or their folders are beside it.
pub fn kind(dir: &Path) -> Option<&'static str> {
    if dir.join(crate::mods::MANIFEST).is_file() {
        return None;
    }
    if dir.join("mod.toml").is_file() {
        return Some("forge9 mod.toml");
    }
    if dir.join("install.xml").is_file() {
        return Some("LML install.xml");
    }
    if dir.join("pack.json").is_file() {
        return Some("HorizonMods pack");
    }
    if dir.join("mod.json").is_symlink() {
        return Some("openrage-mod/1"); // (`openrage` refuses it)
    }
    let j = read_json(&dir.join("mod.json")).ok()?;
    let has = |keys: &[&str]| keys.iter().any(|k| !j[*k].is_null());
    if has(&["spec"]) && !has(&["schema", "format"]) {
        return Some("Keystone mod.json");
    }
    let known = has(&["schema", "format", "targets", "archive_patches", "files", "replacements", "mounts"]) || ["data", "files", "stream"].iter().any(|d| dir.join(d).is_dir());
    known.then_some("openrage-mod/1")
}

/// The text of a manifest.
fn text(p: &Path) -> Result<String> {
    crate::mods::own_file(p)?;
    crate::unconvert::utf8(&std::fs::read(p).with_context(|| format!("reading {}", p.display()))?, p)
}

fn read_json(p: &Path) -> Result<Value> {
    serde_json::from_str(&text(p)?).with_context(|| format!("reading {}", p.display()))
}

/// A path a package gives, as it is written into the mod folder: `mods::plain`, or the package is refused.
fn plain(rel: &str) -> Result<()> {
    if !crate::mods::plain(rel) {
        return Err(unsafe_mod(format!("{rel:?} is not a plain path inside the mod's folder")));
    }
    Ok(())
}

/// A path of the package itself (its folder for "" and "."): plain names, and no link on the way.
fn within(dir: &Path, rel: &str) -> Result<PathBuf> {
    let r = rel.replace('\\', "/");
    let kept = r.split('/').filter(|s| !s.is_empty() && *s != ".").collect::<Vec<_>>().join("/");
    if r.starts_with('/') || !kept.is_empty() {
        plain(if r.starts_with('/') { &r } else { &kept })?;
    }
    // (the package folder itself may be a link: whoever installs it chose it)
    if !kept.is_empty() && crate::mods::link_in(dir, &kept).is_some() {
        return Err(unsafe_mod(format!("{rel:?} goes through a link or junction, which can lead out of the mod's folder")));
    }
    Ok(dir.join(kept))
}

/// A file of the package.
fn inside(dir: &Path, rel: &str) -> Result<PathBuf> {
    let p = within(dir, rel)?;
    ensure!(p.is_file(), "{rel}: no such file in the package");
    Ok(p)
}

/// An archive path's part as vicerpf names it: `hash_<hex>` is the entry's 64-bit name hash.
fn part(p: &str) -> String {
    match p.strip_prefix("hash_").or_else(|| p.strip_prefix("HASH_")) {
        Some(h) if u64::from_str_radix(h, 16).is_ok() => format!("{:016x}", u64::from_str_radix(h, 16).unwrap()),
        _ => p.to_string(),
    }
}

/// What a package becomes: vicerpf's manifest fields, its files (path in the mod, file of the package) and
/// the patches made from its ops (path in the mod, text).
struct Made {
    m: Value,
    files: Vec<(String, PathBuf)>,
    patches: Vec<(String, String)>,
    warnings: Vec<String>,
    /// the package gave no name
    nameless: bool,
}

/// The vicerpf mod folder made of the package in `dir` (under `out`, an empty folder), for `game`. What it
/// says on the way is added to `notes`. `name` is what a package that gives no name is
/// called, and what that is from ("zip" or "folder"): None for its folder's name. The manifest says so then (`NAMED_AFTER`).
pub fn convert(ctx: &Ctx, game: &Path, dir: &Path, name: Option<(&str, &str)>, out: &Path, notes: &mut Vec<String>) -> Result<PathBuf> {
    // a zip is unpacked to a temporary folder
    let shown = crate::no_temp(dir.display().to_string());
    let k = kind(dir).context("not a package of a kind vicerpf reads")?;
    let (called, from) = name.map_or_else(|| (dir.file_name().unwrap_or_default().to_string_lossy().into_owned(), "folder"), |(n, from)| (n.to_string(), from));
    let made = match k {
        "openrage-mod/1" => openrage(dir, &called)?,
        "LML install.xml" => lml(dir, &called)?,
        "forge9 mod.toml" => forge9(ctx, game, dir)?,
        "Keystone mod.json" => bail!("{shown}: a Keystone package carries plugins or scripts for a framework, not files of the game's archives; ViceHook's installer installs it"),
        _ => bail!("{shown}: a HorizonMods pack writes only under <game>/horizon/, never into the game's archives, so vicerpf has nothing to install from it"),
    };
    for w in &made.warnings {
        eprintln!("warning: {shown}: {w}");
        notes.push(format!("{shown}: {w}"));
    }
    ensure!(!made.files.is_empty() || !made.patches.is_empty(), "{shown}: the package of {k} has no file vicerpf can place in the game's archives");
    // the name and every path are checked before anything is written
    crate::mods::check_name(made.m["name"].as_str().unwrap_or_default()).context("nothing was installed")?;
    let list: Vec<&String> = made.files.iter().map(|f| &f.0).chain(made.patches.iter().map(|p| &p.0)).collect();
    list.iter().try_for_each(|rel| plain(rel))?;
    for rel in &list {
        std::fs::create_dir_all(out.join(rel).parent().unwrap())?;
    }
    #[cfg(test)]
    crate::mods::tests::meanwhile("converted");
    for (rel, src) in &made.files {
        // looked at again now: the folder may have changed since the package was read
        let own = src.strip_prefix(dir)?.to_string_lossy().replace('\\', "/");
        crate::mods::listed(dir, &own).context("nothing was installed")?;
        std::fs::copy(src, out.join(rel)).with_context(|| format!("copying {}", src.display()))?;
    }
    for (rel, text) in &made.patches {
        std::fs::write(out.join(rel), text)?;
    }
    let mut m = made.m;
    m["files"] = json!(list);
    m["from"] = json!(k);
    if made.nameless {
        m[crate::mods::NAMED_AFTER] = json!({ from: m["name"] });
    }
    if m["build"].is_null() {
        m["build"] = json!(crate::mods::game_build(game)?);
    }
    std::fs::write(out.join(crate::mods::MANIFEST), serde_json::to_string_pretty(&m)?)?;
    let taken = format!("{shown}: a package of {k}, taken as the vicerpf mod {}", m["name"].as_str().unwrap_or_default());
    eprintln!("{taken}");
    notes.push(taken);
    Ok(out.to_path_buf())
}

fn relations(j: &Value, m: &mut Value, keys: [(&str, &str); 4]) {
    for (theirs, ours) in keys {
        let v: Vec<String> = j[theirs].as_array().into_iter().flatten().filter_map(Value::as_str).map(|s| s.trim().to_ascii_lowercase()).collect();
        if !v.is_empty() {
            m[ours] = json!(v);
        }
    }
}

fn openrage(dir: &Path, called: &str) -> Result<Made> {
    let j = read_json(&dir.join("mod.json"))?;
    let legacy = j["format"].as_str() == Some("openrage-gta6-mod");
    ensure!(legacy || j["schema"].as_str().is_none_or(|s| s == "openrage-mod/1"), "mod.json: schema {} is not openrage-mod/1", j["schema"]);
    ensure!(j["enabled"].as_bool() != Some(false), "mod.json: the mod is turned off (enabled: false)");
    let own = j["id"].as_str().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
    let nameless = own.is_none();
    let id = own.unwrap_or(called.trim_end_matches(".disabled").to_ascii_lowercase());
    let targets = j["targets"].as_array().cloned().unwrap_or_default();
    ensure!(targets.is_empty() || targets.iter().any(|t| ["gta6", "*"].contains(&t["title"].as_str().unwrap_or("*"))), "mod.json: made for {}, not GTA VI", serde_json::to_string(&targets)?);
    let mut m = json!({ "name": id, "version": j["version"].as_str().unwrap_or("1.0"), "author": j["author"].as_str().or(j["authors"][0].as_str()).unwrap_or_default(), "description": j["description"].as_str().or(j["about"].as_str()).unwrap_or_default() });
    relations(&j, &mut m, [("requires", "requires"), ("conflicts", "conflicts"), ("load_after", "load_after"), ("load_before", "load_before")]);
    let mut made = Made { m, files: Vec::new(), patches: Vec::new(), warnings: Vec::new(), nameless };
    // offline patches: the archive, then the row, one part a nesting level
    for p in j["archive_patches"].as_array().into_iter().flatten().chain(j["files"].as_array().into_iter().flatten()) {
        let archive = p["archive"].as_str().context("an archive patch without archive")?.replace('\\', "/");
        let row: Vec<String> = p["row"].as_array().context("an archive patch without row")?.iter().filter_map(Value::as_str).flat_map(|r| r.split('/').map(part).collect::<Vec<_>>()).collect();
        let body = inside(dir, p["body"].as_str().context("an archive patch without body")?)?;
        made.files.push((format!("{archive}/{}", row.join("/")), body));
    }
    let mount = |k: &str| j["mounts"][k].as_str().unwrap_or(k).to_string();
    let place = |made: &mut Made, virt: &str, src: PathBuf| match virt.split_once('/') {
        Some(("data", rest)) => match rest.split_once('/') {
            Some((device, p)) => made.files.push((format!("{device}.rpf/{p}"), src)),
            None => made.warnings.push(format!("data/{rest}: not under a device folder (data/<device>/<path>), left out")),
        },
        Some(("files", rest)) => made.files.push((rest.to_string(), src)),
        _ => made.warnings.push(format!("{virt}: a streamed asset is placed by its name alone, and vicerpf needs its archive path: left out")),
    };
    for (layer, root) in [("data", mount("data")), ("files", mount("files")), ("stream", mount("stream"))] {
        let (files, links) = crate::modpack::files_and_links(&within(dir, &root)?).unwrap_or_default();
        if let Some(l) = links.first() {
            return Err(unsafe_mod(format!("{} is a link or junction, which can lead out of the mod's folder", l.display())));
        }
        for (rel, p) in files {
            place(&mut made, &format!("{layer}/{}", rel.to_ascii_lowercase()), p);
        }
    }
    for r in j["replacements"].as_array().into_iter().flatten() {
        let virt = r["virtual"].as_str().context("a replacement without virtual")?.replace('\\', "/").to_ascii_lowercase();
        // (one that is not placed is left out with a warning, whatever its text)
        if place_key(&virt).is_some() {
            plain(&virt)?;
        }
        let src = inside(dir, r["source"].as_str().context("a replacement without source")?)?;
        // a later replacement of a path the folders gave wins
        made.files.retain(|f| !place_key(&virt).is_some_and(|k| f.0.eq_ignore_ascii_case(&k)));
        place(&mut made, &virt, src);
    }
    Ok(made)
}

fn place_key(virt: &str) -> Option<String> {
    match virt.split_once('/')? {
        ("data", rest) => rest.split_once('/').map(|(d, p)| format!("{d}.rpf/{p}")),
        ("files", rest) => Some(rest.to_string()),
        _ => None,
    }
}

fn lml(dir: &Path, called: &str) -> Result<Made> {
    let p = dir.join("install.xml");
    let text = text(&p)?;
    let x = roxmltree::Document::parse(&text).with_context(|| format!("reading {}", p.display()))?;
    let root = x.root_element();
    ensure!(root.has_tag_name("EasyInstall"), "install.xml: its root is <{}>, not <EasyInstall>", root.tag_name().name());
    let child = |n: roxmltree::Node, name: &str| n.children().find(|c| c.has_tag_name(name)).and_then(|c| c.text()).map(|t| t.trim().to_string());
    let own = child(root, "Name").filter(|n| !n.is_empty());
    let nameless = own.is_none();
    let name = own.unwrap_or(called.to_string());
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_. ".contains(c) { c } else { '-' }).collect();
    let m = json!({ "name": safe.trim(), "version": child(root, "Version").unwrap_or("1.0".into()), "author": child(root, "Author").unwrap_or_default() });
    let mut made = Made { m, files: Vec::new(), patches: Vec::new(), warnings: Vec::new(), nameless };
    for r in root.descendants().filter(|n| n.has_tag_name("FileReplacement")) {
        let game_path = child(r, "GamePath").context("a FileReplacement without GamePath")?.replace('\\', "/");
        let body = inside(dir, &child(r, "FilePath").context("a FileReplacement without FilePath")?)?;
        ensure!(game_path.to_ascii_lowercase().contains(".rpf/"), "{game_path}: not a path into an archive (<archive>.rpf/<row>)");
        // (one slash in front is taken as the game folder's root; `convert` checks the rest)
        let game_path = game_path.strip_prefix('/').unwrap_or(&game_path);
        if game_path.starts_with('/') {
            plain(game_path)?;
        }
        made.files.push((game_path.split('/').filter(|s| !s.is_empty()).map(part).collect::<Vec<_>>().join("/"), body));
    }
    ensure!(!made.files.is_empty(), "install.xml: no FileReplacement");
    Ok(made)
}

/// forge9's XML path (`Root/Items/Item[2]/value`, positions from 0 among siblings of a name) as an XPath.
fn xpath(p: &str) -> Result<String> {
    let mut out = String::new();
    for step in p.split('/').filter(|s| !s.is_empty()) {
        match step.split_once('[') {
            Some((name, rest)) => {
                let n: usize = rest.strip_suffix(']').and_then(|n| n.trim().parse().ok()).with_context(|| format!("{p}: {step} is not a name and a position"))?;
                out += &format!("/{name}[{}]", n + 1);
            }
            None => out += &format!("/{step}"),
        }
    }
    Ok(out)
}

/// Where each element of the array `key` starts in `text`: a toml::Value does not keep it.
fn places(text: &str, key: &str) -> Result<Vec<usize>> {
    let t = toml::de::DeTable::parse(text)?;
    let list = t.get_ref().iter().find(|(k, _)| k.get_ref() == key).and_then(|(_, v)| v.get_ref().as_array());
    Ok(list.into_iter().flatten().map(|v| v.span().start).collect())
}

fn forge9(ctx: &Ctx, game: &Path, dir: &Path) -> Result<Made> {
    let p = dir.join("mod.toml");
    let text = text(&p)?;
    let t: toml::Value = toml::from_str(&text).with_context(|| format!("reading {}", p.display()))?;
    let get = |v: &toml::Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);
    let head = t.get("mod").context("mod.toml: no [mod] table")?;
    let name = get(head, "name").context("mod.toml: [mod] has no name")?;
    let archive = get(head, "target_archive").context("mod.toml: [mod] has no target_archive")?.replace('\\', "/");
    // the archive it was made against, as a path of the game: by its name when the path leads outside the package
    let archive = archive.rsplit('/').next().filter(|_| archive.starts_with("..") || archive.contains(':')).map(String::from).unwrap_or(archive);
    plain(&archive)?;
    let m = json!({ "name": name, "version": get(head, "version").unwrap_or("1.0".into()), "description": get(head, "description").unwrap_or_default() });
    let mut made = Made { m, files: Vec::new(), patches: Vec::new(), warnings: Vec::new(), nameless: false };
    let open_top = || ctx.open(&format!("{}/{archive}", game.display())).map(|x| x.0).with_context(|| format!("mod.toml: target_archive {archive} is not an archive of the game"));
    open_top()?;
    // an entry by index path ("5/3": entry 3 of the archive nested in entry 5), as vicerpf names it
    let entry_path = |idx: &str| -> Result<String> {
        let mut a = open_top()?;
        let mut names = vec![archive.clone()];
        let parts: Vec<&str> = idx.trim_start_matches('#').split('/').collect();
        for (n, k) in parts.iter().enumerate() {
            let i: usize = k.trim().parse().with_context(|| format!("{idx}: not an entry index path"))?;
            let e = a.entries.get(i).with_context(|| format!("{idx}: {} has no entry {i}", a.label))?.clone();
            names.push(ctx.name(&e));
            if n + 1 < parts.len() {
                ensure!(a.is_archive(&e), "{idx}: entry {i} of {} is not an archive", a.label);
                a = a.nested(&ctx.exe, &e, &ctx.name(&e))?;
            }
        }
        Ok(names.join("/"))
    };
    // [[replace]] and [[patch]] are two arrays: what they do to one entry goes by their order in the text
    let mut steps = Vec::new();
    for key in ["replace", "patch"] {
        let list = t.get(key).and_then(|v| v.as_array()).into_iter().flatten();
        steps.extend(places(&text, key)?.into_iter().zip(list).map(|(at, step)| (at, key, step)));
    }
    steps.sort_by_key(|s| s.0);
    // the ops of an entry, from all of its [[patch]]es in the package's order: they go into one file
    let mut patches: Vec<(String, Value)> = Vec::new();
    for (_, key, step) in steps {
        let path = if key == "replace" {
            step.get("entry").and_then(|v| v.as_integer()).context("[[replace]] without entry")?.to_string()
        } else {
            get(step, "path").context("[[patch]] without path")?
        };
        let path = entry_path(&path)?;
        let ops = step.get("op").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let file = get(step, "file");
        ensure!(key == "patch" || file.is_some(), "[[replace]] without file");
        if let Some(f) = file {
            ensure!(ops.is_empty(), "{path}: a file and ops on it in one [[{key}]] is not supported yet");
            made.warnings.extend(get(step, "base_sha256").map(|_| format!("{path}: base_sha256 does not guard a whole-file replacement here")));
            // a whole file takes the place of what is above it. The ops left come after their file, as they are put in
            let before = (patches.len(), made.files.len());
            patches.retain(|(p, _)| !p.eq_ignore_ascii_case(&path));
            made.files.retain(|(p, _)| !p.eq_ignore_ascii_case(&path));
            if patches.len() < before.0 {
                made.warnings.push(format!("{path}: a later [[{key}]] puts a whole file in, so the ops before it are not used"));
            }
            if made.files.len() < before.1 {
                made.warnings.push(format!("{path}: a later [[{key}]] puts another file in, so the file before it is not used"));
            }
            made.files.push((path, inside(dir, &f)?));
            continue;
        }
        let mut list = Vec::new();
        for op in &ops {
            let s = |k: &str| get(op, k);
            list.push(match s("type").as_deref() {
                Some("text") => json!({ "find": s("find"), "replace": s("replace"), "count": op.get("count").and_then(|v| v.as_integer()).unwrap_or(1) }),
                Some("xml") => {
                    let xp = xpath(&s("path").context("an xml op without path")?)?;
                    let target = match s("attr") { Some(a) => format!("{xp}/@{a}"), None => xp };
                    let mut o = json!({ "xpath": target, "set": s("value") });
                    if let Some(e) = s("expect") {
                        o["expect"] = json!(e);
                    }
                    o
                }
                Some("bytes") => {
                    let (e, d) = (s("expect").context("a bytes op without expect")?, s("data").context("a bytes op without data")?);
                    let len = |h: &str| h.chars().filter(|c| !c.is_whitespace()).count();
                    ensure!(len(&e) == len(&d), "{path}: a bytes op of another length ({} for {} hex digits): vicerpf patches keep an entry's bytes in place", len(&d), len(&e));
                    json!({ "offset": op.get("offset").and_then(|v| v.as_integer()).context("a bytes op without offset")?, "find": e, "replace": d })
                }
                other => bail!("{path}: op type {other:?} is not text, xml or bytes"),
            });
        }
        let at = patches.iter().position(|(p, _)| p.eq_ignore_ascii_case(&path)).unwrap_or_else(|| {
            patches.push((path.clone(), json!({ "patches": [] })));
            patches.len() - 1
        });
        let patch = &mut patches[at].1;
        patch["patches"].as_array_mut().unwrap().extend(list);
        // it is checked once, against the entry as it is before any op
        if let Some(h) = get(step, "base_sha256") {
            match patch.get("sha256").and_then(Value::as_str) {
                None => patch["sha256"] = json!(h),
                Some(first) if !first.eq_ignore_ascii_case(&h) => {
                    made.warnings.push(format!("{path}: its [[patch]]es give different base_sha256, so only the first is checked ({first}, not {h})"));
                }
                _ => {}
            }
        }
    }
    for (path, patch) in patches {
        made.patches.push((format!("{path}{}", crate::patch::SUFFIX), serde_json::to_string_pretty(&patch)?));
    }
    Ok(made)
}

/// The mods ragetools' or_loader.dll serves from `<game>\mods`: each folder's name (from its mod.json or
/// install.xml) and the entries it changes, as vicerpf paths in lower case. Folders turned off (`.disabled`,
/// a leading dot, `enabled: false`) and folders of no known kind are left out. Then the folders whose mod can't be
/// read, each with the reason.
#[allow(clippy::type_complexity)]
pub fn or_loader_mods(game: &Path) -> (Vec<(String, Vec<String>)>, Vec<(String, String)>) {
    let (mut out, mut unread) = (Vec::new(), Vec::new());
    for d in std::fs::read_dir(game.join("mods")).into_iter().flatten().flatten() {
        let (p, n) = (d.path(), d.file_name().to_string_lossy().into_owned());
        if !p.is_dir() || n.starts_with('.') || n.to_ascii_lowercase().ends_with(".disabled") {
            continue;
        }
        let file = p.join("mod.json");
        let made = match kind(&p) {
            Some("openrage-mod/1") if read_json(&file).is_ok_and(|m| m["enabled"] == json!(false)) => continue,
            Some("openrage-mod/1") => openrage(&p, &n),
            Some("LML install.xml") => lml(&p, &n),
            // a mod.json that is not JSON says no kind, and it can be one of these
            None if file.is_file() && !p.join(crate::mods::MANIFEST).is_file() => match read_json(&file) {
                Ok(_) => continue,
                Err(e) => Err(e),
            },
            _ => continue,
        };
        match made {
            Ok(m) => out.push((m.m["name"].as_str().unwrap_or(&n).to_string(), m.files.into_iter().map(|f| f.0.to_ascii_lowercase()).collect())),
            Err(e) => unread.push((n, crate::failure(&e).1)),
        }
    }
    (out, unread)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modpack::{check_report, open_unmapped, tests::ctx};
    use crate::mods::tests::{game, one_temp};
    use vicerpf_core::hash::name64;

    /// SHA-256 of `hello`, what the game's a.rpf/hello.txt holds.
    const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    /// A game with a.rpf {hello.txt `hello`, w.xml `<w/>`}, and forge9 packages put into it one after the other.
    struct Forge {
        ctx: Ctx,
        dir: PathBuf,
        g: PathBuf,
    }

    impl Forge {
        fn new(tag: &str) -> Forge {
            let (ctx, dir) = (ctx(), std::env::temp_dir().join(format!("vicerpf-forge9-{tag}-{}", std::process::id())));
            let _ = std::fs::remove_dir_all(&dir);
            let g = game(&ctx, &dir);
            Forge { ctx, dir, g }
        }

        fn index(&self, n: &str) -> usize {
            open_unmapped(&self.ctx, &self.g.join("a.rpf")).unwrap().entries.iter().position(|e| e.name == name64(n)).unwrap()
        }

        /// What the entry `n` holds once the package with this `mod.toml` is in, and what the install said.
        fn put(&self, toml: &str, n: &str) -> Result<(String, Vec<String>)> {
            let m = self.dir.join("pkg");
            std::fs::create_dir_all(&m).unwrap();
            for (f, b) in [("one.xml", "<w a=\"1\"/>"), ("two.xml", "<w a=\"2\"/>"), ("mod.toml", toml)] {
                std::fs::write(m.join(f), b).unwrap();
            }
            let root = self.dir.join("mods");
            let i = crate::mods::install(&self.ctx, &self.g, &root, &m, false)?;
            let r = check_report(&self.ctx, &self.g, &m, None)?.1;
            assert_eq!(r.errors, Vec::<String>::new(), "{toml}");
            let a = open_unmapped(&self.ctx, &root.join("rpf/a.rpf")).unwrap();
            let b = a.read(&self.ctx.exe, a.entries.iter().find(|e| e.name == name64(n)).unwrap()).unwrap();
            Ok((String::from_utf8(b).unwrap(), i.notes))
        }
    }

    const HEAD: &str = "[mod]\nname = \"order\"\ntarget_archive = \"a.rpf\"\n";

    /// Two `[[patch]]`es with ops for one entry: all of their ops, in the package's order. One hash guards them all.
    #[test]
    fn a_forge9_package_keeps_every_op_of_an_entry() {
        let _one = one_temp();
        let f = Forge::new("ops");
        let (hello, w) = (f.index("hello.txt"), f.index("w.xml"));
        let upper = HELLO.to_uppercase();
        let other = "0".repeat(64);
        // each op puts its word after `hello`, so the last one's is the first there
        let op = |word: &str, sum: &str| {
            let sum = if sum.is_empty() { String::new() } else { format!("base_sha256 = \"{sum}\"\n") };
            format!("[[patch]]\npath = \"{hello}\"\n{sum}[[patch.op]]\ntype = \"text\"\nfind = \"hello\"\nreplace = \"hello {word}\"\n")
        };
        let xml = format!("[[patch]]\npath = \"{w}\"\n[[patch.op]]\ntype = \"xml\"\npath = \"w\"\nattr = \"k\"\nvalue = \"v\"\n");
        for (what, patches, want, told) in [
            ("A, B", vec![op("A", HELLO), op("B", HELLO)], "hello B A", false),
            ("B, A", vec![op("B", HELLO), op("A", HELLO)], "hello A B", false),
            ("A, B, C", vec![op("A", HELLO), op("B", HELLO), op("C", HELLO)], "hello C B A", false),
            ("another entry between", vec![op("A", HELLO), xml.clone(), op("B", HELLO)], "hello B A", false),
            ("the same hash in capitals", vec![op("A", HELLO), op("B", &upper)], "hello B A", false),
            ("a hash on the first", vec![op("A", HELLO), op("B", "")], "hello B A", false),
            ("a hash on the second", vec![op("A", ""), op("B", HELLO)], "hello B A", false),
            ("another hash on the second", vec![op("A", HELLO), op("B", &other)], "hello B A", true),
        ] {
            let (got, notes) = f.put(&format!("{HEAD}{}", patches.concat()), "hello.txt").unwrap_or_else(|e| panic!("{what}: {e:#}"));
            assert_eq!(got, want, "{what}: {notes:?}");
            assert_eq!(notes.iter().any(|n| n.contains("base_sha256")), told, "{what}: {notes:?}");
        }
        // the first hash is the one that counts, so a wrong one is not passed over for a right one
        let e = format!("{:#}", f.put(&format!("{HEAD}{}{}", op("A", &other), op("B", HELLO)), "hello.txt").unwrap_err());
        assert!(e.contains("the game was updated"), "{e}");
        std::fs::remove_dir_all(&f.dir).unwrap();
    }

    /// `[[replace]]` and `[[patch]]` are two arrays, and what they do to one entry follows their order in the text.
    #[test]
    fn a_forge9_package_replaces_and_patches_in_the_order_of_its_text() {
        let _one = one_temp();
        let f = Forge::new("text");
        let w = f.index("w.xml");
        let op = |k: &str| format!("[[patch]]\npath = \"{w}\"\n[[patch.op]]\ntype = \"xml\"\npath = \"w\"\nattr = \"{k}\"\nvalue = \"v\"\n");
        let replace = |n: &str| format!("[[replace]]\nentry = {w}\nfile = \"{n}.xml\"\n");
        let file = |n: &str| format!("[[patch]]\npath = \"{w}\"\nfile = \"{n}.xml\"\n");
        let list = |k: &str| format!("patch = [{{ path = \"{w}\", op = [{{ type = \"xml\", path = \"w\", attr = \"{k}\", value = \"v\" }}] }}]\n");
        let head = HEAD.to_string();
        let (no, ops, whole) = ("", "the ops before it are not used", "the file before it is not used");
        for (what, parts, want, told) in [
            ("replace, op", vec![head.clone(), replace("one"), op("k")], "<w a=\"1\" k=\"v\"/>", no),
            ("op, replace", vec![head.clone(), op("k"), replace("one")], "<w a=\"1\"/>", ops),
            ("op, replace, op", vec![head.clone(), op("k"), replace("one"), op("j")], "<w a=\"1\" j=\"v\"/>", ops),
            ("replace, op, op", vec![head.clone(), replace("one"), op("k"), op("j")], "<w a=\"1\" k=\"v\" j=\"v\"/>", no),
            ("replace, op, replace", vec![head.clone(), replace("one"), op("k"), replace("two")], "<w a=\"2\"/>", ops),
            ("replace, file", vec![head.clone(), replace("one"), file("two")], "<w a=\"2\"/>", whole),
            ("file, replace", vec![head.clone(), file("two"), replace("one")], "<w a=\"1\"/>", whole),
            ("file, op, replace, op", vec![head.clone(), file("two"), op("k"), replace("one"), op("j")], "<w a=\"1\" j=\"v\"/>", ops),
            ("an op in a list at the top, replace", vec![list("k"), head.clone(), replace("one")], "<w a=\"1\"/>", ops),
            ("the head last", vec![replace("one"), op("k"), head.clone()], "<w a=\"1\" k=\"v\"/>", no),
        ] {
            let (got, notes) = f.put(&parts.concat(), "w.xml").unwrap_or_else(|e| panic!("{what}: {e:#}"));
            assert_eq!(got, want, "{what}: {notes:?}");
            assert_eq!(notes.iter().any(|n| n.contains("not used")), !told.is_empty(), "{what}: {notes:?}");
            assert!(told.is_empty() || notes.iter().any(|n| n.contains(told)), "{what}: {notes:?}");
        }
        std::fs::remove_dir_all(&f.dir).unwrap();
    }

    /// An or_loader mod that can't be read is told by an install, once, and the install still goes through.
    #[test]
    fn an_install_names_an_or_loader_mod_it_cannot_read() {
        let _one = one_temp();
        let f = Forge::new("unread");
        for (d, m) in [("broken", r#"{"schema":"openrage-mod/1","id":"#), ("off", r#"{"schema":"openrage-mod/1","id":"off","enabled":false}"#), ("other", r#"{"name":"another loader's"}"#)] {
            std::fs::create_dir_all(f.g.join("mods").join(d)).unwrap();
            std::fs::write(f.g.join("mods").join(d).join("mod.json"), m).unwrap();
        }
        let w = f.index("w.xml");
        let (_, notes) = f.put(&format!("{HEAD}[[replace]]\nentry = {w}\nfile = \"one.xml\"\n"), "w.xml").unwrap();
        let told: Vec<_> = notes.iter().filter(|n| n.contains("or_loader")).collect();
        assert!(told.len() == 1 && told[0].contains("broken"), "{notes:?}");
        std::fs::remove_dir_all(&f.dir).unwrap();
    }
}
