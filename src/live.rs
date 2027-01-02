//! `vicerpf mod live`: a mod folder packed for the mod loader, then kept in step with it while the game
//! runs. Changed entries are stored uncompressed (in codec 0 chunks where the entry has a chunk
//! table, a resource after its 16 zero bytes), so an edit that keeps an entry's size (a texture, a PSIN value, a raw file of the same length)
//! is written straight into the rebuilt archive the game has open (the loader opens rebuilt archives
//! with write sharing). The new bytes are in the file at once; whether the running game reads the entry
//! again, and when, has not been shown. An edit that changes the size needs a restart, which `mod live`
//! says. An entry stored as one deflate stream (161 in the game) cannot be stored so, and `mod live`
//! refuses a mod that touches one. A texture of a store (src/ttpf.rs) is packed in stored chunks too:
//! a picture of the texture's own size goes in place, one of another size needs a new pack.
//!
//! Each write reads the archive's table of contents again from the file, and stops `mod live` when the
//! entry is no longer where it was packed (something else rebuilt the archive). Into the managed mods
//! folder (its `rpf`, the default) the installed mods are packed with the live one and the archives are
//! listed in `mods.json`; when `mod live` stops (Ctrl+C) they are rebuilt from the installed mods alone.

use crate::modpack::{self, Small};
use crate::{mods, unconvert, Ctx};
use anyhow::{bail, ensure, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

/// The files of one entry: (the member name `unconvert` takes, or "" for a raw file; the file).
type Group = Vec<(String, PathBuf)>;

/// What `groups` looked up before: each look reads a table of contents.
#[derive(Default)]
struct Known {
    /// Whether a path names an entry of the game itself.
    whole: BTreeMap<String, bool>,
    /// The entry a path names.
    places: BTreeMap<String, Option<Place>>,
    /// The path each entry is listed under: the first one that named it.
    names: BTreeMap<Place, String>,
}

/// The mod's files grouped by the entry they change, whole files first as `mod pack` takes them. The entry is
/// listed under its path in the package. Two spellings of it (`LANG` and `lang.json`, or its hash) are one
/// entry, so a save of one file writes the other's changes too. A file whose path names
/// an entry of the game is that entry's whole file whatever its extension (`is_entry`, kept in `known`).
/// A file whose path is not plain is left out, said once: edits are written by that path below the output folder.
fn groups(ctx: &Ctx, game: &Path, src: &Path, known: &mut Known) -> Result<BTreeMap<String, Group>> {
    let exts = mods::plugin_exts(ctx);
    let mut by: BTreeMap<String, Group> = BTreeMap::new();
    for (rel, file) in modpack::files(src)?.into_iter().filter(|f| f.0 != mods::MANIFEST) {
        if !mods::plain(&rel) {
            if known.whole.insert(rel, false).is_none() {
                eprintln!("warning: {}: not a plain name, so its edits are not followed: rename it", file.display());
            }
            continue;
        }
        let mut t = mods::target(&rel, &exts);
        if t != rel {
            let whole = match known.whole.get(&rel) {
                Some(&w) => w,
                None => *known.whole.entry(rel.clone()).or_insert(mods::is_entry(ctx, game, &rel)?),
            };
            if whole {
                t = rel.clone();
            }
        }
        let member = if t == rel { String::new() } else if let Some(m) = rel.strip_prefix(&format!("{t}/")) { m.to_string() } else { rel[t.len()..].to_string() };
        // a store is listed by its path. An entry that cannot be looked up now is too, and its save says why
        if !t.to_ascii_lowercase().ends_with(".ttpf") && (known.places.contains_key(&t) || modpack::archive_parts(game, &t).is_some()) {
            if let Ok(Some(p)) = entry_at(ctx, game, &t, &mut known.places) {
                t = known.names.entry(p).or_insert(t).clone();
            }
        }
        by.entry(t).or_default().push((member, file));
    }
    by.values_mut().for_each(|g| g.sort_by_key(|(m, _)| !m.is_empty()));
    Ok(by)
}

/// The member names of a group with their file's time: another one means a save.
type Stamp = Vec<(String, Option<SystemTime>)>;

fn stamp(g: &Group) -> Stamp {
    g.iter().map(|(m, f)| (m.clone(), std::fs::metadata(f).and_then(|m| m.modified()).ok())).collect()
}

/// What the archives hold already. Taken before the first pack lists or reads a file, so that a save during
/// the pack counts as new.
struct Seen {
    /// The stamp of each entry when it was last packed or written (or could not be, for a reason that only
    /// another save changes).
    stamps: BTreeMap<String, Stamp>,
    /// `groups`' lookups.
    known: Known,
}

impl Seen {
    fn new(ctx: &Ctx, game: &Path, src: &Path) -> Result<Seen> {
        let mut known = Known::default();
        let stamps = groups(ctx, game, src, &mut known)?.iter().map(|(t, g)| (t.clone(), stamp(g))).collect();
        Ok(Seen { stamps, known })
    }
}

/// An error naming the first file of `g` that cannot be opened now (the program that saves it may hold it).
fn readable(g: &Group) -> Result<()> {
    for (_, f) in g {
        std::fs::File::open(f).with_context(|| format!("reading {}", f.display()))?;
    }
    Ok(())
}

/// Whether `e` can end without another save: the system refused a file (another program holds it, no rights
/// to it). Not for one that is missing: when it is back, that counts as a save.
pub(crate) fn may_end(e: &anyhow::Error) -> bool {
    e.chain().filter_map(|c| c.downcast_ref::<std::io::Error>()).any(|e| e.raw_os_error().is_some() && e.kind() != std::io::ErrorKind::NotFound)
}

/// The command that builds the archives of the mods folder `root` again; `exe` as `--exe` gave it.
fn redeploy_command(exe: Option<&Path>, game: &Path, root: &Path) -> String {
    let exe = exe.map_or(String::new(), |e| format!(" --exe {}", quoted(e)));
    format!("vicerpf{exe} mod redeploy {} --mods {}", quoted(game), quoted(root))
}

/// `p` as an argument of a command to paste: absolute, in quotes. A backslash before the closing quote would
/// take the quote into the argument on Windows (`"G:\"`), so a path that ends in one gets a `.` after it. Windows
/// takes that `.` for a name in a `\\?\` path, so there the backslash goes, or for a drive the `\\?\` does. In single
/// quotes elsewhere: a shell reads `$` in double ones.
fn quoted(p: &Path) -> String {
    let p = if p.as_os_str().is_empty() { Path::new(".") } else { p };
    let mut s = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()).display().to_string();
    if cfg!(unix) {
        return format!("'{}'", s.replace('\'', r"'\''"));
    }
    if cfg!(windows) && s.ends_with('\\') {
        s = match s.strip_prefix(r"\\?\").map(|p| p.trim_end_matches('\\')) {
            Some(p) if p.len() > 2 => format!(r"\\?\{p}"),
            Some(p) => format!(r"{p}\."),
            None => format!("{s}."),
        };
    }
    format!("\"{s}\"")
}

/// One line of `watch`.
fn say(error: bool, line: &str) {
    #[cfg(test)]
    tests::heard(line);
    if error {
        eprintln!("{line}");
    } else {
        crate::said::line(line);
    }
}

/// The entry a path names in the game: (its archive file, where its archive starts in it, name, type).
type Place = (String, u64, u64, Option<u8>);

/// The installed mods' files, in load order, that a live edit goes on top of.
struct Installed {
    files: Vec<(String, PathBuf)>,
    /// The mods folder's mods.json and what it held after the pack (none: not a managed folder).
    list: Option<(PathBuf, Option<Vec<u8>>)>,
    /// Paths looked up in the game before (none: no entry), as each look reads a table of contents.
    known: BTreeMap<String, Option<Place>>,
}

/// The entry `rel` names in the game (none: no entry), kept in `known`.
fn entry_at(ctx: &Ctx, game: &Path, rel: &str, known: &mut BTreeMap<String, Option<Place>>) -> Result<Option<Place>> {
    if let Some(p) = known.get(rel) {
        return Ok(p.clone());
    }
    let p = match ctx.open(&format!("{}/{rel}", game.display())) {
        Ok((a, e)) => e.map(|e| (a.path.to_string_lossy().to_ascii_lowercase(), a.base, e.name, e.ty)),
        Err(e) if e.is::<crate::NoEntry>() => None,
        Err(e) => return Err(e),
    };
    known.insert(rel.to_string(), p.clone());
    Ok(p)
}

impl Installed {
    fn place(&mut self, ctx: &Ctx, game: &Path, rel: &str) -> Result<Option<Place>> {
        entry_at(ctx, game, rel, &mut self.known)
    }

    /// The files that change the entry `target` names, however each spells it, found as `mod pack` finds
    /// them: the longest run of a path's parts that names an entry, else the path without its extension. In
    /// one mod the whole file goes first, whatever the names are.
    fn of(&mut self, ctx: &Ctx, game: &Path, target: &str) -> Result<Group> {
        // only the files that go into the same archive file are looked at
        let archive = |rel: &str| modpack::archive_parts(game, rel).map(|n| (n, rel.split('/').take(n).collect::<Vec<_>>().join("/").to_ascii_lowercase()));
        let Some(top) = archive(target) else { return Ok(Vec::new()) };
        let near: Vec<_> = self.files.iter().filter(|f| archive(&f.0).as_ref() == Some(&top)).cloned().collect();
        if near.is_empty() {
            return Ok(Vec::new());
        }
        let Some(want) = self.place(ctx, game, target)? else { return Ok(Vec::new()) };
        let exts = mods::plugin_exts(ctx);
        let mut g = Group::new();
        for (rel, file) in near {
            let parts: Vec<&str> = rel.split('/').collect();
            let mut found = None;
            for j in (top.0 + 1..=parts.len()).rev() {
                if let Some(p) = self.place(ctx, game, &parts[..j].join("/"))? {
                    found = Some((p, parts[j..].join("/")));
                    break;
                }
            }
            if found.is_none() && modpack::edit_of(&rel).is_none() {
                let t = mods::target(&rel, &exts);
                found = self.place(ctx, game, &t)?.map(|p| (p, rel[t.len()..].to_string()));
            }
            if let Some((_, member)) = found.filter(|f| f.0 == want) {
                // as pack names a patch, whatever the case of its extension
                let member = if crate::patch::stem(&member) == Some("") { crate::patch::SUFFIX.to_string() } else { member };
                // a mod's files are together in the list, below its folder
                let dir = file.ancestors().nth(parts.len());
                let own = g.iter().rev().take_while(|(m, f)| member.is_empty() && !m.is_empty() && dir.is_some_and(|d| f.starts_with(d))).count();
                g.insert(g.len() - own, (member, file));
            }
        }
        Ok(g)
    }
}

/// The new contents of `target` from the files that change it, in load order, and for a resource where its
/// virtual block ends. As in `mod pack`, the last whole file is the base (none: the game's entry), and the
/// edits after it go on top. A whole file loses a resource header (`modpack::resource_file`).
fn contents(ctx: &Ctx, game: &Path, target: &str, g: &Group) -> Result<(Vec<u8>, Option<u64>)> {
    let whole = g.iter().rposition(|(m, _)| m.is_empty());
    let raw = whole.map(|i| std::fs::read(&g[i].1)).transpose()?;
    let edits = &g[whole.map_or(0, |i| i + 1)..];
    let (a, e) = match (ctx.open(&format!("{}/{target}", game.display())), &raw) {
        (Ok((a, Some(e))), _) => (a, e),
        // a file the mod adds, or a whole archive
        (Ok((_, None)), Some(_)) if edits.is_empty() => return Ok((raw.unwrap_or_default(), None)),
        (Err(e), Some(_)) if edits.is_empty() && e.is::<crate::NoEntry>() => return Ok((raw.unwrap_or_default(), None)),
        (Ok((_, None)), _) => bail!("{target} is an archive"),
        (Err(e), _) => return Err(e),
    };
    let base = match raw {
        Some(raw) if e.virt > 0 => match modpack::resource_file(raw) {
            (Some(_), _) if !edits.is_empty() => bail!("a resource file with its header (VRES or RSC8) and converted files for the same entry: give one or the other"),
            (Some(virt), body) => return Ok((body, Some(virt))),
            (None, raw) => raw,
        },
        Some(raw) => match modpack::resource_file(raw) {
            (Some(_), _) => bail!("a resource file (VRES or RSC8) for an entry that is not a resource: give the plain file, without the header"),
            (None, raw) => raw,
        },
        None => a.read(&ctx.exe, &e)?,
    };
    let virt = modpack::virt_of(&e, base.len())?;
    if edits.is_empty() {
        return Ok((base, (e.virt > 0).then_some(virt)));
    }
    let bytes = unconvert::entry(&ctx.plugins, ctx.exe.platform, &base, &ctx.name(&e), virt, edits)?;
    // a converted form keeps the physical block
    let virt = (e.virt > 0).then(|| (bytes.len() as u64).saturating_sub(e.size - e.virt));
    Ok((bytes, virt))
}

/// The archive under `out` was rebuilt by something else since `mod live` packed it.
#[derive(Debug)]
struct Rebuilt(String);
impl std::fmt::Display for Rebuilt {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Rebuilt {}

impl Installed {
    /// An error once an install, an uninstall or a redeploy has begun since the pack: each of them writes
    /// mods.json first, with other contents. `files` are not the installed ones any more then, or are gone.
    fn unchanged(&self) -> Result<()> {
        #[cfg(test)]
        tests::before_look();
        if self.list.as_ref().is_some_and(|(p, was)| mods_list(p) != *was) {
            bail!(Rebuilt("the installed mods changed while mod live was running: start mod live again".into()));
        }
        Ok(())
    }
}

/// What the mods.json `p` holds (none: no mod is installed).
fn mods_list(p: &Path) -> Option<Vec<u8>> {
    mods::patiently(|| std::fs::read(p)).ok()
}

/// Waits (two minutes at most) until no other command holds the lock of the mods folder `root`.
fn wait_for_lock(root: &Path) {
    for i in 0..600 {
        let Ok(f) = std::fs::OpenOptions::new().write(true).open(root.join("vicerpf").join("lock")) else { return };
        if !matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
            return;
        }
        if i == 0 {
            crate::said::line(format_args!("waiting for the other command that is changing {}", root.display()));
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// The archives that only the installed copy of the live mod changes (`copy`: its files), and none of `files`. What goes in
/// the small way: `was_small` in the copy's archives, `small` in the ones for `files`.
fn only_the_copys(game: &Path, copy: &[(String, PathBuf)], was_small: &Small, files: &[(String, PathBuf)], small: &Small) -> Vec<String> {
    let of = |files: &[(String, PathBuf)], small: &Small| -> BTreeMap<String, String> {
        let archive = |rel: &str| modpack::archive_parts(game, rel).map(|n| rel.split('/').take(n).collect::<Vec<_>>().join("/"));
        let of_one = |rel: &str| -> Vec<(String, String)> {
            let all = mods::archives_for(game, rel, small);
            // (as the file spells it)
            all.iter().map(|a| (a.clone(), archive(rel).filter(|s| s.eq_ignore_ascii_case(a)).unwrap_or(a.clone()))).collect()
        };
        files.iter().flat_map(|f| of_one(&f.0)).collect()
    };
    let built = of(files, small);
    of(copy, was_small).into_iter().filter(|(a, _)| !built.contains_key(a)).map(|(_, a)| a).collect()
}

/// Removes the archive `a` under `out`, the rpf folder of the mods folder `root`. An error when it is the game's: the
/// folder it is in can be a link.
fn take_out(game: &Path, root: &Path, out: &Path, a: &str) -> Result<()> {
    let p = out.join(a);
    modpack::not_the_games(&p, game, a, Some(root))?;
    Ok(mods::patiently(|| std::fs::remove_file(&p))?)
}

/// Takes away the archives `only` under `out` (`only_the_copys`): they would keep the copy's edits. The deploy at the stop
/// builds them again. (The person's own among them have another name by now, `mods::pack_live`.)
fn without_copys_archives(game: &Path, root: &Path, out: &Path, only: &[String]) -> Result<()> {
    let mut gone: Vec<String> = Vec::new();
    // (`CHANGES` comes before `SCRIPT` in the list, and can name the copy that is in that: while it stays, both do)
    let mut stays = false;
    for a in only.iter().filter(|a| out.join(a).is_file()) {
        if stays && a.eq_ignore_ascii_case(modpack::SCRIPT) {
            continue;
        }
        match take_out(game, root, out, a) {
            Ok(()) => {
                crate::said::line(format_args!("{a}: only the installed copy changes it, so it is taken out until mod live stops"));
                gone.push(a.clone());
            }
            Err(e) => {
                stays |= a.eq_ignore_ascii_case(modpack::CHANGES);
                eprintln!("warning: {a} keeps the installed copy's edits until mod live stops: it could not be taken out ({e:#})");
            }
        }
    }
    if gone.is_empty() { Ok(()) } else { modpack::signed_list(out, &gone, &[]) }
}

/// What to do about an archive under `out` that `mod live` can't write or take out because it is in the game folder
/// (`InGame`).
fn way_out(e: anyhow::Error, game: &Path, out: &Path) -> anyhow::Error {
    let Some(rel) = e.downcast_ref::<modpack::InGame>().map(|g| g.0.clone()) else { return mods::in_use(e) };
    let inside = out.ancestors().find(|p| p.exists()).is_some_and(|p| mods::under(p, game).unwrap_or(false));
    let link = mods::link_in(out, &rel);
    let same = |a: &Path, b: &Path| matches!((mods::folder_id(a), mods::folder_id(b)), (Ok(a), Ok(b)) if a == b);
    // the game's own file under a second name (a hard link), in a folder that is not the game's own
    let second = link.is_none() && !same(out, game) && same(&out.join(&rel), &game.join(&rel));
    if inside && !second && link.is_none() && e.chain().count() == 1 {
        // (in place of the error: what that one says to use is what was given)
        return anyhow::anyhow!("{}: the output folder is the game's: mod live does not replace {rel} in the game folder, also not in a mods folder there: pass --out a folder outside the game folder", out.display());
    }
    e.context(match link {
        Some(l) => format!("{} is a link into the game folder: remove the link and run mod live again", l.display()),
        None if inside && !second => format!("{}: mod live does not replace archives in the game folder: pass --out a folder outside the game folder", out.display()),
        None => format!("{} is a link to the game's own file: remove the link and run mod live again", out.join(&rel).display()),
    })
}

/// Where the rebuilt archive under `out` holds `target` now, looked up in the file as it is now:
/// (its offset in the file, its stored length).
fn place(ctx: &Ctx, out: &Path, target: &str) -> Result<(u64, u64)> {
    let (a, e) = ctx.open_unmapped(&format!("{}/{target}", out.display()))?;
    let e = e.with_context(|| format!("{target} is an archive"))?;
    Ok((a.base + e.offset, e.stored))
}

/// Writes `bytes` over `target` in the rebuilt archive under `out`, when it has room for exactly them, a
/// resource's virtual block still ends at `virt`, and the entry is still at `packed` (where `place` found it
/// after the pack).
fn write_in_place(ctx: &Ctx, out: &Path, target: &str, bytes: &[u8], virt: Option<u64>, packed: Option<(u64, u64)>) -> Result<()> {
    let (a, e) = ctx.open_unmapped(&format!("{}/{target}", out.display()))?;
    let e = e.with_context(|| format!("{target} is an archive"))?;
    if packed.is_some_and(|p| p != (a.base + e.offset, e.stored)) {
        bail!(Rebuilt(format!("{}: rebuilt since mod live packed it ({target} has moved): mod live stops; start it again", a.path.display())));
    }
    if bytes.len() as u64 != e.size {
        bail!("{target} is now {} bytes, {} before: restart the game (mod live packs it again)", bytes.len(), e.size);
    }
    // the table of contents gives both sizes to the game, and it is not written here
    if let Some(v) = virt.filter(|&v| v != e.virt) {
        bail!("{target} now has a virtual block of {v} bytes, {} before: restart the game (mod live packs it again)", e.virt);
    }
    // the game streams collision by the box in the archive's table, which it has already read
    if !vicerpf_core::write::same_box(&ctx.exe, &a, &e, bytes)? {
        bail!("{target} now covers another area: restart the game (mod live packs it again)");
    }
    // The form `mod live` packed it in: the contents as they are (after 16 zero bytes for a resource),
    // in stored chunks if in any.
    let stored = vicerpf_core::write::raw_stored(bytes, e.virt)?;
    let plain = e.cipher.is_none() && stored.len() as u64 == e.stored && e.chunks.iter().all(|c| c.codec == 0) && (e.virt == 0 || !e.chunks.is_empty());
    ensure!(plain, "{target} is not stored for live edits in the rebuilt archive: run mod live again");
    let mut f = std::fs::OpenOptions::new().write(true).open(&a.path).with_context(|| format!("opening {}", a.path.display()))?;
    f.seek(SeekFrom::Start(a.base + e.offset))?;
    f.write_all(&stored)?;
    f.sync_data()?;
    Ok(())
}

static STOP: AtomicBool = AtomicBool::new(false);

/// Ctrl+C (or the console closing) ends `mod live` at its next look at the folder rather than at once,
/// so that it can rebuild the mods folder's archives without its edits.
fn stop_on_ctrl_c() {
    #[cfg(windows)]
    {
        extern "system" fn handler(_: u32) -> i32 {
            STOP.store(true, Ordering::SeqCst);
            1
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn SetConsoleCtrlHandler(h: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
        }
        unsafe { SetConsoleCtrlHandler(Some(handler), 1) };
    }
    #[cfg(unix)]
    {
        extern "C" fn handler(_: i32) {
            STOP.store(true, Ordering::SeqCst);
        }
        extern "C" {
            fn signal(sig: i32, h: extern "C" fn(i32)) -> usize;
        }
        // SIGINT, SIGTERM
        unsafe { (signal(2, handler), signal(15, handler)) };
    }
}

/// An error when the mods folder `root` is in the mod folder `src`, or can't be looked at. Only the default one (not
/// `given` by --out) may be missing: it is made later.
fn check_root(src: &Path, root: &Path, given: bool) -> Result<()> {
    match root.canonicalize() {
        Ok(r) => ensure!(!mods::under(&r, src)?, "{}: a mods folder in the mod folder: choose another --out", r.display()),
        Err(e) if !given && e.kind() == std::io::ErrorKind::NotFound && !root.is_symlink() => {}
        Err(e) => return Err(e).with_context(|| format!("reading {}", root.display())),
    }
    Ok(())
}

/// Takes the installed copy of the mod in `src` (the same name in its manifest) out of `files`, the files
/// installed under `root`: the live folder takes its place. Its name and the files taken out, if there was one.
fn without_own_copy(root: &Path, src: &Path, files: &mut Vec<(String, PathBuf)>) -> Option<(String, Vec<(String, PathBuf)>)> {
    let m = mods::manifest_json(src).ok()?;
    let name = m["name"].as_str()?;
    let packages = root.join("vicerpf").join("packages");
    // names are not told apart by case, as in an install
    let (copy, others) = std::mem::take(files).into_iter().partition(|(_, f)| f.strip_prefix(&packages).ok().and_then(|p| p.iter().next()).is_some_and(|d| d.eq_ignore_ascii_case(name)));
    *files = others;
    let copy: Vec<(String, PathBuf)> = copy;
    (!copy.is_empty()).then(|| (name.to_string(), copy))
}

/// `mod live` of `src` into `out` (none: the managed mods folder's rpf). An `rpf` folder of another
/// mods folder is managed too (`managed`). `exe`: what `--exe` named, for the command it prints.
pub fn live(ctx: &Ctx, game: &Path, src: &Path, out: Option<&Path>, exe: Option<&Path>, stop_on_stdin_close: bool) -> Result<()> {
    stop_on_ctrl_c();
    if stop_on_stdin_close {
        // the window that started it holds the other end: closing it (or the window ending) stops it as Ctrl+C does
        std::thread::spawn(|| {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            STOP.store(true, Ordering::SeqCst);
        });
    }
    run_as(ctx, game, src, out, exe, &STOP)
}

/// The mods folder `out` is the `rpf` of: one with vicerpf's list or the mod loader, or an `rpf` that holds files already.
/// Those may be the person's own, so they are kept and put back as in the default folder. An empty `rpf` elsewhere is just
/// a folder to build into.
pub(crate) fn managed(out: &Path) -> Option<PathBuf> {
    let root = out.parent().filter(|_| out.file_name().is_some_and(|n| n.eq_ignore_ascii_case("rpf")))?;
    let is = root.join("vicerpf").join("mods.json").is_file() || mods::loader_missing(root).is_none() || modpack::files(out).is_ok_and(|f| !f.is_empty());
    is.then(|| root.to_path_buf())
}

/// `live` until `stop` is set.
pub(crate) fn run_as(ctx: &Ctx, game: &Path, src: &Path, out: Option<&Path>, exe: Option<&Path>, stop: &AtomicBool) -> Result<()> {
    // absolute: the folder of a bare `rpf` is the current one, and its parent as given is an empty path
    let given = out.map(std::path::absolute).transpose()?;
    let (out, root) = match given.as_deref() {
        None => {
            let r = mods::default_root()?;
            (r.join("rpf"), Some(r))
        }
        Some(o) => (o.to_path_buf(), managed(o)),
    };
    if let Some(r) = &root {
        check_root(src, r, given.is_some())?;
    }
    modpack::check_out(src, &out)?;
    let seen = Seen::new(ctx, game, src)?;
    let mut warnings = Vec::new();
    let list = modpack::mod_files(src, &mut warnings)?;
    for w in &warnings {
        eprintln!("warning: {w}");
    }
    ensure!(!list.is_empty(), "{} holds no files", src.display());
    let (lock, mut files) = match &root {
        Some(r) => mods::installed(game, r).map(|(l, f)| (Some(l), f))?,
        None => (None, Vec::new()),
    };
    let copy = root.as_ref().and_then(|r| without_own_copy(r, src, &mut files));
    if let Some((name, _)) = &copy {
        crate::said::line(format_args!("{name} is installed too: this folder takes its place until mod live stops"));
    }
    if !files.is_empty() {
        crate::said::line(format_args!("the installed mods are packed with it ({} files), under it in the load order; they get their own archives back when mod live stops", files.len()));
    }
    let mut installed = Installed { files: files.clone(), list: None, known: BTreeMap::new() };
    files.extend(list);
    let mut small = if root.is_some() { mods::goes_small(&files) } else { Small::default() };
    let mut own = Vec::new();
    let mut taken = Ok(());
    if let (Some(r), Some(l)) = (&root, &lock) {
        let was_small = mods::small_now(r)?;
        let only = loop {
            let mut there: Vec<_> = copy.as_ref().map_or(Vec::new(), |c| c.1.clone());
            if small != was_small {
                // some of the installed mods' files go another way now, so the archives they were in go too
                there.extend(installed.files.iter().cloned());
            }
            let only = only_the_copys(game, &there, &was_small, &files, &small);
            // (before anything is changed; `take_out` asks again)
            only.iter().filter(|a| out.join(a).is_file()).try_for_each(|a| modpack::not_the_games(&out.join(a), game, a, Some(r))).map_err(|e| way_out(e, game, &out))?;
            match mods::pack_live_as(l, ctx, game, r, src, files.clone(), &out, &only, &small) {
                // (nothing is changed then)
                Err(e) if e.downcast_ref::<modpack::NoLine>().is_some_and(|no| small.take_out(&no.0)) => {}
                r => {
                    (_, own) = r.map_err(|e| way_out(e, game, &out))?;
                    break only;
                }
            }
        };
        // (from here on an error stops it below, where the installed mods get their archives back)
        taken = without_copys_archives(game, r, &out, &only);
        let list = r.join("vicerpf").join("mods.json");
        installed.list = Some((list.clone(), mods_list(&list)));
    } else {
        modpack::pack_files_with(ctx, game, files, &out, true).map_err(|e| way_out(e, game, &out))?;
    }
    // watching runs unlocked: an install meanwhile changes mods.json and the archives, and watch stops on that
    drop(lock);
    let r = taken.and_then(|_| watch(ctx, game, src, &out, &mut installed, seen, &small, stop));
    if let Some(root) = &root {
        // the command that made watch stop may still be at work
        wait_for_lock(root);
        let back = mods::redeploy(ctx, game, root).with_context(|| {
            let again = format!("`{}`", redeploy_command(exe, game, root));
            // an install that stopped it may have rebuilt them
            let hold = if r.is_err() { "may still hold" } else { "still hold" };
            format!("the archives in {} {hold} the live folder's edits. Fix the cause, then run {again} (Redeploy all in the window).{} The cause", out.display(), mods::still_kept(&out, own.iter().map(|(rel, kept, sure)| (rel.as_str(), kept.as_str(), *sure))))
        });
        if let Err(e) = back {
            // why it stopped comes first
            if r.is_err() {
                eprintln!("{e:#}");
                return r;
            }
            return Err(e);
        }
        crate::said::line(format_args!("mod live stopped: the archives in {} are the installed mods' again", out.display()));
        if let Err(e) = mods::give_back(game, root, &own) {
            if r.is_err() {
                eprintln!("{e:#}");
                return r;
            }
            return Err(e);
        }
    }
    r
}

/// The file `target` is in under `out`, as its real path.
fn file_of(out: &Path, target: &str) -> Option<PathBuf> {
    out.join(target).ancestors().find(|p| p.is_file()).and_then(|p| p.canonicalize().ok())
}

/// Of a list in `CHANGES` that names a copy.
const CHANGED_TOO: &str = "vicerpf changes this file too, it names what the mods change in script.rpf: run mod live again";

/// Writes the edits of `src`, on top of the `installed` mods', into the archives under `out` until `stop`
/// (Ctrl+C), or until the installed mods have changed or an archive is found rebuilt by something else. `small`: what is in
/// copies (`mods::place_of`).
#[allow(clippy::too_many_arguments)]
fn watch(ctx: &Ctx, game: &Path, src: &Path, out: &Path, installed: &mut Installed, mut seen: Seen, small: &Small, stop: &AtomicBool) -> Result<()> {
    let at = |t: &str| mods::place_of(t, small).unwrap_or_else(|| t.to_string());
    let first = groups(ctx, game, src, &mut seen.known)?;
    let packed: BTreeMap<String, (u64, u64)> = first.keys().filter(|t| !t.to_ascii_lowercase().ends_with(".ttpf")).filter_map(|t| Some((t.clone(), place(ctx, out, &at(t)).ok()?))).collect();
    let files: BTreeMap<String, Option<PathBuf>> = first.keys().map(|t| (t.clone(), file_of(out, &at(t)))).collect();
    // the saves that are tried again, and the errors printed for each: another reason is printed too, each one once
    let mut said: BTreeMap<String, (Stamp, BTreeSet<String>)> = BTreeMap::new();
    say(false, &format!("watching {} (Ctrl+C stops); same-size edits go into the running game's archives", src.display()));
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(700));
        installed.unchanged()?;
        let Ok(now) = groups(ctx, game, src, &mut seen.known) else { continue };
        for (t, g) in &now {
            let st = stamp(g);
            if seen.stamps.get(t) == Some(&st) {
                continue;
            }
            // making the contents reads the installed mods' files and can take seconds, so whether those
            // are still installed is looked at again right before each write
            let now_in = file_of(out, &at(t));
            let done = if now_in.is_none() || files.get(t) != Some(&now_in) {
                Err(anyhow::anyhow!("not in the file mod live packed it in: run mod live again"))
            } else if mods::place_of(t, small).is_none() {
                Err(anyhow::anyhow!("{CHANGED_TOO}"))
            } else if t.to_ascii_lowercase().ends_with(".ttpf") {
                let store = out.join(t);
                let new = readable(g).and_then(|()| crate::ttpf::in_place(&store, g));
                installed.unchanged()?;
                new.and_then(|w| crate::ttpf::write_in_place(&store, &w))
            } else {
                let all = readable(g).and_then(|()| installed.of(ctx, game, t)).map(|mut all| {
                    all.extend(g.iter().cloned());
                    all
                });
                let new = all.and_then(|all| contents(ctx, game, t, &all));
                installed.unchanged()?;
                new.and_then(|(b, virt)| {
                    let names = t.split('/').next().is_some_and(|a| a.eq_ignore_ascii_case(modpack::CHANGES)) && modpack::names_levels(&b, small);
                    anyhow::ensure!(!names, "{CHANGED_TOO}");
                    write_in_place(ctx, out, &at(t), &b, virt, packed.get(t).copied())
                })
            };
            match done {
                Ok(()) => say(false, &format!("updated {t}")),
                Err(e) if e.is::<Rebuilt>() => return Err(e),
                Err(e) if may_end(&e) => {
                    let e = format!("{e:#}");
                    let (of, errors) = said.entry(t.clone()).or_default();
                    if *of != st {
                        (*of, *errors) = (st, BTreeSet::new());
                    }
                    if errors.insert(e.clone()) {
                        say(true, &format!("{t}: {e}. It is tried again until it works"));
                    }
                    continue;
                }
                Err(e) => say(true, &format!("{t}: {e:#}")),
            }
            seen.stamps.insert(t.clone(), st);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::modpack::tests::{archive, ctx};
    use crate::texttable::{self, tests::table};
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};
    use vicerpf_core::rpf::{COL_LOC, COL_NAME};

    thread_local! {
        /// The lines of `watch` in this thread.
        static HEARD: RefCell<Option<Arc<Mutex<Vec<String>>>>> = const { RefCell::new(None) };
        /// Called at each look at the list of installed mods in this thread.
        static LOOK: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    }

    pub(super) fn heard(line: &str) {
        HEARD.with_borrow(|h| h.iter().for_each(|h| h.lock().unwrap().push(line.to_string())));
    }

    pub(super) fn before_look() {
        LOOK.with_borrow_mut(|l| l.iter_mut().for_each(|l| l()));
    }

    fn run(ctx: &Ctx, game: &Path, src: &Path, out: Option<&Path>, stop: &AtomicBool) -> Result<()> {
        run_as(ctx, game, src, out, None, stop)
    }

    /// Runs `mod live` of `src` into `out`, and `f` once it watches: `f` gets a wait until a line with that
    /// text was printed, which returns how many there are. What `mod live` returned, stopped after `f`.
    fn watching(game: &Path, src: &Path, out: &Path, f: impl FnOnce(&dyn Fn(&str) -> usize)) -> Result<()> {
        watching_with(crate::modpack::tests::ctx, game, src, out, f)
    }

    /// `watching`, with the context that `ctx` makes.
    fn watching_with(ctx: impl FnOnce() -> Ctx + Send, game: &Path, src: &Path, out: &Path, f: impl FnOnce(&dyn Fn(&str) -> usize)) -> Result<()> {
        let (stop, lines) = (AtomicBool::new(false), Arc::new(Mutex::new(Vec::<String>::new())));
        let count = |text: &str| {
            let n = || lines.lock().unwrap().iter().filter(|l| l.contains(text)).count();
            (0..100).find_map(|_| Some(n()).filter(|&n| n > 0).or_else(|| { std::thread::sleep(std::time::Duration::from_millis(100)); None })).unwrap_or(0)
        };
        std::thread::scope(|s| {
            let h = s.spawn(|| {
                HEARD.set(Some(lines.clone()));
                run(&ctx(), game, src, Some(out), &stop)
            });
            let watches = count("watching ");
            // a panic in here must not leave the thread running, which the scope waits for
            let f = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&count)));
            stop.store(true, Ordering::SeqCst);
            let r = h.join().unwrap();
            f.unwrap();
            assert_eq!(watches, 1);
            r
        })
    }

    /// Three looks of `watch` and more.
    fn a_while() {
        std::thread::sleep(std::time::Duration::from_millis(2500));
    }

    /// Keeps every program from opening `p`, its time unchanged, until the returned function is called. None
    /// when that cannot be done (root opens any file).
    pub(crate) fn hold(p: &Path) -> Option<Box<dyn FnOnce()>> {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // `watch` may have it open just now
            let f = (0..100).find_map(|_| std::fs::OpenOptions::new().read(true).share_mode(0).open(p).map_err(|_| std::thread::sleep(std::time::Duration::from_millis(20))).ok());
            let f = f.unwrap();
            Some(Box::new(move || drop(f)))
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let rights = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
            rights(p, 0);
            let (root, p) = (std::fs::File::open(p).is_ok(), p.to_path_buf());
            (!root).then(|| Box::new(move || rights(&p, 0o644)) as Box<dyn FnOnce()>)
        }
    }

    /// The paths of a command to paste: absolute, and the closing quote stays one.
    #[test]
    fn a_path_in_a_command_is_absolute_and_quoted() {
        let here = std::env::current_dir().unwrap();
        let q = if cfg!(unix) { '\'' } else { '"' };
        assert_eq!(quoted(Path::new("")), format!("{q}{}{q}", here.display()));
        assert_eq!(quoted(Path::new("my mods")), format!("{q}{}{q}", here.join("my mods").display()));
        #[cfg(windows)]
        for (p, want) in [(r"G:\", r#""G:\.""#), (r"C:\my mods\", r#""C:\my mods\.""#), (r"C:\my mods", r#""C:\my mods""#), ("C:/my mods/", r#""C:\my mods\.""#),
            (r"\\?\G:\", r#""G:\.""#), (r"\\?\C:\my mods\", r#""\\?\C:\my mods""#), (r"\\?\C:\my mods", r#""\\?\C:\my mods""#)] {
            assert_eq!(quoted(Path::new(p)), want);
        }
        // a backslash is a part of the name there, and so are `$` and a quote
        #[cfg(unix)]
        for (p, want) in [("/my mods\\", r"'/my mods\'"), ("/$HOME/`x`", "'/$HOME/`x`'"), ("/it's", r"'/it'\''s'")] {
            assert_eq!(quoted(Path::new(p)), want);
        }
    }

    /// The command `mod live` prints when it cannot rebuild the installed mods' archives has the executable it was started
    /// with: without it, that game folder has none.
    #[test]
    fn the_command_to_run_again_keeps_the_executable() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-liveexe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, src, root) = (dir.join("game"), dir.join("live"), dir.join("mods"));
        std::fs::create_dir_all(&g).unwrap();
        std::fs::create_dir_all(src.join("x.rpf")).unwrap();
        std::fs::write(g.join("appxmanifest.xml"), r#"<Package><Identity Name="x" Version="1.0.2.1" /></Package>"#).unwrap();
        archive(&ctx, &g.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lang", None, table())]);
        std::fs::write(src.join("x.rpf/lang.json"), br#"{"0x7C407083": "Edit"}"#).unwrap();
        let other = a_mod(&dir, "other", &[("x.rpf/lang.json", br#"{"0x7C407083": "Ours"}"#.to_vec())]);
        mods::install(&ctx, &g, &root, &other, false).unwrap();
        for exe in [None, Some(Path::new("a/g.exe"))] {
            let stop = AtomicBool::new(false);
            let package = root.join("vicerpf/packages/other/x.rpf/lang.json");
            let good = std::fs::read(&package).unwrap();
            let e = std::thread::scope(|s| {
                let h = s.spawn(|| run_as(&crate::modpack::tests::ctx(), &g, &src, Some(&root.join("rpf")), exe, &stop));
                for _ in 0..100 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    let live = std::fs::read(root.join("vicerpf/mods.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).is_some_and(|v| v["live"].is_string());
                    if h.is_finished() || (live && mods::installed(&g, &root).is_ok()) {
                        break;
                    }
                }
                // the installed mod cannot be built any more
                std::fs::write(&package, b"{").unwrap();
                stop.store(true, Ordering::SeqCst);
                h.join().unwrap().unwrap_err()
            });
            std::fs::write(&package, good).unwrap();
            let want = format!("then run `{}`", redeploy_command(exe, &g, &root));
            assert!(format!("{e:#}").contains(&want), "{e:#}");
            assert_eq!(want.contains(" --exe "), exe.is_some());
            mods::redeploy(&ctx, &g, &root).unwrap();
        }
        let _ = std::fs::remove_dir_all(dir);
        let (exe, game, root) = (Path::new("a/g.exe"), Path::new("game"), Path::new("mods"));
        let end = format!("mod redeploy {} --mods {}", quoted(game), quoted(root));
        assert_eq!(redeploy_command(None, game, root), format!("vicerpf {end}"));
        assert_eq!(redeploy_command(Some(exe), game, root), format!("vicerpf --exe {} {end}", quoted(exe)));
    }

    /// A whole file and an edit of one entry make the contents the way `mod pack` does: the edit goes on
    /// top of the whole file, not of the game's entry.
    #[test]
    fn a_whole_file_is_the_base_of_the_edits_of_its_entry() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-livebase-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        archive(&ctx, &dir.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lang", None, table())]);
        let mut raw = table();
        raw[0xF0] = 0xAA; // a byte of the whole file that the game's table does not have
        let (raw_f, edit_f) = (dir.join("lang.raw"), dir.join("lang.json"));
        std::fs::write(&raw_f, &raw).unwrap();
        std::fs::write(&edit_f, br#"{"0x7C407083": "Edit"}"#).unwrap();
        let g: Group = vec![(String::new(), raw_f), (".json".to_string(), edit_f)];
        let got = contents(&ctx, &dir, "x.rpf/lang", &g).unwrap().0;
        assert_eq!((got[0xF0], texttable::entries(&got).unwrap().unwrap()[0].1.clone()), (0xAA, "Edit".to_string()));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// So does a resource's whole file with a longer virtual block than the game's.
    #[test]
    fn a_longer_whole_file_is_the_base_of_its_edits() {
        let dir = std::env::temp_dir().join(format!("vicerpf-livelonger-{}", std::process::id()));
        let (ctx, game, files, want) = crate::modpack::tests::grown_resource(&dir);
        let phys = {
            let (_, e) = ctx.open(&format!("{}/x.rpf/x.zmt", game.display())).unwrap();
            e.map(|e| e.size - e.virt).unwrap()
        };
        let g: Group = files.into_iter().map(|(n, f)| (n["x.rpf/x.zmt".len()..].to_string(), f)).collect();
        let virt = Some(want.len() as u64 - phys);
        assert_eq!(contents(&ctx, &game, "x.rpf/x.zmt", &g).unwrap(), (want, virt));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A resource's whole file with a header (VRES or RSC8) goes in without it, as `mod pack` writes the
    /// blocks; one whose virtual block has another size does not go in, although the length is the same.
    #[test]
    fn a_resource_file_goes_in_without_its_header() {
        let dir = std::env::temp_dir().join(format!("vicerpf-liveheader-{}", std::process::id()));
        let (ctx, game, _, _) = crate::modpack::tests::grown_resource(&dir);
        let (a, e) = ctx.open(&format!("{}/x.rpf/x.zmt", game.display())).unwrap();
        let e = e.unwrap();
        let body = a.read(&ctx.exe, &e).unwrap();
        let (virt, phys) = (e.virt as u32, (e.size - e.virt) as u32);
        let mut saved = body.clone();
        *saved.last_mut().unwrap() ^= 0x55;
        let headed = |magic: &[u8], words: [u32; 3], body: &[u8]| [magic, &words.map(u32::to_le_bytes).concat(), body].concat();
        let vres = |v: u32, body: &[u8]| headed(b"VRES", [1, v, virt + phys - v], body);
        let rsc8 = |v: u32, body: &[u8]| {
            let words = [v.to_le_bytes(), ((virt + phys - v) | 1).to_le_bytes()].concat();
            let f = vicerpf_core::write::loose_resource(&words, body, Some(v as u64)).unwrap();
            assert_eq!(vicerpf_core::write::read_loose(&f).unwrap(), (v as u64, body));
            f
        };
        let file = dir.join("live/x.rpf/x.zmt");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let pack = |bytes: &[u8], out: &str| {
            std::fs::write(&file, bytes).unwrap();
            modpack::pack_files_with(&ctx, &game, vec![("x.rpf/x.zmt".into(), file.clone())], &dir.join(out), true).unwrap();
        };
        let now = |out: &str| std::fs::read(dir.join(out).join("x.rpf")).unwrap();
        let g: Group = vec![(String::new(), file.clone())];
        // the archive a save should give: `mod pack` of the same file, and of its blocks alone
        pack(&vres(virt, &saved), "want");
        pack(&saved, "bare");
        assert!(now("want") == now("bare"));
        // `mod live` starts with a pack, so a file that is there then goes in without its header too
        pack(&rsc8(virt, &saved), "want rsc8");
        assert!(now("want rsc8") == now("bare"), "the RSC8 header went into the archive");
        for (what, same, other) in [("VRES", vres(virt, &saved), vres(virt - 16, &saved)), ("RSC8", rsc8(virt, &saved), rsc8(virt - 16, &saved))] {
            pack(&body, what);
            let before = now(what);
            std::fs::write(&file, &other).unwrap();
            let (b, v) = contents(&ctx, &game, "x.rpf/x.zmt", &g).unwrap();
            let e = write_in_place(&ctx, &dir.join(what), "x.rpf/x.zmt", &b, v, None).unwrap_err().to_string();
            assert!(e.contains("virtual block") && e.contains("restart the game"), "{what}: {e}");
            assert!(now(what) == before, "{what}: a refused save was written");
            std::fs::write(&file, &same).unwrap();
            let (b, v) = contents(&ctx, &game, "x.rpf/x.zmt", &g).unwrap();
            write_in_place(&ctx, &dir.join(what), "x.rpf/x.zmt", &b, v, None).unwrap();
            assert!(now(what) == now("want"), "{what}: not the archive mod pack writes");
        }
        // an edit beside one is refused, as in a pack
        std::fs::write(dir.join("e.json"), b"{}").unwrap();
        let both = vec![(String::new(), file.clone()), (".json".to_string(), dir.join("e.json"))];
        assert!(contents(&ctx, &game, "x.rpf/x.zmt", &both).unwrap_err().to_string().contains("one or the other"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A resource file for an entry that is not a resource is refused on a save, as `mod pack` refuses it: in place
    /// it would put the header into the entry when the length is the same.
    #[test]
    fn a_resource_file_is_refused_for_a_plain_entry() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-liveplain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let words = [16u32.to_le_bytes(), 17u32.to_le_bytes()].concat();
        let rsc8 = vicerpf_core::write::loose_resource(&words, &[7; 32], Some(16)).unwrap();
        let vres = [&b"VRES"[..], &[1u32, 16, 16].map(u32::to_le_bytes).concat(), &[7; 32]].concat();
        assert_eq!(rsc8.len(), vres.len());
        archive(&ctx, &dir.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("b.txt", None, vec![b'b'; rsc8.len()])]);
        let file = dir.join("b.txt");
        let g: Group = vec![(String::new(), file.clone())];
        for bytes in [rsc8, vres] {
            std::fs::write(&file, bytes).unwrap();
            let e = contents(&ctx, &dir, "x.rpf/b.txt", &g).unwrap_err().to_string();
            assert!(e.contains("not a resource"), "{e}");
        }
        std::fs::write(&file, b"plain").unwrap();
        assert_eq!(contents(&ctx, &dir, "x.rpf/b.txt", &g).unwrap(), (b"plain".to_vec(), None));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A whole file and an edit of the same entry are one entry's files however each path spells it: a save
    /// of either gives what `mod pack` of the folder gives, also when the edit's path sorts before the whole
    /// file's.
    #[test]
    fn a_save_keeps_the_other_file_of_the_entry_however_they_spell_it() {
        let ctx = ctx();
        for (i, (whole, edit)) in [("LANG", "lang.json"), ("lang", "LANG.json")].into_iter().enumerate() {
            let dir = std::env::temp_dir().join(format!("vicerpf-livespell{i}-{}", std::process::id()));
            let (game, src, out) = (dir.join("game"), dir.join("src"), dir.join("out"));
            std::fs::create_dir_all(src.join("x.rpf")).unwrap();
            std::fs::create_dir_all(&game).unwrap();
            archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lang", None, table())]);
            let raw = |b: u8| {
                let mut t = table();
                t[0xF0] = b; // a byte the edits leave alone
                std::fs::write(src.join("x.rpf").join(whole), t).unwrap();
            };
            let text = |t: &str| std::fs::write(src.join("x.rpf").join(edit), format!(r#"{{"0x7C407083": "{t}"}}"#)).unwrap();
            let packed = |to: &str| {
                let to = dir.join(to);
                modpack::pack_files_with(&ctx, &game, modpack::mod_files(&src, &mut Vec::new()).unwrap(), &to, true).unwrap();
                std::fs::read(to.join("x.rpf")).unwrap()
            };
            let now = || {
                let a = modpack::open_unmapped(&ctx, &out.join("x.rpf")).unwrap();
                let t = a.read(&ctx.exe, &a.entries[0]).unwrap();
                (t[0xF0], texttable::entries(&t).unwrap().unwrap()[0].1.clone())
            };
            raw(0xAA);
            text("Edit");
            let r = watching(&game, &src, &out, |_| {
                assert_eq!(now(), (0xAA, "Edit".to_string()), "{whole}, {edit}: at the start");
                text("Exit");
                a_while();
                assert_eq!(now(), (0xAA, "Exit".to_string()), "{whole}, {edit}: after a save of the edit");
                assert!(std::fs::read(out.join("x.rpf")).unwrap() == packed("one"));
                raw(0xBB);
                a_while();
                assert_eq!(now(), (0xBB, "Exit".to_string()), "{whole}, {edit}: after a save of the whole file");
                assert!(std::fs::read(out.join("x.rpf")).unwrap() == packed("two"));
            });
            assert!(r.is_ok(), "{r:?}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// `live` ends at once when told to before it starts: only its pack runs.
    #[cfg(unix)]
    fn live_once(manifest: bool) {
        STOP.store(true, Ordering::SeqCst);
        modpack::tests::refuses_a_name_that_is_not_plain("live", manifest, |c, g, s, o| live(c, g, s, Some(&o.join("packed")), None, false));
    }

    #[test]
    fn live_refuses_output_through_links() {
        STOP.store(true, Ordering::SeqCst);
        modpack::tests::refuses_output_through_links("live", |c, g, s, _, o| live(c, g, s, Some(o), None, false));
    }

    const LIST: &[u8] = br#"{"mods": [], "undo": [["../../mine/b.txt", false]]}"#;

    /// `modpack::tests::linked_field` in a folder of its own, with a mods folder in the mod.
    fn mods_folder_in_the_mod(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vicerpf-{name}-{}", std::process::id()));
        modpack::tests::linked_field(&modpack::tests::ctx(), &dir);
        for d in ["mod/rpf", "mod/vicerpf"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("g/appxmanifest.xml"), r#"<Package><Identity Name="x" Version="1.0.2.1" /></Package>"#).unwrap();
        std::fs::write(dir.join("mod/vicerpf/mods.json"), LIST).unwrap();
        dir
    }

    /// A folder of the mod is no mods folder, whatever is in it: refused before its list is read.
    #[test]
    fn live_takes_no_mods_folder_in_the_mod() {
        let (ctx, dir) = (modpack::tests::ctx(), mods_folder_in_the_mod("livein"));
        STOP.store(true, Ordering::SeqCst);
        let r = live(&ctx, &dir.join("g"), &dir.join("mod"), Some(&dir.join("mod/rpf")), None, false);
        assert!(std::fs::read(dir.join("mine/b.txt")).is_ok_and(|b| b == b"mine"), "{r:?}");
        assert!(std::fs::read(dir.join("mod/vicerpf/mods.json")).unwrap() == LIST, "{r:?}");
        assert!(format!("{:#}", r.unwrap_err()).contains("choose another --out"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Only a default mods folder that is not there yet passes without a look; one that can't be read stops.
    #[test]
    fn a_mods_folder_that_cannot_be_read_stops() {
        let dir = std::env::temp_dir().join(format!("vicerpf-liveroot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("mod/in")).unwrap();
        mods::tests::link(&dir.join("gone"), &dir.join("dangling"));
        let check = |root: &str, given| check_root(&dir.join("mod"), &dir.join(root), given);
        check("none", false).unwrap();
        for (root, given) in [("none", true), ("dangling", false), ("dangling", true), ("mod/in", false), ("mod/in", true)] {
            assert!(check(root, given).is_err(), "{root} {given}");
        }
        assert!(check_root(&dir.join("mod"), Path::new(""), true).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The folders are compared, not how their paths are spelled.
    #[cfg(windows)]
    #[test]
    fn a_mods_folder_in_the_mod_by_another_path() {
        let dir = std::env::temp_dir().join(format!("vicerpf-liveshare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("mod/in")).unwrap();
        std::fs::create_dir_all(dir.join("beside")).unwrap();
        for other in mods::tests::by_share(&dir) {
            for (src, root) in [(&other, &dir), (&dir, &other)] {
                for given in [false, true] {
                    let e = check_root(&src.join("mod"), &root.join("mod/in"), given).expect_err(&format!("{} in {}", root.display(), src.display()));
                    assert!(format!("{e:#}").contains("a mods folder in the mod folder"), "{e:#}");
                    check_root(&src.join("mod"), &root.join("beside"), given).unwrap();
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The same by a relative path, from the mod folder and from others. The current folder is the whole
    /// process's, so each path is tried in a process of its own: this test again, with OUT set.
    #[test]
    fn live_takes_no_mods_folder_in_the_mod_by_a_relative_path() {
        const OUT: &str = "VICERPF_TEST_LIVE_OUT";
        if let Some(out) = std::env::var_os(OUT) {
            let dir = std::path::PathBuf::from(std::env::var_os("VICERPF_TEST_LIVE_DIR").unwrap());
            STOP.store(true, Ordering::SeqCst);
            let r = live(&modpack::tests::ctx(), &dir.join("g"), &dir.join("mod"), Some(Path::new(&out)), None, false);
            let e = format!("{:#}", r.unwrap_err());
            assert!(e.contains("a mods folder in the mod folder: choose another --out"), "{e}");
            return;
        }
        let mut wrong = Vec::new();
        for (at, out) in [("mod", "rpf"), ("mod", "./rpf"), ("", "mod/rpf"), ("mod/common.rpf", "../rpf"), ("mod/rpf", "../rpf")] {
            let dir = mods_folder_in_the_mod("liverel");
            let name = "live::tests::live_takes_no_mods_folder_in_the_mod_by_a_relative_path";
            let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
            cmd.args([name, "--exact", "--nocapture"]).current_dir(dir.join(at)).env(OUT, out).env("VICERPF_TEST_LIVE_DIR", &dir);
            let o = cmd.output().unwrap();
            let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            let same = std::fs::read(dir.join("mine/b.txt")).is_ok_and(|b| b == b"mine") && std::fs::read(dir.join("mod/vicerpf/mods.json")).is_ok_and(|b| b == LIST);
            if !o.status.success() || !said.contains("1 passed") || !same {
                wrong.push(format!("{out} from {at:?}, files as they were: {same}\n{said}"));
            }
            std::fs::remove_dir_all(&dir).unwrap();
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// `mod live` into the `rpf` of a mods folder in the game folder, with a mod installed: the error says what to pass
    /// instead, and nothing changed. In a process of its own, as `STOP` is one for all tests.
    #[test]
    fn live_says_what_to_pass_for_a_mods_folder_in_the_game() {
        const DIR: &str = "VICERPF_TEST_LIVE_GAME";
        if let Some(dir) = std::env::var_os(DIR) {
            let (ctx, dir) = (modpack::tests::ctx(), std::path::PathBuf::from(dir));
            let g = mods::tests::game(&ctx, &dir);
            let m = mods::tests::a_mod(&dir, "one", &[("a.rpf/hello.txt", b"changed")]);
            STOP.store(true, Ordering::SeqCst);
            for at in ["game/vicemods", "game"] {
                let root = dir.join(at);
                mods::install(&ctx, &g, &root, &m, false).unwrap();
                let all = || modpack::files(&dir).unwrap().into_iter().map(|(rel, p)| (rel, std::fs::read(p).unwrap())).collect::<Vec<_>>();
                let before = all();
                let e = format!("{:#}", live(&ctx, &g, &m, Some(&root.join("rpf")), None, false).unwrap_err());
                assert!(e.contains("the output folder is the game's") && e.contains("pass --out a folder outside the game folder") && !e.contains("the mods folder's rpf"), "{at}: {e}");
                assert!(all() == before, "{at}: a file changed");
                mods::uninstall(&ctx, &g, &root, "one").unwrap();
            }
            return;
        }
        let dir = std::env::temp_dir().join(format!("vicerpf-livegame-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["live::tests::live_says_what_to_pass_for_a_mods_folder_in_the_game", "--exact", "--nocapture"]).env(DIR, &dir);
        let o = cmd.output().unwrap();
        let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success() && said.contains("1 passed"), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `mod live` writes an edit into the archive it packed, and into no other: not into one that a link put in the
    /// output folder since then leads to. In a process of its own, as `STOP` is one for all tests.
    #[test]
    fn live_writes_into_the_archives_it_packed_only() {
        const DIR: &str = "VICERPF_TEST_WATCH_DIR";
        if let Some(dir) = std::env::var_os(DIR) {
            let dir = std::path::PathBuf::from(dir);
            let (out, edit) = (dir.join("out"), dir.join("mod/pack/s/x.rpf/b.txt"));
            let holds = |p: &Path, what: &[u8]| std::fs::read(p).unwrap().windows(what.len()).any(|w| w == what);
            let wait = |t: u64| std::thread::sleep(std::time::Duration::from_millis(t));
            let thread = {
                let dir = dir.clone();
                std::thread::spawn(move || live(&modpack::tests::ctx(), &dir.join("g"), &dir.join("mod"), Some(&dir.join("out")), None, false).map_err(|e| format!("{e:#}")))
            };
            let archive = out.join("pack/s/x.rpf");
            let mut tries = 0;
            while !(archive.is_file() && holds(&archive, b"edit no")) {
                tries += 1;
                assert!(tries < 100, "no edit was written");
                wait(300);
                std::fs::write(&edit, format!("edit no{}", tries % 10)).unwrap();
                wait(800);
            }
            // (`live` has the archive open until the edit is on the disk)
            mods::patiently(|| std::fs::rename(out.join("pack/s"), dir.join("mine/s"))).unwrap();
            mods::tests::link(&dir.join("mine/s"), &out.join("pack/s"));
            wait(1000);
            std::fs::write(&edit, b"mistaken").unwrap();
            wait(3000);
            STOP.store(true, Ordering::SeqCst);
            thread.join().unwrap().unwrap();
            assert!(!holds(&dir.join("mine/s/x.rpf"), b"mistaken"));
            return;
        }
        let dir = std::env::temp_dir().join(format!("vicerpf-watch-{}", std::process::id()));
        modpack::tests::linked_field(&modpack::tests::ctx(), &dir);
        std::fs::write(dir.join("mod/pack/s/x.rpf/b.txt"), b"changed.").unwrap();
        let name = "live::tests::live_writes_into_the_archives_it_packed_only";
        let o = std::process::Command::new(std::env::current_exe().unwrap()).args([name, "--exact", "--nocapture"]).env(DIR, &dir).output().unwrap();
        let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(o.status.success() && said.contains("1 passed") && said.contains("run mod live again"), "{said}");
    }

    #[cfg(unix)]
    #[test]
    fn live_takes_plain_names_only() {
        live_once(false);
    }

    #[cfg(unix)]
    #[test]
    fn live_takes_plain_names_only_with_a_manifest() {
        live_once(true);
    }

    /// A file whose name is not plain, put in the mod folder while `mod live` runs, is not followed; the
    /// others are.
    #[cfg(unix)]
    #[test]
    fn live_follows_plain_names_only() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-liveplain-{}", std::process::id()));
        let (game, src) = (dir.join("game"), dir.join("src"));
        std::fs::create_dir_all(src.join("x.rpf")).unwrap();
        std::fs::create_dir_all(&game).unwrap();
        archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("b.txt", None, b"b".to_vec())]);
        std::fs::write(src.join("x.rpf/b.txt"), b"c").unwrap();
        std::fs::write(src.join(r"..\game\x.rpf\b.txt"), b"c").unwrap();
        let g = groups(&ctx, &game, &src, &mut Known::default()).unwrap();
        assert_eq!(g.keys().collect::<Vec<_>>(), ["x.rpf/b.txt"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An edit after the archive was rebuilt by something else (another pack into the same folder) is
    /// written at the entry's place in the new file, read from the file; when the entry has moved,
    /// `mod live` stops rather than write. A file that names an entry ending in .xml is that entry's.
    #[test]
    fn an_edit_after_a_rebuild_goes_where_the_entry_is_now_or_stops() {
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-livestale-{}", std::process::id()));
        let (game, out, src) = (dir.join("game"), dir.join("out"), dir.join("src"));
        std::fs::create_dir_all(src.join("x.rpf")).unwrap();
        std::fs::create_dir_all(&game).unwrap();
        archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("a.xml", None, vec![b'a'; 3000]), ("b.txt", None, vec![b'b'; 3000])]);
        let a_file = src.join("x.rpf").join("a.xml");
        std::fs::write(&a_file, vec![b'1'; 3000]).unwrap();
        let mut known = Known::default();
        let g = groups(&ctx, &game, &src, &mut known).unwrap();
        assert_eq!(g.keys().collect::<Vec<_>>(), ["x.rpf/a.xml"]);
        modpack::pack_files_with(&ctx, &game, vec![("x.rpf/a.xml".into(), a_file.clone())], &out, true).unwrap();
        let packed = place(&ctx, &out, "x.rpf/a.xml").unwrap();
        let read = |name: &str| {
            let a = modpack::open_unmapped(&ctx, &out.join("x.rpf")).unwrap();
            let e = a.entries.iter().find(|e| ctx.names_entry(name, e)).unwrap().clone();
            a.read(&ctx.exe, &e).unwrap()
        };
        let size = || std::fs::metadata(out.join("x.rpf")).unwrap().len();
        let packed_size = size();
        write_in_place(&ctx, &out, "x.rpf/a.xml", &[b'2'; 3000], None, Some(packed)).unwrap();
        // the mod manager tells `mod live`'s archive from another file by its size
        assert_eq!(size(), packed_size);
        assert_eq!(read("a.xml"), vec![b'2'; 3000]);
        // the archive as `mod live` used to see it, mapped for the life of the process
        ctx.open(&format!("{}/x.rpf/a.xml", out.display())).unwrap();
        // another pack into the same folder (b.txt grows)
        let b_file = dir.join("b.txt");
        std::fs::write(&b_file, vec![b'c'; 9000]).unwrap();
        modpack::pack_files_with(&ctx, &game, vec![("x.rpf/b.txt".into(), b_file), ("x.rpf/a.xml".into(), a_file)], &out, true).unwrap();
        let now = place(&ctx, &out, "x.rpf/a.xml").unwrap();
        let before = std::fs::read(out.join("x.rpf")).unwrap();
        let e = write_in_place(&ctx, &out, "x.rpf/a.xml", &[b'3'; 3000], None, Some((now.0 + 16, now.1))).unwrap_err();
        assert!(e.is::<Rebuilt>(), "{e:#}");
        assert_eq!(std::fs::read(out.join("x.rpf")).unwrap(), before);
        // written where the file says it is now: the other entry is untouched
        write_in_place(&ctx, &out, "x.rpf/a.xml", &[b'3'; 3000], None, Some(now)).unwrap();
        assert_eq!((read("a.xml"), read("b.txt")), (vec![b'3'; 3000], vec![b'c'; 9000]));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Collision whose box changes, as long as it was: `mod pack` rebuilds the archive rather than write it in place,
    /// so the table gets the new box; `mod pack --loose` and `mod live` cannot change the table and say so.
    #[test]
    fn collision_with_another_box_is_not_written_past_the_table() {
        use vicerpf_core::rpf::{COL_BOX, COL_CHUNKS, COL_HASH32, COL_LOC_RSC};
        let ctx = ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-livebox-{}", std::process::id()));
        let (game, out, src) = (dir.join("game"), dir.join("out"), dir.join("src"));
        std::fs::create_dir_all(src.join("x.rpf")).unwrap();
        std::fs::create_dir_all(&game).unwrap();
        // a root shape from 0 to `max`, and a last byte the box does not depend on
        let zbn = |max: f32, last: u8| {
            let mut b = vec![0u8; 0xC0];
            b[0x10] = 6;
            for i in 0..3 {
                b[0x20 + 4 * i..0x24 + 4 * i].copy_from_slice(&max.to_le_bytes());
            }
            b[0xBF] = last;
            b
        };
        let mut cols = vec![(COL_LOC, 24), (COL_LOC_RSC, 20), (COL_NAME, 8), (COL_HASH32, 4), (COL_CHUNKS, 8), (COL_BOX, 28)];
        cols.sort();
        archive(&ctx, &game.join("x.rpf"), &cols, vec![("c.zbn", Some(6), zbn(1.0, 0))]);
        let file = src.join("x.rpf").join("c.zbn");
        let pack = |b: Vec<u8>, stored: bool| {
            std::fs::write(&file, b).unwrap();
            let _ = std::fs::remove_dir_all(&out);
            modpack::pack_files_with(&ctx, &game, vec![("x.rpf/c.zbn".into(), file.clone())], &out, stored).unwrap();
            let a = modpack::open_unmapped(&ctx, &out.join("x.rpf")).unwrap();
            let row = a.raw_toc(&ctx.exe).unwrap().1.remove(0);
            f32::from_le_bytes(row.iter().find(|v| v.0 == COL_BOX).unwrap().1[12..16].try_into().unwrap())
        };
        assert_eq!([pack(zbn(1.0, 7), false), pack(zbn(5.0, 7), false)], [1.0, 5.0]);
        let e = format!("{:#}", modpack::pack_loose(&ctx, &game, &src, &dir.join("loose")).unwrap_err());
        assert!(e.contains("x.rpf/c.zbn: it covers another area") && e.contains("without --loose"), "{e}");
        std::fs::write(&file, zbn(1.0, 7)).unwrap();
        assert_eq!(modpack::pack_loose(&ctx, &game, &src, &dir.join("loose")).unwrap(), ["stream/c.zbn"]);
        // a new one, in an archive the loader has a mount for
        archive(&ctx, &game.join("common.rpf"), &cols, vec![("c.zbn", Some(6), zbn(1.0, 0))]);
        let new = dir.join("new");
        std::fs::create_dir_all(new.join("common.rpf")).unwrap();
        std::fs::write(new.join("common.rpf").join("c.zbn"), zbn(1.0, 7)).unwrap();
        std::fs::write(new.join("common.rpf").join("d.zbn"), zbn(1.0, 0)).unwrap();
        let e = format!("{:#}", modpack::pack_loose(&ctx, &game, &new, &dir.join("loose2")).unwrap_err());
        assert!(e.contains("common.rpf/d.zbn: new collision needs its box") && e.contains("without --loose"), "{e}");
        assert!(!dir.join("loose2").join("stream").exists(), "refused before anything is written");
        // live: against the box in the packed archive's table
        assert_eq!(pack(zbn(5.0, 7), true), 5.0);
        let e = format!("{:#}", write_in_place(&ctx, &out, "x.rpf/c.zbn", &zbn(1.0, 7), None, None).unwrap_err());
        assert!(e.contains("covers another area: restart the game"), "{e}");
        write_in_place(&ctx, &out, "x.rpf/c.zbn", &zbn(5.0, 8), None, None).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A temporary folder with a game of one archive, and its mods folder.
    fn setup(ctx: &Ctx, name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("vicerpf-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("appxmanifest.xml"), r#"<Package><Identity Name="x" Version="1.0.2.1" /></Package>"#).unwrap();
        archive(ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("t.txt", None, b"AAAA BBBB".to_vec()), ("u.txt", None, b"UUUU VVVV".to_vec())]);
        (dir.clone(), game, dir.join("mods"))
    }

    /// The mod `name` as a folder under `dir`.
    fn a_mod(dir: &Path, name: &str, files: &[(&str, Vec<u8>)]) -> PathBuf {
        let d = dir.join(format!("src-{name}"));
        for (p, b) in files {
            std::fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
            std::fs::write(d.join(p), b).unwrap();
        }
        let list: Vec<&str> = files.iter().map(|f| f.0).collect();
        std::fs::write(d.join(mods::MANIFEST), serde_json::json!({ "name": name, "build": "1.0.2.1", "files": list }).to_string()).unwrap();
        d
    }

    /// A patch of the text entry that is `of` now.
    fn patch(of: &[u8], find: &str, replace: &str) -> Vec<u8> {
        use sha2::Digest;
        let sha: String = sha2::Sha256::digest(of).iter().map(|b| format!("{b:02x}")).collect();
        serde_json::json!({ "sha256": sha, "patches": [{ "find": find, "replace": replace }] }).to_string().into_bytes()
    }

    /// The text of t.txt and u.txt in the x.rpf under `out`.
    fn texts(ctx: &Ctx, out: &Path) -> Result<[String; 2]> {
        let a = modpack::open_unmapped(ctx, &out.join("x.rpf"))?;
        let read = |n: &str| Ok::<_, anyhow::Error>(String::from_utf8_lossy(&a.read(&ctx.exe, a.entries.iter().find(|e| ctx.names_entry(n, e)).context("no entry")?)?).into_owned());
        Ok([read("t.txt")?, read("u.txt")?])
    }

    /// Runs `mod live` of `src` into the mods folder `root`: what the archive holds when it has started, and
    /// after `edits` (path in `src`, new contents) were saved. `mod live` has stopped when this returns.
    fn live_edits(ctx: &Ctx, game: &Path, src: &Path, root: &Path, start: [&str; 2], edits: &[(&str, Vec<u8>)], want: [&str; 2]) -> ([String; 2], [String; 2]) {
        let (stop, out) = (AtomicBool::new(false), root.join("rpf"));
        let until = |want: [&str; 2]| {
            let mut got = Default::default();
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(300));
                got = texts(ctx, &out).unwrap_or_default();
                if got == want {
                    break;
                }
            }
            got
        };
        std::thread::scope(|s| {
            // its own Ctx: one is not shared between threads
            let h = s.spawn(|| run(&crate::modpack::tests::ctx(), game, src, Some(&out), &stop));
            let first = until(start);
            // saved once, as soon as the first pack is there: the watch may not have begun
            edits.iter().for_each(|(p, b)| std::fs::write(src.join(p), b).unwrap());
            let then = until(want);
            stop.store(true, Ordering::SeqCst);
            h.join().unwrap().unwrap();
            (first, then)
        })
    }

    /// A save while `mod live` runs writes what a pack of the installed mods and the live folder gives: the
    /// other mods' edits of the entry stay in, in the load order (a whole file replaces the edits before
    /// it), however their paths spell the entry. When it stops, the installed mods' contents are back.
    #[test]
    fn a_live_save_keeps_the_edits_of_the_installed_mods() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "livekeeps");
        let (t, u, whole) = (&b"AAAA BBBB"[..], &b"UUUU VVVV"[..], &b"MMMM NNNN"[..]);
        mods::install(&ctx, &game, &root, &a_mod(&dir, "m1", &[("x.rpf/T.TXT.patch.json", patch(t, "AAAA", "aaaa")), ("x.rpf/u.txt.patch.json", patch(u, "UUUU", "uuuu"))]), false).unwrap();
        mods::install(&ctx, &game, &root, &a_mod(&dir, "m2", &[("x.rpf/u.txt", whole.to_vec())]), false).unwrap();
        let installed = ["aaaa BBBB", "MMMM NNNN"];
        assert_eq!(texts(&ctx, &root.join("rpf")).unwrap(), installed);
        let src = a_mod(&dir, "mine", &[("x.rpf/t.txt.patch.json", patch(t, "BBBB", "bbbb")), ("x.rpf/u.txt.patch.json", patch(whole, "NNNN", "nnnn"))]);
        let edits = [("x.rpf/t.txt.patch.json", patch(t, "BBBB", "CCCC")), ("x.rpf/u.txt.patch.json", patch(whole, "NNNN", "OOOO"))];
        let (first, then) = live_edits(&ctx, &game, &src, &root, ["aaaa bbbb", "MMMM nnnn"], &edits, ["aaaa CCCC", "MMMM OOOO"]);
        assert_eq!(first, ["aaaa bbbb", "MMMM nnnn"]);
        // the same from a fresh pack of all of them
        let mut files = mods::installed(&game, &root).unwrap().1;
        files.extend(modpack::mod_files(&src, &mut Vec::new()).unwrap());
        modpack::pack_files_with(&ctx, &game, files, &dir.join("fresh"), true).unwrap();
        assert_eq!(then, texts(&ctx, &dir.join("fresh")).unwrap());
        assert_eq!(texts(&ctx, &root.join("rpf")).unwrap(), installed);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An installed mod's edit of its own whole file stays in too when its path sorts before the whole file's.
    #[test]
    fn a_live_save_keeps_an_installed_mods_edit_of_its_own_file() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "liveown");
        let whole = &b"MMMM NNNN"[..];
        let both = [("x.rpf/T.TXT.patch.json", patch(whole, "MMMM", "mmmm")), ("x.rpf/t.txt", whole.to_vec())];
        mods::install(&ctx, &game, &root, &a_mod(&dir, "m1", &both), false).unwrap();
        assert_eq!(texts(&ctx, &root.join("rpf")).unwrap()[0], "mmmm NNNN");
        let src = a_mod(&dir, "mine", &[("x.rpf/t.txt.patch.json", patch(whole, "NNNN", "nnnn"))]);
        let edits = [("x.rpf/t.txt.patch.json", patch(whole, "NNNN", "OOOO"))];
        let (first, then) = live_edits(&ctx, &game, &src, &root, ["mmmm nnnn", "UUUU VVVV"], &edits, ["mmmm OOOO", "UUUU VVVV"]);
        assert_eq!((first[0].as_str(), then[0].as_str()), ("mmmm nnnn", "mmmm OOOO"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The live folder of a mod that is installed too takes the installed copy's place: the edit is not made
    /// twice (the second one would not find its text).
    #[test]
    fn a_live_mod_takes_the_place_of_its_installed_copy() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "livetwice");
        let t = &b"AAAA BBBB"[..];
        let mine = a_mod(&dir, "mine", &[("x.rpf/t.txt.patch.json", patch(t, "BBBB", "bbbb"))]);
        mods::install(&ctx, &game, &root, &mine, false).unwrap();
        mods::install(&ctx, &game, &root, &a_mod(&dir, "other", &[("x.rpf/t.txt.patch.json", patch(t, "AAAA", "aaaa"))]), false).unwrap();
        let (first, then) = live_edits(&ctx, &game, &mine, &root, ["aaaa bbbb", "UUUU VVVV"], &[("x.rpf/t.txt.patch.json", patch(t, "BBBB", "CCCC"))], ["aaaa CCCC", "UUUU VVVV"]);
        assert_eq!((first[0].as_str(), then[0].as_str()), ("aaaa bbbb", "aaaa CCCC"));
        assert_eq!(texts(&ctx, &root.join("rpf")).unwrap()[0], "aaaa bbbb");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// That also goes for a manifest saved with a byte order mark or as UTF-16.
    #[test]
    fn a_live_mod_is_its_installed_copy_in_every_encoding_of_the_manifest() {
        let ctx = ctx();
        let t = &b"AAAA BBBB"[..];
        let utf16 = |s: &str, to: fn(u16) -> [u8; 2]| std::iter::once(0xFEFF).chain(s.encode_utf16()).flat_map(to).collect::<Vec<u8>>();
        let mut got = Vec::new();
        for kind in ["plain", "mark", "utf16le", "utf16be"] {
            let (dir, game, root) = setup(&ctx, &format!("livecopy-{kind}"));
            let mine = a_mod(&dir, "mine", &[("x.rpf/t.txt.patch.json", patch(t, "BBBB", "bbbb"))]);
            mods::install(&ctx, &game, &root, &mine, false).unwrap();
            std::fs::write(mine.join("x.rpf/t.txt.patch.json"), patch(t, "BBBB", "CCCC")).unwrap();
            let m = std::fs::read_to_string(mine.join(mods::MANIFEST)).unwrap();
            let m = match kind {
                "plain" => m.into_bytes(),
                "mark" => format!("\u{FEFF}{m}").into_bytes(),
                "utf16le" => utf16(&m, u16::to_le_bytes),
                _ => utf16(&m, u16::to_be_bytes),
            };
            std::fs::write(mine.join(mods::MANIFEST), m).unwrap();
            let (stop, out) = (AtomicBool::new(false), root.join("rpf"));
            let ended = std::thread::scope(|s| {
                let h = s.spawn(|| run(&crate::modpack::tests::ctx(), &game, &mine, Some(&out), &stop));
                let mut now = String::new();
                for _ in 0..50 {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    now = texts(&ctx, &out).map(|t| t[0].clone()).unwrap_or_default();
                    if now == "AAAA CCCC" || h.is_finished() {
                        break;
                    }
                }
                stop.store(true, Ordering::SeqCst);
                h.join().unwrap().map_or_else(|e| format!("{e:#}"), |()| now)
            });
            got.push((kind, ended));
            let _ = std::fs::remove_dir_all(dir);
        }
        assert!(got.iter().all(|g| g.1 == "AAAA CCCC"), "{got:#?}");
    }

    /// Runs `mod live` of `src` into the mods folder `root` and calls `f` once it watches. How it ended by
    /// itself within ten seconds after that (none: it had to be stopped).
    fn with_live(game: &Path, src: &Path, root: &Path, f: impl FnOnce()) -> Option<String> {
        let stop = AtomicBool::new(false);
        // (a minute: a busy machine has needed more than ten seconds)
        let until = |f: &dyn Fn() -> bool| (0..300).any(|_| f() || { std::thread::sleep(std::time::Duration::from_millis(200)); false });
        std::thread::scope(|s| {
            let h = s.spawn(|| run(&crate::modpack::tests::ctx(), game, src, Some(&root.join("rpf")), &stop));
            // the live folder is listed, and the lock is free again: it watches
            let watches = until(&|| {
                let live = std::fs::read(root.join("vicerpf/mods.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).is_some_and(|v| v["live"].is_string());
                h.is_finished() || (live && mods::installed(game, root).is_ok())
            });
            // a panic in here must not leave the thread running, which the scope waits for
            let f = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
            let ended = until(&|| h.is_finished());
            stop.store(true, Ordering::SeqCst);
            let r = h.join().unwrap();
            f.unwrap();
            assert!(watches);
            ended.then(|| r.map_or_else(|e| format!("{e:#}"), |()| "no error".into()))
        })
    }

    /// One session with a resource, a whole file with an edit beside it and a texture: after each save every
    /// archive is what `mod pack` makes of the folder then. The player's own archive, in the place of one of
    /// them, is back after the stop. When an install ended it and that mod's archive has the name, it is there under its kept name.
    #[test]
    fn a_session_writes_what_a_pack_does_and_keeps_the_players_file() {
        const OWN: &[u8] = b"an archive of the player's own";
        let ctx = ctx();
        for installs in [false, true] {
            let dir = std::env::temp_dir().join(format!("vicerpf-livesession{installs}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let (_, game, _, _) = crate::modpack::tests::grown_resource(&dir);
            std::fs::write(game.join("appxmanifest.xml"), r#"<Package><Identity Name="x" Version="1.0.2.1" /></Package>"#).unwrap();
            archive(&ctx, &game.join("y.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lang", None, table())]);
            crate::ttpf::tests::store(&game.join("s.ttpf"));
            let (src, root) = (dir.join("live"), dir.join("mods"));
            for d in [src.join("x.rpf"), src.join("y.rpf"), src.join("s.ttpf"), root.join("rpf"), root.join("vicerpf")] {
                std::fs::create_dir_all(d).unwrap();
            }
            std::fs::write(root.join("vicerpf/mods.json"), r#"{"mods": []}"#).unwrap();
            std::fs::write(root.join("rpf/y.rpf"), OWN).unwrap();
            let a = vicerpf_core::rpf::Archive::open(&ctx.exe, &game.join("x.rpf")).unwrap();
            let e = &a.entries[0];
            let body = a.read(&ctx.exe, e).unwrap();
            let resource = |last: u8| {
                let sizes = [1, e.virt as u32, (e.size - e.virt) as u32].map(u32::to_le_bytes).concat();
                let mut b = [&b"VRES"[..], &sizes, &body].concat();
                *b.last_mut().unwrap() = last;
                std::fs::write(src.join(format!("x.rpf/{:016x}", e.name)), b).unwrap();
            };
            let whole = |b: u8| {
                let mut t = table();
                t[0xF0] = b; // a byte the edit leaves alone
                std::fs::write(src.join("y.rpf/lang"), t).unwrap();
            };
            let edit = |t: &str| std::fs::write(src.join("y.rpf/lang.json"), format!(r#"{{"0x7C407083": "{t}"}}"#)).unwrap();
            let picture = |green: u8| std::fs::write(src.join("s.ttpf/0000000000000001.png"), crate::ttpf::tests::flat_png(64, [255, green, 0, 255])).unwrap();
            let read = |to: &Path| ["x.rpf", "y.rpf", "s.ttpf"].map(|n| std::fs::read(to.join(n)).unwrap());
            let last = std::cell::RefCell::new(Vec::new());
            let same = |what: &str| {
                let to = dir.join(format!("pack {what}"));
                modpack::pack_files_with(&ctx, &game, modpack::mod_files(&src, &mut Vec::new()).unwrap(), &to, true).unwrap();
                let (now, want) = (read(&root.join("rpf")), read(&to));
                for (i, n) in ["x.rpf", "y.rpf", "s.ttpf"].iter().enumerate() {
                    assert!(now[i] == want[i], "{what}: {n} is not what mod pack writes");
                }
                assert!(last.replace(now.concat()) != now.concat(), "{what}: nothing was written");
            };
            resource(1);
            whole(0xAA);
            edit("Edit");
            picture(0);
            let r = watching(&game, &src, &root.join("rpf"), |_| {
                same("start");
                resource(2);
                a_while();
                same("resource");
                edit("Exit");
                a_while();
                same("edit");
                whole(0xBB);
                a_while();
                same("whole file");
                picture(255);
                a_while();
                same("texture");
                if installs {
                    let other = a_mod(&dir, "other", &[("y.rpf/lang.json", br#"{"0x7C407083": "Ours"}"#.to_vec())]);
                    mods::install(&ctx, &game, &root, &other, false).unwrap();
                    a_while();
                }
            });
            assert_eq!(r.map_err(|e| format!("{e:#}")), if installs { Err(CHANGED.to_string()) } else { Ok(()) });
            let (own, other) = if installs { ("y.rpf.kept", "y.rpf") } else { ("y.rpf", "y.rpf.kept") };
            assert_eq!(std::fs::read(root.join("rpf").join(own)).unwrap(), OWN);
            assert_eq!(["x.rpf", other, "s.ttpf"].map(|n| root.join("rpf").join(n).exists()), [false, installs, false]);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// `--out` to an `rpf` folder that holds the player's own archive and no list of vicerpf's: it is kept while `mod live`
    /// runs and back after the stop. So it is in the folder of a loader. An empty `rpf` elsewhere gets the archives and no list.
    #[test]
    fn an_own_archive_in_an_rpf_without_a_list_comes_back() {
        const OWN: &[u8] = b"an archive of the player's own";
        let ctx = ctx();
        let mut wrong = Vec::new();
        for what in ["files", "loader", "empty"] {
            let (dir, game, root) = setup(&ctx, &format!("liveout{what}"));
            let (src, rpf) = (dir.join("live"), root.join("rpf"));
            std::fs::create_dir_all(src.join("x.rpf")).unwrap();
            std::fs::create_dir_all(&rpf).unwrap();
            std::fs::write(src.join("x.rpf/t.txt.patch.json"), patch(b"AAAA BBBB", "BBBB", "CCCC")).unwrap();
            match what {
                "files" => std::fs::write(rpf.join("x.rpf"), OWN).unwrap(),
                "loader" => std::fs::write(root.join("vicerpf_mods.dll"), b"dll").unwrap(),
                _ => {}
            }
            let mut during = None;
            let r = watching(&game, &src, &rpf, |_| during = Some((std::fs::read(rpf.join("x.rpf.kept")).ok(), std::fs::read(rpf.join("x.rpf")).is_ok_and(|b| b != OWN), root.join("vicerpf/mods.json").is_file())));
            let own = (what == "files").then(|| OWN.to_vec());
            let after = (std::fs::read(rpf.join("x.rpf")).ok(), rpf.join("x.rpf.kept").exists());
            let good = if what == "empty" { after.0.is_some_and(|b| b != OWN) && !after.1 } else { after == (own.clone(), false) };
            if r.is_err() || during != Some((own, true, what != "empty")) || !good {
                wrong.push(format!("{what}: {:?}", r.err().map(|e| format!("{e:#}"))));
            }
            let _ = std::fs::remove_dir_all(dir);
        }
        assert_eq!(wrong, Vec::<String>::new());
    }

    /// `mod live` of `src` into `out`, stopped as soon as it runs: its error, empty for none.
    fn live_stopped(game: &Path, src: &Path, out: &Path) -> String {
        run(&ctx(), game, src, Some(out), &AtomicBool::new(true)).map_or_else(|e| format!("{e:#}"), |()| String::new())
    }

    /// The mods folder `root` with no mod in it.
    fn no_mods(root: &Path) {
        std::fs::create_dir_all(root.join("vicerpf")).unwrap();
        std::fs::create_dir_all(root.join("rpf")).unwrap();
        std::fs::write(root.join("vicerpf/mods.json"), r#"{"mods": []}"#).unwrap();
    }

    /// An archive that only the installed copy changes is not taken out when its folder is a link into the game folder by now.
    #[test]
    fn live_takes_out_no_archive_of_the_game() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "livetakeout");
        std::fs::create_dir_all(game.join("pack")).unwrap();
        std::fs::copy(game.join("x.rpf"), game.join("pack/y.rpf")).unwrap();
        let p = |to| patch(b"AAAA BBBB", "BBBB", to);
        let mine = a_mod(&dir, "mine", &[("x.rpf/t.txt.patch.json", p("1111")), ("pack/y.rpf/t.txt.patch.json", p("1111"))]);
        mods::install(&ctx, &game, &root, &mine, false).unwrap();
        let (rpf, away) = (root.join("rpf"), dir.join("away"));
        std::fs::rename(rpf.join("pack"), &away).unwrap();
        mods::tests::link(&game.join("pack"), &rpf.join("pack"));
        let v2 = a_mod(&dir.join("v2"), "mine", &[("x.rpf/t.txt.patch.json", p("2222"))]);
        let before = (mods::tests::snapshot(&game), std::fs::read(rpf.join("x.rpf")).unwrap(), std::fs::read(root.join("vicerpf/mods.json")).unwrap());
        let e = live_stopped(&game, &v2, &rpf);
        assert!(mods::tests::snapshot(&game) == before.0, "a file of the game changed: {e}");
        assert!((std::fs::read(rpf.join("x.rpf")).unwrap(), std::fs::read(root.join("vicerpf/mods.json")).unwrap()) == (before.1, before.2), "{e}");
        assert!(e.contains("pack/y.rpf") && e.contains("remove the link") && !e.contains("--out"), "{e}");
        // the delete itself asks too
        assert!(take_out(&game, &root, &rpf, "pack/y.rpf").unwrap_err().is::<modpack::InGame>());
        assert!(mods::tests::snapshot(&game) == before.0);
        // with the folder back it works, and the archive is there again at the end
        std::fs::remove_dir(rpf.join("pack")).or_else(|_| std::fs::remove_file(rpf.join("pack"))).unwrap();
        std::fs::rename(&away, rpf.join("pack")).unwrap();
        assert_eq!(live_stopped(&game, &v2, &rpf), "");
        assert!(rpf.join("pack/y.rpf").is_file() && mods::tests::snapshot(&game) == before.0);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `mod live` packs no new archive into the game folder through a linked folder, and no file beside it there goes.
    #[test]
    fn live_puts_no_new_archive_in_the_game() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "livenewlink");
        for d in ["pack", "other"] {
            std::fs::create_dir_all(game.join(d)).unwrap();
        }
        std::fs::copy(game.join("x.rpf"), game.join("pack/y.rpf")).unwrap();
        for n in ["partial", "old", "kept"] {
            std::fs::write(game.join("other").join(format!("y.rpf.{n}")), b"the game's").unwrap();
        }
        no_mods(&root);
        mods::tests::link(&game.join("other"), &root.join("rpf/pack"));
        let before = mods::tests::snapshot(&game);
        let m = a_mod(&dir, "new", &[("pack/y.rpf/t.txt.patch.json", patch(b"AAAA BBBB", "BBBB", "1111"))]);
        let e = live_stopped(&game, &m, &root.join("rpf"));
        assert!(mods::tests::snapshot(&game) == before, "{e}");
        assert!(e.contains("pack/y.rpf") && e.contains("remove the link") && !e.contains("--out"), "{e}");
        mods::redeploy(&ctx, &game, &root).unwrap();
        assert!(mods::tests::snapshot(&game) == before);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// What to do is said by where the archive is: another `--out` helps only when this one is in the game folder.
    #[test]
    fn live_says_what_to_do_about_a_file_of_the_game() {
        let ctx = ctx();
        for what in ["hard link", "linked folder", "in the game"] {
            let (dir, game, mut root) = setup(&ctx, "livewayout");
            std::fs::create_dir_all(game.join("pack")).unwrap();
            std::fs::copy(game.join("x.rpf"), game.join("pack/y.rpf")).unwrap();
            if what == "in the game" {
                root = game.join("vicemods");
            }
            no_mods(&root);
            let rel = if what == "linked folder" { "pack/y.rpf" } else { "x.rpf" };
            match what {
                "hard link" => std::fs::hard_link(game.join(rel), root.join("rpf").join(rel)).unwrap(),
                "linked folder" => mods::tests::link(&game.join("pack"), &root.join("rpf/pack")),
                _ => std::fs::write(root.join("rpf").join(rel), b"the player's own").unwrap(),
            }
            let before = (std::fs::read(game.join(rel)).unwrap(), std::fs::read(root.join("rpf").join(rel)).unwrap());
            let m = a_mod(&dir, "new", &[(&format!("{rel}/t.txt.patch.json"), patch(b"AAAA BBBB", "BBBB", "1111"))]);
            let e = live_stopped(&game, &m, &root.join("rpf"));
            assert!(e.contains(rel) && e.contains("the output folder is the game's"), "{what}: {e}");
            assert_eq!((e.contains("pass --out"), e.contains("remove the link")), (what == "in the game", what != "in the game"), "{what}: {e}");
            assert!((std::fs::read(game.join(rel)).unwrap(), std::fs::read(root.join("rpf").join(rel)).unwrap()) == before, "{what}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// When the installed mods' archives can't be built again at the stop, the player's own archives that are still
    /// moved aside are named.
    #[test]
    fn a_failed_stop_names_the_players_archives() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "livestopnames");
        std::fs::copy(game.join("x.rpf"), game.join("y.rpf")).unwrap();
        let p = || patch(b"AAAA BBBB", "BBBB", "1111");
        mods::install(&ctx, &game, &root, &a_mod(&dir, "two", &[("y.rpf/t.txt.patch.json", p())]), false).unwrap();
        let rpf = root.join("rpf");
        std::fs::write(rpf.join("x.rpf"), b"the player's own").unwrap();
        let src = a_mod(&dir, "new", &[("x.rpf/t.txt.patch.json", p())]);
        let e = format!("{:#}", watching(&game, &src, &rpf, |_| std::fs::write(game.join("y.rpf"), b"no archive").unwrap()).unwrap_err());
        assert_eq!(std::fs::read(rpf.join("x.rpf.kept")).unwrap(), b"the player's own", "{e}");
        assert!(e.contains(&rpf.join("x.rpf.kept").display().to_string()) && e.contains("Give it its old name back"), "{e}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An archive that another program has open without sharing: what to do is said, not only the number of the error.
    #[cfg(windows)]
    #[test]
    fn a_held_archive_says_to_close_the_game() {
        let ctx = ctx();
        for (what, held) in [("redeploy", "rpf"), ("uninstall", "rpf"), ("uninstall", "game")] {
            let (dir, game, root) = setup(&ctx, "liveheld");
            std::fs::copy(game.join("x.rpf"), game.join("y.rpf")).unwrap();
            let p = |c| patch(b"AAAA BBBB", "BBBB", c);
            mods::install(&ctx, &game, &root, &a_mod(&dir, "one", &[("x.rpf/t.txt.patch.json", p("1111"))]), false).unwrap();
            mods::install(&ctx, &game, &root, &a_mod(&dir, "two", &[("y.rpf/t.txt.patch.json", p("2222"))]), false).unwrap();
            let free = hold(&if held == "rpf" { root.join("rpf/x.rpf") } else { game.join("x.rpf") }).unwrap();
            let r = if what == "redeploy" { mods::redeploy(&ctx, &game, &root).map(|_| ()) } else { mods::uninstall(&ctx, &game, &root, "one").map(|_| ()) };
            // (the game's own archive may not be read for this)
            if held == "rpf" || r.is_err() {
                let e = r.expect_err(what);
                assert!(format!("{e:#}").contains("close the game") && format!("{e:#}").contains("run this again") && e.is::<mods::InUse>(), "{what} {held}: {e:#}");
            } else {
                assert!(!root.join("rpf/x.rpf").exists() && root.join("rpf/y.rpf").is_file(), "{what} {held}: only the archive of the other mod is left");
            }
            free();
            mods::redeploy(&ctx, &game, &root).unwrap();
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// A mods folder whose list is `json`, as a mod command that did not finish left it.
    fn left_by(root: &Path, json: serde_json::Value) {
        std::fs::create_dir_all(root.join("vicerpf")).unwrap();
        std::fs::create_dir_all(root.join("rpf")).unwrap();
        std::fs::write(root.join("vicerpf/mods.json"), json.to_string()).unwrap();
    }

    /// A kept file whose folder is away stays listed and is named, and goes back when the folder is there again.
    #[test]
    fn a_kept_file_whose_folder_is_away_stays_listed() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "liveaway");
        std::fs::create_dir_all(game.join("pack")).unwrap();
        std::fs::copy(game.join("x.rpf"), game.join("pack/y.rpf")).unwrap();
        left_by(&root, serde_json::json!({ "mods": [], "moved": [["pack/y.rpf", "pack/y.rpf.kept"]] }));
        let e = format!("{:#}", mods::redeploy(&ctx, &game, &root).unwrap_err());
        assert!(e.contains("y.rpf.kept") && e.contains("connect the drive"), "{e}");
        assert!(std::fs::read_to_string(root.join("vicerpf/mods.json")).unwrap().contains("y.rpf.kept"));
        std::fs::create_dir_all(root.join("rpf/pack")).unwrap();
        std::fs::write(root.join("rpf/pack/y.rpf.kept"), b"the player's own").unwrap();
        mods::redeploy(&ctx, &game, &root).unwrap();
        assert_eq!(std::fs::read(root.join("rpf/pack/y.rpf")).unwrap(), b"the player's own");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// When the list of archives written in place can't be written, the kept files that are not back are named all the
    /// same, and the next command leaves those that are.
    #[test]
    fn an_undo_that_stops_late_names_the_kept_files() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "livelate");
        std::fs::create_dir_all(game.join("pack")).unwrap();
        std::fs::copy(game.join("x.rpf"), game.join("pack/y.rpf")).unwrap();
        left_by(&root, serde_json::json!({ "mods": [], "undo": [["x.rpf", false]], "moved": [["x.rpf", "x.rpf.kept"], ["pack/y.rpf", "pack/y.rpf.kept"]] }));
        let rpf = root.join("rpf");
        std::fs::write(rpf.join("x.rpf"), b"a mod's").unwrap();
        std::fs::write(rpf.join("x.rpf.kept"), b"the player's own x").unwrap();
        // a folder where the file has to go, and one where the list is written first
        std::fs::create_dir_all(rpf.join("pack/y.rpf/full")).unwrap();
        std::fs::write(rpf.join("pack/y.rpf.kept"), b"the player's own y").unwrap();
        std::fs::write(rpf.join(modpack::SIGNED), "other.rpf\t1\t1\nx.rpf\t1\t1\n").unwrap();
        let tmp = rpf.join(format!("{}.{}-0.partial", modpack::SIGNED, std::process::id()));
        std::fs::create_dir_all(tmp.join("full")).unwrap();
        let e = format!("{:#}", mods::redeploy(&ctx, &game, &root).unwrap_err());
        assert!(e.contains("y.rpf.kept") && e.contains(modpack::SIGNED), "{e}");
        assert_eq!(std::fs::read(rpf.join("x.rpf")).unwrap(), b"the player's own x");
        std::fs::remove_dir_all(tmp).unwrap();
        std::fs::remove_dir_all(rpf.join("pack/y.rpf")).unwrap();
        mods::redeploy(&ctx, &game, &root).unwrap();
        assert_eq!(std::fs::read(rpf.join("x.rpf")).unwrap(), b"the player's own x");
        assert_eq!(std::fs::read(rpf.join("pack/y.rpf")).unwrap(), b"the player's own y");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The game's own file under a second name in the mods folder: the message says to remove that link.
    #[test]
    fn a_second_name_of_the_games_file_is_called_a_link() {
        let ctx = ctx();
        let (dir, game, _) = setup(&ctx, "livesecond");
        let rpf = game.join("mods/rpf");
        std::fs::create_dir_all(&rpf).unwrap();
        std::fs::hard_link(game.join("x.rpf"), rpf.join("x.rpf")).unwrap();
        let before = std::fs::read(game.join("x.rpf")).unwrap();
        let m = a_mod(&dir, "new", &[("x.rpf/t.txt.patch.json", patch(b"AAAA BBBB", "BBBB", "1111"))]);
        let e = live_stopped(&game, &m, &rpf);
        assert!(e.contains("remove the link") && !e.contains("pass --out"), "{e}");
        assert_eq!(std::fs::read(game.join("x.rpf")).unwrap(), before);
        std::fs::remove_file(rpf.join("x.rpf")).unwrap();
        assert_eq!(live_stopped(&game, &m, &rpf), "");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The mods folders a player may have: install, again, live, uninstall and live, and the game's own files stay.
    #[test]
    fn every_place_of_a_mods_folder_works() {
        let ctx = ctx();
        for at in ["mods", "game/mods", "game/vicemods", "game", "a link", "game/mods as a link"] {
            let (dir, game, mut root) = setup(&ctx, "liveplaces");
            std::fs::create_dir_all(game.join("pack")).unwrap();
            std::fs::copy(game.join("x.rpf"), game.join("pack/y.rpf")).unwrap();
            let before = mods::tests::snapshot(&game);
            match at {
                "a link" | "game/mods as a link" => {
                    std::fs::create_dir_all(dir.join("real")).unwrap();
                    root = if at == "a link" { root } else { game.join("mods") };
                    mods::tests::link(&dir.join("real"), &root);
                }
                _ => root = dir.join(at),
            }
            let rpf = root.join("rpf");
            let p = |to| patch(b"AAAA BBBB", "BBBB", to);
            let one = a_mod(&dir, "one", &[("x.rpf/t.txt.patch.json", p("1111")), ("pack/y.rpf/t.txt.patch.json", p("1111"))]);
            for _ in 0..2 {
                mods::install(&ctx, &game, &root, &one, false).unwrap_or_else(|e| panic!("{at}: {e:#}"));
                assert_eq!(texts(&ctx, &rpf).unwrap()[0], "AAAA 1111", "{at}");
            }
            // over archives that are there: in the game folder only in a folder called mods
            let e = live_stopped(&game, &one, &rpf);
            assert_eq!(e.contains("pass --out"), ["game/vicemods", "game"].contains(&at), "{at}: {e}");
            assert!(e.is_empty() || e.contains("pass --out"), "{at}: {e}");
            mods::uninstall(&ctx, &game, &root, "one").unwrap_or_else(|e| panic!("{at}: {e:#}"));
            for _ in 0..2 {
                // (without its list an empty `rpf` is just a folder to build into)
                no_mods(&root);
                assert_eq!(live_stopped(&game, &one, &rpf), "", "{at}");
            }
            assert!(!rpf.join("x.rpf").exists() && !rpf.join("pack/y.rpf").exists(), "{at}");
            let after = mods::tests::snapshot(&game);
            assert!(before.iter().all(|f| after.contains(f)), "{at}: a file of the game changed");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    const CHANGED: &str = "the installed mods changed while mod live was running: start mod live again";

    /// An archive that only the installed copy of the live mod changes is not in the mods folder while
    /// `mod live` runs (from its next start the game reads its own), and is back when it has stopped.
    #[test]
    fn an_archive_only_the_installed_copy_changes_is_out_while_live() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "livecopy");
        std::fs::copy(game.join("x.rpf"), game.join("y.rpf")).unwrap();
        let t = &b"AAAA BBBB"[..];
        let mine = a_mod(&dir, "mine", &[("x.rpf/t.txt.patch.json", patch(t, "BBBB", "bbbb")), ("y.rpf/t.txt.patch.json", patch(t, "BBBB", "OLDY"))]);
        mods::install(&ctx, &game, &root, &mine, false).unwrap();
        let (y, signed) = (root.join("rpf/y.rpf"), root.join("rpf").join(modpack::SIGNED));
        let before = std::fs::read(&y).unwrap();
        // another version of it, with no edit of y.rpf
        let v2 = a_mod(&dir.join("v2"), "mine", &[("x.rpf/t.txt.patch.json", patch(t, "BBBB", "cccc"))]);
        let seen = RefCell::new((true, String::new(), String::new()));
        let ended = with_live(&game, &v2, &root, || {
            let x = texts(&ctx, &root.join("rpf")).unwrap()[0].clone();
            *seen.borrow_mut() = (y.exists(), x, std::fs::read_to_string(&signed).unwrap_or_default());
        });
        assert_eq!(ended, None);
        let (there, x, list) = seen.into_inner();
        assert_eq!((there, x.as_str()), (false, "AAAA cccc"));
        assert!(!list.contains("y.rpf"), "{list}");
        assert_eq!(texts(&ctx, &root.join("rpf")).unwrap()[0], "AAAA bbbb");
        assert!(std::fs::read(&y).unwrap() == before);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file of the player's in place of an archive that `mod live` takes out is kept under another name. The list has
    /// the size `mod live` gave the archive, the file there now has another one.
    #[test]
    fn mod_live_keeps_the_players_archive_it_would_take_out() {
        const OWN: &[u8] = b"an archive of the player's own";
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "livetakesown");
        std::fs::create_dir_all(game.join("pack")).unwrap();
        std::fs::copy(game.join("x.rpf"), game.join("pack/y.rpf")).unwrap();
        let p = |to| patch(b"AAAA BBBB", "BBBB", to);
        let v1 = a_mod(&dir, "mine", &[("x.rpf/t.txt.patch.json", p("1111")), ("pack/y.rpf/t.txt.patch.json", p("1111"))]);
        mods::install(&ctx, &game, &root, &v1, false).unwrap();
        let rpf = root.join("rpf");
        // a mod live of it that was killed after its pack: packed and listed, never stopped
        let (lock, _) = mods::installed(&game, &root).unwrap();
        mods::pack_live(&lock, &ctx, &game, &root, &v1, modpack::mod_files(&v1, &mut Vec::new()).unwrap(), &rpf, &[]).unwrap();
        drop(lock);
        std::fs::write(rpf.join("pack/y.rpf"), OWN).unwrap();
        let v2 = a_mod(&dir.join("v2"), "mine", &[("x.rpf/t.txt.patch.json", p("2222"))]);
        let e = live_stopped(&game, &v2, &rpf);
        assert_eq!(e, "");
        assert_eq!(std::fs::read(rpf.join("pack/y.rpf.kept")).ok().as_deref(), Some(OWN));
        // the installed copy's archives are back
        assert_eq!(texts(&ctx, &rpf).unwrap()[0], "AAAA 1111");
        assert!(std::fs::read(rpf.join("pack/y.rpf")).unwrap() != OWN);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An uninstall while `mod live` runs stops it with a line that says why, also with nothing left
    /// installed; the archives then hold the mods that are still installed.
    #[test]
    fn an_uninstall_stops_mod_live_and_says_why() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "liveuninstall");
        let (t, u) = (&b"AAAA BBBB"[..], &b"UUUU VVVV"[..]);
        mods::install(&ctx, &game, &root, &a_mod(&dir, "m1", &[("x.rpf/t.txt.patch.json", patch(t, "AAAA", "aaaa"))]), false).unwrap();
        mods::install(&ctx, &game, &root, &a_mod(&dir, "m2", &[("x.rpf/u.txt.patch.json", patch(u, "UUUU", "uuuu"))]), false).unwrap();
        let src = a_mod(&dir, "mine", &[("x.rpf/t.txt.patch.json", patch(t, "BBBB", "bbbb"))]);
        let ended = with_live(&game, &src, &root, || {
            mods::uninstall(&ctx, &game, &root, "m1").unwrap();
            std::fs::write(src.join("x.rpf/t.txt.patch.json"), patch(t, "BBBB", "CCCC")).unwrap();
        });
        assert_eq!(ended.as_deref(), Some(CHANGED));
        assert_eq!(texts(&ctx, &root.join("rpf")).unwrap(), ["AAAA BBBB", "uuuu VVVV"]);
        let ended = with_live(&game, &src, &root, || drop(mods::uninstall(&ctx, &game, &root, "m2").unwrap()));
        assert_eq!(ended.as_deref(), Some(CHANGED));
        assert!(!root.join("rpf/x.rpf").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An install while `mod live` runs stops it with the same line, rather than let the next save write
    /// the entry without the new mod's edit.
    #[test]
    fn an_install_stops_mod_live_and_says_why() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "liveinstall");
        let t = &b"AAAA BBBB"[..];
        let src = a_mod(&dir, "mine", &[("x.rpf/t.txt.patch.json", patch(t, "BBBB", "bbbb"))]);
        let new = a_mod(&dir, "new", &[("x.rpf/t.txt.patch.json", patch(t, "AAAA", "aaaa"))]);
        mods::install(&ctx, &game, &root, &a_mod(&dir, "m1", &[("x.rpf/u.txt.patch.json", patch(b"UUUU VVVV", "UUUU", "uuuu"))]), false).unwrap();
        let ended = with_live(&game, &src, &root, || {
            mods::install(&ctx, &game, &root, &new, false).unwrap();
            std::fs::write(src.join("x.rpf/t.txt.patch.json"), patch(t, "BBBB", "CCCC")).unwrap();
        });
        assert_eq!(ended.as_deref(), Some(CHANGED));
        assert_eq!(texts(&ctx, &root.join("rpf")).unwrap(), ["aaaa BBBB", "uuuu VVVV"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `mod live` sees the change while the other command still holds the mods folder: it waits for that
    /// one to finish before it puts the installed mods' archives back.
    #[test]
    fn mod_live_waits_for_the_command_that_stopped_it() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "livewaits");
        let t = &b"AAAA BBBB"[..];
        mods::install(&ctx, &game, &root, &a_mod(&dir, "m1", &[("x.rpf/t.txt.patch.json", patch(t, "AAAA", "aaaa"))]), false).unwrap();
        let src = a_mod(&dir, "mine", &[("x.rpf/t.txt.patch.json", patch(t, "BBBB", "bbbb"))]);
        let ended = with_live(&game, &src, &root, || {
            let held = mods::installed(&game, &root).unwrap().0;
            let list = root.join("vicerpf/mods.json");
            let mut b = std::fs::read(&list).unwrap();
            b.push(b'\n');
            std::fs::write(&list, b).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2500));
            // not put back over the other command's head
            assert_eq!(texts(&ctx, &root.join("rpf")).unwrap()[0], "aaaa bbbb");
            drop(held);
        });
        assert_eq!(ended.as_deref(), Some(CHANGED));
        assert_eq!(texts(&ctx, &root.join("rpf")).unwrap()[0], "aaaa BBBB");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A save made after the first pack has read the files, and before its archive is in place, is written
    /// afterwards, also when it adds a file to an entry or takes one away.
    #[test]
    fn a_save_during_the_first_pack_is_written() {
        let ctx = ctx();
        let (dir, game, _) = setup(&ctx, "livefirst");
        let names = ["save.txt", "add.txt", "gone.txt"];
        archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], names.iter().map(|&n| (n, None, b"GAME GAME".to_vec())).collect());
        let (src, out) = (dir.join("src/x.rpf"), dir.join("out"));
        std::fs::create_dir_all(&src).unwrap();
        for n in &names {
            std::fs::write(src.join(n), b"AAAA BBBB").unwrap();
        }
        std::fs::write(src.join("gone.txt.patch.json"), patch(b"AAAA BBBB", "BBBB", "bbbb")).unwrap();
        let read = || -> Result<Vec<String>> {
            let a = modpack::open_unmapped(&ctx, &out.join("x.rpf"))?;
            names.iter().map(|n| Ok(String::from_utf8_lossy(&a.read(&ctx.exe, a.entries.iter().find(|e| ctx.names_entry(n, e)).context("no entry")?)?).into_owned())).collect()
        };
        let (stop, saved) = (AtomicBool::new(false), Arc::new(AtomicBool::new(false)));
        let save = {
            let (src, out, saved) = (src.clone(), out.clone(), saved.clone());
            move || {
                assert!(modpack::tests::partials(&out.join("x.rpf")).len() == 1 && !out.join("x.rpf").exists());
                // past the step of the disk's clock, so that the save has another time
                std::thread::sleep(std::time::Duration::from_millis(100));
                std::fs::write(src.join("save.txt"), b"AAAA CCCC").unwrap();
                std::fs::write(src.join("add.txt.patch.json"), patch(b"AAAA BBBB", "BBBB", "DDDD")).unwrap();
                std::fs::remove_file(src.join("gone.txt.patch.json")).unwrap();
                saved.store(true, Ordering::SeqCst);
            }
        };
        let got = std::thread::scope(|s| {
            let h = s.spawn(|| {
                modpack::tests::WRITTEN.set(Some(Box::new(save)));
                run(&crate::modpack::tests::ctx(), &game, src.parent().unwrap(), Some(&out), &stop)
            });
            let mut got = Vec::new();
            for _ in 0..50 {
                std::thread::sleep(std::time::Duration::from_millis(200));
                got = read().unwrap_or_default();
                if got == ["AAAA CCCC", "AAAA DDDD", "AAAA BBBB"] {
                    break;
                }
            }
            stop.store(true, Ordering::SeqCst);
            h.join().unwrap().unwrap();
            got
        });
        assert!(saved.load(Ordering::SeqCst), "the save was not made during the pack: this run shows nothing");
        assert_eq!(got, ["AAAA CCCC", "AAAA DDDD", "AAAA BBBB"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A save that waits for one file and then for another says so, each reason once.
    #[test]
    fn another_reason_for_the_same_save_is_said_once_too() {
        let ctx = ctx();
        let (dir, game, _) = setup(&ctx, "livereasons");
        let (src, out) = (dir.join("src"), dir.join("out"));
        std::fs::create_dir_all(src.join("x.rpf")).unwrap();
        let (t, new) = (src.join("x.rpf/t.txt"), dir.join("new.txt"));
        std::fs::write(&t, b"AAAA CCCC").unwrap();
        watching(&game, &src, &out, |count| {
            let Some(free_archive) = hold(&out.join("x.rpf")) else { return };
            std::fs::write(&new, b"AAAA DDDD").unwrap();
            std::fs::rename(&new, &t).unwrap();
            assert_eq!(count("x.rpf/t.txt: "), 1);
            a_while();
            assert_eq!(count("x.rpf/t.txt: "), 1);
            let free_save = hold(&t).unwrap();
            a_while();
            assert_eq!((count("x.rpf/t.txt: "), count(&format!("x.rpf/t.txt: reading {}", src.display()))), (2, 1));
            // back to the first one, which was said
            free_save();
            a_while();
            assert_eq!(count("x.rpf/t.txt: "), 2);
            free_archive();
            assert_eq!(count("updated x.rpf/t.txt"), 1);
            assert_eq!(texts(&ctx, &out).unwrap()[0], "AAAA DDDD");
        })
        .unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A save that another program still holds (or that cannot be read yet) is written once it can be read,
    /// with no other save, and is reported once.
    #[test]
    fn a_locked_save_is_written_when_it_is_free() {
        let ctx = ctx();
        let (dir, game, _) = setup(&ctx, "livelocked");
        let (src, out) = (dir.join("src"), dir.join("out"));
        std::fs::create_dir_all(src.join("x.rpf")).unwrap();
        let t = src.join("x.rpf/t.txt");
        std::fs::write(&t, b"AAAA CCCC").unwrap();
        watching(&game, &src, &out, |count| {
            #[cfg(windows)]
            let free = {
                use std::io::Write;
                use std::os::windows::fs::OpenOptionsExt;
                let mut f = std::fs::OpenOptions::new().write(true).share_mode(0).open(&t).unwrap();
                f.write_all(b"AAAA DDDD").unwrap();
                // the time it keeps from now on, also when it is closed
                f.set_modified(SystemTime::now()).unwrap();
                || drop(f)
            };
            #[cfg(unix)]
            let free = {
                use std::os::unix::fs::PermissionsExt;
                let rights = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
                let new = dir.join("new.txt");
                std::fs::write(&new, b"AAAA DDDD").unwrap();
                rights(&new, 0);
                if std::fs::File::open(&new).is_ok() {
                    return; // root reads it all the same
                }
                std::fs::rename(&new, &t).unwrap();
                let t = &t;
                move || rights(t, 0o644)
            };
            assert_eq!(count("It is tried again until it works"), 1);
            a_while();
            assert_eq!(count("x.rpf/t.txt: "), 1);
            assert_eq!(texts(&ctx, &out).unwrap()[0], "AAAA CCCC");
            free();
            assert_eq!(count("updated x.rpf/t.txt"), 1);
            assert_eq!(texts(&ctx, &out).unwrap()[0], "AAAA DDDD");
        })
        .unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A save of a file in a copy of a level goes into the copy. One of a list that names the copy is refused: it would take
    /// the game back to its own archive.
    #[test]
    fn a_save_of_a_file_in_the_copy_of_a_level_is_written_there() {
        use crate::mods::tests::{a_level_mod, copies_are_there, level_file, level_game, LISTS, PROPS};
        let dir = std::env::temp_dir().join(format!("vicerpf-livelevel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, game) = level_game(&dir);
        let root = dir.join("mods");
        mods::install(&ctx, &game, &root, &a_level_mod(&dir, "one", &[PROPS], "keep.txt", "one"), false).unwrap();
        let src = a_level_mod(&dir, "live", &[PROPS], "hello.txt", "AAAA");
        let list = src.join("common.rpf").join(LISTS[0]);
        std::fs::create_dir_all(list.parent().unwrap()).unwrap();
        let text = |end: &str| format!("<b><Item>platform:/{PROPS}</Item><!-- {end} --></b>");
        std::fs::write(&list, text("one")).unwrap();
        let read = |n: &str| level_file(&ctx, &game, &root, PROPS, n);
        watching_with(|| level_game(&dir.join("names")).0, &game, &src, &root.join("rpf"), |count| {
            assert_eq!((read("hello.txt"), read("keep.txt")), (("AAAA".into(), true), ("one".into(), true)));
            assert!(!root.join("rpf/levels.rpf").exists());
            std::fs::write(src.join("levels.rpf").join(PROPS).join("hello.txt"), "BBBB").unwrap();
            assert_eq!(count(&format!("updated levels.rpf/{PROPS}/hello.txt")), 1);
            assert_eq!((read("hello.txt"), read("keep.txt")), (("BBBB".into(), true), ("one".into(), true)));
            std::fs::write(&list, text("two")).unwrap();
            assert_eq!(count(CHANGED_TOO), 1);
            copies_are_there(&ctx, &root.join("rpf"), "after a save of the list");
            assert_eq!(read("hello.txt"), ("BBBB".into(), true));
        })
        .unwrap();
        assert_eq!(read("keep.txt"), ("one".into(), true));
        assert!(read("hello.txt").0.starts_with("stock hello"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The error of an XML that does not read is printed once for each save of it, and the fixed save is
    /// written.
    #[test]
    fn a_broken_xml_is_reported_once_and_its_fix_is_written() {
        let ctx = ctx();
        let (dir, game, _) = setup(&ctx, "livexml");
        let rbf = crate::rbf::tests::sample(Some(1));
        archive(&ctx, &game.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("a", None, rbf.clone())]);
        let (src, out) = (dir.join("src"), dir.join("out"));
        std::fs::create_dir_all(src.join("x.rpf")).unwrap();
        let (f, xml) = (src.join("x.rpf/a.xml"), crate::rbf::to_xml(&rbf).unwrap());
        std::fs::write(&f, &xml).unwrap();
        let fixed = xml.replace("int:-3", "int:-4");
        let read = || {
            let a = modpack::open_unmapped(&ctx, &out.join("x.rpf")).unwrap();
            a.read(&ctx.exe, a.entries.iter().find(|e| ctx.names_entry("a", e)).unwrap()).unwrap()
        };
        // each save is there at once: a look at a half-written one is an error more
        let save = |text: String| {
            let new = dir.join("new.xml");
            std::fs::write(&new, text).unwrap();
            std::fs::rename(&new, &f).unwrap();
        };
        watching(&game, &src, &out, |count| {
            save(xml.replace("</rbf>", "</rb"));
            assert_eq!(count("x.rpf/a: "), 1);
            a_while();
            assert_eq!(count("x.rpf/a: "), 1);
            save(xml.replace("</rbf>", "</r"));
            a_while();
            assert_eq!(count("x.rpf/a: "), 2);
            assert_eq!(read(), rbf);
            std::fs::write(&f, &fixed).unwrap();
            assert_eq!(count("updated x.rpf/a"), 1);
            assert_eq!(read(), crate::rbf::apply(&fixed).unwrap());
        })
        .unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An install while a texture's new chunks are made stops the write of them, as for any other entry.
    #[test]
    fn a_texture_is_not_written_after_an_install() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "livettpf");
        let (src, out, list) = (dir.join("src"), root.join("rpf"), root.join("mods.json"));
        std::fs::create_dir_all(src.join("s.ttpf")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        crate::ttpf::tests::store(&game.join("s.ttpf"));
        let png = src.join("s.ttpf/0000000000000001.png");
        std::fs::write(&png, crate::ttpf::tests::flat_png(64, [255, 0, 255, 255])).unwrap();
        modpack::pack_files_with(&ctx, &game, vec![("s.ttpf/0000000000000001.png".into(), png.clone())], &out, true).unwrap();
        std::fs::write(&png, crate::ttpf::tests::flat_png(64, [255, 0, 0, 255])).unwrap();
        std::fs::write(&list, "before").unwrap();
        let before = std::fs::read(out.join("s.ttpf")).unwrap();
        let go = |looks: Option<usize>| {
            let (mut n, l) = (0, list.clone());
            LOOK.set(Some(Box::new(move || {
                n += 1;
                if Some(n) == looks {
                    std::fs::write(&l, "after").unwrap();
                }
            })));
            let mut installed = Installed { files: Vec::new(), list: Some((list.clone(), mods_list(&list))), known: BTreeMap::new() };
            let seen = Seen { stamps: BTreeMap::new(), known: Known::default() };
            let stop = AtomicBool::new(false);
            std::thread::scope(|s| {
                s.spawn(|| {
                    a_while();
                    stop.store(true, Ordering::SeqCst);
                });
                watch(&ctx, &game, &src, &out, &mut installed, seen, &Small::default(), &stop)
            })
        };
        // the first look is before the chunks are made, the second after
        assert_eq!(go(Some(2)).unwrap_err().to_string(), CHANGED);
        assert!(std::fs::read(out.join("s.ttpf")).unwrap() == before, "written after the install");
        go(None).unwrap();
        assert!(std::fs::read(out.join("s.ttpf")).unwrap() != before, "not written at all");
        LOOK.set(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// When the installed mods cannot be packed at the stop, the error says what the archives hold and the
    /// command that puts it right.
    #[test]
    fn a_failed_rebuild_at_the_stop_says_what_to_run() {
        let ctx = ctx();
        let (dir, game, root) = setup(&ctx, "livestop");
        let other = a_mod(&dir, "other", &[("x.rpf/u.txt.patch.json", patch(b"UUUU VVVV", "VVVV", "vvvv"))]);
        mods::install(&ctx, &game, &root, &other, false).unwrap();
        let mine = a_mod(&dir, "mine", &[("x.rpf/t.txt.patch.json", patch(b"AAAA BBBB", "BBBB", "bbbb"))]);
        let e = watching(&game, &mine, &root.join("rpf"), |_| {
            let (_lock, files) = mods::installed(&game, &root).unwrap();
            std::fs::write(&files[0].1, "{").unwrap();
        })
        .unwrap_err();
        let e = format!("{e:#}");
        assert!(e.starts_with(&format!("the archives in {} still hold the live folder's edits. ", root.join("rpf").display())), "{e}");
        assert!(e.contains(&format!("run `vicerpf mod redeploy {} --mods {}` (Redeploy all in the window). The cause: ", quoted(&game), quoted(&root))) && e.contains("u.txt.patch.json"), "{e}");
        assert_eq!(texts(&ctx, &root.join("rpf")).unwrap()[0], "AAAA bbbb");
        let _ = std::fs::remove_dir_all(dir);
    }
}
