//! `vicerpf hash` (text -> the game's hashes) and `vicerpf whatis` (hash -> the names that give it).

use anyhow::{bail, Context, Result};
use serde_json::json;
use std::path::{Path, PathBuf};
use vicerpf_core::{hash, names::{self, Names}};

/// The one hash a kind word asks for, as printed bare.
fn one(kind: &str, t: &str) -> (String, String) {
    if kind == "joaat" { ("joaat".into(), format!("0x{:08X}", hash::joaat(t))) } else { ("name64".into(), format!("0x{:016X}", hash::name64(t))) }
}

pub fn hash(texts: &[String], json_out: bool) {
    // `joaat|murmur|name64 <text>...`: one bare hash line per text, so it can be piped; a single word is always text
    if let Some((kind, rest)) = texts.split_first().filter(|(k, r)| !r.is_empty() && ["joaat", "murmur", "name64"].contains(&k.as_str())) {
        for t in rest {
            let (name, hex) = one(kind, t);
            if json_out {
                let mut v = json!({ "text": t, name: hex });
                if kind == "joaat" { v["joaat_signed"] = (hash::joaat(t) as i32).into() }
                println!("{v}")
            } else {
                println!("{hex}")
            }
        }
        return;
    }
    for t in texts {
        let (j, m) = (hash::joaat(t), hash::name64(t));
        if json_out {
            println!("{}", json!({ "text": t, "joaat": format!("0x{j:08X}"), "joaat_signed": j as i32, "name64": format!("0x{m:016X}") }));
        } else {
            println!("{t}\n  joaat   0x{j:08X}  ({}, {} signed)\n  name64  0x{m:016X}  (MurmurHash3 x64 low 64: entry names)", j, j as i32);
        }
    }
}

/// A hash as typed, each way it can be read, with what that reading is called ("" when it is the only
/// one): `0x`-prefixed hex; a negative decimal is a signed joaat; 8 or 16 digits of 0 to 9 are hex
/// or decimal (the typed text cannot say which: both are looked up); other 8 or 16 hex digits are hex;
/// else decimal.
fn parse(s: &str) -> Result<Vec<(u64, &'static str)>> {
    let hex = |h: &str| u64::from_str_radix(h, 16).with_context(|| format!("{s}: not a hex number"));
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return Ok(vec![(hex(h)?, "")]);
    }
    let digits = s.chars().all(|c| c.is_ascii_digit());
    let hexlike = (s.len() == 8 || s.len() == 16) && s.chars().all(|c| c.is_ascii_hexdigit());
    match s.parse::<i64>() {
        Ok(v) if v < 0 && v >= i32::MIN as i64 => Ok(vec![(v as i32 as u32 as u64, "")]),
        Ok(v) if v >= 0 && hexlike && digits => Ok(vec![(hex(s)?, "read as hex"), (v as u64, "read as decimal")]),
        Ok(v) if v >= 0 && !hexlike => Ok(vec![(v as u64, "")]),
        _ if hexlike => Ok(vec![(hex(s)?, "")]),
        _ => bail!("{s}: not a hash (hex like 0x7C407083, or decimal)"),
    }
}

/// How many entries a hash found only in the full-text index lists before it says how many more there are.
const MENTIONS: usize = 20;

/// The names (name list, and the executable's strings when given) whose joaat or name64 is `h` as typed;
/// a hash no name has is looked up in the full-text indexes beside the name list (a label's hash answers
/// with the table it is a label of and its text, a PSIN field's with the files that write it).
pub fn whatis(h: &str, names: &Names, exe: Option<&Path>, json_out: bool) -> Result<()> {
    let readings = parse(h)?;
    let exe_data = match exe {
        Some(exe) if readings.iter().any(|r| r.0 <= u32::MAX as u64) => Some(std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?),
        _ => None,
    };
    let mut any = false;
    for (v, how) in &readings {
        let v = *v;
        let mut found: Vec<(String, &str, &str)> = Vec::new();
        if let Some(n) = names.get(v) {
            found.push((n.to_string(), "name64", "name list"));
        }
        if v <= u32::MAX as u64 {
            for n in names.all() {
                if hash::joaat(n) as u64 == v {
                    found.push((n.to_string(), "joaat", "name list"));
                }
            }
            if let Some(data) = &exe_data {
                names::tokens(data, |t| {
                    if hash::joaat(t) as u64 == v && !found.iter().any(|f| f.0.eq_ignore_ascii_case(t)) {
                        found.push((t.to_string(), "joaat", "executable"));
                    }
                });
            }
        }
        let how = if how.is_empty() { String::new() } else { format!("; {how}") };
        for (n, kind, src) in &found {
            if json_out {
                println!("{}", json!({ "hash": format!("0x{v:X}"), "name": n, "kind": kind, "source": src, "reading": how.trim_start_matches("; ") }));
            } else {
                println!("{n}  ({kind}, {src}{how})");
            }
        }
        any |= !found.is_empty();
        if found.is_empty() {
            let hits = crate::search::mentions(names.path.as_deref(), v);
            for (path, line) in hits.iter().take(MENTIONS) {
                if json_out {
                    println!("{}", json!({ "hash": format!("0x{v:X}"), "path": path, "line": line, "kind": "text", "source": "full-text index", "reading": how.trim_start_matches("; ") }));
                } else {
                    println!("{path}: {line}  (written in its text, full-text index{how})");
                }
            }
            if hits.len() > MENTIONS && !json_out {
                println!("... and {} more entries: `vicerpf search <game folder> {v:x}` lists them", hits.len() - MENTIONS);
            }
            any |= !hits.is_empty();
        }
    }
    if !any {
        let shown: Vec<String> = readings.iter().map(|r| format!("0x{:X}", r.0)).collect();
        bail!("{}: no known name{}", shown.join(" or "), if exe.is_none() { " (with --exe, the executable's strings are searched too)" } else { "" });
    }
    Ok(())
}

/// The names of every list under `third_party` in the data folder, and in the folder beside the name list
/// when that is another (`.txt` files at any depth, read as `export --missing-from` reads a list), each as
/// the hashes entries are named by, with the file it is in (the first that holds it).
fn third_party(names: &Names, data: Option<PathBuf>) -> Result<std::collections::HashMap<u64, String>> {
    let mut roots: Vec<PathBuf> = names.path.as_deref().and_then(Path::parent).map(|d| d.join("third_party")).into_iter().collect();
    roots.extend(data.map(|d| d.join("third_party")).filter(|d| !roots.contains(d)));
    let mut held = std::collections::HashMap::new();
    for root in roots {
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            let mut files: Vec<_> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
            files.sort();
            for p in files {
                if p.is_dir() {
                    if p.file_name().is_some_and(|n| n != ".git") {
                        stack.push(p);
                    }
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("txt")) {
                    let label = format!("third_party/{}", p.strip_prefix(&root).unwrap_or(&p).to_string_lossy().replace('\\', "/"));
                    for h in listed(&p)? {
                        held.entry(h).or_insert_with(|| label.clone());
                    }
                }
            }
        }
    }
    Ok(held)
}

/// The hashes of the names in a list file (any layout, .gz or not): the first column of each line that is
/// not a `#` comment, as entries are hashed, with and without the extension their names keep.
fn listed(p: &Path) -> Result<Vec<u64>> {
    use std::io::Read;
    let raw = std::fs::read(p).with_context(|| format!("reading {}", p.display()))?;
    let mut text = Vec::new();
    if raw.starts_with(&[0x1F, 0x8B]) {
        flate2::read::GzDecoder::new(&raw[..]).read_to_end(&mut text)?;
    } else {
        text = raw;
    }
    let mut out = Vec::new();
    for l in String::from_utf8_lossy(&text).lines().filter(|l| !l.starts_with('#')) {
        let n = l.split('\t').next().unwrap_or("").trim();
        out.push(hash::name64(n.rsplit_once('.').filter(|(_, x)| !x.contains('/')).map_or(n, |(s, _)| s)));
        out.push(hash::name64(n));
    }
    Ok(out)
}

/// `names export`: the name list as `name<TAB>source` lines under a `#` header (ViceViewerVI's layout),
/// sorted, gzip-compressed when `out` ends in .gz. Without `all`, only the names no list under the data
/// folder's `third_party` holds (those lists' licences do not let their names be passed on as vicerpf's
/// own); with it every name, each with its source: the list's file, else `vicerpf names build`. With
/// `missing_from`, only the names that list lacks.
pub fn export(names: &Names, out: &Path, missing_from: Option<&Path>, all: bool) -> Result<()> {
    export_with(names, Names::data_dir(), out, missing_from, all)
}

fn export_with(names: &Names, data: Option<PathBuf>, out: &Path, missing_from: Option<&Path>, all: bool) -> Result<()> {
    use std::io::Write;
    let have: std::collections::HashSet<u64> = missing_from.map_or(Ok(Vec::new()), listed)?.into_iter().collect();
    let theirs = third_party(names, data)?;
    let mut list: Vec<(&str, &str)> = names.all().filter(|n| !have.contains(&hash::name64(n))).map(|n| (n, theirs.get(&hash::name64(n)).map_or("vicerpf names build", String::as_str))).filter(|(_, src)| all || src.starts_with("vicerpf")).collect();
    list.sort_unstable();
    let mut text = String::from("# name list from vicerpf names build: path<TAB>where the path string was found\n");
    for (n, src) in &list {
        text.push_str(&format!("{n}\t{src}\n"));
    }
    let bytes = if out.extension().is_some_and(|x| x == "gz") {
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(text.as_bytes())?;
        z.finish()?
    } else {
        text.into_bytes()
    };
    if let Some(d) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
    }
    crate::write_whole(out, |f| Ok(std::io::Write::write_all(f, &bytes)?), |_| Ok(()))?;
    println!("{} names written to {}", list.len(), out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use vicerpf_core::names::Names;

    #[test]
    fn a_kind_word_hashes_each_text_alone() {
        assert_eq!(super::one("joaat", "a b").1, "0x".to_string() + &format!("{:08X}", vicerpf_core::hash::joaat("a b")));
        assert_eq!(super::one("murmur", "x").0, "name64");
    }

    /// `names export` leaves out the names a list under `third_party` holds, or with `all` gives each its source.
    #[test]
    fn an_export_leaves_out_a_third_partys_names() {
        let dir = std::env::temp_dir().join(format!("vicerpf-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("third_party/db/sub")).unwrap();
        std::fs::create_dir_all(dir.join("third_party/db/.git")).unwrap();
        std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
        let names = dir.join("names.txt");
        std::fs::write(&names, "alpha\nbeta\ngamma\n").unwrap();
        std::fs::copy(&names, dir.join("elsewhere/names.txt")).unwrap();
        // their names keep the extension; a `#` line and a source column are not names; .git is not looked in
        std::fs::write(dir.join("third_party/db/sub/a.txt"), "# header\nalpha.awc\tsomewhere\n").unwrap();
        std::fs::write(dir.join("third_party/db/.git/b.txt"), "gamma\n").unwrap();
        // the lists are those beside the name list and those in the data folder, wherever the list given is
        let read = |list: &str, data: &str, all| {
            let n = Names::load(Some(dir.join(list))).unwrap();
            let out = dir.join("out.txt");
            super::export_with(&n, Some(dir.join(data)), &out, None, all).unwrap();
            std::fs::read_to_string(out).unwrap().lines().skip(1).map(String::from).collect::<Vec<_>>()
        };
        let own = ["beta\tvicerpf names build", "gamma\tvicerpf names build"];
        let every = ["alpha\tthird_party/db/sub/a.txt", "beta\tvicerpf names build", "gamma\tvicerpf names build"];
        assert_eq!(read("names.txt", "none", false), own);
        assert_eq!(read("names.txt", "none", true), every);
        assert_eq!(read("elsewhere/names.txt", ".", false), own);
        assert_eq!(read("elsewhere/names.txt", ".", true), every);
        assert_eq!(read("elsewhere/names.txt", "none", false).len(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hashes_parse_as_typed() {
        let one = |s: &str| super::parse(s).unwrap().into_iter().map(|r| r.0).collect::<Vec<_>>();
        assert_eq!(one("0x7C407083"), [0x7C40_7083]);
        assert_eq!(one("7c407083"), [0x7C40_7083]);
        assert_eq!(one("-1"), [0xFFFF_FFFF]);
        assert_eq!(one("12345"), [12345]);
        // 8 and 16 digits of 0 to 9 are both: the hex reading first, and each says which it is
        assert_eq!(super::parse("29686194").unwrap(), [(0x2968_6194, "read as hex"), (29_686_194, "read as decimal")]);
        assert_eq!(one("1234567890123456").len(), 2);
        assert_eq!(one("123456789"), [123_456_789]);
        assert!(super::parse("hello").is_err());
    }
}
