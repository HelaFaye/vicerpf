//! GTA V mods, listed (`vicerpf gta5 ls`) and their handling converted (`vicerpf gta5 handling`). It reads: an OpenIV package
//! (`.oiv`: a zip with `assembly.xml` and a `content/` folder), an RPF7 archive (`dlc.rpf` and the archives
//! inside it), a resource file (`.ydr`, `.yft`, `.ytd`, `.ybn`, `.ytyp`: a 16-byte `RSC7` header, then
//! deflated data), or a folder of those. Parsers of our own, from GTA V's published file layouts.
//!
//! RPF7: a 16-byte header { u32 magic 0x52504637, u32 entry count, u32 names length, u32 encryption }, then
//! 16-byte entries, then the names (0-ended, at each entry's name offset). Entry 0 is the root folder. A folder
//! is { u32 name offset, u32 0x7FFFFF00, u32 first entry, u32 entry count }. A file's first 8 bytes are
//! { name offset: 16 bits, stored size: 24 bits (0: stored as it is), offset in 512-byte blocks: 23 bits,
//! resource: 1 bit }; a plain file then has { u32 size, u32 encrypted }, a resource { u32 system flags, u32
//! graphics flags }, whose sizes and version the flags give (`flags_size`).

use anyhow::{bail, ensure, Context, Result};
use std::io::Read;
use std::path::Path;

/// One file of a mod: its path inside the mod and what it is.
#[derive(Debug, PartialEq)]
pub struct Item {
    pub path: String,
    pub kind: Kind,
}

#[derive(Debug, PartialEq)]
pub enum Kind {
    /// a plain file of this many bytes
    File(u64),
    /// a resource: its version and its two blocks' sizes
    Resource { version: u32, virt: u64, phys: u64 },
    /// an archive, its files listed after it
    Archive,
}

const RPF7: u32 = 0x5250_4637;
pub(crate) const RSC7: u32 = 0x3743_5352;
const OPEN: u32 = 0x4E45_504F;

/// A resource block's size from its flags (system or graphics): a base page of 0x200 << (flags & 0xF) times
/// a count of pages, each field of the flags counting pages of a size: (bit, width, pages of base size each).
pub fn flags_size(flags: u32) -> u64 {
    let fields = [(27, 1, 1), (26, 1, 2), (25, 1, 4), (24, 1, 8), (17, 7, 16), (11, 6, 32), (7, 4, 64), (5, 2, 128), (4, 1, 256)];
    let pages: u64 = fields.iter().map(|&(bit, width, each)| ((flags >> bit) as u64 & ((1 << width) - 1)) * each).sum();
    (0x200u64 << (flags & 0xF)) * pages
}

/// The version a resource's flags carry: the system flags' top 4 bits, then the graphics flags'.
fn flags_version(sys: u32, gfx: u32) -> u32 {
    (sys >> 28 & 0xF) << 4 | gfx >> 28 & 0xF
}

pub(crate) fn u32_at(d: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(d.get(o..o + 4).context("cut short")?.try_into().unwrap()))
}

/// A resource file's kind from its `RSC7` header, None when it has none.
fn resource(d: &[u8]) -> Option<Kind> {
    if d.len() < 16 || u32_at(d, 0).ok()? != RSC7 {
        return None;
    }
    let (sys, gfx) = (u32_at(d, 8).ok()?, u32_at(d, 12).ok()?);
    Some(Kind::Resource { version: u32_at(d, 4).ok()?, virt: flags_size(sys), phys: flags_size(gfx) })
}

/// A walk through a mod: every file it has, and the bytes of the ones in `want`, by their paths.
#[derive(Default)]
struct Walk<'a> {
    items: Vec<Item>,
    want: &'a [String],
    got: Vec<Option<Vec<u8>>>,
    /// so far: the files and folders, the bytes of their paths, the bytes unpacked to look inside, and those kept
    seen: usize,
    paths: usize,
    unpacked: u64,
    kept: u64,
    /// the archives inside the mod that can't be read, and why
    left_out: Vec<(String, anyhow::Error)>,
    /// whether the mod is too large, which ends the walk
    too_large: bool,
    /// whether a file in `want` that can't be read is left at that, and its archive is not left out for it
    lenient: bool,
}

impl Walk<'_> {
    /// An error that ends the walk when the mod is not within a limit.
    fn within(&mut self, ok: bool, what: impl FnOnce() -> String) -> Result<()> {
        self.too_large |= !ok;
        ensure!(ok, "{}", what());
        Ok(())
    }

    /// Reads the archive `at`, the last item so far. One that can't be read is left out with all it has: the mod can have others.
    fn archive(&mut self, at: &str, read: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        let (items, had) = (self.items.len(), self.got.iter().map(Option::is_some).collect::<Vec<_>>());
        match read(self) {
            Err(e) if !self.too_large => {
                self.items.truncate(items);
                // a file it gave is let go too: a good archive with the same path can come after it
                self.got.iter_mut().zip(had).filter(|(_, had)| !had).for_each(|(got, _)| *got = None);
                self.left_out.push((at.into(), e));
                Ok(())
            }
            done => done,
        }
    }

    fn add(&mut self, path: String, kind: Kind, bytes: impl FnOnce() -> Result<Vec<u8>>) -> Result<()> {
        if let Some(i) = self.want.iter().position(|w| *w == path) {
            if self.got[i].is_none() {
                let b = match bytes().with_context(|| path.clone()) {
                    Err(_) if self.lenient => None,
                    b => Some(b?),
                };
                self.kept += b.as_ref().map_or(0, Vec::len) as u64;
                self.within(self.kept <= MOST_UNPACKED, || format!("{path}: with it the files asked for are larger than {} GB", MOST_UNPACKED >> 30))?;
                self.got[i] = b;
            }
        }
        self.items.push(Item { path, kind });
        Ok(())
    }

    /// Counts a file or folder of the mod, by its path.
    fn count(&mut self, path: &str) -> Result<()> {
        self.count_len(path.len())
    }

    /// The same for a path that is not made yet, by its length.
    fn count_len(&mut self, len: usize) -> Result<()> {
        self.seen += 1;
        self.paths = self.paths.saturating_add(len);
        self.within(self.seen <= MOST_FILES && self.paths <= MOST_PATHS, || format!("the mod has more than {MOST_FILES} files and folders, or their paths are longer than {} MB", MOST_PATHS >> 20))
    }

    /// The files of an RPF7 archive `d`, under `at`, the archives inside it read too. It is in `depth` other archives.
    fn rpf7(&mut self, d: &[u8], at: &str, depth: usize) -> Result<()> {
        self.within(depth < DEEPEST_RPF, || format!("{at}: more than {DEEPEST_RPF} archives in one another"))?;
        ensure!(d.len() >= 16, "{at}: cut short");
        ensure!(u32_at(d, 0)? == RPF7, "{at}: not an RPF7 archive");
        let (count, names_len, enc) = (u32_at(d, 4)? as usize, u32_at(d, 8)? as usize, u32_at(d, 12)?);
        // shortcut: AES and NG archives need keys from the player's own GTA5.exe; mods are mostly unencrypted (OPEN)
        ensure!(enc == OPEN || enc == 0, "{at}: an encrypted RPF7 archive (0x{enc:08X}), not read yet: take the files out with the tool you use for GTA V mods, and give the folder they are in");
        let names = d.get(16 + count * 16..16 + count * 16 + names_len).with_context(|| format!("{at}: its table is cut short"))?;
        let name = |o: usize| -> Result<String> {
            let s = names.get(o..).with_context(|| format!("{at}: a name past the table"))?;
            Ok(String::from_utf8_lossy(&s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())]).into_owned())
        };
        let entry = |i: usize| d.get(16 + i * 16..32 + i * 16).with_context(|| format!("{at}: entry {i} past the table"));
        // the folders still to walk: (entry, its path); a folder's entries are given by first and count
        let mut todo = vec![(0usize, String::new())];
        let mut seen = 0usize;
        while let Some((i, dir)) = todo.pop() {
            let e = entry(i)?;
            ensure!(u32_at(e, 4)? == 0x7FFF_FF00, "{at}: entry {i} is not a folder");
            let (first, n) = (u32_at(e, 8)? as usize, u32_at(e, 12)? as usize);
            ensure!(first + n <= count, "{at}: folder entry {i} runs past the table");
            seen += n;
            ensure!(seen <= count, "{at}: its folders list more entries than it has");
            for k in first..first + n {
                let e = entry(k)?;
                let w = u64::from_le_bytes(e[..8].try_into().unwrap());
                let path = format!("{dir}{}", name(if u32_at(e, 4)? == 0x7FFF_FF00 { u32_at(e, 0)? as usize } else { (w & 0xFFFF) as usize })?);
                let full = format!("{at}/{path}");
                self.count(&full)?;
                if u32_at(e, 4)? == 0x7FFF_FF00 {
                    todo.push((k, format!("{path}/")));
                    continue;
                }
                let (stored, off) = ((w >> 16 & 0xFF_FFFF) as usize, (w >> 40 & 0x7F_FFFF) as usize * 512);
                let past = "it runs past the archive's end";
                if w >> 63 == 1 {
                    let (sys, gfx) = (u32_at(e, 8)?, u32_at(e, 12)?);
                    let version = flags_version(sys, gfx);
                    self.add(full, Kind::Resource { version, virt: flags_size(sys), phys: flags_size(gfx) }, || {
                        // its first 16 bytes are not data. They hold the size of one that is too large for the entry
                        let h = d.get(off..off + 16).context(past)?;
                        let size = if stored == 0xFF_FFFF { h[7] as usize | (h[14] as usize) << 8 | (h[5] as usize) << 16 | (h[2] as usize) << 24 } else { stored };
                        let data = d.get(off + 16..off + size.max(16)).context(past)?;
                        Ok([&[RSC7, version, sys, gfx].map(u32::to_le_bytes).concat(), data].concat())
                    })?;
                    continue;
                }
                let size = u32_at(e, 8)? as usize;
                let encrypted = u32_at(e, 12)? != 0;
                if path.to_ascii_lowercase().ends_with(".rpf") && stored == 0 && !encrypted {
                    self.items.push(Item { path: full.clone(), kind: Kind::Archive });
                    self.archive(&full, |walk| {
                        ensure!(off > 0, "{full}: starts inside its own table");
                        let inner = d.get(off..off + size).with_context(|| format!("{full}: past the archive's end"))?;
                        walk.rpf7(inner, &full, depth + 1)
                    })?;
                } else {
                    self.add(full, Kind::File(size as u64), || {
                        ensure!(!encrypted, "it is encrypted, which is not read yet");
                        let data = d.get(off..off + if stored == 0 { size } else { stored }).context(past)?;
                        if stored == 0 {
                            return Ok(data.to_vec());
                        }
                        ensure!(size as u64 <= MOST_UNPACKED, "it is larger than {} GB", MOST_UNPACKED >> 30);
                        let mut b = Vec::new();
                        flate2::read::DeflateDecoder::new(data).take(size as u64).read_to_end(&mut b).context("it does not inflate")?;
                        ensure!(b.len() == size, "it is cut short");
                        Ok(b)
                    })?;
                }
            }
        }
        Ok(())
    }

    /// One file of a mod: an archive's or a package's files, a resource's kind, else its size. `head` is its first 16
    /// bytes, and `whole` reads all of it. `depth` is how many packages it is in.
    fn file(&mut self, at: String, len: u64, head: &[u8], depth: usize, whole: impl FnOnce() -> Result<Vec<u8>>) -> Result<()> {
        let rpf = head.len() >= 4 && u32_at(head, 0)? == RPF7;
        if rpf || head.starts_with(b"PK") && is_package(&at) && depth < DEEPEST {
            self.items.push(Item { path: at.clone(), kind: Kind::Archive });
            if depth > 0 {
                self.unpacked = self.unpacked.saturating_add(len);
                self.within(self.unpacked <= MOST_IN_ALL, || format!("{at}: the archives in the mod unpack to more than {} GB", MOST_IN_ALL >> 30))?;
            }
            return self.archive(&at, |walk| {
                let bytes = whole().with_context(|| at.clone())?;
                if rpf {
                    return walk.rpf7(&bytes, &at, 0);
                }
                walk.package(bytes, &format!("{at}/"), depth + 1).with_context(|| at.clone())
            });
        }
        self.add(at, resource(head).unwrap_or(Kind::File(len)), whole)
    }

    /// The files of a zip: those an OpenIV package's `assembly.xml` names, or all of them when it has none.
    fn package(&mut self, bytes: Vec<u8>, under: &str, depth: usize) -> Result<()> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).context("reading the package as a zip")?;
        let mut files: Vec<(usize, String)> = Vec::new();
        match zip.index_for_name("assembly.xml") {
            Some(i) => {
                let xml = String::from_utf8(unpacked(&mut zip, i, MOST_XML).context("assembly.xml")?).context("assembly.xml is not text")?;
                for (source, target) in oiv_targets(&xml, |len| self.count_len(under.len() + len + " (content/)".len()))? {
                    let i = zip.index_for_name(&format!("content/{source}")).with_context(|| format!("assembly.xml names content/{source}, which the package does not have"))?;
                    files.push((i, format!("{under}{target} (content/{source})")));
                }
            }
            None => {
                for i in 0..zip.len() {
                    let f = zip.by_index_raw(i)?;
                    if !f.is_dir() {
                        let at = format!("{under}{}", f.name()?.replace('\\', "/"));
                        self.count(&at)?;
                        files.push((i, at));
                    }
                }
            }
        }
        for (i, at) in files {
            let len = zip.by_index_raw(i)?.size();
            let mut head = Vec::new();
            zip.by_index(i).map_err(anyhow::Error::from).and_then(|f| Ok(f.take(16).read_to_end(&mut head)?)).with_context(|| at.clone())?;
            self.file(at, len, &head, depth, || unpacked(&mut zip, i, MOST_UNPACKED))?;
        }
        Ok(())
    }

    /// Everything in a mod: an `.oiv` package, a zip, an archive or resource file, or a folder of them.
    fn all(&mut self, path: &Path) -> Result<()> {
        if !path.is_dir() {
            let bytes = std::fs::read(path).with_context(|| path.display().to_string())?;
            if bytes.starts_with(b"PK") {
                return self.package(bytes, "", 1);
            }
            let head = bytes[..bytes.len().min(16)].to_vec();
            return self.file(path.file_name().unwrap_or_default().to_string_lossy().into(), bytes.len() as u64, &head, 0, || Ok(bytes));
        }
        let mut stack = vec![path.to_path_buf()];
        while let Some(d) = stack.pop() {
            let mut entries: Vec<_> = std::fs::read_dir(&d).with_context(|| d.display().to_string())?.collect::<std::io::Result<_>>()?;
            entries.sort_by_key(|e| e.path());
            for e in entries {
                let p = e.path();
                if p.is_dir() {
                    // a link to a folder above it would never end
                    if !e.file_type()?.is_symlink() {
                        stack.push(p);
                    }
                    continue;
                }
                let rel = p.strip_prefix(path).unwrap().to_string_lossy().replace('\\', "/");
                self.count(&rel)?;
                let mut head = Vec::new();
                let f = std::fs::File::open(&p).with_context(|| p.display().to_string())?;
                let len = f.metadata()?.len();
                f.take(16).read_to_end(&mut head).with_context(|| p.display().to_string())?;
                self.file(rel, len, &head, 0, || std::fs::read(&p).with_context(|| p.display().to_string()))?;
            }
        }
        Ok(())
    }
}

/// How many packages can be in one another, and how many RPF7 archives.
const DEEPEST: usize = 4;
const DEEPEST_RPF: usize = 16;
/// The most a file unpacks to, all the archives inside a mod, and an `assembly.xml`.
const MOST_UNPACKED: u64 = 2 << 30;
const MOST_IN_ALL: u64 = 8 << 30;
const MOST_XML: u64 = 16 << 20;
/// The most files and folders of a mod, and bytes of their paths.
const MOST_FILES: usize = 1_000_000;
const MOST_PATHS: usize = 256 << 20;
/// The most archives left out that get a warning of their own.
const MOST_SAID: usize = 5;

/// How large a file is once inflated, by its header when it is a resource.
pub(crate) fn inflated(d: &[u8]) -> u64 {
    match resource(d) {
        Some(Kind::Resource { virt, phys, .. }) => virt.saturating_add(phys),
        _ => d.len() as u64,
    }
}

/// Whether a file's name is one of a zip we look inside. A package's file has its source after its path.
fn is_package(at: &str) -> bool {
    let at = at.to_ascii_lowercase();
    [".oiv", ".zip", ".oiv)", ".zip)"].iter().any(|e| at.ends_with(e))
}

/// File `i` of a zip, which can have `most` bytes. It is read to its end, where the zip's checksum is compared.
fn unpacked(zip: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>, i: usize, most: u64) -> Result<Vec<u8>> {
    let f = zip.by_index(i)?;
    let len = f.size();
    ensure!(len <= most, "it is larger than {} MB", most >> 20);
    let mut b = Vec::new();
    f.take(len + 1).read_to_end(&mut b)?;
    ensure!(b.len() as u64 == len, "it is not as long as the zip says");
    Ok(b)
}

/// Where an OpenIV package's `assembly.xml` puts each of its content files: (source in content/, target).
/// `count` gets the length of the two together before they are made, and can refuse them.
fn oiv_targets(xml: &str, mut count: impl FnMut(usize) -> Result<()>) -> Result<Vec<(String, String)>> {
    let doc = roxmltree::Document::parse(xml).context("reading assembly.xml")?;
    let mut out = Vec::new();
    for add in doc.descendants().filter(|n| n.has_tag_name("add")) {
        // inside <xml> or <text> it edits a file the game already has, and brings none of its own
        if add.ancestors().any(|n| n.has_tag_name("xml") || n.has_tag_name("text")) {
            continue;
        }
        let source = add.attribute("source").context("assembly.xml: an <add> without a source")?;
        // inside an <archive path="...">: the file goes into that archive (archives nest)
        let mut target = vec![add.text().unwrap_or("").trim()];
        for a in add.ancestors().filter(|n| n.has_tag_name("archive")) {
            ensure!(target.len() <= DEEPEST_RPF, "assembly.xml: more than {DEEPEST_RPF} archives in one another");
            target.push(a.attribute("path").unwrap_or(""));
        }
        count(source.len() + target.iter().map(|t| t.len()).sum::<usize>() + target.len() - 1)?;
        target.reverse();
        out.push((source.replace('\\', "/"), target.join("/")));
    }
    Ok(out)
}

/// Everything in a mod: an `.oiv` package, a zip, an archive or resource file, or a folder of them.
pub fn ls(path: &Path) -> Result<Vec<Item>> {
    let (items, left_out) = parts(path)?;
    for e in left_out.iter().take(MOST_SAID) {
        eprintln!("warning: an archive in the mod can't be read and is left out: {e:#}");
    }
    if left_out.len() > MOST_SAID {
        eprintln!("warning: {} more archives are left out", left_out.len() - MOST_SAID);
    }
    Ok(items)
}

/// Everything in a mod, and why each archive that is left out can't be read. When the rest of the mod has no
/// resource, the first of those is the error.
fn parts(path: &Path) -> Result<(Vec<Item>, Vec<anyhow::Error>)> {
    let (items, mut left_out) = walk(path)?;
    if !left_out.is_empty() && !items.iter().any(|i| matches!(i.kind, Kind::Resource { .. })) {
        return Err(left_out.swap_remove(0));
    }
    Ok((items, left_out))
}

/// Everything in a mod, and why each archive that is left out can't be read, whatever the rest of the mod has.
pub(crate) fn walk(path: &Path) -> Result<(Vec<Item>, Vec<anyhow::Error>)> {
    let mut walk = Walk::default();
    walk.all(path)?;
    Ok((walk.items, walk.left_out.into_iter().map(|l| l.1).collect()))
}

/// The files `want` of a mod that can be read, as `take` gives them, and None for each other one.
pub(crate) fn take_readable(path: &Path, want: &[String]) -> Result<Vec<Option<Vec<u8>>>> {
    let mut walk = Walk { want, got: vec![None; want.len()], lenient: true, ..Walk::default() };
    walk.all(path)?;
    Ok(walk.got)
}

/// The bytes of the files `want` of a mod, by the paths `ls` gives them. A resource comes with its `RSC7` header.
pub fn take(path: &Path, want: &[String]) -> Result<Vec<Vec<u8>>> {
    let mut walk = Walk { want, got: vec![None; want.len()], ..Walk::default() };
    walk.all(path)?;
    let mut left_out = walk.left_out;
    let mut out = Vec::new();
    for (b, w) in walk.got.into_iter().zip(want) {
        // a file of an archive that was left out: say why it was
        let archive = || left_out.iter().position(|(at, _)| w.strip_prefix(at.as_str()).is_some_and(|rest| rest.starts_with('/')));
        out.push(match b {
            Some(b) => b,
            None => match archive() {
                Some(i) => return Err(left_out.swap_remove(i).1),
                None => bail!("{} has no {w}", path.display()),
            },
        });
    }
    Ok(out)
}

/// `vicerpf gta5 ls`: one line (or JSON object) per file.
pub fn print_ls(path: &Path, json: bool) -> Result<()> {
    let items = ls(path)?;
    if items.is_empty() {
        bail!("{}: no files", path.display());
    }
    for it in items {
        if json {
            let v = match it.kind {
                Kind::File(n) => serde_json::json!({ "path": it.path, "kind": "file", "size": n }),
                Kind::Resource { version, virt, phys } => serde_json::json!({ "path": it.path, "kind": "resource", "version": version, "virtual": virt, "physical": phys }),
                Kind::Archive => serde_json::json!({ "path": it.path, "kind": "archive" }),
            };
            println!("{v}");
        } else {
            match it.kind {
                Kind::File(n) => println!("{}  file, {n} bytes", it.path),
                Kind::Resource { version, virt, phys } => println!("{}  resource version {version}, virtual {virt} bytes, physical {phys} bytes", it.path),
                Kind::Archive => println!("{}  {}", it.path, if is_package(&it.path) { "package" } else { "RPF7 archive" }),
            }
        }
    }
    Ok(())
}

/// GTA V's handling fields that GTA VI has too: (GTA V's field, the record of the car's handling that holds it,
/// the path of the field in it, GTA V's unit to GTA VI's). A record is named by its type's hash, a field by its
/// name's. A scale is only here when the cars both games name bear it out (2026-12-21, 83 to 89 of them).
const HANDLING: &[(&str, &str, &str, f64)] = &[
    ("fMass", "_0xB4E0F8B0", "_0x23762435", 1.0),
    ("vecInertiaMultiplier", "_0xB4E0F8B0", "_0x95D1533A", 1.0),
    // the share of the drive the front wheels get: 0 on a banshee, 1 on a blista2 in both
    ("fDriveBiasFront", "_0xEDF48412", "_0xBD115D49", 1.0),
    ("fSteeringLock", "_0xEDF48412", "_0xD9CD734B", std::f64::consts::PI / 180.0),
    ("fBrakeForce", "_0xEDF48412", "_0xE490391B", 1.0),
    ("fBrakeBiasFront", "_0xEDF48412", "_0x14552442", 1.0),
    ("fHandBrakeForce", "_0xEDF48412", "_0x4317F291", 1.0),
    ("fTractionBiasFront", "_0xEDF48412", "_0x26689441", 1.0),
    ("fLowSpeedTractionLossMult", "_0xEDF48412", "_0xC2D58F77", 1.0),
    // GTA V's cars reach about 1.32 times this in km/h; GTA VI's reach 0.9 of its value, in m/s
    ("fInitialDriveMaxFlatVel", "_0x6FDD2F18", "_0xB52D7A76", 1.32 / 3.6 / 0.9),
    // one record per axle, both set
    ("fSuspensionUpperLimit", "_0xC746F5ED", "_0xA7494918/Item/_0xF1CA7F6C", 1.0),
    ("fSuspensionLowerLimit", "_0xC746F5ED", "_0xA7494918/Item/_0x4E8CB375", 1.0),
    ("fSuspensionRaise", "_0xC746F5ED", "_0xA7494918/Item/_0x72D22009", 1.0),
];

/// Fields GTA VI has by the same name but that can't be carried over yet, and why.
const HANDLING_NOT_YET: &[(&str, &str)] = &[
    ("vecCentreOfMassOffset", "GTA VI measures it from another point (about 0.16 m higher on cars both games have)"),
    ("fInitialDragCoeff", "its unit in GTA VI isn't settled"),
    ("fSuspensionCompDamp", "its unit in GTA VI isn't settled"),
    ("fSuspensionReboundDamp", "its unit in GTA VI isn't settled"),
    ("fAntiRollBarForce", "nearly every GTA VI car has 0 there"),
    ("fOilVolume", "GTA VI has it, but it isn't carried over yet"),
];

/// What `handling` made: the patch, the fields in it, and the fields left out with why.
pub struct Handling {
    pub car: String,
    /// one change for each of `done`, in its order
    pub patch: serde_json::Value,
    pub done: Vec<(String, String)>,
    /// the record each of `done` goes in
    pub records: Vec<&'static str>,
    pub left: Vec<(String, &'static str)>,
}

/// A car of a GTA V `handling.meta` as a patch of GTA VI's `vehiclehandling.zmt` that gives its values to the
/// GTA VI car `to`. Only fields in `HANDLING` are carried over; every other one is listed, never guessed.
pub fn handling(meta: &str, car: Option<&str>, to: &str) -> Result<Handling> {
    ensure!(!to.is_empty() && to.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'), "{to:?} is not a car's handling name");
    let doc = roxmltree::Document::parse(meta.trim_start_matches('\u{feff}')).context("reading the handling.meta")?;
    let name = |n: &roxmltree::Node| crate::handling::text(n, "handlingName");
    let cars: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("Item") && n.attribute("type") == Some("CHandlingData")).collect();
    let names = || cars.iter().map(&name).collect::<Vec<_>>().join(", ");
    ensure!(!cars.is_empty(), "no CHandlingData item in it: not a GTA V handling.meta");
    let item = match car {
        Some(c) => cars.iter().find(|n| name(n).eq_ignore_ascii_case(c)).with_context(|| format!("no car {c} in it; it has {}", names()))?,
        None if cars.len() == 1 => &cars[0],
        None => bail!("it has {} cars: name one with --car ({})", cars.len(), names()),
    };
    let (set, left) = values(item).with_context(|| name(item))?;
    ensure!(!set.is_empty(), "{} has no field GTA VI has too", name(item));
    let ops: Vec<_> = set.iter().map(|v| serde_json::json!({ "xpath": format!("//Item[_0x93DB5464='{to}']/_0x41C8DEC7/Item[@type='{}']/{}", v.record, v.path), "set": v.value })).collect();
    let records = set.iter().map(|v| v.record).collect();
    let done = set.into_iter().map(|v| (v.field.to_string(), v.value)).collect();
    Ok(Handling { car: name(item), patch: serde_json::json!({ "patches": ops }), done, records, left })
}

/// One field of a GTA V car in GTA VI's unit, and where GTA VI keeps it.
pub(crate) struct Value {
    pub field: &'static str,
    pub record: &'static str,
    pub path: &'static str,
    pub value: String,
}

/// What a `CHandlingData` item gives a GTA VI car, and the fields left out with why.
pub(crate) fn values(item: &roxmltree::Node) -> Result<(Vec<Value>, Vec<(String, &'static str)>)> {
    let (mut set, mut left) = (Vec::new(), Vec::new());
    for f in item.children().filter(|n| n.is_element()) {
        let name = f.tag_name().name();
        let Some(&(field, record, path, scale)) = HANDLING.iter().find(|h| h.0 == name) else {
            if !matches!(name, "handlingName" | "SubHandlingData") {
                left.push((name.to_string(), HANDLING_NOT_YET.iter().find(|h| h.0 == name).map_or("no GTA VI field known for it", |h| h.1)));
            }
            continue;
        };
        let num = |a: &str| -> Result<f64> {
            let t = f.attribute(a).with_context(|| format!("{field}: no {a}"))?;
            let v = t.trim().parse::<f64>().ok().filter(|v| v.is_finite()).with_context(|| format!("{field}: {t:?} is not a number"))?;
            // the game keeps an f32: 1e39 is a number, but there it would be infinite
            let v = v * scale;
            ensure!((v as f32).is_finite(), "{field}: {t:?} is too large");
            ensure!(field != "fMass" || v as f32 > 0.0, "{field}: {t:?} is not a mass, it has to be more than 0");
            Ok(v)
        };
        let show = |v: f64| format!("{}", v as f32);
        let value = if field.starts_with("vec") {
            // GTA VI's fourth number is the first again, on every car
            let (x, y, z) = (show(num("x")?), show(num("y")?), show(num("z")?));
            format!("{x}, {y}, {z}, {x}")
        } else {
            show(num("value")?)
        };
        set.push(Value { field, record, path, value });
    }
    Ok((set, left))
}

/// A handling.meta's text. UTF-16 is refused with what to do about it; a stray byte of another encoding is not.
pub(crate) fn meta_text(meta: &Path) -> Result<String> {
    text_of(&std::fs::read(meta).with_context(|| meta.display().to_string())?, meta)
}

/// The same for the bytes `b` of the file `meta`.
pub(crate) fn text_of(b: &[u8], meta: &Path) -> Result<String> {
    if b.starts_with(b"\xFF\xFE") || b.starts_with(b"\xFE\xFF") || b.contains(&0) {
        return crate::unconvert::utf8(b, meta);
    }
    Ok(String::from_utf8_lossy(b).into_owned())
}

/// `vicerpf gta5 handling` with `--to`: writes one car's patch into the mod folder `out`, and says what was left out.
pub fn print_handling(meta: &Path, car: Option<&str>, to: &str, out: &Path, json: bool) -> Result<()> {
    let h = handling(&meta_text(meta)?, car, to).with_context(|| meta.display().to_string())?;
    let file = out.join("data.rpf").join("data").join("vehiclehandling.zmt.patch.json");
    ensure!(!file.exists(), "{} is there already: give another folder", file.display());
    crate::put_new(&file, serde_json::to_string_pretty(&h.patch)?.as_bytes(), false)?;
    if json {
        println!("{}", serde_json::json!({ "file": crate::shown(&file), "from": h.car, "to": to, "set": h.done.iter().map(|(f, v)| serde_json::json!({ "field": f, "value": v })).collect::<Vec<_>>(), "left_out": h.left.iter().map(|(f, why)| serde_json::json!({ "field": f, "why": why })).collect::<Vec<_>>() }));
        return Ok(());
    }
    println!("{}: {}'s handling for GTA VI's {to}, {} fields", file.display(), h.car, h.done.len());
    println!("a GTA VI car that uses {to}'s values changes too, --game names them");
    for (f, v) in &h.done {
        println!("  {f} = {v}");
    }
    println!("left out, {} fields:", h.left.len());
    for (f, why) in &h.left {
        println!("  {f}: {why}");
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// An unencrypted RPF7 archive of `files` (path in its root folder, contents, resource flags if a
    /// resource), laid out as GTA V's: header, entries, names, then each file at a 512-byte block.
    pub(crate) fn archive(files: &[(&str, &[u8], Option<(u32, u32)>)]) -> Vec<u8> {
        let mut names = vec![0u8]; // the root folder's name: ""
        let mut entries = vec![[0u32.to_le_bytes(), 0x7FFF_FF00u32.to_le_bytes(), 1u32.to_le_bytes(), (files.len() as u32).to_le_bytes()].concat()];
        let head = 16 + 16 * (files.len() + 1);
        let mut name_offs = Vec::new();
        for (p, _, _) in files {
            name_offs.push(names.len());
            names.extend(p.as_bytes());
            names.push(0);
        }
        names.resize(names.len().next_multiple_of(16), 0);
        let mut data = vec![0u8; (head + names.len()).next_multiple_of(512)];
        for (k, (_, b, rsc)) in files.iter().enumerate() {
            let off = data.len() / 512;
            data.extend(*b);
            data.resize(data.len().next_multiple_of(512), 0);
            let mut w = name_offs[k] as u64 | (off as u64) << 40;
            let tail = match rsc {
                Some((sys, gfx)) => {
                    w |= (b.len() as u64) << 16 | 1 << 63;
                    [sys.to_le_bytes(), gfx.to_le_bytes()].concat()
                }
                None => [(b.len() as u32).to_le_bytes(), 0u32.to_le_bytes()].concat(),
            };
            entries.push([w.to_le_bytes().to_vec(), tail].concat());
        }
        let mut d = [RPF7.to_le_bytes(), ((files.len() + 1) as u32).to_le_bytes(), (names.len() as u32).to_le_bytes(), OPEN.to_le_bytes()].concat();
        d.extend(entries.concat());
        d.extend(&names);
        d.extend(&data[d.len()..]);
        d
    }

    /// Sizes from flags: with a base page of 0x2000 (shift 4), bit 27 counts one page, the field at bit 17
    /// pages of 16 and the field at bit 11 pages of 32.
    #[test]
    fn flags_give_sizes() {
        assert_eq!(flags_size(4 | 1 << 27), 0x2000);
        assert_eq!(flags_size(4 | 1 << 17), 0x2_0000);
        assert_eq!(flags_size(4 | 1 << 17 | 1 << 11), 0x2_0000 + 0x4_0000);
        assert_eq!(flags_version(0x2000_0000, 0x1000_0000), 0x21);
    }

    /// The paths of an assembly.xml are counted by their length, each before it is made.
    #[test]
    fn the_paths_of_an_assembly_are_counted_first() {
        let xml = r#"<package><content><archive path="a/b.rpf"><archive path="c.rpf"><add source="x\y.ydr"> d/y.ydr </add></archive><add source="z"/></archive><add source="w">w</add></content></package>"#;
        let mut lens = Vec::new();
        let made = oiv_targets(xml, |n| {
            lens.push(n);
            Ok(())
        });
        let made = made.unwrap();
        assert_eq!(made, [("x/y.ydr", "a/b.rpf/c.rpf/d/y.ydr"), ("z", "a/b.rpf/"), ("w", "w")].map(|(s, t)| (s.to_string(), t.to_string())));
        assert_eq!(lens, made.iter().map(|(s, t)| s.len() + t.len()).collect::<Vec<_>>());
        // the first one over the limit is the last one looked at
        let mut asked = 0;
        let error = oiv_targets(xml, |_| {
            asked += 1;
            ensure!(asked < 2, "too long");
            Ok(())
        });
        assert_eq!((error.unwrap_err().to_string().as_str(), asked), ("too long", 2));

        // a package is held to the limit of a whole mod, before it is known that the file is not there
        let long = format!("<package><content><archive path=\"{}\">{}</archive></content></package>", "a".repeat(1 << 20), r#"<add source="b"/>"#.repeat(300));
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("assembly.xml", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(long.as_bytes()).unwrap();
        let dir = std::env::temp_dir().join(format!("vicerpf-gta5-long-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("long.oiv");
        std::fs::write(&p, zip.finish().unwrap().into_inner()).unwrap();
        let error = format!("{:#}", ls(&p).unwrap_err());
        assert!(error.contains("their paths are longer than 256 MB"), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An .oiv package whose assembly.xml puts a dlc.rpf (with a plain file, a resource and an archive inside
    /// it) and a loose resource: each file is listed with what it is, at its target.
    #[test]
    fn a_package_lists_its_files() {
        let mut rsc = [RSC7.to_le_bytes(), 162u32.to_le_bytes(), (4u32 | 1 << 17).to_le_bytes(), (4u32 | 2 << 17).to_le_bytes()].concat();
        rsc.extend([0x55; 32]);
        let inner = archive(&[("handling.meta", b"<CHandlingDataMgr/>", None)]);
        let dlc = archive(&[("content.xml", b"<x/>", None), ("car.yft", &rsc[16..], Some((0x1000_0004 | 1 << 17, 0x2000_0004 | 2 << 17))), ("x64.rpf", &inner, None)]);
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("assembly.xml", opts).unwrap();
        zip.write_all(br#"<package version="2.2"><content><archive path="update/x64/dlcpacks/mycar" createIfNotExist="True" type="RPF7"><add source="dlc.rpf">dlc.rpf</add></archive><add source="lods\car_lod.ydr">mods/car_lod.ydr</add><archive path="update/update.rpf" type="RPF7"><xml path="common/data/dlclist.xml"><add append="Last" xpath="/SMandatoryPacksData/Paths"><Item>dlcpacks:/mycar/</Item></add></xml></archive></content></package>"#).unwrap();
        zip.start_file("content/dlc.rpf", opts).unwrap();
        zip.write_all(&dlc).unwrap();
        zip.start_file("content/lods/car_lod.ydr", opts).unwrap();
        zip.write_all(&rsc).unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        let dir = std::env::temp_dir().join(format!("vicerpf-gta5-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("mycar.oiv");
        std::fs::write(&p, bytes).unwrap();
        let items = ls(&p).unwrap();
        let at = "update/x64/dlcpacks/mycar/dlc.rpf (content/dlc.rpf)";
        assert_eq!(items, vec![
            Item { path: at.into(), kind: Kind::Archive },
            Item { path: format!("{at}/content.xml"), kind: Kind::File(4) },
            Item { path: format!("{at}/car.yft"), kind: Kind::Resource { version: 0x12, virt: 0x2_0000, phys: 0x4_0000 } },
            Item { path: format!("{at}/x64.rpf"), kind: Kind::Archive },
            Item { path: format!("{at}/x64.rpf/handling.meta"), kind: Kind::File(19) },
            Item { path: "mods/car_lod.ydr (content/lods/car_lod.ydr)".into(), kind: Kind::Resource { version: 162, virt: 0x2_0000, phys: 0x4_0000 } },
        ]);
        // the files themselves, by those paths. A resource of an archive gets the header it has as a loose file
        let car = [RSC7, 0x12, 0x1000_0004 | 1 << 17, 0x2000_0004 | 2 << 17].map(u32::to_le_bytes).concat();
        let want = [items[4].path.clone(), items[2].path.clone(), items[5].path.clone()];
        let files = vec![b"<CHandlingDataMgr/>".to_vec(), [&car[..], &[0x55; 16]].concat(), rsc.clone()];
        assert_eq!(take(&p, &want).unwrap(), files);
        assert!(format!("{:#}", take(&p, &["nothing.yft".into()]).unwrap_err()).ends_with("mycar.oiv has no nothing.yft"));
        // the same package inside a downloaded zip, beside a file of its own
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("read me.txt", opts).unwrap();
        zip.write_all(b"hello").unwrap();
        zip.start_file("for OpenIV/mycar.oiv", opts).unwrap();
        zip.write_all(&std::fs::read(&p).unwrap()).unwrap();
        let p = dir.join("download.zip");
        std::fs::write(&p, zip.finish().unwrap().into_inner()).unwrap();
        let inside = |path: &str| format!("for OpenIV/mycar.oiv/{path}");
        let mut all = vec![Item { path: "read me.txt".into(), kind: Kind::File(5) }, Item { path: "for OpenIV/mycar.oiv".into(), kind: Kind::Archive }];
        all.extend(items.into_iter().map(|i| Item { path: inside(&i.path), kind: i.kind }));
        assert_eq!(ls(&p).unwrap(), all);
        assert_eq!(take(&p, &want.map(|w| inside(&w))).unwrap(), files);
        // an encrypted archive is named, not misread
        let mut enc = dlc.clone();
        enc[12..16].copy_from_slice(&0x0FFF_FFF9u32.to_le_bytes());
        assert!(format!("{:#}", Walk::default().rpf7(&enc, "dlc.rpf", 0).unwrap_err()).contains("encrypted RPF7"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file that a download damaged is an error, not a file with wrong bytes.
    #[test]
    fn a_damaged_zip_is_an_error() {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("a.txt", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        zip.write_all(&[b'x'; 100]).unwrap();
        let good = zip.finish().unwrap().into_inner();
        let mut bad = good.clone();
        let at = bad.windows(100).position(|w| w == [b'x'; 100]).unwrap();
        bad[at + 50] = b'y';
        let p = std::env::temp_dir().join(format!("vicerpf-damaged-{}.zip", std::process::id()));
        let read = |b: &[u8]| {
            std::fs::write(&p, b).unwrap();
            take(&p, &["a.txt".into()])
        };
        assert_eq!(read(&good).unwrap(), [vec![b'x'; 100]]);
        assert!(format!("{:#}", read(&bad).unwrap_err()).starts_with("a.txt: "));
        let _ = std::fs::remove_file(&p);
    }

    /// An archive that can't be read is left out, and the rest of the mod is read.
    #[test]
    fn one_bad_archive_does_not_stop_a_mod() {
        let car = archive(&[("car.yft", &[0x55; 16], Some((0x1000_0004 | 1 << 17, 0x2000_0004 | 2 << 17)))]);
        let mut locked = car.clone();
        locked[12..16].copy_from_slice(&0x0FFF_FFF9u32.to_le_bytes());
        let short = &car[..20];
        let dlc = archive(&[("a.rpf", &locked, None), ("b.rpf", &car, None), ("c.txt", b"hello", None)]);
        let dir = std::env::temp_dir().join(format!("vicerpf-onebad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, bytes) in [("1.rpf", &locked[..]), ("2.rpf", short), ("3.oiv", b"PK, but no zip"), ("4.rpf", &dlc)] {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
        let (items, left_out) = parts(&dir).unwrap();
        let paths: Vec<_> = items.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(paths, ["1.rpf", "2.rpf", "3.oiv", "4.rpf", "4.rpf/a.rpf", "4.rpf/b.rpf", "4.rpf/b.rpf/car.yft", "4.rpf/c.txt"]);
        let said: Vec<_> = left_out.iter().map(|e| format!("{e:#}")).collect();
        assert_eq!(said.len(), 4, "{said:?}");
        for (s, start) in said.iter().zip(["1.rpf: an encrypted RPF7", "2.rpf: its table is cut short", "3.oiv: reading the package", "4.rpf/a.rpf: an encrypted RPF7"]) {
            assert!(s.starts_with(start), "{s}");
        }
        assert_eq!(take(&dir, &["4.rpf/c.txt".into()]).unwrap(), [b"hello"]);
        // of two archives with one path, the good one gives the file: the first breaks after its c.txt, at a name past its table
        let mut broken = archive(&[("c.txt", b"wrong", None), ("d.txt", b"gone", None)]);
        broken[16 + 2 * 16..][..2].copy_from_slice(&[0xFF; 2]);
        let twice = archive(&[("a.rpf", &broken, None), ("a.rpf", &dlc, None)]);
        std::fs::write(dir.join("5.rpf"), twice).unwrap();
        assert_eq!(take(&dir, &["5.rpf/a.rpf/c.txt".into()]).unwrap(), [b"hello"]);
        assert!(take(&dir, &["1.rpf/car.yft".into()]).unwrap_err().to_string().starts_with("1.rpf: an encrypted RPF7"));
        assert!(take(&dir, &["1.rpf.txt".into()]).unwrap_err().to_string().ends_with("has no 1.rpf.txt"));
        // with nothing else to convert, why it can't be read is the error
        assert!(parts(&dir.join("1.rpf")).unwrap_err().to_string().contains("encrypted RPF7"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn archives_in_one_another_have_an_end() {
        let mut d = archive(&[("a.txt", b"x", None)]);
        for _ in 1..DEEPEST_RPF {
            d = archive(&[("a.rpf", &d, None)]);
        }
        let mut walk = Walk::default();
        walk.rpf7(&d, "mod", 0).unwrap();
        assert_eq!(walk.items.len(), DEEPEST_RPF);
        d = archive(&[("a.rpf", &d, None)]);
        assert!(Walk::default().rpf7(&d, "mod", 0).unwrap_err().to_string().ends_with("more than 16 archives in one another"));
        // 32 names for one archive in each of 5: 33 million files
        let names: Vec<String> = (0..32).map(|i| format!("{i}.rpf")).collect();
        let mut d = archive(&[("a.txt", b"x", None)]);
        for _ in 0..5 {
            let files: Vec<(&str, &[u8], Option<(u32, u32)>)> = names.iter().enumerate().map(|(i, n)| (n.as_str(), if i == 0 { &d[..] } else { &[] }, None)).collect();
            let mut all = archive(&files);
            // each entry gets the place and size of the first
            for i in 2..=32 {
                all.copy_within(16 + 16 + 2..16 + 16 + 12, 16 + 16 * i + 2);
            }
            d = all;
        }
        assert!(Walk::default().rpf7(&d, "mod", 0).unwrap_err().to_string().starts_with("the mod has more than 1000000 files and folders"));
        // a limit ends the whole mod, it is not one archive that is left out
        let dir = std::env::temp_dir().join(format!("vicerpf-toomany-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("1.rpf"), &d).unwrap();
        std::fs::write(dir.join("2.rpf"), archive(&[("a.txt", b"x", None)])).unwrap();
        assert!(parts(&dir).unwrap_err().to_string().starts_with("the mod has more than 1000000 files and folders"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_cars_handling_becomes_a_patch() {
        let car = |name: &str| format!("<Item type=\"CHandlingData\"><handlingName>{name}</handlingName><fMass value=\"1200.000\" /><vecInertiaMultiplier x=\"1.0\" y=\"1.4\" z=\"1.2\" /><fSteeringLock value=\"40.0\" /><fInitialDragCoeff value=\"10.5\" /><fTractionCurveMax value=\"2.5\" /><SubHandlingData><Item type=\"NULL\" /></SubHandlingData></Item>");
        let one = format!("\u{feff}<?xml version=\"1.0\"?><CHandlingDataMgr><HandlingData>{}</HandlingData></CHandlingDataMgr>", car("MYCAR"));
        let h = handling(&one, None, "banshee").unwrap();
        assert_eq!(h.car, "MYCAR");
        let want = [("fMass", "1200"), ("vecInertiaMultiplier", "1, 1.4, 1.2, 1"), ("fSteeringLock", "0.6981317")];
        assert_eq!(h.done.iter().map(|(f, v)| (f.as_str(), v.as_str())).collect::<Vec<_>>(), want);
        assert_eq!(h.left.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["fInitialDragCoeff", "fTractionCurveMax"]);
        assert_eq!(h.patch["patches"][0]["xpath"], "//Item[_0x93DB5464='banshee']/_0x41C8DEC7/Item[@type='_0xB4E0F8B0']/_0x23762435");
        // two cars: one has to be named
        let two = format!("<a>{}{}</a>", car("A1"), car("B2"));
        assert!(handling(&two, None, "banshee").err().unwrap().to_string().contains("A1, B2"));
        assert_eq!(handling(&two, Some("b2"), "banshee").unwrap().car, "B2");
        assert!(handling(&two, Some("c3"), "banshee").is_err());
        assert!(handling(&one, None, "x' or '1").is_err());
        assert!(handling("<a/>", None, "banshee").is_err());
    }

    #[test]
    fn handling_numbers_the_game_cannot_hold_are_an_error() {
        let car = |fields: &str| format!("<a><Item type=\"CHandlingData\"><handlingName>MYCAR</handlingName>{fields}</Item></a>");
        let err = |fields: &str| format!("{:#}", handling(&car(fields), None, "banshee").err().expect(fields));
        // a number as f64, but not as the f32 the game keeps
        assert_eq!(err("<fBrakeForce value=\"1e39\" />"), "MYCAR: fBrakeForce: \"1e39\" is too large");
        assert_eq!(err("<vecInertiaMultiplier x=\"1\" y=\"-1e39\" z=\"1\" />"), "MYCAR: vecInertiaMultiplier: \"-1e39\" is too large");
        // it is the value in GTA VI's unit that counts
        assert!(handling(&car("<fInitialDriveMaxFlatVel value=\"4e38\" />"), None, "banshee").is_ok());
        for m in ["0", "-1200", "1e-60"] {
            assert_eq!(err(&format!("<fMass value=\"{m}\" />")), format!("MYCAR: fMass: \"{m}\" is not a mass, it has to be more than 0"));
        }
        assert!(handling(&car("<fSuspensionRaise value=\"-0.1\" />"), None, "banshee").is_ok());
    }

    #[test]
    fn a_handling_name_with_a_comment_in_it_is_whole() {
        let m = "<a><Item type=\"CHandlingData\"><handlingName>MY<!-- x -->CAR</handlingName><fMass value=\"1\" /></Item></a>";
        assert_eq!(handling(m, Some("mycar"), "banshee").unwrap().car, "MYCAR");
    }

    #[test]
    fn a_handling_meta_in_utf16_says_how_to_save_it() {
        let f = std::env::temp_dir().join(format!("vicerpf-handling-utf16-{}.meta", std::process::id()));
        let read = |b: &[u8]| {
            std::fs::write(&f, b).unwrap();
            meta_text(&f).map_err(|e| format!("{e:#}"))
        };
        let wide: Vec<u8> = "<a/>".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let want = Err(format!("{} is UTF-16 (Unicode): save it as UTF-8", f.display()));
        assert_eq!(read(&[b"\xFF\xFE", &wide[..]].concat()), want);
        assert_eq!(read(&wide), want);
        // a comment in an old encoding doesn't stop the file
        assert_eq!(read(b"<!-- \xE9 -->"), Ok("<!-- \u{fffd} -->".to_string()));
        let _ = std::fs::remove_file(&f);
    }
}
