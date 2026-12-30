//! Unpacks a dropped `.rar` or `.7z` with the `tar.exe` that Windows has. An older Windows can't read them, and has
//! none for some: such an archive stays as it is, and the window says to unpack it first.
//! Nothing is unpacked before every name in it was looked at, by the rules a `.zip` of a mod has.

use crate::mods;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// What came of the archives in a folder.
#[derive(Debug, PartialEq)]
pub(crate) enum Unpacked {
    Fine,
    /// one has names that lead out of its folder, or links
    Unsafe,
    /// there is no room for one, in the words of `room`
    NoRoom(String),
}

/// Puts a folder in the place of each `.rar` and `.7z` in `dir` that can be read. `dir` has to be a copy of our own, never
/// the player's folder: an archive that is unpacked, unsafe or too big is deleted. `work` is a folder on the same drive
/// that is not there yet. `room` says why there is no room for so many bytes.
pub(crate) fn all(dir: &Path, work: &Path, room: &dyn Fn(u64) -> Option<String>) -> Result<Unpacked> {
    let mut archives = Vec::new();
    find(dir, &mut archives)?;
    for a in archives {
        let _gone = Gone(work);
        let out = work.join("out");
        std::fs::create_dir_all(&out).with_context(|| format!("making {}", out.display()))?;
        // a plain name in the folder the program starts in: it can't take every letter a path can have
        let there = work.join("a");
        std::fs::rename(&a, &there).with_context(|| format!("moving {}", a.display()))?;
        let list = listed(&out);
        match &list {
            Some(l) if l.unsafe_ => return Ok(Unpacked::Unsafe),
            Some(l) => {
                if let Some(why) = room(l.bytes) {
                    return Ok(Unpacked::NoRoom(why));
                }
            }
            None => {}
        }
        if list.is_some() && tar(&out, "-xf").is_some() {
            std::fs::rename(&out, free_name(&a)).with_context(|| format!("moving what was in {}", a.display()))?;
        } else {
            std::fs::rename(&there, &a).with_context(|| format!("moving {}", a.display()))?;
        }
    }
    Ok(Unpacked::Fine)
}

struct Gone<'p>(&'p Path);

impl Drop for Gone<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0);
    }
}

fn find(dir: &Path, to: &mut Vec<PathBuf>) -> Result<()> {
    for f in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let (f, p) = f.map(|f| (f.file_type(), f.path()))?;
        let is = |e: &str| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(e));
        match f? {
            t if t.is_dir() => find(&p, to)?,
            t if t.is_file() && (is("rar") || is("7z")) => to.push(p),
            _ => {}
        }
    }
    to.sort();
    Ok(())
}

/// The folder for what was in `archive`: its name without the end, when nothing has that.
fn free_name(archive: &Path) -> PathBuf {
    let plain = archive.with_extension("");
    (1..).map(|n| if n == 1 { plain.clone() } else { archive.with_extension(n.to_string()) }).find(|p| !p.exists()).unwrap_or(plain)
}

struct Listed {
    bytes: u64,
    unsafe_: bool,
}

/// What is in the archive beside `out`, or None when it can't be read.
fn listed(out: &Path) -> Option<Listed> {
    let (names, long) = (tar(out, "-tf")?, tar(out, "-tvf")?);
    // one line for each: `-rw-r--r--  0 0      0           2 Dec 31  1969 mod/a b.txt`
    let long: Vec<_> = long.lines().collect();
    if long.is_empty() || long.len() != names.lines().count() {
        return None;
    }
    let mut l = Listed { bytes: 0, unsafe_: names.lines().any(mods::strays) };
    for one in long {
        l.unsafe_ |= !one.starts_with(['-', 'd']);
        l.bytes = l.bytes.saturating_add(one.split_whitespace().nth(4)?.parse().ok()?);
    }
    Some(l)
}

/// What Windows' own `tar.exe` prints for the archive beside `out`, or None when it fails or there is none.
#[cfg(windows)]
fn tar(out: &Path, what: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let windows = std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from);
    let mut c = std::process::Command::new(windows.join(r"System32\tar.exe"));
    // no window, and nobody to type a password
    c.args([what, "../a"]).current_dir(out).stdin(std::process::Stdio::null()).creation_flags(0x0800_0000);
    let o = c.output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

#[cfg(not(windows))]
fn tar(_: &Path, _: &str) -> Option<String> {
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn dir(tag: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("vicerpf-unpack-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("in")).unwrap();
        Dir(d)
    }

    fn plenty(_: u64) -> Option<String> {
        None
    }

    #[test]
    fn what_cannot_be_read_stays() {
        let d = dir("stays");
        let (at, work) = (d.0.join("in/m"), d.0.join("work"));
        std::fs::create_dir_all(&at).unwrap();
        for f in ["a.RAR", "b.7z", "c.txt"] {
            std::fs::write(at.join(f), b"Rar!\x1A\x07\x01\x00").unwrap();
        }
        assert_eq!(all(&d.0.join("in"), &work, &plenty).unwrap(), Unpacked::Fine);
        for f in ["a.RAR", "b.7z", "c.txt"] {
            assert_eq!(std::fs::read(at.join(f)).unwrap(), b"Rar!\x1A\x07\x01\x00", "{f}");
        }
        assert!(std::fs::read_dir(&at).unwrap().count() == 3 && !work.exists());
    }

    #[test]
    fn a_folder_gets_a_free_name() {
        let d = dir("name");
        let a = d.0.join("in/Cool Car v1.2.7z");
        assert_eq!(free_name(&a), d.0.join("in/Cool Car v1.2"));
        std::fs::create_dir(d.0.join("in/Cool Car v1.2")).unwrap();
        assert_eq!(free_name(&a), d.0.join("in/Cool Car v1.2.2"));
    }

    /// A tar with these: a name, `0` for a file or `2` for a link, and what is in it or where it leads.
    #[cfg(windows)]
    fn a_tar(files: &[(&str, u8, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, kind, b) in files {
            let mut h = [0u8; 512];
            h[..name.len()].copy_from_slice(name.as_bytes());
            h[100..108].copy_from_slice(b"0000644\0");
            h[108..124].copy_from_slice(b"0000000\x000000000\0");
            let len = if *kind == b'2' { 0 } else { b.len() };
            h[124..136].copy_from_slice(format!("{len:011o}\0").as_bytes());
            h[136..148].copy_from_slice(b"00000000000\0");
            h[148..156].fill(b' ');
            h[156] = *kind;
            if *kind == b'2' {
                h[157..157 + b.len()].copy_from_slice(b);
            }
            h[257..265].copy_from_slice(b"ustar\x0000");
            let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
            h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
            out.extend(h);
            if len > 0 {
                out.extend(*b);
                out.resize(out.len().next_multiple_of(512), 0);
            }
        }
        out.resize(out.len() + 1024, 0);
        out
    }

    /// The same as a `.7z`, made by Windows. None on a Windows that can't.
    #[cfg(windows)]
    pub(crate) fn a_7z(files: &[(&str, u8, &[u8])]) -> Option<Vec<u8>> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = dir(&format!("made{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::write(d.0.join("t.tar"), a_tar(files)).unwrap();
        let o = std::process::Command::new(r"C:\Windows\System32\tar.exe").args(["--format", "7zip", "-cf", "t.7z", "@t.tar"]).current_dir(&d.0).output().ok()?;
        o.status.success().then(|| std::fs::read(d.0.join("t.7z")).unwrap())
    }

    #[cfg(windows)]
    #[test]
    fn a_7z_becomes_a_folder() {
        let Some(b) = a_7z(&[("mod/a b.txt", b'0', b"hello"), ("mod/sub/c.yft", b'0', b"more")]) else { return eprintln!("this Windows makes no .7z") };
        let d = dir("folder");
        let (at, work) = (d.0.join("in"), d.0.join("work"));
        std::fs::write(at.join("Cool Car.7z"), &b).unwrap();
        // no room: it says so and unpacks nothing
        let full = |n: u64| Some(format!("{n} bytes"));
        assert_eq!(all(&at, &work, &full).unwrap(), Unpacked::NoRoom("9 bytes".into()));
        assert!(!work.exists() && !at.join("Cool Car").exists());
        std::fs::write(at.join("Cool Car.7z"), &b).unwrap();
        assert_eq!(all(&at, &work, &plenty).unwrap(), Unpacked::Fine);
        assert_eq!(std::fs::read(at.join("Cool Car/mod/a b.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(at.join("Cool Car/mod/sub/c.yft")).unwrap(), b"more");
        assert!(!at.join("Cool Car.7z").exists() && !work.exists());
    }

    #[cfg(windows)]
    #[test]
    fn one_that_leads_out_of_its_folder_is_not_unpacked() {
        for (tag, bad) in [("up", ("../out.txt", b'0', &b"x"[..])), ("deep", ("mod/../../out.txt", b'0', &b"x"[..])), ("link", ("mod/l", b'2', &b"../../x"[..]))] {
            let Some(b) = a_7z(&[("mod/ok.txt", b'0', b"ok"), bad]) else { return eprintln!("this Windows makes no .7z") };
            let d = dir(tag);
            std::fs::write(d.0.join("in/m.7z"), b).unwrap();
            assert_eq!(all(&d.0.join("in"), &d.0.join("work"), &plenty).unwrap(), Unpacked::Unsafe, "{tag}");
            assert!(std::fs::read_dir(d.0.join("in")).unwrap().next().is_none() && !d.0.join("work").exists(), "{tag}");
        }
    }
}
