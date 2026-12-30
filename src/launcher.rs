//! The launcher `vicerpf gui` installs mods for: `--mods`, else `--layer`, else the one picked in the window
//! (`gui-launcher.txt` beside the name list), else VIctory's folder, which the window then does not call picked.
//! Only the window reads the picked one. The command line keeps its default.

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::mods::{layer_root, Layer};

/// The environment, or a test's.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<OsString>;

#[derive(Clone, Debug)]
pub struct Launcher {
    /// The mods folder now. With nothing picked it is VIctory's (None where there is none, as on Linux).
    pub root: Option<PathBuf>,
    /// The launcher of `--layer`, or the one picked; None when nothing is picked, or with `--mods`.
    pub layer: Option<Layer>,
    /// Set by `--mods` or `--layer`: the window does not change it.
    pub fixed: bool,
    /// VODKA's mods folder, as picked once (its launcher has no fixed place).
    vodka: Option<PathBuf>,
    /// Where the pick is kept; None where there is no place for it.
    file: Option<PathBuf>,
}

/// The window's pages.
const PAGES: [&str; 2] = ["player", "files"];

/// Whether `dir` holds `vodka.exe` (in any case, on any system).
fn has_vodka(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|d| d.flatten().any(|e| e.file_name().eq_ignore_ascii_case("vodka.exe")))
}

/// VODKA's mods folder from what the person chose: the folder with `vodka.exe`, that file, or the mods folder beside it.
pub fn vodka_mods(chosen: &Path) -> Result<PathBuf> {
    let dir = PathBuf::from(chosen.to_string_lossy().trim().trim_matches('"'));
    ensure!(dir.is_absolute(), "give the whole path of the folder with vodka.exe in it");
    if has_vodka(&dir) {
        return Ok(dir.join("mods"));
    }
    if let Some(up) = dir.parent().filter(|p| has_vodka(p)) {
        if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("vodka.exe")) {
            return Ok(up.join("mods"));
        }
        if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("mods")) {
            return Ok(dir);
        }
    }
    bail!("there is no vodka.exe in {}: choose the folder VODKA is in", dir.display())
}

impl Launcher {
    pub fn open(mods: Option<PathBuf>, layer: Option<Layer>, file: Option<PathBuf>, env: Env) -> Result<Launcher> {
        let mut l = Launcher { root: None, layer: None, fixed: false, vodka: None, file };
        // line 1 the launcher, line 2 VODKA's mods folder; a file that says anything else is no pick
        let text = l.file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let mut lines = text.lines().map(str::trim);
        let saved = lines.next().and_then(Layer::from_id);
        l.vodka = lines.next().map(PathBuf::from).filter(|m| m.is_absolute() && m.parent().is_some_and(has_vodka));
        if let Some(m) = mods {
            (l.root, l.fixed) = (Some(m), true);
        } else if let Some(layer) = layer {
            (l.root, l.layer, l.fixed) = (Some(l.root_of(layer, env)?), Some(layer), true);
        } else if let Some((layer, root)) = saved.and_then(|s| Some((s, l.root_of(s, env).ok()?))).filter(|(_, r)| there(r)) {
            (l.root, l.layer) = (Some(root), Some(layer));
        } else {
            l.root = layer_root(Layer::Victory, env).ok();
        }
        Ok(l)
    }

    /// VODKA's mods folder as picked, while `vodka.exe` is still beside it.
    fn vodka(&self) -> Option<PathBuf> {
        self.vodka.clone().filter(|m| m.parent().is_some_and(has_vodka))
    }

    /// Whether it is known which launcher this is for. A VODKA folder that went away since it was picked is asked for again.
    pub fn chosen(&self) -> bool {
        self.fixed || (self.layer.is_some() && (self.root != self.vodka || self.vodka().is_some()))
    }

    /// The mods folder of a launcher; VODKA's is an error until its folder was picked.
    pub fn root_of(&self, layer: Layer, env: Env) -> Result<PathBuf> {
        match (layer, layer_root(layer, env)) {
            (Layer::Vodka, Err(e)) => self.vodka().ok_or(e),
            (_, root) => root,
        }
    }

    /// Take the launcher picked in the window and keep it for the next start. `vodka`: VODKA's mods folder, when it was
    /// asked for. Gives why it could not be kept, if so: it holds until the window closes all the same.
    pub fn pick(&mut self, layer: Layer, vodka: Option<PathBuf>, env: Env) -> Result<Option<String>> {
        ensure!(!self.fixed, "vicerpf was started with --mods or --layer, so the mods folder stays that one. Start it without them to pick a launcher here");
        let root = match vodka.filter(|_| layer == Layer::Vodka) {
            Some(m) => {
                self.vodka = Some(m.clone());
                m
            }
            None => self.root_of(layer, env)?,
        };
        (self.root, self.layer) = (Some(root), Some(layer));
        Ok(self.save().err().map(|e| format!("{e:#}")))
    }

    /// The page the window opens on, `player` until the person went to the other one.
    pub fn page(&self) -> &'static str {
        let kept = self.page_file().and_then(|f| std::fs::read_to_string(f).ok());
        PAGES.into_iter().find(|p| kept.as_deref().map(str::trim) == Some(p)).unwrap_or(PAGES[0])
    }

    /// Keep `page` for the next start.
    pub fn keep_page(&self, page: &str) -> Result<()> {
        ensure!(PAGES.contains(&page), "{page:?}: not a page of the window ({})", PAGES.join(", "));
        crate::put_new(&self.page_file().context("there is no folder to keep it in")?, format!("{page}\n").as_bytes(), true)
    }

    fn page_file(&self) -> Option<PathBuf> {
        self.file.as_ref().map(|f| f.with_file_name("gui-page.txt"))
    }

    fn save(&self) -> Result<()> {
        let f = self.file.as_ref().context("there is no folder to keep it in")?;
        let vodka = self.vodka.as_ref().map(|v| v.display().to_string()).unwrap_or_default();
        crate::put_new(f, format!("{}\n{vodka}\n", self.layer.map_or("", Layer::id)).as_bytes(), true)
    }

    pub fn json(&self, env: Env) -> Value {
        let choices: Vec<Value> = Layer::ALL
            .into_iter()
            .map(|l| {
                let root = self.root_of(l, env).ok();
                json!({ "id": l.id(), "name": l.name(), "root": root, "found": root.as_deref().is_some_and(there) })
            })
            .collect();
        json!({ "id": self.layer.map(Layer::id), "name": self.layer.map(Layer::name), "root": self.root, "chosen": self.chosen(), "fixed": self.fixed, "choices": choices })
    }
}

/// Whether the launcher of a mods folder is there: that folder, or the one it goes in (a launcher that never had a mod has no mods folder yet).
fn there(root: &Path) -> bool {
    root.is_dir() || root.parent().is_some_and(Path::is_dir)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A folder with the four launchers in it, and the environment that finds the first three.
    pub(crate) fn world(name: &str) -> (PathBuf, impl Fn(&str) -> Option<OsString>) {
        let d = std::env::temp_dir().join(format!("vicerpf-launcher-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for l in ["victory", "larp", "darner", "games/vodka"] {
            std::fs::create_dir_all(d.join(l)).unwrap();
        }
        std::fs::write(d.join("games/vodka/VODKA.exe"), "x").unwrap();
        let local = d.clone();
        (d, move |k: &str| (k == "LOCALAPPDATA").then(|| local.clone().into_os_string()))
    }

    #[test]
    fn mods_then_layer_then_the_pick_then_victory() {
        let (d, env) = world("order");
        let file = d.join("vicerpf/gui-launcher.txt");
        let open = |mods: Option<PathBuf>, layer| Launcher::open(mods, layer, Some(file.clone()), &env).unwrap();
        // nothing saved: VIctory's folder, not picked
        let mut l = open(None, None);
        assert_eq!((l.root.clone(), l.layer, l.chosen(), l.fixed), (Some(d.join("victory").join("mods")), None, false, false));
        // each one picked is there at the next start
        for layer in [Layer::Victory, Layer::Larp, Layer::Darner] {
            assert_eq!(l.pick(layer, None, &env).unwrap(), None);
            l = open(None, None);
            assert_eq!((l.root.clone(), l.layer, l.chosen(), l.fixed), (Some(d.join(layer.id()).join("mods")), Some(layer), true, false));
        }
        // VODKA's folder is asked for once, and kept when another launcher is picked after it
        assert!(l.pick(Layer::Vodka, None, &env).is_err());
        assert_eq!(l.layer, Some(Layer::Darner), "a pick that failed changes nothing");
        let vodka = vodka_mods(&d.join("games").join("vodka")).unwrap();
        l.pick(Layer::Vodka, Some(vodka.clone()), &env).unwrap();
        assert_eq!(open(None, None).root, Some(vodka.clone()));
        l.pick(Layer::Larp, None, &env).unwrap();
        l = open(None, None);
        l.pick(Layer::Vodka, None, &env).unwrap();
        assert_eq!(l.root, Some(vodka.clone()));
        // --layer goes before the pick, --mods before both, and neither can be changed from the window
        let mut fixed = open(None, Some(Layer::Larp));
        assert_eq!((fixed.root.clone(), fixed.layer, fixed.fixed), (Some(d.join("larp").join("mods")), Some(Layer::Larp), true));
        assert!(fixed.pick(Layer::Darner, None, &env).unwrap_err().to_string().contains("--mods or --layer"));
        let m = open(Some(d.join("mine")), Some(Layer::Larp));
        assert_eq!((m.root.clone(), m.layer, m.chosen(), m.fixed), (Some(d.join("mine")), None, true, true));
        assert_eq!(open(None, Some(Layer::Vodka)).root, Some(vodka));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// VODKA's folder goes away while the window is open: it is no pick any more, and its folder is asked for again.
    #[test]
    fn a_vodka_folder_that_is_gone_is_asked_for_again() {
        let (d, env) = world("gone");
        let mut l = Launcher::open(None, None, None, &env).unwrap();
        let (v, away) = (d.join("games").join("vodka"), d.join("games").join("away"));
        l.pick(Layer::Vodka, Some(vodka_mods(&v).unwrap()), &env).unwrap();
        assert!(l.chosen());
        std::fs::rename(&v, &away).unwrap();
        assert!(!l.chosen());
        assert!(l.root_of(Layer::Vodka, &env).is_err());
        assert!(l.json(&env)["choices"][3]["root"].is_null());
        l.pick(Layer::Larp, None, &env).unwrap();
        assert!(l.pick(Layer::Vodka, None, &env).is_err());
        assert_eq!((l.layer, l.chosen()), (Some(Layer::Larp), true));
        std::fs::rename(&away, &v).unwrap();
        l.pick(Layer::Vodka, None, &env).unwrap();
        assert!(l.chosen());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_page_is_kept() {
        let (d, env) = world("page");
        let open = || Launcher::open(None, None, Some(d.join("vicerpf/gui-launcher.txt")), &env).unwrap();
        assert_eq!(open().page(), "player");
        for p in ["files", "player", "files"] {
            open().keep_page(p).unwrap();
            assert_eq!(open().page(), p);
        }
        assert!(open().keep_page("../x").is_err());
        assert_eq!(open().page(), "files");
        std::fs::write(d.join("vicerpf/gui-page.txt"), "\u{0}?").unwrap();
        assert_eq!(open().page(), "player");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_broken_pick_counts_as_none() {
        let (d, env) = world("broken");
        let file = d.join("gui-launcher.txt");
        let open = || Launcher::open(None, None, Some(file.clone()), &env).unwrap();
        let gone = d.join("nowhere").join("mods").display().to_string();
        for text in [String::new(), "steam\n".into(), "vodka\n".into(), "vodka\nmods\n".into(), format!("vodka\n{gone}\n"), format!("vodka\n{}\n", d.join("larp").join("mods").display())] {
            std::fs::write(&file, &text).unwrap();
            let l = open();
            assert_eq!((l.root.clone(), l.chosen()), (Some(d.join("victory").join("mods")), false), "{text:?}");
        }
        std::fs::write(&file, [0xff, 0xfe, 0, 1]).unwrap();
        assert!(!open().chosen());
        // a launcher that is gone, and one that is there without a mods folder yet
        std::fs::write(&file, "larp\n\n").unwrap();
        assert!(open().chosen());
        std::fs::remove_dir_all(d.join("larp")).unwrap();
        assert!(!open().chosen());
        // the file cannot be written: the pick holds, and the reason is given
        let mut l = Launcher::open(None, None, Some(d.join("darner")), &env).unwrap();
        assert!(l.pick(Layer::Victory, None, &env).unwrap().is_some());
        assert!(l.chosen());
        // no launcher folder can be named at all (Linux): the window still opens, and VODKA can be picked
        let none = |_: &str| None;
        let mut l = Launcher::open(None, None, None, &none).unwrap();
        assert_eq!((l.root.clone(), l.chosen()), (None, false));
        assert!(l.pick(Layer::Larp, None, &none).is_err());
        l.pick(Layer::Vodka, Some(vodka_mods(&d.join("games").join("vodka")).unwrap()), &none).unwrap();
        assert!(l.chosen());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn vodkas_folder_is_the_one_with_vodka_exe() {
        let (d, _) = world("vodka");
        let v = d.join("games").join("vodka");
        assert_eq!(vodka_mods(&v).unwrap(), v.join("mods"));
        assert_eq!(vodka_mods(&v.join("mods")).unwrap(), v.join("mods"));
        assert_eq!(vodka_mods(&v.join("vodka.exe")).unwrap(), v.join("mods"));
        assert_eq!(vodka_mods(Path::new(&format!(" \"{}\" ", v.display()))).unwrap(), v.join("mods"));
        assert!(vodka_mods(&v.join("other")).is_err());
        assert!(vodka_mods(&d).unwrap_err().to_string().contains("no vodka.exe"));
        assert!(vodka_mods(Path::new("vodka")).unwrap_err().to_string().contains("whole path"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
