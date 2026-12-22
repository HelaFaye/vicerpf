//! `vicerpf mod pack`: loose files laid out like the package (`common.rpf/data/version.txt`,
//! `data.rpf/data/credits/credits.rpf/scroll_final/writing.zmt`) into rebuilt archives, for the mod
//! loader (vicerpf_mods.dll, github.com/0x000NULL/vicerpf-modloader) to give the game in place of its own. Each archive is rebuilt once, with
//! every file meant for it and for the archives nested in it. `vicerpf mod check` does the same work
//! without writing the archives (the writer's own checks run, `write::check`), and lists every problem
//! instead of stopping at the first. A texture store (`data/ttdb/**/*.ttpf`, a loose file) is written
//! again the same way, from `<store>.ttpf/<texture>.png` or `.dds` (src/ttpf.rs).

use crate::{texttable, ttpf, unconvert, Ctx};
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use vicerpf_core::{platform::Platform, rpf::Archive, write};

/// The files under `dir`, by their path relative to it (with '/').
pub fn files(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for f in std::fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))? {
            let f = f?;
            let p = f.path();
            // a junction or link in a mod or work folder would bring in files from outside it
            if f.file_type()?.is_symlink() {
                eprintln!("warning: {}: a link, not followed, so it is left out", p.display());
            } else if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"), p));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The files of the mod folder `src` that `mod check`, `pack` and `install` take: the ones its manifest
/// lists when it has one (a file there that the manifest does not name is left out, said in a warning),
/// else every file but the manifest.
pub fn mod_files(src: &Path, warnings: &mut Vec<String>) -> Result<Vec<(String, PathBuf)>> {
    let all: Vec<_> = files(src)?.into_iter().filter(|f| f.0 != crate::mods::MANIFEST).collect();
    let path = src.join(crate::mods::MANIFEST);
    let Ok(m) = std::fs::read(&path) else { return Ok(all) };
    let m: serde_json::Value = serde_json::from_slice(&m).with_context(|| format!("{} is not JSON", path.display()))?;
    let listed: Vec<&str> = m["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).collect();
    let (kept, left): (Vec<_>, Vec<_>) = all.into_iter().partition(|f| listed.iter().any(|l| l.eq_ignore_ascii_case(&f.0)));
    warnings.extend(left.into_iter().map(|f| format!("{}: not in the files of {}, so it is left out (add it there, or run `mod init` again)", f.1.display(), crate::mods::MANIFEST)));
    Ok(kept)
}

/// A file's bytes read from the file each time, not from a memory map: `Archive::open` maps a file once
/// for the life of the process, and an archive this process writes again (`mod live`, the window, a
/// second build of one path) must be read as it is now.
pub struct Unmapped(pub PathBuf);

impl vicerpf_core::rpf::Source for Unmapped {
    fn read_at(&self, off: u64, len: usize) -> Result<Vec<u8>> {
        use std::io::{Read, Seek};
        let mut f = std::fs::File::open(&self.0).with_context(|| format!("opening {}", self.0.display()))?;
        f.seek(std::io::SeekFrom::Start(off))?;
        let mut b = vec![0; len];
        f.read_exact(&mut b).with_context(|| format!("0x{off:X}+0x{len:X} is past the end of {}", self.0.display()))?;
        Ok(b)
    }
}

/// The archive at `path` as it is on disk now (`Unmapped`).
pub fn open_unmapped(ctx: &Ctx, path: &Path) -> Result<Archive> {
    let len = std::fs::metadata(path).with_context(|| format!("opening {}", path.display()))?.len();
    let label = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Archive::open_source(&ctx.exe, std::sync::Arc::new(Unmapped(path.to_path_buf())), path, 0, len, label)
}

/// What a pack or a check found: errors stop a pack, warnings do not.
#[derive(Default)]
pub struct Report {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    /// store new contents in stored (codec 0) chunks, a resource after its 16 zero bytes (`mod live`: an
    /// edit of the same size can then be written in place)
    pub stored: bool,
    /// the archives (labels) written in place: their tables of contents, and so their signatures, as they were
    pub in_place: Vec<String>,
    /// how the archives were written, for the one who packs (on standard error, not as warnings)
    pub notes: Vec<String>,
    /// sound banks whose size changed, for the check against the audio bank table (awc::listed): hash, old and
    /// new size, path
    banks: Vec<(u32, usize, usize, String)>,
    /// an archive was rebuilt, not written in place (a nested one too): its signature no longer holds
    rebuilt: bool,
}

/// What kind of contents `d` is, by its magic, for the ones a raw replacement must keep.
fn kind(d: &[u8]) -> Option<&'static str> {
    Some(match () {
        _ if d.starts_with(b"PSIN") => "a PSIN file",
        _ if d.starts_with(crate::rbf::MAGIC) => "an RBF0 file",
        _ if d.starts_with(b"ADAT") => "an AWC file",
        _ if d.starts_with(b"9FPR") => "an RPF9 archive",
        _ if crate::convert::pso_resource(d) => "a PSO resource",
        _ if texttable::is_table(d) => "a text table",
        _ => return None,
    })
}

/// What the readers of `convert` find in `d` (the entry `name`, `virt` bytes of virtual block): its
/// format, what it holds, and how many of them, or why it does not read. `0DRP` at +0x10 is read as a
/// text table when `table`, else as a PSO resource of another kind (the entry's kind decides).
fn contents(pf: &'static Platform, d: &[u8], name: &str, virt: u64, table: bool) -> Option<(&'static str, &'static str, Result<usize>)> {
    let v = virt as usize;
    Some(match () {
        _ if d.starts_with(b"PSIN") => ("a PSIN file", "documents", crate::convert::psin_xml(d, &crate::psin::Dict(&|_| None)).map(|_| 1)),
        _ if d.starts_with(crate::rbf::MAGIC) => ("an RBF0 file", "documents", crate::rbf::to_xml(d).map(|_| 1)),
        _ if texttable::is_table(d) && !table => ("a PSO resource", "documents", crate::pso::to_xml(d, virt, &crate::psin::Dict(&|_| None)).and_then(|x| x.map(|_| 1).context("its data does not decode"))),
        _ if texttable::is_table(d) => ("a text table", "texts", texttable::entries(d).map(|l| l.map_or(0, |l| l.len()))),
        _ if name.ends_with(&pf.ext("td")) && virt > 0 => ("a texture dictionary", "textures", crate::texture::dictionary(pf, d, v).map(|t| t.len())),
        _ if name.ends_with(&pf.ext("vert")) && virt > 0 => ("a vertex buffer dictionary", "vertex buffers", crate::model::vertex_sets(d, v).map(|m| m.len())),
        _ if ["dr", "dd", "ft"].iter().any(|x| name.ends_with(&pf.ext(x))) && virt > 0 => ("a model", "drawables", crate::model::drawables(d, v).map(|m| m.len())),
        _ if d.starts_with(b"ADAT") => ("an AWC file", "sounds", crate::awc::streams(d).map(|s| s.len())),
        _ => return None,
    })
}

/// The converted form `convert` writes for the entry `name` (`d`, `virt` bytes of virtual block), for a
/// message that refuses another.
fn taken(pf: &'static Platform, d: &[u8], name: &str, virt: u64) -> String {
    match () {
        _ if d.starts_with(b"PSIN") || d.starts_with(crate::rbf::MAGIC) || crate::convert::pso_resource(d) => format!("{name}.xml"),
        _ if texttable::is_table(d) => format!("{name}.json"),
        _ if name.ends_with(&pf.ext("td")) && virt > 0 => format!("{name}/<texture>.png or .dds"),
        _ if ["dr", "dd", "ft", "cd"].iter().any(|x| name.ends_with(&pf.ext(x))) && virt > 0 => format!("{name}.glb"),
        _ if d.starts_with(b"ADAT") => format!("{name}.opus or .wav, or {name}/<NNN_hash>.opus or .wav for one of its sounds"),
        _ => "no converted form: a whole file of its own kind replaces it".into(),
    }
}

/// Why `d` (the entry `name`, `virt` bytes of virtual block) does not read as what it is, as `convert`
/// reads it; None when it reads, or is of a kind vicerpf does not read. `verify --deep` asks it of every
/// entry, `mod check` and `mod pack` of every entry they write.
pub(crate) fn unreadable(pf: &'static Platform, d: &[u8], name: &str, virt: u64) -> Option<String> {
    match contents(pf, d, name, virt, !crate::convert::pso_resource(d)) {
        Some((k, _, Err(err))) => Some(format!("{k} that does not read: {err:#}")),
        _ => None,
    }
}

/// A sized resource file (VicePeds' `VRES`): `VRES`, u32 1, u32 virtual block bytes, u32 physical block
/// bytes, then the two blocks. A whole resource does not say where its virtual block ends, so a raw file
/// of one keeps the entry's physical length; this one says it, so both blocks may have another length
/// (a model written anew). Gives the virtual size and the blocks, when the header and the length agree.
pub(crate) fn sized(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let word = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap()) as u64;
    if bytes.len() < 16 || &bytes[..4] != b"VRES" || word(4) != 1 {
        return None;
    }
    (16 + word(8) + word(12) == bytes.len() as u64).then(|| (word(8), &bytes[16..]))
}

/// A raw replacement's problems: contents of another kind than the entry's, or that do not read as
/// that kind, a broken archive for an archive, or a resource whose physical block (pixels, vertices)
/// would not keep its size.
pub(crate) fn check_raw(ctx: &Ctx, a: &Archive, e: &vicerpf_core::rpf::Entry, bytes: &[u8], path: &str, r: &mut Report) {
    check_raw_sized(ctx, a, e, bytes, None, path, r)
}

/// `check_raw`, for contents whose virtual block is `given` bytes (a sized resource file), or as the
/// entry's physical length leaves it.
fn check_raw_sized(ctx: &Ctx, a: &Archive, e: &vicerpf_core::rpf::Entry, bytes: &[u8], given: Option<u64>, path: &str, r: &mut Report) {
    let Ok(old) = a.read(&ctx.exe, e) else { return };
    let name = ctx.name(e);
    // a text table's header with a body that does not read is told by contents() below
    let other = kind(&old).filter(|&k| kind(bytes) != Some(k) && !(k == "a text table" && texttable::is_table(bytes)));
    let table = !crate::convert::pso_resource(&old);
    if let Some(k) = other {
        r.errors.push(format!("{path}: the entry is {k}, the file is not"));
    } else if a.is_archive(e) {
        let src = std::sync::Arc::new(Bytes(bytes.to_vec()));
        check_archive(ctx, Archive::open_source(&ctx.exe, src, Path::new(""), 0, bytes.len() as u64, name.clone()), path, r);
    }
    // a body of garbage behind the right header, or of the right size, is not the entry's format
    if let (None, Some((k, what, Ok(n)))) = (other, contents(ctx.exe.platform, &old, &name, e.virt, table).filter(|c| c.2.as_ref().is_ok_and(|&n| n > 0))) {
        let virt = if e.virt > 0 { given.unwrap_or_else(|| (bytes.len() as u64).saturating_sub(e.size - e.virt)) } else { 0 };
        match contents(ctx.exe.platform, bytes, &name, virt, table) {
            Some((_, _, Ok(m))) if m > 0 => {}
            Some((_, _, Err(err))) => r.errors.push(format!("{path}: the entry is {k} ({what}: {n}); the file does not read as one: {err:#}")),
            _ => r.errors.push(format!("{path}: the entry is {k} ({what}: {n}); the file holds none")),
        }
    }
    if let Some(v) = given {
        if e.virt == 0 {
            r.errors.push(format!("{path}: a sized resource file (VRES) for an entry that is not a resource"));
        } else if v == 0 || v % 16 != 0 || (bytes.len() as u64 - v) % 16 != 0 {
            r.errors.push(format!("{path}: a sized resource file whose blocks ({v} and {} bytes) are not multiples of 16", bytes.len() as u64 - v));
        }
    } else if e.virt > 0 {
        let phys = e.size - e.virt;
        if (bytes.len() as u64) < phys + 16 || (bytes.len() as u64 - phys) % 16 != 0 {
            r.errors.push(format!("{path}: a resource whose physical block is {phys} bytes; this file ({} bytes) does not keep it", bytes.len()));
        }
        if path.ends_with(&ctx.exe.platform.ext("td")) {
            r.warnings.push(format!("{path}: a whole texture dictionary replaced; PNG or DDS files in {path}/ replace single textures, in the game's own format"));
        }
    }
}

/// A file's bytes as an archive's source. Not `Archive::open`: it maps the file for the life of the
/// process, and `mod live` and the window go on while the author changes the files checked.
struct Bytes(Vec<u8>);

impl vicerpf_core::rpf::Source for Bytes {
    fn read_at(&self, off: u64, len: usize) -> Result<Vec<u8>> {
        let at = usize::try_from(off)?;
        Ok(self.0.get(at..at.checked_add(len).context("range overflow")?).with_context(|| format!("0x{off:X}+0x{len:X} is past the end of the file"))?.to_vec())
    }
}

/// The problems `verify` finds in the table of contents of `a` (a file given for a nested archive,
/// shown as `path`) and of the archives nested in it. The signature is left aside: a rebuilt
/// archive's never matches, and the mod loader switches the check off.
fn check_archive(ctx: &Ctx, a: Result<Archive>, path: &str, r: &mut Report) {
    let a = match a {
        Ok(a) => a,
        Err(err) => return r.errors.push(format!("{path}: {err:#}")),
    };
    // a file cut short leaves every entry after the cut past its end: one line says so
    let (past, other): (Vec<String>, Vec<String>) = vicerpf_core::verify::toc(&ctx.names, &a).into_iter().partition(|p| p.contains("past the archive"));
    match &past[..] {
        [one] => r.errors.push(format!("{path}: {one}")),
        [first, ..] => r.errors.push(format!("{path}: the file is cut short: {} of its entries end past its end (the first: {first})", past.len())),
        [] => {}
    }
    r.errors.extend(other.into_iter().map(|p| format!("{path}: {p}")));
    for e in a.entries.iter().filter(|e| a.is_archive(e)) {
        let name = ctx.name(e);
        check_archive(ctx, a.nested(&ctx.exe, e, &name), &format!("{path}/{name}"), r);
    }
}

/// What the writer refuses in `a` with `changes` (`paths`: the file each came from), as errors against
/// the files that cause them; the whole archive when it refuses with no change at all.
fn refusals(ctx: &Ctx, a: &Archive, changes: &[write::Change], paths: &[String], r: &mut Report) {
    let dup = |c: &write::Change| write::Change { virt: c.virt, name: c.name, hash32: c.hash32, ty: c.ty, bytes: c.bytes.clone(), raw: c.raw };
    let Err(e) = write::check(&ctx.exe, a, changes.iter().map(dup).collect()) else { return };
    if let Err(e) = write::check(&ctx.exe, a, Vec::new()) {
        r.errors.push(format!("{}: {e:#}", a.label));
        return;
    }
    let n = r.errors.len();
    for (p, c) in paths.iter().zip(changes) {
        if let Err(e) = write::check(&ctx.exe, a, vec![dup(c)]) {
            r.errors.push(format!("{p}: {e:#}"));
        }
    }
    if r.errors.len() == n {
        r.errors.push(format!("{}: {e:#}", a.label)); // refused only with several changes together
    }
}

/// `a` with `files` (paths relative to it, in the order the mods load) put in, into `out` (none: only
/// checked). A raw file and converted edits of one entry follow that order: edits after the raw file are
/// applied to it, a raw file after edits replaces them.
fn rebuild(ctx: &Ctx, a: &Archive, files: Vec<(Vec<String>, PathBuf)>, out: Option<&mut dyn std::io::Write>, r: &mut Report) -> Result<usize> {
    // each file names an entry of `a` (the longest run of its parts that does), or one inside a nested archive
    let mut changes: Vec<(String, write::Change)> = Vec::new();
    // whole-file replacements by entry, with the file's path; kept until the edits are known
    let mut raws: BTreeMap<usize, (String, Vec<u8>, Option<u64>)> = BTreeMap::new();
    let mut nested: BTreeMap<usize, Vec<(Vec<String>, PathBuf)>> = BTreeMap::new();
    // converted forms (unconvert.rs): `<entry>.json`, or files in a folder named after the entry
    let mut converted: BTreeMap<usize, Vec<(String, PathBuf)>> = BTreeMap::new();
    // `<entry>.delete` takes the entry out, `<entry>.rename` (holding the new name) renames it
    let mut edits = write::Edits::default();
    let find = |s: &str| a.entries.iter().position(|e| ctx.names_entry(s, e));
    let read = |p: &PathBuf| std::fs::read(p).with_context(|| format!("reading {}", p.display()));
    for (parts, file) in files {
        let found = (1..=parts.len()).rev().find_map(|j| find(&parts[..j].join("/")).map(|i| (j, i)));
        let path = format!("{}/{}", a.label, parts.join("/"));
        match found {
            Some((j, i)) if j < parts.len() && a.is_archive(&a.entries[i]) => nested.entry(i).or_default().push((parts[j..].to_vec(), file)),
            Some((j, i)) if j == parts.len() => {
                let e = &a.entries[i];
                let mut bytes = read(&file)?;
                // a sized resource file (VRES) gives its virtual size, so its physical block may change length
                let given = match sized(&bytes) {
                    Some((v, body)) => {
                        bytes = body.to_vec();
                        Some(v)
                    }
                    None => None,
                };
                check_raw_sized(ctx, a, e, &bytes, given, &path, r);
                converted.remove(&i);
                raws.insert(i, (path, bytes, given));
            }
            Some((j, i)) => converted.entry(i).or_default().push((parts[j..].join("/"), file)),
            None => {
                let rel = parts.join("/");
                if let Some((stem, what)) = edit_of(&rel) {
                    let Some(i) = find(stem) else {
                        r.errors.push(format!("{path}: {stem} is not in the game, so it cannot be {what}"));
                        continue;
                    };
                    let e = &a.entries[i];
                    if what == "taken out" {
                        edits.delete.push((e.name, e.ty));
                    } else {
                        let new = unconvert::utf8(&read(&file)?, &file)?.trim().replace('\\', "/");
                        let new = new.rsplit('/').next().unwrap_or_default().to_string();
                        if new.is_empty() {
                            r.errors.push(format!("{path}: give the new name in the file"));
                            continue;
                        }
                        let (name, _, hash32) = write::naming(&ctx.exe, &new);
                        edits.rename.push(((e.name, e.ty), name, hash32.or(Some(vicerpf_core::hash::joaat(new.rsplit_once('.').map_or(new.as_str(), |x| x.0))))));
                    }
                    continue;
                }
                if let Some(stem) = crate::patch::stem(&rel) {
                    match find(stem) {
                        Some(i) => converted.entry(i).or_default().push((crate::patch::SUFFIX.to_string(), file)),
                        None => r.errors.push(format!("{path}: a patch for {stem}, which is not in the game")),
                    }
                    continue;
                }
                let plugin_ext = |x: &str| ctx.plugins.iter().any(|p| vicerpf_core::plugin::Converter::ext(p) == x);
                // `<entry>.png` too: a converted form, of another kind than the entry's, is refused as one, not added
                let form = |x: &str| unconvert::WHOLE.contains(&x.to_ascii_lowercase().as_str()) || ["png", "dds"].contains(&x.to_ascii_lowercase().as_str()) || plugin_ext(x);
                let whole = path.rsplit_once('.').filter(|(_, ext)| form(ext)).and_then(|_| {
                    let rel = parts.join("/");
                    let (stem, ext) = rel.rsplit_once('.')?;
                    Some((find(stem)?, ext.to_string()))
                });
                if let Some((i, ext)) = whole {
                    converted.entry(i).or_default().push((format!(".{ext}"), file));
                    continue;
                }
                r.warnings.push(format!("{path}: no such entry, so it is added; the game reads it only where something names it"));
                let rel = parts.join("/");
                // RBF0 XML (as `convert` writes it) is added as the file it describes, named without `.xml`;
                // an XML file is read as a replacement's is (UTF-16 is refused)
                let bytes = read(&file)?;
                let xml = match (rel.len() > 4 && rel.get(rel.len() - 4..).is_some_and(|x| x.eq_ignore_ascii_case(".xml"))).then(|| unconvert::utf8(&bytes, &file)) {
                    Some(Err(e)) => {
                        r.errors.push(format!("{path}: {e:#}"));
                        continue;
                    }
                    Some(Ok(x)) => Some(x).filter(|x| roxmltree::Document::parse(x).is_ok_and(|d| d.root_element().tag_name().name() == "rbf")),
                    None => None,
                };
                let (rel, bytes) = match xml {
                    Some(x) => match crate::rbf::apply(&x) {
                        Ok(b) => (&rel[..rel.len() - 4], b),
                        Err(e) => {
                            r.errors.push(format!("{path}: {e:#}"));
                            continue;
                        }
                    },
                    None => (&rel[..], bytes),
                };
                let (name, ty, hash32) = write::naming(&ctx.exe, rel);
                // `<16 hex digits>[.<type>]` (an unnamed entry as vicerpf shows it) is that hash, as names_entry
                // reads it; its 32-bit hash is not known, so it has none
                let stem = rel.rsplit_once('.').filter(|_| ty.is_some()).map_or(rel, |(s, _)| s);
                let (name, hash32) = match u64::from_str_radix(stem, 16).ok().filter(|_| stem.len() == 16) {
                    Some(h) => (h, None),
                    None => (name, hash32),
                };
                changes.push((path, write::Change { virt: None, name, hash32, ty, bytes, raw: ty == Some(0) || r.stored }));
            }
        }
    }
    for (i, files) in converted {
        let e = &a.entries[i];
        let name = ctx.name(e);
        let base = match raws.remove(&i) {
            Some((path, _, Some(_))) => {
                r.errors.push(format!("{path}: a sized resource file (VRES) with converted files for the same entry after it: give one or the other"));
                continue;
            }
            Some((_, bytes, None)) => bytes,
            None => a.read(&ctx.exe, e)?,
        };
        match unconvert::entry(&ctx.plugins, ctx.exe.platform, &base, &name, e.virt, &files) {
            // what is written must read as what it is (verify --deep's reading)
            Ok(bytes) => {
                // a sound added to a pack, as an added texture: a misspelt name adds one too
                if base.starts_with(b"ADAT") {
                    for (m, _) in files.iter().filter(|f| f.0.starts_with("new_")) {
                        let stem = m.rsplit_once('.').map_or(m.as_str(), |x| x.0);
                        r.warnings.push(format!("{}/{name}/{m}: adds sound {:08x}; the game plays it only where its sound metadata names it", a.label, crate::awc::stream_hash(&stem["new_".len()..])));
                    }
                }
                // a converted form keeps the physical block and may grow the virtual one (items added to a PSO resource's arrays)
                let virt = (e.virt > 0).then(|| (bytes.len() as u64).saturating_sub(e.size - e.virt));
                match unreadable(ctx.exe.platform, &bytes, &name, virt.unwrap_or(0)) {
                    Some(p) => r.errors.push(format!("{}/{name}: as written, {p}", a.label)),
                    None => changes.push((format!("{}/{name}", a.label), write::Change { virt, name: e.name, hash32: e.hash32, ty: e.ty, bytes, raw: r.stored })),
                }
            }
            Err(err) if format!("{err:#}").contains("not a converted form") => r.errors.push(format!("{}/{err:#}; {name} takes {}", a.label, taken(ctx.exe.platform, &base, &name, e.virt))),
            Err(err) => r.errors.push(format!("{}/{name}: {err:#}", a.label)),
        }
    }
    for (i, (path, bytes, given)) in raws {
        let e = &a.entries[i];
        // the nested rebuild below is built from the game's archive and would win over this file whatever the mod order
        if nested.contains_key(&i) {
            r.errors.push(format!("{path}: a whole file for an archive that other files go into: give the archive or the files inside it, not both"));
            continue;
        }
        changes.push((path, write::Change { virt: given, name: e.name, hash32: e.hash32, ty: e.ty, bytes, raw: e.ty == Some(0) || r.stored }));
    }
    // a sound bank whose size changes: checked against the bank table once its archive's level is done
    let pack = a.label.rsplit('/').next().unwrap_or_default();
    for (path, c) in &changes {
        if let Some(e) = c.bytes.starts_with(b"ADAT").then(|| a.entries.iter().find(|e| e.name == c.name)).flatten().filter(|e| e.size as usize != c.bytes.len()) {
            r.banks.push((crate::awc::bank_hash(pack, &ctx.name(e)), e.size as usize, c.bytes.len(), path.clone()));
        }
    }
    let mut n = changes.len() + edits.delete.len() + edits.rename.len();
    for (i, files) in nested {
        let e = &a.entries[i];
        let inner = a.nested(&ctx.exe, e, &ctx.name(e))?;
        let mut bytes = Vec::new();
        n += rebuild(ctx, &inner, files, out.is_some().then_some(&mut bytes as &mut dyn std::io::Write), r)?;
        changes.push((format!("{}/{}", a.label, ctx.name(e)), write::Change { virt: None, name: e.name, hash32: e.hash32, ty: e.ty, bytes, raw: true }));
    }
    // a bank the game loads whole keeps its size (awc::listed): refused here, before this archive is written
    if let Some(e) = a.entries.iter().find(|e| ctx.name(e) == "core.metadata.rpf").filter(|_| !r.banks.is_empty()) {
        let inner = a.nested(&ctx.exe, e, &ctx.name(e))?;
        if let Some(t) = inner.entries.iter().find(|e| e.name == crate::awc::BANK_TABLE) {
            let table = inner.read(&ctx.exe, t)?;
            for (h, old, new, path) in std::mem::take(&mut r.banks) {
                if crate::awc::listed(&table, h, old) > 0 {
                    r.errors.push(format!("{path}: the game loads this bank whole, at the {old} bytes its audio metadata gives, so its size cannot change (it would be {new}): add a sound to a streamed bank, one the metadata does not list, or keep each sound's length"));
                }
            }
        }
    }
    let (paths, changes): (Vec<_>, Vec<_>) = changes.into_iter().unzip();
    let edited = !edits.delete.is_empty() || !edits.rename.is_empty();
    match out {
        Some(out) if r.errors.is_empty() && edited => {
            r.rebuilt = true;
            write::rebuild_edits(&ctx.exe, a, changes, &edits, out)?
        }
        None if edited => {
            if let Err(e) = write::check_edits(&ctx.exe, a, changes, &edits) {
                r.errors.push(format!("{}: {e:#}", a.label));
            }
        }
        // in place when every change fits its entry: the signature still holds, so the game needs no switch for it
        Some(out) if r.errors.is_empty() => match (r.stored, write::patch_plan(&ctx.exe, a, &changes)) {
            (false, Ok(plan)) if !plan.is_empty() => {
                write::patch(a, &plan, out)?;
                r.in_place.push(a.label.clone());
            }
            (stored, plan) => {
                if let (false, Err(why)) = (stored, plan) {
                    r.notes.push(format!("{why:#}: so {} is rebuilt, not written in place, and needs the mod loader's signature switch", a.label));
                }
                r.rebuilt = true;
                write::rebuild(&ctx.exe, a, changes, out)?
            }
        },
        Some(_) => {}
        None => refusals(ctx, a, &changes, &paths, r),
    }
    Ok(n)
}

/// A mod file that takes out (`<entry>.delete`) or renames (`<entry>.rename`) the entry it names: the entry,
/// and what is done to it.
pub fn edit_of(rel: &str) -> Option<(&str, &'static str)> {
    let lower = rel.to_ascii_lowercase();
    [(".delete", "taken out"), (".rename", "renamed")].into_iter().find_map(|(x, what)| lower.ends_with(x).then(|| (&rel[..rel.len() - x.len()], what)))
}

/// Whether a file of the package that mod files go into is a texture store (`.ttpf`), not an archive.
fn is_store(rel: &str) -> bool {
    rel.to_ascii_lowercase().ends_with(".ttpf")
}

/// The texture store `src` (`rel` in the package) with `files` (`<texture>.png` or `.dds`) put in, written to
/// `dest` (none: only checked), then read back: every problem goes into `r`, and stops a write.
fn store(src: &Path, rel: &str, files: Vec<(Vec<String>, PathBuf)>, dest: Option<&Path>, r: &mut Report) -> Result<()> {
    let st = ttpf::Store::open(src).with_context(|| format!("reading {}", src.display()))?;
    let mut members = Vec::new();
    for (parts, file) in files {
        match &parts[..] {
            [m] => members.push((m.clone(), file)),
            _ => r.errors.push(format!("{rel}/{}: a texture store holds textures only (<store>.ttpf/<texture>.png or .dds)", parts.join("/"))),
        }
    }
    let (edits, errors) = ttpf::edits(&st, &members, r.stored);
    r.errors.extend(errors.into_iter().map(|e| format!("{rel}/{e}")));
    r.warnings.extend(ttpf::added(&edits).into_iter().map(|w| format!("{rel}/{w}")));
    let Some(dest) = dest else {
        if let Err(e) = ttpf::check(&st, &edits) {
            r.errors.push(format!("{rel}: {e:#}"));
        }
        return Ok(());
    };
    print_warnings(r);
    if !r.errors.is_empty() {
        bail!("{}", r.errors.join("\n"));
    }
    let mut f = std::io::BufWriter::new(std::fs::File::create(dest).with_context(|| format!("creating {}", dest.display()))?);
    ttpf::write(&st, &edits, &mut f)?;
    f.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    ttpf::read_back(dest, &edits).context("reading back the store written")
}

pub fn pack(ctx: &Ctx, game: &Path, src: &Path, out: &Path) -> Result<()> {
    pack_report(ctx, game, src, out, true).map(|_| ())
}

/// `pack`, saying its warnings on stderr when `say`: the warnings and the archives and stores written.
pub fn pack_report(ctx: &Ctx, game: &Path, src: &Path, out: &Path, say: bool) -> Result<(Vec<String>, Vec<String>)> {
    let mut w = Vec::new();
    let list = mod_files(src, &mut w)?;
    if say {
        print_warnings(&Report { warnings: w.clone(), ..Report::default() });
    }
    if list.is_empty() {
        bail!("{} holds no files", src.display());
    }
    Ok((w, pack_files(ctx, game, list, out)?))
}

/// The game's mounts of its top archives, as the mod loader logs them under larp (1.0.2.1): a file of one of these is
/// read through its mount (`common:/data/version.txt`), so its loose form is `<mount>/<path>`.
// The packs' mounts are the ones the mod loader's log shows the game asking for (`mount story000: is ...`): their
// names are the game's, not a rule (story000_bvh4.rpf is story000_bvh:, core_bvh4.rpf is bvhpack:), and two archives
// can share one (story000:)
const MOUNTS: &[(&str, &str)] = &[
    ("common.rpf", "common"),
    ("data.rpf", "platform"),
    ("audio.rpf", "audio"),
    ("pack/story000/story000.rpf", "story000"),
    ("pack/story000/story000_script.rpf", "story000"),
    ("pack/story000_bvh4/story000_bvh4.rpf", "story000_bvh"),
    ("pack/core_bvh4/core_bvh4.rpf", "bvhpack"),
    ("pack/core_licenses/core_licenses_data.rpf", "core_licenses"),
];

/// The mount the game reads a top archive (its path below the game folder) through, None for one with no mount.
fn mount_of(top: &str) -> Option<&'static str> {
    MOUNTS.iter().find(|m| m.0.eq_ignore_ascii_case(top)).map(|m| m.1)
}

/// `mod pack --loose`: the files as the mod loader reads them loose (`<mount>/<path>`, and `g/<path>` for a whole
/// file below the game folder), with no archive of the game rebuilt for it. The archives are packed as `pack` does, in
/// a work folder, and the changed entries are taken out: an entry of a top archive with a mount goes to
/// `<mount>/<its path>`; one inside an archive nested in it makes that whole nested archive one loose file, rebuilt on
/// its own from a copy of the game's (`loose_from`), so the top archive is not packed for it; a texture
/// store, or an archive with no mount, goes whole to `g/`. A streamed resource (a model, a texture dictionary, a
/// .ztyp) is not read through a mount: it goes to `stream/<its file name>` as the game reads a loose resource (its
/// RSC8 header, then the entry), from the game's own entry, so no archive is packed for it. A file the mod already
/// has under `stream/` is checked as one and copied. Returns the paths written, relative to `out`.
pub fn pack_loose(ctx: &Ctx, game: &Path, src: &Path, out: &Path) -> Result<Vec<String>> {
    let mut w = Vec::new();
    let list = mod_files(src, &mut w)?;
    print_warnings(&Report { warnings: w, ..Report::default() });
    ensure!(!list.is_empty(), "{} holds no files", src.display());
    let work = out.join(".vicerpf-loose-work");
    let _ = std::fs::remove_dir_all(&work);
    let r = loose_from(ctx, game, &list, &work, out);
    let _ = std::fs::remove_dir_all(&work);
    r
}

fn loose_from(ctx: &Ctx, game: &Path, list: &[(String, PathBuf)], work: &Path, out: &Path) -> Result<Vec<String>> {
    let (streamed, list) = loose_streamed(ctx, game, list)?;
    let mut written: Vec<String> = Vec::new();
    for (rel, bytes) in streamed {
        let dest = out.join(&rel);
        std::fs::create_dir_all(dest.parent().unwrap())?;
        std::fs::write(&dest, bytes).with_context(|| format!("writing {}", dest.display()))?;
        written.push(rel);
    }
    if list.is_empty() {
        return Ok(written);
    }
    // a file inside an archive nested in a top one with a mount needs only that archive: it is copied out of the game
    // into a stand-in game folder at the same path and rebuilt there on its own, so the top archive (story000.rpf is
    // 20 GB) is neither rebuilt nor copied
    let (stand_in, alone_out) = (work.join("nested-src"), work.join("nested"));
    let (alone, whole): (Vec<_>, Vec<_>) = list.iter().cloned().partition(|f| nested_of(game, &f.0).is_some());
    let g = game.to_string_lossy().replace('\\', "/");
    for (rel, _) in &alone {
        let (top, nested) = nested_of(game, rel).unwrap();
        let at = stand_in.join(&top).join(&nested);
        if !at.is_file() {
            let (n, _) = ctx.open_unmapped(&format!("{g}/{top}/{nested}")).with_context(|| format!("{rel}: {top} holds no archive {nested}"))?;
            std::fs::create_dir_all(at.parent().unwrap())?;
            std::fs::write(&at, n.src.read_at(n.base, n.len as usize)?).with_context(|| format!("writing {}", at.display()))?;
        }
    }
    if !alone.is_empty() {
        pack_files(ctx, &stand_in, alone, &alone_out)?;
    }
    if !whole.is_empty() {
        pack_files(ctx, game, whole, work)?;
    }
    let list = &list[..];
    let mut put = |rel: String, bytes: &[u8]| -> Result<()> {
        if written.iter().any(|w| w.eq_ignore_ascii_case(&rel)) {
            return Ok(());
        }
        let dest = out.join(&rel);
        std::fs::create_dir_all(dest.parent().unwrap())?;
        std::fs::write(&dest, bytes).with_context(|| format!("writing {}", dest.display()))?;
        written.push(rel);
        Ok(())
    };
    for (rel, _) in list {
        if let Some((top, nested)) = nested_of(game, rel) {
            let built = alone_out.join(&top).join(&nested);
            put(format!("{}/{nested}", mount_of(&top).unwrap()), &std::fs::read(&built).with_context(|| format!("reading the packed {}", built.display()))?)?;
            continue;
        }
        let parts: Vec<&str> = rel.split('/').collect();
        let Some(k) = archive_parts(game, rel) else { continue };
        let top = parts[..k].join("/");
        let whole = |top: &str| std::fs::read(work.join(top)).with_context(|| format!("reading the packed {top}"));
        let Some(mount) = mount_of(&top).filter(|_| !is_store(&top)) else {
            put(format!("g/{top}"), &whole(&top)?)?;
            continue;
        };
        let inner = parts[k..].join("/");
        let tries = entries_of(&inner);
        let base = work.join(&top).to_string_lossy().replace('\\', "/");
        let (path, a, e) = tries
            .iter()
            .find_map(|c| match ctx.open_unmapped(&format!("{base}/{c}")) {
                Ok((a, Some(e))) => Some((c.clone(), a, e)),
                _ => None,
            })
            .with_context(|| format!("{rel}: no entry of {top} that it changes"))?;
        // through an archive nested in the top one: that archive whole is the loose file
        if let Some(at) = path.to_ascii_lowercase().find(".rpf/") {
            let nested = &path[..at + 4];
            let (n, _) = ctx.open_unmapped(&format!("{base}/{nested}"))?;
            put(format!("{mount}/{nested}"), &n.src.read_at(n.base, n.len as usize)?)?;
            continue;
        }
        put(format!("{mount}/{path}"), &a.read(&ctx.exe, &e)?)?;
    }
    // shortcut: a warning, not a fix; the loader's route for platform: archives needs a look in the running game (V39)
    for w in written.iter().filter(|w| w.to_ascii_lowercase().starts_with("platform/") && w.to_ascii_lowercase().ends_with(".rpf")) {
        eprintln!("warning: {w}: the game crashed at start in three launches when the mod loader served an archive loose through platform: (data.rpf's). Until that is fixed, pack changes to data.rpf without --loose (a rebuilt data.rpf under rpf\\)");
    }
    Ok(written)
}

/// For a file of the package inside an archive nested in a top archive with a mount (not a texture store): the top
/// archive and the nested one in it, as `loose_from` takes it out (the first archive below the top one; a file
/// deeper in goes into it). None for any other file, the nested archive itself among them.
fn nested_of(game: &Path, rel: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = rel.split('/').collect();
    let k = archive_parts(game, rel)?;
    let top = parts[..k].join("/");
    mount_of(&top).filter(|_| !is_store(&top))?;
    let j = (k..parts.len() - 1).find(|&j| parts[j].to_ascii_lowercase().ends_with(".rpf"))?;
    Some((top, parts[k..=j].join("/")))
}

/// The entries a mod's file may be for, the likeliest first: itself, itself less a converted form's or a patch's
/// suffix (x.zmt.xml, x.zdr.glb, x.zmt.patch.json), or one it is inside of (x.ztd/<texture>.png).
fn entries_of(inner: &str) -> Vec<String> {
    let mut tries = vec![inner.to_string()];
    tries.extend(crate::patch::stem(inner).or(inner.rsplit_once('.').map(|x| x.0)).map(str::to_string));
    let segs: Vec<&str> = inner.split('/').collect();
    tries.extend((1..segs.len()).rev().map(|j| segs[..j].join("/")));
    tries
}

type Streamed = (Vec<(String, Vec<u8>)>, Vec<(String, PathBuf)>);
/// The files of `list` that make loose streamed resources, as (`stream/<file name>`, the file's bytes), and the
/// rest of `list`. A resource's files are found in the game's own archives (a nested one in levels.rpf is read where
/// it is): the whole entry, its converted form (x.ztyp.xml, x.zdr.glb) or files inside it (x.ztd/<texture>.png).
fn loose_streamed(ctx: &Ctx, game: &Path, list: &[(String, PathBuf)]) -> Result<Streamed> {
    let (mut done, mut rest, mut errors) = (Vec::<(String, Vec<u8>)>::new(), Vec::new(), Vec::new());
    // the entry (its path in the package) -> its archive, the entry, and its files: (the part of it they are, file)
    type Files = Vec<(String, PathBuf)>;
    let mut by: BTreeMap<String, (Archive, crate::Entry, Files)> = BTreeMap::new();
    for (rel, file) in list {
        let parts: Vec<&str> = rel.split('/').collect();
        if parts.len() == 2 && parts[0].eq_ignore_ascii_case("stream") {
            let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
            match write::read_loose(&bytes) {
                Ok(_) => done.push((format!("stream/{}", parts[1]), bytes)),
                Err(e) => errors.push(format!("{rel}: {e:#} (vicerpf cat --loose writes one)")),
            }
            continue;
        }
        let Some(k) = archive_parts(game, rel) else {
            rest.push((rel.clone(), file.clone()));
            continue;
        };
        let (top, inner) = (parts[..k].join("/"), parts[k..].join("/"));
        let tries = entries_of(&inner);
        let base = game.join(&top).to_string_lossy().replace('\\', "/");
        let found = tries.iter().find_map(|c| match ctx.open_unmapped(&format!("{base}/{c}")) {
            Ok((a, Some(e))) => Some((c.clone(), a, e)),
            _ => None,
        });
        match found {
            // a text table is a resource the game reads through its language's archive, not a streamed one
            Some((path, a, e)) if e.virt > 0 && !path.to_ascii_lowercase().ends_with(".zldbmt") => {
                let part = if path == inner { String::new() } else if inner.len() > path.len() && inner.as_bytes()[path.len()] == b'.' { inner[path.len()..].to_string() } else { inner[path.len() + 1..].to_string() };
                by.entry(format!("{top}/{path}")).or_insert_with(|| (a, e, Vec::new())).2.push((part, file.clone()));
            }
            _ => rest.push((rel.clone(), file.clone())),
        }
    }
    for (path, (a, e, files)) in by {
        // the file name as the mod spells it (the name list may not have it): the loader goes by it
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let made = (|| -> Result<Vec<u8>> {
            let rsc = a.resource_location(&ctx.exe, &e)?;
            let (bytes, virt) = match files.iter().find(|f| f.0.is_empty()) {
                // the whole entry, decoded: a physical block keeps its length, so the virtual block's too,
                // unless it is a sized resource file (VRES), which says both
                Some((_, f)) => {
                    let bytes = std::fs::read(f).with_context(|| format!("reading {}", f.display()))?;
                    match sized(&bytes) {
                        Some((v, body)) => (body.to_vec(), Some(v)),
                        None => (bytes, None),
                    }
                }
                None => {
                    let bytes = unconvert::entry(&ctx.plugins, ctx.exe.platform, &a.read(&ctx.exe, &e)?, &name, e.virt, &files)?;
                    // a converted form keeps the physical block and may grow the virtual one, as `pack` writes it
                    let virt = (bytes.len() as u64).saturating_sub(e.size - e.virt);
                    if let Some(p) = unreadable(ctx.exe.platform, &bytes, &name, virt) {
                        bail!("as written, {p}");
                    }
                    (bytes, Some(virt))
                }
            };
            write::loose_resource(&rsc, &bytes, virt)
        })();
        match made {
            Ok(b) if done.iter().any(|d| d.0.eq_ignore_ascii_case(&format!("stream/{name}"))) => errors.push(format!("{path}: another file of the mod is stream/{name} already ({} bytes not written)", b.len())),
            Ok(b) => done.push((format!("stream/{name}"), b)),
            Err(err) => errors.push(format!("{path}: {err:#}")),
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok((done, rest))
}

/// The files by the archive on disk they go into (the longest leading path that is a file of the
/// package), the archive's path in the package without case (`COMMON.RPF` is `common.rpf`, as for the
/// game and the loader) -> (the archive, its path in the package as first spelled, [(path inside it, file)]).
type Plan = BTreeMap<String, (PathBuf, String, Vec<(Vec<String>, PathBuf)>)>;

/// The plan of `files`, and a warning for each file left out: one under no folder named as an archive
/// or store of the game (a readme.txt or Thumbs.db at the top of the mod folder).
fn plan(game: &Path, files: Vec<(String, PathBuf)>) -> (Plan, Vec<String>) {
    let mut by = Plan::new();
    let mut left = Vec::new();
    for (rel, file) in files {
        let parts: Vec<&str> = rel.split('/').collect();
        let Some(k) = archive_parts(game, &rel) else {
            left.push(format!("{}: not in a folder named as an archive or texture store of {}, so it is left out", file.display(), game.display()));
            continue;
        };
        let at = parts[..k].join("/");
        let slot = by.entry(at.to_ascii_lowercase()).or_insert_with(|| (game.join(&at), at, Vec::new()));
        slot.2.push((parts[k..].iter().map(|s| s.to_string()).collect(), file));
    }
    (by, left)
}

/// How many leading parts of `rel` (a path in the package, '/' between parts) name the archive or texture
/// store of the game it goes into; none for a file in no folder named as one (a readme.txt).
pub fn archive_parts(game: &Path, rel: &str) -> Option<usize> {
    let parts: Vec<&str> = rel.split('/').collect();
    (1..parts.len()).rev().find(|&k| game.join(parts[..k].join("/")).is_file())
}

/// Nothing to pack: no file goes into an archive or texture store of the game.
const NOTHING: &str = "none of the files is in a folder named as an archive or texture store of the game, so there is nothing to pack";

fn print_warnings(r: &Report) {
    for w in &r.warnings {
        eprintln!("warning: {w}");
    }
    for n in &r.notes {
        eprintln!("note: {n}");
    }
}

/// Rebuilds the archives `files` (path in the package, file) go into, under `out`; returns the paths
/// of the archives written, relative to `out`. Files of the same path are all used, in order: a later
/// one replaces an earlier one, or for converted forms is merged with it (unconvert.rs). Of a raw file
/// and converted edits of one entry, the later wins: edits after the raw file go on top of it, a raw
/// file after the edits replaces them.
pub fn pack_files(ctx: &Ctx, game: &Path, files: Vec<(String, PathBuf)>, out: &Path) -> Result<Vec<String>> {
    pack_files_with(ctx, game, files, out, false)
}

/// `pack_files`, new contents in stored chunks when `stored` (`Report::stored`).
pub fn pack_files_with(ctx: &Ctx, game: &Path, files: Vec<(String, PathBuf)>, out: &Path, stored: bool) -> Result<Vec<String>> {
    let written = commit(ctx, build(ctx, game, files, out, stored)?)?;
    for w in &written {
        let _ = std::fs::remove_file(aside(&out.join(w)));
    }
    Ok(written)
}

/// An archive or texture store written beside its place, `<dest>.partial`, and read back.
pub struct Built {
    /// its path in the package (and under the output folder)
    pub rel: String,
    tmp: PathBuf,
    dest: PathBuf,
    files: usize,
    /// written in place: its signature still holds
    pub signed: bool,
}

/// Every archive and store `files` go into, written beside its place under `out` and read back; on any
/// error none of them is left, and nothing in `out` has changed (`commit` puts them in place).
pub fn build(ctx: &Ctx, game: &Path, files: Vec<(String, PathBuf)>, out: &Path, stored: bool) -> Result<Vec<Built>> {
    let (plan, left) = plan(game, files);
    print_warnings(&Report { warnings: left, ..Report::default() });
    ensure!(!plan.is_empty(), NOTHING);
    let mut built: Vec<Built> = Vec::new();
    let r = (|| -> Result<()> {
        for (_, (archive, rel, files)) in plan {
            let dest = out.join(&rel);
            ensure!(dest.canonicalize().ok() != Some(archive.canonicalize()?), "{rel}: the output folder is the game's: rebuilt files go elsewhere (the mods folder's rpf)");
            std::fs::create_dir_all(dest.parent().unwrap())?;
            let mut r = Report { stored, ..Report::default() };
            let n = files.len();
            let tmp = PathBuf::from(format!("{}.partial", dest.display()));
            built.push(Built { rel: rel.clone(), tmp: tmp.clone(), dest, files: n, signed: false });
            if is_store(&rel) {
                store(&archive, &rel, files, Some(&tmp), &mut r)?;
                continue;
            }
            let a = Archive::open(&ctx.exe, &archive)?;
            let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?);
            let n = rebuild(ctx, &a, files, Some(&mut f), &mut r);
            print_warnings(&r);
            if n.is_ok() && !r.errors.is_empty() {
                bail!("{}", r.errors.join("\n"));
            }
            built.last_mut().unwrap().files = n?;
            // in place, and so is every archive in it that changed: a nested one rebuilt fails its own check
            built.last_mut().unwrap().signed = r.in_place.contains(&a.label) && !r.rebuilt;
            f.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            // as it is on disk: a map of an earlier file of this path would be read otherwise
            open_unmapped(ctx, &tmp).context("reading back the archive written")?;
        }
        Ok(())
    })();
    if let Err(e) = r {
        for b in &built {
            let _ = std::fs::remove_file(&b.tmp);
            // and the folders made for it, when empty (`out` too)
            let mut d = b.tmp.parent();
            while let Some(dir) = d.filter(|d| d.starts_with(out) && std::fs::remove_dir(d).is_ok()) {
                d = dir.parent();
            }
        }
        return Err(e);
    }
    Ok(built)
}

/// Where `commit` keeps the file `p` it replaces or removes until the change is kept.
pub fn aside(p: &Path) -> PathBuf {
    PathBuf::from(format!("{}.old", p.display()))
}

/// Undoes `commit` for `dest`: the file kept aside goes back, and a file that was not there before (`had`
/// false) is removed.
pub fn put_back(dest: &Path, had: bool) -> std::io::Result<()> {
    let a = aside(dest);
    if a.is_file() {
        crate::mods::patiently(|| std::fs::rename(&a, dest))
    } else if !had && dest.is_file() {
        crate::mods::patiently(|| std::fs::remove_file(dest))
    } else {
        Ok(())
    }
}

/// Puts what `build` wrote in place, all or none (the mod loader never sees half an archive, nor half a
/// change): a file it replaces is moved aside first (`aside`), and when one cannot be put in place those
/// before it are put back. Returns their paths relative to the output folder; the files kept aside are
/// left for the caller to delete once the change is kept.
pub fn commit(ctx: &Ctx, built: Vec<Built>) -> Result<Vec<String>> {
    let mut written = Vec::new();
    let mut done: Vec<(&Path, bool)> = Vec::new();
    for b in &built {
        let had = b.dest.is_file();
        let r = (|| {
            if had {
                crate::mods::patiently(|| std::fs::rename(&b.dest, aside(&b.dest)))?;
            }
            crate::mods::patiently(|| std::fs::rename(&b.tmp, &b.dest))
        })();
        if let Err(e) = r {
            // this one only when it was moved aside
            for (d, had) in done.iter().copied().chain([(b.dest.as_path(), true)]) {
                let _ = put_back(d, had);
            }
            for rest in &built {
                let _ = std::fs::remove_file(&rest.tmp);
            }
            return Err(e).with_context(|| format!("replacing {}", b.dest.display()));
        }
        done.push((&b.dest, had));
        if crate::quiet() {
        } else if ctx.json {
            println!("{}", serde_json::json!({ (if is_store(&b.rel) { "store" } else { "archive" }): b.rel, "written": b.dest, "files": b.files, "signed": b.signed }));
        } else {
            println!("{}: {} files -> {}{}", b.rel, b.files, b.dest.display(), if b.signed { " (in place: its signature still holds)" } else { "" });
        }
        written.push(b.rel.clone());
    }
    if let Some(b) = built.first() {
        let root = b.dest.ancestors().nth(b.rel.split('/').count()).unwrap_or(Path::new("."));
        signed_list(root, &[], &built).with_context(|| format!("writing {}", root.join(SIGNED).display()))?;
    }
    Ok(written)
}

/// The list of rebuilt files written in place, beside them: the mod loader leaves the game's signature check
/// on when every rebuilt file it finds is listed with its size and write time.
pub const SIGNED: &str = "vicerpf-signed.txt";

/// `root`'s list with `built` in it: each of them listed when written in place, else left out; `gone`
/// (taken away, no mod needs them) left out; the others' lines kept. A line is `<path>\t<size>\t<write time, FILETIME>`, the path as under `root`, lower case.
pub fn signed_list(root: &Path, gone: &[String], built: &[Built]) -> Result<()> {
    let p = root.join(SIGNED);
    let ours: Vec<String> = built.iter().map(|b| &b.rel).chain(gone).map(|r| r.to_ascii_lowercase()).collect();
    let mut lines: Vec<String> = std::fs::read_to_string(&p).unwrap_or_default().lines().filter(|l| l.split('\t').next().is_some_and(|r| !ours.contains(&r.to_string()))).map(String::from).collect();
    for b in built.iter().filter(|b| b.signed) {
        let m = std::fs::metadata(&b.dest)?;
        let unix = m.modified()?.duration_since(std::time::UNIX_EPOCH)?;
        let filetime = unix.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
        lines.push(format!("{}\t{}\t{filetime}", b.rel.to_ascii_lowercase(), m.len()));
    }
    lines.sort();
    if lines.is_empty() {
        let _ = std::fs::remove_file(&p);
        return Ok(());
    }
    std::fs::write(&p, lines.join("\n") + "\n")?;
    Ok(())
}

/// `vicerpf mod check`: every problem `mod pack` would meet, without writing (and a missing loader in
/// `mods`, the mods folder it is for, when given). Fails when there are errors.
pub fn check(ctx: &Ctx, game: &Path, src: &Path, mods: Option<&Path>) -> Result<()> {
    let (n, r) = check_report(ctx, game, src, mods)?;
    if ctx.json {
        println!("{}", serde_json::json!({ "files": n, "errors": r.errors, "warnings": r.warnings }));
    } else {
        print_warnings(&r);
        for e in &r.errors {
            eprintln!("error: {e}");
        }
        println!("{n} files: {} errors, {} warnings", r.errors.len(), r.warnings.len());
    }
    if !r.errors.is_empty() {
        std::process::exit(1);
    }
    Ok(())
}

/// `check`'s findings, said nowhere: how many files the mod has, and its errors, warnings and notes.
pub fn check_report(ctx: &Ctx, game: &Path, src: &Path, mods: Option<&Path>) -> Result<(usize, Report)> {
    // a zip: checked as the mod folder `mod install` finds in it
    if src.is_file() && src.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")) {
        let tmp = std::env::temp_dir().join(format!("vicerpf-check-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let r = crate::mods::unzip(src, &tmp).and_then(|_| check_report(ctx, game, &crate::mods::mod_in(&tmp)?, mods));
        let _ = std::fs::remove_dir_all(&tmp);
        return r.with_context(|| format!("checking {}", src.display()));
    }
    // another tool's package: checked as the mod folder `mod install` makes of it
    if crate::foreign::kind(src).is_some() {
        let tmp = std::env::temp_dir().join(format!("vicerpf-foreign-check-{}", std::process::id()));
        let r = crate::foreign::convert(ctx, game, src, &tmp).and_then(|d| check_report(ctx, game, &d, mods));
        let _ = std::fs::remove_dir_all(&tmp);
        return r;
    }
    let mut r = Report::default();
    let list = mod_files(src, &mut r.warnings)?;
    if list.is_empty() {
        bail!("{} holds no files", src.display());
    }
    if let Ok(m) = std::fs::read(src.join(crate::mods::MANIFEST)) {
        let m: serde_json::Value = serde_json::from_slice(&m).unwrap_or_default();
        let (want, have) = (m["build"].as_str().unwrap_or_default().to_string(), crate::mods::game_build(game)?);
        if want != have {
            r.warnings.push(format!("the manifest says game version {want:?}, the game is {have}"));
        }
    }
    if let Some(w) = mods.and_then(crate::mods::loader_missing) {
        r.warnings.push(w);
    }
    let n = list.len();
    let (p, left) = plan(game, list);
    r.warnings.extend(left);
    if p.is_empty() {
        r.errors.push(NOTHING.into());
    }
    for (_, (archive, rel, files)) in p {
        if is_store(&rel) {
            store(&archive, &rel, files, None, &mut r)?;
            continue;
        }
        let a = Archive::open(&ctx.exe, &archive)?;
        rebuild(ctx, &a, files, None, &mut r)?;
    }
    Ok((n, r))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `pack --loose`: a file of common.rpf comes out as common/<path>, and one inside credits.rpf (nested in
    /// data.rpf) as the whole credits.rpf under platform/, readable with the change in it (VICERPF_GAME_DIR).
    #[test]
    #[ignore]
    fn a_mod_packs_loose() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let tmp = std::env::temp_dir().join(format!("vicerpf-loose-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (src, out) = (tmp.join("mod"), tmp.join("out"));
        let version = "common.rpf/data/version.txt";
        let nested = "data.rpf/data/credits/credits.rpf/scroll_final/writing.zmt";
        let game = dir.to_string_lossy().replace('\\', "/");
        let (a, e) = ctx.open(&format!("{game}/{nested}")).unwrap();
        let mut zmt = a.read(&ctx.exe, &e.unwrap()).unwrap();
        let mid = zmt.len() / 2;
        zmt[mid] ^= 1;
        // a new label of a text table: the language's archive whole, not a streamed resource
        let label = "data.rpf/data/lang/german_final.rpf/idb_weapon.zldbmt.json";
        for (rel, bytes) in [(version, b"930.048.020-LOOSE".to_vec()), (nested, zmt.clone()), (label, b"{\"0xC00C2F64\": \"VH Test Egg\"}".to_vec())] {
            std::fs::create_dir_all(src.join(rel).parent().unwrap()).unwrap();
            std::fs::write(src.join(rel), bytes).unwrap();
        }
        let written = pack_loose(&ctx, &dir, &src, &out).unwrap();
        assert_eq!(written, ["common/data/version.txt", "platform/data/credits/credits.rpf", "platform/data/lang/german_final.rpf"]);
        assert_eq!(std::fs::read(out.join("common/data/version.txt")).unwrap(), b"930.048.020-LOOSE");
        let loose = out.join("platform/data/credits/credits.rpf").to_string_lossy().replace('\\', "/");
        let (a, e) = ctx.open(&format!("{loose}/scroll_final/writing.zmt")).unwrap();
        assert_eq!(a.read(&ctx.exe, &e.unwrap()).unwrap(), zmt);
        assert!(!out.join(".vicerpf-loose-work").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// `--loose` rebuilds on its own only an archive nested in a top one with a mount, for a file inside it: not for
    /// the nested archive itself, a file of the top archive, or an archive with no mount.
    #[test]
    fn only_a_file_inside_a_nested_archive_is_packed_alone() {
        let game = std::env::temp_dir().join(format!("vicerpf-nested-of-{}", std::process::id()));
        for f in ["data.rpf", "levels.rpf", "pack/story000/story000.rpf"] {
            std::fs::create_dir_all(game.join(f).parent().unwrap()).unwrap();
            std::fs::write(game.join(f), b"").unwrap();
        }
        let n = |rel: &str| nested_of(&game, rel);
        let pair = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(n("data.rpf/data/credits/credits.rpf/scroll_final/writing.zmt"), pair("data.rpf", "data/credits/credits.rpf"));
        assert_eq!(n("pack/story000/story000.rpf/data/itemdatabase/catalog_sp.rpf/catalog_sp.zmt.xml"), pair("pack/story000/story000.rpf", "data/itemdatabase/catalog_sp.rpf"));
        assert_eq!(n("data.rpf/a.rpf/b.rpf/c.zmt"), pair("data.rpf", "a.rpf"));
        assert_eq!(n("data.rpf/data/credits/credits.rpf"), None);
        assert_eq!(n("data.rpf/data/gameconfig.zmt.xml"), None);
        assert_eq!(n("levels.rpf/levels/x.rpf/y.ztyp.xml"), None);
        let _ = std::fs::remove_dir_all(&game);
    }

    /// A pack's archives go under the mount the game reads them through, which two can share; a pack with no
    /// known mount has none (its archive goes whole to `g/`).
    #[test]
    fn a_packs_archives_have_the_games_mounts() {
        assert_eq!(mount_of("pack/story000/story000.rpf"), Some("story000"));
        assert_eq!(mount_of("Pack/Story000/story000_script.rpf"), Some("story000"));
        assert_eq!(mount_of("pack/story000_bvh4/story000_bvh4.rpf"), Some("story000_bvh"));
        assert_eq!(mount_of("data.rpf"), Some("platform"));
        assert_eq!(mount_of("pack/story000_restofworld/story000_restofworld.rpf"), None);
    }

    /// A GTA V car's handling (`gta5 handling`) packs loose (VICERPF_GAME_DIR): each value reads back on the banshee,
    /// both axles' suspension too, and no other line of the file changes.
    #[test]
    #[ignore]
    fn a_gta5_handling_packs_loose() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let tmp = std::env::temp_dir().join(format!("vicerpf-handling-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let meta = "<CHandlingDataMgr><HandlingData><Item type=\"CHandlingData\"><handlingName>MYCAR</handlingName><fMass value=\"3210\" /><fDriveBiasFront value=\"0.77\" /><fSteeringLock value=\"20\" /><fInitialDriveMaxFlatVel value=\"90\" /><fSuspensionRaise value=\"0.0321\" /></Item></HandlingData></CHandlingDataMgr>";
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("handling.meta"), meta).unwrap();
        crate::gta5::print_handling(&tmp.join("handling.meta"), None, "banshee", &tmp.join("mod"), true).unwrap();
        assert_eq!(pack_loose(&ctx, &dir, &tmp.join("mod"), &tmp.join("out")).unwrap(), ["platform/data/vehiclehandling.zmt"]);
        let (a, e) = ctx.open(&format!("{}/data.rpf/data/vehiclehandling.zmt", dir.to_string_lossy().replace('\\', "/"))).unwrap();
        let xml = |b: &[u8]| crate::pso::to_xml(b, 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap();
        let old = xml(&a.read(&ctx.exe, &e.unwrap()).unwrap());
        let new = xml(&std::fs::read(tmp.join("out/platform/data/vehiclehandling.zmt")).unwrap());
        assert_eq!(old.lines().count(), new.lines().count());
        let changed: Vec<_> = old.lines().zip(new.lines()).filter(|(o, n)| o != n).map(|(_, n)| n.trim().to_string()).collect();
        assert_eq!(changed, ["<_0x23762435>3210</_0x23762435>", "<_0xB52D7A76>36.666668</_0xB52D7A76>", "<_0x72D22009>0.0321</_0x72D22009>", "<_0x72D22009>0.0321</_0x72D22009>", "<_0xD9CD734B>0.34906584</_0xD9CD734B>", "<_0xBD115D49>0.77</_0xBD115D49>"]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// `pack --loose` with streamed resources (VICERPF_GAME_DIR): a .ztyp's XML, inside an archive nested in levels.rpf,
    /// comes out as stream/<name> with the header the game's archive would give it and the entry read back from it;
    /// a file the mod has under stream/ is copied when it reads as a loose resource and refused when it doesn't.
    #[test]
    #[ignore]
    fn a_mod_packs_streamed_resources_loose() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let tmp = std::env::temp_dir().join(format!("vicerpf-stream-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (src, out) = (tmp.join("mod"), tmp.join("out"));
        let typ = "levels.rpf/levels/americas/props/level_design/am_ld_icons_metadata.rpf/am_ld_icons.ztyp";
        let game = dir.to_string_lossy().replace('\\', "/");
        let (a, e) = ctx.open(&format!("{game}/{typ}")).unwrap();
        let e = e.unwrap();
        let entry = a.read(&ctx.exe, &e).unwrap();
        let xml = crate::pso::to_xml(&entry, e.virt, &crate::psin::Dict(&|_| None)).unwrap().unwrap();
        let ours = write::loose_resource(&a.resource_location(&ctx.exe, &e).unwrap(), &entry, Some(e.virt)).unwrap();
        for (rel, bytes) in [(format!("{typ}.xml"), xml.into_bytes()), ("stream/vh_test.ztyp".to_string(), ours.clone())] {
            std::fs::create_dir_all(src.join(&rel).parent().unwrap()).unwrap();
            std::fs::write(src.join(&rel), bytes).unwrap();
        }
        let written = pack_loose(&ctx, &dir, &src, &out).unwrap();
        assert_eq!(written, ["stream/vh_test.ztyp", "stream/am_ld_icons.ztyp"]);
        let file = std::fs::read(out.join("stream/am_ld_icons.ztyp")).unwrap();
        assert_eq!(&file[..16], &ours[..16], "the header the game's archive gives it");
        assert_eq!(write::read_loose(&file).unwrap(), (e.virt, &entry[..]));
        assert_eq!(std::fs::read(out.join("stream/vh_test.ztyp")).unwrap(), ours);
        std::fs::write(src.join("stream/vh_test.ztyp"), &entry).unwrap();
        let err = format!("{:#}", pack_loose(&ctx, &dir, &src, &tmp.join("out2")).unwrap_err());
        assert!(err.contains("stream/vh_test.ztyp: not a loose resource"), "{err}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A texture of the same size and a flat colour goes into textures.rpf in place, through its nested
    /// ui_pausemenu.rpf: the copy is as long as the game's, and every signature in it still holds; the
    /// texture reads back as painted (VICERPF_GAME_DIR).
    #[test]
    #[ignore]
    fn a_same_size_texture_is_written_in_place() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let tmp = std::env::temp_dir().join(format!("vicerpf-inplace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let rel = "textures.rpf/textures/ui/ui_pausemenu.rpf/pausemenu_textures.ztd/index_map.png";
        let f = tmp.join("mod").join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let mut png = Vec::new();
        let mut e = png::Encoder::new(&mut png, 64, 64);
        e.set_color(png::ColorType::Rgba);
        e.write_header().unwrap().write_image_data(&[255, 0, 255, 255].repeat(64 * 64)).unwrap();
        std::fs::write(&f, &png).unwrap();
        let out = tmp.join("out");
        let built = build(&ctx, &dir, vec![(rel.to_string(), f)], &out, false).unwrap();
        assert!(built[0].signed, "written in place");
        let p = built[0].tmp.clone();
        assert_eq!(std::fs::metadata(&p).unwrap().len(), std::fs::metadata(dir.join("textures.rpf")).unwrap().len());
        let a = Archive::open(&ctx.exe, &p).unwrap();
        let mut stack = vec![a];
        let mut n = 0;
        while let Some(a) = stack.pop() {
            let (bad, notes) = vicerpf_core::verify::archive(&ctx.exe, &ctx.names, &a, None);
            assert!(bad.is_empty() && notes.is_empty(), "{}: {bad:?} {notes:?}", a.label);
            n += 1;
            for e in a.entries.iter().filter(|e| a.is_archive(e)) {
                stack.push(a.nested(&ctx.exe, e, &ctx.name(e)).unwrap());
            }
        }
        assert!(n > 1);
        let (inner, e) = ctx.open(&format!("{}/textures/ui/ui_pausemenu.rpf/pausemenu_textures.ztd", p.display())).unwrap();
        let e = e.unwrap();
        let d = inner.read(&ctx.exe, &e).unwrap();
        let t = crate::texture::dictionary(ctx.exe.platform, &d, e.virt as usize).unwrap().into_iter().find(|t| t.name == "index_map").unwrap();
        let png = crate::texture::png(&t, &crate::texture::level0(&t).unwrap()).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut px = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut px).unwrap();
        assert_eq!(&px[..4], [255, 0, 255, 255]);
        let _ = std::fs::remove_dir_all(tmp);
    }
    use crate::texttable::{self, tests::table};
    use std::sync::atomic::AtomicUsize;
    use vicerpf_core::{exe::Exe, hash, names::Names, rpf::{COL_HASH32, COL_LOC, COL_LOC_RSC, COL_NAME}};

    pub(crate) fn ctx() -> Ctx {
        Ctx { exe: Exe::empty(), names: Names::default(), failed: AtomicUsize::new(0), json: false, plugins: Vec::new() }
    }

    /// `path` an archive holding `entries` (name, type, contents), as the writer makes one.
    pub(crate) fn archive(ctx: &Ctx, path: &Path, cols: &[(u64, u16)], entries: Vec<(&str, Option<u8>, Vec<u8>)>) {
        let start = path.with_extension("start");
        write::empty_archive(&start, cols);
        let changes = entries.into_iter().map(|(n, ty, bytes)| write::Change { virt: None, name: hash::name64(n), hash32: None, ty, bytes, raw: ty == Some(0) }).collect();
        write::rebuild(&ctx.exe, &Archive::open(&ctx.exe, &start).unwrap(), changes, &mut std::fs::File::create(path).unwrap()).unwrap();
    }

    /// The errors `rebuild` finds in `bytes` given as the whole file for `entry` of `a`.
    fn raw_errors(ctx: &Ctx, a: &Archive, entry: &str, bytes: &[u8], dir: &Path) -> Vec<String> {
        let file = dir.join("given");
        std::fs::write(&file, bytes).unwrap();
        let mut r = Report::default();
        rebuild(ctx, a, vec![(vec![entry.to_string()], file)], None, &mut r).unwrap();
        r.errors
    }

    /// A file for a nested archive must be an archive whose table of contents holds, as `verify`
    /// checks it: a cut-off one is refused, the archive as it was is not.
    #[test]
    fn a_cut_off_archive_for_a_nested_one_is_refused() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-cut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cols = [(COL_LOC, 24), (COL_NAME, 8)];
        archive(&ctx, &dir.join("inner.rpf"), &cols, vec![("hello.txt", None, vec![7; 0x3000])]);
        let inner = std::fs::read(dir.join("inner.rpf")).unwrap();
        archive(&ctx, &dir.join("outer.rpf"), &cols, vec![("inner.rpf", Some(0), inner.clone())]);
        let a = Archive::open(&ctx.exe, &dir.join("outer.rpf")).unwrap();
        assert_eq!(raw_errors(&ctx, &a, "inner.rpf", &inner, &dir), Vec::<String>::new());
        let cut = raw_errors(&ctx, &a, "inner.rpf", &inner[..inner.len() - 16], &dir);
        assert!(cut.len() == 1 && cut[0].starts_with("outer.rpf/inner.rpf: ") && cut[0].contains("past the archive"), "{cut:?}");
        let toc = raw_errors(&ctx, &a, "inner.rpf", &inner[..0x40], &dir);
        assert!(toc.len() == 1 && toc[0].contains("reading the TOC"), "{toc:?}");
        // cut through several entries: one line says so, not one per entry
        archive(&ctx, &dir.join("inner3.rpf"), &cols, (0..3).map(|i| (["a", "b", "c"][i], None, vec![i as u8; 0x3000])).collect());
        let inner3 = std::fs::read(dir.join("inner3.rpf")).unwrap();
        archive(&ctx, &dir.join("outer3.rpf"), &cols, vec![("inner.rpf", Some(0), inner3.clone())]);
        let a3 = Archive::open(&ctx.exe, &dir.join("outer3.rpf")).unwrap();
        let cut = raw_errors(&ctx, &a3, "inner.rpf", &inner3[..inner3.len() - 0x5000], &dir);
        assert!(cut.len() == 1 && cut[0].contains("the file is cut short: 2 of its entries end past its end"), "{cut:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A link in a mod folder is not followed: the files of the folder it names are not the mod's.
    #[cfg(unix)]
    #[test]
    fn a_link_in_a_mod_folder_is_not_followed() {
        let dir = std::env::temp_dir().join(format!("vicerpf-link-{}", std::process::id()));
        let (src, outside) = (dir.join("src"), dir.join("outside"));
        std::fs::create_dir_all(src.join("common.rpf")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(src.join("common.rpf/a.txt"), b"a").unwrap();
        std::fs::write(outside.join("secret.txt"), b"s").unwrap();
        std::os::unix::fs::symlink(&outside, src.join("common.rpf/linked")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.txt"), src.join("common.rpf/b.txt")).unwrap();
        assert_eq!(files(&src).unwrap().into_iter().map(|f| f.0).collect::<Vec<_>>(), ["common.rpf/a.txt"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file at the top of the mod folder (readme.txt) is left out with a warning, not a failure; a file
    /// the manifest does not list is left out with a warning too; a converted form of another kind than
    /// the entry's (a .png for a text table) is refused, naming the form the entry takes.
    #[test]
    fn loose_files_are_left_out_and_wrong_forms_named() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-forms-{}", std::process::id()));
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lang", None, table())]);
        let src = dir.join("src");
        std::fs::create_dir_all(src.join("x.rpf")).unwrap();
        std::fs::write(src.join("readme.txt"), b"hi").unwrap();
        std::fs::write(src.join("x.rpf").join("lang.json"), br#"{"0x7C407083": "Edit"}"#).unwrap();
        let (p, left) = plan(&game, files(&src).unwrap());
        assert_eq!(p.keys().collect::<Vec<_>>(), ["x.rpf"]);
        assert!(left.len() == 1 && left[0].contains("readme.txt") && left[0].contains("left out"), "{left:?}");
        pack(&ctx, &game, &src, &dir.join("out")).unwrap();
        // the manifest's list is the mod's
        std::fs::write(src.join(crate::mods::MANIFEST), br#"{"name": "m", "files": ["x.rpf/lang.json"]}"#).unwrap();
        let mut w = Vec::new();
        assert_eq!(mod_files(&src, &mut w).unwrap().len(), 1);
        assert!(w.len() == 1 && w[0].contains("readme.txt") && w[0].contains("not in the files of"), "{w:?}");
        // a .png for a text table
        let png = dir.join("lang.png");
        std::fs::write(&png, b"\x89PNG").unwrap();
        let a = Archive::open(&ctx.exe, &game.join("x.rpf")).unwrap();
        let mut r = Report::default();
        rebuild(&ctx, &a, vec![(vec!["lang.png".into()], png)], None, &mut r).unwrap();
        let lang = format!("{:016x}", vicerpf_core::hash::name64("lang"));
        assert!(r.errors.len() == 1 && r.errors[0].ends_with(&format!("{lang} takes {lang}.json")), "{:?}", r.errors);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A raw replacement is checked as what the entry is: a PSO resource that is not a text table is
    /// "a PSO resource" whose data must read, not "a text table" of no texts, and a text table given
    /// for it is another kind.
    #[test]
    fn a_pso_resource_is_checked_as_one() {
        let pf = Exe::empty().platform;
        let (d, virt) = crate::pso::resource::tests::resource(&[(0xB2, 4, &[(0x61, 0, 21, 0, 0)])], (0xE1, &[]), &[(0xB2, 7u32.to_le_bytes().to_vec())], 1);
        assert_eq!((kind(&d), kind(&table())), (Some("a PSO resource"), Some("a text table")));
        let c = contents(pf, &d, "x.zmt", virt, false).unwrap();
        assert_eq!((c.0, c.1, c.2.unwrap()), ("a PSO resource", "documents", 1));
        assert_eq!((taken(pf, &d, "x.zmt", virt), taken(pf, &table(), "t", 0)), ("x.zmt.xml".to_string(), "t.json".to_string()));
        let mut bad = d.clone();
        bad[0x40..].fill(0xFF);
        assert_eq!(kind(&bad), Some("a PSO resource"));
        assert!(contents(pf, &bad, "x.zmt", virt, false).unwrap().2.is_err());
        // what verify --deep says of an entry: nothing when it reads, why when it does not
        assert_eq!((unreadable(pf, &d, "x.zmt", virt), unreadable(pf, &table(), "t", 0), unreadable(pf, b"text", "x.txt", 0)), (None, None, None));
        assert!(unreadable(pf, &bad, "x.zmt", virt).is_some_and(|p| p.starts_with("a PSO resource that does not read: ")));
        assert!(unreadable(pf, b"ADAT\x01\x00\x00\xFF", "x.awc", 0).is_some_and(|p| p.starts_with("an AWC file that does not read: ")));
    }

    /// A sized resource file (VicePeds' VRES) gives its virtual size and blocks when its header and its
    /// length agree, and nothing otherwise.
    #[test]
    fn a_sized_resource_file_says_where_its_virtual_block_ends() {
        let file = |v: u32, p: u32, body: usize| {
            let mut b = b"VRES".to_vec();
            for w in [1, v, p] {
                b.extend_from_slice(&w.to_le_bytes());
            }
            b.extend(std::iter::repeat(7u8).take(body));
            b
        };
        let good = file(0x40, 0x30, 0x70);
        assert_eq!(sized(&good), Some((0x40, &good[16..])));
        assert_eq!(sized(&file(0x40, 0x30, 0x60)), None); // a length that does not agree
        let mut v2 = good.clone();
        v2[4] = 2;
        assert_eq!(sized(&v2), None); // an unknown version
        assert_eq!(sized(b"VRES"), None);
        assert_eq!(sized(&[0u8; 0x80]), None); // a resource as `cat` writes it
    }

    /// A whole file for an entry that `convert` reads must read as the same format: a text table's
    /// header with garbage or zeros behind it is refused, the table itself is not.
    #[test]
    fn a_whole_file_must_read_as_the_entrys_format() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-garbage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        archive(&ctx, &dir.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lang", None, table())]);
        let a = Archive::open(&ctx.exe, &dir.join("x.rpf")).unwrap();
        assert_eq!(raw_errors(&ctx, &a, "lang", &table(), &dir), Vec::<String>::new());
        for fill in [0xFF, 0] {
            let mut bad = table();
            bad[0x60..].fill(fill);
            let errors = raw_errors(&ctx, &a, "lang", &bad, &dir);
            assert!(errors.len() == 1 && errors[0].contains("the entry is a text table (texts: 1); the file does not read as one"), "{errors:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A raw file and converted edits of one entry follow the mod order: edits after the raw file go on
    /// top of it, a raw file after the edits replaces them.
    #[test]
    fn a_raw_file_and_edits_of_one_entry_follow_the_mod_order() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-order-{}", std::process::id()));
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lang", None, table())]);
        let mut raw = table();
        raw[0xF0] = 0xAA; // a byte of the raw file that the game's table does not have
        let (raw_f, edit_f) = (dir.join("lang"), dir.join("lang.json"));
        std::fs::write(&raw_f, &raw).unwrap();
        std::fs::write(&edit_f, br#"{"0x7C407083": "Edit"}"#).unwrap();
        let packed = |files: Vec<(String, PathBuf)>, name: &str| {
            let out = dir.join(name);
            pack_files(&ctx, &game, files, &out).unwrap();
            let a = Archive::open(&ctx.exe, &out.join("x.rpf")).unwrap();
            a.read(&ctx.exe, &a.entries[0]).unwrap()
        };
        let (r, e) = (("x.rpf/lang".to_string(), raw_f), ("x.rpf/lang.json".to_string(), edit_f));
        let text = |d: &[u8]| texttable::entries(d).unwrap().unwrap()[0].1.clone();
        let on_top = packed(vec![r.clone(), e.clone()], "a");
        assert_eq!((on_top[0xF0], text(&on_top)), (0xAA, "Edit".to_string()));
        let replaced = packed(vec![e, r], "b");
        assert_eq!((replaced, text(&raw)), (raw, "Cash".to_string()));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file for no entry is added under the name of its path; RBF0 XML is added as the RBF0 file it
    /// describes, named without `.xml`, and any other file as it is.
    #[test]
    fn an_added_rbf0_xml_is_added_as_the_file_it_describes() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-addxml-{}", std::process::id()));
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lang", None, table())]);
        let xml = "<?xml version=\"1.0\"?>\n<rbf version=\"1\">\n  <Root>\n    <ID>app_new</ID>\n  </Root>\n</rbf>\n";
        let (xf, other) = (dir.join("new.xml"), dir.join("note.xml"));
        std::fs::write(&xf, xml).unwrap();
        std::fs::write(&other, "<note/>").unwrap();
        let out = dir.join("out");
        pack_files(&ctx, &game, vec![("x.rpf/ui/new.xml".into(), xf), ("x.rpf/ui/note.xml".into(), other)], &out).unwrap();
        let a = Archive::open(&ctx.exe, &out.join("x.rpf")).unwrap();
        let get = |n: &str| a.entries.iter().find(|e| e.name == hash::name64(n)).map(|e| a.read(&ctx.exe, e).unwrap());
        let added = get("ui/new").expect("added as ui/new");
        assert!(added.starts_with(crate::rbf::MAGIC) && crate::rbf::to_xml(&added).unwrap().contains("<ID>app_new</ID>"));
        assert!(get("ui/new.xml").is_none());
        assert_eq!(get("ui/note.xml").unwrap(), b"<note/>");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An added `<name>.zmt.xml` is the zmt `<name>` (name64, type, joaat); `<16 hex digits>.zmt.xml` is
    /// the zmt of that hash, with no 32-bit hash; a name with non-ASCII letters is added; a `.xml` that is
    /// not UTF-8, or an `<rbf>` that does not read, is refused.
    #[test]
    fn an_added_file_is_named_as_its_path_says() {
        let mut exts = vec![""; 12];
        exts[11] = "zmt";
        let ctx = Ctx { exe: Exe::with_exts(&exts), ..ctx() };
        let dir = std::env::temp_dir().join(format!("vicerpf-addname-{}", std::process::id()));
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8), (COL_HASH32, 4)], vec![("lang", None, table())]);
        let xml = "<rbf version=\"1\"><Root><ID>app_new</ID></Root></rbf>";
        let file = |n: &str, b: &[u8]| {
            std::fs::write(dir.join(n), b).unwrap();
            dir.join(n)
        };
        let out = dir.join("out");
        let added = vec![("x.rpf/ui/new2.zmt.xml".into(), file("a", xml.as_bytes())), ("x.rpf/4f3db8e29dfc7de2.zmt.xml".into(), file("b", xml.as_bytes())), ("x.rpf/ui/über".into(), file("c", b"u"))];
        pack_files(&ctx, &game, added, &out).unwrap();
        let a = Archive::open(&ctx.exe, &out.join("x.rpf")).unwrap();
        let get = |name: u64| a.entries.iter().find(|e| e.name == name).map(|e| (e.ty, e.hash32, a.read(&ctx.exe, e).unwrap()));
        let (ty, h32, d) = get(hash::name64("ui/new2")).expect("added as ui/new2");
        assert_eq!((ty, h32, d.starts_with(crate::rbf::MAGIC)), (Some(11), Some(hash::joaat("ui/new2")), true));
        let (ty, h32, d) = get(0x4f3db8e29dfc7de2).expect("added as its hash");
        assert_eq!((ty, h32, d.starts_with(crate::rbf::MAGIC)), (Some(11), None, true));
        assert_eq!(get(hash::name64("ui/über")).map(|x| x.2), Some(b"u".to_vec()));
        let errors = |rel: &str, b: &[u8]| {
            let mut r = Report::default();
            rebuild(&ctx, &a, vec![(rel.split('/').map(String::from).collect(), file("d", b))], None, &mut r).unwrap();
            r.errors
        };
        let utf16: Vec<u8> = b"\xFF\xFE".iter().copied().chain(xml.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let e = errors("ui/new3.zmt.xml", &utf16);
        assert!(e.len() == 1 && e[0].starts_with("x.rpf/ui/new3.zmt.xml: ") && e[0].ends_with("is UTF-16 (Unicode): save it as UTF-8"), "{e:?}");
        let e = errors("ui/bad.zmt.xml", b"<rbf version=\"2\"><Root/></rbf>");
        assert!(e.len() == 1 && e[0].starts_with("x.rpf/ui/bad.zmt.xml: <rbf version=\"2\">"), "{e:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A whole file for an archive and files inside that archive cannot be put together: the second would
    /// silently replace the first.
    #[test]
    fn a_whole_archive_and_files_inside_it_are_refused() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-rawnest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (inner, file) = (dir.join("inner.rpf"), dir.join("hello.txt"));
        write::empty_archive(&inner, &[(COL_LOC, 24), (COL_NAME, 8)]);
        std::fs::write(&file, b"hi").unwrap();
        let bytes = std::fs::read(&inner).unwrap();
        archive(&ctx, &dir.join("outer.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("inner.rpf", Some(0), bytes)]);
        let a = Archive::open(&ctx.exe, &dir.join("outer.rpf")).unwrap();
        let files = vec![(vec!["inner.rpf".to_string()], inner), (vec!["inner.rpf".to_string(), "hello.txt".to_string()], file)];
        let mut r = Report::default();
        rebuild(&ctx, &a, files, None, &mut r).unwrap();
        assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
        assert!(r.errors[0].starts_with("outer.rpf/inner.rpf: a whole file for an archive"), "{:?}", r.errors);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A texture added to a store is told by a warning, in check and pack; check reports what the store's
    /// writer refuses (here a virtual space past 8 GiB).
    #[test]
    fn an_added_texture_is_warned_and_check_reports_the_store_limits() {
        let dir = std::env::temp_dir().join(format!("vicerpf-storeadd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("s.ttpf");
        let mut bytes = ttpf::tests::store(&src);
        let png = dir.join("a.png");
        std::fs::write(&png, ttpf::tests::flat_png(64, [255, 0, 255, 255])).unwrap();
        let files = || vec![(vec!["my_sign.png".to_string()], png.clone())];
        let warned = |r: &Report| r.warnings.len() == 1 && r.warnings[0].starts_with("data/ttdb/s.ttpf/my_sign.png: no such texture, so it is added as ");
        let mut r = Report::default();
        store(&src, "data/ttdb/s.ttpf", files(), None, &mut r).unwrap();
        assert!(r.errors.is_empty() && warned(&r), "{:?} {:?}", r.errors, r.warnings);
        let mut r = Report::default();
        store(&src, "data/ttdb/s.ttpf", files(), Some(&dir.join("out.ttpf")), &mut r).unwrap();
        assert!(r.errors.is_empty() && warned(&r), "{:?} {:?}", r.errors, r.warnings);
        // the end word's virtual start just under 8 GiB: one more page passes it
        let w = u64::from_le_bytes(bytes[0x30..0x38].try_into().unwrap());
        bytes[0x30..0x38].copy_from_slice(&((w & !0x000F_FFFF_C000_0000) | 0x1F_FFFF << 30).to_le_bytes());
        std::fs::write(&src, &bytes).unwrap();
        let mut r = Report::default();
        store(&src, "data/ttdb/s.ttpf", files(), None, &mut r).unwrap();
        assert!(r.errors.len() == 1 && r.errors[0].starts_with("data/ttdb/s.ttpf: ") && r.errors[0].contains("8 GiB"), "{:?}", r.errors);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `check` reports what the writer refuses, in a nested archive too, against the file that causes it.
    #[test]
    fn check_reports_what_the_writer_refuses_in_nested_archives() {
        let mut ctx = ctx();
        ctx.names.add("inner.rpf");
        let dir = std::env::temp_dir().join(format!("vicerpf-nested-{}", std::process::id()));
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        // an archive with only resource locations takes no added file
        write::empty_archive(&dir.join("inner.rpf"), &[(COL_NAME, 8), (COL_LOC_RSC, 20)]);
        let inner = std::fs::read(dir.join("inner.rpf")).unwrap();
        archive(&ctx, &game.join("outer.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("inner.rpf", Some(0), inner)]);
        let file = dir.join("hello.txt");
        std::fs::write(&file, b"hi").unwrap();
        let a = Archive::open(&ctx.exe, &game.join("outer.rpf")).unwrap();
        let files = vec![(vec!["inner.rpf".to_string(), "hello.txt".to_string()], file.clone())];
        let mut r = Report::default();
        rebuild(&ctx, &a, files, None, &mut r).unwrap();
        assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
        assert!(r.errors[0].starts_with("outer.rpf/inner.rpf/hello.txt: ") && r.errors[0].contains("only resource locations"), "{:?}", r.errors);
        // and pack refuses it the same way
        let err = pack_files(&ctx, &game, vec![("outer.rpf/inner.rpf/hello.txt".into(), file.clone())], &dir.join("out")).unwrap_err();
        assert!(format!("{err:#}").contains("only resource locations"), "{err:#}");
        // an archive the writer refuses whatever the change is is named itself, once
        write::empty_archive(&dir.join("noname.rpf"), &[(COL_LOC, 24)]);
        let a = Archive::open(&ctx.exe, &dir.join("noname.rpf")).unwrap();
        let files = vec![(vec!["a".to_string()], file.clone()), (vec!["b".to_string()], file)];
        let mut r = Report::default();
        rebuild(&ctx, &a, files, None, &mut r).unwrap();
        assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
        assert!(r.errors[0].starts_with("noname.rpf: ") && r.errors[0].contains("no name column"), "{:?}", r.errors);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// With VICERPF_GAME_DIR: a text table added to a language archive (a resource with no physical block, as all
    /// its tables are) is written with the location of one of its own, and reads back as the bytes given.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn a_text_table_is_added_to_a_language_archive() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (a, e) = ctx.open(&format!("{}/data.rpf/data/lang/american_final.rpf/idb_weapon.zldbmt", dir.display())).unwrap();
        let table = a.read(&ctx.exe, &e.unwrap()).unwrap();
        let tmp = std::env::temp_dir().join(format!("vicerpf-addtable-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let f = tmp.join("t.zldbmt");
        std::fs::write(&f, &table).unwrap();
        pack_files(&ctx, &dir, vec![("data.rpf/data/lang/american_final.rpf/vicerpf_test.zldbmt".into(), f)], &tmp.join("out")).unwrap();
        let mut ctx = ctx;
        ctx.names.add("data/lang/american_final.rpf/vicerpf_test.zldbmt");
        ctx.names.add("vicerpf_test.zldbmt");
        let (b, e) = ctx.open(&format!("{}/data.rpf/data/lang/american_final.rpf/vicerpf_test.zldbmt", tmp.join("out").display())).unwrap();
        let e = e.expect("the added table is in the archive");
        assert_eq!((b.read(&ctx.exe, &e).unwrap(), e.hash32), (table, Some(vicerpf_core::hash::joaat("vicerpf_test"))));
        let _ = std::fs::remove_dir_all(tmp);
    }
}
