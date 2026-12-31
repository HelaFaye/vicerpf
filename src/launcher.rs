//! The launcher `vicerpf gui` installs mods for: `--mods`, else `--layer`, else the one picked in the window
//! (`gui-launcher.txt` beside the name list), else VIctory's folder, which the window then does not call picked.
//! Only the window reads the picked one. The command line keeps its default.

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::mods::{layer_root, left_behind, Layer};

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
    /// The mods folder beside darner.exe, for a person who picked that one over darner's own place.
    darner: Option<PathBuf>,
    /// Where the pick is kept; None where there is no place for it.
    file: Option<PathBuf>,
}

/// The window's pages.
const PAGES: [&str; 2] = ["player", "files"];

/// The program of a launcher whose mods folder can be the one beside it, picked in the window.
pub fn program(layer: Layer) -> Option<&'static str> {
    match layer {
        Layer::Vodka => Some("vodka.exe"),
        Layer::Darner => Some("darner.exe"),
        _ => None,
    }
}

/// Whether `dir` holds the launcher's program (in any case, on any system).
fn has(layer: Layer, dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|d| d.flatten().any(|e| program(layer).is_some_and(|p| e.file_name().eq_ignore_ascii_case(p))))
}

/// The mods folder beside a launcher's program, from what the person chose: the folder with the program, that file, or the mods
/// folder beside it.
pub fn mods_beside(layer: Layer, chosen: &Path) -> Result<PathBuf> {
    let exe = program(layer).context("this launcher's mods folder has one place")?;
    let dir = PathBuf::from(chosen.to_string_lossy().trim().trim_matches('"'));
    ensure!(dir.is_absolute(), "give the whole path of the folder with {exe} in it");
    if has(layer, &dir) {
        return Ok(dir.join("mods"));
    }
    if let Some(up) = dir.parent().filter(|p| has(layer, p)) {
        if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case(exe)) {
            return Ok(up.join("mods"));
        }
        if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("mods")) {
            return Ok(dir);
        }
    }
    bail!("there is no {exe} in {}: choose the folder {} is in", dir.display(), layer.name())
}

impl Launcher {
    pub fn open(mods: Option<PathBuf>, layer: Option<Layer>, file: Option<PathBuf>, env: Env) -> Result<Launcher> {
        let mut l = Launcher { root: None, layer: None, fixed: false, vodka: None, darner: None, file };
        // line 1 the launcher, line 2 VODKA's mods folder, line 3 the one beside darner.exe; a file that says anything else is no pick
        let text = l.file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let mut lines = text.lines().map(str::trim);
        let mut saved = lines.next().and_then(Layer::from_id);
        let mut folder = |layer| lines.next().filter(|m| !m.is_empty()).map(PathBuf::from).map(|m| Some(m).filter(|m| m.is_absolute() && beside(layer, m)));
        l.vodka = folder(Layer::Vodka).flatten();
        let own = folder(Layer::Darner);
        if saved == Some(Layer::Darner) && own == Some(None) {
            // the folder picked for darner is gone: asked again, so nothing goes into another one unseen
            saved = None;
        }
        l.darner = own.flatten();
        if let Some(m) = mods {
            (l.root, l.fixed) = (Some(m), true);
        } else if let Some(layer) = layer {
            (l.root, l.layer, l.fixed) = (Some(l.root_of(layer, env)?), Some(layer), true);
        } else if let Some((layer, root)) = saved.and_then(|s| Some((s, l.root_of(s, env).ok()?))).filter(|(s, r)| found(*s, r, env)) {
            (l.root, l.layer) = (Some(root), Some(layer));
        } else {
            l.root = layer_root(Layer::Victory, env).ok();
        }
        Ok(l)
    }

    /// The mods folder that was picked for a launcher.
    fn picked(&self, layer: Layer) -> Option<&PathBuf> {
        match layer {
            Layer::Vodka => self.vodka.as_ref(),
            Layer::Darner => self.darner.as_ref(),
            _ => None,
        }
    }

    /// The same, while the launcher's program is still beside it.
    fn own(&self, layer: Layer) -> Option<PathBuf> {
        self.picked(layer).filter(|m| beside(layer, m)).cloned()
    }

    /// Whether it is known which launcher this is for. A folder that was picked and went away since is asked for again.
    pub fn chosen(&self) -> bool {
        self.fixed || self.layer.is_some_and(|l| self.picked(l).is_none() || self.picked(l) != self.root.as_ref() || self.own(l).is_some())
    }

    /// The mods folder of a launcher; VODKA's is an error until its folder was picked.
    pub fn root_of(&self, layer: Layer, env: Env) -> Result<PathBuf> {
        match (layer, layer_root(layer, env)) {
            (Layer::Vodka, Err(e)) => self.own(layer).ok_or(e),
            (Layer::Darner, root) => self.own(layer).map_or(root, Ok),
            (_, root) => root,
        }
    }

    /// darner's mods folder is its usual one again.
    pub fn usual(&mut self) {
        self.darner = None;
    }

    /// Take the launcher picked in the window and keep it for the next start. `folder`: the mods folder beside VODKA or darner, when
    /// it was asked for. Gives why it could not be kept, if so: it holds until the window closes all the same.
    pub fn pick(&mut self, layer: Layer, folder: Option<PathBuf>, env: Env) -> Result<Option<String>> {
        ensure!(!self.fixed, "vicerpf was started with --mods or --layer, so the mods folder stays that one. Start it without them to pick a launcher here");
        let root = match folder.filter(|_| program(layer).is_some()) {
            Some(m) => {
                *(if layer == Layer::Vodka { &mut self.vodka } else { &mut self.darner }) = Some(m.clone());
                m
            }
            None => self.root_of(layer, env)?,
        };
        if layer == Layer::Darner {
            // one that is gone is not what was picked now
            self.darner = self.own(layer);
        }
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
        let [vodka, darner] = [&self.vodka, &self.darner].map(|m| m.as_ref().map(|v| format!("{}\n", v.display())).unwrap_or_default());
        // (an older vicerpf reads the first two lines)
        let vodka = if vodka.is_empty() { "\n".into() } else { vodka };
        crate::put_new(f, format!("{}\n{vodka}{darner}", self.layer.map_or("", Layer::id)).as_bytes(), true)
    }

    pub fn json(&self, env: Env) -> Value {
        let choices: Vec<Value> = Layer::ALL
            .into_iter()
            .map(|l| {
                let root = self.root_of(l, env).ok();
                json!({ "id": l.id(), "name": l.name(), "root": root.as_ref().map(crate::shown), "found": root.as_deref().is_some_and(|r| found(l, r, env)) })
            })
            .collect();
        let darner = self.layer == Some(Layer::Darner);
        // `own`: the folder in use is the one picked beside darner.exe
        let own = darner && self.root.is_some() && self.root == self.darner;
        let warning = self.root.as_deref().filter(|_| darner).and_then(|r| left_behind(r, env));
        json!({ "id": self.layer.map(Layer::id), "name": self.layer.map(Layer::name), "root": self.root.as_ref().map(crate::shown), "chosen": self.chosen(), "fixed": self.fixed, "own": own, "warning": warning, "choices": choices })
    }
}

/// Whether a launcher's program is beside this mods folder.
fn beside(layer: Layer, mods: &Path) -> bool {
    mods.parent().is_some_and(|d| has(layer, d))
}

/// Whether the launcher of a mods folder is there: that folder, or the one it goes in (a launcher that never had a mod has no mods
/// folder yet). darner with its data moved may have neither.
fn found(layer: Layer, root: &Path, env: Env) -> bool {
    root.is_dir() || root.parent().is_some_and(Path::is_dir) || (layer == Layer::Darner && env("DARNER_HOME").is_some_and(|h| !h.is_empty() && Path::new(&h).is_dir()))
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
        let vodka = mods_beside(Layer::Vodka, &d.join("games").join("vodka")).unwrap();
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

    /// The mods folder beside darner.exe is used once it was picked, also at the next start and after another launcher. Without a
    /// pick, and back from it, it is darner's usual one.
    #[test]
    fn the_folder_beside_darner_is_kept() {
        let (d, env) = world("darner");
        let file = d.join("vicerpf/gui-launcher.txt");
        let open = |layer| Launcher::open(None, layer, Some(file.clone()), &env).unwrap();
        let (apps, usual) = (d.join("apps"), d.join("darner").join("mods"));
        std::fs::create_dir_all(&apps).unwrap();
        assert!(mods_beside(Layer::Darner, &apps).unwrap_err().to_string().contains("no darner.exe"));
        std::fs::write(apps.join("Darner.exe"), "x").unwrap();
        let own = mods_beside(Layer::Darner, &apps).unwrap();
        assert_eq!(own, apps.join("mods"));
        let mut l = open(None);
        l.pick(Layer::Darner, None, &env).unwrap();
        assert_eq!((l.root.clone(), l.json(&env)["own"].as_bool()), (Some(usual.clone()), Some(false)), "nobody picked it");
        l.pick(Layer::Darner, Some(own.clone()), &env).unwrap();
        for l in [&l, &open(None), &open(Some(Layer::Darner))] {
            assert_eq!((l.root.clone(), l.chosen(), l.json(&env)["own"].as_bool()), (Some(own.clone()), true, Some(true)));
        }
        // with VODKA's kept beside it
        l.pick(Layer::Vodka, Some(mods_beside(Layer::Vodka, &d.join("games").join("vodka")).unwrap()), &env).unwrap();
        l = open(None);
        assert_eq!(l.root, Some(d.join("games").join("vodka").join("mods")));
        l.pick(Layer::Darner, None, &env).unwrap();
        assert_eq!(l.root, Some(own.clone()));
        // it goes away: asked again, while the window is open and at the next start
        std::fs::rename(&apps, d.join("away")).unwrap();
        assert!(!l.chosen() && !open(None).chosen());
        assert_eq!(l.json(&env)["choices"][2]["root"], json!(crate::shown(&usual)));
        std::fs::rename(d.join("away"), &apps).unwrap();
        assert!(l.chosen() && open(None).chosen());
        l.usual();
        l.pick(Layer::Darner, None, &env).unwrap();
        for l in [&l, &open(None)] {
            assert_eq!((l.root.clone(), l.chosen(), l.json(&env)["own"].as_bool()), (Some(usual.clone()), true, Some(false)));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// darner with its data moved: the mods folder stays the usual one, darner counts as found, and the pick is kept.
    #[test]
    fn darner_with_its_data_moved_keeps_its_mods_folder() {
        let (d, env) = world("moved");
        std::fs::remove_dir_all(d.join("darner")).unwrap();
        std::fs::create_dir_all(d.join("home")).unwrap();
        let set = |k: &str| if k == "DARNER_HOME" { Some(d.join("home").into_os_string()) } else { env(k) };
        let open = || Launcher::open(None, None, Some(d.join("gui-launcher.txt")), &set).unwrap();
        let mut l = open();
        assert_eq!(l.json(&set)["choices"][2]["found"], json!(true));
        l.pick(Layer::Darner, None, &set).unwrap();
        for l in [l, open()] {
            assert_eq!((l.root.clone(), l.chosen()), (Some(d.join("darner").join("mods")), true));
            assert!(l.json(&set)["warning"].is_null());
        }
        // a mod that 0.18.0 put in the other folder
        std::fs::create_dir_all(d.join("home/mods/vicerpf")).unwrap();
        std::fs::write(d.join("home/mods/vicerpf/mods.json"), r#"{ "mods": [{ "name": "old one", "build": "1", "files": ["a.rpf/x"] }] }"#).unwrap();
        assert!(open().json(&set)["warning"].as_str().unwrap().contains("old one"));
        assert!(Launcher::open(None, Some(Layer::Larp), None, &set).unwrap().json(&set)["warning"].is_null());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// VODKA's folder goes away while the window is open: it is no pick any more, and its folder is asked for again.
    #[test]
    fn a_vodka_folder_that_is_gone_is_asked_for_again() {
        let (d, env) = world("gone");
        let mut l = Launcher::open(None, None, None, &env).unwrap();
        let (v, away) = (d.join("games").join("vodka"), d.join("games").join("away"));
        l.pick(Layer::Vodka, Some(mods_beside(Layer::Vodka, &v).unwrap()), &env).unwrap();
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
        l.pick(Layer::Vodka, Some(mods_beside(Layer::Vodka, &d.join("games").join("vodka")).unwrap()), &none).unwrap();
        assert!(l.chosen());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn vodkas_folder_is_the_one_with_vodka_exe() {
        let (d, _) = world("vodka");
        let v = d.join("games").join("vodka");
        assert_eq!(mods_beside(Layer::Vodka, &v).unwrap(), v.join("mods"));
        assert_eq!(mods_beside(Layer::Vodka, &v.join("mods")).unwrap(), v.join("mods"));
        assert_eq!(mods_beside(Layer::Vodka, &v.join("vodka.exe")).unwrap(), v.join("mods"));
        assert_eq!(mods_beside(Layer::Vodka, Path::new(&format!(" \"{}\" ", v.display()))).unwrap(), v.join("mods"));
        assert!(mods_beside(Layer::Vodka, &v.join("other")).is_err());
        assert!(mods_beside(Layer::Vodka, &d).unwrap_err().to_string().contains("no vodka.exe"));
        assert!(mods_beside(Layer::Vodka, Path::new("vodka")).unwrap_err().to_string().contains("whole path"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
