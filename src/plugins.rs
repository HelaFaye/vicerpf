//! The mods in a mods folder that ViceHook loads itself, `.asi` files and Lua mods: what is there, and turning them on and off.
//! Off is what ViceHook and its installer take as off: `<name>.asi.off` (`.disabled` in VODKA's own launcher), and for a Lua
//! mod its folder's name in `ViceMenu.ini`.

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::path::Path;

use crate::mods::{patiently, write_whole};

/// The names that make a file no plugin for the game.
const OFF: [&str; 2] = [".off", ".disabled"];
/// They run other mods and have no page of their own: with one off, all of its mods would be.
const RUNNERS: [&str; 4] = ["vicelua.asi", "viceluau.asi", "vicejs.asi", "vicehook.net.asi"];
/// Two menus on the same keys: ViceHook's installer turns one off when it turns the other on.
const MENUS: [&str; 2] = ["Kerosene.asi", "ViceMenu.asi"];
const INI: &str = "ViceMenu.ini";
/// What is at most read of a file that somebody could have made as large as they like.
const MOST: u64 = 4 << 20;

/// The programs a game of this kind runs in. While one is open, no file of a mods folder is changed.
const GAMES: [&str; 16] = [
    "larp.exe", "larp-nerr.exe", "vodka.exe", "vodka-continued.exe", "kovak.exe", "minixs.exe", "victory.exe", "victory-amd.exe", "victory-nvidia.exe", "victory-intel.exe", "vesper.exe",
    "kelvaroq-engine.exe", "coroq-engine.exe", "leonida.exe", "darner.exe", "game_scarlett_master.exe",
];

/// The mods, `.asi` files first: `kind`, `id` (the file, or the folder), `name`, `version`, `author`, whether it is `on`, and
/// `aside` when ViceHook turned it off after a crash.
pub fn list(root: &Path) -> Vec<Value> {
    let aside = Aside::read(root);
    let mut all = Vec::new();
    for (name, on) in asi_files(root) {
        if !RUNNERS.iter().any(|r| r.eq_ignore_ascii_case(&name)) {
            let set = on && aside.has(root, &name);
            all.push(json!({ "kind": "asi", "id": name, "name": &name[..name.len() - 4], "menu": MENUS.iter().any(|m| m.eq_ignore_ascii_case(&name)), "on": on && !set, "aside": set }));
        }
    }
    let off = lua_off(&ini(root).unwrap_or_default());
    for id in names_in(&root.join("scripts"), true) {
        let dir = root.join("scripts").join(&id);
        if id.starts_with('.') || !dir.join("main.lua").is_file() {
            continue;
        }
        let about = small(&dir.join("manifest.ini")).unwrap_or_default();
        let field = |k: &str| about.lines().filter_map(pair).rfind(|(key, v)| key.eq_ignore_ascii_case(k) && !v.is_empty()).map(|(_, v)| v.to_string());
        let on = !off.iter().any(|o| same_name(o, &id));
        let set = on && aside.has(root, &format!("scripts\\{id}"));
        all.push(json!({ "kind": "lua", "id": id, "name": field("name").unwrap_or_else(|| id.clone()), "version": field("version"), "author": field("author"), "on": on && !set, "aside": set }));
    }
    all
}

/// Turns the mod `id` on or off. Returns the `.asi` that went off for it: of the two menus only one is on at a time.
pub fn turn(root: &Path, kind: &str, id: &str, on: bool) -> Result<Option<String>> {
    match kind {
        "asi" => turn_asi(root, id, on),
        "lua" => turn_lua(root, id, on).map(|()| None),
        _ => bail!("{kind}: asi or lua"),
    }
}

#[cfg(test)]
thread_local! {
    /// A test's own program that is open.
    pub static OPEN: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// Says no while a game is open.
pub fn no_game_open() -> Result<()> {
    #[cfg(test)]
    let programs = || programs().into_iter().chain(OPEN.get().map(String::from));
    let open = programs().into_iter().find(|p| GAMES.iter().any(|g| g.eq_ignore_ascii_case(p)));
    open.map_or(Ok(()), |p| bail!("close the game first: {p} is open"))
}

/// The names of the files (or `dirs`) in `dir`, in the order they are shown.
fn names_in(dir: &Path, dirs: bool) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|d| if dirs { d.path().is_dir() } else { d.path().is_file() }).filter_map(|d| d.file_name().into_string().ok()).collect();
    all.sort_by_key(|n| n.to_lowercase());
    all
}

/// Every `.asi` file by its name when it is on, each once, and whether it is.
fn asi_files(root: &Path) -> Vec<(String, bool)> {
    let mut all: Vec<(String, bool)> = Vec::new();
    let asi = |n: &str| n.len() > 4 && n.is_char_boundary(n.len() - 4) && n[n.len() - 4..].eq_ignore_ascii_case(".asi");
    let names = names_in(root, false);
    all.extend(names.iter().filter(|n| asi(n)).map(|n| (n.clone(), true)));
    for n in &names {
        let Some(name) = OFF.iter().find_map(|o| strip_end(n, o)).filter(|n| asi(n)) else { continue };
        if !all.iter().any(|a| same_name(&a.0, name)) {
            all.push((name.to_string(), false));
        }
    }
    all.sort_by_key(|n| n.0.to_lowercase());
    all
}

fn strip_end<'a>(n: &'a str, end: &str) -> Option<&'a str> {
    let at = n.len().checked_sub(end.len()).filter(|&at| n.is_char_boundary(at))?;
    n[at..].eq_ignore_ascii_case(end).then(|| &n[..at])
}

/// File names as Windows compares them.
fn same_name(a: &str, b: &str) -> bool {
    a.to_uppercase() == b.to_uppercase()
}

fn turn_asi(root: &Path, id: &str, on: bool) -> Result<Option<String>> {
    // by the list, so `id` is a file of this folder and nothing else
    let all = asi_files(root);
    let (name, is) = all.iter().find(|a| a.0 == id).with_context(|| format!("{id} is not in {}", root.display()))?;
    if *is == on {
        return Ok(None);
    }
    let menu = |n: &str| MENUS.iter().any(|m| m.eq_ignore_ascii_case(n));
    let other = all.iter().find(|a| on && a.1 && menu(name) && menu(&a.0)).map(|a| a.0.clone());
    if let Some(o) = &other {
        rename(root, o, &off_name(root, o)?)?;
    }
    let done = if on {
        let from = OFF.iter().map(|o| format!("{name}{o}")).find(|f| root.join(f).is_file()).with_context(|| format!("{name}.off is gone"));
        from.and_then(|f| rename(root, &f, name))
    } else {
        off_name(root, name).and_then(|to| rename(root, name, &to))
    };
    if let (Err(_), Some(o)) = (&done, &other) {
        let _ = off_name_of(root, o).map(|f| rename(root, &f, o));
    }
    done.map(|()| other)
}

/// The name `name` gets when it goes off. An older copy that is off already stays: it is somebody's file.
fn off_name(root: &Path, name: &str) -> Result<String> {
    if let Some(there) = off_name_of(root, name) {
        bail!("{name} was not turned off: {there} is there too, an older copy that is off. Move one of the two away first");
    }
    Ok(format!("{name}{}", OFF[0]))
}

fn off_name_of(root: &Path, name: &str) -> Option<String> {
    OFF.iter().map(|o| format!("{name}{o}")).find(|f| root.join(f).exists())
}

fn rename(root: &Path, from: &str, to: &str) -> Result<()> {
    ensure!(!root.join(to).exists(), "{to} is there already");
    patiently(|| std::fs::rename(root.join(from), root.join(to))).with_context(|| format!("renaming {from} to {to}: close the program that has it open"))
}

fn turn_lua(root: &Path, id: &str, on: bool) -> Result<()> {
    ensure!(names_in(&root.join("scripts"), true).iter().any(|n| n == id), "scripts\\{id} is not in {}", root.display());
    // (`|` is in no name on Windows, and ViceMenu trims each name)
    ensure!(!id.contains('|') && id.trim() == id, "{id:?}: ViceMenu can't keep this name in its settings, so take the folder out instead");
    let text = ini(root)?;
    let mut off = lua_off(&text);
    if off.iter().any(|o| same_name(o, id)) != on {
        return Ok(());
    }
    if on {
        off.retain(|o| !same_name(o, id));
    } else {
        ensure!(off.len() < 64, "64 Lua mods are off already, and ViceMenu keeps no more");
        off.push(id.to_string());
    }
    write_whole(&root.join(INI), "new", with_off(&text, &off).as_bytes()).context("close the program that has ViceMenu's settings open")
}

/// ViceMenu's settings, "" when there are none yet.
fn ini(root: &Path) -> Result<String> {
    let p = root.join(INI);
    if !p.exists() {
        return Ok(String::new());
    }
    small(&p).with_context(|| format!("{} can't be read as text, so it was left alone", p.display()))
}

fn small(p: &Path) -> Option<String> {
    std::fs::metadata(p).ok().filter(|m| m.is_file() && m.len() <= MOST)?;
    String::from_utf8(std::fs::read(p).ok()?).ok()
}

/// A line's key and value, as ViceMenu reads them.
fn pair(line: &str) -> Option<(&str, &str)> {
    let l = line.trim();
    let (k, v) = l.split_once('=').filter(|(k, _)| !k.is_empty() && !l.starts_with([';', '#', '[']))?;
    Some((k.trim(), v.trim()))
}

/// The section a line starts, as ViceMenu reads it: a broken one is "?".
fn header(line: &str) -> Option<&str> {
    let l = line.trim();
    if !l.starts_with('[') {
        return None;
    }
    let end = if l.ends_with(']') { Some(l.len() - 1) } else { l.match_indices(']').map(|m| m.0).find(|&at| l[at + 1..].trim_start_matches([' ', '\t']).starts_with([';', '#'])) };
    Some(end.filter(|&e| e >= 2).map_or("?", |e| l[1..e].trim()))
}

/// Whether each line of `text` is the setting that has the Lua mods that are off.
fn off_lines(text: &str) -> Vec<(&str, bool)> {
    let mut section = "";
    let is = |l| {
        if let Some(h) = header(l) {
            section = h;
        }
        (l, section == "mods" && pair(l).is_some_and(|(k, _)| k.eq_ignore_ascii_case("off")))
    };
    text.split_inclusive('\n').map(is).collect()
}

fn lua_off(text: &str) -> Vec<String> {
    let lines = off_lines(text);
    let Some((l, _)) = lines.iter().rev().find(|l| l.1) else { return Vec::new() };
    let mut all: Vec<String> = Vec::new();
    for n in pair(l).map_or("", |p| p.1).split('|').map(str::trim).filter(|n| !n.is_empty()) {
        if all.len() < 64 && !all.iter().any(|a| same_name(a, n)) {
            all.push(n.to_string());
        }
    }
    all
}

/// `text` with `off` as the Lua mods that are off, and every other line as it was.
fn with_off(text: &str, off: &[String]) -> String {
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let line = if off.is_empty() { String::new() } else { format!("off={}{end}", off.join("|")) };
    let lines = off_lines(text);
    let last = lines.iter().rposition(|l| l.1);
    // the last such line counts, so it alone is written; with none, it goes under the first [mods], else at the end
    let under = if last.is_none() { lines.iter().position(|l| header(l.0) == Some("mods")) } else { None };
    let mut out = String::new();
    for (i, (l, is)) in lines.iter().enumerate() {
        if !is {
            out.push_str(l);
        }
        if (Some(i) == last || Some(i) == under) && !line.is_empty() {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str(end);
            }
            out.push_str(&line);
        }
    }
    if last.is_none() && under.is_none() && !line.is_empty() {
        if !out.is_empty() {
            out.push_str(if out.ends_with('\n') { end } else if end == "\n" { "\n\n" } else { "\r\n\r\n" });
        }
        out.push_str(&format!("[mods]{end}{line}"));
    }
    out
}

/// The mods ViceHook turned off after a crash (`ViceHook-setaside.txt`): file, stamp, kind.
struct Aside(Vec<[String; 3]>);

impl Aside {
    fn read(root: &Path) -> Aside {
        let mut all: Vec<[String; 3]> = Vec::new();
        for l in small(&root.join("ViceHook-setaside.txt")).unwrap_or_default().lines() {
            let p: Vec<&str> = l.splitn(5, '|').collect();
            if let [file, stamp, kind, _, _] = p[..] {
                // the newest line of a file counts
                all.retain(|a| !same_name(&a[0], file));
                all.push([file, stamp, kind].map(str::to_string));
            }
        }
        Aside(all)
    }

    /// Whether `file` stays off: another file of that name gets a new chance, and a menu goes off only after ViceHook's search.
    fn has(&self, root: &Path, file: &str) -> bool {
        let host = file.eq_ignore_ascii_case(MENUS[1]);
        self.0.iter().any(|[f, stamp, kind]| same_name(f, file) && (!host || kind == "search") && (stamp == "-" || stamp_of(&root.join(file)).is_none_or(|s| s == *stamp)))
    }
}

/// A file's size and the time it was written, as ViceHook notes them.
fn stamp_of(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    // 100 ns from 1601, as Windows has it
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() / 100 + 116_444_736_000_000_000;
    Some(format!("{:X}-{:08X}{:08X}", m.len(), (t >> 32) as u32, t as u32))
}

/// The names of the programs that are running. Empty when that can't be read.
#[cfg(windows)]
fn programs() -> Vec<String> {
    use std::ffi::c_void;
    #[repr(C)]
    struct Entry {
        size: u32,
        usage: u32,
        id: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        base: i32,
        flags: u32,
        file: [u16; 260],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, id: u32) -> *mut c_void;
        fn Process32FirstW(snap: *mut c_void, e: *mut Entry) -> i32;
        fn Process32NextW(snap: *mut c_void, e: *mut Entry) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
    }
    let mut all = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(2, 0); // TH32CS_SNAPPROCESS
        if snap as isize == -1 {
            return all;
        }
        let mut e: Entry = std::mem::zeroed();
        e.size = std::mem::size_of::<Entry>() as u32;
        let mut more = Process32FirstW(snap, &mut e);
        while more != 0 {
            let n = e.file.iter().position(|&c| c == 0).unwrap_or(e.file.len());
            all.push(String::from_utf16_lossy(&e.file[..n]));
            more = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    all
}

/// (Proton gives a game's process the program's own name, cut to 15 letters.)
#[cfg(not(windows))]
fn programs() -> Vec<String> {
    let names = std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|d| std::fs::read_to_string(d.path().join("comm")).ok());
    names.map(|n| n.trim().to_string()).map(|n| GAMES.iter().find(|g| n.len() == 15 && g.starts_with(&n)).map_or(n, |g| g.to_string())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vicerpf-plugins-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("scripts")).unwrap();
        d
    }

    fn lua(root: &Path, id: &str, about: &str) {
        let d = root.join("scripts").join(id);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("main.lua"), "").unwrap();
        std::fs::write(d.join("manifest.ini"), about).unwrap();
    }

    fn shown(root: &Path) -> Vec<String> {
        list(root).iter().map(|m| format!("{} {}{}", m["id"].as_str().unwrap(), if m["on"] == true { "on" } else { "off" }, if m["aside"] == true { " aside" } else { "" })).collect()
    }

    #[test]
    fn asi_files_go_on_and_off() {
        let d = folder("asi");
        for f in ["One.asi", "two.ASI.off", "Three.asi.disabled", "ViceLua.asi", "notes.txt", "ViceHook.dll", "Kerosene.asi", "ViceMenu.asi.off"] {
            std::fs::write(d.join(f), f).unwrap();
        }
        assert_eq!(shown(&d), ["Kerosene.asi on", "One.asi on", "Three.asi off", "two.ASI off", "ViceMenu.asi off"]);
        assert_eq!(turn(&d, "asi", "One.asi", false).unwrap(), None);
        turn(&d, "asi", "One.asi", false).unwrap();
        turn(&d, "asi", "Three.asi", true).unwrap();
        turn(&d, "asi", "two.ASI", true).unwrap();
        // one menu at a time
        assert_eq!(turn(&d, "asi", "ViceMenu.asi", true).unwrap().as_deref(), Some("Kerosene.asi"));
        assert_eq!(shown(&d), ["Kerosene.asi off", "One.asi off", "Three.asi on", "two.ASI on", "ViceMenu.asi on"]);
        assert!(d.join("Three.asi").is_file() && !d.join("Three.asi.disabled").exists() && d.join("One.asi.off").is_file());
        // two files of one name: neither is written over
        std::fs::write(d.join("Three.asi.off"), "old").unwrap();
        let e = turn(&d, "asi", "Three.asi", false).unwrap_err().to_string();
        assert!(e.contains("Three.asi.off is there too"), "{e}");
        assert_eq!(std::fs::read(d.join("Three.asi.off")).unwrap(), b"old");
        for bad in ["../One.asi", "nothing.asi", "ViceHook.dll", "notes.txt"] {
            assert!(turn(&d, "asi", bad, false).is_err());
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The other menu is back on when the one that was asked for can't go on.
    #[test]
    fn a_menu_that_stays_off_leaves_the_other_on() {
        let d = folder("menus");
        std::fs::write(d.join("Kerosene.asi"), "k").unwrap();
        std::fs::write(d.join("ViceMenu.asi.off"), "v").unwrap();
        std::fs::create_dir(d.join("ViceMenu.asi")).unwrap();
        assert!(turn(&d, "asi", "ViceMenu.asi", true).is_err());
        assert_eq!(shown(&d), ["Kerosene.asi on", "ViceMenu.asi off"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn lua_mods_go_on_and_off() {
        let d = folder("lua");
        lua(&d, "taxi", "; mine\nName = Night Taxi\nversion=1.2\nauthor=Somebody\n");
        lua(&d, "plain", "");
        lua(&d, ".hidden", "");
        std::fs::create_dir(d.join("scripts/empty")).unwrap();
        let l = list(&d);
        assert_eq!((l.len(), &l[1]["name"], &l[1]["version"], &l[1]["author"], &l[0]["name"]), (2, &json!("Night Taxi"), &json!("1.2"), &json!("Somebody"), &json!("plain")));
        // with no settings yet
        turn(&d, "lua", "taxi", false).unwrap();
        assert_eq!(std::fs::read_to_string(d.join(INI)).unwrap(), "[mods]\noff=taxi\n");
        assert_eq!(shown(&d), ["plain on", "taxi off"]);
        turn(&d, "lua", "taxi", true).unwrap();
        assert_eq!(std::fs::read_to_string(d.join(INI)).unwrap(), "[mods]\n");
        // every other line stays, and the last `off` is the one that counts
        let was = "; mine\r\n[menu]\r\nOFF=1\r\n[mods] ; the mods\r\noff=plain\r\nOff = Taxi | gone|taxi\r\n[Mods]\r\noff=x\r\n[spawn]\r\nrecent=0x1";
        std::fs::write(d.join(INI), was).unwrap();
        assert_eq!(shown(&d), ["plain on", "taxi off"]);
        turn(&d, "lua", "taxi", false).unwrap();
        assert_eq!(std::fs::read_to_string(d.join(INI)).unwrap(), was);
        turn(&d, "lua", "plain", false).unwrap();
        assert_eq!(std::fs::read_to_string(d.join(INI)).unwrap(), was.replace("off=plain\r\nOff = Taxi | gone|taxi\r\n", "off=Taxi|gone|plain\r\n"));
        turn(&d, "lua", "taxi", true).unwrap();
        assert_eq!(shown(&d), ["plain off", "taxi on"]);
        assert!(turn(&d, "lua", "../taxi", false).is_err() && turn(&d, "lua", "nothing", false).is_err());
        // settings that are no text stay as they are
        std::fs::write(d.join(INI), b"[mods]\noff=\xff\n").unwrap();
        assert!(turn(&d, "lua", "taxi", false).is_err());
        assert_eq!(std::fs::read(d.join(INI)).unwrap(), b"[mods]\noff=\xff\n");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_setting_goes_where_vicemenu_reads_it() {
        let off = ["a".to_string(), "b c".to_string()];
        for (was, now) in [
            ("", "[mods]\noff=a|b c\n"),
            ("[menu]\nx=1", "[menu]\nx=1\n\n[mods]\noff=a|b c\n"),
            ("[menu]\nx=1\n", "[menu]\nx=1\n\n[mods]\noff=a|b c\n"),
            ("[mods]", "[mods]\noff=a|b c\n"),
            ("[mods]\n; off=z\n[saves]\noff=q\n", "[mods]\noff=a|b c\n; off=z\n[saves]\noff=q\n"),
        ] {
            assert_eq!(with_off(was, &off), now);
            assert_eq!(lua_off(now), off);
            assert_eq!(lua_off(&with_off(now, &[])), Vec::<String>::new());
        }
    }

    #[test]
    fn what_vicehook_set_aside_shows() {
        let d = folder("aside");
        for f in ["Bad.asi", "New.asi", "ViceMenu.asi"] {
            std::fs::write(d.join(f), f).unwrap();
        }
        lua(&d, "taxi", "");
        lua(&d, "bus", "");
        let s = |f: &str| stamp_of(&d.join(f)).unwrap();
        let text = format!("bad.asi|{}|crash|today|Bad.asi+0x10\r\nNew.asi|1-0000000000000000|crash|today|x\nViceMenu.asi|{}|crash|today|x\nscripts\\taxi|-|search|today|-\nscripts\\bus|-|sea", s("Bad.asi"), s("ViceMenu.asi"));
        std::fs::write(d.join("ViceHook-setaside.txt"), text).unwrap();
        assert_eq!(shown(&d), ["Bad.asi off aside", "New.asi on", "ViceMenu.asi on", "bus on", "taxi off aside"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The stamp is the one ViceHook writes: the size, then the write time in the two halves Windows has.
    #[test]
    fn a_stamp_has_the_time_of_windows() {
        let d = folder("stamp");
        let p = d.join("a.asi");
        std::fs::write(&p, [0; 300]).unwrap();
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)).unwrap();
        let t = 1_700_000_000u64 * 10_000_000 + 116_444_736_000_000_000;
        assert_eq!(stamp_of(&p).unwrap(), format!("12C-{t:016X}"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn programs_are_read() {
        assert!(!programs().is_empty() || cfg!(not(any(windows, target_os = "linux"))));
        #[cfg(windows)]
        assert!(programs().iter().any(|p| Some(p.as_str()) == std::env::current_exe().unwrap().file_name().and_then(|n| n.to_str())));
    }
}
