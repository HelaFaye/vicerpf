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
const RSC7: u32 = 0x3743_5352;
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

fn u32_at(d: &[u8], o: usize) -> Result<u32> {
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

/// The files of an RPF7 archive `d`, under `at`, the archives inside it read too.
pub fn rpf7(d: &[u8], at: &str, out: &mut Vec<Item>) -> Result<()> {
    ensure!(u32_at(d, 0)? == RPF7, "{at}: not an RPF7 archive");
    let (count, names_len, enc) = (u32_at(d, 4)? as usize, u32_at(d, 8)? as usize, u32_at(d, 12)?);
    // shortcut: AES and NG archives need keys from the player's own GTA5.exe; mods are mostly unencrypted (OPEN)
    ensure!(enc == OPEN || enc == 0, "{at}: an encrypted RPF7 archive (0x{enc:08X}), not read yet");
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
            if u32_at(e, 4)? == 0x7FFF_FF00 {
                todo.push((k, format!("{path}/")));
                continue;
            }
            let (stored, off) = ((w >> 16 & 0xFF_FFFF) as usize, (w >> 40 & 0x7F_FFFF) as usize * 512);
            let full = format!("{at}/{path}");
            if w >> 63 == 1 {
                let (sys, gfx) = (u32_at(e, 8)?, u32_at(e, 12)?);
                out.push(Item { path: full, kind: Kind::Resource { version: flags_version(sys, gfx), virt: flags_size(sys), phys: flags_size(gfx) } });
                continue;
            }
            let size = u32_at(e, 8)? as usize;
            let encrypted = u32_at(e, 12)? != 0;
            if path.to_ascii_lowercase().ends_with(".rpf") && stored == 0 && !encrypted {
                out.push(Item { path: full.clone(), kind: Kind::Archive });
                ensure!(off > 0, "{full}: starts inside its own table");
                let inner = d.get(off..off + size).with_context(|| format!("{full}: past the archive's end"))?;
                rpf7(inner, &full, out)?;
            } else {
                out.push(Item { path: full, kind: Kind::File(size as u64) });
            }
        }
    }
    Ok(())
}

/// The files of one file of a mod (`bytes`, named `at`): an archive's, a resource's kind, else its size.
fn file(bytes: &[u8], at: &str, out: &mut Vec<Item>) -> Result<()> {
    if bytes.len() >= 4 && u32_at(bytes, 0)? == RPF7 {
        out.push(Item { path: at.into(), kind: Kind::Archive });
        return rpf7(bytes, at, out);
    }
    out.push(Item { path: at.into(), kind: resource(bytes).unwrap_or(Kind::File(bytes.len() as u64)) });
    Ok(())
}

/// Where an OpenIV package's `assembly.xml` puts each of its content files: (source in content/, target).
pub fn oiv_targets(xml: &str) -> Result<Vec<(String, String)>> {
    let doc = roxmltree::Document::parse(xml).context("reading assembly.xml")?;
    let mut out = Vec::new();
    for add in doc.descendants().filter(|n| n.has_tag_name("add")) {
        let source = add.attribute("source").context("assembly.xml: an <add> without a source")?;
        // inside an <archive path="...">: the file goes into that archive (archives nest)
        let mut target = add.text().unwrap_or("").trim().to_string();
        for a in add.ancestors().filter(|n| n.has_tag_name("archive")) {
            target = format!("{}/{target}", a.attribute("path").unwrap_or(""));
        }
        out.push((source.to_string(), target));
    }
    Ok(out)
}

/// Everything in a mod: an `.oiv` package, an archive or resource file, or a folder of them.
pub fn ls(path: &Path) -> Result<Vec<Item>> {
    let mut out = Vec::new();
    if path.is_dir() {
        let mut stack = vec![path.to_path_buf()];
        while let Some(d) = stack.pop() {
            let mut entries: Vec<_> = std::fs::read_dir(&d).with_context(|| d.display().to_string())?.collect::<std::io::Result<_>>()?;
            entries.sort_by_key(|e| e.path());
            for e in entries {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    let rel = p.strip_prefix(path).unwrap().to_string_lossy().replace('\\', "/");
                    file(&std::fs::read(&p).with_context(|| p.display().to_string())?, &rel, &mut out)?;
                }
            }
        }
        return Ok(out);
    }
    let bytes = std::fs::read(path).with_context(|| path.display().to_string())?;
    if !bytes.starts_with(b"PK") {
        file(&bytes, &path.file_name().unwrap_or_default().to_string_lossy(), &mut out)?;
        return Ok(out);
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).context("reading the package as a zip")?;
    let mut xml = String::new();
    zip.by_name("assembly.xml").context("an .oiv package without assembly.xml")?.read_to_string(&mut xml)?;
    for (source, target) in oiv_targets(&xml)? {
        let mut f = zip.by_name(&format!("content/{source}")).with_context(|| format!("assembly.xml names content/{source}, which the package does not have"))?;
        let mut b = Vec::new();
        f.read_to_end(&mut b)?;
        file(&b, &format!("{target} (content/{source})"), &mut out)?;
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
                Kind::Archive => println!("{}  RPF7 archive", it.path),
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
    pub patch: serde_json::Value,
    pub done: Vec<(String, String)>,
    pub left: Vec<(String, &'static str)>,
}

/// A car of a GTA V `handling.meta` as a patch of GTA VI's `vehiclehandling.zmt` that gives its values to the
/// GTA VI car `to`. Only fields in `HANDLING` are carried over; every other one is listed, never guessed.
pub fn handling(meta: &str, car: Option<&str>, to: &str) -> Result<Handling> {
    ensure!(!to.is_empty() && to.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'), "{to:?} is not a car's handling name");
    let doc = roxmltree::Document::parse(meta.trim_start_matches('\u{feff}')).context("reading the handling.meta")?;
    let name = |n: &roxmltree::Node| n.children().find(|c| c.has_tag_name("handlingName")).and_then(|c| c.text()).unwrap_or("").trim().to_string();
    let cars: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("Item") && n.attribute("type") == Some("CHandlingData")).collect();
    let names = || cars.iter().map(&name).collect::<Vec<_>>().join(", ");
    ensure!(!cars.is_empty(), "no CHandlingData item in it: not a GTA V handling.meta");
    let item = match car {
        Some(c) => cars.iter().find(|n| name(n).eq_ignore_ascii_case(c)).with_context(|| format!("no car {c} in it; it has {}", names()))?,
        None if cars.len() == 1 => &cars[0],
        None => bail!("it has {} cars: name one with --car ({})", cars.len(), names()),
    };
    let (mut ops, mut done, mut left) = (Vec::new(), Vec::new(), Vec::new());
    for f in item.children().filter(|n| n.is_element()) {
        let field = f.tag_name().name();
        let Some(&(_, record, path, scale)) = HANDLING.iter().find(|h| h.0 == field) else {
            if !matches!(field, "handlingName" | "SubHandlingData") {
                left.push((field.to_string(), HANDLING_NOT_YET.iter().find(|h| h.0 == field).map_or("no GTA VI field known for it", |h| h.1)));
            }
            continue;
        };
        let num = |a: &str| -> Result<f64> {
            let t = f.attribute(a).with_context(|| format!("{field}: no {a}"))?;
            let v = t.trim().parse::<f64>().ok().filter(|v| v.is_finite()).with_context(|| format!("{field}: {t:?} is not a number"))?;
            Ok(v * scale)
        };
        let show = |v: f64| format!("{}", v as f32);
        let value = if field.starts_with("vec") {
            // GTA VI's fourth number is the first again, on every car
            let (x, y, z) = (show(num("x")?), show(num("y")?), show(num("z")?));
            format!("{x}, {y}, {z}, {x}")
        } else {
            show(num("value")?)
        };
        ops.push(serde_json::json!({ "xpath": format!("//Item[_0x93DB5464='{to}']/_0x41C8DEC7/Item[@type='{record}']/{path}"), "set": value }));
        done.push((field.to_string(), value));
    }
    ensure!(!ops.is_empty(), "{} has no field GTA VI has too", name(item));
    Ok(Handling { car: name(item), patch: serde_json::json!({ "patches": ops }), done, left })
}

/// `vicerpf gta5 handling`: writes the patch into the mod folder `out`, and says what was left out.
pub fn print_handling(meta: &Path, car: Option<&str>, to: &str, out: &Path, json: bool) -> Result<()> {
    let bytes = std::fs::read(meta).with_context(|| meta.display().to_string())?;
    let h = handling(&String::from_utf8_lossy(&bytes), car, to).with_context(|| meta.display().to_string())?;
    let file = out.join("data.rpf").join("data").join("vehiclehandling.zmt.patch.json");
    ensure!(!file.exists(), "{} is there already: give another folder", file.display());
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, serde_json::to_string_pretty(&h.patch)?).with_context(|| file.display().to_string())?;
    if json {
        println!("{}", serde_json::json!({ "file": file, "from": h.car, "to": to, "set": h.done.iter().map(|(f, v)| serde_json::json!({ "field": f, "value": v })).collect::<Vec<_>>(), "left_out": h.left.iter().map(|(f, why)| serde_json::json!({ "field": f, "why": why })).collect::<Vec<_>>() }));
        return Ok(());
    }
    println!("{}: {}'s handling for GTA VI's {to}, {} fields", file.display(), h.car, h.done.len());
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
mod tests {
    use super::*;
    use std::io::Write;

    /// An unencrypted RPF7 archive of `files` (path in its root folder, contents, resource flags if a
    /// resource), laid out as GTA V's: header, entries, names, then each file at a 512-byte block.
    fn archive(files: &[(&str, &[u8], Option<(u32, u32)>)]) -> Vec<u8> {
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
        zip.write_all(br#"<package version="2.2"><content><archive path="update/x64/dlcpacks/mycar" createIfNotExist="True" type="RPF7"><add source="dlc.rpf">dlc.rpf</add></archive><add source="car_lod.ydr">mods/car_lod.ydr</add></content></package>"#).unwrap();
        zip.start_file("content/dlc.rpf", opts).unwrap();
        zip.write_all(&dlc).unwrap();
        zip.start_file("content/car_lod.ydr", opts).unwrap();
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
            Item { path: "mods/car_lod.ydr (content/car_lod.ydr)".into(), kind: Kind::Resource { version: 162, virt: 0x2_0000, phys: 0x4_0000 } },
        ]);
        // an encrypted archive is named, not misread
        let mut enc = dlc.clone();
        enc[12..16].copy_from_slice(&0x0FFF_FFF9u32.to_le_bytes());
        assert!(format!("{:#}", rpf7(&enc, "dlc.rpf", &mut Vec::new()).unwrap_err()).contains("encrypted RPF7"));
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
}
