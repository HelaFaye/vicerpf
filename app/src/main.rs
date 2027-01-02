//! vicerpf's native app (plan.md 4c), on egui. Its backend is `vicerpf gui <game> --serve` (backend.rs): the
//! window draws, vicerpf reads the package.
//!
//!     vicerpf-app [<game folder>]
//!     vicerpf-app --week-one <list.jsonl> [<pictures folder>] [--auto <report.txt>]
//!
//! The game folder is the argument, else VICERPF_GAME_DIR, else the one chosen last time (app.json in the vicerpf
//! data folder), else asked for in the window, with a folder picker. The window opens on the Player tab, or on Browse when another tab
//! was picked last. For checks,
//! VICERPF_APP_TAB (player, browse, sound, map, changes, tools) picks the first tab, VICERPF_APP_SOUND opens a sound pack, VICERPF_APP_OPEN an
//! entry in Browse, and VICERPF_APP_MODS gives the backend another mods folder (a scratch one). Its texts come in
//! the languages vicerpf has (src/lang, and a user's own file in <data folder>\lang), by their English text.

// no console window: the app is started by a double click (its backend is started without one too)
#![cfg_attr(windows, windows_subsystem = "windows")]

mod backend;
mod browse;
mod changes;
mod fonts;
mod map;
mod model;
mod names;
mod player;
mod search;
mod sound;
mod tools;
mod weekone;
mod world;

use backend::{Backend, State};
use eframe::egui;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long after a click on the window's X the window says why it is still open, and from when on another click closes it anyway.
const SAYS: Duration = Duration::from_millis(400);
const AGAIN: Duration = Duration::from_secs(5);

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Player,
    Browse,
    Sound,
    Map,
    Changes,
    Tools,
    World,
}

/// The window's texts in the language chosen, by their English text (English: none).
#[derive(Default)]
pub struct Texts(HashMap<String, String>);

impl Texts {
    pub fn t<'a>(&'a self, english: &'a str) -> &'a str {
        self.0.get(english).map_or(english, String::as_str)
    }
}

struct App {
    game: String,
    backend: Option<Backend>,
    tab: Tab,
    texts: Texts,
    /// the languages (code, name, machine-made), once the backend is ready
    langs: Vec<(String, String, bool)>,
    lang: String,
    browse: browse::BrowseView,
    sound: sound::SoundView,
    map: map::MapView,
    changes: changes::ChangesView,
    tools: tools::ToolsView,
    world: world::WorldView,
    /// an entry another tab asked Browse to show
    goto: Option<search::Goto>,
    /// where the settings are kept (None: nowhere)
    settings: Option<PathBuf>,
    /// the tab picked last is not the Player tab: the next start opens on Browse
    files: bool,
    /// the settings were kept for the next start
    saved: bool,
    /// the tab of the frame before
    drawn: Option<Tab>,
    names: names::NamesLine,
    /// when the window's X was clicked
    closing: Option<Instant>,
    /// since then: what has to be said before the window goes, and whether the server has ended
    unfinished: Vec<String>,
    ended: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext, game: Option<PathBuf>) -> App {
        fonts::set(&cc.egui_ctx, "en");
        if let Some(r) = &cc.wgpu_render_state {
            let _ = map::WINDOW_FORMAT.set(r.target_format);
        }
        let mut app = App::start(game);
        app.open_on(settings(), std::env::var_os("VICERPF_APP_TAB").is_some());
        app
    }

    /// Settings are kept in the file `settings`, and the window opens on the tab it says. `picked`: the first tab was chosen for it.
    fn open_on(&mut self, settings: Option<PathBuf>, picked: bool) {
        self.files = kept(settings.as_deref())["tab"] == "files";
        self.settings = settings;
        if !picked && !self.files {
            self.tab = Tab::Player;
        }
    }

    fn start(game: Option<PathBuf>) -> App {
        let mut app = App { game: game.as_ref().map(|g| g.display().to_string()).unwrap_or_default(), backend: None, tab: match std::env::var("VICERPF_APP_TAB").as_deref() {
                Ok("player") => Tab::Player,
                Ok("sound") => Tab::Sound,
                Ok("map") => Tab::Map,
                Ok("changes") => Tab::Changes,
                Ok("tools") => Tab::Tools,
                Ok("world") => Tab::World,
                _ => Tab::Browse,
            }, texts: Texts::default(), langs: Vec::new(), lang: "en".into(), browse: Default::default(), sound: Default::default(), map: Default::default(), changes: Default::default(), tools: Default::default(), world: Default::default(), goto: std::env::var("VICERPF_APP_OPEN").ok().map(Into::into), settings: None, files: false, saved: false, drawn: None, names: Default::default(), closing: None, unfinished: Vec::new(), ended: false };
        if let Some(g) = game {
            app.backend = Some(Backend::start(&g));
        }
        app
    }

    fn set_lang(&mut self, ctx: &egui::Context, code: &str) {
        let Some(b) = &self.backend else { return };
        self.lang = code.to_string();
        fonts::set(ctx, code);
        self.texts = Texts(match b.json(&format!("/api/lang?l={}", backend::enc(code))) {
            Ok(serde_json::Value::Object(m)) => m.into_iter().filter_map(|(k, v)| Some((k, v.as_str()?.to_string()))).collect(),
            _ => HashMap::new(),
        });
    }

    /// Starts vicerpf on the folder that was typed. What the tabs hold came from the one before it, so they read everything again.
    fn open_game(&mut self) {
        drop(self.backend.take()); // the old server ends first
        self.forget();
        self.backend = Some(Backend::start(Path::new(self.game.trim())));
    }

    fn forget(&mut self) {
        (self.browse, self.sound, self.map, self.world, self.tools, self.names) = Default::default();
        self.changes.forget(&self.texts);
    }

    /// Asks for the game folder until the backend starts.
    fn choose_game(&mut self, ui: &mut egui::Ui) {
        ui.heading(self.texts.t("Choose the game folder"));
        ui.label(self.texts.t("The folder that holds the game's archives (common.rpf, data.rpf and the rest)."));
        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut self.game);
            if ui.button(self.texts.t("Browse…")).clicked() {
                if let Some(d) = rfd::FileDialog::new().set_title(self.texts.t("Choose the game folder")).pick_folder() {
                    self.game = d.display().to_string();
                }
            }
            if ui.button(self.texts.t("Open")).clicked() && !self.game.trim().is_empty() {
                self.open_game();
            }
        });
    }
}

impl eframe::App for App {
    // also called while the window is minimized
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.closes(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl App {
    /// The window's X. The server finishes the change it is making to the mods, and the window stays open until then to say so. Clicked
    /// again after `AGAIN`, the window goes and the server finishes alone. The app never stops it. With zips that are not installed
    /// the window names them and stays until the next click.
    fn closes(&mut self, ctx: &egui::Context) {
        let asked = ctx.input(|i| i.viewport().close_requested());
        if asked && self.closing.is_none() {
            self.closing = Some(Instant::now());
            self.changes.closing(&self.texts);
        }
        let Some(since) = self.closing else { return };
        self.ended = self.backend.as_mut().is_none_or(Backend::close);
        self.unfinished = self.changes.unfinished(&self.texts);
        let said = !self.unfinished.is_empty();
        if !asked && self.ended && !said && !self.changes.sending() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if asked && (!self.ended && since.elapsed() < AGAIN || said && since.elapsed() < SAYS) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        let state = self.backend.as_ref().map(Backend::state);
        // a zip is a mod wherever it is dropped and whenever, also on an entry: no tab gets to see that drop. On the Player tab
        // everything else is one too, for GTA V
        if let Some(files) = dropped_mods(ui.ctx(), self.tab == Tab::Player) {
            if self.changes.take(files, &self.texts) {
                self.tab = Tab::Player;
            } else if self.tab != Tab::Player {
                self.tab = Tab::Changes;
            }
        }
        // a server that still reads the archives changes nothing and ends at once
        let (said, works) = (!self.unfinished.is_empty(), !self.ended && matches!(state, Some(State::Ready)));
        if let Some(since) = self.closing.filter(|c| said || c.elapsed() >= SAYS && matches!(state, Some(State::Ready))) {
            egui::CentralPanel::default().show(ui, |ui| {
                if works || !said {
                    ui.spinner();
                    ui.label(self.texts.t(if said { "vicerpf is finishing the change to your mods." } else { "vicerpf is finishing the change to your mods. This window closes when it is done." }));
                    if since.elapsed() >= AGAIN {
                        ui.label(self.texts.t("This can take some minutes. Don't start the game until it is done. If you close the window again, vicerpf goes on without it."));
                    }
                }
                for s in &self.unfinished {
                    ui.label(s);
                }
                if said && !works {
                    ui.label(self.texts.t("Close the window again to leave. You can install them the next time."));
                }
            });
            return;
        }
        match state {
            None => {
                egui::CentralPanel::default().show(ui, |ui| {
                    self.choose_game(ui);
                    self.changes.all_waiting_ui(ui, &self.texts);
                });
                return;
            }
            Some(State::Starting(line)) => {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.spinner();
                    ui.label(format!("{} {}", self.texts.t("Reading the archives:"), line));
                    self.changes.all_waiting_ui(ui, &self.texts);
                });
                ui.ctx().request_repaint_after(Duration::from_millis(200));
                return;
            }
            Some(State::Failed(why)) => {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.colored_label(egui::Color32::LIGHT_RED, why);
                    self.choose_game(ui);
                    self.changes.all_waiting_ui(ui, &self.texts);
                });
                return;
            }
            Some(State::Unfit(why)) => {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.colored_label(egui::Color32::LIGHT_RED, why);
                    if ui.button(self.texts.t("Try again")).clicked() {
                        self.open_game();
                    }
                    self.changes.all_waiting_ui(ui, &self.texts);
                });
                return;
            }
            Some(State::Ready) => {
                if !std::mem::replace(&mut self.saved, true) {
                    remember(self.settings.as_deref(), self.game.trim(), self.files);
                }
            }
        }
        if self.langs.is_empty() {
            if let Some(Ok(serde_json::Value::Array(l))) = self.backend.as_ref().map(|b| b.json("/api/langs")) {
                self.langs = l.iter().filter_map(|v| Some((v["code"].as_str()?.to_string(), v["name"].as_str()?.to_string(), v["machine"].as_bool().unwrap_or(false)))).collect();
                self.langs.sort_by_key(|l| l.0 != "en");
            }
        }
        let (mut lang, was) = (None, self.tab);
        egui::Panel::top("tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Player, self.texts.t("Player"));
                ui.selectable_value(&mut self.tab, Tab::Browse, self.texts.t("Browse"));
                ui.selectable_value(&mut self.tab, Tab::Sound, self.texts.t("Sound"));
                ui.selectable_value(&mut self.tab, Tab::Map, self.texts.t("Map"));
                ui.selectable_value(&mut self.tab, Tab::World, self.texts.t("World"));
                ui.selectable_value(&mut self.tab, Tab::Changes, self.texts.t("Changes"));
                ui.selectable_value(&mut self.tab, Tab::Tools, self.texts.t("Tools"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let shown = self.langs.iter().find(|l| l.0 == self.lang).map_or(self.lang.clone(), |l| l.1.clone());
                    egui::ComboBox::from_id_salt("lang").height(500.0).selected_text(shown).show_ui(ui, |ui| {
                        for (code, name, machine) in &self.langs {
                            let label = if *machine { format!("{name} ({})", self.texts.t("machine-made")) } else { name.clone() };
                            if ui.selectable_label(*code == self.lang, label).clicked() {
                                lang = Some(code.clone());
                            }
                        }
                    });
                    ui.label(self.texts.t("Language"));
                });
            });
        });
        if self.tab != was && self.files != (self.tab != Tab::Player) {
            self.files = !self.files;
            // kept with the next frame
            self.saved = false;
        }
        if let Some(code) = lang {
            self.set_lang(ui.ctx(), &code);
        }
        let b = self.backend.as_ref().unwrap();
        let idle = self.browse.idle(ui.ctx(), b, &self.texts);
        if self.names.ui(ui, b, &self.texts, self.browse.typed(), idle) {
            // new names are in, and with them other paths: what was read with the old ones is read again
            (self.sound, self.map, self.world) = Default::default();
            self.browse.names_shown();
            self.changes.names_shown();
            self.tools.names_shown();
        }
        // the server takes nothing any more once the window closes
        if self.closing.is_none() {
            self.changes.install_next(ui.ctx(), b, &self.texts);
            if self.changes.gta5_news() {
                self.tab = Tab::Player;
            }
        }
        if self.drawn.replace(self.tab) != Some(self.tab) {
            self.changes.left();
        }
        let (gone, left) = self.changes.removed();
        for f in gone {
            self.browse.removed(b, &f, left);
        }
        if let Some(p) = self.goto.take() {
            self.browse.open(b, p);
            self.tab = Tab::Browse;
        }
        if self.names.showing() {
            egui::CentralPanel::default().show(ui, |ui| ui.spinner());
            return;
        }
        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Player => self.changes.player_ui(ui, b, &self.texts),
            Tab::Browse => {
                if self.browse.ui(ui, b, &self.texts) {
                    // the job and its log are shown there
                    self.tools.build_index(b);
                    self.tab = Tab::Tools;
                }
            }
            Tab::Sound => self.sound.ui(ui, b, &self.texts, &mut self.browse.staged),
            Tab::Map => self.map.ui(ui, b, &self.texts),
            Tab::Changes => self.changes.ui(ui, b, &self.texts, &mut self.goto),
            Tab::Tools => self.tools.ui(ui, b, &self.texts, &mut self.goto),
            Tab::World => self.world.ui(ui, b, &self.texts),
        });
    }
}

/// The files dropped on the window when one of them is a zip, or whatever they are when `all`: taken out of what the tabs are given.
fn dropped_mods(ctx: &egui::Context, all: bool) -> Option<Vec<PathBuf>> {
    ctx.input_mut(|i| {
        let files: Vec<PathBuf> = i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect();
        // a folder can be called x.zip
        files.iter().any(|p| all || changes::is_zip(p) && !p.is_dir()).then(|| {
            i.raw.dropped_files.clear();
            files
        })
    })
}

/// The app's settings file: app.json in the vicerpf data folder (%LOCALAPPDATA%\vicerpf, ~/.local/share/vicerpf).
fn settings() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("vicerpf").join("app.json"))
}

/// Writes `bytes` as the file `p`: beside it first, then in its place. When that fails, a file that was at `p` is as it was.
pub(crate) fn put(p: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // a link stays one: the file it names is replaced
    let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if std::fs::metadata(&p).is_ok_and(|m| m.permissions().readonly()) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let mut tmp = p.as_os_str().to_owned();
    tmp.push(format!(".{}.partial", std::process::id()));
    let mut f = std::fs::File::create_new(&tmp)?;
    let done = f.write_all(bytes);
    drop(f);
    let done = done.and_then(|()| std::fs::rename(&tmp, &p));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// What the settings file holds; null when there is none.
fn kept(settings: Option<&Path>) -> serde_json::Value {
    settings.and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The game folder chosen last time, when it is still there.
fn remembered() -> Option<PathBuf> {
    Some(PathBuf::from(kept(settings().as_deref())["game"].as_str()?)).filter(|p| p.is_dir())
}

/// Keeps the game folder and which tab to open on for the next start (a failure to write it only loses that).
fn remember(settings: Option<&Path>, game: &str, files: bool) {
    if let Some(p) = settings {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, serde_json::json!({ "game": game, "tab": if files { "files" } else { "player" } }).to_string());
    }
}

/// The window and taskbar icon, assets/icon-256.png (assets/src/icon.py makes it).
fn icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon-256.png")).expect("assets/icon-256.png is a PNG")
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--week-one") {
        return weekone::run(args[1..].to_vec());
    }
    let game = args.first().map(PathBuf::from).or_else(|| std::env::var_os("VICERPF_GAME_DIR").map(PathBuf::from)).or_else(remembered);
    let mut opts = eframe::NativeOptions::default();
    opts.viewport = egui::ViewportBuilder::default().with_inner_size([1400.0, 900.0]).with_title("vicerpf").with_icon(icon());
    let ended = eframe::run_native("vicerpf-app", opts, Box::new(move |cc| Ok(Box::new(App::new(cc, game)))));
    // nobody sees what a program without a console prints (on Linux it was started from one, or its desktop keeps the text)
    #[cfg(not(target_os = "linux"))]
    if let Err(e) = &ended {
        rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("vicerpf").set_description(no_window(&e.to_string())).show();
    }
    ended
}

/// What to do when the app gets no window from the graphics driver.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn no_window(why: &str) -> String {
    let other = if cfg!(windows) { "vicerpf.exe" } else { "vicerpf gui" };
    format!("The window could not be opened: {why}.\n\nThis app needs a working graphics driver. {other} opens the other window, and that one works without.")
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn a_saved_file_is_replaced_whole_and_a_read_only_one_stays() {
        let dir = std::env::temp_dir().join(format!("vicerpf-app-put-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.glb");
        super::put(&p, b"one").unwrap();
        super::put(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        let was = std::fs::metadata(&p).unwrap().permissions();
        let mut ro = was.clone();
        ro.set_readonly(true);
        std::fs::set_permissions(&p, ro).unwrap();
        assert!(super::put(&p, b"three").is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        std::fs::set_permissions(&p, was).unwrap();
        // nothing else is left beside it
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[derive(Debug)]
    pub struct File(pub std::path::PathBuf);

    impl eframe::egui::DroppedFile for File {
        fn path(&self) -> &std::path::Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            unreachable!()
        }
    }

    /// A drop with a zip in it is a mod and no tab sees it, and so is any drop on the Player tab. Another one stays the tabs' own.
    #[test]
    fn a_dropped_zip_is_a_mod() {
        use eframe::egui;
        for (names, player, zip) in [(&["a.bin", "b.ZIP"][..], false, true), (&["a.bin", "zip"], false, false), (&["a.bin", "zip"], true, true), (&[], false, false), (&[], true, false)] {
            let raw = egui::RawInput { dropped_files: names.iter().map(|n| std::sync::Arc::new(File(n.into())) as _).collect(), ..Default::default() };
            let mut got = None;
            let mut o = egui::Context::default().run_ui(raw, |ui| got = Some((super::dropped_mods(ui.ctx(), player), ui.input(|i| i.raw.dropped_files.len()))));
            o.textures_delta.clear(); // nothing draws them here
            let all: Vec<std::path::PathBuf> = names.iter().map(Into::into).collect();
            assert_eq!(got, Some(if zip { (Some(all), 0) } else { (None, names.len()) }));
        }
    }

    /// Every text the window hands to `Texts::t` is in src/lang: one that is not stays English in every language, and nothing says so.
    /// (The server's test `every_language_translates_every_text` compares the other languages with en.json.)
    #[test]
    fn every_text_is_in_the_language_files() {
        let en: serde_json::Value = serde_json::from_str(include_str!("../../src/lang/en.json")).unwrap();
        let mut texts: Vec<(String, String)> = Vec::new();
        for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
            let (file, s) = (f.as_ref().unwrap().file_name().into_string().unwrap(), std::fs::read_to_string(f.unwrap().path()).unwrap().replace("\r\n", "\n"));
            let s = s.split("mod tests {\n").next().unwrap();
            // `s` and `named` are changes.rs's short names for it
            for call in [".t(", " s(", " named("] {
                for after in s.split(call).skip(1).filter_map(|a| a.trim_start().strip_prefix('"')) {
                    let mut end = 0;
                    while !after[end..].starts_with('"') {
                        end += if after[end..].starts_with('\\') { 2 } else { after[end..].chars().next().unwrap().len_utf8() };
                    }
                    texts.push((file.clone(), serde_json::from_str(&format!("\"{}\"", &after[..end])).unwrap()));
                }
            }
        }
        assert!(texts.len() > 150, "{} texts", texts.len());
        // the ones it is handed from a list, and what the server calls an entry
        use crate::browse::Kind::*;
        let mut more = |file: &str, l: &[&str]| texts.extend(l.iter().map(|t| (file.to_string(), t.to_string())));
        more("map.rs", &crate::map::LAYERS);
        more("map.rs", &["1", "x y"].map(|c| crate::map::parse_coordinates(c).unwrap_err()));
        more("world.rs", &crate::world::KINDS.map(|k| k.1));
        crate::names::WAYS.iter().for_each(|w| more("names.rs", &[w.1, w.2]));
        crate::tools::JOBS.iter().for_each(|j| more("tools.rs", &[j.0, j.2]));
        more("browse.rs", &[Textures, Table, Xml, Model, Audio, Text, Binary].map(crate::browse::kind_name));
        more("src/gui.rs", &["texture store", "compiled game data (PSIN)", "menu or HUD layout (RBF0)", "game data (PSO resource)"]);
        more("src/gta5texts.rs", &[crate::changes::gta5::say::MANY_CARS]);
        more("src/gta5texts.rs", &crate::changes::gta5::say::all().collect::<Vec<_>>());
        let missing: Vec<_> = texts.iter().filter(|t| en["texts"][&t.1].is_null()).collect();
        assert!(missing.is_empty(), "not in src/lang/en.json: {missing:?}");
    }
}
