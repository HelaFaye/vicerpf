//! Changes: the staged files, building and installing a mod from them, the installed mods (order, uninstall), the
//! mod loader, mods that were downloaded (/api/install), and the launcher whose mods folder they go to. As the old window's Changes panel (/api/staged, /api/unstage,
//! /api/build, /api/mods, /api/order, /api/uninstall, /api/loader, /api/launcher), plus Check, Live and Redeploy all (/api/job,
//! /api/jobs, /api/job-log, /api/job-stop). A change names the mods folder shown here (`root`), so the server refuses it when
//! the launcher was changed since.
//! Every call that can take a while runs on a worker thread and answers through a channel read each frame.

use crate::backend::{enc, Api, Backend, Sent};
use crate::Texts;
use eframe::egui;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

#[path = "gta5.rs"]
pub(crate) mod gta5;

#[derive(Debug, PartialEq)]
struct ModInfo {
    name: String,
    version: String,
    author: String,
    description: String,
    build: String,
    files: usize,
}

/// A mod of the Player tab's list: one that is off is in it too, and so is what ViceHook loads.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Listed {
    /// archive, asi or lua
    pub kind: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub on: bool,
    /// an .asi that is a menu: one of them is on at a time
    pub menu: bool,
    /// ViceHook left it out after a crash
    pub aside: bool,
}

impl Listed {
    pub fn key(&self) -> String {
        format!("{}:{}", self.kind, self.id)
    }
}

/// How good a piece of news is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum How {
    Good,
    /// it is done, and there is something to know or to do
    Warned,
    Bad,
}

impl How {
    /// Good, but for what is said with it.
    fn unless(warned: bool) -> How {
        if warned { How::Warned } else { How::Good }
    }

    pub fn color(self) -> egui::Color32 {
        match self {
            How::Good => egui::Color32::from_rgb(90, 190, 110),
            How::Warned => egui::Color32::from_rgb(230, 180, 70),
            How::Bad => egui::Color32::from_rgb(230, 100, 90),
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct ModsInfo {
    pub root: String,
    mods: Vec<ModInfo>,
    pub all: Vec<Listed>,
    live: bool,
    /// an archive no installed mod uses is still there: the server's words for it and how to clear it
    pub leftover: Option<String>,
}

#[derive(Debug, Default, PartialEq)]
struct LoaderInfo {
    warning: Option<String>,
    beside: bool,
    root: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Choice {
    id: String,
    name: String,
    /// its mods folder; None where it is not known (VODKA before its folder was given)
    root: Option<String>,
    found: bool,
}

/// The launcher the mods go to. `root` is the folder shown even when nothing is chosen.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LauncherInfo {
    id: String,
    name: String,
    root: String,
    pub chosen: bool,
    /// set when vicerpf was started: not changed here
    fixed: bool,
    /// the folder is the one picked beside darner.exe
    own: bool,
    /// what there is to say of its folder
    warning: Option<String>,
    choices: Vec<Choice>,
}

/// A change of a mods folder: nothing of it is sent before a launcher is chosen.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Act {
    /// the build's address, without the folder
    Build(String),
    Live,
    /// the loader: downloaded or copied, or this file
    Loader(Option<PathBuf>),
    // these are about the mods in the list that was shown
    Redeploy,
    Uninstall(String),
    /// the mod, its new place, and how many there are
    Order(String, usize, usize),
    Switch { kind: String, id: String, name: String, on: bool },
}

impl Act {
    /// Whether it is about the mods in the list, so it is only meant for the folder that list is of.
    fn of_the_list(&self) -> bool {
        matches!(self, Act::Redeploy | Act::Uninstall(_) | Act::Order(..) | Act::Switch { .. })
    }

    /// The mod it changes, as `Listed::key` names it, and what its line says meanwhile.
    fn changes(&self) -> Option<(String, &'static str)> {
        match self {
            Act::Uninstall(name) => Some((format!("archive:{name}"), "Uninstalling...")),
            Act::Switch { kind, id, on, .. } => Some((format!("{kind}:{id}"), if *on { "Turning it on..." } else { "Turning it off..." })),
            _ => None,
        }
    }
}

/// A change that was clicked with no launcher chosen.
struct Waiting {
    act: Act,
    /// the folder the list was of
    listed: String,
    /// the folder that was picked for it
    picked: Option<String>,
}

/// The largest zip the server takes.
const ZIP_MOST: u64 = 1 << 34;

/// Where the install of a zip is.
#[derive(Debug, PartialEq)]
enum At {
    Waiting,
    Installing,
    /// it is for another game version: why, and whether to install it anyway is asked
    Asks(String),
    /// what became of it
    Done(String, How),
}

/// A mod's zip that was picked or dropped. It stays in the list until the next ones come, so what became of it can be read.
struct Zip {
    path: PathBuf,
    /// the mods folder shown when it was given
    root: String,
    /// installed although it is for another game version
    force: bool,
    at: At,
}

/// A file's name as it is shown.
fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
}

pub fn is_zip(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

/// The texts an install can end with, in the person's language.
struct ZipTexts {
    installed: String,
    needs_loader: String,
    start: String,
    warning: String,
    not_installed: String,
    not_sent: String,
    too_large: String,
}

/// Sends the zip `path` to be installed in the mods folder `root`.
fn install_zip(api: &Api, path: &Path, root: &str, force: bool, t: &ZipTexts) -> At {
    let name = file_name(path);
    let not = |why: &str| At::Done(t.not_installed.replace("{name}", &name).replace("{why}", why), How::Bad);
    let (file, len) = match std::fs::File::open(path).and_then(|f| f.metadata().map(|m| (f, m.len()))) {
        Ok(f) => f,
        Err(e) => return not(&e.to_string()),
    };
    if len > ZIP_MOST {
        return not(&t.too_large);
    }
    // refused while the game is open: it would go on with half of the old mods
    let q = format!("/api/install?closed=1&name={}&root={}{}", enc(&name), enc(root), if force { "&force=1" } else { "" });
    match api.install(&q, &file) {
        Ok(Sent::Installed(v)) => {
            let mut said = t.installed.replace("{name}", &text(&v, "installed"));
            let (loader, old) = (!v["warning"].is_null(), v["old"].as_str());
            if loader {
                said += &format!(" {}", t.needs_loader);
            } else if old.is_none() {
                said += &format!(" {}", t.start);
            }
            if let Some(old) = old {
                said += &format!("\n{} {old}", t.warning);
            }
            let (said, how) = with_notes(said, &v);
            At::Done(said, if loader || old.is_some() { How::Warned } else { how })
        }
        Ok(Sent::OtherVersion(why)) => At::Asks(why),
        Err(Some(why)) => not(&why),
        Err(None) => not(&t.not_sent),
    }
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

/// /api/staged: the staged files' names.
fn parse_staged(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|f| f.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// /api/mods: the folder, the installed mods in load order, and whether `mod live` runs.
fn parse_mods(v: &Value) -> ModsInfo {
    let mods = v["mods"].as_array().map(|a| a.iter().map(|m| ModInfo { name: text(m, "name"), version: text(m, "version"), author: text(m, "author"), description: text(m, "description"), build: text(m, "build"), files: m["files"].as_u64().unwrap_or(0) as usize }).collect()).unwrap_or_default();
    let all = v["all"].as_array().into_iter().flatten().map(|m| {
        let is = |k: &str| m[k].as_bool().unwrap_or(false);
        Listed { kind: text(m, "kind"), id: text(m, "id"), name: text(m, "name"), version: text(m, "version"), author: text(m, "author"), description: text(m, "description"), on: is("on"), menu: is("menu"), aside: is("aside") }
    }).collect();
    ModsInfo { root: text(v, "root"), mods, all, live: v["live"].as_bool().unwrap_or(false), leftover: v["leftover"].as_str().map(String::from) }
}

/// What a change was told of (`notes` of its reply), each on a line of its own after `said`. A note on
/// one of the reply's `leftovers` is left out: the list of installed mods names that archive, and only while it is there.
fn with_notes(said: String, v: &Value) -> (String, How) {
    let strings = |k: &str| v[k].as_array().into_iter().flatten().filter_map(Value::as_str);
    let listed = |n: &str| strings("leftovers").any(|p| n.strip_prefix(p).is_some_and(|r| r.starts_with(' ')));
    let notes: Vec<&str> = strings("notes").filter(|n| !listed(n)).collect();
    (std::iter::once(said.as_str()).chain(notes.iter().copied()).collect::<Vec<_>>().join("\n"), How::unless(!notes.is_empty()))
}

/// /api/loader: why the loader is missing (None when it is there).
fn parse_loader(v: &Value) -> LoaderInfo {
    LoaderInfo { warning: v["warning"].as_str().map(String::from), beside: v["beside"].as_bool().unwrap_or(false), root: text(v, "root") }
}

/// /api/launcher: the launcher, and the ones to pick from.
fn parse_launcher(v: &Value) -> LauncherInfo {
    let choices = v["choices"].as_array().into_iter().flatten().map(|c| Choice { id: text(c, "id"), name: text(c, "name"), root: c["root"].as_str().map(String::from), found: c["found"].as_bool().unwrap_or(false) }).collect();
    LauncherInfo { id: text(v, "id"), name: text(v, "name"), root: text(v, "root"), chosen: v["chosen"].as_bool().unwrap_or(false), fixed: v["fixed"].as_bool().unwrap_or(false), own: v["own"].as_bool().unwrap_or(false), warning: v["warning"].as_str().map(String::from), choices }
}

/// The entry a staged file belongs to, as Browse names it: a text edit is `entry.xml`, a texture `entry/name.png`.
fn entry_of(staged: &str) -> String {
    let f = staged.trim_start_matches('/');
    let e = [".xml", ".json"].iter().find_map(|x| f.strip_suffix(x)).or_else(|| [".png", ".dds"].iter().find_map(|x| f.strip_suffix(x)).and_then(|s| s.rsplit_once('/').map(|p| p.0))).unwrap_or(f);
    format!("/{e}")
}

const NOT_SENT: &str = "the file could not be sent. Check that it is still there and that vicerpf is still running, then try again.";

enum Msg {
    Staged(Vec<String>),
    /// this staged file was removed, and these are left
    Removed(String, Vec<String>),
    Mods(ModsInfo),
    Loader(LoaderInfo),
    Launcher(LauncherInfo),
    /// a launcher was picked here
    Picked(LauncherInfo),
    /// a line for the status row
    Note(String, How),
    /// what became of the zip that was being installed
    Zip(At),
    /// a job was started
    Job(usize, String),
    JobLog { id: usize, lines: Vec<String>, next: usize, running: bool, ended: Option<String> },
    /// the log of job `.0` could not be read: why
    NoLog(usize, String),
    /// a change of this mod (`Listed::key`) is over, and the list is read again
    Changed(String),
    /// a worker thread ended
    Done,
}

struct Job {
    id: usize,
    kind: String,
    log: Vec<String>,
    next: usize,
    running: bool,
    /// how it ended, in the server's words: "done", "stopped", "failed (exit 1)"
    ended: Option<String>,
    /// why the log could not be read the last time
    lost: Option<String>,
    polling: bool,
    last_poll: Instant,
}

/// The state shown for a job, and whether it failed.
fn job_state(j: &Job, t: &Texts) -> (String, bool) {
    if j.running {
        return (t.t("running").to_string(), false);
    }
    match j.ended.as_deref() {
        Some(e) if e.starts_with("failed") => {
            let code: String = e.chars().filter(|c| c.is_ascii_digit() || *c == '-').collect();
            (t.t("failed (exit {n})").replace("{n}", &code), true)
        }
        Some(e) if e.starts_with("stopped") => (t.t("stopped").to_string(), false),
        _ => (t.t("finished").to_string(), false),
    }
}

/// Asks for the log of job `id` from line `next` on.
fn job_log(api: &Api, id: usize, next: usize) -> Msg {
    match api.json(&format!("/api/job-log?id={id}&from={next}")) {
        Ok(r) => Msg::JobLog { id, lines: parse_staged(&r["lines"]), next: r["next"].as_u64().unwrap_or(next as u64) as usize, running: r["running"].as_bool().unwrap_or(false), ended: r["ended"].as_str().map(String::from) },
        Err(e) => Msg::NoLog(id, e),
    }
}

pub struct ChangesView {
    staged: Vec<String>,
    pub(crate) mods: ModsInfo,
    loader: LoaderInfo,
    name: String,
    version: String,
    author: String,
    description: String,
    pub(crate) note: Option<(String, How)>,
    job: Option<Job>,
    pub(crate) busy: usize,
    /// the mods that are being changed (`Listed::key`), and what the Player tab says of each
    pub(crate) changing: Vec<(String, &'static str)>,
    /// the switch or button the keyboard was on when that began
    pub(crate) focus: Option<egui::Id>,
    /// the mod whose Uninstall was clicked once, and when
    pub(crate) sure: Option<(String, Instant)>,
    /// the staged files removed here that Browse has not heard of
    removed: Vec<String>,
    /// None until it was read
    pub(crate) launcher: Option<LauncherInfo>,
    /// Change was clicked: the question shows although a launcher is chosen
    asking: bool,
    waiting: Option<Waiting>,
    /// the question has just come up: brought into view once
    show_question: bool,
    /// zips picked or dropped that are for no folder yet, in their load order: they wait for the server, and for the launcher when
    /// none is chosen
    given: Vec<PathBuf>,
    /// zips have come: the launcher is read again first, it may have been changed since
    look: bool,
    zips: Vec<Zip>,
    /// what was dropped with a zip and is none
    skipped: Vec<String>,
    /// a zip's line has changed: brought into view once
    show_zip: bool,
    /// asks for zips: the system's dialog, or a test's answer
    pick_zips: Box<dyn FnMut() -> Vec<PathBuf>>,
    /// asks for a folder, with this title: the system's dialog, or a test's answer
    pick_folder: Box<dyn FnMut(&str) -> Option<PathBuf>>,
    last_ui: Option<Instant>,
    /// the page that adds a GTA V mod
    pub(crate) gta5: gta5::Gta5View,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl Default for ChangesView {
    fn default() -> Self {
        let (tx, rx) = channel();
        ChangesView { staged: Vec::new(), mods: ModsInfo::default(), loader: LoaderInfo::default(), name: "my-mod".into(), version: String::new(), author: String::new(), description: String::new(), note: None, job: None, busy: 0, changing: Vec::new(), focus: None, sure: None, removed: Vec::new(), launcher: None, asking: false, waiting: None, show_question: false, given: Vec::new(), look: false, zips: Vec::new(), skipped: Vec::new(), show_zip: false, pick_zips: Box::new(|| rfd::FileDialog::new().add_filter("zip", &["zip"]).pick_files().unwrap_or_default()), pick_folder: Box::new(|title| rfd::FileDialog::new().set_title(title).pick_folder()), last_ui: None, gta5: Default::default(), tx, rx }
    }
}

fn get(api: &Api, path: &str, tx: &Sender<Msg>, f: impl FnOnce(Value) -> Msg) {
    match api.json(path) {
        Ok(v) => drop(tx.send(f(v))),
        Err(e) => drop(tx.send(Msg::Note(e, How::Bad))),
    }
}

/// Reads the staged files, the launcher, the installed mods and the loader again.
fn refresh(api: &Api, tx: &Sender<Msg>) {
    get(api, "/api/launcher", tx, |v| Msg::Launcher(parse_launcher(&v)));
    get(api, "/api/staged", tx, |v| Msg::Staged(parse_staged(&v)));
    get(api, "/api/mods", tx, |v| Msg::Mods(parse_mods(&v)));
    get(api, "/api/loader", tx, |v| Msg::Loader(parse_loader(&v)));
}

impl ChangesView {
    /// Runs `f` on a worker thread; the buttons stay off until every one has ended. Whether it could.
    fn work(&mut self, ctx: &egui::Context, b: &Backend, f: impl FnOnce(&Api, &Sender<Msg>) + Send + 'static) -> bool {
        let api = match b.api() {
            Ok(a) => a,
            Err(e) => {
                self.note = Some((e, How::Bad));
                return false;
            }
        };
        self.busy += 1;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            f(&api, &tx);
            let _ = tx.send(Msg::Done);
            ctx.request_repaint();
        });
        true
    }

    pub(crate) fn read_again(&mut self, ctx: &egui::Context, b: &Backend) {
        self.work(ctx, b, refresh);
    }

    /// `root`: the mods folder shown, for a job that changes it.
    fn start_job(&mut self, ctx: &egui::Context, b: &Backend, kind: &'static str, root: Option<&str>) {
        // Live is for a game that is open
        let closed = if kind == "redeploy" { "&closed=1" } else { "" };
        let q = format!("/api/job?kind={kind}{closed}{}", root.map(|r| format!("&root={}", enc(r))).unwrap_or_default());
        self.work(ctx, b, move |api, tx| match api.post(&q, &[]) {
            Ok(r) => {
                if let Some(id) = r["id"].as_u64() {
                    let _ = tx.send(Msg::Job(id as usize, kind.to_string()));
                }
                std::thread::sleep(Duration::from_millis(500));
                refresh(api, tx);
            }
            Err(e) => {
                let _ = tx.send(Msg::Note(e, How::Bad));
                // the launcher may have been changed somewhere else
                refresh(api, tx);
            }
        });
    }

    /// Does `act` in the mods folder shown, or asks for the launcher first and goes on after the pick.
    pub(crate) fn go(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts, act: Act) {
        match &self.launcher {
            None => {
                self.note = Some((t.t("The launcher could not be read, so nothing was done.").to_string(), How::Bad));
                self.work(ctx, b, refresh);
            }
            Some(l) if !l.chosen => {
                self.waiting = Some(Waiting { act, listed: self.mods.root.clone(), picked: None });
                self.show_question = true;
            }
            Some(l) => {
                let root = match &act {
                    Act::Loader(_) => &self.loader.root,
                    a if a.of_the_list() => &self.mods.root,
                    _ => &l.root,
                };
                let root = root.clone();
                self.run(ctx, b, t, act, &root);
            }
        }
    }

    /// Sends `act` for the mods folder `root`.
    fn run(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts, act: Act, root: &str) {
        let at = format!("root={}", enc(root));
        match act {
            Act::Live => self.start_job(ctx, b, "live", Some(root)),
            Act::Redeploy => self.start_job(ctx, b, "redeploy", Some(root)),
            Act::Build(q) => {
                let loader_text = t.t("The game opens it only with the mod loader (vicerpf_mods.dll), which is not in that folder yet: copy it there; then start the game as usual.").to_string();
                let ok_text = t.t("Installed").to_string();
                self.work(ctx, b, move |api, tx| {
                    match api.post(&format!("{q}&{at}"), &[]) {
                        Ok(r) => {
                            let warn = if r["warning"].is_null() { String::new() } else { format!(" {loader_text}") };
                            let _ = tx.send(Msg::Note(format!("{ok_text} {} - {}.{warn}", text(&r, "installed"), text(&r, "mods")), How::unless(!warn.is_empty())));
                        }
                        Err(e) => drop(tx.send(Msg::Note(e, How::Bad))),
                    }
                    refresh(api, tx);
                });
            }
            Act::Uninstall(_) | Act::Order(..) | Act::Switch { .. } => {
                let done = match &act {
                    Act::Uninstall(_) => t.t("Uninstalled"),
                    Act::Switch { on: true, .. } => t.t("{name} is on."),
                    Act::Switch { .. } => t.t("{name} is off."),
                    _ => t.t("is now"),
                }.to_string();
                let (bad, changes) = (t.t("Not done:").to_string(), act.changes());
                let key = changes.as_ref().map(|c| c.0.clone());
                let uninstall = matches!(act, Act::Uninstall(_));
                let begun = self.work(ctx, b, move |api, tx| {
                    let (q, said) = match &act {
                        Act::Order(name, to, n) => (format!("/api/order?closed=1&name={}&to={to}&{at}", enc(name)), format!("{name} {done} {to} / {n}.")),
                        Act::Uninstall(name) => (format!("/api/uninstall?closed=1&name={}&{at}", enc(name)), format!("{done} {name}.")),
                        Act::Switch { kind, id, name, on } => (format!("/api/switch?kind={kind}&id={}&on={}&{at}", enc(id), u8::from(*on)), done.replace("{name}", name)),
                        _ => return,
                    };
                    let note = match api.post(&q, &[]) {
                        Ok(v) => {
                            let (said, how) = with_notes(said, &v);
                            Msg::Note(said, how)
                        }
                        Err(e) => Msg::Note(format!("{bad} {e}"), How::Bad),
                    };
                    let _ = tx.send(note);
                    refresh(api, tx);
                    if let Some(key) = key {
                        let _ = tx.send(Msg::Changed(key));
                    }
                });
                if begun && uninstall {
                    // else "Installed {name}" would still stand there when that mod is gone
                    self.zips.retain(|z| !matches!(z.at, At::Done(_, How::Good | How::Warned)));
                }
                if begun {
                    self.changing.extend(changes);
                }
            }
            Act::Loader(file) => {
                let (failed, copied) = (t.t("Copy failed:").to_string(), t.t("Mod loader copied.").to_string());
                self.work(ctx, b, move |api, tx| {
                    let bytes = match &file {
                        Some(p) => match std::fs::read(p) {
                            Ok(d) => d,
                            Err(e) => return drop(tx.send(Msg::Note(format!("{failed} {e}"), How::Bad))),
                        },
                        None => Vec::new(),
                    };
                    match api.post(&format!("/api/loader?{at}"), &bytes) {
                        Ok(_) => drop(tx.send(Msg::Note(copied, How::Good))),
                        Err(e) => drop(tx.send(Msg::Note(format!("{failed} {e}"), How::Bad))),
                    }
                    refresh(api, tx);
                });
            }
        }
    }

    /// Picks the launcher `c`. VODKA is wherever it was unpacked: its folder is asked for, and again when it is picked again.
    fn pick(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts, c: &Choice) {
        let mut q = format!("/api/launcher?id={}", enc(&c.id));
        if c.id == "vodka" && (c.root.is_none() || self.launcher.as_ref().is_some_and(|l| l.id == "vodka")) {
            let folder = (self.pick_folder)(t.t("Choose the folder VODKA is in (the one with vodka.exe)"));
            let Some(folder) = folder else { return };
            q += &format!("&folder={}", enc(&folder.to_string_lossy()));
        }
        self.send_pick(ctx, b, t, q);
    }

    /// darner's mods folder: the one beside darner.exe, which is asked for, or its usual one again.
    fn pick_darners(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts, usual: bool) {
        let more = if usual {
            "&usual=1".to_string()
        } else {
            let Some(folder) = (self.pick_folder)(t.t("Choose the folder darner is in (the one with darner.exe)")) else { return };
            format!("&folder={}", enc(&folder.to_string_lossy()))
        };
        self.send_pick(ctx, b, t, format!("/api/launcher?id=darner{more}"));
    }

    fn send_pick(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts, q: String) {
        let (into, unsaved, bad) = (t.t("Mods go into {folder}.").to_string(), t.t("It could not be saved, so vicerpf asks again next time: {why}").to_string(), t.t("Not changed:").to_string());
        self.work(ctx, b, move |api, tx| {
            match api.post(&q, &[]) {
                Ok(v) => {
                    let l = parse_launcher(&v);
                    let why = v["unsaved"].as_str().map(|w| format!(" {}", unsaved.replace("{why}", w)));
                    let _ = tx.send(Msg::Note(format!("{}{}", into.replace("{folder}", &l.root), why.as_deref().unwrap_or("")), How::unless(why.is_some())));
                    let _ = tx.send(Msg::Picked(l));
                }
                Err(e) => drop(tx.send(Msg::Note(format!("{bad} {e}"), How::Bad))),
            }
            refresh(api, tx);
        });
    }

    /// Files were dropped on the window and one of them at least is a zip: the zips are mods to install, the rest is named.
    pub fn dropped(&mut self, files: Vec<PathBuf>) {
        let (zips, rest): (Vec<_>, Vec<_>) = files.into_iter().partition(|p| is_zip(p));
        self.give(zips, rest.iter().map(|p| file_name(p)).collect());
    }

    fn give(&mut self, zips: Vec<PathBuf>, skipped: Vec<String>) {
        if zips.is_empty() {
            return;
        }
        self.given.extend(zips);
        self.skipped = skipped;
        (self.look, self.show_question) = (true, true);
    }

    /// The zips that wait go into the folder of the launcher there is now. With none chosen they stay, and the tab asks for it.
    fn place(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts) {
        // the change that asked for the launcher goes first
        if self.busy > 0 || self.given.is_empty() || self.waiting.as_ref().is_some_and(|w| w.picked.is_some()) {
            return;
        }
        if std::mem::take(&mut self.look) {
            self.work(ctx, b, refresh);
            return;
        }
        match &self.launcher {
            Some(l) if !l.chosen => {}
            Some(l) => {
                let root = l.root.clone();
                self.show_question = false;
                self.list_given(&root, |_| At::Waiting);
            }
            None => {
                let why = t.t("{name} was not installed: {why}").replace("{why}", t.t("The launcher could not be read, so nothing was done."));
                self.list_given("", |name| At::Done(why.replace("{name}", name), How::Bad));
            }
        }
    }

    /// Moves the zips that wait into the list, for the mods folder `root`, each as `at` says for its name. What the list says about
    /// the ones before them goes when all of them are done.
    fn list_given(&mut self, root: &str, at: impl Fn(&str) -> At) {
        if self.zips.iter().all(|z| matches!(z.at, At::Done(..))) {
            self.zips.clear();
        }
        self.zips.extend(self.given.drain(..).map(|path| Zip { at: at(&file_name(&path)), path, root: root.to_string(), force: false }));
        self.show_zip = true;
    }

    /// The names of the zips that wait for no folder yet.
    pub fn waiting_ui(&self, ui: &mut egui::Ui, t: &Texts) {
        for p in &self.given {
            ui.label(t.t("{name} is waiting.").replace("{name}", &file_name(p)));
        }
    }

    /// The same with a GTA V mod that waits for the server, for the window before it is there.
    pub fn all_waiting_ui(&self, ui: &mut egui::Ui, t: &Texts) {
        self.waiting_ui(ui, t);
        self.gta5_waiting(t).for_each(|line| drop(ui.label(line)));
    }

    /// Called every frame, whichever tab is shown: installs the zips one after another. One that asks holds up the ones after it.
    pub fn install_next(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts) {
        self.drain();
        self.gta5_next(ctx, b, t);
        self.place(ctx, b, t);
        if self.busy > 0 || self.zips.iter().any(|z| matches!(z.at, At::Installing | At::Asks(_))) {
            return;
        }
        let Some(z) = self.zips.iter_mut().find(|z| z.at == At::Waiting) else { return };
        z.at = At::Installing;
        let (path, root, force) = (z.path.clone(), z.root.clone(), z.force);
        let s = |k: &str| t.t(k).to_string();
        let texts = ZipTexts {
            installed: s("Installed {name}."),
            needs_loader: s("The game still needs the mod loader before it opens it: see the top of this page."),
            start: s("Start the game as usual."),
            warning: s("Warning:"),
            not_installed: s("{name} was not installed: {why}"),
            not_sent: s(NOT_SENT),
            too_large: s("it is larger than 16 GB, the most this window takes."),
        };
        self.work(ctx, b, move |api, tx| {
            let _ = tx.send(Msg::Zip(install_zip(api, &path, &root, force, &texts)));
            refresh(api, tx);
        });
    }

    /// New names are in: the staged files have other names now.
    pub fn names_shown(&mut self) {
        self.last_ui = None;
    }

    /// The server this was read from is gone, and another one starts: everything is read again, and what the old one was at is over.
    /// What was dropped goes on waiting, and what was typed stays.
    pub fn forget(&mut self, t: &Texts) {
        self.drain();
        self.gta5_forget(t);
        // what still runs for the old one tells nobody
        (self.tx, self.rx) = channel();
        self.busy = 0;
        (self.staged, self.mods, self.loader, self.launcher, self.removed) = Default::default();
        (self.note, self.job, self.focus, self.last_ui) = Default::default();
        self.changing.clear();
        self.left();
        self.look = !self.given.is_empty();
        for z in self.zips.iter_mut().filter(|z| z.at == At::Installing) {
            let why = t.t("{name} was not installed: {why}").replace("{why}", t.t(NOT_SENT));
            z.at = At::Done(why.replace("{name}", &file_name(&z.path)), How::Bad);
        }
    }

    /// Another tab is shown: the question is over, and the change that waited for it is not made later. Zips go on waiting.
    pub fn left(&mut self) {
        (self.asking, self.waiting, self.sure) = (false, None, None);
    }

    /// The window's X was clicked: no zip is sent any more, and what is said from now on is of the ones that were not done yet.
    pub fn closing(&mut self, t: &Texts) {
        self.gta5_closing(t);
        self.zips.retain(|z| !matches!(z.at, At::Done(..)));
    }

    /// After that, what has to be said before the window goes: each zip that is not installed, and what went wrong with the one that
    /// was on its way.
    pub fn unfinished(&mut self, t: &Texts) -> Vec<String> {
        self.drain();
        let not = |p: &PathBuf| t.t("{name} was not installed.").replace("{name}", &file_name(p));
        let sent = self.zips.iter().filter_map(|z| match &z.at {
            At::Waiting | At::Asks(_) => Some(not(&z.path)),
            At::Done(_, How::Good) | At::Installing => None,
            At::Done(said, _) => Some(said.clone()),
        });
        let zips: Vec<String> = sent.chain(self.given.iter().map(not)).collect();
        zips.into_iter().chain(self.gta5_unfinished(t)).collect()
    }

    /// A zip was sent and there is no answer yet, or a GTA V mod is being added.
    pub fn sending(&self) -> bool {
        self.gta5.works() || self.zips.iter().any(|z| z.at == At::Installing)
    }

    fn drain(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Staged(s) => self.staged = s,
                Msg::Removed(f, left) => {
                    self.staged = left;
                    self.removed.push(f);
                }
                Msg::Mods(m) => self.mods = m,
                Msg::Loader(l) => self.loader = l,
                Msg::Launcher(l) => self.launcher = Some(l),
                Msg::Picked(l) => {
                    // a mod of the list that was shown is not looked for in another folder
                    self.waiting = self.waiting.take().filter(|w| !w.act.of_the_list() || w.listed == l.root).map(|w| Waiting { picked: Some(l.root.clone()), ..w });
                    self.asking = false;
                    self.launcher = Some(l);
                }
                Msg::Note(n, how) => self.note = Some((n, how)),
                Msg::Changed(key) => self.changing.retain(|c| c.0 != key),
                Msg::Zip(at) => {
                    if let Some(z) = self.zips.iter_mut().find(|z| z.at == At::Installing) {
                        z.at = at;
                        self.show_zip = true;
                    }
                }
                Msg::Job(id, kind) => self.job = Some(Job { id, kind, log: Vec::new(), next: 0, running: true, ended: None, lost: None, polling: false, last_poll: Instant::now() - Duration::from_secs(5) }),
                Msg::NoLog(id, why) => {
                    // asked again a second later: the job goes on without us
                    if let Some(j) = self.job.as_mut().filter(|j| j.id == id) {
                        j.polling = false;
                        j.lost = Some(why);
                    }
                }
                Msg::JobLog { id, lines, next, running, ended } => {
                    if let Some(j) = self.job.as_mut().filter(|j| j.id == id) {
                        j.log.extend(lines);
                        j.next = next;
                        j.polling = false;
                        j.running = running;
                        j.ended = ended;
                        j.lost = None;
                        if j.log.len() > 2000 {
                            j.log.drain(..j.log.len() - 2000);
                        }
                    }
                }
                Msg::Done => self.busy = self.busy.saturating_sub(1),
            }
        }
    }

    /// The staged files removed since the last call, and what is staged now: Browse may have one of their entries open.
    pub fn removed(&mut self) -> (Vec<String>, &[String]) {
        self.drain();
        (std::mem::take(&mut self.removed), &self.staged)
    }

    /// Every frame of the Changes and the Player tab begins with this.
    pub(crate) fn shown(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts) {
        self.drain();
        // shown again after another tab: what was staged there is read again
        let away = self.last_ui.is_none_or(|l| l.elapsed() > Duration::from_millis(700));
        self.last_ui = Some(Instant::now());
        if away {
            self.work(ctx, b, refresh);
        }
        // picked, and everything here read again: on with what waited for it
        if self.busy == 0 {
            if let Some(Waiting { act, picked: Some(root), .. }) = self.waiting.take_if(|w| w.picked.is_some()) {
                self.run(ctx, b, t, act, &root);
            }
        }
    }

    /// `goto`: set it to show an entry in Browse.
    pub fn ui(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts, goto: &mut Option<crate::search::Goto>) {
        let ctx = ui.ctx().clone();
        self.shown(&ctx, b, t);
        // the running job's log, once a second
        let poll = self.job.as_mut().filter(|j| j.running && !j.polling && j.last_poll.elapsed() >= Duration::from_secs(1)).map(|j| {
            j.polling = true;
            j.last_poll = Instant::now();
            (j.id, j.next)
        });
        if let Some((id, next)) = poll {
            let (tx, c) = (self.tx.clone(), ctx.clone());
            match b.api() {
                Ok(api) => drop(std::thread::spawn(move || {
                    let m = job_log(&api, id, next);
                    let ended = matches!(m, Msg::JobLog { running: false, .. });
                    let _ = tx.send(m);
                    if ended {
                        refresh(&api, &tx);
                    }
                    c.request_repaint();
                })),
                Err(e) => drop(tx.send(Msg::NoLog(id, e))),
            }
        }
        if self.job.as_ref().is_some_and(|j| j.running) || self.busy > 0 {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        let idle = self.busy == 0;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.heading(t.t("Staged changes"));
            ui.label(t.t("They become a mod, installed for the mod loader in your mods folder."));
            if let Some((n, how)) = &self.note {
                ui.colored_label(how.color(), n);
            }
            self.launcher_ui(ui, &ctx, b, t, false);
            self.loader_ui(ui, &ctx, b, t, true);
            self.zips_ui(ui, t, false);
            ui.separator();

            let mut unstage = None;
            for f in &self.staged {
                ui.horizontal(|ui| {
                    if ui.add_enabled(idle, egui::Button::new("✕")).on_hover_text(t.t("Remove")).clicked() {
                        unstage = Some(f.clone());
                    }
                    if ui.link(f).on_hover_text(t.t("Show this entry in Browse")).clicked() {
                        *goto = Some(entry_of(f).into());
                    }
                });
            }
            if self.staged.is_empty() {
                ui.weak(t.t("None yet: drop files on entries, textures or sounds, or edit a text table."));
            }
            if let Some(f) = unstage {
                self.work(&ctx, b, move |api, tx| match api.post(&format!("/api/unstage?f={}", enc(&f)), &[]) {
                    Ok(v) => drop(tx.send(Msg::Removed(f, parse_staged(&v)))),
                    Err(e) => drop(tx.send(Msg::Note(e, How::Bad))),
                });
            }

            ui.add_space(6.0);
            egui::Grid::new("fields").num_columns(2).show(ui, |ui| {
                for (label, hint, val) in [(t.t("Mod name"), t.t("A plain folder name"), &mut self.name), (t.t("Version"), "1.0", &mut self.version), (t.t("Author"), "", &mut self.author), (t.t("Description"), "", &mut self.description)] {
                    ui.label(label);
                    ui.add(egui::TextEdit::singleline(val).hint_text(hint).desired_width(320.0));
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                if ui.add_enabled(idle, egui::Button::new(t.t("Check"))).on_hover_text(t.t("Read every staged file as mod check does, without building")).clicked() {
                    self.start_job(&ctx, b, "mod-check", None);
                }
                let build = ui.add_enabled(idle && !self.staged.is_empty(), egui::Button::new(if idle { t.t("Build and install") } else { t.t("Working…") }));
                if build.clicked() {
                    let q = format!("/api/build?closed=1&name={}&version={}&author={}&description={}", enc(self.name.trim()), enc(self.version.trim()), enc(self.author.trim()), enc(self.description.trim()));
                    self.go(&ctx, b, t, Act::Build(q));
                }
                let live_label = if self.mods.live { t.t("Live: on") } else { t.t("Live: off") };
                if ui.add_enabled(idle, egui::Button::new(live_label)).on_hover_text(t.t("Keep the staged files in step with the running game: an edit that keeps an entry's size is written into the rebuilt archives at once (mod live)")).clicked() {
                    if self.mods.live {
                        self.note = Some((t.t("Live stopping: the installed mods get their own archives back.").to_string(), How::Good));
                        self.work(&ctx, b, |api, tx| {
                            if let Ok(jobs) = api.json("/api/jobs") {
                                if let Some(id) = jobs.as_array().and_then(|a| a.iter().find(|j| j["kind"] == "live" && j["running"] == true)).and_then(|j| j["id"].as_u64()) {
                                    if let Err(e) = api.post(&format!("/api/job-stop?id={id}"), &[]) {
                                        let _ = tx.send(Msg::Note(e, How::Bad));
                                    }
                                }
                            }
                            std::thread::sleep(Duration::from_millis(1500));
                            refresh(api, tx);
                        });
                    } else {
                        self.go(&ctx, b, t, Act::Live);
                    }
                }
            });

            ui.separator();
            ui.heading(t.t("Installed mods"));
            // no folder is the player's before the pick: only named when mods are in it already
            if !self.mods.mods.is_empty() || self.launcher.as_ref().is_some_and(|l| l.chosen) {
                ui.weak(format!("{} {}", t.t("In"), self.mods.root));
            }
            let n = self.mods.mods.len();
            let mut act = None;
            for (i, m) in self.mods.mods.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.add_enabled(idle && i > 0, egui::Button::new("↑")).on_hover_text(t.t("Earlier in the load order (a later mod wins where two change the same thing)")).clicked() {
                        act = Some(Act::Order(m.name.clone(), i, n));
                    }
                    if ui.add_enabled(idle && i + 1 < n, egui::Button::new("↓")).on_hover_text(t.t("Later in the load order")).clicked() {
                        act = Some(Act::Order(m.name.clone(), i + 2, n));
                    }
                    let by = if m.author.is_empty() { String::new() } else { format!(" {} {}", t.t("by"), m.author) };
                    let files = if m.files == 1 { t.t("file") } else { t.t("files") };
                    let build = if m.build.is_empty() { "?" } else { &m.build };
                    ui.label(format!("{} {}{by} · {} {files} · {} {build}", m.name, m.version, m.files, t.t("game"))).on_hover_text(&m.description);
                    if ui.add_enabled(idle, egui::Button::new(t.t("Uninstall"))).on_hover_text(t.t("Remove this mod and rebuild the others")).clicked() {
                        act = Some(Act::Uninstall(m.name.clone()));
                    }
                });
            }
            if self.mods.mods.is_empty() {
                ui.weak(t.t("None installed."));
            }
            let off: Vec<&str> = self.mods.all.iter().filter(|m| m.kind == "archive" && !m.on).map(|m| m.name.as_str()).collect();
            if !off.is_empty() {
                ui.weak(t.t("Off: {names}. The Player tab turns them on.").replace("{names}", &off.join(", ")));
            }
            if let Some(l) = &self.mods.leftover {
                ui.colored_label(How::Warned.color(), l);
            }
            if let Some(act) = act {
                self.go(&ctx, b, t, act);
            }
            ui.add_space(4.0);
            if ui.add_enabled(idle && (!self.mods.mods.is_empty() || self.mods.leftover.is_some()), egui::Button::new(t.t("Redeploy all"))).on_hover_text(t.t("Rebuild every installed mod's archives from the game as it is now (after a game update)")).clicked() {
                self.go(&ctx, b, t, Act::Redeploy);
            }

            if let Some(j) = &self.job {
                ui.separator();
                let red = egui::Color32::from_rgb(230, 100, 90);
                let (state, failed) = job_state(j, t);
                let line = egui::RichText::new(format!("{}: {state}", j.kind));
                ui.label(if failed { line.color(red) } else { line });
                if let Some(why) = &j.lost {
                    ui.colored_label(red, why);
                }
                egui::ScrollArea::vertical().id_salt("joblog").max_height(240.0).stick_to_bottom(true).show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(j.log.join("\n")).monospace()).wrap());
                });
            }
        });
    }

    /// The launcher the mods go to with a way to change it, or the question which one it is. `player`: for the Player tab, which
    /// names the folder below its list.
    pub(crate) fn launcher_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, b: &Backend, t: &Texts, player: bool) {
        let Some(l) = self.launcher.clone() else { return };
        let idle = self.busy == 0;
        if l.chosen && !self.asking && self.waiting.is_none() {
            let mut darners = None;
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} {}", t.t("Launcher:"), l.name).trim_end());
                if !player {
                    ui.weak(&l.root);
                }
                if !l.fixed && ui.add_enabled(idle, egui::Button::new(t.t("Change"))).on_hover_text(t.t("Pick another launcher")).clicked() {
                    self.asking = true;
                }
                if !l.fixed && l.id == "darner" {
                    let (label, hint) = if l.own { ("Usual folder", "Use darner's usual mods folder again") } else { ("Another folder...", "Use the mods folder next to darner.exe. We haven't tried it in the game yet.") };
                    if ui.add_enabled(idle, egui::Button::new(t.t(label))).on_hover_text(t.t(hint)).clicked() {
                        darners = Some(l.own);
                    }
                }
            });
            if let Some(w) = &l.warning {
                ui.colored_label(How::Warned.color(), w);
            }
            if let Some(usual) = darners {
                self.pick_darners(ctx, b, t, usual);
            }
            return;
        }
        let mut picked = None;
        let frame = if player { egui::Frame::NONE } else { egui::Frame::group(ui.style()) };
        let r = frame.show(ui, |ui| {
            ui.strong(t.t("Which launcher do you play with?"));
            ui.weak(t.t("Your mods go into its mods folder. You can change it here later."));
            ui.horizontal_wrapped(|ui| {
                for c in &l.choices {
                    let hint = match &c.root {
                        Some(r) if c.found => r.clone(),
                        _ if c.id == "vodka" => t.t("It asks for the folder with vodka.exe").to_string(),
                        Some(r) => t.t("Not found in {folder}").replace("{folder}", r.strip_suffix("mods").unwrap_or(r).trim_end_matches(['/', '\\'])),
                        None => t.t("Not found").to_string(),
                    };
                    let name = if c.found { format!("{} {}", c.name, t.t("(found)")) } else { c.name.clone() };
                    if ui.add_enabled(idle, egui::Button::new(name)).on_hover_text(hint).clicked() {
                        picked = Some(c.clone());
                    }
                }
                if (l.chosen || self.waiting.is_some() || !self.given.is_empty()) && ui.add_enabled(idle, egui::Button::new(t.t("Cancel"))).clicked() {
                    self.left();
                    if !l.chosen && !self.given.is_empty() {
                        self.list_given("", |name| At::Done(t.t("{name} was not installed.").replace("{name}", name), How::Good));
                    }
                }
            });
        });
        if std::mem::take(&mut self.show_question) {
            r.response.scroll_to_me(Some(egui::Align::Center));
        }
        if let Some(c) = picked {
            self.pick(ctx, b, t, &c);
        }
    }

    /// The button that installs downloaded mods, and what becomes of the zips it was given or that were dropped.
    /// `player`: as the Player tab shows it.
    pub(crate) fn zips_ui(&mut self, ui: &mut egui::Ui, t: &Texts, player: bool) {
        let label = egui::RichText::new(t.t("Install a mod..."));
        // the one button in this colour there is
        let button = if player { egui::Button::new(label.strong().color(egui::Color32::WHITE)).fill(egui::Color32::from_rgb(0xc2, 0x18, 0x5b)).min_size(egui::vec2(0.0, 28.0)) } else { egui::Button::new(label) };
        let clicked = ui.horizontal(|ui| {
            let r = ui.add(button).on_hover_text(t.t("Install a mod you downloaded. You can also drop its .zip anywhere in this window."));
            if player {
                ui.weak(t.t("or drop its .zip here"));
            }
            r.clicked()
        }).inner;
        if clicked {
            let zips = (self.pick_zips)();
            self.give(zips, Vec::new());
        }
        let bad = How::Bad.color();
        if !self.skipped.is_empty() {
            ui.colored_label(bad, t.t("Not installed, only a .zip is: {names}").replace("{names}", &self.skipped.join(", ")));
        }
        self.waiting_ui(ui, t);
        let (mut shown, mut again) = (None, None);
        for (i, z) in self.zips.iter_mut().enumerate() {
            let named = |k: &str| t.t(k).replace("{name}", &file_name(&z.path));
            let mut answer = None;
            let r = match &z.at {
                At::Waiting => ui.label(named("{name} is waiting.")),
                At::Installing => ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(named("Installing {name}..."));
                }).response,
                At::Asks(why) => ui.group(|ui| {
                    ui.colored_label(bad, why);
                    ui.label(t.t("It may not work, or stop the game from starting. Look for a newer version of the mod first."));
                    ui.horizontal(|ui| {
                        if ui.button(t.t("Install it anyway")).clicked() {
                            answer = Some(true);
                        }
                        if ui.button(t.t("Cancel")).clicked() {
                            answer = Some(false);
                        }
                    });
                }).response,
                At::Done(said, how) => ui.horizontal_wrapped(|ui| {
                    ui.colored_label(how.color(), said);
                    if *how == How::Bad && ui.button(t.t("Try again")).clicked() {
                        again = Some(i);
                    }
                }).response,
            };
            if z.at != At::Waiting || shown.is_none() {
                shown = Some(r);
            }
            match answer {
                Some(true) => (z.force, z.at) = (true, At::Waiting),
                Some(false) => z.at = At::Done(named("{name} was not installed."), How::Good),
                None => {}
            }
        }
        if let (true, Some(r)) = (self.show_zip, shown) {
            r.scroll_to_me(None);
            self.show_zip = false;
        }
        if let Some(i) = again {
            // as if it was dropped again: into the folder of the launcher there is now
            let path = self.zips.remove(i).path;
            let skipped = std::mem::take(&mut self.skipped);
            self.give(vec![path], skipped);
        }
    }

    /// The loader's warning, with the way to fix it.
    pub(crate) fn loader_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, b: &Backend, t: &Texts, needed: bool) {
        // with no launcher chosen it would name a folder the person may not play from
        if !self.launcher.as_ref().is_some_and(|l| l.chosen) {
            return;
        }
        let Some(w) = self.loader.warning.clone() else { return };
        let beside = self.loader.beside;
        if needed {
            let msg = if beside { w } else { t.t("The mod loader (vicerpf_mods.dll) is not in {folder}: without it the game does not use your mods. Download gets the release vicerpf names from github.com/0x000NULL/vicerpf-modloader and checks its SHA-256, or choose a loader file you have.").replace("{folder}", &self.loader.root) };
            ui.colored_label(egui::Color32::from_rgb(230, 180, 70), format!("{} {msg}", t.t("Warning:")));
        } else {
            ui.weak(t.t("Archive mods need the mod loader (vicerpf_mods.dll). It is not in {folder} yet.").replace("{folder}", &self.loader.root));
        }
        let idle = self.busy == 0;
        ui.horizontal(|ui| {
            if beside {
                if ui.add_enabled(idle, egui::Button::new(t.t("Copy the mod loader here"))).clicked() {
                    self.go(ctx, b, t, Act::Loader(None));
                }
            } else {
                if ui.add_enabled(idle, egui::Button::new(t.t("Download the mod loader"))).clicked() {
                    self.go(ctx, b, t, Act::Loader(None));
                }
                if ui.add_enabled(idle, egui::Button::new(t.t("Choose vicerpf_mods.dll…"))).clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("dll", &["dll"]).pick_file() {
                        self.go(ctx, b, t, Act::Loader(Some(p)));
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_mods_and_staged_replies_are_read() {
        let m = parse_mods(&json!({ "root": "R", "live": true, "mods": [{ "name": "a", "version": "1.0", "author": null, "description": "d", "build": "1.0.2.1", "files": 3 }] }));
        assert_eq!(m, ModsInfo { root: "R".into(), live: true, leftover: None, all: vec![], mods: vec![ModInfo { name: "a".into(), version: "1.0".into(), author: "".into(), description: "d".into(), build: "1.0.2.1".into(), files: 3 }] });
        assert_eq!(parse_mods(&json!({ "mods": [], "leftover": "a.rpf is left" })).leftover.as_deref(), Some("a.rpf is left"));
        assert_eq!(with_notes("Uninstalled a.".into(), &json!({ "notes": [] })), ("Uninstalled a.".into(), How::Good));
        assert_eq!(with_notes("Uninstalled a.".into(), &json!({ "notes": ["one", "two"] })), ("Uninstalled a.\none\ntwo".into(), How::Warned));
        let open = json!({ "notes": ["R/a.rpf could not be removed", "R/c.rpf was left alone"], "leftovers": ["R/a.rpf"] });
        assert_eq!(with_notes("Uninstalled a.".into(), &open), ("Uninstalled a.\nR/c.rpf was left alone".into(), How::Warned));
        assert_eq!(parse_staged(&json!(["x/y.xml", "z"])), ["x/y.xml", "z"]);
        assert!(parse_staged(&json!(null)).is_empty());
        let l = parse_loader(&json!({ "warning": "missing", "beside": false, "root": "R" }));
        assert_eq!((l.warning.as_deref(), l.beside), (Some("missing"), false));
        assert_eq!(parse_loader(&json!({ "warning": null, "beside": true, "root": "R" })).warning, None);
    }

    /// A failed job says so, and one failed request for its log is not the end: it is asked for again.
    #[test]
    fn a_job_shows_how_it_ended() {
        let (mut v, t) = (ChangesView::default(), Texts::default());
        let log = |id, running, ended: Option<&str>| Msg::JobLog { id, lines: vec!["a line".into()], next: 1, running, ended: ended.map(String::from) };
        v.tx.send(Msg::Job(3, "redeploy".into())).unwrap();
        v.drain();
        v.job.as_mut().unwrap().polling = true;
        v.tx.send(Msg::NoLog(3, "no answer".into())).unwrap();
        v.drain();
        let j = v.job.as_ref().unwrap();
        assert_eq!((j.running, j.polling, j.lost.as_deref()), (true, false, Some("no answer")));
        // the log of an older job is not this one's
        v.tx.send(log(2, false, Some("done"))).unwrap();
        v.drain();
        assert!(v.job.as_ref().unwrap().running && v.job.as_ref().unwrap().log.is_empty());
        for (ended, want) in [(Some("failed (exit 1)"), ("failed (exit 1)", true)), (Some("failed (exit -1073741510)"), ("failed (exit -1073741510)", true)), (Some("stopped (cleanly)"), ("stopped", false)), (Some("stopped"), ("stopped", false)), (Some("done"), ("finished", false)), (None, ("finished", false))] {
            v.tx.send(log(3, false, ended)).unwrap();
            v.drain();
            let j = v.job.as_ref().unwrap();
            assert_eq!((job_state(j, &t), &j.lost), ((want.0.to_string(), want.1), &None));
        }
    }

    /// The texts drawn, and where.
    fn texts_of(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match s {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts_of(s, out)),
            _ => {}
        }
    }

    const VICTORY: &str = "C:/a \u{fc}/victory/mods";
    pub(super) const LARP: &str = "C:/a \u{fc}/larp/mods";
    pub(super) const ASKS: &str = "Which launcher do you play with?";

    /// What the test's server answers with.
    pub(super) struct Fake {
        launcher: Value,
        /// why a change is refused, and the launcher from then on
        pub(super) refuse: Option<(&'static str, Value)>,
        beside: bool,
        /// every POST, without the token
        posts: Vec<String>,
        /// what each zip held
        zips: Vec<Vec<u8>>,
        /// what the next zips are answered with; installed when there is none
        answers: std::collections::VecDeque<(&'static str, Value)>,
        /// a zip, a switch and an uninstall are not answered while this is so
        pub(super) hold: bool,
        /// the Player tab's list
        all: Value,
        pub(super) gta5: FakeGta5,
    }

    /// What the test's server says on the page "Add a GTA V mod".
    #[derive(Default)]
    pub(super) struct FakeGta5 {
        pub(super) find: Value,
        pub(super) state: Value,
        /// so many questions for it are not answered first
        pub(super) lost: u32,
        /// how the next add and undo end; with None the connection is cut and nothing is answered
        pub(super) ends: std::collections::VecDeque<Option<(&'static str, Value)>>,
        /// what each POST held
        bodies: Vec<String>,
    }

    /// /api/launcher's answer for the launcher `id` with the mods folder `root`; no `id`: nothing chosen.
    pub(super) fn launcher(id: Option<&str>, root: &str) -> Value {
        json!({ "id": id, "name": id, "root": root, "chosen": id.is_some(), "fixed": false, "choices": [
            { "id": "victory", "name": "victory", "root": VICTORY, "found": true }, { "id": "larp", "name": "larp", "root": LARP, "found": true },
            { "id": "darner", "name": "darner", "root": "C:/darner/mods", "found": false }, { "id": "vodka", "name": "vodka", "root": null, "found": false }] })
    }

    /// The tab with a server behind it, drawn with no window and clicked with egui's own events.
    pub(super) struct Tab {
        pub(super) view: ChangesView,
        pub(super) texts: Texts,
        pub(super) ctx: egui::Context,
        pub(super) backend: Backend,
        pub(super) fake: std::sync::Arc<std::sync::Mutex<Fake>>,
        /// the Player tab is the one that is drawn
        player: bool,
        /// how long after the last frame the next one is asked for
        next: Duration,
    }

    impl Tab {
        fn new(launcher_now: Value) -> Tab {
            use std::io::{BufRead, BufReader, Read, Write};
            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let backend = Backend::at(format!("http://{}", server.local_addr().unwrap()));
            let fake = std::sync::Arc::new(std::sync::Mutex::new(Fake { launcher: launcher_now, refuse: None, beside: true, posts: Vec::new(), zips: Vec::new(), answers: Default::default(), hold: false, all: json!([]), gta5: FakeGta5::default() }));
            let state = fake.clone();
            std::thread::spawn(move || {
                for s in server.incoming() {
                    let state = state.clone();
                    std::thread::spawn(move || {
                        let mut s = s.unwrap();
                        let mut r = BufReader::new(&s);
                        let head: Vec<String> = r.by_ref().lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                        let first = head.first().cloned().unwrap_or_default();
                        let long = head.iter().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
                        let mut sent = vec![0; long];
                        r.read_exact(&mut sent).unwrap();
                        let mut f = state.lock().unwrap();
                        let path = first.split(' ').nth(1).unwrap_or_default().replace("&t=0", "").replace("?t=0", "");
                        let root = f.launcher["root"].clone();
                        let (mut code, mut body) = ("200 OK", json!({ "notes": [], "installed": "m", "mods": root }).to_string());
                        if first.starts_with("POST ") {
                            f.posts.push(path.clone());
                            if let Some((why, then)) = f.refuse.take() {
                                (code, body, f.launcher) = ("400 Bad Request", why.to_string(), then);
                            } else if let Some(q) = path.strip_prefix("/api/launcher?id=") {
                                f.launcher = match q {
                                    "victory" => launcher(Some(q), VICTORY),
                                    "larp" => launcher(Some(q), LARP),
                                    _ if q.starts_with("darner") => {
                                        let own = q.contains("&folder=");
                                        let mut l = launcher(Some("darner"), if own { "E:/d/mods" } else { "C:/darner/mods" });
                                        l["own"] = own.into();
                                        l
                                    }
                                    _ => launcher(Some("vodka"), "C:/v/mods"),
                                };
                                body = f.launcher.to_string();
                            } else if path.starts_with("/api/install?") {
                                f.zips.push(sent);
                                while f.hold {
                                    drop(f);
                                    std::thread::sleep(Duration::from_millis(5));
                                    f = state.lock().unwrap();
                                }
                                if let Some((c, v)) = f.answers.pop_front() {
                                    (code, body) = (c, v.as_str().map_or(v.to_string(), String::from));
                                }
                            } else if path.starts_with("/api/switch?") || path.starts_with("/api/uninstall?") {
                                while f.hold {
                                    drop(f);
                                    std::thread::sleep(Duration::from_millis(5));
                                    f = state.lock().unwrap();
                                }
                            } else if let Some(what) = path.strip_prefix("/api/gta5/") {
                                f.gta5.bodies.push(String::from_utf8_lossy(&sent).into());
                                body = match what.split('?').next().unwrap() {
                                    "new" => json!({ "set": "s 1" }),
                                    "find" => f.gta5.find.clone(),
                                    "add" | "undo" => {
                                        while f.hold {
                                            drop(f);
                                            std::thread::sleep(Duration::from_millis(5));
                                            f = state.lock().unwrap();
                                        }
                                        let Some((c, v)) = f.gta5.ends.pop_front().expect("no end for it") else { return };
                                        code = c;
                                        v
                                    }
                                    _ => json!({}),
                                }
                                .to_string();
                                if code != "200 OK" {
                                    body = serde_json::from_str(&body).unwrap();
                                }
                            }
                        } else {
                            if path.starts_with("/api/gta5/state") && f.gta5.lost > 0 {
                                f.gta5.lost -= 1;
                                return;
                            }
                            body = match path.as_str() {
                                "/api/launcher" => f.launcher.clone(),
                                "/api/staged" => json!(["a.rpf/b.bin"]),
                                "/api/mods" => json!({ "root": root, "live": false, "mods": [{ "name": "one", "files": 1 }, { "name": "two", "files": 1 }], "all": f.all }),
                                "/api/gta5/state?set=s%201" => f.gta5.state.clone(),
                                "/api/loader" => json!({ "warning": "no loader", "beside": f.beside, "root": root }),
                                _ => json!({}),
                            }
                            .to_string();
                        }
                        drop(f);
                        let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    });
                }
            });
            let mut view = ChangesView::default();
            view.pick_folder = Box::new(|_| panic!("a folder was asked for"));
            view.pick_zips = Box::new(|| panic!("zips were asked for"));
            let mut tab = Tab { view, texts: Texts::default(), ctx: egui::Context::default(), backend, fake, player: false, next: Duration::ZERO };
            tab.settle();
            tab
        }

        pub(super) fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 1400.0))), events, ..Default::default() };
            let mut o = self.ctx.run_ui(raw, |ui| {
                self.view.install_next(ui.ctx(), &self.backend, &self.texts);
                if self.player {
                    self.view.player_ui(ui, &self.backend, &self.texts);
                } else {
                    self.view.ui(ui, &self.backend, &self.texts, &mut None);
                }
            });
            self.next = o.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            o.textures_delta.clear(); // nothing draws them here
            let mut now = Vec::new();
            o.shapes.iter().for_each(|s| texts_of(&s.shape, &mut now));
            now
        }

        /// Draws until every answer has come: what is shown then.
        pub(super) fn settle(&mut self) -> Vec<String> {
            for _ in 0..1500 {
                self.frame(vec![]);
                if self.view.busy == 0 && self.view.launcher.is_some() {
                    self.frame(vec![]);
                    let next = self.view.zips.iter().find(|z| !matches!(z.at, At::Done(..)));
                    if self.view.busy == 0 && next.is_none_or(|z| matches!(z.at, At::Asks(_))) {
                        return self.frame(vec![]).into_iter().map(|(t, _)| t).collect();
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the answers did not come");
        }

        /// Clicks the first `label` there is: what is shown when it is done.
        fn click(&mut self, label: &str) -> Vec<String> {
            self.settle();
            let shown = self.frame(vec![]);
            let at = shown.iter().find(|(t, _)| t == label).unwrap_or_else(|| panic!("{label:?} is not shown: {shown:?}")).1.center();
            self.click_at(at);
            self.settle()
        }

        pub(super) fn click_at(&mut self, at: egui::Pos2) {
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(vec![egui::Event::PointerMoved(at)]);
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            self.frame(vec![egui::Event::PointerGone]);
        }

        /// The Player tab with a list of every kind of mod.
        pub(super) fn player(launcher_now: Value) -> Tab {
            let mut tab = Tab::new(launcher_now);
            tab.player = true;
            tab.fake.lock().unwrap().all = json!([
                { "kind": "archive", "id": "one", "name": "one", "version": "1.2", "author": "Ann", "description": "", "on": true, "menu": false, "aside": false },
                { "kind": "archive", "id": "t\u{fc} o", "name": "t\u{fc} o", "version": "", "author": "", "description": "", "on": false, "menu": false, "aside": false },
                { "kind": "asi", "id": "Menu.asi", "name": "Menu", "version": "", "author": "", "description": "", "on": true, "menu": true, "aside": false },
                { "kind": "asi", "id": "Left.asi", "name": "Left", "version": "", "author": "", "description": "", "on": false, "menu": false, "aside": true },
                { "kind": "lua", "id": "fly-cam", "name": "Fly camera", "version": "3", "author": "", "description": "", "on": true, "menu": false, "aside": false },
                { "kind": "lua", "id": "plain", "name": "plain", "version": "", "author": "", "description": "", "on": true, "menu": false, "aside": false },
            ]);
            tab.view.last_ui = None;
            tab.settle();
            tab
        }

        /// Where the row of the mod `name` is.
        fn row(&mut self, name: &str) -> egui::Rect {
            let shown = self.frame(vec![]);
            shown.iter().find(|(t, _)| t == name).unwrap_or_else(|| panic!("{name:?} is not shown: {shown:?}")).1
        }

        /// Clicks the switch in the row of the mod `name`, which is at the end of the page's width.
        fn switch(&mut self, name: &str) {
            let y = self.row(name).center().y + 8.0;
            self.click_at(egui::pos2(860.0, y));
        }

        /// The texts there are now, with no wait.
        pub(super) fn now(&mut self) -> Vec<String> {
            self.frame(vec![]).into_iter().map(|(t, _)| t).collect()
        }

        pub(super) fn hold(&self, hold: bool) {
            self.fake.lock().unwrap().hold = hold;
        }

        pub(super) fn posts(&self) -> Vec<String> {
            std::mem::take(&mut self.fake.lock().unwrap().posts)
        }

        pub(super) fn bodies(&self) -> Vec<String> {
            std::mem::take(&mut self.fake.lock().unwrap().gta5.bodies)
        }
    }

    /// With no launcher chosen the tab asks, names no folder for the loader and sends no change. After the pick it goes on.
    #[test]
    fn a_change_waits_for_the_launcher() {
        let has = |shown: &[String], what: &str| shown.iter().any(|t| t.contains(what));
        // a good pick: which one and its folder, no question
        let mut tab = Tab::new(launcher(Some("larp"), LARP));
        let shown = tab.settle();
        assert!(has(&shown, "Launcher: larp") && shown.contains(&LARP.to_string()) && has(&shown, "no loader") && !has(&shown, ASKS), "{shown:?}");
        // none, or one whose folder is gone, which the server gives in the same words
        let mut tab = Tab::new(launcher(None, VICTORY));
        let shown = tab.settle();
        assert!(has(&shown, ASKS) && has(&shown, "larp (found)") && shown.contains(&"darner".to_string()), "{shown:?}");
        assert!(!has(&shown, "Launcher:") && !has(&shown, "no loader") && !shown.contains(&"Cancel".to_string()), "{shown:?}");
        for what in ["Build and install", "Live: off", "Redeploy all", "Uninstall", "\u{2193}"] {
            let shown = tab.click(what);
            assert!(has(&shown, ASKS) && shown.contains(&"Cancel".to_string()), "{what}: {shown:?}");
            assert_eq!(tab.posts(), [""; 0], "{what}");
        }
        // cancelled, or another tab shown: the pick that comes later does not do it
        tab.click("Cancel");
        tab.click("Build and install");
        tab.view.left();
        tab.click("larp (found)");
        assert_eq!(tab.posts(), ["/api/launcher?id=larp"]);
        let shown = tab.settle();
        assert!(has(&shown, "Launcher: larp") && has(&shown, &format!("Mods go into {LARP}.")) && !has(&shown, ASKS), "{shown:?}");
        // picked while it waits: it goes on, into the folder of that pick
        let mut tab = Tab::new(launcher(None, VICTORY));
        tab.click("Build and install");
        tab.click("larp (found)");
        assert_eq!(tab.posts(), ["/api/launcher?id=larp".to_string(), format!("/api/build?closed=1&name=my-mod&version=&author=&description=&root={}", enc(LARP))]);
        // a mod of the list shown is only touched when the folder picked is the list's
        for (pick, folder, goes_on) in [("larp (found)", "larp", false), ("victory (found)", "victory", true)] {
            let mut tab = Tab::new(launcher(None, VICTORY));
            tab.click("Uninstall");
            tab.click(pick);
            let mut want = vec![format!("/api/launcher?id={folder}")];
            if goes_on {
                want.push(format!("/api/uninstall?closed=1&name=one&root={}", enc(VICTORY)));
            }
            assert_eq!(tab.posts(), want);
        }
    }

    /// Each change names the folder that is shown, so the server can refuse it when the launcher was changed. Then the tab says so
    /// and shows what is there now: another folder, or the question when the picked one is gone.
    #[test]
    fn every_change_names_the_folder_shown() {
        let mut tab = Tab::new(launcher(Some("larp"), LARP));
        let root = format!("root={}", enc(LARP));
        for (what, sent) in [
            ("Build and install", "/api/build?closed=1&name=my-mod&version=&author=&description=&"),
            ("Live: off", "/api/job?kind=live&"),
            ("Redeploy all", "/api/job?kind=redeploy&closed=1&"),
            ("Uninstall", "/api/uninstall?closed=1&name=one&"),
            ("\u{2193}", "/api/order?closed=1&name=one&to=2&"),
            ("Copy the mod loader here", "/api/loader?"),
        ] {
            tab.click(what);
            assert_eq!(tab.posts(), [format!("{sent}{root}")], "{what}");
        }
        tab.fake.lock().unwrap().beside = false;
        tab.view.launcher = None;
        tab.view.last_ui = None;
        tab.click("Download the mod loader");
        assert_eq!(tab.posts(), [format!("/api/loader?{root}")]);
        const CHANGED: &str = "The launcher was changed, so nothing was done. Look at the list again.";
        for what in ["Build and install", "Live: off", "Uninstall", "Download the mod loader"] {
            for (then, shows) in [(launcher(Some("victory"), VICTORY), "Launcher: victory"), (launcher(None, VICTORY), ASKS)] {
                let mut tab = Tab::new(launcher(Some("larp"), LARP));
                tab.fake.lock().unwrap().beside = false;
                tab.view.last_ui = None;
                tab.settle();
                tab.fake.lock().unwrap().refuse = Some((CHANGED, then));
                let shown = tab.click(what);
                assert_eq!(tab.posts().len(), 1, "{what}");
                assert!(shown.iter().any(|t| t.contains(CHANGED)) && shown.iter().any(|t| t == shows), "{what}: {shown:?}");
            }
        }
    }

    /// darner goes to its usual folder without a question. The one beside darner.exe has its own button, which then leads back.
    /// What the server says of the folder is shown.
    #[test]
    fn darners_other_folder_is_picked_with_its_button() {
        let mut tab = Tab::new(launcher(Some("larp"), LARP));
        assert!(!tab.settle().iter().any(|t| t == "Another folder..." || t == "Usual folder"));
        tab.click("Change");
        tab.click("darner");
        assert_eq!(tab.posts(), ["/api/launcher?id=darner"]);
        tab.view.pick_folder = Box::new(|_| None);
        tab.click("Another folder...");
        assert_eq!(tab.posts(), [""; 0]);
        tab.view.pick_folder = Box::new(|title| {
            assert_eq!(title, "Choose the folder darner is in (the one with darner.exe)");
            Some("E:/d \u{fc}".into())
        });
        let shown = tab.click("Another folder...");
        assert_eq!(tab.posts(), [format!("/api/launcher?id=darner&folder={}", enc("E:/d \u{fc}"))]);
        assert!(shown.iter().any(|t| t == "E:/d/mods") && !shown.iter().any(|t| t == "Another folder..."), "{shown:?}");
        let shown = tab.click("Usual folder");
        assert_eq!(tab.posts(), ["/api/launcher?id=darner&usual=1"]);
        assert!(shown.iter().any(|t| t == "C:/darner/mods") && !shown.iter().any(|t| t.contains("mods are in")), "{shown:?}");
        let mut old = launcher(Some("darner"), "C:/darner/mods");
        old["warning"] = "your mods are in E:/d/mods".into();
        assert!(Tab::new(old.clone()).settle().iter().any(|t| t == "your mods are in E:/d/mods"));
        old["fixed"] = true.into();
        let shown = Tab::new(old).settle();
        assert!(shown.iter().any(|t| t == "your mods are in E:/d/mods") && !shown.iter().any(|t| t == "Another folder..."), "{shown:?}");
    }

    /// VODKA's folder is asked for here. With none chosen nothing is sent, and what waits goes on waiting.
    #[test]
    fn vodka_with_no_folder_chosen_sends_nothing() {
        let mut tab = Tab::new(launcher(None, VICTORY));
        tab.click("Build and install");
        tab.view.pick_folder = Box::new(|_| None);
        let shown = tab.click("vodka");
        assert_eq!(tab.posts(), [""; 0]);
        assert!(shown.iter().any(|t| t == ASKS));
        tab.view.pick_folder = Box::new(|_| Some("C:/v \u{fc}".into()));
        tab.click("vodka");
        assert_eq!(tab.posts(), [format!("/api/launcher?id=vodka&folder={}", enc("C:/v \u{fc}")), format!("/api/build?closed=1&name=my-mod&version=&author=&description=&root={}", enc("C:/v/mods"))]);
    }

    /// Files of a test's own folder, each holding its name.
    pub(super) fn files(test: &str, names: &[&str]) -> Vec<PathBuf> {
        let dir = std::env::temp_dir().join(format!("vicerpf-app-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        names.iter().map(|n| dir.join(n)).inspect(|p| std::fs::write(p, file_name(p)).unwrap()).collect()
    }

    fn sent(name: &str, folder: &str, force: bool) -> String {
        format!("/api/install?closed=1&name={}&root={}{}", enc(name), enc(folder), if force { "&force=1" } else { "" })
    }

    /// Zips are sent whole, one after another in the order they came, and what is no zip is named. The next ones clear the list.
    #[test]
    fn dropped_zips_are_installed_in_their_order() {
        let mut tab = Tab::new(launcher(Some("larp"), LARP));
        let f = files("order", &["b \u{fc}.zip", "a.ZIP", "read me.txt"]);
        tab.view.dropped(vec![f[0].clone(), f[2].clone(), f[1].clone()]);
        let shown = tab.settle();
        assert_eq!(tab.posts(), [sent("b \u{fc}.zip", LARP, false), sent("a.ZIP", LARP, false)]);
        assert_eq!(tab.fake.lock().unwrap().zips, ["b \u{fc}.zip".as_bytes(), b"a.ZIP"]);
        assert_eq!(shown.iter().filter(|t| *t == "Installed m. Start the game as usual.").count(), 2, "{shown:?}");
        assert!(shown.contains(&"Not installed, only a .zip is: read me.txt".to_string()), "{shown:?}");
        // the button: nothing picked changes nothing
        tab.view.pick_zips = Box::new(Vec::new);
        assert_eq!(tab.click("Install a mod..."), shown);
        let gone = f[0].with_file_name("gone.zip");
        let picked = vec![gone.clone(), f[1].clone()];
        tab.view.pick_zips = Box::new(move || picked.clone());
        // not there any more, then one that ends with a warning, a note and an old loader
        tab.fake.lock().unwrap().answers.push_back(("200 OK", json!({ "installed": "m", "warning": "w", "old": "old loader", "notes": ["a note", "R/a.rpf is left"], "leftovers": ["R/a.rpf"] })));
        let shown = tab.click("Install a mod...");
        assert_eq!(tab.posts(), [sent("a.ZIP", LARP, false)]);
        assert!(shown.iter().any(|t| t.starts_with("gone.zip was not installed: ")), "{shown:?}");
        assert!(shown.contains(&"Installed m. The game still needs the mod loader before it opens it: see the top of this page.\nWarning: old loader\na note".to_string()), "{shown:?}");
        assert!(!shown.iter().any(|t| t.contains("read me.txt") || t.contains("as usual")), "{shown:?}");
        assert_eq!(tab.view.zips.iter().map(|z| matches!(z.at, At::Done(_, How::Good))).collect::<Vec<_>>(), [false, false]);
        std::fs::remove_dir_all(gone.parent().unwrap()).unwrap();
    }

    /// A mod for another game version is asked about while the ones after it wait. Refused ones say why.
    #[test]
    fn a_zip_for_another_game_version_is_asked_about() {
        let mut tab = Tab::new(launcher(Some("larp"), LARP));
        let f = files("version", &["a.zip", "b.zip", "c.zip"]);
        let other = ("409 Conflict", json!({ "error": "m was made for game version 1", "want": "1", "have": "2" }));
        tab.fake.lock().unwrap().answers.extend([other.clone(), other, ("200 OK", json!({ "installed": "b", "notes": [] })), ("400 Bad Request", json!("no mod in it"))]);
        tab.view.dropped(f.clone());
        let shown = tab.settle();
        assert_eq!(tab.posts(), [sent("a.zip", LARP, false)]);
        for what in ["m was made for game version 1", "Install it anyway", "b.zip is waiting.", "c.zip is waiting."] {
            assert!(shown.contains(&what.to_string()), "{what}: {shown:?}");
        }
        let shown = tab.click("Cancel");
        assert_eq!(tab.posts(), [sent("b.zip", LARP, false)]);
        assert!(shown.contains(&"a.zip was not installed.".to_string()), "{shown:?}");
        let shown = tab.click("Install it anyway");
        assert_eq!(tab.posts(), [sent("b.zip", LARP, true), sent("c.zip", LARP, false)]);
        assert!(shown.contains(&"Installed b. Start the game as usual.".to_string()) && shown.contains(&"c.zip was not installed: no mod in it".to_string()), "{shown:?}");
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// The launcher was changed while another tab was shown: a zip dropped there goes into the folder of the new one.
    #[test]
    fn a_dropped_zip_goes_to_the_launcher_there_is_now() {
        let mut tab = Tab::new(launcher(Some("larp"), LARP));
        let f = files("changed", &["a.zip"]);
        tab.fake.lock().unwrap().launcher = launcher(Some("victory"), VICTORY);
        tab.view.last_ui = None;
        tab.view.dropped(f.clone());
        tab.settle();
        assert_eq!(tab.posts(), [sent("a.zip", VICTORY, false)]);
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// With no launcher chosen nothing is sent before the pick, and all zips dropped until then go into the folder of that pick.
    #[test]
    fn zips_wait_for_the_launcher() {
        let mut tab = Tab::new(launcher(None, VICTORY));
        let f = files("launcher", &["a.zip", "b.zip"]);
        for p in &f {
            tab.view.dropped(vec![p.clone()]);
            let shown = tab.settle();
            assert!(shown.iter().any(|t| t == ASKS) && tab.posts().is_empty(), "{shown:?}");
        }
        tab.click("larp (found)");
        assert_eq!(tab.posts(), ["/api/launcher?id=larp".to_string(), sent("a.zip", LARP, false), sent("b.zip", LARP, false)]);
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// Nothing drops a zip that waits for the launcher without a word: not another tab, not another change. Cancel names it.
    #[test]
    fn a_waiting_zip_is_not_lost() {
        let f = files("kept", &["a.zip", "b.zip"]);
        let build = format!("/api/build?closed=1&name=my-mod&version=&author=&description=&root={}", enc(LARP));
        let waits = |shown: &[String]| ["a.zip is waiting.", "b.zip is waiting.", ASKS, "Cancel"].iter().all(|w| shown.iter().any(|t| t == w));
        let mut tab = Tab::new(launcher(None, VICTORY));
        tab.view.dropped(f.clone());
        assert!(waits(&tab.settle()));
        // another tab, some frames long, and back
        for _ in 0..3 {
            tab.view.install_next(&tab.ctx, &tab.backend, &tab.texts);
            tab.view.left();
        }
        let shown = tab.settle();
        assert!(waits(&shown), "{shown:?}");
        // another change waits too: it goes first, then the zips
        let shown = tab.click("Build and install");
        assert!(waits(&shown), "{shown:?}");
        assert_eq!(tab.posts(), [""; 0]);
        tab.click("larp (found)");
        assert_eq!(tab.posts(), ["/api/launcher?id=larp".to_string(), build, sent("a.zip", LARP, false), sent("b.zip", LARP, false)]);
        // cancelled: each is named, and the pick that comes later installs none
        let mut tab = Tab::new(launcher(None, VICTORY));
        tab.view.dropped(f.clone());
        tab.settle();
        let shown = tab.click("Cancel");
        assert!(["a.zip was not installed.", "b.zip was not installed."].iter().all(|w| shown.iter().any(|t| t == w)) && !shown.contains(&"Cancel".to_string()), "{shown:?}");
        tab.click("larp (found)");
        assert_eq!(tab.posts(), ["/api/launcher?id=larp"]);
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// vicerpf stopped and is opened again: the zip that was on its way is over, the ones after it are installed, everything is read from
    /// the new one, and what was typed is still there.
    #[test]
    fn another_vicerpf_takes_the_zips_that_wait() {
        let f = files("again", &["a.zip", "b.zip", "c.zip"]);
        let mut tab = Tab::new(launcher(Some("larp"), LARP));
        tab.hold(true);
        tab.view.dropped(f[..2].to_vec());
        while tab.fake.lock().unwrap().zips.is_empty() {
            tab.now();
        }
        tab.view.dropped(f[2..].to_vec());
        tab.view.name = "typed".into();
        tab.view.staged = vec!["old.xml".into()];
        tab.view.removed = vec!["gone.xml".into()];
        (tab.view.changing, tab.view.sure) = (vec![("one".into(), "x")], Some(("one".into(), Instant::now())));
        tab.view.job = Some(Job { id: 1, kind: "redeploy".into(), log: Vec::new(), next: 0, running: true, ended: None, lost: None, polling: false, last_poll: Instant::now() });
        tab.view.note = Some(("the old one's".into(), How::Bad));
        let mut other = Tab::new(launcher(Some("victory"), VICTORY));
        other.posts();
        tab.view.forget(&tab.texts);
        let v = &tab.view;
        assert!(v.staged.is_empty() && v.removed.is_empty() && v.changing.is_empty() && v.sure.is_none() && v.job.is_none() && v.note.is_none() && v.launcher.is_none() && v.busy == 0);
        std::mem::swap(&mut tab.backend, &mut other.backend);
        std::mem::swap(&mut tab.fake, &mut other.fake);
        other.hold(false);
        let shown = tab.settle();
        assert!(shown.iter().any(|t| t.starts_with("a.zip was not installed: the file could not be sent.")), "{shown:?}");
        // b was for larp's folder already, and c goes where the new one says
        assert_eq!(tab.posts(), [sent("b.zip", LARP, false), sent("c.zip", VICTORY, false)]);
        assert_eq!((tab.view.name.as_str(), tab.view.mods.root.as_str()), ("typed", VICTORY));
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// The window is closed while zips are installed: the one on its way is waited for, and each that is not installed is named before
    /// the window goes.
    #[test]
    fn closing_names_the_zips_that_are_not_installed() {
        use crate::backend::tests::frame;
        use egui::ViewportCommand::{CancelClose, Close};
        const LEAVE: &str = "Close the window again to leave. You can install them the next time.";
        let old = ("409 Conflict", json!({ "error": "it is for 1.0.0.0" }));
        let bad = ("400 Bad Request", json!("no space left"));
        for (names, answer, says) in [
            (&["a.zip", "b.zip", "c.zip"][..], None, &["b.zip was not installed.", "c.zip was not installed."][..]),
            (&["a.zip"], None, &[]),
            (&["a.zip"], Some(old), &["a.zip was not installed."]),
            (&["a.zip"], Some(bad), &["a.zip was not installed: no space left"]),
        ] {
            let Tab { view, backend, fake, ctx, .. } = Tab::new(launcher(Some("larp"), LARP));
            let f = files("closing", names);
            let mut app = crate::App::start(None);
            // or the test would write the app's settings
            app.saved = true;
            (app.langs, app.tab) = (vec![("en".into(), "English".into(), false)], crate::Tab::Changes);
            (app.changes, app.backend) = (view, Some(backend));
            {
                let mut f = fake.lock().unwrap();
                f.hold = true;
                f.answers.extend(answer);
            }
            app.changes.dropped(f.clone());
            let until = |app: &mut crate::App, what: &str, ok: &dyn Fn(&crate::App, &[String], &[egui::ViewportCommand]) -> bool| {
                let start = Instant::now();
                loop {
                    let (shown, does) = frame(app, &ctx, false);
                    if ok(app, &shown, &does) {
                        return shown;
                    }
                    assert!(start.elapsed() < Duration::from_secs(30), "{what}: {shown:?}");
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            until(&mut app, "the first zip is not sent", &|_, _, _| fake.lock().unwrap().zips.len() == 1);
            // the test's server has no program of its own, so for the app it has ended
            assert_eq!(frame(&mut app, &ctx, true).1, if names.len() > 1 { vec![CancelClose] } else { vec![] });
            for _ in 0..5 {
                let (shown, does) = frame(&mut app, &ctx, false);
                assert!(does.is_empty() && shown.iter().filter(|t| t.contains("was not installed")).count() == names.len() - 1, "{shown:?} {does:?}");
            }
            fake.lock().unwrap().hold = false;
            if says.is_empty() {
                until(&mut app, "the window stays", &|_, _, does| does == [Close]);
            } else {
                let shown = until(&mut app, "it is not said", &|a, shown, _| !a.changes.sending() && shown.iter().any(|t| t == LEAVE));
                assert_eq!(shown.iter().filter(|t| t.contains("was not installed")).collect::<Vec<_>>(), says.iter().collect::<Vec<_>>());
                // it is there to be read, until the X is clicked again
                std::thread::sleep(crate::SAYS);
                assert!(frame(&mut app, &ctx, false).1.is_empty());
                assert!(frame(&mut app, &ctx, true).1.is_empty(), "the window was kept open");
            }
            assert_eq!(fake.lock().unwrap().zips.len(), 1, "a zip was sent after the X");
            std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
        }
        // with no game open yet
        let mut app = crate::App::start(None);
        app.changes.dropped(vec!["a.zip".into()]);
        let ctx = egui::Context::default();
        let (shown, does) = frame(&mut app, &ctx, true);
        assert!(does == [CancelClose] && ["a.zip was not installed.", LEAVE].iter().all(|w| shown.iter().any(|t| t == w)), "{shown:?} {does:?}");
    }

    /// What the tab showed before the X is not said again: the window goes at once. A zip dropped after the X is not sent.
    #[test]
    fn closing_is_about_the_zips_that_were_not_done_yet() {
        use crate::backend::tests::frame;
        use egui::ViewportCommand::{CancelClose, Close};
        let f = files("said", &["a.zip", "b.zip"]);
        let mut tab = Tab::new(launcher(Some("larp"), LARP));
        tab.fake.lock().unwrap().answers.push_back(("400 Bad Request", json!("no space left")));
        tab.view.dropped(f[..1].to_vec());
        assert!(tab.settle().iter().any(|t| t.starts_with("a.zip was not installed: no space left")));
        let Tab { view, backend, fake, ctx, .. } = tab;
        let mut app = crate::App::start(None);
        // or the test would write the app's settings
        app.saved = true;
        (app.langs, app.tab) = (vec![("en".into(), "English".into(), false)], crate::Tab::Changes);
        (app.changes, app.backend) = (view, Some(backend));
        assert!(!frame(&mut app, &ctx, true).1.contains(&CancelClose));
        assert_eq!(frame(&mut app, &ctx, false).1, [Close]);
        // the frame that gets the drop
        let raw = egui::RawInput { dropped_files: vec![std::sync::Arc::new(crate::tests::File(f[1].clone())) as _], ..Default::default() };
        let _ = ctx.run_ui(raw, |ui| app.draw(ui));
        let (shown, _) = frame(&mut app, &ctx, false);
        assert!(shown.iter().any(|t| t == "b.zip was not installed."), "{shown:?}");
        assert_eq!(fake.lock().unwrap().zips.len(), 1, "a zip was sent after the X");
        assert!(!frame(&mut app, &ctx, false).1.contains(&CancelClose));
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// Cancel on the launcher question with no zip that waits leaves what is said about the last ones.
    #[test]
    fn cancel_keeps_what_was_said() {
        let mut tab = Tab::new(launcher(Some("larp"), LARP));
        let f = files("cancel", &["a.zip"]);
        tab.view.dropped(f.clone());
        let said = |shown: &[String]| shown.iter().any(|t| t.starts_with("Installed m."));
        assert!(said(&tab.settle()));
        tab.fake.lock().unwrap().launcher = launcher(None, VICTORY);
        tab.view.last_ui = None;
        tab.settle();
        assert!(tab.click("Build and install").contains(&"Cancel".to_string()));
        let shown = tab.click("Cancel");
        assert!(said(&shown), "{shown:?}");
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// Dropped during another change, and then another tab is opened: installed when that change is done, with no look at this tab.
    #[test]
    fn a_zip_dropped_during_a_change_is_installed_from_any_tab() {
        let mut tab = Tab::new(launcher(Some("larp"), LARP));
        let f = files("during", &["a.zip"]);
        tab.view.busy = 1;
        tab.view.dropped(f.clone());
        assert!(tab.frame(vec![]).iter().any(|(t, _)| t == "a.zip is waiting."));
        assert_eq!(tab.posts(), [""; 0]);
        tab.view.busy = 0;
        for _ in 0..1000 {
            tab.view.install_next(&tab.ctx, &tab.backend, &tab.texts);
            tab.view.left();
            if tab.view.zips.first().is_some_and(|z| matches!(z.at, At::Done(..))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(tab.posts(), [sent("a.zip", LARP, false)]);
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// vicerpf stopped while a zip waited for a launcher to be picked, and is opened again on another tab: the new one is asked for
    /// its launcher before anything is said of the zip.
    #[test]
    fn a_zip_that_waits_for_a_launcher_asks_another_vicerpf() {
        let mut tab = Tab::new(launcher(None, ""));
        let mut other = Tab::new(launcher(Some("victory"), VICTORY));
        let f = files("other", &["a.zip"]);
        tab.view.dropped(f.clone());
        let until = |tab: &mut Tab, ok: &dyn Fn(&ChangesView) -> bool| {
            for _ in 0..1000 {
                tab.view.install_next(&tab.ctx, &tab.backend, &tab.texts);
                if ok(&tab.view) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("it never came to that");
        };
        until(&mut tab, &|v| v.busy == 0 && v.launcher.as_ref().is_some_and(|l| !l.chosen));
        assert_eq!((tab.view.given.len(), tab.view.look), (1, false));
        tab.view.forget(&tab.texts);
        std::mem::swap(&mut tab.backend, &mut other.backend);
        std::mem::swap(&mut tab.fake, &mut other.fake);
        until(&mut tab, &|v| v.zips.first().is_some_and(|z| matches!(z.at, At::Done(..))));
        assert_eq!(tab.posts(), [sent("a.zip", VICTORY, false)]);
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// The server says nothing about the launcher: the zip is named as not installed, and nothing is sent.
    #[test]
    fn a_zip_with_no_launcher_read_says_so() {
        let mut view = ChangesView::default();
        let (ctx, texts) = (egui::Context::default(), Texts::default());
        // nobody listens there
        let at = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let b = Backend::at(format!("http://{at}"));
        view.dropped(vec!["a.zip".into()]);
        for _ in 0..2000 {
            view.install_next(&ctx, &b, &texts);
            if !view.zips.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(view.zips[0].at, At::Done("a.zip was not installed: The launcher could not be read, so nothing was done.".into(), How::Bad));
    }

    #[test]
    fn a_staged_file_names_the_entry_to_show() {
        assert_eq!(entry_of("a.rpf/b/c.xml"), "/a.rpf/b/c");
        assert_eq!(entry_of("a.rpf/tex.ytd/0.png"), "/a.rpf/tex.ytd");
        assert_eq!(entry_of("a.rpf/b.bin"), "/a.rpf/b.bin");
    }

    /// The whole way from the backend's answers to the tab, drawn with no window: a job shows as running,
    /// one answer is missed, and then it shows as failed.
    #[test]
    fn a_failed_job_shows_as_failed_in_the_tab() {
        use std::io::{BufRead, BufReader, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let b = Backend::at(format!("http://{}", server.local_addr().unwrap()));
        std::thread::spawn(move || {
            let mut asked = 0;
            for s in server.incoming() {
                let mut s = s.unwrap();
                let mut head = BufReader::new(&s).lines().map_while(Result::ok).take_while(|l| !l.is_empty());
                let path = head.next().unwrap_or_default();
                head.for_each(drop);
                let body = if path.contains("/api/job-log?id=7&") {
                    asked += 1;
                    if asked == 1 {
                        continue; // hangs up without an answer
                    }
                    json!({ "lines": ["it broke"], "next": 1, "running": false, "ended": "failed (exit 1)" })
                } else {
                    json!({})
                }
                .to_string();
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let (mut v, texts, ctx) = (ChangesView::default(), Texts::default(), egui::Context::default());
        v.tx.send(Msg::Job(7, "redeploy".into())).unwrap();
        let mut drawn = Vec::new();
        for _ in 0..150 {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 1400.0))), ..Default::default() };
            let mut o = ctx.run_ui(raw, |ui| v.ui(ui, &b, &texts, &mut None));
            o.textures_delta.clear(); // nothing draws them here
            let mut now = Vec::new();
            o.shapes.iter().for_each(|s| texts_of(&s.shape, &mut now));
            for t in now.into_iter().map(|(t, _)| t).filter(|t| t.starts_with("redeploy: ") || t == "it broke") {
                if !drawn.contains(&t) {
                    drawn.push(t);
                }
            }
            if drawn.len() == 3 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(drawn, ["redeploy: running", "redeploy: failed (exit 1)", "it broke"]);
    }

    /// Every mod with what it is, and the notes for the kinds there are.
    #[test]
    fn the_player_tab_lists_every_mod() {
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        let shown = tab.settle();
        let has = |what: &str| shown.iter().any(|t| t == what);
        for what in ["Mods", "Launcher: larp", "Warning: no loader", "one", "Archive 1.2, by Ann", "t\u{fc} o", "Archive", "Menu", "Menu (.asi), only one is on at a time", "Left",
            ".asi. ViceHook left it out after a crash. ViceMenu turns it on again, under Mods.", "Fly camera", "Lua 3, in scripts\\fly-cam", "plain", "Lua", "Install a mod...", "or drop its .zip here",
            "Close the game before you change a mod.", "To remove an .asi mod, delete its file there.", "To remove a Lua mod, delete its folder in scripts there."] {
            assert!(has(what), "{what}: {shown:?}");
        }
        assert!(has(&format!("The mods are in {LARP}")) && !has(LARP) && !has("No mods yet."), "{shown:?}");
        // only an archive mod has the button
        assert_eq!(shown.iter().filter(|t| *t == "Uninstall").count(), 2);
        // the Changes tab says which ones it does not list
        tab.player = false;
        assert!(tab.settle().contains(&"Off: t\u{fc} o. The Player tab turns them on.".to_string()));
        // with no archive mod the loader is no warning, but it can be had
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        tab.fake.lock().unwrap().all.as_array_mut().unwrap().drain(..4);
        tab.view.last_ui = None;
        let shown = tab.settle();
        let quiet = format!("Archive mods need the mod loader (vicerpf_mods.dll). It is not in {LARP} yet.");
        assert!(shown.contains(&quiet) && shown.contains(&"Copy the mod loader here".to_string()) && !shown.iter().any(|t| t.contains("Warning:")), "{shown:?}");
        assert!(!shown.iter().any(|t| t.contains("no loader") || t.contains(".asi mod") || t.contains("archive mod")) && shown.contains(&"Fly camera".to_string()), "{shown:?}");
    }

    /// No mods, no launcher and no answer yet are three different things.
    #[test]
    fn an_empty_player_tab_says_why() {
        const PICK: &str = "Pick your launcher first. Its mods are listed here then.";
        let mut tab = Tab::new(launcher(Some("larp"), LARP));
        tab.player = true;
        let shown = tab.settle();
        assert!(shown.contains(&"No mods yet.".to_string()) && !shown.contains(&PICK.to_string()), "{shown:?}");
        // a new player finds the loader before the first mod
        tab.posts();
        tab.click("Copy the mod loader here");
        assert_eq!(tab.posts().len(), 1);
        (tab.view.mods, tab.view.launcher) = Default::default();
        tab.view.last_ui = None;
        let shown = tab.now();
        assert!(!shown.iter().any(|t| t == "No mods yet." || t == PICK), "{shown:?}");
        tab.settle();
        tab.view.mods = Default::default();
        assert!(!tab.now().contains(&"No mods yet.".to_string()));
        // the server's list is of a folder nobody picked
        let mut tab = Tab::player(launcher(None, VICTORY));
        let shown = tab.settle();
        assert!(shown.contains(&PICK.to_string()) && shown.contains(&ASKS.to_string()), "{shown:?}");
        assert!(!shown.iter().any(|t| t == "one" || t == "No mods yet." || t.contains("loader") || t.contains(VICTORY)), "{shown:?}");
        assert!(!shown.iter().any(|t| ["archive mod", "Close the game", "To remove"].iter().any(|n| t.contains(n))), "{shown:?}");
    }

    /// The switch turns a mod to what it is not, names the folder that is shown, and says what came of it.
    #[test]
    fn a_switch_turns_a_mod_on_and_off() {
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        for (name, sent, says) in [("one", "archive&id=one&on=0", "one is off."), ("t\u{fc} o", "archive&id=t%C3%BC%20o&on=1", "t\u{fc} o is on."), ("Fly camera", "lua&id=fly-cam&on=0", "Fly camera is off.")] {
            tab.switch(name);
            let shown = tab.settle();
            assert_eq!(tab.posts(), [format!("/api/switch?kind={sent}&root={}", enc(LARP))]);
            assert!(shown.contains(&says.to_string()), "{shown:?}");
            assert_eq!(tab.view.note.as_ref().unwrap().1, How::Good);
        }
        // the folder of the list that was clicked in, though the launcher was changed somewhere else
        tab.view.launcher.as_mut().unwrap().root = VICTORY.into();
        tab.switch("plain");
        tab.settle();
        assert_eq!(tab.posts(), [format!("/api/switch?kind=lua&id=plain&on=0&root={}", enc(LARP))]);
        // what the last change said goes when the next one starts
        tab.hold(true);
        tab.switch("plain");
        assert!(!tab.now().iter().any(|t| t == "plain is off."));
        tab.hold(false);
        tab.settle();
        tab.posts();
        // ViceMenu turns this one on
        tab.switch("Left");
        tab.settle();
        assert_eq!(tab.posts(), [""; 0]);
        tab.fake.lock().unwrap().refuse = Some(("the game runs", launcher(Some("larp"), LARP)));
        tab.switch("Menu");
        let shown = tab.settle();
        assert!(shown.contains(&"Not done: the game runs".to_string()), "{shown:?}");
        assert_eq!((tab.view.note.as_ref().unwrap().1, tab.view.changing.len()), (How::Bad, 0));
        // vicerpf has gone: nothing is on its way
        tab.backend = Backend::reading("gone");
        tab.switch("Menu");
        assert_eq!((tab.view.changing.len(), tab.view.busy, tab.view.note.as_ref().unwrap().1), (0, 0, How::Bad));
    }

    /// While an archive mod is changed its row says so and no other archive mod can be changed. The others can.
    #[test]
    fn one_change_of_the_archives_at_a_time() {
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        tab.hold(true);
        tab.switch("one");
        assert!(tab.now().contains(&"Turning it off...".to_string()));
        tab.switch("one");
        tab.switch("t\u{fc} o");
        tab.switch("Fly camera");
        tab.switch("Fly camera");
        for at in tab.frame(vec![]).into_iter().filter(|t| t.0 == "Uninstall") {
            tab.click_at(at.1.center());
        }
        let shown = tab.now();
        assert!(shown.iter().filter(|t| *t == "Turning it off...").count() == 2 && !shown.contains(&"Uninstall it?".to_string()), "{shown:?}");
        tab.hold(false);
        assert!(!tab.settle().contains(&"Turning it off...".to_string()));
        let mut posts = tab.posts();
        posts.sort();
        assert_eq!(posts, ["archive&id=one", "lua&id=fly-cam"].map(|m| format!("/api/switch?kind={m}&on=0&root={}", enc(LARP))));
        tab.switch("t\u{fc} o");
        tab.settle();
        assert_eq!(tab.posts().len(), 1);
        // only the line of the one that has ended goes
        let other = ("lua:fly-cam".to_string(), "Turning it off...");
        tab.view.changing.push(other.clone());
        tab.switch("plain");
        tab.settle();
        assert_eq!((tab.posts().len(), &tab.view.changing[..]), (1, &[other][..]));
        tab.view.changing.clear();
        // a zip on its way is a change of them too
        let f = files("sending", &["a.zip"]);
        tab.hold(true);
        tab.view.dropped(f.clone());
        while tab.posts().is_empty() {
            tab.now();
            std::thread::sleep(Duration::from_millis(5));
        }
        tab.switch("one");
        tab.hold(false);
        tab.settle();
        assert_eq!(tab.posts(), [""; 0]);
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// Uninstall asks once more in place. A double click is not the answer, and after a while it is not asked any more.
    #[test]
    fn uninstall_is_clicked_twice() {
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        let sure = "Uninstall it?".to_string();
        let shown = tab.click("Uninstall");
        assert!(shown.contains(&sure) && shown.iter().filter(|t| *t == "Uninstall").count() == 1, "{shown:?}");
        // drawn again when nobody has answered, so the question goes by itself
        (0..5).for_each(|_| drop(tab.now()));
        assert!(tab.next > Duration::ZERO && tab.next <= Duration::from_secs(5), "{:?}", tab.next);
        // the second click of a double click: the clock is turned to it
        tab.view.sure.as_mut().unwrap().1 = Instant::now() + Duration::from_secs(3);
        assert!(tab.click(&sure).contains(&sure));
        assert_eq!(tab.posts(), [""; 0]);
        // long ago
        tab.view.sure.as_mut().unwrap().1 = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        assert!(!tab.now().contains(&sure));
        tab.click("Uninstall");
        // another change in between, and it is asked again
        tab.switch("Fly camera");
        assert!(!tab.settle().contains(&sure));
        tab.posts();
        tab.click("Uninstall");
        tab.view.sure.as_mut().unwrap().1 = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
        tab.hold(true);
        let at = tab.frame(vec![]).into_iter().find(|t| t.0 == sure).unwrap().1.center();
        tab.click_at(at);
        assert!(tab.now().contains(&"Uninstalling...".to_string()));
        tab.hold(false);
        assert!(tab.settle().contains(&"Uninstalled one.".to_string()));
        assert_eq!(tab.posts(), [format!("/api/uninstall?closed=1&name=one&root={}", enc(LARP))]);
    }

    /// "Installed one" goes when a mod is uninstalled, not when one is switched off. A zip that was not installed stays, to try it again.
    #[test]
    fn uninstall_takes_the_installed_line_away() {
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        tab.settle();
        for (name, how) in [("Installed one.", How::Good), ("Installed two. A note", How::Warned), ("c.zip was not installed: no space left", How::Bad)] {
            tab.view.zips.push(Zip { path: PathBuf::from("c.zip"), root: LARP.into(), at: At::Done(name.into(), how), force: false });
        }
        tab.switch("Fly camera");
        assert_eq!(tab.settle().iter().filter(|t| t.starts_with("Installed ")).count(), 2);
        tab.click("Uninstall");
        tab.view.sure.as_mut().unwrap().1 = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
        let shown = tab.click("Uninstall it?");
        assert!(shown.contains(&"Uninstalled one.".to_string()), "{shown:?}");
        assert!(!shown.iter().any(|t| t.starts_with("Installed ")) && shown.contains(&"Try again".to_string()), "{shown:?}");
    }

    /// With the keyboard: Space on a switch, and after the change the keyboard is on that switch again.
    #[test]
    fn the_keyboard_stays_on_the_switch() {
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        let mut sent = Vec::new();
        for _ in 0..30 {
            tab.frame(vec![key(egui::Key::Tab)]);
            tab.frame(vec![]);
            // only switches: a button would ask for a folder or a zip
            let on = tab.ctx.memory(|m| m.focused());
            if tab.view.zips.is_empty() && on.is_some_and(|id| tab.ctx.read_response(id).is_some_and(|r| r.rect.size() == egui::vec2(34.0, 18.0))) {
                tab.hold(true);
                tab.frame(vec![key(egui::Key::Space)]);
                for _ in 0..3 {
                    tab.now();
                }
                tab.hold(false);
                tab.settle();
                assert_eq!(tab.ctx.memory(|m| m.focused()), on);
                sent.extend(tab.posts());
            }
            if sent.len() == 5 {
                break;
            }
        }
        let ids: Vec<&str> = sent.iter().map(|p| p.split("id=").nth(1).unwrap().split('&').next().unwrap()).collect();
        assert_eq!(ids, ["one", "t%C3%BC%20o", "Menu.asi", "fly-cam", "plain"]);
    }

    /// The keyboard was moved on while the change went in: it stays where it is then.
    #[test]
    fn the_keyboard_is_not_taken_back() {
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        let on = |tab: &Tab| tab.ctx.memory(|m| m.focused());
        let switch = |tab: &Tab| on(tab).filter(|id| tab.ctx.read_response(*id).is_some_and(|r| r.rect.size() == egui::vec2(34.0, 18.0)));
        for _ in 0..30 {
            if switch(&tab).is_some() {
                break;
            }
            tab.frame(vec![key(egui::Key::Tab)]);
            tab.frame(vec![]);
        }
        let first = switch(&tab).expect("no switch was reached");
        tab.hold(true);
        tab.frame(vec![key(egui::Key::Space)]);
        tab.now();
        tab.now();
        tab.frame(vec![key(egui::Key::Tab)]);
        tab.now();
        let then = on(&tab);
        assert!(then.is_some() && then != Some(first));
        tab.hold(false);
        tab.settle();
        assert_eq!((on(&tab), tab.posts().len()), (then, 1));
    }

    /// The window comes to the front again: the list is read again, since a file may have been put into the folder.
    #[test]
    fn the_player_tab_reads_again_when_the_window_is_back() {
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        tab.fake.lock().unwrap().all.as_array_mut().unwrap()[0]["name"] = "new".into();
        assert!(!tab.settle().contains(&"new".to_string()));
        tab.frame(vec![egui::Event::WindowFocused(true)]);
        assert!(tab.settle().contains(&"new".to_string()));
        // not while a mod is changed: the list is read after that anyway
        tab.hold(true);
        tab.switch("Fly camera");
        let before = tab.view.busy;
        tab.frame(vec![egui::Event::WindowFocused(true)]);
        assert_eq!((before, tab.view.busy), (1, 1));
        tab.hold(false);
        tab.settle();
    }

    /// A zip that failed can be sent again with one click, into the folder of the launcher there is then. One that is in has no such button.
    #[test]
    fn a_failed_zip_is_tried_again() {
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        let f = files("again", &["a.zip", "b.zip"]);
        tab.fake.lock().unwrap().answers.push_back(("400 Bad Request", json!("no space left")));
        tab.view.dropped(f.clone());
        let shown = tab.settle();
        assert!(shown.contains(&"a.zip was not installed: no space left".to_string()) && shown.iter().filter(|t| *t == "Try again").count() == 1, "{shown:?}");
        tab.posts();
        tab.fake.lock().unwrap().launcher = launcher(Some("victory"), VICTORY);
        let shown = tab.click("Try again");
        assert_eq!(tab.posts(), [sent("a.zip", VICTORY, false)]);
        assert!(!shown.contains(&"Try again".to_string()) && !shown.iter().any(|t| t.contains("not installed")), "{shown:?}");
        // the ones after it are not done yet: its own old line goes all the same
        tab.fake.lock().unwrap().answers.extend([("400 Bad Request", json!("no space left")), ("409 Conflict", json!({ "error": "m was made for game version 1", "want": "1", "have": "2" }))]);
        tab.view.dropped(f.clone());
        assert!(tab.settle().contains(&"a.zip was not installed: no space left".to_string()));
        let shown = tab.click("Try again");
        assert!(tab.view.zips.len() == 2 && !shown.iter().any(|t| t.contains("not installed")), "{shown:?}");
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// A mod that is in while the loader is missing is news in yellow, not in red. The closing window still names it.
    #[test]
    fn a_missing_loader_is_a_warning() {
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        let f = files("warned", &["a.zip"]);
        tab.fake.lock().unwrap().answers.push_back(("200 OK", json!({ "installed": "m", "warning": "w", "notes": [] })));
        tab.view.dropped(f.clone());
        tab.settle();
        assert!(matches!(&tab.view.zips[0].at, At::Done(s, How::Warned) if s.starts_with("Installed m.")), "{:?}", tab.view.zips[0].at);
        // so is one that was made for an older game
        tab.fake.lock().unwrap().answers.push_back(("200 OK", json!({ "installed": "m", "old": "made for an older game", "notes": [] })));
        tab.view.dropped(f.clone());
        tab.settle();
        assert!(matches!(&tab.view.zips[0].at, At::Done(s, How::Warned) if s.contains("made for an older game")), "{:?}", tab.view.zips[0].at);
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// The window opens on the Player tab, and on Browse when another tab was picked last. A zip dropped on the Player tab leaves it there.
    #[test]
    fn the_window_opens_on_the_tab_picked_last() {
        use crate::{App, Tab as Page};
        let dir = std::env::temp_dir().join(format!("vicerpf-app-tab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("new/app.json");
        let kept = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();
        let start = |picked| {
            let Tab { view, backend, ctx, .. } = Tab::new(launcher(Some("larp"), LARP));
            let mut app = App::start(None);
            app.open_on(Some(file.clone()), picked);
            app.game = " C:/game ".into();
            (app.langs, app.changes, app.backend) = (vec![("en".into(), "English".into(), false)], view, Some(backend));
            (app, ctx)
        };
        let draw = |app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>, dropped: Vec<PathBuf>| {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), events, dropped_files: dropped.into_iter().map(|p| std::sync::Arc::new(crate::tests::File(p)) as _).collect(), ..Default::default() };
            let mut o = ctx.run_ui(raw, |ui| app.draw(ui));
            o.textures_delta.clear(); // nothing draws them here
            let mut now = Vec::new();
            o.shapes.iter().for_each(|s| texts_of(&s.shape, &mut now));
            now
        };
        let click = |app: &mut App, ctx: &egui::Context, label: &str| {
            let at = draw(app, ctx, vec![], vec![]).into_iter().find(|t| t.0 == label).unwrap_or_else(|| panic!("{label}")).1.center();
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for e in [egui::Event::PointerMoved(at), button(true), button(false), egui::Event::PointerGone] {
                draw(app, ctx, vec![e], vec![]);
            }
            draw(app, ctx, vec![], vec![]);
        };
        // the first start of all
        let (mut app, ctx) = start(false);
        assert!(app.tab == Page::Player);
        draw(&mut app, &ctx, vec![], vec![]);
        assert_eq!(kept(), json!({ "game": "C:/game", "tab": "player" }));
        let f = files("drop", &["a.zip"]);
        std::fs::write(&f[0], b"PK vicerpf-mod.json").unwrap();
        draw(&mut app, &ctx, vec![], f.clone());
        assert!(app.tab == Page::Player);
        // what the tab asks is asked until another one is shown
        app.changes.sure = Some(("archive:one".into(), Instant::now()));
        app.changes.waiting = Some(Waiting { act: Act::Live, listed: String::new(), picked: None });
        draw(&mut app, &ctx, vec![], vec![]);
        assert!(app.changes.sure.is_some() && app.changes.waiting.is_some());
        click(&mut app, &ctx, "Browse");
        assert!(app.tab == Page::Browse && app.changes.sure.is_none() && app.changes.waiting.is_none());
        assert_eq!(kept()["tab"], "files");
        // dropped on another tab: shown where the mods are, and that was no pick
        draw(&mut app, &ctx, vec![], f.clone());
        assert!(app.tab == Page::Changes && !app.changes.gta5.open);
        // one that isn't made for GTA VI goes to the page for those
        click(&mut app, &ctx, "Browse");
        std::fs::write(&f[0], b"PK a car").unwrap();
        draw(&mut app, &ctx, vec![], f.clone());
        assert!(app.tab == Page::Player && app.changes.gta5.open);
        let (mut app, ctx) = start(false);
        assert!(app.tab == Page::Browse);
        draw(&mut app, &ctx, vec![], vec![]);
        assert_eq!(kept(), json!({ "game": "C:/game", "tab": "files" }));
        click(&mut app, &ctx, "Player");
        assert_eq!(kept()["tab"], "player");
        // VICERPF_APP_TAB picks the first tab and changes nothing that is kept
        let (mut app, ctx) = start(true);
        assert!(app.tab == Page::Browse);
        for _ in 0..3 {
            draw(&mut app, &ctx, vec![], vec![]);
        }
        assert_eq!(kept()["tab"], "player");
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }
}
