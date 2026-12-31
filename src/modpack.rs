//! `vicerpf mod pack`: loose files laid out like the package (`common.rpf/data/version.txt`,
//! `data.rpf/data/credits/credits.rpf/scroll_final/writing.zmt`) into rebuilt archives, for the mod
//! loader (vicerpf_mods.dll, github.com/0x000NULL/vicerpf-modloader) to give the game in place of its own. Each archive is rebuilt once, with
//! every file meant for it and for the archives nested in it. `vicerpf mod check` does the same work
//! without writing the archives (the writer's own checks run, `write::check`), and lists every problem
//! instead of stopping at the first. A texture store (`data/ttdb/**/*.ttpf`, a loose file) is written
//! again the same way, from `<store>.ttpf/<texture>.png` or `.dds` (src/ttpf.rs).

use crate::{mods::own, texttable, ttpf, unconvert, Ctx};
use anyhow::{anyhow, bail, ensure, Context, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use vicerpf_core::{platform::Platform, rpf::{self, Archive}, write};

/// The end of the name of a file that is still being written into a work folder: it is no file of the mod yet.
pub const PART: &str = ".vicerpf-part";

/// The files under `dir`, by their path relative to it (with '/').
pub fn files(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let (out, links) = files_and_links(dir)?;
    for p in links {
        eprintln!("warning: {}: a link, not followed, so it is left out", p.display());
    }
    Ok(out)
}

/// `files`, and the links and junctions under `dir`, which are not followed.
pub(crate) fn files_and_links(dir: &Path) -> Result<(Vec<(String, PathBuf)>, Vec<PathBuf>)> {
    let (mut out, mut links) = (Vec::new(), Vec::new());
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for f in std::fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))? {
            let f = f?;
            let p = f.path();
            // a junction or link in a mod or work folder would bring in files from outside it
            if f.file_type()?.is_symlink() {
                links.push(p);
            } else if p.is_dir() {
                stack.push(p);
            } else if !f.file_name().to_string_lossy().ends_with(PART) {
                out.push((p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"), p));
            }
        }
    }
    out.sort();
    Ok((out, links))
}

/// The files of the mod folder `src` that `mod check`, `pack` and `install` take: the ones its manifest
/// lists when it has one (a file there that the manifest does not name is left out, said in a warning),
/// else every file but the manifest. A path that is not plain (`mods::plain`) is an error: what is written
/// for it goes by that path below the output folder.
pub fn mod_files(src: &Path, warnings: &mut Vec<String>) -> Result<Vec<(String, PathBuf)>> {
    let all: Vec<_> = files(src)?.into_iter().filter(|f| f.0 != crate::mods::MANIFEST).collect();
    let path = src.join(crate::mods::MANIFEST);
    crate::mods::own_file(&path)?;
    if !path.is_file() {
        return all_plain(all);
    }
    let m = crate::mods::manifest_json(src)?;
    let listed: Vec<&str> = m["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).collect();
    let (kept, left): (Vec<_>, Vec<_>) = all.into_iter().partition(|f| listed.iter().any(|l| l.eq_ignore_ascii_case(&f.0)));
    warnings.extend(left.into_iter().map(|f| format!("{}: not in the files of {}, so it is left out (add it there, or run `mod init` again)", f.0, crate::mods::MANIFEST)));
    all_plain(kept)
}

fn all_plain(files: Vec<(String, PathBuf)>) -> Result<Vec<(String, PathBuf)>> {
    if let Some((_, p)) = files.iter().find(|f| !crate::mods::plain(&f.0)) {
        bail!("{}: rename it, or take it out of the mod: a mod's files and folders have plain names (no '\\', ':', '*', '?', '\"', '<', '>' or '|', no control character such as a line break, no '.' or '..', no name ending in '.' or a space, no device name such as CON)", shown(p));
    }
    Ok(files)
}

/// `p` with its control characters spelled out (`Icon\r`), which a console does not show.
fn shown(p: &Path) -> String {
    p.display().to_string().chars().map(|c| if c.is_control() { c.escape_debug().to_string() } else { c.to_string() }).collect()
}

/// The output folder `out` of a mod: an error when it is in the mod folder `src`, or `src` is in it, and a
/// link or junction in the mod folder is on the way to it or anywhere under it. A link outside the mod folder
/// is followed. Each part of the path is looked at in turn, as the system would take it, so the folder is found
/// by whatever path leads to it.
pub(crate) fn check_out(src: &Path, out: &Path) -> Result<()> {
    use std::path::Component;
    let refuse = |link: &Path| anyhow!("{}: a link or junction in the mod folder, where the output goes: choose another --out, or delete that link", shown(link));
    let mut path = std::path::absolute(out)?;
    let mut done = PathBuf::new();
    for hops in 0.. {
        ensure!(hops < 64, "{}: too many links on the way", out.display());
        done.clear();
        let mut next = None;
        let mut parts = path.components();
        while let Some(part) = parts.next() {
            match part {
                Component::CurDir => {}
                Component::ParentDir => {
                    done.pop();
                }
                Component::Normal(name) if done.join(name).is_symlink() => {
                    let link = done.join(name);
                    if crate::mods::under(&done, src)? {
                        return Err(refuse(&link));
                    }
                    let to = std::fs::read_link(&link).with_context(|| format!("reading {}", link.display()))?;
                    next = Some(done.join(to).join(parts.as_path()));
                    break;
                }
                part => done.push(part),
            }
        }
        match next {
            Some(p) => path = p,
            None => break,
        }
    }
    if !done.is_dir() {
        return Ok(());
    }
    let links = if crate::mods::under(&done, src)? {
        files_and_links(&done)?.1
    } else if crate::mods::under(src, &done)? {
        files_and_links(src)?.1
    } else {
        Vec::new()
    };
    links.first().map_or(Ok(()), |l| Err(refuse(l)))
}

/// A file's bytes, the file opened for each read: `Archive::open` keeps its file open for the life of the
/// archive, and one this process writes again (`mod live`, the window, a second build of one path) must be
/// read as it is now.
pub struct Unmapped(pub PathBuf);

impl vicerpf_core::rpf::Source for Unmapped {
    fn read_at(&self, off: u64, len: usize) -> Result<Vec<u8>> {
        use std::io::{Read, Seek};
        let mut f = std::fs::File::open(&self.0).with_context(|| format!("opening {}", self.0.display()))?;
        let past = || format!("0x{off:X}+0x{len:X} is past the end of {}", self.0.display());
        // before there is room for that many bytes
        ensure!(off.checked_add(len as u64).is_some_and(|end| f.metadata().is_ok_and(|m| end <= m.len())), past());
        f.seek(std::io::SeekFrom::Start(off))?;
        let mut b = vec![0; len];
        f.read_exact(&mut b).with_context(past)?;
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
    /// the audio bank table of the archive being written, when it has one, for the banks inside it
    table: Option<Vec<u8>>,
    /// an archive was rebuilt, not written in place (a nested one too): its signature no longer holds
    rebuilt: bool,
    /// the manifest of the mod that was checked, when it could be read
    about: Option<serde_json::Value>,
    /// the mod folders that the files come from (`folders`): a mod's whole file for an entry goes before its own edits of it
    folders: Vec<PathBuf>,
    /// entries that no mod file gives, for the next archive `rebuild` writes (the copies `Small` tells of)
    add: Vec<(String, write::Change)>,
    /// the next archive `rebuild` writes is `CHANGES`, and its lists are to name these copies
    point: Small,
    /// what the entries of `add` are copies of
    copies: Small,
    /// every file an install would write, or why that can't be told (`mods::writes`). None: nobody asked
    pub writes: Option<Result<Vec<crate::mods::writes::Written>, String>>,
}

/// The folders that `files` (path in the mod, file) are in, each once.
fn folders(files: &[(String, PathBuf)]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for (rel, file) in files.iter().filter(|(rel, file)| file.ends_with(rel)) {
        if let Some(d) = file.ancestors().nth(Path::new(rel).components().count()).filter(|d| out.last().map(PathBuf::as_path) != Some(*d)) {
            out.push(d.to_path_buf());
        }
    }
    out.sort();
    out.dedup();
    out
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
        _ if name.ends_with(&pf.ext("cd")) && virt > 0 => ("a clip", "animations", d.get(..v).context("shorter than its virtual block").and_then(|d| crate::animdict::count(d, &crate::animdict::of_clip(d)?))),
        _ if name.ends_with(&pf.ext("ad")) && virt > 0 => ("an animation dictionary", "animations", d.get(..v).context("shorter than its virtual block").and_then(|d| crate::animdict::count(d, &[crate::animdict::read(d, 0)?]))),
        _ if name.ends_with(&pf.ext("fd")) && virt > 0 => ("a frame filter file", "filters", d.get(..v).context("shorter than its virtual block").and_then(crate::framefilter::count)),
        _ if name.ends_with(&pf.ext("cg")) && virt > 0 => ("a compute graph", "commands", d.get(..v).context("shorter than its virtual block").and_then(crate::graph::read).map(|g| g.commands.len())),
        _ if name.ends_with(&pf.ext("cgc")) && virt > 0 => ("the constants of a compute graph", "bytes", crate::graph::constants(d, v).map(|c| c.1.len())),
        _ if name.ends_with(&pf.ext("cps")) && virt > 0 => ("a compute scheme", "values", d.get(..v).context("shorter than its virtual block").and_then(crate::graph::scheme_count)),
        _ if name.ends_with(&pf.ext("jd")) && virt > 0 => ("a joint limit file", "sets", d.get(..v).context("shorter than its virtual block").and_then(crate::jointlimit::count)),
        _ if name.ends_with(&pf.ext("nv")) && virt > 0 => ("a navmesh", "polygons", crate::navmesh::read(d, v).map(|n| n.polygons.len())),
        _ if crate::tables::contents(d).is_some() => crate::tables::contents(d)?,
        _ if name.ends_with(&pf.ext("asd")) => ("a file of script objects", "objects", crate::zasd::read(d).map(|o| o.len())),
        _ if name.ends_with(&pf.ext("rd")) && virt > 0 => ("a rig file", "rigs", d.get(..v).context("shorter than its virtual block").and_then(crate::rig::count)),
        _ if crate::audiosettings::is(d) => ("an audio settings file", "items", crate::audiosettings::read(d).map(|s| s.items.len())),
        _ if name.ends_with(&pf.ext("datb")) => ("a data table", "rows", crate::tables::datb(d).map(|t| t.rows())),
        _ if name.ends_with(&pf.ext("mmd")) && virt > 0 => ("a motion matcher file", "matchers", d.get(..v).context("shorter than its virtual block").and_then(crate::matcher::count)),
        _ if name.ends_with(&pf.ext("pmd")) && virt > 0 => ("a pose set file", "poses", d.get(..v).context("shorter than its virtual block").and_then(crate::matcher::pose_count)),
        _ if name.ends_with(&pf.ext("ft")) && virt > 0 => ("a fragment", "drawables", crate::fragment::read(d, v).and_then(|_| crate::model::drawables(d, v)).map(|m| m.len())),
        _ if ["dr", "dd"].iter().any(|x| name.ends_with(&pf.ext(x))) && virt > 0 => ("a model", "drawables", crate::model::drawables(d, v).map(|m| m.len())),
        _ if d.starts_with(b"ADAT") => ("an AWC file", "sounds", crate::awc::streams(d).map(|s| s.len())),
        _ => return None,
    })
}

/// The converted form `convert` writes for the entry `name` (`d`, `virt` bytes of virtual block), for a
/// message that refuses another.
fn taken(pf: &'static Platform, d: &[u8], name: &str, virt: u64) -> String {
    match () {
        _ if d.starts_with(b"PSIN") || d.starts_with(crate::rbf::MAGIC) || crate::convert::pso_resource(d) => format!("{name}.xml"),
        _ if texttable::is_table(d) || crate::movenet::is_network(d) || crate::audiosettings::is(d) || name.ends_with(&pf.ext("datb")) || ["fd", "pt", "mmd", "nv"].iter().any(|x| name.ends_with(&pf.ext(x))) && virt > 0 => format!("{name}.json"),
        _ if crate::menu::is_menu(d) => format!("{name}.swf"),
        _ if name.ends_with(&pf.ext("td")) && virt > 0 => format!("{name}/<texture>.png or .dds"),
        _ if name.ends_with(&pf.ext("ft")) && virt > 0 => format!("{name}.glb or .json"),
        _ if name.ends_with(&pf.ext("cd")) && virt > 0 => format!("{name}.glb, or {name}/new_<clip>.glb to add a clip"),
        _ if ["dr", "dd", "ad"].iter().any(|x| name.ends_with(&pf.ext(x))) && virt > 0 => format!("{name}.glb"),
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
        _ => cut(pf, d, name, virt),
    }
}

/// The virtual block's size in `len` bytes given as the whole contents of `e`: the physical block keeps
/// its length, so the rest is virtual. 0 for an entry without one.
pub(crate) fn virt_of(e: &vicerpf_core::rpf::Entry, len: usize) -> Result<u64> {
    if e.virt == 0 {
        return Ok(0);
    }
    let phys = e.size.saturating_sub(e.virt);
    (len as u64).checked_sub(phys).filter(|&v| v > 0).with_context(|| format!("the whole file is {len} bytes, too short for this resource: its physical block alone is {phys}"))
}

/// Why the game would crash on `d`, which reads here: a part of it across two of the game's memory blocks. The parts
/// are the regions of PSO data, the sequences of clips, the textures of a dictionary, and the vertices and meshlets
/// of a model. One whose parts cannot be read is told as that.
pub(crate) fn cut(pf: &'static Platform, d: &[u8], name: &str, virt: u64) -> Option<String> {
    let (name, v) = (name.to_ascii_lowercase(), virt as usize);
    let is = |k: &str| name.ends_with(&pf.ext(k));
    if is("cd") || is("ad") {
        return crate::clip::cut_sequence(d, v);
    }
    if virt == 0 || !["td", "vert", "dr", "dd", "ft"].iter().any(|k| is(k)) {
        return crate::pso::resource::cut_region(d, v);
    }
    let (kind, parts) = match () {
        _ if is("td") => ("texture dictionary", crate::texture::dictionary(pf, d, v).map(|l| l.into_iter().map(|t| (format!("the texture {}", t.name), t.at, t.data.len())).collect())),
        _ => (if is("vert") { "vertex buffer dictionary" } else { "model" }, crate::model::data_parts(d, v, is("vert")).map(|l| l.into_iter().map(|(k, at, len)| (format!("a piece of its {k}"), at, len)).collect())),
    };
    let parts: Vec<(String, usize, usize)> = match parts {
        Ok(parts) => parts,
        Err(err) => return Some(format!("a {kind} that does not read: {err:#}")),
    };
    let (i, cut) = write::cut_part(v, d.len().checked_sub(v)?, parts.iter().map(|p| (p.1, p.2)))?;
    let (what, at, len) = &parts[i];
    Some(format!("{what} (0x{len:x} bytes at 0x{at:x}) lies across two of the game's memory blocks, which part at 0x{cut:x}: the game crashes on it"))
}

/// `unreadable` for the resources that `add`, `replace`, `repack` and `patch` put into `a`, in place of the entry it has
/// or as a new one.
pub(crate) fn cut_changes(ctx: &Ctx, a: &Archive, changes: &[write::Change]) -> Result<()> {
    for c in changes {
        let old = a.entries.iter().find(|e| (e.name, e.ty) == (c.name, c.ty));
        let len = c.bytes.len() as u64;
        let (name, virt) = match old {
            Some(e) if e.virt == 0 => continue,
            Some(e) => (ctx.name(e), c.virt.unwrap_or_else(|| len.saturating_sub(e.size - e.virt))),
            None => (format!("{:016x}{}", c.name, c.ty.and_then(|t| ctx.exe.ext(t)).map_or(String::new(), |x| format!(".{x}"))), c.virt.unwrap_or(len)),
        };
        if let Some(why) = unreadable(ctx.exe.platform, &c.bytes, &name, virt) {
            bail!("{}/{name}: {why}", a.label);
        }
    }
    Ok(())
}

/// Why a new entry `rel` whose contents are `d` cannot go into `a`: it does not read as what its name or its header
/// says, it holds nothing, or it is of another kind than the archive's own resources of its type. `virt` is what a
/// resource file's header gives. Without `a`, for a file under stream/, the kind is not compared. A replacement is
/// asked the same against the entry it replaces (`check_raw`).
fn new_problem(ctx: &Ctx, a: Option<&Archive>, rel: &str, ty: Option<u8>, d: &[u8], virt: Option<u64>) -> Option<String> {
    let pf = ctx.exe.platform;
    // without a header there is no physical block: all of it is virtual
    let v = virt.unwrap_or(d.len() as u64);
    let hint = if virt.is_none() { ". One with a physical block is added from a loose or sized resource file, which says where its blocks part" } else { "" };
    match contents(pf, d, &rel.to_ascii_lowercase(), v, !crate::convert::pso_resource(d)) {
        Some((k, _, Err(err))) => return Some(format!("the new entry is {k}; the file does not read as one: {err:#}{hint}")),
        Some((k, what, Ok(0))) if matches!(what, "textures" | "vertex buffers" | "drawables" | "animations") && !(what == "textures" && crate::texture::empty_dictionary(d, v as usize)) => return Some(format!("the new entry is {k} ({what}); the file holds none{hint}")),
        Some(_) => return None,
        None => {}
    }
    virt?;
    let a = a?;
    let like = a.entries.iter().find(|e| e.virt > 0 && e.ty == ty && ty.is_some())?;
    let k = kind(&a.read(&ctx.exe, like).ok()?)?;
    (kind(d) != Some(k)).then(|| format!("{} of the same type is {k}, the file is not", ctx.name(like)))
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

/// A file that says where a resource's virtual block ends: a sized resource file (VRES) or a loose resource
/// (RSC8, as `cat --loose` writes it). Gives that size and the blocks; any other file comes back as it is.
pub(crate) fn resource_file(bytes: Vec<u8>) -> (Option<u64>, Vec<u8>) {
    if let Some((v, body)) = sized(&bytes) {
        return (Some(v), body.to_vec());
    }
    match write::read_loose(&bytes) {
        Ok((v, body)) => (Some(v), body.to_vec()),
        Err(_) => (None, bytes),
    }
}

/// Puts into `edits` the texture list of each model in `changes` whose entry has none, or one without a texture the
/// new model names. A list given already stays, and so does one that has them all (some list more than the model's own)
/// or one whose model named the same textures before. Gives the places in `changes` of the new models that name
/// textures where the archive has no column for the lists, so they get none. `label` names a change in an error.
pub(crate) fn texture_lists<'c>(ctx: &Ctx, a: &Archive, changes: impl Iterator<Item = &'c write::Change>, edits: &mut write::Edits, label: &dyn Fn(usize) -> String) -> Result<Vec<usize>> {
    let (mut have, mut unlisted) = (None, Vec::new());
    let column = a.columns.iter().any(|c| c.0 == rpf::COL_TEXTURES);
    // the platform's own types of a model (.zdr on Xbox): `ext` gives them with the dot
    let models = ["dr", "dd", "ft"].map(|k| ctx.exe.platform.ext(k));
    for (n, c) in changes.enumerate() {
        let key = (c.name, c.ty);
        // the name it is written under: a rename in the same mod takes the list along
        let written = edits.rename.iter().find(|r| r.0.0 == c.name && r.0.1.is_none_or(|t| Some(t) == c.ty)).map_or(key, |r| (r.1, c.ty));
        if !c.ty.and_then(|t| ctx.exe.ext(t)).is_some_and(|x| models.iter().any(|m| m[1..] == *x)) || edits.textures.iter().any(|t| t.0 == written) {
            continue;
        }
        let old = a.entries.iter().position(|e| (e.name, e.ty) == key);
        let Some(virt) = c.virt.or(old.map(|i| a.entries[i].virt)) else { continue };
        if !column {
            if old.is_none() && crate::model::listed_textures(&c.bytes, virt as usize).is_ok_and(|l| !l.is_empty()) {
                unlisted.push(n);
            }
            continue;
        }
        let list = crate::model::listed_textures(&c.bytes, virt as usize).with_context(|| format!("{}: its texture list", label(n)))?;
        // the same textures as the entry's model now: the archive's list is as the game had it, and stays
        let set = |l: &[u64]| l.iter().copied().collect::<std::collections::BTreeSet<_>>();
        let now = old.map(|i| &a.entries[i]).filter(|e| e.virt > 0).and_then(|e| crate::model::listed_textures(&a.read(&ctx.exe, e).ok()?, e.virt as usize).ok());
        if now.is_some_and(|n| set(&n) == set(&list)) {
            continue;
        }
        let lists = match &have {
            Some(l) => l,
            None => have.insert(a.texture_lists(&ctx.exe).with_context(|| format!("{}: the archive's texture lists", label(n)))?),
        };
        // an entry added like another starts with that one's list
        let from = old.or_else(|| edits.like.iter().find(|l| l.0 == key).and_then(|l| a.entries.iter().position(|e| (e.name, e.ty) == l.1)));
        let has = from.and_then(|i| lists[i].as_ref());
        if list.iter().any(|t| has.is_none_or(|h| !h.contains(t))) {
            edits.textures.push((written, list));
        }
    }
    Ok(unlisted)
}

/// What to say of a new model that `texture_lists` could give no list.
pub(crate) const UNLISTED: &str = "this archive keeps no texture lists, so the new model gets none and may show without its textures";

/// What to say of a new entry that `write::without_joaat` names.
pub(crate) const NO_JOAAT: &str = "the game looks this kind of file up by the joaat of its name, and this archive keeps none, so the game won't find it: put it in an archive that has files of its type";

/// A raw replacement's problems: contents of another kind than the entry's, or that do not read as
/// that kind, a broken archive for an archive, or a resource whose physical block (pixels, vertices)
/// would not keep its size.
pub(crate) fn check_raw(ctx: &Ctx, a: &Archive, e: &vicerpf_core::rpf::Entry, bytes: &[u8], path: &str, r: &mut Report) {
    check_raw_sized(ctx, a, e, bytes, None, path, None, r)
}

/// The end of a refusal that names the mod's file, when there is one.
fn from(file: Option<&Path>) -> String {
    file.map_or(String::new(), |f| format!(" (the file is {})", f.display()))
}

/// `check_raw`, for contents whose virtual block is `given` bytes (a sized resource file), or as the
/// entry's physical length leaves it. `file` is the mod's file, whose folder says which mod it is.
#[allow(clippy::too_many_arguments)]
fn check_raw_sized(ctx: &Ctx, a: &Archive, e: &vicerpf_core::rpf::Entry, bytes: &[u8], given: Option<u64>, path: &str, file: Option<&Path>, r: &mut Report) {
    let Ok(old) = a.read(&ctx.exe, e) else { return };
    let name = ctx.name(e);
    // a text table's header with a body that does not read is told by contents() below
    let other = kind(&old).filter(|&k| kind(bytes) != Some(k) && !(k == "a text table" && texttable::is_table(bytes)));
    let table = !crate::convert::pso_resource(&old);
    let before = r.errors.len();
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
    if e.virt > 0 && r.errors.len() == before {
        // a whole file made by an earlier build: `unreadable` asks this of the converted ones
        let virt = given.unwrap_or_else(|| (bytes.len() as u64).saturating_sub(e.size - e.virt));
        r.errors.extend(cut(ctx.exe.platform, bytes, &name, virt).map(|why| format!("{path}: {why}{}", from(file))));
    }
    if let Some(v) = given {
        if e.virt == 0 {
            r.errors.push(format!("{path}: a resource file (RSC8 or VRES) for an entry that is not a resource: give the plain file, without the header"));
        } else if v == 0 || v % 16 != 0 || (bytes.len() as u64 - v) % 16 != 0 {
            r.errors.push(format!("{path}: a resource file whose blocks ({v} and {} bytes) are not multiples of 16", bytes.len() as u64 - v));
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

/// A file's bytes as an archive's source. Not `Archive::open`: it keeps the file open as long as the archive is
/// used, and `mod live` and the window go on while the author changes the files checked.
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

/// What the writer refuses in `a` with `changes` (`paths`: the file each came from) and `edits`, as errors against
/// the files that cause them; the whole archive when it refuses the .delete and .rename files alone.
fn refusals(ctx: &Ctx, a: &Archive, changes: &[write::Change], edits: &write::Edits, paths: &[String], r: &mut Report) {
    let dup = |c: &write::Change| write::Change { virt: c.virt, name: c.name, hash32: c.hash32, ty: c.ty, bytes: c.bytes.clone(), raw: c.raw };
    let Err(e) = write::check_edits(&ctx.exe, a, changes.iter().map(dup).collect(), edits) else { return };
    let base = write::Edits { delete: edits.delete.clone(), rename: edits.rename.clone(), ..Default::default() };
    if let Err(e) = write::check_edits(&ctx.exe, a, Vec::new(), &base) {
        r.errors.push(format!("{}: {e:#}", a.label));
        return;
    }
    let n = r.errors.len();
    for (p, c) in paths.iter().zip(changes) {
        let key = (c.name, c.ty);
        let renamed = |k: (u64, Option<u8>)| k.1 == c.ty && edits.rename.iter().any(|r| r.0.0 == c.name && r.0.1.is_none_or(|t| Some(t) == c.ty) && r.1 == k.0);
        let own = write::Edits {
            textures: edits.textures.iter().filter(|t| t.0 == key || renamed(t.0)).cloned().collect(),
            like: edits.like.iter().filter(|l| l.0 == key).cloned().collect(),
            maps: edits.maps.iter().filter(|m| m.0 == key).cloned().collect(),
            ..base.clone()
        };
        if let Err(e) = write::check_edits(&ctx.exe, a, vec![dup(c)], &own) {
            r.errors.push(format!("{p}: {e:#}"));
        }
    }
    if r.errors.len() == n {
        r.errors.push(format!("{}: {e:#}", a.label)); // refused only with several changes together
    }
}

/// What the game's files of one model have after its name, the most detailed one first.
const LEVEL_FILES: [&str; 4] = ["_hi", "_mid", "", "_batchlod"];

/// A line for each model in `a` that a mod changes in some of its files and not in the others (`LEVEL_FILES`): seen from
/// another distance it still has the game's shape. `models`: the entries that get another shape, with the name each has.
/// `given`: whether the mod has a file for an entry, or takes it out.
fn other_level_files(ctx: &Ctx, a: &Archive, models: &[(usize, String)], given: impl Fn(usize) -> bool) -> Vec<String> {
    let exts = ["ft", "dr"].map(|x| ctx.exe.platform.ext(x));
    let mut by_model: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (i, name) in models {
        let Some((stem, _)) = name.rsplit_once('.').filter(|(_, x)| exts.iter().any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(x))) else { continue };
        let model = LEVEL_FILES.iter().filter(|s| !s.is_empty()).find_map(|s| stem.strip_suffix(s)).unwrap_or(stem);
        // the hash of an entry with no known name says nothing about its other files
        if !model.is_empty() && a.entries.get(*i).is_some() {
            by_model.entry(model).or_default().push(name);
        }
    }
    let mut out = Vec::new();
    for (model, names) in by_model {
        let rest: Vec<String> = LEVEL_FILES
            .iter()
            .flat_map(|s| exts.iter().map(move |x| format!("{model}{s}.{}", x.trim_start_matches('.'))))
            .filter(|n| {
                let (name, ty, _) = write::naming(&ctx.exe, n);
                a.entries.iter().position(|e| (e.name, e.ty) == (name, ty)).is_some_and(|i| !given(i))
            })
            .collect();
        if !rest.is_empty() {
            let (it, them) = if rest.len() == 1 { ("another file", "it has the game's own shape. Change that one") } else { ("other files", "they have the game's own shape. Change those") };
            out.push(format!("{}/{}: the game has {it} of this model for other distances, and the mod doesn't change {}: there {them} too", a.label, names.join(", "), rest.join(", ")));
        }
    }
    out
}

/// The key and 32-bit hash of an entry added as `rel`. `<16 hex digits>[.<type>]` (an unnamed entry as vicerpf
/// shows it) is that hash, as names_entry reads it; its 32-bit hash is not known, so it has none.
fn added_name(ctx: &Ctx, rel: &str) -> (u64, Option<u8>, Option<u32>) {
    let (name, ty, hash32) = write::naming(&ctx.exe, rel);
    let stem = rel.rsplit_once('.').filter(|_| ty.is_some()).map_or(rel, |(s, _)| s);
    match u64::from_str_radix(stem, 16).ok().filter(|_| stem.len() == 16) {
        Some(h) => (h, ty, None),
        None => (name, ty, hash32),
    }
}

/// The audio bank table (`awc::listed`), when `a` is the archive that has it (audio.rpf).
fn bank_table(ctx: &Ctx, a: &Archive) -> Result<Option<Vec<u8>>> {
    let Some(e) = a.entries.iter().find(|e| ctx.name(e) == "core.metadata.rpf") else { return Ok(None) };
    let inner = a.nested(&ctx.exe, e, &ctx.name(e))?;
    inner.entries.iter().find(|e| e.name == crate::awc::BANK_TABLE).map(|t| inner.read(&ctx.exe, t)).transpose()
}

/// How many changes were made, and the archives they are in.
type Inside = (usize, Vec<(String, write::Change)>);

/// The archives in `a` that files go into (by entry), made again with them. Without `write` they are only checked.
fn inside(ctx: &Ctx, a: &Archive, nested: &BTreeMap<usize, Vec<(Vec<String>, PathBuf)>>, write: bool, r: &mut Report) -> Result<Inside> {
    let (mut n, mut changes) = (0, Vec::new());
    for (&i, files) in nested {
        let e = &a.entries[i];
        let inner = a.nested(&ctx.exe, e, &ctx.name(e))?;
        let mut bytes = Vec::new();
        n += rebuild(ctx, &inner, files.clone(), write.then_some(&mut bytes as &mut dyn std::io::Write), r)?;
        changes.push((format!("{}/{}", a.label, ctx.name(e)), write::Change { virt: None, name: e.name, hash32: e.hash32, ty: e.ty, bytes, raw: true }));
    }
    Ok((n, changes))
}

/// `a` with `files` (paths relative to it, in the order the mods load) put in, into `out` (none: only
/// checked). A raw file and converted edits of one entry follow that order: edits after the raw file are
/// applied to it, a raw file after edits replaces them. In one mod the raw file goes first, whatever the names are.
fn rebuild(ctx: &Ctx, a: &Archive, files: Vec<(Vec<String>, PathBuf)>, out: Option<&mut dyn std::io::Write>, r: &mut Report) -> Result<usize> {
    let ours: Vec<_> = r.add.iter().map(|c| (c.0.clone(), (c.1.name, c.1.ty))).collect();
    let point = std::mem::take(&mut r.point);
    // each file names an entry of `a` (the longest run of its parts that does), or one inside a nested archive
    let mut changes: Vec<(String, write::Change)> = std::mem::take(&mut r.add);
    // whole-file replacements by entry, with the file's path; kept until the edits are known
    let mut raws: BTreeMap<usize, (String, Vec<u8>, Option<u64>)> = BTreeMap::new();
    let mut nested: BTreeMap<usize, Vec<(Vec<String>, PathBuf)>> = BTreeMap::new();
    // converted forms (unconvert.rs): `<entry>.json`, or files in a folder named after the entry
    let mut converted: BTreeMap<usize, Vec<(String, PathBuf)>> = BTreeMap::new();
    // `<entry>.delete` takes the entry out, `<entry>.rename` (holding the new name) renames it
    let mut edits = write::Edits::default();
    // the `<entry>.like` files: each one's path and the new entry it is for
    let mut likes = Vec::new();
    let find = |s: &str| a.entries.iter().position(|e| ctx.names_entry(s, e));
    let read = |p: &PathBuf| std::fs::read(p).with_context(|| format!("reading {}", p.display()));
    for (parts, file) in files {
        let mut found = (1..=parts.len()).rev().find_map(|j| find(&parts[..j].join("/")).map(|i| (j, i)));
        // `default/misc.zmt.xml` with both `default.zmt` and `default/misc.zmt` in the archive is for the second: the
        // folder is not `default.zmt`'s converted form
        if found.is_some_and(|(j, i)| j < parts.len() && !a.is_archive(&a.entries[i])) {
            let rel = parts.join("/");
            let stem = edit_of(&rel).map(|x| x.0).or_else(|| crate::patch::stem(&rel)).or_else(|| rel.rsplit_once('.').map(|x| x.0));
            if stem.is_some_and(|s| s.rsplit('/').next().is_some_and(|n| n.contains('.')) && find(s).is_some()) {
                found = None;
            }
        }
        let path = format!("{}/{}", a.label, parts.join("/"));
        match found {
            Some((j, i)) if j < parts.len() && a.is_archive(&a.entries[i]) => nested.entry(i).or_default().push((parts[j..].to_vec(), file)),
            Some((j, i)) if j == parts.len() => {
                let e = &a.entries[i];
                // a resource file (RSC8 or VRES) gives its virtual size, so its physical block may change length
                let (given, bytes) = resource_file(read(&file)?);
                check_raw_sized(ctx, a, e, &bytes, given, &path, Some(&file), r);
                // it replaces the edits of the mods before it. The ones of its own mod go on top of it, also when their name
                // sorts first (the entry's hash beside its name)
                let own = r.folders.iter().filter(|d| file.starts_with(d)).max_by_key(|d| d.components().count());
                if let Some(c) = converted.get_mut(&i) {
                    c.retain(|(_, f)| own.is_some_and(|d| f.starts_with(d)));
                    if c.is_empty() {
                        converted.remove(&i);
                    }
                }
                raws.insert(i, (path, bytes, given));
            }
            Some((j, i)) => converted.entry(i).or_default().push((parts[j..].join("/"), file)),
            None => {
                let rel = parts.join("/");
                if let Some((stem, what)) = edit_of(&rel) {
                    if rel.to_ascii_lowercase().ends_with(".like") {
                        let stock = unconvert::utf8(&read(&file)?, &file)?.trim().replace('\\', "/");
                        match find(&stock) {
                            Some(i) => {
                                let (name, ty, _) = added_name(ctx, stem);
                                edits.like.push(((name, ty), (a.entries[i].name, a.entries[i].ty)));
                                likes.push((path, stem.to_string(), (name, ty)));
                            }
                            None => r.errors.push(format!("{path}: it names {stock:?}, which is not in {}", a.label)),
                        }
                        continue;
                    }
                    let Some(i) = find(stem) else {
                        r.errors.push(format!("{path}: {stem} is not in the game, so it cannot be {what}"));
                        continue;
                    };
                    let e = &a.entries[i];
                    if what == "taken out" {
                        edits.delete.push((e.name, e.ty));
                    } else {
                        match ctx.new_name(e, stem, &unconvert::utf8(&read(&file)?, &file)?) {
                            Ok(Some(new)) => {
                                let (name, _, hash32) = write::naming(&ctx.exe, &new);
                                edits.rename.push(((e.name, e.ty), name, hash32));
                            }
                            Ok(None) => r.errors.push(format!("{path}: give the new name in the file")),
                            Err(err) => r.errors.push(format!("{path}: {err:#}")),
                        }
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
                // collision is read by its box in the archive's table, not by name
                let by_name = if path.to_ascii_lowercase().ends_with(&ctx.exe.platform.ext("bn")) { "" } else { "; the game reads it only where something names it" };
                r.warnings.push(format!("{path}: no such entry, so it is added{by_name}"));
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
                let (name, ty, hash32) = added_name(ctx, rel);
                // one named by its hash takes the 32-bit hash of another entry of that hash, if one has it
                let hash32 = hash32.or_else(|| crate::joaat_of(a, name));
                // a new resource with a physical block comes as a loose or sized resource file, which says its blocks
                let (virt, bytes) = resource_file(bytes);
                let why = new_problem(ctx, Some(a), rel, ty, &bytes, virt).or_else(|| cut(ctx.exe.platform, &bytes, rel, virt.unwrap_or(bytes.len() as u64)));
                r.errors.extend(why.map(|why| format!("{path}: {why}{}", from(Some(&file)))));
                changes.push((path, write::Change { virt, name, hash32, ty, bytes, raw: ty == Some(0) || r.stored }));
            }
        }
    }
    // the entries the mod has something for, and the ones among them that are a model with another shape
    let given: BTreeSet<usize> = converted.keys().chain(raws.keys()).copied().chain((0..a.entries.len()).filter(|&i| edits.delete.iter().any(|d| d.0 == a.entries[i].name && d.1.is_none_or(|t| Some(t) == a.entries[i].ty)))).collect();
    let mut models: Vec<(usize, String)> = raws.iter().map(|(&i, (path, ..))| (i, path.rsplit('/').next().unwrap_or_default().to_string())).collect();
    // plugins run one at a time: each works in its own folder, where two at once could write the same file
    let alone = nested.is_empty() || converted.is_empty() || !ctx.plugins.is_empty();
    let unconverted = || -> Result<()> {
        for (i, files) in converted {
            let e = &a.entries[i];
            let name = ctx.name(e);
            let base = match raws.remove(&i) {
                Some((path, _, Some(_))) => {
                    r.errors.push(format!("{path}: a resource file (RSC8 or VRES) with converted files for the same entry: give one or the other"));
                    continue;
                }
                Some((_, bytes, None)) => bytes,
                None => a.read(&ctx.exe, e)?,
            };
            let virt = match virt_of(e, base.len()) {
                Ok(v) => v,
                Err(err) => {
                    r.errors.push(format!("{}/{name}: {err:#}", a.label));
                    continue;
                }
            };
            // a bank the game loads whole keeps its size: its sounds are made to fit the ones they replace. One that still
            // changes is refused with the others, once this archive's level is done
            let pack = a.label.rsplit('/').next().unwrap_or_default();
            let keep = base.starts_with(b"ADAT") && r.table.as_ref().is_some_and(|t| crate::awc::listed(t, crate::awc::bank_hash(pack, &name), e.size as usize) > 0);
            match unconvert::entry_sized(&ctx.plugins, ctx.exe.platform, &base, &name, virt, &files, keep) {
                // what is written must read as what it is (verify --deep's reading)
                Ok(bytes) => {
                    if let Some((_, f)) = files.iter().find(|f| f.0.eq_ignore_ascii_case(".glb")).filter(|_| bytes != base && models.iter().all(|m| m.0 != i)) {
                        // without a name list the entry is its hash, and the mod's file has the name
                        let own = f.file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|_| ctx.names.get(e.name).is_none());
                        models.push((i, own.unwrap_or_else(|| name.clone())));
                    }
                    // a sound added to a pack, as an added texture: a misspelt name adds one too
                    if base.starts_with(b"ADAT") {
                        for (m, _) in files.iter().filter(|f| f.0.starts_with("new_")) {
                            let stem = m.rsplit_once('.').map_or(m.as_str(), |x| x.0);
                            r.warnings.push(format!("{}/{name}/{m}: adds sound {:08x}; the game plays it only where its sound metadata names it (`banks` in the JSON of a Sounds file)", a.label, crate::awc::stream_hash(&stem["new_".len()..])));
                        }
                    }
                    // a converted form keeps the physical block and may grow the virtual one (items added to a PSO resource's arrays)
                    let virt = (e.virt > 0).then(|| (bytes.len() as u64).saturating_sub(e.size - e.virt));
                    match unreadable(ctx.exe.platform, &bytes, &name, virt.unwrap_or(0)) {
                        Some(p) => r.errors.push(format!("{}/{name}: as written, {p}", a.label)),
                        None => changes.push((format!("{}/{name}", a.label), write::Change { virt, name: e.name, hash32: e.hash32, ty: e.ty, bytes, raw: r.stored })),
                    }
                }
                Err(err) if format!("{err:#}").contains("not a converted form") => r.errors.push(format!("{}/{err:#}; {name} takes {}", a.label, taken(ctx.exe.platform, &base, &name, virt))),
                Err(err) => r.errors.push(format!("{}/{name}: {err:#}", a.label)),
            }
        }
        Ok(())
    };
    // the archives inside are made meanwhile, with a report of their own. That is what making them in their turn, further
    // down, gives too, when nothing is wrong and no sound bank changed before it. If not, `ahead` is dropped there
    let ahead = if alone {
        unconverted()?;
        None
    } else {
        let mut own = Report { stored: r.stored, folders: r.folders.clone(), copies: r.copies.clone(), ..Report::default() };
        let (table, write, nested) = (r.table.clone(), out.is_some(), &nested);
        std::thread::scope(|s| {
            let t = s.spawn(move || {
                own.table = bank_table(ctx, a).ok().flatten().or(table);
                (inside(ctx, a, nested, write, &mut own), own)
            });
            let done = unconverted();
            let ahead = t.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            done.map(|()| Some(ahead))
        })?
    };
    for (i, (path, bytes, given)) in raws {
        let e = &a.entries[i];
        // the nested rebuild below is built from the game's archive and would win over this file whatever the mod order
        if nested.contains_key(&i) {
            r.errors.push(format!("{path}: a whole file for an archive that other files go into: give the archive or the files inside it, not both"));
            continue;
        }
        changes.push((path, write::Change { virt: given, name: e.name, hash32: e.hash32, ty: e.ty, bytes, raw: e.ty == Some(0) || r.stored }));
    }
    r.warnings.extend(other_level_files(ctx, a, &models, |i| given.contains(&i)));
    if point.cars {
        point_at_copy(ctx, a, &mut changes, &edits, r.stored)?;
    }
    if !point.levels.is_empty() {
        point_at_levels(ctx, a, &mut changes, &edits, r.stored, &point.levels)?;
    }
    // (a mod can have a file of a copy's name itself)
    if let Some((path, _)) = ours.iter().find(|(_, k)| changes.iter().filter(|c| (c.1.name, c.1.ty) == *k).count() != 1) {
        bail!(NoLine(r.copies.of(path)));
    }
    // a sound bank whose size changes: checked against the bank table once its archive's level is done
    let pack = a.label.rsplit('/').next().unwrap_or_default();
    for (path, c) in &changes {
        if let Some(e) = c.bytes.starts_with(b"ADAT").then(|| a.entries.iter().find(|e| e.name == c.name)).flatten().filter(|e| e.size as usize != c.bytes.len()) {
            r.banks.push((crate::awc::bank_hash(pack, &ctx.name(e)), e.size as usize, c.bytes.len(), path.clone()));
        }
    }
    let mut n = changes.len() + edits.delete.len() + edits.rename.len();
    // read before the banks inside are written. One that does not read is an error below, if a bank's size changes
    let outer = r.table.clone();
    if !nested.is_empty() {
        r.table = bank_table(ctx, a).ok().flatten().or(r.table.take());
    }
    let made = match ahead.filter(|_| r.errors.is_empty() && r.banks.is_empty()) {
        Some((made, own)) => {
            r.errors = own.errors;
            r.banks = own.banks;
            r.warnings.extend(own.warnings);
            r.notes.extend(own.notes);
            r.in_place.extend(own.in_place);
            r.rebuilt |= own.rebuilt;
            made
        }
        None => inside(ctx, a, &nested, out.is_some(), r),
    };
    let (inner, more) = made?;
    n += inner;
    changes.extend(more);
    r.table = outer;
    // a bank the game loads whole keeps its size (awc::listed): refused here, before this archive is written
    // (the table of an archive around this one too: a loose build has only this one)
    if !r.banks.is_empty() {
        if let Some(table) = bank_table(ctx, a)?.or_else(|| r.table.clone()) {
            for (h, old, new, path) in std::mem::take(&mut r.banks) {
                if crate::awc::listed(&table, h, old) > 0 {
                    r.errors.push(format!("{path}: the game loads this bank whole, at the {old} bytes its audio metadata gives, so its size cannot change (it would be {new}): make each sound as long as the one it replaces, or shorter, and give it as a .wav, which vicerpf fits to the old size (an .opus goes in as it is), or add the sound to a streamed bank, one the metadata does not list"));
                }
            }
        }
    }
    let (paths, changes): (Vec<_>, Vec<_>) = changes.into_iter().unzip();
    for (path, stem, key) in likes {
        if a.entries.iter().any(|e| (e.name, e.ty) == key) {
            r.errors.push(format!("{path}: {stem} is in {} already and keeps its own columns: .like is for a new entry", a.label));
        } else if !changes.iter().any(|c| (c.name, c.ty) == key) {
            r.errors.push(format!("{path}: there is no {stem} beside it: put the new entry's file in the mod folder too"));
        } else {
            continue;
        }
        edits.like.retain(|l| l.0 != key);
    }
    match texture_lists(ctx, a, changes.iter(), &mut edits, &|i| paths[i].clone()) {
        Ok(l) => r.warnings.extend(l.into_iter().map(|i| format!("{}: {UNLISTED}", paths[i]))),
        Err(e) => r.errors.push(format!("{e:#}")),
    }
    match crate::maprows::map_rows(ctx, a, &changes, &mut edits, &|i| paths[i].clone()) {
        Ok(l) => r.warnings.extend(l),
        Err(e) => r.errors.push(format!("{e:#}")),
    }
    r.warnings.extend(write::without_joaat(&ctx.exe, a, &changes).into_iter().map(|i| format!("{}: {NO_JOAAT}", paths[i])));
    let edited = !edits.is_empty();
    match out {
        Some(out) if r.errors.is_empty() && edited => {
            r.rebuilt = true;
            write::rebuild_edits(&ctx.exe, a, changes, &edits, out)?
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
        None => refusals(ctx, a, &changes, &edits, &paths, r),
    }
    Ok(n)
}

/// A mod file that takes out (`<entry>.delete`) or renames (`<entry>.rename`) the entry it names: the entry,
/// and what is done to it.
pub fn edit_of(rel: &str) -> Option<(&str, &'static str)> {
    let lower = rel.to_ascii_lowercase();
    [(".delete", "taken out"), (".rename", "renamed"), (".like", "added like another entry")].into_iter().find_map(|(x, what)| lower.ends_with(x).then(|| (&rel[..rel.len() - x.len()], what)))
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
    r.warnings.extend(ttpf::added(&edits).into_iter().chain(ttpf::hardened(&edits)).map(|w| format!("{rel}/{w}")));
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
    let mut f = std::io::BufWriter::new(crate::mods::new_file(dest).with_context(|| format!("creating {}", dest.display()))?);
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
    check_out(src, out)?;
    // the archives folder of a mods folder is held as a whole: an install looks at what is there, and removes half-written files
    let full = std::path::absolute(out).with_context(|| format!("reading {}", out.display()))?;
    let _lock = crate::live::managed(&full).map(|root| crate::mods::lock(&root)).transpose()?;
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
/// RSC8 header, then the entry), from the game's own entry, so no archive is packed for it. A new one that sits
/// directly in a mounted archive goes there too. A file the mod already
/// has under `stream/` is checked as one and copied. Returns the paths written, relative to `out`.
pub fn pack_loose(ctx: &Ctx, game: &Path, src: &Path, out: &Path) -> Result<Vec<String>> {
    let mut w = Vec::new();
    let list = mod_files(src, &mut w)?;
    print_warnings(&Report { warnings: w, ..Report::default() });
    ensure!(!list.is_empty(), "{} holds no files", src.display());
    check_out(src, out)?;
    // (held to the end: every such run uses this one work folder)
    let _lock = pack_lock(out)?;
    let work = out.join(".vicerpf-loose-work");
    let _ = std::fs::remove_dir_all(&work);
    let r = loose_from(ctx, game, &list, &work, out);
    let _ = std::fs::remove_dir_all(&work);
    r
}

/// What a loose file's name ends in while it is written. Not `.partial`: the mod may have a file of that name.
const LOOSE_PART: &str = "vicerpf-partial";

fn loose_from(ctx: &Ctx, game: &Path, list: &[(String, PathBuf)], work: &Path, out: &Path) -> Result<Vec<String>> {
    let (streamed, list) = loose_streamed(ctx, game, list)?;
    // the game's own collision went to stream/; a new one that would go out as a file of its own loses the box the
    // archive's table gives it (one in a nested archive, or in a top one without a mount, goes out in that archive)
    for (rel, _) in list.iter().filter(|(rel, _)| rel.to_ascii_lowercase().ends_with(&ctx.exe.platform.ext("bn"))) {
        let own_file = nested_of(game, rel).is_none() && archive_parts(game, rel).is_some_and(|k| {
            let top = rel.split('/').take(k).collect::<Vec<_>>().join("/");
            mount_of(&top).is_some() && !is_store(&top)
        });
        ensure!(!own_file, "{rel}: new collision needs its box in the archive's table, which a loose file does not have: pack it without --loose");
    }
    let mut written: Vec<String> = Vec::new();
    let mut folders = HashMap::new();
    for (rel, _) in &streamed {
        not_the_games_of(&out.join(rel), game, rel, None, &mut folders)?;
    }
    for (rel, bytes) in streamed {
        let dest = out.join(&rel);
        std::fs::create_dir_all(dest.parent().unwrap())?;
        crate::mods::write_whole(&dest, LOOSE_PART, &bytes)?;
        written.push(rel);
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
    // a readme or the like beside files that do go out is left out with a warning; on its own it is `pack_files`'
    // "nothing to pack"
    let others = !written.is_empty() || !alone.is_empty();
    if !alone.is_empty() {
        pack_files_from(ctx, &stand_in, alone, &alone_out, false, Some(game))?;
    }
    if others && whole.iter().all(|(rel, _)| archive_parts(game, rel).is_none()) {
        print_warnings(&Report { warnings: plan(game, whole).1, ..Report::default() });
    } else {
        // (`work` may be in the game folder; it is new, so nothing there is replaced)
        commit(ctx, build(ctx, game, whole, work, false, Dest::Loose)?)?;
    }
    let list = &list[..];
    // false: a file of that name is written already, and stays
    let mut put = |rel: String, bytes: &[u8]| -> Result<bool> {
        if written.iter().any(|w| w.eq_ignore_ascii_case(&rel)) {
            return Ok(false);
        }
        let dest = out.join(&rel);
        std::fs::create_dir_all(dest.parent().unwrap())?;
        not_the_games_of(&dest, game, &rel, None, &mut folders)?;
        crate::mods::write_whole(&dest, LOOSE_PART, bytes)?;
        written.push(rel);
        Ok(true)
    };
    // a whole archive goes out for the first of its files; the others of them are in it
    let mut done = HashSet::new();
    for (rel, _) in list {
        if let Some((top, nested)) = nested_of(game, rel) {
            if !done.insert(format!("{top}/{nested}")) {
                continue;
            }
            let built = alone_out.join(&top).join(&nested);
            put(format!("{}/{nested}", mount_of(&top).unwrap()), &std::fs::read(&built).with_context(|| format!("reading the packed {}", built.display()))?)?;
            continue;
        }
        let parts: Vec<&str> = rel.split('/').collect();
        let Some(k) = archive_parts(game, rel) else { continue };
        let top = parts[..k].join("/");
        let whole = |top: &str| std::fs::read(work.join(top)).with_context(|| format!("reading the packed {top}"));
        let Some(mount) = mount_of(&top).filter(|_| !is_store(&top)) else {
            if !done.insert(top.clone()) {
                continue;
            }
            make_folder(&out.join("g").join(&top), game, &top, Dest::Loose, &mut Vec::new())?;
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
        let bytes = a.read(&ctx.exe, &e)?;
        // a new resource (loose_streamed took the game's own) isn't read through the mount either
        if e.virt > 0 && !path.to_ascii_lowercase().ends_with(".zldbmt") {
            let at = format!("stream/{}", path.rsplit('/').next().unwrap_or(&path));
            let file = write::loose_resource(&a.resource_location(&ctx.exe, &e)?, &bytes, Some(e.virt))?;
            // a mod's x.zdr and x.zdr.like both lead here, to the same bytes
            ensure!(put(at.clone(), &file)? || std::fs::read(out.join(&at)).is_ok_and(|b| b == file), "{rel}: another file of the mod is {at} already");
            continue;
        }
        put(format!("{mount}/{path}"), &bytes)?;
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

/// Why the game would not take the file `name` under stream/, whose blocks are `body`. `mod check` and
/// `mod pack --loose` both ask it.
fn stream_problem(ctx: &Ctx, name: &str, body: &[u8], virt: u64) -> Option<String> {
    new_problem(ctx, None, name, None, body, Some(virt)).or_else(|| cut(ctx.exe.platform, body, name, virt))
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
            if rel.to_ascii_lowercase().ends_with(&ctx.exe.platform.ext("bn")) {
                eprintln!("warning: {rel}: if this collision covers another area than the game's own, the game keeps the old area; put it at its path in the archive and pack without --loose");
            }
            match write::read_loose(&bytes) {
                Ok((virt, body)) => match stream_problem(ctx, parts[1], body, virt) {
                    Some(why) => errors.push(format!("{rel}: {why}")),
                    None => done.push((format!("stream/{}", parts[1]), bytes)),
                },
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
            // the last whole file is the base of the edits after it, as in `rebuild`
            let whole = files.iter().rposition(|f| f.0.is_empty());
            let edits = &files[whole.map_or(0, |i| i + 1)..];
            let (bytes, virt) = match whole.map(|i| &files[i]) {
                // the whole entry, decoded: a physical block keeps its length, so the virtual block's too,
                // unless it is a resource file (RSC8 or VRES), which says both
                Some((_, f)) if edits.is_empty() => {
                    let (virt, bytes) = resource_file(std::fs::read(f).with_context(|| format!("reading {}", f.display()))?);
                    let mut r = Report::default();
                    check_raw_sized(ctx, &a, &e, &bytes, virt, &path, Some(f), &mut r);
                    // the path is put in front of the first one below
                    let why = r.errors.join("\n");
                    ensure!(why.is_empty(), "{}", why.strip_prefix(&format!("{path}: ")).unwrap_or(&why));
                    (bytes, virt)
                }
                whole => {
                    let base = match whole {
                        Some((_, f)) => {
                            let (own, bytes) = resource_file(std::fs::read(f).with_context(|| format!("reading {}", f.display()))?);
                            ensure!(own.is_none(), "a resource file (RSC8 or VRES) with converted files for the same entry after it: give one or the other");
                            bytes
                        }
                        None => a.read(&ctx.exe, &e)?,
                    };
                    let bytes = unconvert::entry(&ctx.plugins, ctx.exe.platform, &base, &name, virt_of(&e, base.len())?, edits)?;
                    // a converted form keeps the physical block and may grow the virtual one, as `pack` writes it
                    let virt = (bytes.len() as u64).saturating_sub(e.size - e.virt);
                    if let Some(p) = unreadable(ctx.exe.platform, &bytes, &name, virt) {
                        bail!("as written, {p}");
                    }
                    (bytes, Some(virt))
                }
            };
            ensure!(write::same_box(&ctx.exe, &a, &e, &bytes)?, "it covers another area than the game's own, and the game goes by the box in the archive's table, which a loose file cannot change: pack it without --loose");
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
            if crate::mods::streamed(&rel).is_some() {
                left.push(format!("{}: a loose streamed file goes into no archive, so it is left out. `vicerpf mod install` puts it where the mod loader reads it, and so does `mod pack --loose`", file.display()));
                continue;
            }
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
        #[cfg(test)]
        crate::mods::tests::said(n);
        eprintln!("note: {n}");
    }
}

/// Rebuilds the archives `files` (path in the package, file) go into, under `out`; returns the paths
/// of the archives written, relative to `out`. Files of the same path are all used, in order: a later
/// one replaces an earlier one, or for converted forms is merged with it (unconvert.rs). Of a raw file
/// and converted edits of one entry, the later wins: edits after the raw file go on top of it, a raw
/// file after the edits replaces them. In one mod folder the raw file goes first, whatever the names are.
pub fn pack_files(ctx: &Ctx, game: &Path, files: Vec<(String, PathBuf)>, out: &Path) -> Result<Vec<String>> {
    pack_files_with(ctx, game, files, out, false)
}

/// `pack_files`, new contents in stored chunks when `stored` (`Report::stored`).
pub fn pack_files_with(ctx: &Ctx, game: &Path, files: Vec<(String, PathBuf)>, out: &Path, stored: bool) -> Result<Vec<String>> {
    pack_files_from(ctx, game, files, out, stored, None)
}

/// `pack_files_with`; `real` as in `build_from`.
fn pack_files_from(ctx: &Ctx, game: &Path, files: Vec<(String, PathBuf)>, out: &Path, stored: bool, real: Option<&Path>) -> Result<Vec<String>> {
    let built = build_from(ctx, game, files, out, stored, Dest::Given(out), &Small::default(), real)?;
    // (held until the old archives are gone)
    let _lock = match pack_lock(out).and_then(|l| bring_back(&built).map(|()| l)) {
        Ok(l) => l,
        Err(e) => {
            for b in &built {
                let _ = std::fs::remove_file(&b.tmp);
            }
            return Err(e);
        }
    };
    let written = commit_as(ctx, built, By::Pack)?;
    for w in &written {
        drop_as(&out.join(w), By::Pack);
    }
    Ok(written)
}

/// The lock a `mod pack` holds on the folder it writes to, so another one waits for its turn or stops.
struct PackLock {
    file: std::fs::File,
    path: PathBuf,
    made: Vec<PathBuf>,
}

/// Takes that lock: a file in `out`, whose folders are made. The system lets go of it when the command ends, however it ends.
fn pack_lock(out: &Path) -> Result<PackLock> {
    let path = out.join(".vicerpf-pack.lock");
    let mut made = Vec::new();
    let make = || make_folders(out, &mut made).with_context(|| format!("making {}", out.display()));
    let taken = crate::mods::take(&path, make, || ());
    let e = match taken {
        Ok(Some(file)) => return Ok(PackLock { file, path, made }),
        Ok(None) => anyhow::anyhow!("another `mod pack` is writing to {} now: run this again when it has finished, or give another --out", out.display()),
        Err(e) => e,
    };
    for d in made.iter().rev() {
        crate::mods::remove_folder(d);
    }
    Err(e)
}

impl Drop for PackLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        // (only when nothing was written there: with `out` in use the others stay too, as `x` in `x/../out` is empty then, and
        // without it that path leads nowhere on Linux)
        for d in self.made.iter().rev() {
            if !crate::mods::remove_folder(d) {
                break;
            }
        }
        // not by closing it alone: a program this one starts can hold the file open for a moment longer
        let _ = self.file.unlock();
    }
}

/// An archive or texture store written beside its place (`mods::partial`) and read back.
pub struct Built {
    /// its path in the package (and under the output folder)
    pub rel: String,
    /// where it is until `commit`
    pub tmp: PathBuf,
    dest: PathBuf,
    files: usize,
    /// written in place: its signature still holds
    pub signed: bool,
}

/// Makes the folder `dir` and the ones it is in; the ones that were not there are added to `made`.
fn make_folders(dir: &Path, made: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if dir.as_os_str().is_empty() || dir.is_dir() {
        return Ok(());
    }
    let r = std::fs::create_dir(dir);
    let r = match (r, dir.parent()) {
        (Err(e), Some(up)) if e.kind() == std::io::ErrorKind::NotFound => {
            make_folders(up, made)?;
            std::fs::create_dir(dir)
        }
        (r, _) => r,
    };
    match r {
        Ok(()) => made.push(dir.to_path_buf()),
        // made by another program meanwhile
        Err(_) if dir.is_dir() => {}
        Err(e) => return Err(e),
    }
    Ok(())
}

/// Whether what is in `dir`, a folder in the game folder, is not the game's: `dir` is in a folder called `mods` (it may be
/// the mods folder), or in the `rpf` folder of the mods folder `root`, when given and when that `rpf` is a folder, not a link.
pub fn kept(dir: &Path, game: &Path, root: Option<&Path>) -> Result<bool> {
    use crate::mods::under;
    let dir = dir.canonicalize().with_context(|| format!("reading {}", dir.display()))?;
    if let Some(m) = dir.ancestors().find(|d| d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("mods"))) {
        if under(m, game)? && !under(game, m)? {
            return Ok(true);
        }
    }
    match root.map(|r| r.join("rpf")) {
        Some(rpf) if rpf.is_dir() && !rpf.is_symlink() => under(&dir, &rpf),
        _ => Ok(false),
    }
}

/// An error when `dest` is a file of the game: the game's own `rel`, or one that is in the game folder already and not in
/// a folder that is `kept`. `root` is the mods folder when `dest` goes into its `rpf`; None for a folder the player gives.
/// With `root`, a file that is not there yet may not go into such a folder of the game either.
pub fn not_the_games(dest: &Path, game: &Path, rel: &str, root: Option<&Path>) -> Result<()> {
    not_the_games_of(dest, game, rel, root, &mut HashMap::new())
}

/// `not_the_games` for many files: `folders` has, for each folder one was in, whether files may be replaced there, so that
/// is looked up once. Where each `dest` really is, and whether it is the game's `rel`, is still looked up each time.
fn not_the_games_of(dest: &Path, game: &Path, rel: &str, root: Option<&Path>, folders: &mut HashMap<PathBuf, bool>) -> Result<()> {
    use crate::mods::{folder_id, under};
    let real = |p: &Path| match p.canonicalize() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        r => r.map(Some).with_context(|| format!("reading {}", p.display())),
    };
    let there = real(dest)?;
    let at = match (&there, dest.parent(), dest.file_name()) {
        (Some(at), ..) => at.clone(),
        (None, Some(up), Some(name)) if root.is_some() => match real(up)? {
            Some(up) => up.join(name),
            None => return Ok(()),
        },
        _ => return Ok(()),
    };
    let dir = at.parent().unwrap_or(&at);
    let id = |p: &Path| folder_id(p).with_context(|| format!("reading {}", p.display()));
    let own = match real(&game.join(rel))?.filter(|_| there.is_some()) {
        // (one file under two names)
        Some(own) if root.is_some() && id(&own)? == id(&at)? => true,
        Some(own) if own.file_name() == at.file_name() => {
            let o = own.parent().unwrap_or(&own);
            under(o, dir)? && under(dir, o)?
        }
        _ => false,
    };
    let free = match folders.get(dir) {
        Some(&free) => free,
        None => {
            let free = !under(dir, game)? || kept(dir, game, root)?;
            folders.insert(dir.to_path_buf(), free);
            free
        }
    };
    let free = free && (there.is_none() || under(dir, game)? || !is_the_games(&at, game, root)?);
    ensure!(!own && free, InGame(rel.to_string()));
    Ok(())
}

/// Whether the archive or texture store `at` is one in the game folder, though its path does not show it. One that is in a
/// `kept` folder is not the game's. A second name of one elsewhere counts with `root` only, as in `not_the_games_of`.
fn is_the_games(at: &Path, game: &Path, root: Option<&Path>) -> Result<bool> {
    let id = |p: &Path| crate::mods::folder_id(p).with_context(|| format!("reading {}", p.display()));
    // (`at` can go away meanwhile: another command moves the old archive aside)
    let same = |p: &Path| match crate::mods::folder_id(at) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        r => Ok::<_, anyhow::Error>(r.with_context(|| format!("reading {}", at.display()))? == id(p)?),
    };
    let (Some(name), Some(dir)) = (at.file_name(), at.parent()) else { return Ok(false) };
    if !at.extension().is_some_and(|e| e.eq_ignore_ascii_case("rpf") || e.eq_ignore_ascii_case("ttpf")) {
        return Ok(false);
    }
    let mut stack = vec![game.to_path_buf()];
    while let Some(d) = stack.pop() {
        let list = match std::fs::read_dir(&d) {
            // (what this user may not list stays out, as in `under`)
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => continue,
            r => r.with_context(|| format!("reading {}", d.display()))?,
        };
        for f in list {
            let f = f?;
            let (p, kind) = (f.path(), f.file_type()?);
            if kind.is_dir() {
                stack.push(p);
            } else if kind.is_file() && f.file_name().eq_ignore_ascii_case(name) && same(&p)? && (root.is_some() || id(&d)? == id(dir)?) && !kept(&d, game, root)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Makes the folder `dest` goes in (`make_folders`); an error when `dest` is a file of the game (`not_the_games`). That is
/// looked at after the folder is made: a path through a folder that is not there yet leads nowhere.
fn make_folder(dest: &Path, game: &Path, rel: &str, goes: Dest, made: &mut Vec<PathBuf>) -> Result<()> {
    let dir = dest.parent().unwrap();
    make_folders(dir, made).with_context(|| format!("making {}", dir.display()))?;
    let (check, mods) = match goes {
        Dest::Mods(root) => (Some(root), Some(root)),
        Dest::Live(root) => (None, Some(root)),
        // (a mods folder's rpf in the game folder)
        Dest::Given(out) => (None, out.parent().filter(|_| out.file_name().is_some_and(|n| n.eq_ignore_ascii_case("rpf")))),
        Dest::Loose => (None, None),
    };
    not_the_games(dest, game, rel, check)?;
    if !matches!(goes, Dest::Loose) && !dest.exists() {
        // not a new file next to the game's own either
        ensure!(!crate::mods::under(dir, game)? || kept(dir, game, mods)?, InGame(rel.to_string()));
    }
    Ok(())
}

/// Where the archives that are built go: `Mods` and `Live` name the mods folder, `Given` the folder the player gave.
/// `Loose` files can go next to the game's own, but not over them.
#[derive(Clone, Copy)]
pub enum Dest<'a> {
    Mods(&'a Path),
    Live(&'a Path),
    Given(&'a Path),
    Loose,
}

/// The file (its path in the output folder) is the game's, or would be a new one in the game folder.
#[derive(Debug)]
pub struct InGame(pub String);

impl std::fmt::Display for InGame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: the output folder is the game's: rebuilt files go elsewhere (the mods folder's rpf)", self.0)
    }
}

impl std::error::Error for InGame {}

/// The archive that holds the copy of the game's car lists (`newcar::METADATA`), the archive whose change set names it, and
/// its path in the first. A car then costs one more copy of the lists and not one of the game's whole `packs.rpf`.
pub const SCRIPT: &str = "script.rpf";
pub const CHANGES: &str = "common.rpf";
pub const COPY: &str = "vicerpf/addon/vehicle_metadata.rpf";
pub const CHANGE_SET: &str = "changesets/ccs_core_vehicle.meta";

/// The game's biggest archive. It is a folder of whole archives, and the lists in `CHANGES` name nearly every one of them.
pub const LEVELS: &str = "levels.rpf";
/// The folder of the copies in `SCRIPT`.
const COPIES: &str = "vicerpf/addon/";

/// What goes in the small way: the mods' files are in copies of the game's own archives in `SCRIPT`, `CHANGES` names
/// those, and the archive they come from stays as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Small {
    /// the car lists (`newcar::METADATA`), as `COPY`
    pub cars: bool,
    /// archives in `LEVELS`: their paths in it, in lower case. Each one's copy is at `copy_path`
    pub levels: BTreeSet<String>,
}

impl Small {
    pub fn any(&self) -> bool {
        self.cars || !self.levels.is_empty()
    }

    /// Whether `other` has all of it.
    pub fn within(&self, other: &Small) -> bool {
        (!self.cars || other.cars) && self.levels.is_subset(&other.levels)
    }

    /// Takes out what `no` has; whether that was anything.
    pub fn take_out(&mut self, no: &Small) -> bool {
        let before = self.clone();
        self.cars &= !no.cars;
        self.levels.retain(|x| !no.levels.contains(x));
        *self != before
    }

    /// What a `CHANGES` names that an earlier change could not remove: any copy, and one that no new `SCRIPT` has.
    pub fn unknown() -> Small {
        Small { cars: true, levels: BTreeSet::from(["?".to_string()]) }
    }

    /// The part of it whose copy has the path `path` in the game.
    fn of(&self, path: &str) -> Small {
        let is = |copy: &str| path.strip_prefix(SCRIPT).and_then(|p| p.strip_prefix('/')) == Some(copy);
        Small { cars: self.cars && is(COPY), levels: self.levels.iter().filter(|x| is(&copy_path(x))).cloned().collect() }
    }
}

/// Where the copy of the archive `x` of `LEVELS` goes in `SCRIPT`.
pub fn copy_path(x: &str) -> String {
    format!("{COPIES}{}", x.rsplit('/').next().unwrap_or(x))
}

/// The archive in `LEVELS` that a file with the path `parts` in it goes into: how many of the parts name it, and its path
/// in lower case. None for a file that is in no archive there, or replaces one.
fn level_in<S: AsRef<str>>(parts: &[S]) -> Option<(usize, String)> {
    let n = 1 + parts.iter().position(|p| p.as_ref().to_ascii_lowercase().ends_with(".rpf"))?;
    let path = parts[..n].iter().map(|p| p.as_ref().to_ascii_lowercase()).collect::<Vec<_>>().join("/");
    (n < parts.len()).then_some((n, path))
}

/// `level_in` of the mod file `f`.
pub fn level_of(f: &str) -> Option<String> {
    let parts: Vec<&str> = f.split('/').collect();
    Some(level_in(parts.split_first().filter(|p| p.0.eq_ignore_ascii_case(LEVELS))?.1)?.1)
}

/// These can't go into copies: `CHANGES` does not name each of them exactly once, or something a copy needs is not as in
/// the game. They go into the archive they are in then.
#[derive(Debug)]
pub struct NoLine(pub Small);

impl std::fmt::Display for NoLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.cars {
            return write!(f, "{CHANGES}/{CHANGE_SET} does not name {} exactly once, or a mod has a file where its copy goes", crate::newcar::METADATA);
        }
        let x = self.0.levels.iter().map(|x| format!("{LEVELS}/{x}")).collect::<Vec<_>>().join(", ");
        write!(f, "{CHANGES} does not name {x} exactly once, or a mod has a file where the copy goes")
    }
}

/// The error of the car lists.
fn no_cars() -> NoLine {
    NoLine(Small { cars: true, ..Small::default() })
}

impl std::error::Error for NoLine {}

/// The path of the car lists in `packs.rpf`.
fn car_lists() -> &'static str {
    crate::newcar::METADATA.split_once('/').unwrap().1
}

/// Changes the one line of the change set in `a` (`CHANGES`) that names the game's car lists: it names their copy. The
/// change set can be one a mod changed already (in `changes`).
fn point_at_copy(ctx: &Ctx, a: &Archive, changes: &mut Vec<(String, write::Change)>, edits: &write::Edits, stored: bool) -> Result<()> {
    let e = a.entries.iter().find(|e| ctx.names_entry(CHANGE_SET, e)).ok_or_else(no_cars)?;
    let key = (e.name, e.ty);
    ensure!(!edits.delete.contains(&key) && !edits.rename.iter().any(|r| r.0 == key), no_cars());
    let given = changes.iter().position(|c| (c.1.name, c.1.ty) == key);
    let bytes = match given {
        Some(i) => std::mem::take(&mut changes[i].1.bytes),
        None => a.read(&ctx.exe, e)?,
    };
    let (old, new) = (format!("$(target)/{}", car_lists()), format!("$(target)/{COPY}"));
    let at: Vec<usize> = bytes.windows(old.len()).enumerate().filter(|(_, w)| w.eq_ignore_ascii_case(old.as_bytes())).map(|(i, _)| i).collect();
    let [at] = at[..] else { bail!(no_cars()) };
    let bytes = [&bytes[..at], new.as_bytes(), &bytes[at + old.len()..]].concat();
    match given {
        Some(i) => changes[i].1.bytes = bytes,
        None => changes.push((format!("{}/{}", a.label, ctx.name(e)), write::Change { virt: None, name: e.name, hash32: e.hash32, ty: e.ty, bytes, raw: e.ty == Some(0) || stored })),
    }
    Ok(())
}

/// Where `text` names one of `levels`: which one, at which byte, and whether as the game's lists do
/// (`<Name>platform:/levels/...rpf</Name>`), so that another path can stand there.
fn named_in<'a>(text: &[u8], levels: &'a BTreeSet<String>) -> Vec<(&'a str, usize, bool)> {
    const FOLDER: &[u8] = b"levels";
    let mut out = Vec::new();
    for (i, w) in text.windows(FOLDER.len() + 1).enumerate() {
        if !matches!(w[0], b'l' | b'L') || !matches!(w[FOLDER.len()], b'/' | b'\\') || !w[..FOLDER.len()].eq_ignore_ascii_case(FOLDER) {
            continue;
        }
        let len = text[i..].iter().position(|c| !c.is_ascii_graphic() || b"<>\"'".contains(c)).unwrap_or(text.len() - i);
        let path = &text[i..i + len];
        let lower: String = path.iter().map(|&c| if c == b'\\' { '/' } else { c.to_ascii_lowercase() as char }).collect();
        for (j, x) in lower.match_indices(".rpf") {
            if let Some(x) = levels.get(&lower[..j + x.len()]) {
                let plain = x.len() == len && !path.contains(&b'\\') && text.get(i + len) == Some(&b'<');
                let after = |p: &str| i >= p.len() && text[i - p.len()..i].eq_ignore_ascii_case(p.as_bytes());
                out.push((x.as_str(), i, plain && (after("platform:/") || after("$(target)/"))));
            }
        }
    }
    out
}

/// Whether `text`, a file of `CHANGES`, names an archive that `small` has a copy of: the name of the copy goes there.
pub fn names_levels(text: &[u8], small: &Small) -> bool {
    !small.levels.is_empty() && !named_in(text, &small.levels).is_empty()
}

/// Changes the line that names each of `levels`, in whichever list of `a` (`CHANGES`) it is: it names the copy. A list can
/// be one a mod changed or added (in `changes`).
fn point_at_levels(ctx: &Ctx, a: &Archive, changes: &mut Vec<(String, write::Change)>, edits: &write::Edits, stored: bool, levels: &BTreeSet<String>) -> Result<()> {
    // (a list that is taken out or gets another name: what it names is then named nowhere, and goes the other way)
    let given: BTreeSet<_> = changes.iter().map(|c| (c.1.name, c.1.ty)).chain(edits.delete.iter().copied()).chain(edits.rename.iter().map(|r| r.0)).collect();
    for e in a.entries.iter().filter(|e| !given.contains(&(e.name, e.ty)) && !a.is_archive(e)) {
        // (one that can't be read names nothing)
        let Ok(bytes) = a.read(&ctx.exe, e) else { continue };
        if !named_in(&bytes, levels).is_empty() {
            changes.push((format!("{}/{}", a.label, ctx.name(e)), write::Change { virt: None, name: e.name, hash32: e.hash32, ty: e.ty, bytes, raw: e.ty == Some(0) || stored }));
        }
    }
    let mut at: BTreeMap<&str, Vec<(usize, usize, bool)>> = levels.iter().map(|x| (x.as_str(), Vec::new())).collect();
    for (n, c) in changes.iter().enumerate() {
        for (x, i, plain) in named_in(&c.1.bytes, levels) {
            at.get_mut(x).unwrap().push((n, i, plain));
        }
    }
    let no: BTreeSet<String> = at.iter().filter(|(_, l)| !matches!(l[..], [(_, _, true)])).map(|(x, _)| x.to_string()).collect();
    ensure!(no.is_empty(), NoLine(Small { cars: false, levels: no }));
    let mut lines: Vec<(usize, usize, &str)> = at.into_iter().map(|(x, l)| (l[0].0, l[0].1, x)).collect();
    // from the end, so the places before one stay as they are
    lines.sort_by_key(|l| std::cmp::Reverse((l.0, l.1)));
    for (n, i, x) in lines {
        changes[n].1.bytes.splice(i..i + x.len(), copy_path(x).into_bytes());
    }
    Ok(())
}

/// Takes the files that go into the car lists out of `plan`: their paths in the lists.
fn take_cars(plan: &mut Plan) -> Vec<(Vec<String>, PathBuf)> {
    let inner: Vec<&str> = car_lists().split('/').collect();
    let Some(packs) = plan.get_mut("packs.rpf") else { return Vec::new() };
    let is_car = |parts: &[String]| parts.len() > inner.len() && parts.iter().zip(&inner).all(|(p, i)| p.eq_ignore_ascii_case(i));
    let (cars, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut packs.2).into_iter().partition(|f| is_car(&f.0));
    packs.2 = rest;
    if packs.2.is_empty() {
        plan.remove("packs.rpf");
    }
    cars.into_iter().map(|(parts, file)| (parts[inner.len()..].to_vec(), file)).collect()
}

/// Takes the files that go into one of `levels` out of `plan`: by that archive, their paths in it.
fn take_levels(plan: &mut Plan, levels: &BTreeSet<String>) -> BTreeMap<String, Vec<(Vec<String>, PathBuf)>> {
    let mut out: BTreeMap<String, Vec<_>> = BTreeMap::new();
    let Some(all) = plan.get_mut(LEVELS) else { return out };
    for (parts, file) in std::mem::take(&mut all.2) {
        match level_in(&parts).filter(|(_, x)| levels.contains(x)) {
            Some((n, x)) => out.entry(x).or_default().push((parts[n..].to_vec(), file)),
            None => all.2.push((parts, file)),
        }
    }
    if all.2.is_empty() {
        plan.remove(LEVELS);
    }
    out
}

/// The archive `e` of `a` with `files` in it, as the entry `to` of `SCRIPT`, and how many changes that is.
fn copy_with(ctx: &Ctx, a: &Archive, e: &rpf::Entry, files: Vec<(Vec<String>, PathBuf)>, to: &str, stored: bool, folders: &[PathBuf]) -> Result<(usize, (String, write::Change))> {
    let inner = a.nested(&ctx.exe, e, &ctx.name(e))?;
    let mut r = Report { stored, folders: folders.to_vec(), ..Report::default() };
    let mut bytes = Vec::new();
    let n = rebuild(ctx, &inner, files, Some(&mut bytes), &mut r);
    // (a note would say that the game's archive is rebuilt: only this copy is, and `SCRIPT` around it has a note of its own)
    r.notes.clear();
    print_warnings(&r);
    if n.is_ok() && !r.errors.is_empty() {
        bail!("{}", r.errors.join("\n"));
    }
    Ok((n?, as_copy(ctx, e, to, bytes)))
}

/// The entry `to` of `SCRIPT`, a copy of the archive `e` that holds `bytes`.
fn as_copy(ctx: &Ctx, e: &rpf::Entry, to: &str, bytes: Vec<u8>) -> (String, write::Change) {
    let (name, ty, hash32) = added_name(ctx, to);
    (format!("{SCRIPT}/{to}"), write::Change { virt: None, name, hash32, ty: ty.or(e.ty), bytes, raw: true })
}

/// The game's car lists with `files` in them, as the entry `COPY` of `SCRIPT`, and how many changes that is.
fn car_copy(ctx: &Ctx, game: &Path, files: Vec<(Vec<String>, PathBuf)>, stored: bool, folders: &[PathBuf]) -> Result<(usize, (String, write::Change))> {
    let (packs, i) = stock_cars(ctx, game)?;
    copy_with(ctx, &packs, &packs.entries[i], files, COPY, stored, folders)
}

/// The game's car lists in its `packs.rpf`.
fn stock_cars(ctx: &Ctx, game: &Path) -> Result<(Archive, usize)> {
    let packs = Archive::open(&ctx.exe, &game.join("packs.rpf"))?;
    let i = packs.entries.iter().position(|e| ctx.names_entry(car_lists(), e) && packs.is_archive(e)).ok_or_else(no_cars)?;
    Ok((packs, i))
}

/// The archive `x` in the game's `LEVELS`, which is open as `stock`.
fn level_entry<'a>(ctx: &Ctx, stock: Option<&'a Archive>, x: &str) -> Option<(&'a Archive, &'a rpf::Entry)> {
    let a = stock?;
    Some((a, a.entries.iter().find(|e| ctx.names_entry(x, e) && a.is_archive(e))?))
}

/// What a build writes, found out before it writes anything (`parts`).
struct Parts {
    /// the archives and stores, with the files that go right into each
    plan: Plan,
    /// what is left out, and why
    left: Vec<String>,
    /// the files that go into a copy of the car lists, and those that go into copies of archives in `LEVELS`
    cars: Vec<(Vec<String>, PathBuf)>,
    levels: BTreeMap<String, Vec<(Vec<String>, PathBuf)>>,
    /// what those copies are of
    copies: Small,
    /// the game's `LEVELS`, when there is a copy from it
    stock: Option<Archive>,
}

fn parts(ctx: &Ctx, game: &Path, files: Vec<(String, PathBuf)>, small: &Small) -> Result<Parts> {
    let (mut plan, left) = plan(game, files);
    ensure!(!plan.is_empty(), NOTHING);
    let cars = if small.cars { take_cars(&mut plan) } else { Vec::new() };
    let levels = take_levels(&mut plan, &small.levels);
    let copies = Small { cars: !cars.is_empty(), levels: levels.keys().cloned().collect() };
    if copies.any() {
        for x in [CHANGES, SCRIPT] {
            ensure!(game.join(x).is_file(), NoLine(copies.clone()));
            plan.entry(x.to_string()).or_insert_with(|| (game.join(x), x.to_string(), Vec::new()));
        }
    }
    let stock = if levels.is_empty() { None } else { Some(Archive::open(&ctx.exe, &game.join(LEVELS))?) };
    // (before the long part, as the lines in `CHANGES`)
    // (two of one name would be one copy)
    let alone = |x: &str| copy_path(x) != COPY && levels.keys().filter(|y| copy_path(y) == copy_path(x)).count() == 1;
    let no: BTreeSet<String> = levels.keys().filter(|x| level_entry(ctx, stock.as_ref(), x).is_none() || !alone(x)).cloned().collect();
    ensure!(no.is_empty(), NoLine(Small { cars: false, levels: no }));
    Ok(Parts { plan, left, cars, levels, copies, stock })
}

/// The archives and stores `build_as` writes for the same `files` and `small`, or the same `NoLine` error, and nothing is
/// written. For copies it goes through the two archives they change as the build does, without the copies' contents.
pub fn would_build(ctx: &Ctx, game: &Path, files: Vec<(String, PathBuf)>, small: &Small) -> Result<Vec<String>> {
    let folders = folders(&files);
    let Parts { plan, copies, levels, stock, .. } = parts(ctx, game, files, small)?;
    for key in [CHANGES, SCRIPT].into_iter().filter(|_| copies.any()) {
        let (archive, _, files) = &plan[key];
        let mut r = Report { folders: folders.clone(), copies: copies.clone(), ..Report::default() };
        if key == CHANGES {
            r.point = copies.clone();
        } else {
            if copies.cars {
                let (packs, i) = stock_cars(ctx, game)?;
                r.add.push(as_copy(ctx, &packs.entries[i], COPY, Vec::new()));
            }
            r.add.extend(levels.keys().filter_map(|x| Some(as_copy(ctx, level_entry(ctx, stock.as_ref(), x)?.1, &copy_path(x), Vec::new()))));
        }
        // (what is wrong with the files themselves is for `check_own`)
        rebuild(ctx, &Archive::open(&ctx.exe, archive)?, files.clone(), None, &mut r)?;
    }
    Ok(plan.into_values().map(|p| p.1).collect())
}

/// Every archive and store `files` go into, written beside its place under `out` and read back; on any
/// error none of them is left, nor a folder made for them, and nothing in `out` has changed (`commit` puts them in place).
/// `goes` says what `out` is (`make_folder`).
pub fn build(ctx: &Ctx, game: &Path, files: Vec<(String, PathBuf)>, out: &Path, stored: bool, goes: Dest) -> Result<Vec<Built>> {
    build_as(ctx, game, files, out, stored, goes, &Small::default())
}

/// `build`; the files that go into what `small` has go into copies of that. A `NoLine` error says for which of it that
/// can't be done, and then nothing was written.
pub fn build_as(ctx: &Ctx, game: &Path, files: Vec<(String, PathBuf)>, out: &Path, stored: bool, goes: Dest, small: &Small) -> Result<Vec<Built>> {
    build_from(ctx, game, files, out, stored, goes, small, None)
}

/// Waits for the archive that is on its way to the disk, if one is.
fn settled(last: &mut Option<std::thread::ScopedJoinHandle<Result<()>>>) -> Result<()> {
    last.take().map_or(Ok(()), |t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
}

/// `build_as`; `real` is the game folder when `game` stands in for it with nested archives taken out (`loose_from`): the
/// audio bank table is in the archive around them, so it's read from there.
#[allow(clippy::too_many_arguments)]
fn build_from(ctx: &Ctx, game: &Path, files: Vec<(String, PathBuf)>, out: &Path, stored: bool, goes: Dest, small: &Small, real: Option<&Path>) -> Result<Vec<Built>> {
    let folders = folders(&files);
    let Parts { mut plan, left, mut cars, mut levels, copies, stock } = parts(ctx, game, files, small)?;
    let in_stock = |x: &str| level_entry(ctx, stock.as_ref(), x);
    print_warnings(&Report { warnings: left, ..Report::default() });
    let mut built: Vec<Built> = Vec::new();
    let mut made: Vec<PathBuf> = Vec::new();
    // what a disk takes to have an archive for good is time the next one is made in: each is read back on its own thread
    let r = std::thread::scope(|s| -> Result<()> {
        // (`CHANGES` first, so a line that is not there is found before the long part)
        let parts = plan.len();
        let first = plan.remove_entry(CHANGES);
        let mut last: Option<std::thread::ScopedJoinHandle<Result<()>>> = None;
        let mut one = |part: usize, key: String, archive: PathBuf, rel: String, files: Vec<(Vec<String>, PathBuf)>| -> Result<Option<(std::fs::File, PathBuf)>> {
            let dest = out.join(&rel);
            make_folder(&dest, game, &rel, goes, &mut made)?;
            let mut r = Report { stored, folders: folders.clone(), copies: copies.clone(), ..Report::default() };
            if key == CHANGES {
                r.point = copies.clone();
            }
            let n = files.len();
            let tmp = crate::mods::partial(&dest);
            built.push(Built { rel: rel.clone(), tmp: tmp.clone(), dest, files: n, signed: false });
            if is_store(&rel) {
                store(&archive, &rel, files, Some(&tmp), &mut r)?;
                return Ok(None);
            }
            let a = Archive::open(&ctx.exe, &archive)?;
            if let Some((real, k)) = real.zip(rel.to_ascii_lowercase().find(".rpf/")) {
                r.table = bank_table(ctx, &Archive::open(&ctx.exe, &real.join(&rel[..k + 4]))?)?;
            }
            let mut more = 0;
            if key == SCRIPT {
                let mut all = Vec::new();
                if copies.cars {
                    all.push(car_copy(ctx, game, std::mem::take(&mut cars), stored, &folders)?);
                }
                for (x, files) in std::mem::take(&mut levels) {
                    let (a, e) = in_stock(&x).unwrap();
                    all.push(copy_with(ctx, a, e, files, &copy_path(&x), stored, &folders)?);
                }
                for (n, copy) in all {
                    r.add.push(copy);
                    more += n.saturating_sub(1);
                }
            }
            let to = crate::mods::new_file(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
            let size = std::fs::metadata(&archive).map_or(0, |m| m.len());
            let mut f = std::io::BufWriter::new(crate::said::Progress::new(to, &rel, (part + 1, parts), size));
            let n = rebuild(ctx, &a, files, Some(&mut f), &mut r);
            print_warnings(&r);
            if n.is_ok() && !r.errors.is_empty() {
                bail!("{}", r.errors.join("\n"));
            }
            built.last_mut().unwrap().files = n? + more;
            // in place, and so is every archive in it that changed: a nested one rebuilt fails its own check
            built.last_mut().unwrap().signed = r.in_place.contains(&a.label) && !r.rebuilt;
            #[cfg(test)]
            tests::archive_written();
            Ok(Some((f.into_inner().map_err(|e| e.into_error())?.to, tmp)))
        };
        for (part, (key, (archive, rel, files))) in first.into_iter().chain(plan).enumerate() {
            let new = one(part, key, archive, rel, files);
            // the one before it is told of first, and at most one is on its way to the disk
            settled(&mut last)?;
            if let Some((f, tmp)) = new? {
                last = Some(s.spawn(move || {
                    f.sync_all()?;
                    drop(f);
                    // as it is on disk: a map of an earlier file of this path would be read otherwise
                    open_unmapped(ctx, &tmp).context("reading back the archive written").map(drop)
                }));
            }
        }
        settled(&mut last)?;
        // they are put in place by name
        built.sort_by_key(|b| b.rel.to_ascii_lowercase());
        Ok(())
    });
    if let Err(e) = r {
        drop_built(&built);
        for d in made.iter().rev() {
            crate::mods::remove_folder(d);
        }
        return Err(e);
    }
    Ok(built)
}

/// Removes what `build` wrote, when it is not put in place.
fn drop_built(built: &[Built]) {
    for b in built {
        let _ = std::fs::remove_file(&b.tmp);
    }
}

/// Removes what `build` wrote and `commit` did not put in place, when the change ends for any reason. (The names are never
/// used again.)
pub struct Unused(Vec<PathBuf>);

impl Unused {
    pub fn of(built: &[Built]) -> Self {
        Self(built.iter().map(|b| b.tmp.clone()).collect())
    }
}

impl Drop for Unused {
    fn drop(&mut self) {
        for tmp in &self.0 {
            let _ = std::fs::remove_file(tmp);
        }
    }
}

/// Who moves a file aside. A mod command lists its change in mods.json, so the next one knows whether the file goes back
/// or away (`State::tidy`). A plain `mod pack` lists nothing, so its files have a name of their own: only the next
/// `mod pack` into that folder puts them back (`bring_back`), and no mod command removes one.
#[derive(Clone, Copy)]
enum By {
    Mod,
    Pack,
}

impl By {
    fn mark(self) -> &'static str {
        match self {
            By::Mod => ".vicerpf-",
            By::Pack => ".vicerpf-pack-",
        }
    }

    /// Where `commit_as` keeps the file `p` it replaces or removes until the change is kept: a name only vicerpf gives,
    /// with the process ID in it. A plain `<name>.old` is never vicerpf's (versions before this one left some).
    fn aside(self, p: &Path) -> PathBuf {
        PathBuf::from(format!("{}{}{}.old", p.display(), self.mark(), std::process::id()))
    }

    /// The name of the file that `name` was moved aside from, when it is one `aside` gives.
    fn aside_of(self, name: &str) -> Option<&str> {
        let (of, id) = name.strip_suffix(".old")?.rsplit_once(self.mark())?;
        (!of.is_empty() && !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit())).then_some(of)
    }
}

/// `By::aside` of a mod command.
pub fn aside(p: &Path) -> PathBuf {
    By::Mod.aside(p)
}

/// `By::aside_of` of a mod command.
pub fn aside_of(name: &str) -> Option<&str> {
    By::Mod.aside_of(name)
}

/// `By::aside_of` of a plain `mod pack`.
pub fn pack_aside_of(name: &str) -> Option<&str> {
    By::Pack.aside_of(name)
}

/// Every file `p` was moved aside to (`By::aside`), by whichever process: this one's first, then the last written.
fn asides(p: &Path, by: By) -> Vec<PathBuf> {
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else { return Vec::new() };
    let named = |f: &std::fs::DirEntry| f.file_name().to_str().and_then(|n| by.aside_of(n)).is_some_and(|of| of == name);
    let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(named).map(|f| f.path()).filter(|f| f.is_file()).collect();
    let own = by.aside(p);
    let written = |f: &PathBuf| f.metadata().and_then(|m| m.modified()).ok();
    all.sort_by_key(|f| std::cmp::Reverse((f.file_name() == own.file_name(), written(f))));
    all
}

/// The file a mod command moved `p` aside to, if there is one.
pub fn aside_there(p: &Path) -> Option<PathBuf> {
    asides(p, By::Mod).into_iter().next()
}

/// Removes what a mod command moved `p` aside to: the change is kept.
pub fn drop_aside(p: &Path) {
    drop_as(p, By::Mod);
}

fn drop_as(p: &Path, by: By) {
    for a in asides(p, by) {
        let _ = std::fs::remove_file(a);
    }
}

/// What to say when `p` is missing and `<p>.old` is there, which vicerpf does not touch.
pub fn plain_old(p: &Path) -> Option<String> {
    let old = PathBuf::from(format!("{}.old", p.display()));
    (p.symlink_metadata().is_err() && old.is_file()).then(|| {
        format!("{} was not there, but {} is. An older vicerpf that was stopped may have left it. It was left as it is: if you need it, copy it to another folder and give it its old name.", p.display(), old.display())
    })
}

/// Puts back the archives a `mod pack` moved aside in the folders `built` goes to, when it was stopped before it put the new
/// ones there, and says so.
fn bring_back(built: &[Built]) -> Result<()> {
    let mut dirs: Vec<&Path> = built.iter().flat_map(|b| b.dest.ancestors().skip(1).take(b.rel.split('/').count())).collect();
    dirs.sort();
    dirs.dedup();
    for dir in dirs {
        let names: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|f| f.file_name().into_string().ok()).collect();
        for p in names.iter().filter_map(|n| pack_aside_of(n)).map(|of| dir.join(of)) {
            // (there: the new one is in place)
            let Some(a) = asides(&p, By::Pack).into_iter().next().filter(|_| p.symlink_metadata().is_err()) else { continue };
            crate::mods::patiently(|| std::fs::rename(&a, &p)).with_context(|| format!("putting back {} from {}: a command that was stopped had moved it", p.display(), a.display()))?;
            crate::mods::note(&mut Vec::new(), format!("put back {}: a command that was stopped had moved it to {}", p.display(), a.display()), "");
        }
    }
    for text in built.iter().filter_map(|b| plain_old(&b.dest)) {
        crate::mods::note(&mut Vec::new(), text, "warning: ");
    }
    Ok(())
}

/// Undoes `commit` for `dest`: the file kept aside goes back, and a file that was not there before (`had`
/// false) is removed.
pub fn put_back(dest: &Path, had: bool) -> std::io::Result<()> {
    if !had {
        return if dest.is_file() { crate::mods::patiently(|| std::fs::remove_file(dest)) } else { Ok(()) };
    }
    match aside_there(dest) {
        Some(a) => crate::mods::patiently(|| std::fs::rename(&a, dest)),
        None => Ok(()),
    }
}

/// `put_back` for each of `done`, whatever happens to the others: what to add to the error, a line for each one that
/// is not as it was. (Each that is had was moved aside, so one that isn't there any more is a failure here.)
fn put_all_back<'a>(done: impl Iterator<Item = (&'a Path, bool)>, by: By) -> String {
    done.filter_map(|(d, had)| {
        if !had {
            let e = put_back(d, false).err()?;
            return Some(format!("\n{} is new and could not be removed ({e})", d.display()));
        }
        let old = by.aside(d);
        if old.symlink_metadata().is_err() {
            return Some(format!("\n{} could not be put back: the old one was moved to {}, which is not there any more", d.display(), old.display()));
        }
        let e = crate::mods::patiently(|| std::fs::rename(&old, d)).err()?;
        Some(format!("\n{} could not be put back ({e}): the old one is {}", d.display(), old.display()))
    })
    .collect()
}

/// `put_all_back` for a commit that failed. `both`: where `SCRIPT` and `CHANGES` go, when it has them. A new `CHANGES` goes
/// first, and while it can't, all of them stay the new ones; the old one comes back last, and only when all the others did: it can
/// name a car that is in none of the new ones.
fn undo_commit(mut done: Vec<(&Path, bool)>, both: Option<(&Path, &Path)>, by: By) -> String {
    let Some((script, (changes, had))) = both.and_then(|(s, c)| Some((s, done.pop_if(|d| d.0 == c)?))) else { return put_all_back(done.into_iter(), by) };
    // (while the old one is moved aside, what is there is the new one)
    if let Err(e) = put_back(changes, false) {
        return format!("\n{} is new and could not be removed ({e}), so the others stay the new ones too", changes.display());
    }
    let (script, others): (Vec<_>, Vec<_>) = done.into_iter().partition(|d| d.0 == script);
    let stays = put_all_back(script.into_iter(), by);
    let left = put_all_back(others.into_iter(), by);
    let last = match had {
        true if stays.is_empty() && left.is_empty() => put_all_back([(changes, true)].into_iter(), by),
        true => format!("\n{} was not put back, because it goes with the old ones of the others: the old one is {}", changes.display(), by.aside(changes).display()),
        false => String::new(),
    };
    stays + &left + &last
}

/// Puts what `build` wrote in place, all or none (the mod loader never sees half an archive, nor half a
/// change): a file it replaces is moved aside first (`aside`), and when one cannot be put in place those
/// before it are put back. Returns their paths relative to the output folder; the files kept aside are
/// left for the caller to delete once the change is kept.
pub fn commit(ctx: &Ctx, built: Vec<Built>) -> Result<Vec<String>> {
    commit_as(ctx, built, By::Mod)
}

fn commit_as(ctx: &Ctx, mut built: Vec<Built>, by: By) -> Result<Vec<String>> {
    // `CHANGES` can name the copy in `SCRIPT`, and the game does not start when it names one that is not there: so it goes
    // out before `SCRIPT` is touched and comes in after it, and with one in place the other always is
    let both = matches!(by, By::Mod) && [CHANGES, SCRIPT].iter().all(|x| built.iter().any(|b| b.rel.eq_ignore_ascii_case(x)));
    if both {
        built.sort_by_key(|b| b.rel.eq_ignore_ascii_case(CHANGES));
    }
    let dest = |a: &str| built.iter().find(|b| both && b.rel.eq_ignore_ascii_case(a)).map(|b| b.dest.as_path());
    let pair = dest(SCRIPT).zip(dest(CHANGES));
    let mut ahead: Option<&Path> = built.last().map(|b| b.dest.as_path()).filter(|d| both && d.is_file());
    if let Some(d) = ahead {
        if let Err(e) = crate::mods::patiently(|| std::fs::rename(d, by.aside(d))) {
            drop_built(&built);
            return Err(e).with_context(|| format!("replacing {}", d.display()));
        }
    }
    let mut written = Vec::new();
    let mut done: Vec<(&Path, bool)> = Vec::new();
    for b in &built {
        let mut moved = ahead.take_if(|d| *d == b.dest).is_some();
        let had = moved || b.dest.is_file();
        let r = (|| {
            if had && !moved {
                crate::mods::patiently(|| std::fs::rename(&b.dest, by.aside(&b.dest)))?;
                moved = true;
            }
            crate::mods::patiently(|| std::fs::rename(&b.tmp, &b.dest))
        })();
        if let Err(e) = r {
            // this one only when it was moved aside
            let left = undo_commit(done.iter().copied().chain(moved.then_some((b.dest.as_path(), true))).chain(ahead.map(|d| (d, true))).collect(), pair, by);
            drop_built(&built);
            return Err(e).with_context(|| format!("replacing {}{left}", b.dest.display()));
        }
        done.push((&b.dest, had));
        if crate::quiet() {
        } else if ctx.json {
            crate::said::line(serde_json::json!({ (if is_store(&b.rel) { "store" } else { "archive" }): b.rel, "written": b.dest.display().to_string(), "files": b.files, "signed": b.signed }));
        } else {
            crate::said::line(format!("{}: {} files -> {}{}", b.rel, b.files, b.dest.components().collect::<PathBuf>().display(), if b.signed { " (in place: its signature still holds)" } else { "" }));
        }
        written.push(b.rel.clone());
    }
    if let Some(b) = built.first() {
        let root = b.dest.ancestors().nth(b.rel.split('/').count()).unwrap_or(Path::new("."));
        let list = root.join(SIGNED);
        if let Err(e) = signed_list(root, &[], &built) {
            // the folders made for them stay, and so does the list: it is written whole or not at all
            let left = undo_commit(done, pair, by);
            return Err(e).with_context(|| format!("writing {}{left}", list.display()));
        }
    }
    Ok(written)
}

/// The list of rebuilt files written in place, beside them: the mod loader leaves the game's signature check
/// on when every rebuilt file it finds is listed with its size and write time.
pub const SIGNED: &str = "vicerpf-signed.txt";

/// When a file was last written, as Windows counts it (FILETIME).
pub fn filetime(m: &std::fs::Metadata) -> Result<u64> {
    Ok(m.modified()?.duration_since(std::time::UNIX_EPOCH)?.as_nanos() as u64 / 100 + 116_444_736_000_000_000)
}

/// `root`'s list with `built` in it: each of them listed when written in place, else left out; `gone`
/// (taken away, no mod needs them) left out; the others' lines kept. A line is `<path>\t<size>\t<write time, FILETIME>`, the path as under `root`, lower case.
pub fn signed_list(root: &Path, gone: &[String], built: &[Built]) -> Result<()> {
    let p = root.join(SIGNED);
    let ours: Vec<String> = built.iter().map(|b| &b.rel).chain(gone).map(|r| r.to_ascii_lowercase()).collect();
    let mut lines: Vec<String> = std::fs::read_to_string(&p).unwrap_or_default().lines().filter(|l| l.split('\t').next().is_some_and(|r| !ours.contains(&r.to_string()))).map(String::from).collect();
    for b in built.iter().filter(|b| b.signed) {
        let m = std::fs::metadata(&b.dest)?;
        lines.push(format!("{}\t{}\t{}", b.rel.to_ascii_lowercase(), m.len(), filetime(&m)?));
    }
    lines.sort();
    if lines.is_empty() {
        let _ = std::fs::remove_file(&p);
        return Ok(());
    }
    crate::mods::write_whole(&p, &format!("{}-0.partial", std::process::id()), (lines.join("\n") + "\n").as_bytes())
}

/// `vicerpf mod check`: every problem `mod pack` would meet, without writing (and a missing loader in
/// `mods`, the mods folder it is for, when given). Fails when there are errors.
pub fn check(ctx: &Ctx, game: &Path, src: &Path, mods: Option<&Path>) -> Result<()> {
    if !check_to(ctx, game, src, mods, &mut std::io::stdout())? {
        std::process::exit(1);
    }
    Ok(())
}

/// `check`, with what it prints on stdout written to `out`: whether there are no errors.
pub(crate) fn check_to(ctx: &Ctx, game: &Path, src: &Path, mods: Option<&Path>, out: &mut dyn std::io::Write) -> Result<bool> {
    let (n, r) = check_report(ctx, game, src, mods)?;
    if ctx.json {
        let said = |k: &str| r.about.as_ref().and_then(|m| m[k].as_str()).filter(|t| !t.is_empty());
        let writes = match &r.writes {
            _ if !r.errors.is_empty() => Err("the mod has errors, so nothing would be installed"),
            _ if mods.is_none() => Err("this depends on the mods that are installed: give the mods folder with --mods"),
            Some(Ok(w)) => Ok(w.iter().map(crate::mods::writes::Written::json).collect::<Vec<_>>()),
            Some(Err(why)) => Err(why.as_str()),
            None => Err("it was not looked at"),
        };
        writeln!(out, "{}", serde_json::json!({ "name": said("name"), "version": said("version"), "author": said("author"), "files": n, "errors": r.errors, "warnings": r.warnings, "writes": writes.as_ref().ok(), "writes_unknown": writes.as_ref().err() }))?;
    } else {
        print_warnings(&r);
        for e in &r.errors {
            eprintln!("error: {e}");
        }
        writeln!(out, "{n} files: {} errors, {} warnings", r.errors.len(), r.warnings.len())?;
    }
    Ok(r.errors.is_empty())
}

/// `check`'s findings, said nowhere: how many files the mod has, and its errors, warnings and notes.
pub fn check_report(ctx: &Ctx, game: &Path, src: &Path, mods: Option<&Path>) -> Result<(usize, Report)> {
    check_as(ctx, game, src, None, mods)
}

/// `check_report`, with the name an install gives another tool's package that has none (`foreign::convert`).
fn check_as(ctx: &Ctx, game: &Path, src: &Path, name: Option<(&str, &str)>, mods: Option<&Path>) -> Result<(usize, Report)> {
    let clean = |(n, mut r): (usize, Report)| {
        r.errors.iter_mut().chain(&mut r.warnings).for_each(|t| *t = crate::no_temp(std::mem::take(t)));
        (n, r)
    };
    crate::mods::there(src)?;
    // a zip: checked as the mod folder `mod install` finds in it
    if src.is_file() {
        let tmp = vicerpf_core::temp::folder("check-zip")?;
        let r = match crate::mods::unzip(src, &tmp) {
            // refused for what is in it. A file that is no zip has no mod to check
            Err(e) if std::fs::File::open(src).is_ok_and(|z| zip::ZipArchive::new(z).is_ok()) => found(Err(e), None),
            r => r.and_then(|_| {
                let (dir, name, from) = crate::mods::package_in(&tmp, src)?;
                check_as(ctx, game, &dir, Some((&name, from)), mods).map(clean)
            }),
        };
        return r.with_context(|| format!("checking {}", src.display()));
    }
    let at = crate::mods::mod_or_self(src)?;
    if let Some(below) = at.strip_prefix(src).ok().filter(|b| !b.as_os_str().is_empty()) {
        let mut r = check_as(ctx, game, &at, name, mods)?;
        r.1.warnings.insert(0, format!("the mod is in the folder {} in there, so that is what was checked", below.display()));
        return Ok(r);
    }
    // another tool's package: checked as the mod folder `mod install` makes of it
    if crate::foreign::kind(src).is_some() {
        let tmp = vicerpf_core::temp::folder("foreign-check")?;
        let r = crate::foreign::convert(ctx, game, src, name, &tmp.join("mod"), &mut Vec::new());
        let r = r.and_then(|d| found(check_own(ctx, game, &d, name, true, mods).and_then(|r| r.with_context(|| format!("{} holds no files", src.display()))), Some(&d))).map(clean);
        return found(r, None);
    }
    match check_own(ctx, game, src, name, false, mods).transpose() {
        Some(r) => found(r, Some(src)),
        None => bail!("{} holds no files", src.display()),
    }
}

/// A mod that is refused is a finding like the others, so a launcher gets it as one. A file held open by another
/// program says nothing about the mod: that stays an error, with its own exit code. With the mod's folder `dir`, a refused
/// one still says which mod it is.
fn found(r: Result<(usize, Report)>, dir: Option<&Path>) -> Result<(usize, Report)> {
    let (n, mut r) = match r {
        Err(e) if !crate::held(&e) => (0, Report { errors: vec![crate::failure(&e).1], ..Default::default() }),
        r => r?,
    };
    if let Some(m) = dir.and_then(|d| crate::mods::manifest_json(d).ok()) {
        r.about = Some(m);
    }
    Ok((n, r))
}

/// Why `mod install` would refuse the mod folder `src` with the manifest `m`, apart from its files: for the pack that comes with
/// it (`mods::own`) and, with the mods folder `mods`, for what is in there.
fn cannot_go_in(game: &Path, src: &Path, m: &serde_json::Value, name: Option<(&str, &str)>, made: bool, mods: Option<&Path>) -> Result<Option<String>> {
    let pack = match if made { Ok(None) } else { own::find(src, own::beside(src, name)) } {
        Err(e) if crate::held(&e) => return Err(e),
        Err(e) => return Ok(Some(format!("{e:#}"))),
        Ok(p) => p,
    };
    match mods {
        Some(root) => crate::mods::refusal(game, root, src, pack.as_ref(), made, name.is_some()),
        None => Ok(own::wrong(m, pack.as_ref(), &[])),
    }
}

/// `check_as` of a mod folder of vicerpf's own. None when there is nothing in it. `made`: another tool's package was made into it.
fn check_own(ctx: &Ctx, game: &Path, src: &Path, name: Option<(&str, &str)>, made: bool, mods: Option<&Path>) -> Result<Option<(usize, Report)>> {
    // the name and the paths `mod install` would refuse are refused here too
    if let Ok(m) = crate::mods::manifest_json(src) {
        m["name"].as_str().map_or(Ok(()), crate::mods::check_name)?;
        m["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).try_for_each(|f| crate::mods::listed(src, f))?;
    }
    let mut r = Report::default();
    // what `mod install` refuses the manifest for
    if src.join(crate::mods::MANIFEST).is_file() {
        match crate::mods::manifest(src) {
            Err(e) => r.errors.push(format!("{e:#}")),
            Ok(m) => r.errors.extend(cannot_go_in(game, src, &m, name, made, mods)?),
        }
    }
    let list = match mod_files(src, &mut r.warnings) {
        Err(_) if !r.errors.is_empty() => Vec::new(),
        list => list?,
    };
    own::not_the_pack(&mut r.warnings);
    if list.is_empty() {
        if !r.errors.is_empty() {
            return Ok(Some((0, r)));
        }
        return Ok(None);
    }
    if let Ok(m) = crate::mods::manifest_json(src) {
        let (want, have) = (m["build"].as_str().unwrap_or_default().to_string(), crate::mods::game_build(game)?);
        if want != have {
            r.warnings.push(format!("the manifest says game version {want:?}, the game is {have}"));
        }
    }
    if let Some(m) = mods {
        r.warnings.extend(crate::mods::loader_warnings(m, list.iter().map(|(rel, _)| rel.as_str()), list.iter().any(|(rel, f)| crate::mods::adds_car(rel, f))));
    }
    let n = list.len();
    let (stream, list): (Vec<_>, Vec<_>) = list.into_iter().partition(|(rel, _)| crate::mods::streamed(rel).is_some());
    // a mod can be loose streamed files alone: then no archive is missing
    let streams = !stream.is_empty();
    for (rel, file) in stream {
        let name = crate::mods::streamed(&rel).unwrap_or(&rel);
        match std::fs::read(&file).map_err(anyhow::Error::from).and_then(|d| write::read_loose(&d).map(|(virt, body)| stream_problem(ctx, name, body, virt))) {
            Ok(why) => r.errors.extend(why.map(|why| format!("{rel}: {why}"))),
            Err(e) => r.errors.push(format!("{rel}: {e:#}. `vicerpf cat --loose` writes a file the loader takes")),
        }
    }
    r.folders = folders(&list);
    let (p, left) = plan(game, list);
    r.warnings.extend(left);
    if p.is_empty() && !streams {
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
    if let Some(root) = mods.filter(|_| ctx.json && r.errors.is_empty()) {
        r.writes = Some(crate::mods::writes::writes(ctx, game, root, src, made, name.is_some(), own::beside(src, name)).map_err(|e| crate::no_temp(format!("{e:#}"))));
    }
    Ok(Some((n, r)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    thread_local! {
        /// Called in this thread when `build` has read every file of an archive and written it beside its place.
        pub(crate) static WRITTEN: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    }

    pub(super) fn archive_written() {
        if let Some(f) = WRITTEN.take() {
            f();
        }
    }

    /// A length from a damaged table is an error, not that much memory.
    #[test]
    fn an_unmapped_file_is_not_read_past_its_end() {
        use vicerpf_core::rpf::Source;
        let p = std::env::temp_dir().join(format!("vicerpf-unmapped-{}", std::process::id()));
        std::fs::write(&p, [7u8; 32]).unwrap();
        let f = Unmapped(p.clone());
        assert_eq!(f.read_at(16, 16).unwrap(), [7; 16]);
        for (off, len) in [(0, 1usize << 44), (16, 17), (u64::MAX, 2)] {
            let err = format!("{:#}", f.read_at(off, len).unwrap_err());
            assert!(err.contains("past the end"), "{err}");
        }
        std::fs::remove_file(&p).unwrap();
    }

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
        // only files inside nested archives, and a readme beside them: the readme is left out
        std::fs::remove_dir_all(src.join("common.rpf")).unwrap();
        std::fs::write(src.join("readme.txt"), b"hello").unwrap();
        let out = tmp.join("out-readme");
        assert_eq!(pack_loose(&ctx, &dir, &src, &out).unwrap(), ["platform/data/credits/credits.rpf", "platform/data/lang/german_final.rpf"]);
        assert!(!out.join("readme.txt").exists());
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

    /// A whole GTA V handling.meta (`gta5 handling --game`) checks and packs loose (VICERPF_GAME_DIR): a same name, a
    /// guess, two for one car, a bike, a car GTA VI doesn't have, one with no records and a pair, each value read back.
    #[test]
    #[ignore]
    fn a_whole_gta5_handling_packs_loose() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let tmp = std::env::temp_dir().join(format!("vicerpf-handling-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let car = |name: &str, mass: u32, sub: &str| format!("<Item type=\"CHandlingData\"><handlingName>{name}</handlingName><fMass value=\"{mass}\" /><fBrakeForce value=\"0.4321\" /><SubHandlingData>{sub}</SubHandlingData></Item>");
        let bike = "<Item type=\"CBikeHandlingData\" />";
        let cars = [car("BANSHEE", 1501, ""), car("COMET3", 1502, ""), car("COMET", 1503, ""), car("NIGHTBLADE", 304, bike), car("NOSUCHCAR", 1505, ""), car("POLICE", 1506, ""), car("MYCAR", 1507, "")];
        std::fs::create_dir_all(&tmp).unwrap();
        let meta = tmp.join("handling.meta");
        std::fs::write(&meta, format!("<CHandlingDataMgr><HandlingData>{}</HandlingData></CHandlingDataMgr>", cars.concat())).unwrap();
        let mods = tmp.join("mod");
        let pairs = ["MYCAR=baller8".to_string()];
        crate::handling::print(&ctx, &dir, &meta, &mods, false, &pairs).unwrap();
        assert_eq!(std::fs::read_dir(mods.join("data.rpf/data")).unwrap().count(), 1, "only the patch is left there");
        check(&ctx, &dir, &mods, None).unwrap();
        assert_eq!(pack_loose(&ctx, &dir, &mods, &tmp.join("out")).unwrap(), ["platform/data/vehiclehandling.zmt"]);
        let (a, e) = ctx.open(&format!("{}/data.rpf/data/vehiclehandling.zmt", dir.to_string_lossy().replace('\\', "/"))).unwrap();
        let xml = |b: &[u8]| crate::pso::to_xml(b, 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap();
        let old = xml(&a.read(&ctx.exe, &e.unwrap()).unwrap());
        let new = xml(&std::fs::read(tmp.join("out/platform/data/vehiclehandling.zmt")).unwrap());
        let c = crate::handling::convert(&std::fs::read_to_string(&meta).unwrap(), &old, false, &pairs).unwrap();
        let went: Vec<_> = c.matched.iter().map(|m| (m.from.as_str(), m.to.to_lowercase(), m.guess)).collect();
        assert_eq!(went, [("BANSHEE", "banshee".into(), false), ("COMET", "comet7".into(), true), ("NIGHTBLADE", "nightblade2".into(), true), ("MYCAR", "baller8".into(), false)]);
        assert_eq!(c.skipped.iter().map(|s| (s.from.as_str(), s.why)).collect::<Vec<_>>(), [("COMET3", "taken"), ("NOSUCHCAR", "no_match"), ("POLICE", "no_records")]);
        // (name, mass) of every car with a mass of its own
        let masses = |xml: &str| -> Vec<(String, String)> {
            let doc = roxmltree::Document::parse(xml).unwrap();
            let text = |n: roxmltree::Node, t: &str| n.children().find(|c| c.has_tag_name(t)).and_then(|c| c.text()).unwrap_or("").to_lowercase();
            doc.descendants()
                .filter(|n| n.attribute("type") == Some("_0x90779A14"))
                .flat_map(|n| n.descendants().filter(|r| r.attribute("type") == Some("_0xB4E0F8B0")).map(|r| (text(n, "_0x93DB5464"), text(r, "_0x23762435"))).collect::<Vec<_>>())
                .collect()
        };
        let (was, is) = (masses(&old), masses(&new));
        assert_eq!(was.len(), is.len());
        // the file has the names as hashes
        let want: std::collections::HashMap<String, &str> = [("banshee", "1501"), ("comet7", "1503"), ("nightblade2", "304"), ("baller8", "1507")].iter().map(|(n, m)| (format!("0x{:08x}", vicerpf_core::hash::joaat(n)), *m)).collect();
        assert_eq!(was.iter().filter(|w| want.contains_key(&w.0)).count(), 4);
        for (w, i) in was.iter().zip(&is) {
            assert_eq!((i.0.as_str(), i.1.as_str()), (w.0.as_str(), want.get(&w.0).copied().unwrap_or(&w.1)));
        }
        // nothing but the four cars' values changed: a mass and a brake force each
        assert_eq!(old.lines().count(), new.lines().count());
        assert!(old.lines().zip(new.lines()).filter(|(o, n)| o != n).count() <= 8);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A new prop in a new archive (VICERPF_GAME_DIR), as `repack --only --like` makes it: a stock billboard under a
    /// name of its own gets the stock's texture list by itself, and its other columns. And every texture
    /// vicerpf would list for the archive's own models is in the game's list for them.
    #[test]
    #[ignore]
    fn a_new_prop_gets_its_texture_list() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let at = format!("{}/levels.rpf/levels/americas/props/roadside/am_billboards.rpf", dir.to_string_lossy().replace('\\', "/"));
        let (a, _) = ctx.open(&at).unwrap();
        let lists = a.texture_lists(&ctx.exe).unwrap();
        let mut same = 0;
        for (e, l) in a.entries.iter().zip(&lists).filter(|(e, _)| e.virt > 0) {
            let l = l.clone().unwrap_or_default();
            let ours = crate::model::listed_textures(&a.read(&ctx.exe, e).unwrap(), e.virt as usize).unwrap();
            // the game's may hold a few more, which are nowhere in the model's file (1 to 5 on 19 of these 64)
            assert!(ours.iter().all(|t| l.contains(t)), "{}", ctx.name(e));
            same += (ours.len() == l.len()) as usize;
        }
        assert_eq!((same, a.entries.len()), (45, 64));
        let stock = a.entries.iter().position(|e| ctx.names_entry("prefab_am_billboard_l_10a.zdr", e)).unwrap();
        let e = &a.entries[stock];
        let bytes = a.read(&ctx.exe, e).unwrap();
        let (name, ty, hash32) = write::naming(&ctx.exe, "vh_test_billboard.zdr");
        let changes = || vec![write::Change { virt: Some(e.virt), name, hash32, ty, bytes: bytes.clone(), raw: false }];
        let mut edits = write::Edits { delete: a.entries.iter().map(|e| (e.name, e.ty)).collect(), like: vec![((name, ty), (e.name, e.ty))], ..Default::default() };
        texture_lists(&ctx, &a, changes().iter(), &mut edits, &|i| i.to_string()).unwrap();
        let out = std::env::temp_dir().join(format!("vicerpf-newprop-{}.rpf", std::process::id()));
        write::rebuild_edits(&ctx.exe, &a, changes(), &edits, &mut std::fs::File::create(&out).unwrap()).unwrap();
        let n = Archive::open(&ctx.exe, &out).unwrap();
        assert_eq!((n.entries.len(), n.entries[0].name, n.entries[0].virt), (1, name, e.virt));
        assert_eq!(n.read(&ctx.exe, &n.entries[0]).unwrap(), bytes);
        assert_eq!(n.texture_lists(&ctx.exe).unwrap()[0], lists[stock]);
        let floats = |a: &Archive, i: usize| {
            let (toc, raws) = a.raw_toc(&ctx.exe).unwrap();
            let v = &raws[i].iter().find(|v| v.0 == rpf::ARRAY_COLUMNS[4]).unwrap().1;
            let o = u32::from_le_bytes(v[..4].try_into().unwrap()) as usize;
            toc[o..o + 16].to_vec()
        };
        assert_eq!(floats(&n, 0), floats(&a, stock));
        let _ = std::fs::remove_file(out);
    }

    /// A new model in a mod folder, against a copy of the game's archive of billboards (VICERPF_GAME_DIR): `mod pack`
    /// writes its texture list, and a `.like` file gives it the stock entry's; a model that names other textures gets
    /// them listed, one that names the same leaves the list alone and the archive is written in place; `--loose` puts
    /// the new model in stream/ with its header; a `.like` file with nothing to do says why.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored"]
    fn a_mod_adds_a_model_with_its_texture_list() {
        let Some((tmp, ctx)) = crate::tests::billboards("newmodel") else { return };
        let (game, src) = (tmp.join("game"), tmp.join("mod"));
        let a = Archive::open(&ctx.exe, &game.join("common.rpf")).unwrap();
        let lists = a.texture_lists(&ctx.exe).unwrap();
        let ours = |i: usize| {
            let mut l = crate::model::listed_textures(&a.read(&ctx.exe, &a.entries[i]).unwrap(), a.entries[i].virt as usize).unwrap();
            l.sort_unstable();
            l
        };
        let loose = |i: usize| {
            let e = &a.entries[i];
            write::loose_resource(&a.resource_location(&ctx.exe, e).unwrap(), &a.read(&ctx.exe, e).unwrap(), Some(e.virt)).unwrap()
        };
        let stock = a.entries.iter().position(|e| ctx.names_entry("prefab_am_billboard_l_10a.zdr", e)).unwrap();
        // a model whose list has all the model names and more, so the two ways to a list differ (a list without one of
        // the model's textures is not kept, .like or not)
        let more = (0..a.entries.len()).find(|&i| i != stock && a.entries[i].virt > 0 && lists[i].as_ref().is_some_and(|l| l.len() > ours(i).len() && ours(i).iter().all(|t| l.contains(t)))).unwrap();
        let put = |files: &[(&str, &[u8])]| {
            let _ = std::fs::remove_dir_all(&src);
            std::fs::create_dir_all(src.join("common.rpf")).unwrap();
            for (n, b) in files {
                std::fs::write(src.join("common.rpf").join(n), b).unwrap();
            }
        };
        // a folder a pack: `Archive::open` keeps each path's file open, so a second pack to one path reads as the first
        let packs = std::cell::Cell::new(0);
        let pack = || {
            packs.set(packs.get() + 1);
            let out = tmp.join(format!("out{}", packs.get()));
            let (n, r) = check_report(&ctx, &game, &src, None).unwrap();
            assert!(n > 0 && r.errors.is_empty(), "{:?}", r.errors);
            pack_report(&ctx, &game, &src, &out, false).unwrap();
            Archive::open(&ctx.exe, &out.join("common.rpf")).unwrap()
        };
        let list = |n: &Archive, name: u64| {
            let i = n.entries.iter().position(|e| e.name == name).unwrap();
            let mut l = n.texture_lists(&ctx.exe).unwrap()[i].clone().unwrap();
            l.sort_unstable();
            l
        };
        let sorted = |i: usize| {
            let mut l = lists[i].clone().unwrap();
            l.sort_unstable();
            l
        };
        let new = write::naming(&ctx.exe, "vh_test_billboard.zdr").0;
        let hex = format!("{:016x}.zdr", a.entries[more].name);

        // the list by itself, and the other entries keep theirs
        put(&[("vh_test_billboard.zdr", &loose(more))]);
        let n = pack();
        assert_eq!((n.entries.len(), list(&n, new)), (a.entries.len() + 1, ours(more)));
        assert_eq!(list(&n, a.entries[stock].name), sorted(stock));

        // the stock entry's columns with .like, the new entry named by its hash too
        put(&[("vh_test_billboard.zdr", &loose(more)), ("vh_test_billboard.zdr.like", hex.as_bytes())]);
        assert_eq!(list(&pack(), new), sorted(more));
        put(&[("0123456789abcdef.zdr", &loose(more)), ("0123456789abcdef.zdr.like", hex.as_bytes())]);
        assert_eq!(list(&pack(), 0x0123_4567_89AB_CDEF), sorted(more));

        // loose: the new model in stream/, as cat --loose writes it, and nothing below the mount
        let lo = tmp.join("loose");
        assert_eq!(pack_loose(&ctx, &game, &src, &lo).unwrap(), ["stream/0123456789abcdef.zdr"]);
        assert_eq!(std::fs::read(lo.join("stream/0123456789abcdef.zdr")).unwrap(), loose(more));

        // a replacement that names the same textures: in place, no list written; one that names others gets them
        let name = "prefab_am_billboard_l_10a.zdr";
        let edits = |i: usize| {
            let (e, m) = (&a.entries[stock], &a.entries[i]);
            let c = write::Change { virt: Some(m.virt), name: e.name, hash32: e.hash32, ty: e.ty, bytes: a.read(&ctx.exe, m).unwrap(), raw: false };
            let mut edits = write::Edits::default();
            texture_lists(&ctx, &a, [&c].into_iter(), &mut edits, &|i| i.to_string()).unwrap();
            edits.textures
        };
        assert!(edits(stock).is_empty());
        put(&[(name, &loose(stock))]);
        let one = |a: &Archive, file: &str, out: Option<&mut dyn std::io::Write>| {
            let mut r = Report::default();
            let _ = rebuild(&ctx, a, vec![(vec![file.into()], src.join("common.rpf").join(file))], out, &mut r);
            r
        };
        let r = one(&a, name, Some(&mut Vec::new()));
        assert!(r.errors.is_empty() && !r.rebuilt && r.in_place.len() == 1, "{:?} {:?}", r.errors, r.notes);
        let other = (0..a.entries.len()).find(|&i| a.entries[i].virt > 0 && ours(i).iter().any(|t| !sorted(stock).contains(t))).unwrap();
        assert_eq!(edits(other).len(), 1);
        put(&[(name, &loose(other))]);
        assert!(ours(other).iter().all(|t| list(&pack(), a.entries[stock].name).contains(t)));
        // and renamed in the same mod: the list goes to the new name
        put(&[(name, &loose(other)), ("prefab_am_billboard_l_10a.zdr.rename", b"vh_renamed.zdr")]);
        let n = pack();
        assert_eq!(n.entries.len(), a.entries.len());
        assert!(n.entries.iter().all(|e| e.name != a.entries[stock].name));
        assert!(ours(other).iter().all(|t| list(&n, write::naming(&ctx.exe, "vh_renamed.zdr").0).contains(t)));

        // an archive with no column for the lists: a new model gets one warning, against its file
        archive(&ctx, &tmp.join("nolists.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("a", None, b"a".to_vec())]);
        put(&[("vh_test_billboard.zdr", &loose(more))]);
        let r = one(&Archive::open(&ctx.exe, &tmp.join("nolists.rpf")).unwrap(), "vh_test_billboard.zdr", None);
        let of: Vec<_> = r.warnings.iter().filter(|w| w.contains(UNLISTED)).collect();
        assert!(of.len() == 1 && of[0].contains("vh_test_billboard.zdr: "), "{:?}", r.warnings);

        // nor one for the joaats: a new file the game looks up by joaat gets a warning, a model or a file with a joaat none
        let joaat = |a: &Archive, file: &str| one(a, file, None).warnings.iter().filter(|w| w.contains(NO_JOAAT)).count();
        put(&[("vh_test_billboard.zdr", &loose(more)), ("vh_new.xml", b"<a/>")]);
        let bare = Archive::open(&ctx.exe, &tmp.join("nolists.rpf")).unwrap();
        let cols = [(COL_LOC, 24), (COL_NAME, 8), (vicerpf_core::rpf::COL_HASH32, 4)];
        archive(&ctx, &tmp.join("joaats.rpf"), &cols, vec![("a", None, b"a".to_vec())]);
        let with = Archive::open(&ctx.exe, &tmp.join("joaats.rpf")).unwrap();
        assert_eq!((joaat(&bare, "vh_new.xml"), joaat(&bare, "vh_test_billboard.zdr"), joaat(&with, "vh_new.xml")), (1, 0, 0));

        // .like files that have nothing to do
        for (files, want) in [
            (vec![("vh_test_billboard.zdr.like", hex.as_bytes())], "there is no vh_test_billboard.zdr beside it"),
            (vec![("prefab_am_billboard_l_10a.zdr.like", hex.as_bytes())], "keeps its own columns"),
        ] {
            put(&files);
            let (_, r) = check_report(&ctx, &game, &src, None).unwrap();
            assert!(r.errors.len() == 1 && r.errors[0].contains(want), "{:?}", r.errors);
        }
        let _ = std::fs::remove_dir_all(tmp);
    }

    /// `mod check` counts the texture lists the pack would write: what the writer refuses in one is an error against
    /// its model's file.
    #[test]
    fn a_refused_texture_list_is_an_error_of_the_check() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-listcheck-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        archive(&ctx, &dir.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("a", None, b"a".to_vec())]);
        let a = Archive::open(&ctx.exe, &dir.join("x.rpf")).unwrap();
        let c = |n: &str| write::Change { virt: None, name: hash::name64(n), hash32: None, ty: None, bytes: b"b".to_vec(), raw: false };
        let paths = ["x.rpf/b".to_string(), "x.rpf/c".to_string()];
        let mut r = Report::default();
        refusals(&ctx, &a, &[c("b"), c("c")], &write::Edits::default(), &paths, &mut r);
        assert_eq!(r.errors, Vec::<String>::new());
        let edits = write::Edits { textures: vec![((hash::name64("c"), None), vec![1])], ..Default::default() };
        refusals(&ctx, &a, &[c("b"), c("c")], &edits, &paths, &mut r);
        assert!(r.errors.len() == 1 && r.errors[0].starts_with("x.rpf/c: ") && r.errors[0].contains("texture list"), "{:?}", r.errors);

        // also beside a .delete file: a resource file the writer can't add is named, not the archive
        let file = |n: &str, b: &[u8]| {
            std::fs::write(dir.join(n), b).unwrap();
            (vec![n.to_string()], dir.join(n))
        };
        let vres = [&b"VRES"[..], &1u32.to_le_bytes(), &16u32.to_le_bytes(), &0u32.to_le_bytes(), &[7; 16]].concat();
        let mut r = Report::default();
        let _ = rebuild(&ctx, &a, vec![file("a.delete", b""), file("b", b"b"), file("d", &vres)], None, &mut r);
        assert!(r.errors.len() == 1 && r.errors[0].contains("x.rpf/d: "), "{:?}", r.errors);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Columns of an archive with resources and texture lists.
    const RESOURCES: [(u64, u16); 5] = [(COL_LOC, 24), (COL_NAME, 8), (rpf::COL_TEXTURES, 8), (COL_LOC_RSC, 20), (rpf::COL_CHUNKS, 8)];

    /// A context whose type 11 is `ext`, and a new folder.
    fn typed(ext: &str, dir: &str) -> (Ctx, PathBuf) {
        let mut exts = vec![""; 12];
        exts[11] = ext;
        let dir = std::env::temp_dir().join(format!("vicerpf-{dir}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (Ctx { exe: Exe::with_exts(&exts), ..ctx() }, dir)
    }

    /// `d` as a sized resource file.
    fn vres(d: &[u8], virt: usize) -> Vec<u8> {
        [&b"VRES"[..], &1u32.to_le_bytes(), &(virt as u32).to_le_bytes(), &((d.len() - virt) as u32).to_le_bytes(), d].concat()
    }

    /// A PSO resource whose one region is whole, the same with the region across two blocks, and the virtual size.
    fn whole_and_cut() -> (Vec<u8>, Vec<u8>, usize) {
        let (mut whole, virt) = crate::pso::resource::tests::resource(&[(0xB2, 4, &[(0x61, 0, 21, 0, 0)])], (0xE1, &[]), &[(0xB2, 7u32.to_le_bytes().to_vec())], 1);
        whole.resize(virt as usize + 16, 0);
        let mut cut = whole.clone();
        let rg = u64::from_le_bytes(whole[0x38..0x40].try_into().unwrap()) as usize - 0x5000_0000;
        cut[rg + 4..rg + 8].copy_from_slice(&8u32.to_le_bytes());
        cut[rg + 8..rg + 16].copy_from_slice(&(0x5000_0000 + virt - 4).to_le_bytes());
        (whole, cut, virt as usize)
    }

    /// The errors `rebuild` finds in `bytes` given as the new entry `rel` of `a`.
    fn new_errors(ctx: &Ctx, a: &Archive, dir: &Path, rel: &str, bytes: &[u8]) -> Vec<String> {
        std::fs::write(dir.join("given"), bytes).unwrap();
        let mut r = Report::default();
        if let Err(e) = rebuild(ctx, a, vec![(vec![rel.into()], dir.join("given"))], None, &mut r) {
            r.errors.push(format!("{e:#}"));
        }
        r.errors
    }

    /// A new model whose file has a good header and a body that is none is refused as a replacement is, and so is a
    /// new PSO resource that is not one; whole ones pass.
    #[test]
    fn a_new_resource_that_does_not_read_is_an_error() {
        let (ctx, dir) = typed("zdr", "newbad");
        let (model, virt) = crate::model::tests::textured_model(0xABCD, 0x100, 0);
        write::resource_archive(&dir.join("m.rpf"), &RESOURCES, 1, 11, virt as u32, &model);
        let a = Archive::open(&ctx.exe, &dir.join("m.rpf")).unwrap();
        let bad = new_errors(&ctx, &a, &dir, "bad.zdr", &vres(&vec![0xFF; model.len()], virt));
        assert!(bad.len() == 1 && bad[0].contains("bad.zdr: the new entry is") && bad[0].contains("the file holds none"), "{bad:?}");
        assert_eq!(new_errors(&ctx, &a, &dir, "good.zdr", &vres(&model, virt)), [""; 0]);

        // a dictionary without textures, as the game has some of, is one; one of zeros is not
        let (ctx, dir3) = typed("ztd", "newempty");
        let mut empty = vec![0u8; 96];
        empty[8..16].copy_from_slice(&0x5000_0040u64.to_le_bytes());
        empty[0x18] = 1;
        empty[0x48] = 1;
        write::resource_archive(&dir3.join("t.rpf"), &RESOURCES, 1, 11, 96, &empty);
        let a = Archive::open(&ctx.exe, &dir3.join("t.rpf")).unwrap();
        assert_eq!(new_errors(&ctx, &a, &dir3, "empty.ztd", &vres(&empty, 96)), [""; 0]);
        let bad = new_errors(&ctx, &a, &dir3, "zeros.ztd", &vres(&[0; 96], 96));
        assert!(bad.len() == 1 && bad[0].contains("the file holds none"), "{bad:?}");
        let _ = std::fs::remove_dir_all(dir3);

        let (ctx, dir2) = typed("zmt", "newbadpso");
        let (whole, _, virt) = whole_and_cut();
        write::resource_archive(&dir2.join("p.rpf"), &RESOURCES, 1, 11, virt as u32, &whole);
        let a = Archive::open(&ctx.exe, &dir2.join("p.rpf")).unwrap();
        let bad = new_errors(&ctx, &a, &dir2, "bad.zmt", &vres(&vec![0xFF; whole.len()], virt));
        assert!(bad.len() == 1 && bad[0].contains("bad.zmt") && bad[0].contains("is a PSO resource, the file is not"), "{bad:?}");
        assert_eq!(new_errors(&ctx, &a, &dir2, "good.zmt", &vres(&whole, virt)), [""; 0]);
        let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(dir2));
    }

    /// `mod pack --loose` refuses the same: a file under stream/, new or not, and a whole entry of an archive.
    #[test]
    fn a_loose_resource_that_does_not_read_is_an_error() {
        let (ctx, dir) = typed("zdr", "loosebad");
        let (model, virt) = crate::model::tests::textured_model(0xABCD, 0x100, 0);
        let (game, src) = (dir.join("game"), dir.join("mod"));
        std::fs::create_dir_all(&game).unwrap();
        write::resource_archive(&game.join("m.rpf"), &RESOURCES, 1, 11, virt as u32, &model);
        let a = Archive::open(&ctx.exe, &game.join("m.rpf")).unwrap();
        let entry = format!("m.rpf/{:016x}.zdr", a.entries[0].name);
        // a resource location of version 0x11 with the model's blocks
        let rsc = [(virt as u32 | 1).to_le_bytes(), (0x100u32 | 1).to_le_bytes(), [0; 4], [0; 4]].concat();
        let pack = |rel: &str, body: &[u8]| {
            let _ = (std::fs::remove_dir_all(&src), std::fs::remove_dir_all(dir.join("out")));
            std::fs::create_dir_all(src.join(rel).parent().unwrap()).unwrap();
            std::fs::write(src.join(rel), write::loose_resource(&rsc, body, Some(virt as u64)).unwrap()).unwrap();
            pack_loose(&ctx, &game, &src, &dir.join("out")).map_err(|e| format!("{e:#}"))
        };
        let mut bad = model.clone();
        bad[..virt].fill(0xFF);
        let rels = ["stream/new.zdr", &entry];
        let said = rels.map(|rel| pack(rel, &bad).err().unwrap_or_default());
        assert!(rels.iter().zip(&said).all(|(rel, e)| e.contains(rel) && e.contains("holds none")), "{said:?}");
        // `mod check` too, and a mod with only that file has nothing else wrong
        let check = || check_report(&ctx, &game, &src, None).unwrap();
        let _ = pack(rels[0], &bad);
        let (n, r) = check();
        assert!(n == 1 && r.errors.len() == 1 && r.errors[0].starts_with(rels[0]), "{:?}", r.errors);
        for rel in rels {
            assert!(pack(rel, &model).is_ok(), "{rel}: {:?}", pack(rel, &model));
            let (n, r) = check();
            assert!(n == 1 && r.errors.is_empty(), "{rel}: {:?}", r.errors);
        }
        // a readme beside a streamed file is left out with a warning, and the mod still passes
        assert!(pack(rels[0], &model).is_ok());
        std::fs::write(src.join("readme.txt"), b"x").unwrap();
        let (n, r) = check();
        assert!(n == 2 && r.errors.is_empty() && r.warnings.iter().any(|w| w.contains("readme.txt")), "{:?} {:?}", r.errors, r.warnings);
        assert_eq!(pack_loose(&ctx, &game, &src, &dir.join("out-readme")).unwrap(), [rels[0]]);
        // an empty mod is still an error, and so is a file that goes nowhere, alone
        std::fs::remove_dir_all(&src).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        assert!(check_report(&ctx, &game, &src, None).is_err());
        std::fs::write(src.join("lost.zdr"), b"x").unwrap();
        assert!(check().1.errors.iter().any(|e| e == NOTHING));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `replace` and `add` (`Ctx::write`, as `repack` and `patch`) refuse a resource with a part across two blocks
    /// and write nothing; a whole one goes in.
    #[test]
    fn add_and_replace_refuse_a_part_across_two_blocks() {
        let (ctx, dir) = typed("zmt", "addcut");
        let (whole, cut, virt) = whole_and_cut();
        write::resource_archive(&dir.join("p.rpf"), &RESOURCES, 1, 11, virt as u32, &whole);
        let put = |name: u64, virt: Option<u64>, bytes: &[u8], out: &str| {
            let a = Archive::open(&ctx.exe, &dir.join("p.rpf")).unwrap();
            let c = write::Change { virt, name, hash32: None, ty: Some(11), bytes: bytes.to_vec(), raw: false };
            ctx.write(vec![], a, vec![c], &dir.join(out), true).err().map(|e| format!("{e:#}"))
        };
        let v = Some(virt as u64);
        // replace by a resource file, replace by a plain one, add
        for (i, (name, virt)) in [(1, v), (1, None), (2, v)].into_iter().enumerate() {
            let e = put(name, virt, &cut, &format!("cut{i}.rpf")).unwrap_or_default();
            assert!(e.contains(&format!("{name:016x}.zmt: ")) && e.contains("lies across two of the game's memory blocks"), "{i}: {e:?}");
            assert!(!dir.join(format!("cut{i}.rpf")).exists(), "{i}");
            assert_eq!(put(name, virt, &whole, &format!("whole{i}.rpf")), None, "{i}");
            assert!(dir.join(format!("whole{i}.rpf")).is_file());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An animation dictionary and a clip are read through to their last value.
    #[test]
    fn an_animation_that_does_not_read_is_named() {
        let pf = Exe::empty().platform;
        let good = crate::animdict::tests::made_up();
        assert_eq!(contents(pf, &good, "x.zad", good.len() as u64, true).unwrap().2.unwrap(), 1);
        assert_eq!(unreadable(pf, &good, "x.zad", good.len() as u64), None);
        // a clip of one item, which is that dictionary: the pointers in it move with it
        let clip = |dict: &[u8]| {
            let mut d = vec![0u8; 0x100];
            d[0x70..0x78].copy_from_slice(&0x5000_0080u64.to_le_bytes());
            d[0x78] = 1;
            d[0x80..0x88].copy_from_slice(&0x5000_0100u64.to_le_bytes());
            d[0x8C] = 1;
            let mut moved = dict.to_vec();
            for o in (0..moved.len() - 7).step_by(8) {
                let p = u64::from_le_bytes(moved[o..o + 8].try_into().unwrap());
                if (0x5000_0000..0x5000_0000 + dict.len() as u64).contains(&p) {
                    moved[o..o + 8].copy_from_slice(&(p + 0x100).to_le_bytes());
                }
            }
            d.extend(moved);
            d
        };
        let d = clip(&good);
        assert_eq!(contents(pf, &d, "x.zcd", d.len() as u64, true).unwrap().2.unwrap(), 1);
        for (name, d, why) in [("x.zad", good.clone(), "an animation dictionary that does not read: "), ("x.zcd", d, "a clip that does not read: ")] {
            let short = &d[..d.len() - 0x40];
            assert!(unreadable(pf, short, name, short.len() as u64).is_some_and(|p| p.starts_with(why)), "{name}: {:?}", unreadable(pf, short, name, short.len() as u64));
            assert!(unreadable(pf, short, name, d.len() as u64).is_some_and(|p| p.contains("shorter than its virtual block")));
        }
    }

    /// They refuse a texture dictionary, a model and a vertex buffer dictionary that do not read too, by the entry's
    /// name; whole ones go in.
    #[test]
    fn add_and_replace_refuse_a_resource_that_does_not_read() {
        let (model, virt) = crate::model::tests::textured_model(0xABCD, 0x100, 0);
        let mut empty = vec![0u8; 96];
        empty[8..16].copy_from_slice(&0x5000_0040u64.to_le_bytes());
        // a texture's place outside, a vertex count of 4294967295, a lower level of detail that is no list, no list of buffers
        let mut no_texture = empty.clone();
        (no_texture[0x28], no_texture[0x38]) = (1, 1);
        let mut count = model.clone();
        count[0x1C8..0x1CC].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut level = model.clone();
        level[0x58..0x60].copy_from_slice(&0x5FFF_0000u64.to_le_bytes());
        let mut buffers = vec![0u8; 96];
        buffers[0x10..0x18].copy_from_slice(&0x5000_0020u64.to_le_bytes());
        // one buffer of 3 vertices and what fills it up to 16 bytes, and one of 4294967295
        // (its positions are three floats: size 12, format 6 in the declaration at 0x80)
        let mut one = vec![0u8; 0x1C0 + 48];
        for (o, to) in [(0x10, 0x5000_0020u64), (0x20, 0x5000_0030), (0x48, 0x6000_0000), (0x70, 0x5000_0080)] {
            one[o..o + 8].copy_from_slice(&to.to_le_bytes());
        }
        (one[0x18], one[0x38], one[0x3C]) = (1, 3, 12);
        (one[0x80 + 0xD0], one[0x80 + 0x104]) = (12, 6);
        let mut many = one.clone();
        many[0x38..0x3C].copy_from_slice(&u32::MAX.to_le_bytes());
        let cases = [
            ("ztd", &empty, 96, &no_texture, "a texture dictionary that does not read: "),
            ("zdr", &model, virt, &count, "a model that does not read: its vertices (0xbfffffff4 bytes at 0x700) run past the end of the file"),
            ("zvert", &one, 0x1C0, &many, "a vertex buffer dictionary that does not read: "),
            ("zdr", &model, virt, &level, "a model that does not read: the model list at 0x58 is not one"),
            ("zvert", &buffers, 96, &vec![0; 96], "a vertex buffer dictionary that does not read: "),
        ];
        for (i, (ext, good, virt, bad, why)) in cases.into_iter().enumerate() {
            let (ctx, dir) = typed(ext, &format!("addbad{i}"));
            write::resource_archive(&dir.join("p.rpf"), &RESOURCES, 1, 11, virt as u32, good);
            for (name, bytes, out) in [(1, bad, "bad1"), (2, bad, "bad2"), (1, good, "good1"), (2, good, "good2")] {
                let a = Archive::open(&ctx.exe, &dir.join("p.rpf")).unwrap();
                let c = write::Change { virt: Some(virt as u64), name, hash32: None, ty: Some(11), bytes: bytes.clone(), raw: false };
                let said = ctx.write(vec![], a, vec![c], &dir.join(out), true).err().map_or(String::new(), |e| format!("{e:#}"));
                match out.starts_with("bad") {
                    true => assert!(said.contains(&format!("{name:016x}.{ext}: {why}")) && !dir.join(out).exists(), "{i} {name}: {said:?}"),
                    false => assert!(said.is_empty() && dir.join(out).is_file(), "{i} {name}: {said:?}"),
                }
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// A mod that changes one of a model's files hears which others the game has.
    #[test]
    fn the_other_files_of_a_model_are_named() {
        let mut exts = vec![""; 12];
        (exts[9], exts[10], exts[11]) = ("ztd", "zft", "zdr");
        let ctx = Ctx { exe: Exe::with_exts(&exts), ..ctx() };
        let dir = std::env::temp_dir().join(format!("vicerpf-levelfiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        write::resource_archive(&dir.join("p.rpf"), &RESOURCES, 1, 11, 96, &[0; 96]);
        let mut a = Archive::open(&ctx.exe, &dir.join("p.rpf")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let names = ["car.zft", "car_mid.zft", "car_hi.zft", "car.ztd", "chair.zft", "chair_batchlod.zdr", "box.zdr", "high_hi.zdr"];
        let one = a.entries[0].clone();
        a.entries = names.map(|n| { let mut e = one.clone(); (e.name, e.ty, e.hash32) = write::naming(&ctx.exe, n); e }).to_vec();
        a.label = "p.rpf".into();
        let say = |changed: &[usize], given: &[usize]| other_level_files(&ctx, &a, &changed.iter().map(|&i| (i, names[i].to_string())).collect::<Vec<_>>(), |i| changed.contains(&i) || given.contains(&i));
        assert_eq!(say(&[2], &[]), ["p.rpf/car_hi.zft: the game has other files of this model for other distances, and the mod doesn't change car_mid.zft, car.zft: there they have the game's own shape. Change those too"]);
        assert_eq!(say(&[2, 0], &[]), ["p.rpf/car_hi.zft, car.zft: the game has another file of this model for other distances, and the mod doesn't change car_mid.zft: there it has the game's own shape. Change that one too"]);
        assert_eq!(say(&[4], &[]), ["p.rpf/chair.zft: the game has another file of this model for other distances, and the mod doesn't change chair_batchlod.zdr: there it has the game's own shape. Change that one too"]);
        // all of them, one the mod has a file for, a texture dictionary, a model of one file, and a name that only ends the same
        for (changed, given) in [(&[0, 1, 2][..], &[][..]), (&[4], &[5]), (&[3], &[]), (&[6], &[]), (&[7], &[])] {
            assert!(say(changed, given).is_empty(), "{changed:?}");
        }
        // a name with no list, as its hash
        assert!(other_level_files(&ctx, &a, &[(2, "00000000000000ab.zft".into())], |i| i == 2).is_empty());
    }

    /// A model's vertices and a dictionary's texture across two blocks of the physical part are named; ending on the
    /// block's edge is fine.
    #[test]
    fn a_model_or_texture_across_two_blocks_is_named() {
        let pf = Exe::empty().platform;
        let model = |at| {
            let (d, virt) = crate::model::tests::textured_model(1, 0x1_0100, at);
            cut(pf, &d, "X.ZDR", virt as u64)
        };
        assert_eq!([0, 0xFFDC, 0x1_0000].map(model), [None, None, None]);
        let why = model(0xFFF8).unwrap();
        assert!(why.starts_with("a piece of its vertices (0x24 bytes at 0x106f8) lies across two") && why.contains("part at 0x10700"), "{why}");
        // a dictionary of one 8x8 texture of 256 bytes
        let dictionary = |at: u64| {
            let mut d = vec![0u8; 0x100 + 0x1_0200];
            let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
            put(0x20, &0x5000_00F0u64.to_le_bytes());
            put(0x28, &1u16.to_le_bytes());
            put(0x30, &0x5000_0040u64.to_le_bytes());
            put(0x38, &1u16.to_le_bytes());
            put(0x40, &0x5000_0050u64.to_le_bytes());
            put(0x58, &64u32.to_le_bytes());
            put(0x5C, &4u16.to_le_bytes());
            put(0x68, &(0x6000_0000 + at).to_le_bytes());
            put(0x88, &[8, 0, 8, 0, 1, 0, 1, 28, 5, 0, 1]);
            put(0xF0, &7u32.to_le_bytes());
            assert_eq!(crate::texture::dictionary(pf, &d, 0x100).unwrap().len(), 1);
            cut(pf, &d, "x.ztd", 0x100)
        };
        assert_eq!([0, 0xFF00, 0x1_0000].map(dictionary), [None, None, None]);
        let why = dictionary(0xFF80).unwrap();
        assert!(why.starts_with("the texture 0x00000007 (0x100 bytes at 0x10080) lies across two"), "{why}");
    }

    /// A new model lists the textures its shaders name, without `.textures`: in a mod and with `add`.
    #[test]
    fn a_new_model_lists_its_textures() {
        let (ctx, dir) = typed("zdr", "autolist");
        let (stock, virt) = crate::model::tests::textured_model(0xAAAA, 0x100, 0);
        let (new, _) = crate::model::tests::textured_model(0xBBBB, 0x100, 0);
        write::resource_archive(&dir.join("m.rpf"), &RESOURCES, 1, 11, virt as u32, &stock);
        let a = Archive::open(&ctx.exe, &dir.join("m.rpf")).unwrap();
        std::fs::write(dir.join("new"), vres(&new, virt)).unwrap();
        let mut r = Report::default();
        rebuild(&ctx, &a, vec![(vec!["n.zdr".into()], dir.join("new"))], Some(&mut std::fs::File::create(dir.join("mod.rpf")).unwrap()), &mut r).unwrap();
        assert!(r.errors.is_empty() && !r.warnings.iter().any(|w| w.contains(UNLISTED)), "{:?} {:?}", r.errors, r.warnings);
        let (name, ty, hash32) = write::naming(&ctx.exe, "n.zdr");
        let c = write::Change { virt: Some(virt as u64), name, hash32, ty, bytes: new, raw: false };
        ctx.write(vec![], a, vec![c], &dir.join("add.rpf"), true).unwrap();
        let listed = ["mod.rpf", "add.rpf"].map(|f| {
            let a = Archive::open(&ctx.exe, &dir.join(f)).unwrap();
            let i = a.entries.iter().position(|e| (e.name, e.ty) == (name, ty)).unwrap();
            a.texture_lists(&ctx.exe).unwrap().swap_remove(i)
        });
        assert_eq!(listed, [Some(vec![0xBBBB]), Some(vec![0xBBBB])]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The error about a model's texture list names the model, and so does the one of a write.
    #[test]
    fn a_texture_list_error_names_the_model() {
        let (ctx, dir) = typed("zdr", "listerr");
        let (model, virt) = crate::model::tests::textured_model(1, 0x100, 0);
        write::resource_archive(&dir.join("m.rpf"), &RESOURCES, 1, 11, virt as u32, &model);
        let a = Archive::open(&ctx.exe, &dir.join("m.rpf")).unwrap();
        let (name, ty, hash32) = write::naming(&ctx.exe, "short.zdr");
        // a virtual block longer than the file, which `resource_file` never gives
        let c = write::Change { virt: Some(0x7000), name, hash32, ty, bytes: model, raw: false };
        let e = texture_lists(&ctx, &a, [&c].into_iter(), &mut write::Edits::default(), &|_| "x.rpf/short.zdr".into()).unwrap_err();
        assert!(format!("{e:#}").starts_with("x.rpf/short.zdr: its texture list: "), "{e:#}");
        let e = ctx.write(vec![], a, vec![c], &dir.join("out.rpf"), true).unwrap_err();
        assert!(format!("{e:#}").contains(&format!("m.rpf/{name:016x}.zdr: a model that does not read: ")), "{e:#}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Nothing `new_problem` and `cut` refuse is in the game: every `VICERPF_SAMPLE`th (20th) model, clip, animation, texture and
    /// vertex buffer dictionary of the package reads, holds something (or is an empty texture dictionary) and has no part across two blocks, and the
    /// resources of a type in one archive are of one kind.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn no_stock_resource_is_refused() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let every = std::env::var("VICERPF_SAMPLE").ok().and_then(|s| s.parse().ok()).unwrap_or(20);
        let pf = ctx.exe.platform;
        // type -> all, read, split in blocks, without a physical block, does not read, holds none, cut
        let mut by = std::collections::BTreeMap::<String, [usize; 7]>::new();
        let (mut n, mut mixed, mut kinds, mut bad) = (0usize, Vec::new(), 0usize, Vec::new());
        for a in ctx.archives(&dir).unwrap() {
            let mut seen = std::collections::HashMap::<Option<u8>, Option<&str>>::new();
            for e in &a.entries {
                let Some(x) = e.ty.and_then(|t| ctx.exe.ext(t)) else { continue };
                let model = ["dr", "dd", "ft", "td", "vert", "cd", "ad"].iter().any(|k| format!(".{x}") == pf.ext(k));
                if !model && e.virt == 0 {
                    continue;
                }
                n += 1;
                let first = !seen.contains_key(&e.ty);
                if model {
                    by.entry(x.to_string()).or_default()[0] += 1;
                }
                if !first && n % every != 0 {
                    continue;
                }
                let Ok(d) = a.read(&ctx.exe, e) else { continue };
                let k = kind(&d);
                kinds += 1;
                if *seen.entry(e.ty).or_insert(k) != k {
                    mixed.push(format!("{}: {x}", a.label));
                }
                if !model {
                    continue;
                }
                let t = by.get_mut(x).unwrap();
                let name = ctx.name(e);
                t[1] += 1;
                t[2] += [e.virt, d.len() as u64 - e.virt].iter().any(|&n| n > 0x1_0000 && n % 0x1_0000 != 0) as usize;
                t[3] += (e.virt == 0) as usize;
                let r = contents(pf, &d, &name.to_ascii_lowercase(), e.virt, true);
                let c = cut(pf, &d, &name, e.virt);
                t[4] += matches!(r, Some((_, _, Err(_)))) as usize;
                t[5] += matches!(r, Some((_, _, Ok(0)))) as usize;
                t[6] += c.is_some() as usize;
                let empty = format!(".{x}") == pf.ext("td") && crate::texture::empty_dictionary(&d, e.virt as usize);
                if c.is_some() || !(empty || matches!(r, Some((_, _, Ok(1..))))) {
                    bad.push(format!("{}/{name}: {:?} {c:?}", a.label, r.map(|r| r.2.map_err(|e| format!("{e:#}")))));
                }
            }
        }
        mixed.dedup();
        println!("type: all, read, split, virt 0, unread, none, cut: {by:#?}");
        println!("{kinds} resources for kinds; mixed: {} {:?}", mixed.len(), &mixed[..mixed.len().min(20)]);
        println!("{} refused:\n{}", bad.len(), bad[..bad.len().min(30)].join("\n"));
        assert!(bad.is_empty() && mixed.is_empty());
    }

    /// A new resource is checked with the virtual size its file gives: one with a part across two of the game's
    /// memory blocks is an error as a sized (VRES) and as a loose (RSC8) file.
    #[test]
    fn a_new_resource_with_a_part_across_two_blocks_is_an_error() {
        let mut exts = vec![""; 12];
        exts[11] = "zmt";
        let ctx = Ctx { exe: Exe::with_exts(&exts), ..ctx() };
        let dir = std::env::temp_dir().join(format!("vicerpf-newcut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        archive(&ctx, &dir.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("a", None, b"a".to_vec())]);
        let a = Archive::open(&ctx.exe, &dir.join("x.rpf")).unwrap();
        let (whole, cut, virt) = whole_and_cut();
        let sized = |d: &[u8]| vres(d, virt);
        let mut l = [0u8; 20];
        l[..4].copy_from_slice(&(virt as u32).to_le_bytes());
        l[4..8].copy_from_slice(&(whole.len() as u32 - virt as u32).to_le_bytes());
        let rsc8 = |d: &[u8]| {
            let mut f = write::loose_resource(&l, d, Some(virt as u64)).unwrap();
            f[4] = 1; // a version, which `l` has none of
            f
        };
        let across = |b: Vec<u8>| {
            std::fs::write(dir.join("f"), b).unwrap();
            let mut r = Report::default();
            let _ = rebuild(&ctx, &a, vec![(vec!["x.zmt".into()], dir.join("f"))], None, &mut r);
            r.errors.iter().filter(|e| e.contains("x.zmt") && e.contains("lies across two")).count()
        };
        assert_eq!([across(sized(&whole)), across(rsc8(&whole)), across(sized(&cut)), across(rsc8(&cut))], [0, 0, 1, 1]);
        let _ = std::fs::remove_dir_all(dir);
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
        // the first region moved across the edge at 0x10000, as builds up to 0.9.9 could write it: refused under
        // stream/, at the entry's path, and there as a sized resource file
        let virt = e.virt as usize;
        let mut bad = entry[..virt].to_vec();
        bad.resize(0x1_0200, 0);
        bad.extend(&entry[virt..]);
        let at = |o: usize| (u64::from_le_bytes(entry[o..o + 8].try_into().unwrap()) - 0x5000_0000) as usize;
        let tab = at(0x38);
        let (from, len) = (at(tab + 8), u32::from_le_bytes(entry[tab + 4..tab + 8].try_into().unwrap()) as usize);
        assert!(len > 0x10 && len <= 0x210, "0x{len:x}");
        bad[0xFFF0..0xFFF0 + len].copy_from_slice(&entry[from..from + len]);
        bad[tab + 8..tab + 16].copy_from_slice(&0x5000_FFF0u64.to_le_bytes());
        let loose = write::loose_resource(&a.resource_location(&ctx.exe, &e).unwrap(), &bad, Some(0x1_0200)).unwrap();
        let head = [&b"VRES"[..], &1u32.to_le_bytes(), &0x1_0200u32.to_le_bytes(), &((entry.len() - virt) as u32).to_le_bytes()].concat();
        for (k, (rel, bytes)) in [("stream/vh_test.ztyp", loose), (typ, bad.clone()), (typ, [&head[..], &bad].concat())].into_iter().enumerate() {
            let src = tmp.join(format!("bad{k}"));
            std::fs::create_dir_all(src.join(rel).parent().unwrap()).unwrap();
            std::fs::write(src.join(rel), bytes).unwrap();
            let err = format!("{:#}", pack_loose(&ctx, &dir, &src, &tmp.join("out3")).unwrap_err());
            assert!(err.contains(&format!("{rel}: region 1 ")) && err.contains("lies across two"), "{k}: {err}");
        }
        // and as a new entry of a rebuilt archive
        let new = format!("{}/vh_new.ztyp", typ.rsplit_once('/').unwrap().0);
        std::fs::write(tmp.join("new.ztyp"), &bad).unwrap();
        let err = format!("{:#}", pack_files(&ctx, &dir, vec![(new, tmp.join("new.ztyp"))], &tmp.join("out4")).unwrap_err());
        assert!(err.contains("/vh_new.ztyp: region 1 ") && err.contains("lies across two"), "{err}");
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
        let built = build(&ctx, &dir, vec![(rel.to_string(), f)], &out, false, Dest::Given(&out)).unwrap();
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
        Ctx { exe: Exe::empty(), names: Names::default(), failed: AtomicUsize::new(0), json: false, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() }
    }

    /// What stands beside `p` under the name it has until it is whole.
    pub(crate) fn partials(p: &Path) -> Vec<PathBuf> {
        let start = format!("{}.", p.file_name().unwrap().to_str().unwrap());
        let named = |f: &PathBuf| f.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&start) && n.ends_with(".partial"));
        std::fs::read_dir(p.parent().unwrap()).into_iter().flatten().flatten().map(|f| f.path()).filter(named).collect()
    }

    /// Two commands that build the same archive in one folder at the same time: each one's file is whole with its own
    /// change in it, and stays so while the other finishes.
    #[test]
    fn two_packs_into_one_folder_each_write_their_own_file() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-twopacks-{}", std::process::id()));
        linked_field(&ctx, &dir);
        let (g, out) = (dir.join("g"), dir.join("out"));
        let one = |n: &str| {
            let f = dir.join(n);
            std::fs::write(&f, n).unwrap();
            build(&ctx, &g, vec![("common.rpf/b.txt".to_string(), f)], &out, false, Dest::Given(&out)).unwrap()
        };
        let read = |p: &Path| {
            let a = open_unmapped(&ctx, p).unwrap_or_else(|e| panic!("{}: {e:#}", p.display()));
            String::from_utf8(a.read(&ctx.exe, &a.entries[0]).unwrap()).unwrap()
        };
        let (first, second) = (one("first"), one("second"));
        let (at1, at2) = (first[0].tmp.clone(), second[0].tmp.clone());
        assert_eq!((read(&at1), read(&at2)), ("first".to_string(), "second".to_string()));
        commit(&ctx, first).unwrap();
        assert_eq!((read(&out.join("common.rpf")), read(&at2)), ("first".to_string(), "second".to_string()));
        commit(&ctx, second).unwrap();
        assert_eq!(read(&out.join("common.rpf")), "second");
        assert!(partials(&out.join("common.rpf")).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// While one `mod pack` writes to a folder, another one stops with an error that says what to do, and what is in the
    /// folder stays: the archive the first one moved aside, and the work folder of `--loose`. A lock file that a killed
    /// one left holds nobody off.
    #[test]
    fn a_second_pack_leaves_the_folder_of_the_first_alone() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-packlock-{}", std::process::id()));
        linked_field(&ctx, &dir);
        let (g, out, loose, f) = (dir.join("g"), dir.join("out"), dir.join("loose"), dir.join("f"));
        std::fs::write(&f, b"new").unwrap();
        let (moved, half) = (out.join("common.rpf.vicerpf-pack-1.old"), loose.join(".vicerpf-loose-work").join("half"));
        for p in [&moved, &half] {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"the first one's").unwrap();
        }
        let pack = || pack_files(&ctx, &g, vec![("common.rpf/b.txt".to_string(), f.clone())], &out).map(|_| ());
        let pack_loose = || pack_loose(&ctx, &g, &dir.join("mod"), &loose).map(|_| ());
        let held = (pack_lock(&out).unwrap(), pack_lock(&loose).unwrap());
        for (e, at) in [(pack().unwrap_err(), &out), (pack_loose().unwrap_err(), &loose)] {
            let e = format!("{e:#}");
            assert!(e.contains(&format!("another `mod pack` is writing to {} now", at.display())) && e.contains("run this again") && e.contains("--out"), "{e}");
        }
        for p in [&moved, &half] {
            assert_eq!(std::fs::read(p).unwrap(), b"the first one's");
        }
        assert!(!out.join("common.rpf").exists() && partials(&out.join("common.rpf")).is_empty());
        drop(held);
        for at in [&out, &loose] {
            assert!(!at.join(".vicerpf-pack.lock").exists());
            std::fs::write(at.join(".vicerpf-pack.lock"), b"").unwrap();
        }
        pack().unwrap();
        pack_loose().unwrap();
        assert!(!moved.exists() && !half.exists() && out.join("common.rpf").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `mod pack` into the archives folder of a mods folder waits for the command that changes that folder, or stops with
    /// nothing written. Any other folder isn't held.
    #[test]
    fn a_pack_into_a_mods_folder_holds_it() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-packmods-{}", std::process::id()));
        linked_field(&ctx, &dir);
        let (root, other) = (dir.join("mods"), dir.join("other"));
        std::fs::create_dir_all(root.join("vicerpf")).unwrap();
        std::fs::write(root.join("vicerpf").join("mods.json"), b"{}").unwrap();
        let pack = |out: &Path| pack_report(&ctx, &dir.join("g"), &dir.join("mod"), out, false).map(|_| ());
        let held = (crate::mods::lock(&root).unwrap(), crate::mods::lock(&other).unwrap());
        let e = format!("{:#}", pack(&root.join("rpf")).unwrap_err());
        assert!(e.contains("another vicerpf command") && e.contains("run this again"), "{e}");
        assert!(!root.join("rpf").exists());
        pack(&other.join("rpf")).unwrap();
        drop(held);
        pack(&root.join("rpf")).unwrap();
        assert!(root.join("rpf").join("common.rpf").is_file());
        // let go again, and the list stays
        drop(crate::mods::lock(&root).unwrap());
        assert_eq!(std::fs::read(root.join("vicerpf").join("mods.json")).unwrap(), b"{}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Several `mod pack` runs into one folder at the same time: the archive is whole at the end, with the change of one of
    /// them in it, and nothing else is left there.
    #[test]
    fn packs_at_the_same_time_leave_one_whole_archive() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-manypacks-{}", std::process::id()));
        linked_field(&ctx, &dir);
        let (g, out) = (dir.join("g"), dir.join("out"));
        std::thread::scope(|s| {
            for t in 0..4 {
                let (dir, g, out) = (&dir, &g, &out);
                s.spawn(move || {
                    let ctx = self::ctx();
                    let f = dir.join(format!("text{t}"));
                    std::fs::write(&f, format!("text{t}")).unwrap();
                    let (mut done, mut waited) = (0, 0);
                    while done < 5 {
                        match pack_files(&ctx, g, vec![("common.rpf/b.txt".to_string(), f.clone())], out) {
                            Ok(_) => done += 1,
                            Err(e) => {
                                let e = format!("{e:#}");
                                waited += 1;
                                assert!(e.contains("another `mod pack` is writing") && waited < 100, "{e}");
                            }
                        }
                    }
                });
            }
        });
        let a = open_unmapped(&ctx, &out.join("common.rpf")).unwrap();
        let text = String::from_utf8(a.read(&ctx.exe, &a.entries[0]).unwrap()).unwrap();
        assert!(["text0", "text1", "text2", "text3"].contains(&text.as_str()), "{text}");
        drop(a);
        let left: Vec<_> = std::fs::read_dir(&out).unwrap().map(|f| f.unwrap().file_name()).collect();
        assert_eq!(left, ["common.rpf"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `path` an archive holding `entries` (name, type, contents), as the writer makes one.
    pub(crate) fn archive(ctx: &Ctx, path: &Path, cols: &[(u64, u16)], entries: Vec<(&str, Option<u8>, Vec<u8>)>) {
        let start = path.with_extension("start");
        write::empty_archive(&start, cols);
        let changes = entries.into_iter().map(|(n, ty, bytes)| write::Change { virt: None, name: hash::name64(n), hash32: None, ty, bytes, raw: ty == Some(0) }).collect();
        write::rebuild(&ctx.exe, &Archive::open(&ctx.exe, &start).unwrap(), changes, &mut std::fs::File::create(path).unwrap()).unwrap();
    }

    /// An entry renamed by a mod stays in its folder: its name's hash is of the whole path.
    #[test]
    fn a_renamed_entry_keeps_its_folder() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-rename-folder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        archive(&ctx, &dir.join("a.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("data/hello.txt", None, b"hello".to_vec())]);
        let a = Archive::open(&ctx.exe, &dir.join("a.rpf")).unwrap();
        let renamed = |new: &str| {
            let (file, to) = (dir.join("new"), dir.join("b.rpf"));
            std::fs::write(&file, new).unwrap();
            let (mut r, mut out) = (Report::default(), Vec::new());
            rebuild(&ctx, &a, vec![(["data", "hello.txt.rename"].map(String::from).to_vec(), file)], Some(&mut out), &mut r).unwrap();
            if !r.errors.is_empty() {
                return Err(r.errors.join("; "));
            }
            std::fs::write(&to, out).unwrap();
            Ok(Archive::open(&ctx.exe, &to).unwrap().entries[0].name)
        };
        assert_eq!(renamed("hi.txt\n"), Ok(hash::name64("data/hi.txt")));
        assert_eq!(renamed("other\\hi.txt"), Ok(hash::name64("other/hi.txt")));
        assert_eq!(renamed("/hi.txt"), Ok(hash::name64("hi.txt")));
        assert!(renamed("a.rpf/data/hi.txt").unwrap_err().contains("leave the archive out"));
        for none in ["", " \n", "data/"] {
            assert!(renamed(none).unwrap_err().contains("give the new name in the file"), "{none:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `path` an archive holding one resource `name` of type `ty`: `d`, its first `virt` bytes virtual. The
    /// writer adds no resource without another to go by, so its table of contents is made here.
    pub(crate) fn resource_archive(path: &Path, name: &str, ty: u8, d: &[u8], virt: u64) {
        use vicerpf_core::rpf::{chunk_word, Chunk, COL_CHUNKS};
        let mut t = vec![0u8; 0xD0];
        t[..4].copy_from_slice(b"9FPR");
        t[0x19] = vicerpf_core::platform::XBOX_SERIES.letter;
        (t[0x20], t[0x24], t[0x2C], t[0x2D]) = (3, 1, 1, 0x0F);
        for (j, (h, stride, off)) in [(COL_NAME, 8u16, 0u32), (COL_LOC_RSC, 20, 8), (COL_CHUNKS, 8, 32)].into_iter().enumerate() {
            let o = 0x40 + j * 24;
            t[o..o + 8].copy_from_slice(&h.to_le_bytes());
            t[o + 8..o + 12].copy_from_slice(&1u32.to_le_bytes());
            t[o + 12..o + 16].copy_from_slice(&off.to_le_bytes());
            t[o + 16..o + 18].copy_from_slice(&stride.to_le_bytes());
        }
        // the indices (0, 0, 0) at 0x88, the values from 0x90, the chunk table at 0xB8
        let stored = write::raw_stored(d, virt).unwrap();
        t[0x90..0x98].copy_from_slice(&hash::name64(name.rsplit_once('.').map_or(name, |n| n.0)).to_le_bytes());
        for (k, v) in [virt as u32, (d.len() as u32 - virt as u32) | 1, stored.len() as u32 >> 4, 0x1000 >> 4].into_iter().enumerate() {
            t[0x98 + 4 * k..0x9C + 4 * k].copy_from_slice(&v.to_le_bytes());
        }
        t[0xA8] = ty;
        t[0xB0..0xB8].copy_from_slice(&[8, 0, 0, 0, 2, 0, 8, 2]);
        for (k, (n, at)) in [(virt, 0), (d.len() as u64 - virt, virt)].into_iter().enumerate() {
            let c = Chunk { stored: n as u32, pad: 0, size: n as u32, codec: 0 };
            t[0xB8 + 8 * k..0xC0 + 8 * k].copy_from_slice(&chunk_word(&c, 2, at).unwrap().to_le_bytes());
        }
        let n = t.len() as u32;
        t[4..8].copy_from_slice(&n.to_le_bytes());
        t[8..12].copy_from_slice(&n.to_le_bytes());
        t.resize(0x1000, 0);
        t.extend(stored);
        std::fs::write(path, t).unwrap();
    }

    /// A game folder `dir`/game whose x.rpf holds a PSO resource x.zmt with a map of one item, and files for
    /// that entry: a whole file with a second item, so a longer virtual block, its XML with a third, and a
    /// patch that sets its number to 9. Gives the contents that all of them come to too.
    pub(crate) fn grown_resource(dir: &Path) -> (Ctx, PathBuf, Vec<(String, PathBuf)>, Vec<u8>) {
        use crate::pso::{apply, to_xml};
        let mut exts = vec![""; 12];
        exts[11] = "zmt";
        let ctx = Ctx { exe: Exe::with_exts(&exts), ..ctx() };
        let le = |v: &[u32]| v.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
        let top: &[_] = &[(0x61, 0, 21, 0, 0), (0x62, 8, 113, 0, 0x30002), (0x100, 0, 74, 0, 0), (0x100, 0, 74, 0, 0)];
        let pair: &[_] = &[(0x31, 0, 74, 0, 0), (0x32, 4, 74, 0, 0)];
        let (d, virt) = crate::pso::resource::tests::resource(&[(0xC1, 0x20, top), (0x101, 8, pair)], (0xE1, &[]), &[(0x101, le(&[0x71, 0x72])), (0xC1, le(&[5, 0, 1, 0, 1, 0, 0x10001, 0]))], 2);
        let phys = d.len() as u64 - virt;
        let xml = |d: &[u8], n: u32| {
            let x = to_xml(d, d.len() as u64 - phys, &crate::psin::Dict(&|_| None)).unwrap().unwrap();
            let item = format!("    <Item type=\"_0x00000101\">\n      <_0x00000031>0x{:08X}</_0x00000031>\n      <_0x00000032>0x00000012</_0x00000032>\n    </Item>\n", 0x71 - 0x10 * n);
            let i = x.find("    <Item").unwrap();
            format!("{}{item}{}", &x[..i], &x[i..]).replace(&format!("n=\"{n}\""), &format!("n=\"{}\"", n + 1))
        };
        let whole = apply(&d, virt, &xml(&d, 1)).unwrap();
        assert!(whole.len() > d.len() && phys > 0);
        let edit = xml(&whole, 2);
        let want = apply(&whole, whole.len() as u64 - phys, &edit.replace(">5<", ">9<")).unwrap();
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        resource_archive(&game.join("x.rpf"), "x.zmt", 11, &d, virt);
        let patch = br#"{"patches": [{"xpath": "/*/_0x00000061", "expect": "5", "set": "9"}]}"#;
        let files = [("x.zmt", &whole[..]), ("x.zmt.xml", edit.as_bytes()), ("x.zmt.patch.json", patch)].map(|(n, b)| {
            let p = dir.join(n);
            std::fs::write(&p, b).unwrap();
            (format!("x.rpf/{n}"), p)
        });
        (ctx, game, files.into(), want)
    }

    /// Edits go on a whole file whose virtual block is longer than the game's, in a pack and in a loose one.
    #[test]
    fn edits_go_on_a_longer_whole_file() {
        let dir = std::env::temp_dir().join(format!("vicerpf-longer-{}", std::process::id()));
        let (ctx, game, files, want) = grown_resource(&dir);
        pack_files(&ctx, &game, files.clone(), &dir.join("out")).unwrap();
        let a = Archive::open(&ctx.exe, &dir.join("out").join("x.rpf")).unwrap();
        assert_eq!(a.read(&ctx.exe, &a.entries[0]).unwrap(), want);
        // a whole file no longer than the physical block is refused, not cut
        let short = vec![0; (a.entries[0].size - a.entries[0].virt) as usize];
        std::fs::write(&files[0].1, short).unwrap();
        for e in [pack_files(&ctx, &game, files.clone(), &dir.join("out")).unwrap_err(), loose_streamed(&ctx, &game, &files).map(|_| ()).unwrap_err()] {
            assert!(format!("{e:#}").contains("too short for this resource"), "{e:#}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edits_go_on_a_whole_file_in_a_loose_pack() {
        let dir = std::env::temp_dir().join(format!("vicerpf-loosebase-{}", std::process::id()));
        let (ctx, game, files, want) = grown_resource(&dir);
        let a = Archive::open(&ctx.exe, &game.join("x.rpf")).unwrap();
        let old = &a.entries[0];
        let (done, rest) = loose_streamed(&ctx, &game, &files).unwrap();
        assert_eq!((done.len(), done[0].0.as_str(), rest.len()), (1, "stream/x.zmt", 0));
        assert_eq!(write::read_loose(&done[0].1).unwrap(), (want.len() as u64 - (old.size - old.virt), &want[..]));
        // a whole file after the edits replaces them, as in a pack
        let own = a.read(&ctx.exe, old).unwrap();
        std::fs::write(&files[0].1, &own).unwrap();
        let last = vec![files[1].clone(), files[0].clone()];
        let (done, _) = loose_streamed(&ctx, &game, &last).unwrap();
        assert_eq!(write::read_loose(&done[0].1).unwrap().1, own);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// When the list of signed archives cannot be written, the archives put in place go out again and the ones
    /// they replaced come back. Folders stay.
    #[test]
    fn a_pack_that_cannot_write_its_list_puts_the_old_archives_back() {
        let out = std::env::temp_dir().join(format!("vicerpf-nolist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(out.join(SIGNED)).unwrap(); // a folder where the list goes
        std::fs::write(out.join("a.rpf"), b"old").unwrap();
        let built = ["a.rpf", "sub/b.rpf"].map(|rel| {
            let dest = out.join(rel);
            let tmp = PathBuf::from(format!("{}.partial", dest.display()));
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            std::fs::write(&tmp, b"new").unwrap();
            Built { rel: rel.into(), tmp, dest, files: 1, signed: true }
        });
        let e = format!("{:#}", commit(&ctx(), built.into()).unwrap_err());
        assert!(e.contains(SIGNED), "{e}");
        let mut left: Vec<_> = std::fs::read_dir(&out).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!((left, std::fs::read(out.join("a.rpf")).unwrap()), (vec!["a.rpf".to_string(), "sub".to_string(), SIGNED.to_string()], b"old".to_vec()));
        assert_eq!(std::fs::read_dir(out.join("sub")).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(out);
    }

    /// A file called `<archive>.old` that vicerpf did not make stays as it is, after a pack that works and one that does not.
    #[test]
    fn a_file_called_old_is_not_vicerpfs() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-plainold-{}", std::process::id()));
        linked_field(&ctx, &dir);
        let (g, out, f) = (dir.join("g"), dir.join("out"), dir.join("f"));
        std::fs::create_dir_all(&out).unwrap();
        let old = out.join("common.rpf.old");
        std::fs::write(&old, b"the player's backup").unwrap();
        let one = |text: &str| {
            std::fs::write(&f, text).unwrap();
            pack_files(&ctx, &g, vec![("common.rpf/b.txt".to_string(), f.clone())], &out)
        };
        let names = || std::fs::read_dir(&out).unwrap().filter(|n| !n.as_ref().unwrap().file_name().to_str().unwrap().starts_with(SIGNED)).count();
        for text in ["first", "second"] {
            one(text).unwrap();
            assert_eq!(std::fs::read(&old).unwrap(), b"the player's backup", "{text}");
            assert_eq!(names(), 2, "{text}");
        }
        let second = std::fs::read(out.join("common.rpf")).unwrap();
        let _ = std::fs::remove_file(out.join(SIGNED));
        std::fs::create_dir_all(out.join(SIGNED)).unwrap(); // a folder where the list goes
        std::fs::write(&f, b"third").unwrap();
        let mut built = build(&ctx, &g, vec![("common.rpf/b.txt".to_string(), f.clone())], &out, false, Dest::Given(&out)).unwrap();
        built[0].signed = true; // one that goes on the list
        assert!(commit(&ctx, built).is_err());
        assert_eq!(std::fs::read(&old).unwrap(), b"the player's backup");
        assert!(std::fs::read(out.join("common.rpf")).unwrap() == second);
        assert_eq!(names(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A pack stopped after it moved an archive aside, by another process: the next one into that folder puts it back,
    /// one it does not write itself too. Where the new one is in place, that stays.
    #[test]
    fn an_archive_left_aside_goes_back() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-leftaside-{}", std::process::id()));
        linked_field(&ctx, &dir);
        let (g, out, f) = (dir.join("g"), dir.join("out"), dir.join("f"));
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(&f, b"new").unwrap();
        // (the last one is a mod command's, which that one puts back itself)
        for (name, bytes) in [
            ("other.rpf.vicerpf-pack-1.old", "other"),
            ("placed.rpf.vicerpf-pack-1.old", "before"),
            ("placed.rpf", "after"),
            ("plain.rpf.old", "plain"),
            ("x.rpf.vicerpf-pack-.old", "no number"),
            ("modded.rpf.vicerpf-1.old", "a mod's"),
        ] {
            std::fs::write(out.join(name), bytes).unwrap();
        }
        let pack = || pack_files(&ctx, &g, vec![("common.rpf/b.txt".to_string(), f.clone())], &out).unwrap();
        pack();
        let read = |n: &str| std::fs::read_to_string(out.join(n)).unwrap_or_default();
        assert_eq!((read("other.rpf"), read("placed.rpf"), read("plain.rpf.old"), read("x.rpf.vicerpf-pack-.old")), ("other".to_string(), "after".to_string(), "plain".to_string(), "no number".to_string()));
        assert!(!out.join("other.rpf.vicerpf-pack-1.old").exists() && !out.join("plain.rpf").exists());
        assert_eq!((read("modded.rpf.vicerpf-1.old").as_str(), out.join("modded.rpf").exists()), ("a mod's", false));
        // the one it writes
        let packed = std::fs::read(out.join("common.rpf")).unwrap();
        std::fs::rename(out.join("common.rpf"), out.join("common.rpf.vicerpf-pack-1.old")).unwrap();
        let built = build(&ctx, &g, vec![("common.rpf/b.txt".to_string(), f.clone())], &out, false, Dest::Given(&out)).unwrap();
        bring_back(&built).unwrap();
        assert!(std::fs::read(out.join("common.rpf")).unwrap() == packed);
        commit_as(&ctx, built, By::Pack).unwrap();
        assert_eq!(asides(&out.join("common.rpf"), By::Pack).len(), 1);
        drop_as(&out.join("common.rpf"), By::Pack);
        assert!(asides(&out.join("common.rpf"), By::Pack).is_empty() && out.join("common.rpf").is_file());
        // missing, with a plain .old beside it
        std::fs::rename(out.join("common.rpf"), out.join("common.rpf.old")).unwrap();
        assert!(plain_old(&out.join("common.rpf")).unwrap().contains("common.rpf.old"));
        pack();
        assert!(std::fs::read(out.join("common.rpf.old")).unwrap() == packed && plain_old(&out.join("common.rpf")).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// One archive that cannot go back is named, one whose old file is gone too, and the ones after them still go back.
    #[test]
    fn an_archive_that_cannot_go_back_is_named() {
        let out = std::env::temp_dir().join(format!("vicerpf-putback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let (a, b) = (out.join("a.rpf"), out.join("b.rpf"));
        std::fs::create_dir_all(a.join("in the way")).unwrap();
        for p in [&a, &b] {
            std::fs::write(aside(p), b"old").unwrap();
        }
        let c = out.join("c.rpf"); // moved aside, and that file is not there any more
        let left = put_all_back([(a.as_path(), true), (c.as_path(), true), (b.as_path(), true)].into_iter(), By::Mod);
        assert!(left.contains(&format!("{} could not be put back", c.display())) && left.contains("is not there any more"), "{left}");
        assert!(left.contains(&aside(&a).display().to_string()) && !left.contains("b.rpf"), "{left}");
        assert_eq!(std::fs::read(&b).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(out);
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

    /// The archives inside one are made beside its other changes: the same files and words as one after the other, and nothing
    /// is told of the ones inside when something is wrong around them.
    #[test]
    fn archives_inside_are_made_beside_the_rest() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-beside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (cols, stock) = ([(COL_LOC, 24), (COL_NAME, 8)], crate::pso::tests::texts());
        archive(&ctx, &dir.join("in.rpf"), &cols, vec![("b.zmt", None, stock.clone())]);
        archive(&ctx, &dir.join("out.rpf"), &cols, vec![("a.zmt", None, stock.clone()), ("in.rpf", Some(0), std::fs::read(dir.join("in.rpf")).unwrap())]);
        let a = Archive::open(&ctx.exe, &dir.join("out.rpf")).unwrap();
        let xml = crate::pso::to_xml(&stock, 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap();
        // the texts of an entry with this one for `base/a`
        let with = |t: &str| xml.replace(">base/a<", &format!(">{t}<"));
        let make = |files: &[(&str, &str)]| {
            let files = files.iter().enumerate().map(|(i, (rel, text))| {
                std::fs::write(dir.join(i.to_string()), text).unwrap();
                (rel.split('/').map(String::from).collect(), dir.join(i.to_string()))
            });
            let (mut r, mut out) = (Report::default(), Vec::new());
            rebuild(&ctx, &a, files.collect(), Some(&mut out), &mut r).unwrap();
            // each line up to what is wrong or new, with the names its hashes stand for
            let named = |l: &str| ["in.rpf", "a.zmt", "b.zmt", "new.txt"].iter().fold(l.to_string(), |l, n| l.replace(&format!("{:016x}", hash::name64(n)), n));
            let short = |l: &[String]| l.iter().map(|l| named(l.split(": ").next().unwrap())).collect::<Vec<_>>();
            (out, short(&r.errors), short(&r.warnings), short(&r.notes), (r.in_place.iter().map(|l| named(l)).collect::<Vec<_>>(), r.rebuilt))
        };
        let (long, bad) = (with("a text that is longer than it was"), "<");
        let (out, errors, warnings, notes, how) = make(&[("a.zmt.xml", &with("base/x")), ("new.txt", "1"), ("in.rpf/b.zmt.xml", &long), ("in.rpf/new.txt", "2")]);
        assert_eq!((errors, how), (vec![], (vec![], true)));
        assert_eq!(warnings[..2], ["out.rpf/new.txt", "out.rpf/in.rpf/new.txt"], "{warnings:?}");
        assert_eq!(notes, ["entry new.txt is not in out.rpf/in.rpf", "entry new.txt is not in out.rpf"]);
        std::fs::write(dir.join("made.rpf"), out).unwrap();
        let made = Archive::open(&ctx.exe, &dir.join("made.rpf")).unwrap();
        let holds = |a: &Archive, n: &str, t: &str| {
            let e = a.entries.iter().find(|e| e.name == hash::name64(n)).unwrap();
            crate::pso::to_xml(&a.read(&ctx.exe, e).unwrap(), 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap() == t
        };
        let inner = made.nested(&ctx.exe, made.entries.iter().find(|e| e.ty == Some(0)).unwrap(), "in.rpf").unwrap();
        assert!(holds(&made, "a.zmt", &with("base/x")) && holds(&inner, "b.zmt", &long));
        // in place, both of them
        let (_, errors, _, notes, how) = make(&[("a.zmt.xml", &with("base/x")), ("in.rpf/b.zmt.xml", &with("base/y"))]);
        assert_eq!((errors, notes, how), (vec![], vec![], (vec!["out.rpf/in.rpf".into(), "out.rpf".into()], false)));
        // wrong around it, in it, and both: the outer one's first, and then the one inside is not written, so nothing is noted
        for (a, b, wrong) in [(bad, &*long, &["out.rpf/a.zmt"][..]), (&long, bad, &["out.rpf/in.rpf/b.zmt"]), (bad, bad, &["out.rpf/a.zmt", "out.rpf/in.rpf/b.zmt"])] {
            let (out, errors, _, notes, _) = make(&[("a.zmt.xml", a), ("in.rpf/b.zmt.xml", b)]);
            assert_eq!((out.len(), &errors[..], &notes[..]), (0, &wrong.iter().map(|s| s.to_string()).collect::<Vec<_>>()[..], &[][..]));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Plugins are not run side by side: one may keep its files under the same names in its folder each time.
    #[test]
    fn plugins_run_one_at_a_time() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        static NOW: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        static RUNS: AtomicUsize = AtomicUsize::new(0);
        struct Slow;
        impl vicerpf_core::plugin::Converter for Slow {
            fn name(&self) -> &str {
                "slow"
            }
            fn ext(&self) -> &str {
                "slow"
            }
            fn handles(&self, _: &str, _: &[u8]) -> bool {
                true
            }
            fn convert(&self, _: &str, data: &[u8]) -> Result<Vec<u8>> {
                Ok(data.to_vec())
            }
            fn back(&self, _: &str, original: &[u8], _: &[u8]) -> Option<Result<Vec<u8>>> {
                MOST.fetch_max(NOW.fetch_add(1, SeqCst) + 1, SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(300));
                NOW.fetch_sub(1, SeqCst);
                RUNS.fetch_add(1, SeqCst);
                Some(Ok(original.to_vec()))
            }
        }
        let mut ctx = ctx();
        ctx.plugins = vec![Box::new(Slow)];
        let dir = std::env::temp_dir().join(format!("vicerpf-plugins-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (cols, stock) = ([(COL_LOC, 24), (COL_NAME, 8)], crate::pso::tests::texts());
        archive(&ctx, &dir.join("in.rpf"), &cols, vec![("b.zmt", None, stock.clone())]);
        archive(&ctx, &dir.join("out.rpf"), &cols, vec![("a.zmt", None, stock), ("in.rpf", Some(0), std::fs::read(dir.join("in.rpf")).unwrap())]);
        let a = Archive::open(&ctx.exe, &dir.join("out.rpf")).unwrap();
        std::fs::write(dir.join("f"), "x").unwrap();
        let files = ["a.zmt.slow", "in.rpf/b.zmt.slow"].map(|rel| (rel.split('/').map(String::from).collect(), dir.join("f")));
        let mut r = Report::default();
        rebuild(&ctx, &a, files.to_vec(), Some(&mut Vec::new()), &mut r).unwrap();
        assert_eq!((r.errors, RUNS.load(SeqCst), MOST.load(SeqCst)), (vec![], 2, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An archive is read back while the next one is made: what is wrong with it is told before what is wrong with the next,
    /// and nothing that was written stays.
    #[test]
    fn an_archive_that_does_not_read_back_is_told_first() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-read-back-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (game, src, out) = (dir.join("game"), dir.join("mod"), dir.join("out"));
        for (n, text) in [("x", "new"), ("y", "new")] {
            std::fs::create_dir_all(src.join(format!("{n}.rpf"))).unwrap();
            std::fs::create_dir_all(&game).unwrap();
            archive(&ctx, &game.join(format!("{n}.rpf")), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("a.txt", None, b"a".to_vec()), ("a.zmt", None, crate::pso::tests::texts())]);
            std::fs::write(src.join(format!("{n}.rpf/a.txt")), text).unwrap();
        }
        let pack = || pack(&ctx, &game, &src, &out);
        let left = || std::fs::read_dir(&out).map_or(0, |d| d.count());
        pack().unwrap();
        assert_eq!(left(), 2);
        std::fs::remove_dir_all(&out).unwrap();
        let cut = || {
            let out = out.clone();
            WRITTEN.set(Some(Box::new(move || {
                let f = std::fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
                std::fs::OpenOptions::new().write(true).open(f).unwrap().set_len(0x10).unwrap();
            })));
        };
        let failed = || {
            let e = format!("{:#}", pack().unwrap_err());
            assert_eq!(left(), 0, "{e}");
            e
        };
        cut();
        assert!(failed().contains("reading back the archive written"));
        // and with the next one wrong too
        std::fs::write(src.join("y.rpf/a.zmt.xml"), "<").unwrap();
        cut();
        let e = failed();
        assert!(e.contains("reading back the archive written") && !e.contains("reading the XML"), "{e}");
        let e = failed();
        assert!(e.contains("y.rpf/") && e.contains("reading the XML"), "{e}");
        // the last one is read back too, also when it is the only one
        std::fs::remove_dir_all(src.join("y.rpf")).unwrap();
        cut();
        assert!(failed().contains("reading back the archive written"));
        std::fs::remove_dir_all(dir).unwrap();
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

    /// A game `dir/g/GTA` with x.rpf, and a mod `dir/out/mod` whose one file has a name that is not plain;
    /// `run` (game, mod, `dir/out`) refuses it, says which file, and leaves every file as it was.
    #[cfg(unix)]
    pub(crate) fn refuses_a_name_that_is_not_plain(what: &str, manifest: bool, run: impl Fn(&Ctx, &Path, &Path, &Path) -> Result<()>) {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-plain-{what}-{manifest}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (game, out) = (dir.join("g/GTA"), dir.join("out"));
        let src = out.join("mod");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("b.txt", None, b"game".to_vec())]);
        let name = r"..\..\g\GTA\x.rpf\b.txt";
        std::fs::write(src.join(name), b"changed").unwrap();
        if manifest {
            let m = serde_json::json!({ "name": "m", "files": [name.replace('\\', "/")] });
            std::fs::write(src.join(crate::mods::MANIFEST), m.to_string()).unwrap();
        }
        let all = || files(&dir).unwrap().into_iter().map(|(rel, p)| (rel, std::fs::read(p).unwrap())).collect::<Vec<_>>();
        let before = all();
        let r = run(&ctx, &game, &src, &out);
        let after = all();
        let changed: Vec<_> = after.iter().filter(|f| !before.contains(f)).map(|f| &f.0).collect();
        assert!(changed.is_empty() && after.len() == before.len(), "{what}: changed {changed:?}, returned {r:?}");
        let e = format!("{:#}", r.unwrap_err());
        assert!(e.contains(name) && e.contains("rename it"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn pack_takes_plain_names_only() {
        refuses_a_name_that_is_not_plain("pack", false, |c, g, s, o| pack(c, g, s, &o.join("packed")));
    }

    #[cfg(unix)]
    #[test]
    fn pack_takes_plain_names_only_with_a_manifest() {
        refuses_a_name_that_is_not_plain("pack", true, |c, g, s, o| pack(c, g, s, &o.join("packed")));
    }

    #[cfg(unix)]
    #[test]
    fn pack_loose_takes_plain_names_only() {
        refuses_a_name_that_is_not_plain("loose", false, |c, g, s, o| pack_loose(c, g, s, o).map(|_| ()));
    }

    #[cfg(unix)]
    #[test]
    fn pack_loose_takes_plain_names_only_with_a_manifest() {
        refuses_a_name_that_is_not_plain("loose", true, |c, g, s, o| pack_loose(c, g, s, o).map(|_| ()));
    }

    /// Names with spaces, brackets and other languages, and subfolders, pack; with a manifest too.
    #[test]
    fn everyday_names_pack() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-everyday-{}", std::process::id()));
        let (game, src) = (dir.join("game"), dir.join("My mod [v2] (final)"));
        let names = ["my file.txt", "[HD] road (new).txt", "\u{e9}t\u{e9} \u{8f66} \u{43c}\u{43e}\u{434}.txt", "a+b,c;d=e & f'g!.txt", ".hidden"];
        std::fs::create_dir_all(game.join("pack/a b")).unwrap();
        archive(&ctx, &game.join("pack/a b/x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], names.iter().map(|n| (*n, None, b"game".to_vec())).collect());
        std::fs::create_dir_all(src.join("pack/a b/x.rpf")).unwrap();
        for n in names {
            std::fs::write(src.join("pack/a b/x.rpf").join(n), n).unwrap();
        }
        for manifest in [false, true] {
            if manifest {
                let m = serde_json::json!({ "name": "m", "files": names.map(|n| format!("pack/a b/x.rpf/{n}")) });
                std::fs::write(src.join(crate::mods::MANIFEST), m.to_string()).unwrap();
            }
            let out = dir.join(format!("out {manifest}"));
            pack(&ctx, &game, &src, &out).unwrap();
            let a = open_unmapped(&ctx, &out.join("pack/a b/x.rpf")).unwrap();
            for n in names {
                let e = a.entries.iter().find(|e| ctx.names_entry(n, e)).unwrap();
                assert_eq!(a.read(&ctx.exe, e).unwrap(), n.as_bytes(), "{n}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The game's own archive is never the one written: not when the output folder leads to it only once a
    /// folder on the way is made, and not when `g/` of the loose form is the game folder.
    #[test]
    fn the_games_own_archive_is_not_written() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (game, src) = (dir.join("g"), dir.join("src"));
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(src.join("x.rpf")).unwrap();
        archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("b.txt", None, b"game".to_vec())]);
        std::fs::write(src.join("x.rpf/b.txt"), b"changed").unwrap();
        let own = std::fs::read(game.join("x.rpf")).unwrap();
        for r in [pack(&ctx, &game, &src, &dir.join("new/../g")), pack_loose(&ctx, &game, &src, &dir).map(|_| ())] {
            assert!(std::fs::read(game.join("x.rpf")).unwrap() == own, "the game's archive changed: {r:?}");
            assert!(format!("{:#}", r.unwrap_err()).contains("the output folder is the game's"));
        }
        assert_eq!(files(&game).unwrap().iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["x.rpf", "x.start"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Files that the game folder has already stay as they are, also when the output folder gives them another name
    /// than the archive they are made of. What an earlier pack wrote into a `mods` folder in it is written again.
    #[test]
    fn files_in_the_game_folder_are_not_replaced() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-ingame-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cols = [(COL_LOC, 24), (COL_NAME, 8)];
        let mut wrong = Vec::new();
        // the archive edited, another file of the game that the output would replace, the game folder, the output folder
        for (top, other, game, out, loose) in [
            ("audio.rpf", "audio/b.txt", "g", "g", true),
            ("x.rpf", "sub/x.rpf", "g", "g/sub", false),
            ("x.rpf", "sub/x.rpf", "mods/g", "mods/g/sub", false),
            ("x.rpf", "sub/x.rpf", "mods", "mods/sub", false),
            ("x.rpf", "x.rpf", "g", "", true),
        ] {
            let (game, src, out) = (dir.join(game), dir.join("src"), dir.join(out));
            for d in [&game, &src.join(top)] {
                std::fs::create_dir_all(d).unwrap();
            }
            archive(&ctx, &game.join(top), &cols, vec![("b.txt", None, b"game".to_vec())]);
            std::fs::write(src.join(top).join("b.txt"), b"changed").unwrap();
            if other != top {
                std::fs::create_dir_all(game.join(other).parent().unwrap()).unwrap();
                std::fs::write(game.join(other), b"the game's").unwrap();
            }
            let before = std::fs::read(game.join(other)).unwrap();
            let r = if loose { pack_loose(&ctx, &game, &src, &out).map(|_| ()) } else { pack(&ctx, &game, &src, &out) };
            let said = r.err().map(|e| format!("{e:#}")).unwrap_or_default();
            if std::fs::read(game.join(other)).unwrap() != before || !said.contains("the output folder is the game's") {
                wrong.push(format!("{} to {}: {said:?}", game.display(), out.display()));
            }
            std::fs::remove_dir_all(&dir).unwrap();
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        linked_field(&ctx, &dir);
        // new loose files next to the game's own: the mods folder can have any name
        for out in ["g/vicemods/loose/mymod", "g/loose/mymod"] {
            let out = dir.join(out);
            let written = pack_loose(&ctx, &dir.join("g"), &dir.join("mod"), &out).unwrap();
            assert!(written.contains(&"common/b.txt".to_string()), "{written:?}");
            assert_eq!(std::fs::read(out.join("common/b.txt")).unwrap(), b"changed", "{}", out.display());
            assert!(!out.join(".vicerpf-loose-work").exists());
        }
        for _ in 0..2 {
            pack(&ctx, &dir.join("g"), &dir.join("mod"), &dir.join("g/mods/rpf")).unwrap();
            pack_loose(&ctx, &dir.join("g"), &dir.join("mod"), &dir.join("g/Mods/loose")).unwrap();
        }
        // a loose resource
        let own = dir.join("stream/a.ztyp");
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, b"the game's").unwrap();
        assert!(not_the_games(&own, &dir.join("stream"), "stream/a.ztyp", None).is_err());
        assert!(not_the_games(&own, &dir.join("g"), "stream/a.ztyp", None).is_ok());
        assert!(not_the_games(&dir.join("stream/b.ztyp"), &dir.join("stream"), "stream/b.ztyp", None).is_ok());
        // a path that can't be read, for another reason than that nothing is there, is not taken for a free one
        #[cfg(unix)]
        {
            crate::mods::tests::link(&dir.join("round"), &dir.join("round"));
            assert!(not_the_games(&dir.join("round"), &dir.join("g"), "round", None).is_err());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Another spelling of a folder is the same folder: the mod folder by the computer's own share.
    #[cfg(windows)]
    #[test]
    fn folders_are_told_apart_by_what_they_are() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-spelling-{}", std::process::id()));
        linked_field(&ctx, &dir);
        crate::mods::tests::link(&dir.join("mine"), &dir.join("mod/out"));
        let mut out = Vec::new();
        for other in crate::mods::tests::by_share(&dir) {
            assert!(crate::mods::under(&other.join("mod/pack"), &dir.join("mod")).unwrap() && crate::mods::under(&dir.join("mod"), &other).unwrap());
            assert!(!crate::mods::under(&other.join("mine"), &dir.join("mod")).unwrap());
            let r = pack(&ctx, &dir.join("g"), &other.join("mod"), &dir.join("mod/out"));
            assert!(format!("{:#}", r.unwrap_err()).contains("choose another --out"));
            let r = crate::live::live(&ctx, &dir.join("g"), &other.join("mod"), Some(&dir.join("mod/out")), None, false);
            assert!(format!("{:#}", r.unwrap_err()).contains("choose another --out"));
            let r = pack(&ctx, &other.join("g"), &dir.join("mod"), &dir.join("g"));
            assert!(format!("{:#}", r.unwrap_err()).contains("the output folder is the game's"));
            out.push(other.join("g"));
        }
        out.push(dir.join("g").canonicalize().unwrap());
        let all = || files(&dir).unwrap().into_iter().map(|(rel, p)| (rel, std::fs::read(p).unwrap())).collect::<Vec<_>>();
        let before = all();
        for out in out {
            let r = [pack(&ctx, &dir.join("g"), &dir.join("mod"), &out), crate::live::live(&ctx, &dir.join("g"), &dir.join("mod"), Some(&out), None, false)];
            for r in r {
                assert!(format!("{:#}", r.unwrap_err()).contains("the output folder is the game's"), "{}", out.display());
                assert!(all() == before, "{}: a file changed", out.display());
            }
        }
        assert_eq!(files(&dir.join("mine")).unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Files that can't be replaced now (on a share, ones that are open elsewhere) are not lost.
    #[cfg(windows)]
    #[test]
    fn output_that_cannot_be_replaced_stays() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-openout-{}", std::process::id()));
        linked_field(&ctx, &dir);
        for other in crate::mods::tests::by_share(&dir) {
            for (at, loose) in [("out/vicerpf-signed.txt", false), ("loose/common/b.txt", true)] {
                let make = || match loose {
                    true => pack_loose(&ctx, &dir.join("g"), &dir.join("mod"), &other.join("loose")).map(|_| ()),
                    false => {
                        let b = Built { rel: "b.txt".into(), tmp: PathBuf::new(), dest: dir.join("mine/b.txt"), files: 1, signed: true };
                        signed_list(&other.join("out"), &[], &[b])
                    }
                };
                std::fs::create_dir_all(dir.join(at).parent().unwrap()).unwrap();
                make().unwrap();
                let new = std::fs::read(dir.join(at)).unwrap();
                std::fs::write(dir.join(at), b"old").unwrap();
                let open = std::fs::File::open(other.join(at)).unwrap();
                let r = make();
                drop(open);
                let now = std::fs::read(dir.join(at)).unwrap_or_else(|e| panic!("{at}: gone ({e}), {r:?}"));
                assert!(now == if r.is_ok() { new } else { b"old".to_vec() }, "{at}: {r:?}");
                make().unwrap();
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A second name of one of the game's archives counts as the game's, also when it is in a mods folder. A copy of
    /// one does not, and neither does a second name of an archive in the game's own `mods` folder.
    #[test]
    fn an_archive_of_the_game_is_known_by_its_file() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-byfile-{}", std::process::id()));
        linked_field(&ctx, &dir);
        let (g, root) = (dir.join("g"), dir.join("mine"));
        std::fs::create_dir_all(g.join("mods/rpf")).unwrap();
        std::fs::create_dir_all(root.join("rpf")).unwrap();
        std::fs::copy(g.join("common.rpf"), g.join("mods/rpf/y.rpf")).unwrap();
        std::fs::copy(g.join("common.rpf"), root.join("rpf/common.rpf")).unwrap();
        std::fs::hard_link(g.join("pack/s/x.rpf"), root.join("rpf/x.rpf")).unwrap();
        std::fs::hard_link(g.join("mods/rpf/y.rpf"), root.join("rpf/y.rpf")).unwrap();
        for (rel, ok) in [("x.rpf", false), ("y.rpf", true), ("common.rpf", true)] {
            let r = not_the_games(&root.join("rpf").join(rel), &g, rel, Some(&root));
            assert_eq!(r.is_ok(), ok, "{rel}: {r:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Many files checked with one list of folders: each folder and each file has its own answer.
    #[test]
    fn a_folder_looked_up_once_answers_for_itself() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-onelookup-{}", std::process::id()));
        linked_field(&ctx, &dir);
        std::fs::write(dir.join("g/more.txt"), b"game").unwrap();
        crate::mods::tests::link(&dir.join("g/pack"), &dir.join("mine/linked"));
        let mut folders = HashMap::new();
        for _ in 0..2 {
            for (at, rel, ok) in [
                ("mine/b.txt", "common/b.txt", true),
                ("mine/linked/s/x.rpf", "common/linked/s/x.rpf", false),
                ("g/more.txt", "common/more.txt", false),
                ("mine/b.txt", "common/c.txt", true),
            ] {
                assert_eq!(not_the_games_of(&dir.join(at), &dir.join("g"), rel, None, &mut folders).is_ok(), ok, "{at}");
            }
        }
        assert_eq!(folders.len(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file that is in the way of a new one is taken away, not written into: it may be another file's second name.
    #[test]
    fn output_is_not_written_into_a_file_with_two_names() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-twonames-{}", std::process::id()));
        linked_field(&ctx, &dir);
        let mine = dir.join("mine/b.txt");
        for (at, loose) in [("out/common.rpf.partial", false), ("out/vicerpf-signed.txt", false), ("loose/common/b.txt", true)] {
            let at = dir.join(at);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::hard_link(&mine, &at).unwrap();
            if loose {
                pack_loose(&ctx, &dir.join("g"), &dir.join("mod"), &dir.join("loose")).unwrap();
            } else {
                pack(&ctx, &dir.join("g"), &dir.join("mod"), &dir.join("out")).unwrap();
            }
            assert_eq!(std::fs::read(&mine).unwrap(), b"mine", "{}", at.display());
            // vicerpf gives no file of its own this name, so it is the person's and stays
            assert!(!at.ends_with("common.rpf.partial") || std::fs::read(&at).unwrap() == b"mine");
        }
        let to = dir.join("new.json");
        std::fs::hard_link(&mine, dir.join("new.json.partial")).unwrap();
        crate::mods::write_json(&to, &serde_json::json!({})).unwrap();
        assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
        assert_eq!(std::fs::read(dir.join("new.json.partial")).unwrap(), b"mine");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A game `dir/g` (common.rpf, pack/s/x.rpf), a mod `dir/mod` that edits both, the same mod in a folder
    /// `dir/top/pack`, and `dir/mine` with files of its own.
    pub(crate) fn linked_field(ctx: &Ctx, dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
        for rel in ["common.rpf", "pack/s/x.rpf"] {
            std::fs::create_dir_all(dir.join("g").join(rel).parent().unwrap()).unwrap();
            archive(ctx, &dir.join("g").join(rel), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("b.txt", None, b"game".to_vec())]);
            for m in ["mod", "top/pack"] {
                std::fs::create_dir_all(dir.join(m).join(rel)).unwrap();
                std::fs::write(dir.join(m).join(rel).join("b.txt"), b"changed").unwrap();
            }
        }
        std::fs::create_dir_all(dir.join("mine/new")).unwrap();
        std::fs::write(dir.join("mine/b.txt"), b"mine").unwrap();
    }

    /// `run` (game, mod, the folder all are in, output folder) with links in the mod folder where the output
    /// goes: refused, naming the link, with every file as it was and the links in place.
    pub(crate) fn refuses_output_through_links(what: &str, run: impl Fn(&Ctx, &Path, &Path, &Path, &Path) -> Result<()>) {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-links-{what}-{}", std::process::id()));
        // (mod, output folder, the links: at, to), the first link the one named
        type Case<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);
        let mut cases: Vec<Case> = vec![
            ("mod", "mod/out", &[("mod/out", "mine")]),
            ("mod", "mod/out/new", &[("mod/out", "mine")]),
            ("mod", "mod/out", &[("mod/out/common", "mine"), ("mod/out/pack/s", "mine")]),
            ("mod", "mod/out", &[("mod/out/.vicerpf-loose-work", "mine")]),
            ("mod", "way/out", &[("mod/sub/out", "mine"), ("way", "mod/sub")]),
            ("mod", "way", &[("mod/out", "mine"), ("way", "mod/out")]),
            ("way", "way/out", &[("mod/out", "mine"), ("way", "mod")]),
            // the output folder is the mod folder, or one the mod folder is in
            ("mod", "mod", &[("mod/pack/z", "mine")]),
            ("top/pack", "top", &[("top/pack/s", "mine")]),
        ];
        if cfg!(windows) {
            cases.push(("mod", "MOD/OUT", &[("mod/out", "mine")]));
        }
        if cfg!(unix) {
            cases.push(("mod", "mod/out", &[("mod/out/common.rpf.partial", "g/common.rpf")]));
            cases.push(("mod", "mod/out", &[("mod/out/common/b.txt", "mine/b.txt")]));
            cases.push(("mod", "mod/out", &[("mod/out/vicerpf-signed.txt", "mine/b.txt")]));
            cases.push(("mod", "mod/out", &[("mod/out", "nothing")]));
        }
        let mut wrong = Vec::new();
        for (src, out, links) in cases {
            linked_field(&ctx, &dir);
            for (at, to) in links {
                crate::mods::tests::link(&dir.join(to), &dir.join(at));
            }
            let all = || files(&dir).unwrap().into_iter().map(|(rel, p)| (rel, std::fs::read(p).unwrap())).collect::<Vec<_>>();
            let before = all();
            let r = run(&ctx, &dir.join("g"), &dir.join(src), &dir, &dir.join(out));
            let changed: Vec<_> = all().into_iter().filter(|f| !before.contains(f)).map(|f| f.0).collect();
            let gone: Vec<_> = links.iter().filter(|l| !dir.join(l.0).is_symlink()).map(|l| l.0).collect();
            let name = Path::new(links[0].0).file_name().unwrap().to_str().unwrap();
            let said = r.as_ref().err().map(|e| format!("{e:#}").replace('\\', "/")).unwrap_or_default();
            // the MCP server refuses an output folder that leads nowhere on its own
            let named = what == "mcp" && links[0].1 == "nothing" && r.is_err() || (said.to_lowercase().contains(&format!("/{name}: a link")) && said.contains("choose another --out"));
            if !changed.is_empty() || all().len() != before.len() || !gone.is_empty() || !named {
                wrong.push(format!("{src} to {out} with {links:?}: changed {changed:?}, links gone {gone:?}, returned {r:?}"));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(wrong.is_empty(), "{what}:\n{}", wrong.join("\n"));
    }

    #[test]
    fn pack_refuses_output_through_links() {
        refuses_output_through_links("pack", |c, g, s, _, o| pack(c, g, s, o));
    }

    #[test]
    fn pack_loose_refuses_output_through_links() {
        refuses_output_through_links("loose", |c, g, s, _, o| pack_loose(c, g, s, o).map(|_| ()));
    }

    /// A link the user has outside the mod folder works as the output folder, on the way to it or under it;
    /// so does a plain folder in the mod folder, a second time too, also when the mod folder is reached by a link.
    #[test]
    fn links_outside_the_mod_folder_work() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-linksok-{}", std::process::id()));
        for loose in [false, true] {
            linked_field(&ctx, &dir);
            for (at, to) in [("way", "mine"), ("own/common", "mine"), ("own/pack", "mine"), ("in", "mod"), ("mod/other", "mine")] {
                crate::mods::tests::link(&dir.join(to), &dir.join(at));
            }
            for (src, out) in [("mod", "way"), ("mod", "way/new"), ("mod", "own"), ("mod", "mod/out"), ("mod", "mod/out"), ("in", "in/out/deep"), ("mod", "mod/not/../there")] {
                let (s, o) = (dir.join(src), dir.join(out));
                if loose { pack_loose(&ctx, &dir.join("g"), &s, &o).map(|_| ()) } else { pack(&ctx, &dir.join("g"), &s, &o) }.unwrap_or_else(|e| panic!("{src} to {out}: {e:#}"));
                assert!(o.join(if loose { "common/b.txt" } else { "common.rpf" }).is_file(), "{out}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A build that fails removes the folders it made and no other: an empty output folder that was there
    /// stays, and so do a link to a folder and the folders beside a path with `..`.
    #[test]
    fn a_failed_build_leaves_the_folders_that_were_there() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (game, src) = (dir.join("g"), dir.join("src"));
        std::fs::create_dir_all(game.join("pack")).unwrap();
        std::fs::create_dir_all(src.join("pack/x.rpf")).unwrap();
        archive(&ctx, &game.join("pack/x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lang", None, table())]);
        let mut t = table();
        t[0x60..].fill(0xFF);
        std::fs::write(src.join("pack/x.rpf/lang"), t).unwrap();
        for d in ["empty", "full/pack", "none", "par/sub", "linked"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("full/keep.txt"), b"keep").unwrap();
        crate::mods::tests::link(&dir.join("full"), &dir.join("to_full"));
        crate::mods::tests::link(&dir.join("none"), &dir.join("to_none"));
        crate::mods::tests::link(&dir.join("none"), &dir.join("linked/pack"));
        let folders = || {
            let (mut all, mut todo) = (Vec::new(), vec![dir.clone()]);
            while let Some(d) = todo.pop() {
                for f in std::fs::read_dir(d).unwrap().flatten() {
                    if f.file_type().unwrap().is_dir() {
                        todo.push(f.path());
                    }
                    all.push(f.path());
                }
            }
            all.sort();
            all
        };
        let before = folders();
        for out in ["empty", "full", "to_full", "to_none", "linked", "par/sub/../../far", "not/there/yet"] {
            assert!(pack(&ctx, &game, &src, &dir.join(out)).is_err(), "{out}");
            let after = folders();
            let gone: Vec<_> = before.iter().filter(|f| !after.contains(f)).collect();
            let left: Vec<_> = after.iter().filter(|f| !before.contains(f)).collect();
            assert!(gone.is_empty() && left.is_empty(), "{out}: gone {gone:?}, left {left:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A name that not every system can use is refused on all of them, and one that does not show is spelled out.
    #[test]
    fn a_name_not_every_system_has_is_refused() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-names-{}", std::process::id()));
        let names: &[(&str, &str)] = if cfg!(unix) { &[("aux.txt", "aux.txt"), ("notes: v2.txt", "notes: v2.txt"), ("Icon\r", "Icon\\r")] } else { &[("aux.txt", "aux.txt")] };
        for (name, shown) in names {
            linked_field(&ctx, &dir);
            // Windows makes such a file only by a path in its `\\?\` form, which `canonicalize` gives
            let src = dir.join("mod").canonicalize().unwrap();
            std::fs::write(src.join("common.rpf").join(name), b"x").unwrap();
            let out = dir.join("out");
            for r in [pack(&ctx, &dir.join("g"), &src, &out), pack_loose(&ctx, &dir.join("g"), &src, &out).map(|_| ())] {
                let e = format!("{:#}", r.unwrap_err());
                assert!(e.contains(shown) && e.contains("rename it") && e.contains("control character"), "{e}");
                assert!(!e.contains('\r') && !out.exists(), "{e}");
            }
        }
        std::fs::remove_dir_all(dir.canonicalize().unwrap()).unwrap();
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

    /// A folder with the name of an entry beside it (`default/` and `default.zmt`): a converted form, a patch or an edit of an
    /// entry in the folder is that entry's, and a file of no entry in it stays the first one's converted form.
    #[test]
    fn a_folder_named_as_an_entry_beside_it() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-beside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        archive(&ctx, &dir.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("default", None, table()), ("default/misc.zmt", None, table())]);
        let a = Archive::open(&ctx.exe, &dir.join("x.rpf")).unwrap();
        let put = |name: &str, d: &[u8]| {
            let f = dir.join(name);
            std::fs::write(&f, d).unwrap();
            let mut r = Report::default();
            rebuild(&ctx, &a, vec![(vec!["default".into(), name.into()], f)], None, &mut r).unwrap();
            r.errors
        };
        assert_eq!(put("misc.zmt.json", br#"{"0x7C407083": "Edit"}"#), Vec::<String>::new());
        assert_eq!(put("misc.zmt.delete", b""), Vec::<String>::new());
        let first = format!("{:016x}", vicerpf_core::hash::name64("default"));
        let e = put("other.zmt.json", br#"{"0x7C407083": "Edit"}"#);
        assert!(e.len() == 1 && e[0].contains(&format!("{first} takes ")), "{e:?}");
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
        // one whose last region (4 bytes at the physical block's start) is given 8 more, across the end of the virtual block
        let mut cut = d.clone();
        let rg = u64::from_le_bytes(d[0x38..0x40].try_into().unwrap()) as usize - 0x5000_0000;
        cut[rg + 4..rg + 8].copy_from_slice(&8u32.to_le_bytes());
        cut[rg + 8..rg + 16].copy_from_slice(&(0x5000_0000 + virt - 4).to_le_bytes());
        assert!(unreadable(pf, &cut, "x.zmt", virt).is_some_and(|p| p.starts_with("region 1 (type 000000b2, 0x8 bytes at ")), "{:?}", unreadable(pf, &cut, "x.zmt", virt));
        // a rebuild refuses one as a new entry, which is all virtual (its region across the first 64 KiB), and names the
        // file, whose folder is the mod's
        cut.resize(0x1_0200, 0);
        cut[rg + 8..rg + 16].copy_from_slice(&0x5000_FFFCu64.to_le_bytes());
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-cut-region-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a_mod")).unwrap();
        archive(&ctx, &dir.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("old", None, table())]);
        let (a, file) = (Archive::open(&ctx.exe, &dir.join("x.rpf")).unwrap(), dir.join("a_mod").join("x.zmt"));
        for (bytes, refused) in [(&cut, true), (&d, false)] {
            std::fs::write(&file, bytes).unwrap();
            let mut r = Report::default();
            let _ = rebuild(&ctx, &a, vec![(vec!["x.zmt".into()], file.clone())], None, &mut r);
            let named = |e: &String| e.contains("/x.zmt: region 1 ") && e.contains("lies across two") && e.contains(&file.display().to_string());
            assert_eq!(r.errors.iter().any(named), refused, "{:?}", r.errors);
        }
        drop(a);
        let _ = std::fs::remove_dir_all(dir);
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

    /// A new resource comes as a loose resource (RSC8) or a sized resource file (VRES): both give the
    /// virtual block's size and the blocks; any other file is taken as it is.
    #[test]
    fn a_resource_file_says_its_blocks() {
        let body: Vec<u8> = (0..0x50u8).collect();
        let mut loc = vec![0u8; 8];
        loc[..4].copy_from_slice(&(0x30u32 | 2).to_le_bytes());
        loc[4..].copy_from_slice(&(0x20u32 | 1).to_le_bytes());
        let loose = write::loose_resource(&loc, &body, Some(0x30)).unwrap();
        assert_eq!(resource_file(loose), (Some(0x30), body.clone()));
        let mut vres = b"VRES".to_vec();
        for w in [1u32, 0x30, 0x20] {
            vres.extend(w.to_le_bytes());
        }
        vres.extend(&body);
        assert_eq!(resource_file(vres), (Some(0x30), body.clone()));
        assert_eq!(resource_file(b"just a file".to_vec()), (None, b"just a file".to_vec()));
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

    /// In one mod folder the whole file goes first and the edits on top of it, whatever their names are: files
    /// are listed by name, and an edit under the entry's hash comes before the whole file under its name. A
    /// later mod's whole file still replaces the edits of the mod before it.
    #[test]
    fn a_whole_file_goes_before_the_edits_of_its_mod() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-wholefirst-{}", std::process::id()));
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lang", None, table())]);
        let mut raw = table();
        raw[0xF0] = 0xAA; // a byte of the raw file that the game's table does not have
        let hashed = format!("x.rpf/{:016x}.json", vicerpf_core::hash::name64("lang"));
        assert!(hashed.as_str() < "x.rpf/lang");
        for m in ["one", "two"] {
            std::fs::create_dir_all(dir.join(m).join("x.rpf")).unwrap();
            std::fs::write(dir.join(m).join("x.rpf/lang"), &raw).unwrap();
        }
        std::fs::write(dir.join("one").join(&hashed), br#"{"0x7C407083": "Edit"}"#).unwrap();
        let file = |m: &str, rel: &str| (rel.to_string(), dir.join(m).join(rel));
        let packed = |files: Vec<(String, PathBuf)>, name: &str| {
            let out = dir.join(name);
            pack_files(&ctx, &game, files, &out).unwrap();
            let a = Archive::open(&ctx.exe, &out.join("x.rpf")).unwrap();
            let d = a.read(&ctx.exe, &a.entries[0]).unwrap();
            (d[0xF0], texttable::entries(&d).unwrap().unwrap()[0].1.clone())
        };
        let one = || vec![file("one", &hashed), file("one", "x.rpf/lang")];
        assert_eq!(packed(one(), "a"), (0xAA, "Edit".to_string()));
        let mut two = one();
        two.push(file("two", "x.rpf/lang"));
        assert_eq!(packed(two, "b"), (0xAA, "Cash".to_string()));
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

    /// An added file named by its hash takes the 32-bit hash another entry of that hash has, so the game finds it. It
    /// has none when that one is 0, and when entries of its type have none (a zmap).
    #[test]
    fn a_new_file_named_by_a_hash_takes_the_joaat_of_its_siblings() {
        let ctx = Ctx { exe: Exe::with_exts(&["rpf", "ztyp", "zmap", "xml"]), ..ctx() };
        let dir = std::env::temp_dir().join(format!("vicerpf-sibling-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        let (known, zero) = (hash::name64("area"), hash::name64("other"));
        let first = dir.join("first.rpf");
        archive(&ctx, &first, &[(COL_LOC, 24), (COL_NAME, 8), (COL_HASH32, 4)], vec![("lang", None, table())]);
        let sibling = |name, j| write::Change { virt: None, name, hash32: Some(j), ty: Some(3), bytes: b"<a/>".to_vec(), raw: false };
        let a = Archive::open(&ctx.exe, &first).unwrap();
        write::rebuild(&ctx.exe, &a, vec![sibling(known, hash::joaat("area")), sibling(zero, 0)], &mut std::fs::File::create(game.join("x.rpf")).unwrap()).unwrap();
        let file = dir.join("new");
        std::fs::write(&file, b"new").unwrap();
        let added = [(known, "ztyp"), (known, "zmap"), (zero, "ztyp")].map(|(h, x)| (format!("x.rpf/{h:016x}.{x}"), file.clone())).to_vec();
        let out = dir.join("out");
        pack_files(&ctx, &game, added, &out).unwrap();
        let a = Archive::open(&ctx.exe, &out.join("x.rpf")).unwrap();
        let of = |name: u64, ty: u8| a.entries.iter().find(|e| e.name == name && e.ty == Some(ty)).expect("added").hash32.filter(|&j| j != 0);
        assert_eq!((of(known, 1), of(known, 2), of(zero, 1)), (Some(hash::joaat("area")), None, None));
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

    /// A bank the game loads whole takes another sound of the old one's length, or a shorter one, at its own size. An
    /// added sound, and an .opus file of another size, are refused. A bank the table doesn't list may change size.
    #[test]
    fn a_bank_the_game_loads_whole_keeps_its_size() {
        use crate::sound::{of_stream, tests::opus_bank, wav16, Pcm};
        let mut ctx = ctx();
        ["core.metadata.rpf", "sfx/core.test.rpf", "bank.awc", "streamed.awc", "outer.awc"].iter().for_each(|n| {
            ctx.names.add(n);
        });
        let dir = std::env::temp_dir().join(format!("vicerpf-loadedbank-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cols = [(COL_LOC, 24), (COL_NAME, 8)];
        let (bank, s) = opus_bank(1, 72_000, 60);
        archive(&ctx, &dir.join("pack.rpf"), &cols, vec![("bank.awc", None, bank.clone()), ("streamed.awc", None, bank.clone())]);
        // the bank table: two records, laid out as the game's
        let record = |pack, name| [crate::awc::bank_hash(pack, name), bank.len() as u32, 0, 2048, 7, 4];
        let table: Vec<u8> = [&[0, 0][..], &record("core.test.rpf", "bank.awc"), &record("audio.rpf", "outer.awc")].concat().iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
        write::empty_archive(&dir.join("start.rpf"), &cols);
        let row = write::Change { virt: None, name: crate::awc::BANK_TABLE, hash32: None, ty: None, bytes: table, raw: false };
        write::rebuild(&ctx.exe, &Archive::open(&ctx.exe, &dir.join("start.rpf")).unwrap(), vec![row], &mut std::fs::File::create(dir.join("meta.rpf")).unwrap()).unwrap();
        let read = |n: &str| std::fs::read(dir.join(n)).unwrap();
        archive(&ctx, &dir.join("audio.rpf"), &cols, vec![("core.metadata.rpf", Some(0), read("meta.rpf")), ("sfx/core.test.rpf", Some(0), read("pack.rpf")), ("a.zmt", None, crate::pso::tests::texts()), ("outer.awc", None, bank.clone())]);
        let a = Archive::open(&ctx.exe, &dir.join("audio.rpf")).unwrap();
        let more = std::cell::RefCell::new(Vec::new());

        let own = of_stream(&s).unwrap();
        let sound = |n: usize| wav16(&Pcm { samples: own.samples.iter().cycle().take(n).map(|v| v * 0.5).collect(), channels: 1, rate: 48_000 });
        // the errors, and the size the bank has in what is written
        let put = |bank: &str, file: &str, bytes: Vec<u8>| {
            let p = dir.join(file);
            std::fs::write(&p, bytes).unwrap();
            let (mut r, mut out) = (Report::default(), Vec::new());
            let files = std::iter::once((["sfx", "core.test.rpf", bank, file].map(String::from).to_vec(), p)).chain(more.borrow().clone());
            rebuild(&ctx, &a, files.collect(), Some(&mut out), &mut r).unwrap();
            assert!(r.table.is_none());
            if !r.errors.is_empty() {
                return Err(r.errors.join("; "));
            }
            std::fs::write(dir.join("out.rpf"), out).unwrap();
            let (b, e) = ctx.open(&format!("{}/out.rpf/sfx/core.test.rpf/{bank}", dir.display())).unwrap();
            Ok(b.read(&ctx.exe, &e.unwrap()).unwrap())
        };
        let name = format!("000_{:08x}.wav", s.hash);
        // a longer sound is refused, not encoded at a lower bitrate
        for n in [72_960, 80_000] {
            let err = put("bank.awc", &name, sound(n)).unwrap_err();
            assert!(err.contains("the game loads this bank whole") && err.contains("the sound it replaces is 1.50"), "{err}");
        }
        assert!(put("streamed.awc", &name, sound(80_000)).is_ok());
        for n in [72_000, 40_000, 72_959] {
            let new = put("bank.awc", &name, sound(n)).unwrap();
            assert!(new.len() == bank.len() && new != bank, "{n} samples");
        }
        let streamed = put("streamed.awc", &name, sound(72_000)).unwrap();
        assert!(streamed.len() > bank.len(), "at the encoder's own bitrate: {} and {}", streamed.len(), bank.len());
        let err = put("bank.awc", "new_beep.wav", sound(72_000)).unwrap_err();
        assert!(err.contains("the game loads this bank whole") && err.contains("give it as a .wav"), "{err}");
        // an .opus file goes in as it is
        let big = crate::sound::ogg_opus(&crate::sound::decode(&sound(72_000)).unwrap()).unwrap();
        let err = put("bank.awc", &name.replace(".wav", ".opus"), big).unwrap_err();
        assert!(err.contains(&format!("at the {} bytes", bank.len())), "{err}");
        // the same with a converted file beside the pack, where the pack is made at the same time
        let xml = crate::pso::to_xml(&crate::pso::tests::texts(), 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap();
        std::fs::write(dir.join("a.xml"), xml.replace(">base/a<", ">base/x<")).unwrap();
        more.borrow_mut().push((vec!["a.zmt.xml".to_string()], dir.join("a.xml")));
        let alone = put("bank.awc", &name, sound(72_000)).unwrap();
        assert!(alone.len() == bank.len() && alone != bank);
        let big = std::fs::read(dir.join(name.replace(".wav", ".opus"))).unwrap();
        let beside = put("bank.awc", &name.replace(".wav", ".opus"), big).unwrap_err();
        assert_eq!(beside, err);
        // and with a bank beside it that changes size: refused when the table lists it, whatever is in the pack
        std::fs::copy(dir.join(name.replace(".wav", ".opus")), dir.join("outer.opus")).unwrap();
        more.borrow_mut().push((vec!["outer.awc".to_string(), name.replace(".wav", ".opus")], dir.join("outer.opus")));
        let err = put("bank.awc", &name, sound(72_000)).unwrap_err();
        assert!(err.contains("outer.awc") && err.contains("the game loads this bank whole") && !err.contains("; "), "{err}");
        // --loose builds the archive in audio.rpf on its own: the table still holds
        let at = dir.join("mod/audio.rpf/sfx/core.test.rpf/bank.awc");
        std::fs::create_dir_all(&at).unwrap();
        let loose = |ext: &str| {
            std::fs::copy(dir.join(name.replace(".wav", ext)), at.join(name.replace(".wav", ext))).unwrap();
            let r = pack_loose(&ctx, &dir, &dir.join("mod"), &dir.join("loose"));
            std::fs::remove_file(at.join(name.replace(".wav", ext))).unwrap();
            r.map_err(|e| format!("{e:#}"))
        };
        assert_eq!(loose(".wav").unwrap(), ["audio/sfx/core.test.rpf"]);
        let (b, e) = ctx.open(&format!("{}/loose/audio/sfx/core.test.rpf/bank.awc", dir.display())).unwrap();
        let new = b.read(&ctx.exe, &e.unwrap()).unwrap();
        assert!(new.len() == bank.len() && new != bank);
        let err = loose(".opus").unwrap_err();
        assert!(err.contains("the game loads this bank whole"), "{err}");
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

    /// `mod check --json` of a mod that is refused for a file name or a link prints its JSON, with the refusal in
    /// `errors`, for a folder, a zip and another tool's package. Nothing is read through the link or written outside.
    #[test]
    fn a_refused_mod_is_json_too() {
        use crate::mods::tests::{a_mod, a_zip, game, left_in_temp, link, one_temp, snapshot};
        let _one = one_temp();
        let ctx = Ctx { json: true, ..ctx() };
        let dir = std::env::temp_dir().join(format!("vicerpf-check-json-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let out = dir.join("outside");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("hello.txt"), "SECRET").unwrap();
        let own = |name: &str, file: &str| format!(r#"{{"name":"{name}","version":"1","description":"","build":"1.0.2.1","files":["{file}"]}}"#);
        let or = |body: &str| format!(r#"{{"schema":"openrage-mod/1","id":"o","archive_patches":[{{"archive":"a.rpf","row":["hello.txt"],"body":"{body}"}}]}}"#);
        let folder = |n: &str, manifest: &str, text: &str| {
            let d = a_mod(&dir, n, &[("a.rpf/w.xml", b"<w a='1'/>")]);
            std::fs::remove_file(d.join("vicerpf-mod.json")).unwrap(); // a good one, from a_mod
            std::fs::write(d.join(manifest), text).unwrap();
            d
        };
        let path = folder("path", "vicerpf-mod.json", &own("m", "../outside/hello.txt"));
        let name = folder("name", "vicerpf-mod.json", &own("../m", "a.rpf/w.xml"));
        let behind = folder("behind", "vicerpf-mod.json", &own("m", "sub/hello.txt"));
        link(&out, &behind.join("sub"));
        let or_path = folder("or-path", "mod.json", &or("../outside/hello.txt"));
        let or_behind = folder("or-behind", "mod.json", &or("sub/hello.txt"));
        link(&out, &or_behind.join("sub"));
        let zip = |n: &str, files: &[(&str, &[u8])]| {
            let z = dir.join(n);
            a_zip(&z, files);
            z
        };
        let (m, o) = (own("m", "a.rpf/w.xml"), or("../outside/hello.txt"));
        let stray = zip("stray.zip", &[("vicerpf-mod.json", m.as_bytes()), ("a.rpf/w.xml", b"<w a='1'/>"), ("../stray.txt", b"x")]);
        let zipped = zip("name.zip", &[("vicerpf-mod.json", own("m", "../outside/hello.txt").as_bytes()), ("a.rpf/w.xml", b"<w a='1'/>")]);
        let or_zip = zip("or.zip", &[("mod.json", o.as_bytes())]);
        let linked = dir.join("linked.zip");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&linked).unwrap());
        let how = zip::write::SimpleFileOptions::default();
        z.start_file("vicerpf-mod.json", how).unwrap();
        std::io::Write::write_all(&mut z, m.as_bytes()).unwrap();
        z.add_symlink("a.rpf/hello.txt", "../../outside/hello.txt", how).unwrap();
        z.finish().unwrap();
        // no mod: a plain error line, and nothing on stdout
        let text = zip("t.zip", &[("readme.txt", b"x")]);
        std::fs::write(dir.join("not.zip"), "hello").unwrap();
        let two = zip("two.zip", &[("x/vicerpf-mod.json", m.as_bytes()), ("x/a.rpf/w.xml", b"<w/>"), ("y/vicerpf-mod.json", m.as_bytes()), ("y/a.rpf/w.xml", b"<w/>")]);
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        let before = snapshot(&dir);
        let run = |src: &Path| {
            let mut out = Vec::new();
            let r = check_to(&ctx, &g, src, None, &mut out);
            (r, String::from_utf8(out).unwrap())
        };
        // one that is fine says which mod it is, null for what the manifest leaves out or leaves empty
        let good = dir.join("good");
        std::fs::create_dir_all(good.join("a.rpf")).unwrap();
        std::fs::write(good.join("a.rpf/hello.txt"), "x").unwrap();
        for (more, version, author) in [(r#""version":"1.2","author":"Me","#, serde_json::json!("1.2"), serde_json::json!("Me")), (r#""author":"","#, serde_json::Value::Null, serde_json::Value::Null)] {
            std::fs::write(good.join("vicerpf-mod.json"), format!(r#"{{"name":"Good One",{more}"build":"1.0.2.1","files":["a.rpf/hello.txt"]}}"#)).unwrap();
            let (r, text) = run(&good);
            let j: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert!(r.unwrap(), "{text}");
            assert_eq!((&j["name"], &j["version"], &j["author"], &j["files"], &j["errors"]), (&serde_json::json!("Good One"), &version, &author, &serde_json::json!(1), &serde_json::json!([])), "{text}");
        }
        std::fs::remove_dir_all(&good).unwrap();
        let mut wrong = Vec::new();
        for (what, src) in [
            ("folder, path", &path), ("folder, name", &name), ("folder, link", &behind),
            ("zip, path", &stray), ("zip, listed path", &zipped), ("zip, link", &linked),
            ("foreign, path", &or_path), ("foreign, link", &or_behind), ("foreign, zip", &or_zip),
        ] {
            let (r, text) = run(src);
            let j: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
            let errors = j["errors"].as_array().map_or(0, Vec::len);
            // the name of a refused one too, where its manifest is there to read
            let named = match what {
                "folder, name" => "../m".into(),
                "folder, path" | "folder, link" | "zip, listed path" => "m".into(),
                _ => serde_json::Value::Null,
            };
            if errors == 0 || j["name"] != named || !j["files"].is_u64() || !j["warnings"].is_array() || !matches!(r, Ok(false)) || text.contains("SECRET") || ["vicerpf-check-zip", "vicerpf-foreign"].iter().any(|t| text.contains(t)) {
                wrong.push(format!("{what}: {text:?} {:?}", r.map_err(|e| format!("{e:#}"))));
            }
        }
        for (what, src) in [("nothing there", &dir.join("none")), ("not a zip", &dir.join("not.zip")), ("two mods", &two), ("an empty folder", &dir.join("empty")), ("no mod in the zip", &text)] {
            let (r, text) = run(src);
            if r.is_ok() || !text.is_empty() {
                wrong.push(format!("{what}: {text:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        assert!(snapshot(&dir) == before, "written outside");
        assert_eq!(left_in_temp(), Vec::<String>::new());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
