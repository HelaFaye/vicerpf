//! "Add a GTA V mod...", a page of the Player tab. What is dropped or picked goes to the server (/api/gta5/new, file, find), which says what
//! it is, and one button adds it to the game (/api/gta5/add). The state (/api/gta5/state) says how far that is, Cancel stops it, and Undo
//! takes it out again. As the old window's page. It is part of `ChangesView`: one change of the mods at a time, whichever page it is from.

use super::*;
use std::sync::mpsc::RecvTimeoutError;

/// The server's sentences: found again here, so they are said in the person's language.
#[path = "../../src/gta5texts.rs"]
pub(crate) mod say;

const VICEMENU: &str = "https://vicehook.com";
const WIKI: &str = "https://vicehook.com/vicerpf/wiki/gta5-window.html";
/// How often the state is asked for while the server works.
const EVERY: Duration = Duration::from_millis(400);
/// Said about a mod that is dropped while there is another one.
const BUSY: &str = "One moment, vicerpf is still busy with the mod before this one.";
/// How long a button says "Copied".
const COPIED: Duration = Duration::from_secs(2);

/// What the server said, in the person's language. A sentence that isn't known stays as it is.
fn own(said: &str, t: &Texts) -> String {
    say::all().find_map(|text| Some((text, say::values(text, said)?))).map_or_else(|| said.to_string(), |(text, with)| say::fill(t.t(text), &with))
}

/// The title of a mod. The one of a file with the handling of many cars is a count of them, so it is said in the person's language.
fn titled(title: &str, t: &Texts) -> String {
    match say::values(say::MANY_CARS, title) {
        Some(n) if n[0].1.parse::<u32>().is_ok() => say::fill(t.t(say::MANY_CARS), &n),
        _ => title.to_string(),
    }
}

/// The numbers of a spot, x y z with spaces or commas between them.
fn is_spot(s: &str) -> bool {
    let all: Vec<_> = s.split(|c: char| c.is_whitespace() || c == ',').filter(|n| !n.is_empty()).map(str::parse::<f32>).collect();
    all.len() == 3 && all.iter().all(|n| n.as_ref().is_ok_and(|n| n.is_finite()))
}

/// Whether the zip `p` is a mod for GTA VI that vicerpf or its template made: it has a vicerpf-mod.json. The list of a zip's files is at
/// its end.
fn for_gta_vi(p: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    const MARK: &[u8] = b"vicerpf-mod.json";
    let end = || -> std::io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(p)?;
        let from = f.metadata()?.len().saturating_sub(1 << 20);
        f.seek(SeekFrom::Start(from))?;
        let mut end = Vec::new();
        f.take(1 << 20).read_to_end(&mut end)?;
        Ok(end)
    };
    end().is_ok_and(|e| e.windows(MARK.len()).any(|w| w == MARK))
}

/// What the page calls what was dropped.
fn called(files: &[PathBuf], t: &Texts) -> String {
    match files {
        [one] => file_name(one),
        all => t.t("{n} files").replace("{n}", &all.len().to_string()),
    }
}

/// One thing a mod adds, and what was chosen for it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Item {
    n: u64,
    /// car, van, bike, ped, map or handling
    kind: String,
    title: String,
    /// the name it gets when none is typed
    name: String,
    bases: Vec<String>,
    secs: u64,
    /// why it can't be added
    why: Option<String>,
    /// how long its name can be
    most: usize,
    /// where a map goes, in words
    place: String,
    on: bool,
    typed: String,
    shown: String,
    base: String,
    /// None: it has no color to choose
    colour: Option<[u8; 3]>,
    /// it keeps the color of the game's car
    as_it_is: bool,
    /// a map goes to `spot`, not to the place it has
    elsewhere: bool,
    spot: String,
    turn: u32,
    lamps: bool,
    keep: bool,
}

impl Item {
    fn read(v: &Value) -> Item {
        let colour = v["colour"].as_str().and_then(|c| egui::Color32::from_hex(c).ok()).map(|c| [c.r(), c.g(), c.b()]);
        let why = v["why"].as_str().map(String::from);
        Item {
            n: v["n"].as_u64().unwrap_or(0),
            kind: text(v, "kind"),
            title: text(v, "title"),
            name: text(v, "name"),
            bases: parse_staged(&v["bases"]),
            secs: v["secs"].as_u64().unwrap_or(0),
            on: why.is_none(),
            why,
            most: v["most"].as_u64().unwrap_or(15) as usize,
            place: text(v, "place"),
            typed: text(v, "name"),
            shown: text(v, "shown"),
            base: text(v, "base"),
            colour,
            as_it_is: false,
            elsewhere: false,
            spot: text(v, "at"),
            turn: 0,
            lamps: true,
            keep: false,
        }
    }

    /// The name it gets: what was typed, as the game takes it.
    fn named(&self) -> String {
        Some(say::plain(&self.typed, self.most)).filter(|n| !n.is_empty()).unwrap_or_else(|| self.name.clone())
    }

    /// As the server is asked for it. With no color it keeps the one of the game's car.
    fn json(&self) -> Value {
        let colour = self.colour.map(|[r, g, b]| if self.as_it_is { String::new() } else { format!("#{r:02x}{g:02x}{b:02x}") });
        serde_json::json!({ "n": self.n, "name": self.named(), "shown": self.shown.trim(), "base": self.base, "colour": colour, "turn": self.turn, "lamps": self.lamps, "keep": self.keep, "at": self.elsewhere.then(|| self.spot.trim()) })
    }

    fn is(&self, kind: &str) -> bool {
        self.kind == kind
    }

    /// The heading for it alone.
    fn heading(&self, t: &Texts) -> String {
        match self.kind.as_str() {
            "car" => t.t("It's a car: {title}"),
            "van" => t.t("It's a van: {title}"),
            "bike" => t.t("It's a motorbike: {title}"),
            "ped" => t.t("It's a ped: {title}"),
            "map" => t.t("It's a map: {title}"),
            _ => t.t("It's a handling file: {title}"),
        }
        .replace("{title}", &titled(&self.title, t))
    }

    /// What it is, beside its title in a list.
    fn what<'t>(&self, t: &'t Texts) -> &'t str {
        match self.kind.as_str() {
            "car" => t.t("Car"),
            "van" => t.t("Van"),
            "bike" => t.t("Motorbike"),
            "ped" => t.t("Ped"),
            "map" => t.t("Map"),
            _ => t.t("Handling"),
        }
    }

    /// What it is built on or what it changes, and how long it takes.
    fn about(&self, t: &Texts) -> String {
        let on = match self.kind.as_str() {
            "handling" if self.base.is_empty() => t.t("It changes how these cars drive.").to_string(),
            "handling" => t.t("It changes how the {base} drives.").replace("{base}", &self.base),
            "ped" if self.base == say::MAN => t.t("Built on a man.").to_string(),
            "ped" if self.base == say::WOMAN => t.t("Built on a woman.").to_string(),
            _ if self.base.is_empty() => String::new(),
            _ => t.t("Built on the {base}.").replace("{base}", &self.base),
        };
        let long = if self.secs < 50 { t.t("Takes about {n} seconds.").replace("{n}", &(self.secs.div_ceil(10) * 10).max(10).to_string()) } else { t.t("Takes about {n} min.").replace("{n}", &self.secs.div_ceil(60).to_string()) };
        format!("{on} {long}").trim_start().to_string()
    }
}

/// One thing that was added.
#[derive(Debug, PartialEq)]
struct Added {
    kind: String,
    title: String,
    name: String,
    base: String,
    differs: Vec<String>,
    /// the spot to go to on a map
    go: String,
}

/// What the page shows.
#[derive(Debug, Default, PartialEq)]
enum At {
    #[default]
    Start,
    /// what was dropped is looked at: what it is called
    Reading(String),
    Found,
    Working { name: String, i: u64, of: u64, step: u64, note: Option<String> },
    Done { added: Vec<Added>, menu: bool, kept: Vec<Option<String>> },
    /// it can't be added, and why
    No(String),
    Failed { title: Option<String>, why: String, details: Option<String>, replace: bool, undo: bool },
}

impl At {
    /// The server's state.
    fn read(v: &Value) -> At {
        let some = |k: &str| v[k].as_str().map(String::from);
        let is = |k: &str| v[k].as_bool().unwrap_or(false);
        let number = |k: &str, none: u64| v[k].as_u64().unwrap_or(none);
        let list = |k: &str| v[k].as_array().into_iter().flatten();
        match v["at"].as_str().unwrap_or_default() {
            "found" => At::Found,
            "working" => At::Working { name: text(v, "name"), i: number("i", 1), of: number("of", 1), step: number("step", 0), note: some("note") },
            "done" => At::Done {
                added: list("added").map(|a| Added { kind: text(a, "kind"), title: text(a, "title"), name: text(a, "name"), base: text(a, "base"), differs: parse_staged(&a["differs"]), go: text(a, "go") }).collect(),
                menu: is("menu"),
                kept: list("kept").map(|k| k.as_str().map(String::from)).collect(),
            },
            "no" => At::No(text(v, "why")),
            "failed" => At::Failed { title: some("title"), why: text(v, "why"), details: some("details"), replace: is("replace"), undo: is("undo") },
            _ => At::Start,
        }
    }
}

/// What the page's threads tell it.
enum News {
    State(Value),
    /// what was dropped is for GTA VI already
    GtaVi,
    /// it could not be read: why
    Unread(String),
}

/// What was clicked on the page.
enum Click {
    Start,
    Pick,
    Add { replace: bool },
    Cancel,
    Undo,
}

pub(crate) struct Gta5View {
    /// the Player tab shows this page, not its list
    pub open: bool,
    at: At,
    /// the server's name for the mod that is shown
    set: String,
    items: Vec<Item>,
    /// what was dropped, for as long as it isn't sent
    given: Vec<PathBuf>,
    /// what is being looked at
    files: Vec<PathBuf>,
    /// said above the page
    note: Option<String>,
    /// it is being taken out
    undoing: bool,
    /// something came of it: the window shows the page
    news: bool,
    /// the only launcher that was found has been picked once
    picked: bool,
    copied: Option<(String, Instant)>,
    /// what the window has to say of it before it closes
    left_out: Option<String>,
    /// the window closes while the server works on it
    closing: bool,
    /// asks for files: the system's dialog, or a test's answer
    pick_files: Box<dyn FnMut() -> Vec<PathBuf>>,
    /// opens a page of ours in the browser
    browse: Box<dyn FnMut(&'static str)>,
    /// how many adds were begun. The server gets the number, so a Cancel stops the one it is for, also when it is there first
    adds: u64,
    /// how many looks were begun: what an older one says is not for this page any more
    run: u64,
    tx: Sender<(u64, News)>,
    rx: Receiver<(u64, News)>,
}

impl Default for Gta5View {
    fn default() -> Self {
        let (tx, rx) = channel();
        const KINDS: [&str; 13] = ["zip", "rar", "7z", "oiv", "rpf", "yft", "ydd", "ydr", "ytd", "ymap", "ytyp", "ybn", "meta"];
        let pick_files = Box::new(|| rfd::FileDialog::new().add_filter("GTA V", &KINDS).pick_files().unwrap_or_default());
        Gta5View { open: false, at: At::Start, set: String::new(), items: Vec::new(), given: Vec::new(), files: Vec::new(), note: None, undoing: false, news: false, picked: false, copied: None, left_out: None, closing: false, pick_files, browse: Box::new(open_page), adds: 0, run: 0, tx, rx }
    }
}

/// Opens the page `url`, one of the two above, in the browser. egui does it only with one more library.
fn open_page(url: &'static str) {
    let (program, first) = if cfg!(windows) { ("rundll32", Some("url.dll,FileProtocolHandler")) } else if cfg!(target_os = "macos") { ("open", None) } else { ("xdg-open", None) };
    if let Ok(mut c) = std::process::Command::new(program).args(first).arg(url).spawn() {
        std::thread::spawn(move || c.wait());
    }
}

fn failed(why: &str, details: String) -> Value {
    serde_json::json!({ "at": "failed", "title": null, "why": why, "details": details, "replace": false, "undo": false })
}

/// Everything in the folder `dir`, as `at` and its path in there. A link is passed over, so no folder comes twice. It stops at `most` bytes.
fn walk(dir: &Path, at: &str, most: u64, bytes: &mut u64, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let (kind, to) = (e.file_type()?, format!("{at}/{}", e.file_name().to_string_lossy()));
        if kind.is_dir() {
            walk(&e.path(), &to, most, bytes, out)?;
        } else if kind.is_file() {
            *bytes += e.metadata()?.len();
            out.push((to, e.path()));
        }
        if *bytes > most {
            break;
        }
    }
    Ok(())
}

/// The words `look` needs, in the person's language.
struct LookTexts {
    unread: String,
    empty: String,
    too_large: String,
}

/// Sends what was dropped to the server and asks what it is.
fn look(api: &Api, files: &[PathBuf], most: u64, t: &LookTexts) -> News {
    let unread = |why: &dyn std::fmt::Display| News::Unread(t.unread.replace("{why}", &why.to_string()));
    let (mut all, mut bytes) = (Vec::new(), 0);
    for p in files {
        let name = p.file_name().map_or("mod".into(), |n| n.to_string_lossy().into_owned());
        let read = std::fs::metadata(p).and_then(|m| {
            if m.is_dir() {
                return walk(p, &name, most, &mut bytes, &mut all);
            }
            bytes += m.len();
            all.push((name, p.clone()));
            Ok(())
        });
        if let Err(e) = read {
            return unread(&e);
        }
    }
    if bytes > most {
        return unread(&t.too_large);
    }
    if all.is_empty() {
        return News::Unread(t.empty.clone());
    }
    let sent = || -> Result<Result<Value, std::io::Error>, String> {
        let set = text(&api.post("/api/gta5/new", &[])?, "set");
        for (path, file) in &all {
            match std::fs::File::open(file) {
                Ok(f) => drop(api.send(&format!("/api/gta5/file?set={}&path={}", enc(&set), enc(path)), &f)?),
                Err(e) => return Ok(Err(e)),
            }
        }
        api.post(&format!("/api/gta5/find?set={}", enc(&set)), &[]).map(Ok)
    };
    match sent() {
        Ok(Ok(v)) if v["at"] == "gtavi" => News::GtaVi,
        Ok(Ok(v)) => News::State(v),
        Ok(Err(e)) => unread(&e),
        Err(e) if say::all().any(|s| s == e) => News::State(failed(&e, String::new())),
        Err(e) => News::State(failed(say::GENERIC, e)),
    }
}

/// How the work ended when its request was not answered but with `lost`: the server's state says it. `undo`: it was being taken out.
fn how_it_ended(api: &Api, state: &str, lost: String, undo: bool, far: &dyn Fn(Value)) -> Value {
    // refused, in a sentence for the person
    if say::all().any(|s| s == lost) {
        let mut v = failed(&lost, String::new());
        if undo {
            (v["title"], v["undo"]) = (say::NOT_OUT.into(), true.into());
        }
        return v;
    }
    let mut tries = 0;
    loop {
        match api.json(state) {
            Ok(v) if v["at"] == "working" => far(v),
            Ok(v) if v["at"] == "found" => return failed(say::GENERIC, lost),
            Ok(v) => return v,
            Err(_) if tries < 5 => tries += 1,
            Err(_) => return failed(say::LEFT_IN, lost),
        }
        std::thread::sleep(EVERY);
    }
}

/// The page's one button in this color.
fn main_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(label).strong().color(egui::Color32::WHITE)).fill(egui::Color32::from_rgb(0xc2, 0x18, 0x5b)).min_size(egui::vec2(0.0, 28.0))
}

fn button(label: &str) -> egui::Button<'_> {
    egui::Button::new(label).min_size(egui::vec2(0.0, 28.0))
}

fn wrapped(ui: &mut egui::Ui, text: impl Into<egui::RichText>) {
    ui.add(egui::Label::new(text.into()).wrap());
}

impl Gta5View {
    /// The server works on it: nothing else may change the mods.
    pub fn works(&self) -> bool {
        self.undoing || matches!(self.at, At::Working { .. })
    }

    fn picks(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| i.on && i.why.is_none())
    }

    /// The titles of what is added.
    fn titles(&self, t: &Texts) -> String {
        self.picks().map(|i| titled(&i.title, t)).collect::<Vec<_>>().join(", ")
    }

    /// A mod was dropped or picked. One at a time: while there is another one it is refused.
    fn take(&mut self, files: Vec<PathBuf>, t: &Texts) {
        if files.is_empty() {
            return;
        }
        self.open = true;
        if self.works() || matches!(self.at, At::Reading(_)) || !self.given.is_empty() {
            self.note = Some(t.t(BUSY).to_string());
            return;
        }
        (self.note, self.given) = (None, files);
    }

    /// A button that copies `what`, and says for a moment that it did.
    fn copy(&mut self, ui: &mut egui::Ui, t: &Texts, label: &str, what: &str) {
        let left = self.copied.as_ref().filter(|c| c.0 == what).map_or(Duration::ZERO, |c| COPIED.saturating_sub(c.1.elapsed()));
        if !left.is_zero() {
            ui.ctx().request_repaint_after(left);
        }
        if ui.add(button(if left.is_zero() { label } else { t.t("Copied") })).clicked() {
            ui.ctx().copy_text(what.to_string());
            self.copied = Some((what.to_string(), Instant::now()));
        }
    }

    fn link(&mut self, ui: &mut egui::Ui, label: &str, url: &'static str) {
        if ui.link(label).on_hover_text(url).clicked() {
            (self.browse)(url);
        }
    }

    fn start_ui(&mut self, ui: &mut egui::Ui, t: &Texts) -> Option<Click> {
        ui.heading(t.t("Drop a GTA V mod here"));
        ui.weak(t.t("a .zip, .oiv, .rpf, a folder or files"));
        ui.add_space(8.0);
        let clicked = ui.add(main_button(t.t("Choose a file..."))).clicked();
        ui.add_space(8.0);
        wrapped(ui, t.t("Cars, vans, bikes, peds, maps, handling"));
        self.link(ui, t.t("How it works"), WIKI);
        clicked.then_some(Click::Pick)
    }

    /// What was found, down to where a map goes.
    fn found_ui(&mut self, ui: &mut egui::Ui, t: &Texts) {
        let many = self.items.len() > 1;
        let mut only = None;
        if many {
            ui.heading(t.t("There are {n} mods in this file").replace("{n}", &self.items.len().to_string()));
            for (at, i) in self.items.iter_mut().enumerate() {
                let label = match &i.why {
                    Some(why) => format!("{}: {}", titled(&i.title, t), own(why, t)),
                    None => format!("{} ({})", titled(&i.title, t), i.what(t)),
                };
                // there is room for one map
                if ui.add_enabled(i.why.is_none(), egui::Checkbox::new(&mut i.on, label)).changed() && i.on && i.is("map") {
                    only = Some(at);
                }
            }
        } else if let Some(i) = self.items.first() {
            ui.add(egui::Label::new(egui::RichText::new(i.heading(t)).heading()).wrap());
        }
        if let Some(only) = only {
            self.items.iter_mut().enumerate().filter(|(at, i)| *at != only && i.is("map")).for_each(|(_, i)| i.on = false);
        }
        for i in self.items.iter_mut().filter(|i| i.on && i.why.is_none()) {
            ui.add_space(4.0);
            if many {
                ui.strong(titled(&i.title, t));
            }
            if !i.is("map") && !i.is("handling") {
                wrapped(ui, t.t("It will be called {name}.").replace("{name}", &i.named()));
            }
            wrapped(ui, i.about(t));
            // which car gets the handling is the question here, not a detail
            if i.is("handling") && !i.bases.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(t.t("Car to change"));
                    base_ui(ui, i, t);
                });
            }
            if i.is("map") {
                ui.strong(t.t("Where should it stand?"));
                ui.radio_value(&mut i.elsewhere, false, t.t("Use this spot ({place})").replace("{place}", &own(&i.place, t)));
                ui.horizontal(|ui| {
                    ui.radio_value(&mut i.elsewhere, true, t.t("Another spot"));
                    if i.elsewhere {
                        let line = if is_spot(&i.spot) { None } else { Some(How::Bad.color()) };
                        ui.add(egui::TextEdit::singleline(&mut i.spot).id_salt(("gta5-spot", i.n)).hint_text("x y z").text_color_opt(line).desired_width(220.0));
                    }
                });
            }
        }
    }

    fn options_ui(&mut self, ui: &mut egui::Ui, t: &Texts) {
        let many = self.items.len() > 1;
        for i in self.items.iter_mut().filter(|i| i.on && i.why.is_none()) {
            if many {
                ui.strong(titled(&i.title, t));
            }
            let car = ["car", "van", "bike"].contains(&i.kind.as_str());
            // its id is the thing's own: ticking another one doesn't move the keyboard to other fields
            egui::Grid::new(("gta5-options", i.n)).num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                if !i.is("handling") {
                    ui.label(t.t("Name in the game"));
                    ui.add(egui::TextEdit::singleline(&mut i.typed).id_salt("name").hint_text(&i.name).desired_width(220.0));
                    ui.end_row();
                }
                if car {
                    ui.label(t.t("Shown name"));
                    ui.vertical(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut i.shown).id_salt("shown").char_limit(60).desired_width(220.0));
                        ui.weak(t.t("A game in another language shows the car without it."));
                    });
                    ui.end_row();
                }
                if !i.is("handling") && !i.bases.is_empty() {
                    ui.label(t.t("Build on"));
                    base_ui(ui, i, t);
                    ui.end_row();
                }
                if let Some(c) = &mut i.colour {
                    ui.label(t.t("Color"));
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!i.as_it_is, |ui| ui.color_edit_button_srgb(c));
                        ui.checkbox(&mut i.as_it_is, t.t("Keep the color of the game's car"));
                    });
                    ui.end_row();
                }
                if i.is("map") {
                    ui.label(t.t("Turn (degrees)"));
                    ui.add(egui::DragValue::new(&mut i.turn).range(0..=359));
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut i.lamps, t.t("Add lamps under the ceilings"));
                    ui.end_row();
                }
                if !i.is("handling") {
                    ui.label("");
                    ui.checkbox(&mut i.keep, t.t("Keep the converted files in Downloads"));
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
        }
        ui.horizontal_wrapped(|ui| {
            ui.weak(t.t("The vicerpf command can do more."));
            self.link(ui, t.t("How it works"), WIKI);
        });
    }

    fn done_ui(&mut self, ui: &mut egui::Ui, t: &Texts, added: &[Added], menu: bool, kept: &[Option<String>]) {
        let (handling, rest): (Vec<_>, Vec<_>) = added.iter().partition(|a| a.kind == "handling");
        let names = added.iter().map(|a| match a.kind.as_str() {
            "map" => a.title.clone(),
            "handling" if a.base.is_empty() => titled(&a.title, t),
            "handling" => a.base.clone(),
            _ => a.name.clone(),
        });
        let names = names.collect::<Vec<_>>().join(", ");
        let head = match added {
            [one] if one.kind == "handling" && !one.base.is_empty() => t.t("Done. The {base} has the new handling.").replace("{base}", &one.base),
            _ if rest.is_empty() => t.t("Done. {names} have the new handling.").replace("{names}", &names),
            [_] => t.t("Done. {name} is in GTA VI.").replace("{name}", &names),
            _ => t.t("Done. {names} are in GTA VI.").replace("{names}", &names),
        };
        ui.add(egui::Label::new(egui::RichText::new(head).heading()).wrap());
        if handling.iter().any(|a| !a.base.is_empty()) {
            wrapped(ui, t.t("Other cars that use its values change too."));
        }
        let (maps, spawn): (Vec<_>, Vec<_>) = rest.into_iter().partition(|a| a.kind == "map");
        let mut line = |ui: &mut egui::Ui, before: &str, what: &str| {
            ui.horizontal_wrapped(|ui| {
                ui.label(before);
                ui.monospace(what);
                self.copy(ui, t, t.t("Copy"), what);
            });
        };
        if let [one] = spawn[..] {
            line(ui, t.t("Spawn it by this name:"), &one.name);
        } else if !spawn.is_empty() {
            ui.label(t.t("Spawn them by these names:"));
            spawn.iter().for_each(|a| line(ui, "", &a.name));
        }
        if menu && !spawn.is_empty() {
            ui.weak(t.t("With ViceMenu: F4, Spawn, Spawn by name or key."));
        }
        for a in maps.iter().filter(|a| !a.go.is_empty()) {
            line(ui, &t.t("Go to {title} at this spot:").replace("{title}", &a.title), &a.go);
        }
        if menu && !maps.is_empty() {
            ui.weak(t.t("With ViceMenu: F4, Teleport, Places, Go to coordinates."));
        }
        if !menu && (!spawn.is_empty() || !maps.is_empty()) {
            ui.horizontal_wrapped(|ui| {
                ui.label(if spawn.is_empty() { t.t("You need a mod menu to get there, such as ViceMenu.") } else { t.t("You need a mod menu to spawn it, such as ViceMenu.") });
                self.link(ui, "vicehook.com", VICEMENU);
            });
        }
        let mut differs: Vec<&String> = Vec::new();
        for d in added.iter().flat_map(|a| &a.differs) {
            if !differs.contains(&d) {
                differs.push(d);
            }
        }
        if !differs.is_empty() {
            ui.add_space(10.0);
            ui.strong(t.t("Not the same as in GTA V:"));
            differs.iter().for_each(|d| wrapped(ui, format!("\u{2022} {}", own(d, t))));
        }
        if !kept.is_empty() {
            ui.add_space(6.0);
        }
        for k in kept {
            match k {
                Some(folder) => wrapped(ui, t.t("The converted files are in {folder}").replace("{folder}", folder)),
                None => wrapped(ui, egui::RichText::new(t.t("The converted files could not be kept.")).color(How::Warned.color())),
            }
        }
    }
}

/// What a thing is built on, or whose handling changes, to pick from.
fn base_ui(ui: &mut egui::Ui, i: &mut Item, t: &Texts) {
    egui::ComboBox::from_id_salt(("gta5-base", i.n)).selected_text(own(&i.base, t)).show_ui(ui, |ui| {
        for b in &i.bases {
            ui.selectable_value(&mut i.base, b.clone(), own(b, t));
        }
    });
}

impl ChangesView {
    /// Files were dropped on the window. Zips that are mods for GTA VI are installed as they are, and anything else may be a GTA V mod.
    /// Whether that page shows it.
    pub fn take(&mut self, files: Vec<PathBuf>, t: &Texts) -> bool {
        let zip = |p: &PathBuf| is_zip(p) && !p.is_dir();
        let (ours, rest): (Vec<_>, Vec<_>) = files.iter().cloned().partition(|p| zip(p) && for_gta_vi(p));
        if !ours.is_empty() && !rest.iter().any(zip) {
            self.dropped(files);
            // the list of the Player tab says how that goes, not the page
            self.gta5.open = false;
            return false;
        }
        if !ours.is_empty() {
            self.dropped(ours);
        }
        self.gta5.take(rest, t);
        true
    }

    /// Once, when something came of a GTA V mod: the window shows its page.
    pub fn gta5_news(&mut self) -> bool {
        std::mem::take(&mut self.gta5.news)
    }

    /// The button of the Player tab.
    pub(crate) fn gta5_button(&mut self, ui: &mut egui::Ui, t: &Texts) {
        ui.horizontal_wrapped(|ui| {
            let label = match &self.gta5.at {
                At::Working { name, .. } => t.t("Adding {name}...").replace("{name}", &titled(name, t)),
                At::Reading(name) => t.t("Looking at {file}...").replace("{file}", name),
                _ => t.t("Add a GTA V mod...").to_string(),
            };
            if self.gta5.works() || matches!(self.gta5.at, At::Reading(_)) {
                ui.spinner();
            }
            if ui.add(button(&label)).clicked() {
                self.gta5.open = true;
            }
            ui.weak(t.t("Cars, vans, bikes, peds, maps, handling"));
        });
    }

    /// Called every frame, whichever tab is shown: takes what the threads say and begins with what was dropped.
    pub(super) fn gta5_next(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts) {
        self.gta5_drain(t);
        if self.gta5.given.is_empty() {
            return;
        }
        let api = match b.api() {
            Ok(a) => a,
            Err(e) => {
                self.gta5.given.clear();
                self.gta5.note = Some(e);
                return;
            }
        };
        let g = &mut self.gta5;
        g.files = std::mem::take(&mut g.given);
        g.at = At::Reading(called(&g.files, t));
        g.items.clear();
        g.picked = false;
        g.run += 1;
        let texts = LookTexts { unread: t.t("It could not be read: {why}").to_string(), empty: t.t("That folder is empty.").to_string(), too_large: t.t("it is larger than 16 GB, the most this window takes.").to_string() };
        // not `work`: it changes nothing of the mods, so they can be changed meanwhile
        let (run, files, tx, ctx) = (g.run, g.files.clone(), g.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send((run, look(&api, &files, ZIP_MOST, &texts)));
            ctx.request_repaint();
        });
    }

    fn gta5_drain(&mut self, t: &Texts) {
        while let Ok((run, news)) = self.gta5.rx.try_recv() {
            if run != self.gta5.run {
                continue;
            }
            let mut zips = Vec::new();
            let g = &mut self.gta5;
            let works = matches!(&news, News::State(v) if v["at"] == "working");
            if !works && g.note.as_deref() == Some(t.t(BUSY)) {
                g.note = None;
            }
            match news {
                News::State(v) => {
                    let at = At::read(&v);
                    if matches!(at, At::Working { .. }) {
                        g.at = at;
                        continue;
                    }
                    if at == At::Found {
                        g.set = text(&v, "set");
                        g.items = v["items"].as_array().into_iter().flatten().map(Item::read).collect();
                        // there is room for one map
                        g.items.iter_mut().filter(|i| i.on && i.is("map")).skip(1).for_each(|i| i.on = false);
                    }
                    if g.closing {
                        g.left_out = match &at {
                            At::Done { .. } => None,
                            At::Failed { title: Some(title), why, .. } => Some(format!("{} {}", own(title, t), own(why, t))),
                            At::Failed { why, .. } => Some(t.t("{name} was not installed: {why}").replace("{name}", &g.titles(t)).replace("{why}", &own(why, t))),
                            _ if g.undoing => None,
                            _ => Some(t.t("{name} was not installed.").replace("{name}", &g.titles(t))),
                        };
                    }
                    if std::mem::take(&mut g.undoing) && at == At::Start {
                        self.note = Some((format!("{} {}.", t.t("Uninstalled"), g.titles(t)), How::Good));
                    }
                    (g.open, g.news) = (g.open || at != At::Start, at != At::Start);
                    g.at = at;
                }
                News::GtaVi => {
                    zips = g.files.iter().filter(|p| is_zip(p) && !p.is_dir()).cloned().collect();
                    (g.at, g.news) = (At::Start, true);
                    if zips.is_empty() {
                        g.note = Some(t.t("This mod is made for GTA VI already. Drop its .zip to install it.").to_string());
                    } else {
                        g.open = false;
                    }
                }
                News::Unread(why) => (g.at, g.note, g.open, g.news) = (At::Start, Some(why), true, true),
            }
            if !zips.is_empty() {
                let rest = self.gta5.files.iter().filter(|p| !zips.contains(p)).map(|p| file_name(p)).collect();
                self.give(zips, rest);
            }
        }
    }

    /// The server is gone, and another one starts, which knows nothing of this page's mod: a mod that wasn't begun is looked at again.
    pub(super) fn gta5_forget(&mut self, t: &Texts) {
        self.gta5_drain(t);
        let g = &mut self.gta5;
        // what still comes from the old one is not for this page any more
        g.run += 1;
        g.items.clear();
        let undoing = std::mem::take(&mut g.undoing);
        g.at = match std::mem::take(&mut g.at) {
            At::Reading(_) | At::Found => {
                g.given = std::mem::take(&mut g.files);
                At::Start
            }
            _ if undoing => At::Failed { title: Some(say::NOT_OUT.into()), why: say::LEFT_IN.into(), details: None, replace: false, undo: false },
            At::Working { .. } => At::Failed { title: None, why: say::LEFT_IN.into(), details: None, replace: false, undo: false },
            At::Failed { title, why, details, .. } => At::Failed { title, why, details, replace: false, undo: false },
            // it is in, and the list takes it out
            At::Done { .. } | At::Start => At::Start,
            no @ At::No(_) => no,
        };
    }

    /// The names of what was dropped before the server was there.
    pub(super) fn gta5_waiting(&self, t: &Texts) -> impl Iterator<Item = String> {
        let given = &self.gta5.given;
        let name = (!given.is_empty()).then(|| t.t("{name} is waiting.").replace("{name}", &called(given, t)));
        name.into_iter().chain(self.gta5.note.clone().filter(|_| !given.is_empty()))
    }

    /// The window's X was clicked: what is looked at is not added any more, and what is added is waited for.
    pub(super) fn gta5_closing(&mut self, t: &Texts) {
        self.gta5_drain(t);
        let g = &mut self.gta5;
        g.closing = g.works();
        if let At::Reading(name) = &g.at {
            g.left_out = Some(t.t("{name} was not installed.").replace("{name}", name));
            g.at = At::Start;
            g.run += 1;
        }
    }

    /// After that: what is not in the game, for the window to say before it goes.
    pub(super) fn gta5_unfinished(&mut self, t: &Texts) -> Vec<String> {
        self.gta5_drain(t);
        let given = self.gta5.given.iter().map(|p| t.t("{name} was not installed.").replace("{name}", &file_name(p)));
        self.gta5.left_out.iter().cloned().chain(given).collect()
    }

    /// Adds what is ticked, or takes out what was added. The state is read until the server answers.
    fn gta5_work(&mut self, ctx: &egui::Context, b: &Backend, q: String, body: Vec<u8>, undo: bool) -> bool {
        let (run, set, news, c) = (self.gta5.run, enc(&self.gta5.set), self.gta5.tx.clone(), ctx.clone());
        self.work(ctx, b, move |api, tx| {
            let state = format!("/api/gta5/state?set={set}");
            let say = |v| {
                let _ = news.send((run, News::State(v)));
                c.request_repaint();
            };
            let (over, ended) = channel::<()>();
            let end = std::thread::scope(|s| {
                let (state, say) = (&state, &say);
                s.spawn(move || {
                    while ended.recv_timeout(EVERY) == Err(RecvTimeoutError::Timeout) {
                        if let Some(v) = api.json(state).ok().filter(|v| v["at"] == "working") {
                            say(v);
                        }
                    }
                });
                let end = api.post(&q, &body);
                drop(over);
                end
            });
            say(end.unwrap_or_else(|lost| how_it_ended(api, &state, lost, undo, &say)));
            refresh(api, tx);
        })
    }

    fn gta5_click(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts, click: Click) {
        let set = enc(&self.gta5.set);
        self.gta5.note = None;
        match click {
            Click::Start => self.gta5.at = At::Start,
            Click::Pick => {
                let files = (self.gta5.pick_files)();
                self.gta5.take(files, t);
            }
            Click::Cancel => {
                let Ok(api) = b.api() else { return };
                // the work ends by itself then. When the server can't be asked the work goes on, and its end is shown
                let q = format!("/api/gta5/cancel?set={set}&run={}", self.gta5.adds);
                std::thread::spawn(move || drop(api.post(&q, &[])));
            }
            Click::Undo => {
                self.note = None;
                self.gta5.undoing = self.gta5_work(ctx, b, format!("/api/gta5/undo?set={set}"), Vec::new(), true);
            }
            Click::Add { replace } => {
                let Some(root) = self.launcher.as_ref().filter(|l| l.chosen).map(|l| l.root.clone()) else { return };
                let items: Vec<Value> = self.gta5.picks().map(Item::json).collect();
                let Some(first) = self.gta5.picks().next().map(|i| i.title.clone()) else { return };
                let of = items.len() as u64;
                self.note = None;
                self.gta5.adds += 1;
                let q = format!("/api/gta5/add?set={set}&run={}&root={}{}", self.gta5.adds, enc(&root), if replace { "&replace=1" } else { "" });
                if self.gta5_work(ctx, b, q, Value::from(items).to_string().into_bytes(), false) {
                    self.gta5.at = At::Working { name: first, i: 1, of, step: 0, note: None };
                }
            }
        }
    }

    pub(crate) fn gta5_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, b: &Backend, t: &Texts) {
        ui.add_space(4.0);
        if ui.button(t.t("Back")).clicked() {
            self.gta5.open = false;
        }
        ui.add_space(6.0);
        if let Some(n) = &self.gta5.note {
            wrapped(ui, egui::RichText::new(n).color(How::Warned.color()));
            ui.add_space(6.0);
        }
        let mut click = None;
        // taken out while it is drawn, and back unless something was clicked
        let at = std::mem::take(&mut self.gta5.at);
        let idle = self.busy == 0 && !self.gta5.undoing;
        match &at {
            At::Start => click = self.gta5.start_ui(ui, t),
            At::Reading(name) => {
                ui.horizontal_wrapped(|ui| {
                    ui.spinner();
                    ui.heading(t.t("Looking at {file}...").replace("{file}", name));
                });
            }
            At::Found => {
                self.gta5.found_ui(ui, t);
                ui.add_space(8.0);
                // the only launcher there is needs no question
                if let Some(l) = self.launcher.as_ref().filter(|l| !l.chosen && idle && !self.gta5.picked) {
                    let mut there = l.choices.iter().filter(|c| c.found);
                    let only = there.next().filter(|_| there.next().is_none()).cloned();
                    self.gta5.picked = true;
                    if let Some(c) = only {
                        self.pick(ctx, b, t, &c);
                    }
                }
                self.launcher_ui(ui, ctx, b, t, true);
                ui.add_space(8.0);
                let on = self.gta5.picks().count();
                let ready = idle && self.launcher.as_ref().is_some_and(|l| l.chosen) && on > 0 && self.gta5.picks().all(|i| !i.elsewhere || is_spot(&i.spot));
                let label = if self.gta5.items.len() > 1 { t.t("Add {n} to GTA VI").replace("{n}", &on.to_string()) } else { t.t("Add to GTA VI").to_string() };
                ui.horizontal(|ui| {
                    if ui.add_enabled(ready, main_button(&label)).clicked() {
                        click = Some(Click::Add { replace: false });
                    }
                    if ui.add(button(t.t("Cancel"))).clicked() {
                        click = Some(Click::Start);
                    }
                });
                if on > 0 {
                    ui.add_space(8.0);
                    egui::CollapsingHeader::new(t.t("More options")).id_salt("gta5-more").show(ui, |ui| self.gta5.options_ui(ui, t));
                }
            }
            At::Working { name, i, of, step, note } => {
                ui.add(egui::Label::new(egui::RichText::new(t.t("Adding {name}...").replace("{name}", &titled(name, t))).heading()).wrap());
                if *of > 1 {
                    ui.weak(t.t("{i} of {n}").replace("{i}", &i.to_string()).replace("{n}", &of.to_string()));
                }
                ui.add_space(4.0);
                for (n, s) in [t.t("Mod loader"), t.t("Convert"), t.t("Check"), t.t("Install")].into_iter().enumerate() {
                    ui.horizontal(|ui| {
                        // as wide as the spinner, so the lines stay where they are
                        let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                        let n = n as u64;
                        if n == *step {
                            ui.put(r, egui::Spinner::new().size(14.0));
                            ui.strong(s);
                        } else if n < *step {
                            // drawn: not every font has the sign
                            let (c, line) = (r.center(), egui::Stroke::new(2.0, How::Good.color()));
                            ui.painter().line_segment([c + egui::vec2(-5.0, 0.0), c + egui::vec2(-1.5, 4.0)], line);
                            ui.painter().line_segment([c + egui::vec2(-1.5, 4.0), c + egui::vec2(5.0, -4.0)], line);
                            ui.label(s);
                        } else {
                            ui.weak(s);
                        }
                    });
                }
                if let Some(n) = note {
                    wrapped(ui, own(n, t));
                }
                ui.add_space(8.0);
                if ui.add(button(t.t("Cancel"))).clicked() {
                    click = Some(Click::Cancel);
                }
            }
            At::Done { added, menu, kept } => {
                self.gta5.done_ui(ui, t, added, *menu, kept);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(idle, main_button(t.t("Add another"))).clicked() {
                        click = Some(Click::Start);
                    }
                    if ui.add_enabled(idle, button(t.t("Undo"))).clicked() {
                        click = Some(Click::Undo);
                    }
                    if self.gta5.undoing {
                        ui.spinner();
                    }
                });
            }
            At::No(why) => {
                ui.heading(t.t("This can't be added to GTA VI."));
                wrapped(ui, own(why, t));
                ui.add_space(8.0);
                if ui.add(main_button(t.t("Try another file"))).clicked() {
                    click = Some(Click::Start);
                }
            }
            At::Failed { title, why, details, replace, undo } => {
                ui.add(egui::Label::new(egui::RichText::new(title.as_ref().map_or_else(|| t.t("It was not added.").to_string(), |s| own(s, t))).heading()).wrap());
                wrapped(ui, own(why, t));
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(idle, main_button(if *replace { t.t("Replace it") } else { t.t("Try again") })).clicked() {
                        // what could not be taken out goes first
                        click = Some(if *undo {
                            Click::Undo
                        } else if self.gta5.items.is_empty() {
                            Click::Start
                        } else {
                            Click::Add { replace: *replace }
                        });
                    }
                    if let Some(d) = details.as_ref().filter(|d| !d.is_empty()) {
                        self.gta5.copy(ui, t, t.t("Copy the details"), d);
                    }
                    if ui.add_enabled(idle, button(t.t("Cancel"))).clicked() {
                        click = Some(Click::Start);
                    }
                    if self.gta5.undoing {
                        ui.spinner();
                    }
                });
            }
        }
        self.gta5.at = at;
        if let Some(click) = click {
            self.gta5_click(ctx, b, t, click);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::tests::{files, launcher, Tab, ASKS, LARP};
    use serde_json::json;

    /// What the server finds in a mod with one car.
    fn a_car() -> Value {
        json!({ "at": "found", "set": "s 1", "items": [{ "n": 0, "kind": "car", "title": "Cool Car", "name": "coolcar", "shown": "Cool", "base": "banshee", "bases": ["banshee", "feroci"], "colour": "#c81e1e", "secs": 18, "why": null, "most": 15, "place": null, "at": null }] })
    }

    fn a_map(n: u64, name: &str) -> Value {
        json!({ "n": n, "kind": "map", "title": name, "name": name, "shown": "", "base": "", "bases": [], "colour": null, "secs": 5, "why": null, "most": 20, "place": say::PLACE, "at": "-2440 -5771 3" })
    }

    fn added(kind: &str, name: &str, base: &str, differs: &[&str], go: Value) -> Value {
        json!({ "kind": kind, "title": format!("The {name}"), "name": name, "base": base, "differs": differs, "go": go })
    }

    fn done(added: &[Value], menu: bool) -> Value {
        json!({ "at": "done", "set": "s 1", "added": added, "menu": menu, "kept": [] })
    }

    fn has(shown: &[String], what: &str) -> bool {
        shown.iter().any(|t| t == what)
    }

    /// Draws until `ok`: what is shown then.
    fn until(tab: &mut Tab, what: &str, ok: impl Fn(&Tab, &[String]) -> bool) -> Vec<String> {
        for _ in 0..1500 {
            let shown = tab.now();
            if ok(tab, &shown) {
                return shown;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{what}: {:?}", tab.now());
    }

    /// Draws until nothing goes on any more.
    fn rest(tab: &mut Tab) -> Vec<String> {
        until(tab, "it doesn't end", |tab, _| tab.view.busy == 0 && tab.view.launcher.is_some() && !tab.view.gta5.works() && !matches!(tab.view.gta5.at, At::Reading(_)) && tab.view.gta5.given.is_empty());
        tab.now();
        tab.now()
    }

    /// Clicks the first `label` there is, and waits for nothing.
    fn press(tab: &mut Tab, label: &str) {
        tab.now();
        let shown = tab.frame(vec![]);
        let at = shown.iter().find(|(t, _)| t == label).unwrap_or_else(|| panic!("{label:?} is not shown: {shown:?}")).1.center();
        tab.click_at(at);
    }

    fn press_and_rest(tab: &mut Tab, label: &str) -> Vec<String> {
        press(tab, label);
        rest(tab)
    }

    /// The Player tab after `found` came of the file x.zip.
    fn found(now: Value, found: Value) -> (Tab, Vec<String>) {
        let mut tab = Tab::player(now);
        tab.fake.lock().unwrap().gta5.find = found;
        let f = files(&format!("gta5-{:?}", std::thread::current().id()).replace(['(', ')'], ""), &["x.zip"]);
        tab.posts();
        tab.bodies();
        assert!(tab.view.take(f, &tab.texts));
        let shown = rest(&mut tab);
        (tab, shown)
    }

    fn ends(tab: &Tab, with: impl IntoIterator<Item = Option<(&'static str, Value)>>) {
        tab.fake.lock().unwrap().gta5.ends.extend(with);
    }

    fn ok(v: Value) -> Option<(&'static str, Value)> {
        Some(("200 OK", v))
    }

    const NEW: &str = "/api/gta5/new";
    const FIND: &str = "/api/gta5/find?set=s%201";
    const UNDO: &str = "/api/gta5/undo?set=s%201";

    /// The add with the number `run`.
    fn add_path(run: u32, replace: bool) -> String {
        format!("/api/gta5/add?set=s%201&run={run}&root={}{}", enc(LARP), if replace { "&replace=1" } else { "" })
    }

    /// One car from the drop to the end: what is asked, what is sent, how far it is and how it ended.
    #[test]
    fn a_car_goes_into_the_game() {
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        assert!(has(&tab.now(), "Add a GTA V mod...") && !has(&tab.now(), "Drop a GTA V mod here"));
        let f = files("gta5-car", &["cool \u{fc}.zip"]);
        press(&mut tab, "Add a GTA V mod...");
        assert!(has(&tab.now(), "Drop a GTA V mod here"));
        tab.fake.lock().unwrap().gta5.find = a_car();
        let picked = f.clone();
        tab.view.gta5.pick_files = Box::new(move || picked.clone());
        tab.posts();
        tab.bodies();
        let shown = press_and_rest(&mut tab, "Choose a file...");
        assert_eq!(tab.posts(), [NEW, "/api/gta5/file?set=s%201&path=cool%20%C3%BC.zip", FIND]);
        // the file goes whole: it holds its name
        assert_eq!(tab.bodies(), ["", "cool \u{fc}.zip", ""]);
        for t in ["It's a car: Cool Car", "It will be called coolcar.", "Built on the banshee. Takes about 20 seconds.", "Launcher: larp", "More options"] {
            assert!(has(&shown, t), "{t}: {shown:?}");
        }
        assert!(!has(&shown, "Name in the game") && tab.view.gta5_news() && !tab.view.gta5_news());
        press(&mut tab, "More options");
        let shown = until(&mut tab, "the options", |_, s| has(s, "Keep the converted files in Downloads"));
        assert!(has(&shown, "Name in the game") && has(&shown, "Shown name") && has(&shown, "Color") && !has(&shown, "Turn (degrees)"), "{shown:?}");
        {
            let i = &mut tab.view.gta5.items[0];
            (i.typed, i.shown, i.base, i.colour, i.keep) = ("My Car!".into(), " Mine ".into(), "feroci".into(), Some([1, 2, 255]), true);
        }
        assert!(has(&tab.now(), "It will be called my_car."));
        // it is added now
        tab.hold(true);
        tab.fake.lock().unwrap().gta5.state = json!({ "at": "working", "name": "Cool Car", "i": 1, "of": 1, "step": 1, "note": say::NAMES });
        press(&mut tab, "Add to GTA VI");
        let shown = until(&mut tab, "how far it is", |_, s| has(s, say::NAMES));
        assert!(["Adding Cool Car...", "Mod loader", "Convert", "Check", "Install", "Cancel"].iter().all(|t| has(&shown, t)) && !has(&shown, "1 of 1"), "{shown:?}");
        assert!(tab.view.sending() && tab.view.busy == 1);
        assert_eq!(tab.posts(), [add_path(1, false)]);
        let sent: Value = serde_json::from_str(&tab.bodies()[0]).unwrap();
        assert_eq!(sent, json!([{ "n": 0, "name": "my_car", "shown": "Mine", "base": "feroci", "colour": "#0102ff", "turn": 0, "lamps": true, "keep": true, "at": null }]));
        // a second one is refused with a line, and nothing of it is sent
        assert!(tab.view.take(f.clone(), &tab.texts));
        assert!(has(&tab.now(), "One moment, vicerpf is still busy with the mod before this one."));
        // another page can be looked at meanwhile, and the button says how it goes
        press(&mut tab, "Back");
        let shown = tab.now();
        assert!(has(&shown, "Adding Cool Car...") && has(&shown, "Fly camera") && !has(&shown, "Convert"), "{shown:?}");
        assert_eq!(tab.posts(), [""; 0]);
        ends(&tab, [ok(json!({ "at": "done", "set": "s 1", "added": [added("car", "my_car", "feroci", &[say::GRIP], Value::Null)], "menu": false, "kept": ["C:/Downloads/my_car", null] }))]);
        assert!(!tab.view.gta5_news());
        tab.hold(false);
        let shown = rest(&mut tab);
        assert!(tab.view.gta5_news());
        for t in ["Done. my_car is in GTA VI.", "Spawn it by this name:", "my_car", "You need a mod menu to spawn it, such as ViceMenu.", "Not the same as in GTA V:", "The converted files are in C:/Downloads/my_car", "The converted files could not be kept.", "Undo"] {
            assert!(has(&shown, t), "{t}: {shown:?}");
        }
        assert!(has(&shown, &format!("\u{2022} {}", say::GRIP)) && !shown.iter().any(|t| t.starts_with("With ViceMenu")), "{shown:?}");
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let to = seen.clone();
        tab.view.gta5.browse = Box::new(move |url| to.borrow_mut().push(url));
        press(&mut tab, "vicehook.com");
        assert_eq!(*seen.borrow(), ["https://vicehook.com"]);
        press(&mut tab, "Copy");
        assert!(has(&tab.now(), "Copied"));
        let shown = press_and_rest(&mut tab, "Add another");
        assert!(has(&shown, "Drop a GTA V mod here"), "{shown:?}");
        assert_eq!(tab.posts(), [""; 0]);
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// Nothing is added before a launcher is picked. The only one there is is picked without a question, once.
    #[test]
    fn add_waits_for_the_launcher() {
        let (mut tab, shown) = found(launcher(None, LARP), a_car());
        assert!(has(&shown, ASKS) && has(&shown, "It's a car: Cool Car"), "{shown:?}");
        tab.posts();
        press_and_rest(&mut tab, "Add to GTA VI");
        assert_eq!(tab.posts(), [""; 0]);
        press_and_rest(&mut tab, "larp (found)");
        assert_eq!(tab.posts(), ["/api/launcher?id=larp"]);
        ends(&tab, [ok(done(&[added("car", "coolcar", "banshee", &[], Value::Null)], true))]);
        let shown = press_and_rest(&mut tab, "Add to GTA VI");
        assert_eq!(tab.posts(), [add_path(1, false)]);
        assert!(has(&shown, "With ViceMenu: F4, Spawn, Spawn by name or key.") && !has(&shown, "vicehook.com"), "{shown:?}");
        let mut only = launcher(None, LARP);
        only["choices"][0]["found"] = json!(false);
        let (mut tab, shown) = found(only, a_car());
        assert!(tab.posts().contains(&"/api/launcher?id=larp".to_string()) && has(&shown, "Launcher: larp") && !has(&shown, ASKS), "{shown:?}");
        press_and_rest(&mut tab, "Change");
        assert_eq!(tab.posts(), [""; 0]);
        // that is tried once: a refusal leaves the question
        let mut only = launcher(None, LARP);
        only["choices"][0]["found"] = json!(false);
        let mut tab = Tab::player(only.clone());
        tab.posts();
        tab.fake.lock().unwrap().refuse = Some(("no", only));
        (tab.view.gta5.open, tab.view.gta5.at, tab.view.gta5.items) = (true, At::Found, vec![Item::read(&a_car()["items"][0])]);
        tab.now();
        let shown = rest(&mut tab);
        assert_eq!(tab.posts(), ["/api/launcher?id=larp"]);
        assert!(has(&shown, ASKS), "{shown:?}");
    }

    /// Several things go in with one request, only one map among them, and Undo takes all of them out.
    #[test]
    fn several_things_go_in_together() {
        let mut v = a_car();
        let all = v["items"].as_array_mut().unwrap();
        all.extend([a_map(1, "one"), a_map(2, "two"), json!({ "n": 3, "kind": "car", "title": "A boat", "name": "boat", "why": say::TRUCK })]);
        let (mut tab, shown) = found(launcher(Some("larp"), LARP), v);
        for t in ["There are 4 mods in this file", "Cool Car (Car)", "one (Map)", "two (Map)", "Use this spot (an open lawn)", "Add 2 to GTA VI"] {
            assert!(has(&shown, t), "{t}: {shown:?}");
        }
        assert!(has(&shown, &format!("A boat: {}", say::TRUCK)), "{shown:?}");
        let on = |tab: &Tab| tab.view.gta5.items.iter().map(|i| i.on).collect::<Vec<_>>();
        assert_eq!(on(&tab), [true, true, false, false]);
        // another map takes the first one's place
        press(&mut tab, "two (Map)");
        assert_eq!(on(&tab), [true, false, true, false]);
        // what can't be added can't be ticked
        press(&mut tab, &format!("A boat: {}", say::TRUCK));
        assert_eq!(on(&tab), [true, false, true, false]);
        // another spot has to be one
        press(&mut tab, "Another spot");
        tab.view.gta5.items[2].spot = "1 2".into();
        tab.posts();
        tab.bodies();
        press_and_rest(&mut tab, "Add 2 to GTA VI");
        assert_eq!(tab.posts(), [""; 0]);
        tab.view.gta5.items[2].spot = " 1, 2.5 -3 ".into();
        ends(&tab, [ok(done(&[added("car", "coolcar", "banshee", &[say::GRIP], Value::Null), added("map", "two", "", &[say::GRIP], json!("1 3 -3"))], true)), ok(json!({ "at": "start", "set": "s 1" }))]);
        let shown = press_and_rest(&mut tab, "Add 2 to GTA VI");
        assert_eq!(tab.posts(), [add_path(1, false)]);
        let sent: Value = serde_json::from_str(&tab.bodies()[0]).unwrap();
        assert_eq!(sent.as_array().unwrap().iter().map(|i| (i["n"].clone(), i["at"].clone(), i["colour"].clone())).collect::<Vec<_>>(), [(json!(0), json!(null), json!("#c81e1e")), (json!(2), json!("1, 2.5 -3"), json!(null))]);
        for t in ["Done. coolcar, The two are in GTA VI.", "Go to The two at this spot:", "1 3 -3", "With ViceMenu: F4, Teleport, Places, Go to coordinates."] {
            assert!(has(&shown, t), "{t}: {shown:?}");
        }
        // what both lack is said once
        assert_eq!(shown.iter().filter(|t| t.contains(say::GRIP)).count(), 1, "{shown:?}");
        let shown = press_and_rest(&mut tab, "Undo");
        assert_eq!(tab.posts(), [UNDO]);
        assert!(has(&shown, "Uninstalled Cool Car, two.") && has(&shown, "Drop a GTA V mod here"), "{shown:?}");
    }

    /// Handling asks for the car it goes on, and says what has it then.
    #[test]
    fn handling_names_its_car() {
        let item = |base: &str, bases: &[&str]| json!({ "at": "found", "set": "s 1", "items": [{ "n": 0, "kind": "handling", "title": "h.meta", "name": "h", "base": base, "bases": bases, "secs": 10, "why": null }] });
        let (mut tab, shown) = found(launcher(Some("larp"), LARP), item("feroci", &["feroci", "banshee"]));
        for t in ["It's a handling file: h.meta", "It changes how the feroci drives. Takes about 10 seconds.", "Car to change"] {
            assert!(has(&shown, t), "{t}: {shown:?}");
        }
        assert!(!shown.iter().any(|t| t.starts_with("It will be called")), "{shown:?}");
        ends(&tab, [ok(done(&[added("handling", "h", "feroci", &[], Value::Null)], false))]);
        let shown = press_and_rest(&mut tab, "Add to GTA VI");
        assert!(has(&shown, "Done. The feroci has the new handling.") && has(&shown, "Other cars that use its values change too.") && !shown.iter().any(|t| t.contains("mod menu")), "{shown:?}");
        let (mut tab, shown) = found(launcher(Some("larp"), LARP), item("", &[]));
        assert!(has(&shown, "It changes how these cars drive. Takes about 10 seconds.") && !has(&shown, "Car to change"), "{shown:?}");
        ends(&tab, [ok(done(&[added("handling", "h", "", &[], Value::Null)], false))]);
        let shown = press_and_rest(&mut tab, "Add to GTA VI");
        assert!(has(&shown, "Done. The h have the new handling.") && !has(&shown, "Other cars that use its values change too."), "{shown:?}");
    }

    /// An old map goes only after "Replace it", what is still in is taken out before anything else, and the details are there to copy.
    #[test]
    fn a_failure_says_what_can_be_done() {
        let fail = |title: Option<&str>, why: &str, details: &str, replace: bool, undo: bool| ok(json!({ "at": "failed", "set": "s 1", "title": title, "why": why, "details": details, "replace": replace, "undo": undo }));
        let (mut tab, _) = found(launcher(Some("larp"), LARP), a_car());
        let in_already = say::fill(say::MAP_IN, &[("name", "old")]);
        ends(&tab, [fail(None, &in_already, "", true, false), fail(None, say::GENERIC, "it broke", false, false), fail(Some(say::NOT_OUT), say::LEFT_IN, "", false, true), fail(Some(say::NOT_OUT), say::CLOSE, "", false, true), ok(json!({ "at": "start", "set": "s 1" }))]);
        tab.posts();
        let shown = press_and_rest(&mut tab, "Add to GTA VI");
        assert!(has(&shown, "It was not added.") && has(&shown, &in_already) && !has(&shown, "Try again") && !has(&shown, "Copy the details"), "{shown:?}");
        let shown = press_and_rest(&mut tab, "Replace it");
        assert!(has(&shown, say::GENERIC) && has(&shown, "Copy the details") && !has(&shown, "it broke"), "{shown:?}");
        let shown = press_and_rest(&mut tab, "Try again");
        assert!(has(&shown, say::NOT_OUT) && has(&shown, say::LEFT_IN), "{shown:?}");
        assert_eq!(tab.posts(), [add_path(1, false), add_path(2, true), add_path(3, false)]);
        let shown = press_and_rest(&mut tab, "Try again");
        assert!(has(&shown, say::NOT_OUT) && has(&shown, say::CLOSE), "{shown:?}");
        let shown = press_and_rest(&mut tab, "Try again");
        assert_eq!(tab.posts(), [UNDO, UNDO]);
        assert!(has(&shown, "Uninstalled Cool Car."), "{shown:?}");
        // the server took nothing: there is nothing to add again, so it starts anew
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        let f = files("gta5-refused", &["x.zip"]);
        tab.fake.lock().unwrap().refuse = Some((say::CLOSING, launcher(Some("larp"), LARP)));
        tab.view.take(f, &tab.texts);
        let shown = rest(&mut tab);
        assert!(has(&shown, say::CLOSING) && !has(&shown, "Copy the details"), "{shown:?}");
        assert!(has(&press_and_rest(&mut tab, "Try again"), "Drop a GTA V mod here"));
        // what can't be added at all
        let (mut tab, shown) = found(launcher(Some("larp"), LARP), json!({ "at": "no", "set": "s 1", "why": say::TRUCK }));
        assert!(has(&shown, "This can't be added to GTA VI.") && has(&shown, say::TRUCK), "{shown:?}");
        assert!(has(&press_and_rest(&mut tab, "Try another file"), "Drop a GTA V mod here"));
    }

    /// Cancel asks the server to stop, and the page goes back to its start when it has.
    #[test]
    fn cancel_stops_it() {
        let (mut tab, _) = found(launcher(Some("larp"), LARP), a_car());
        tab.posts();
        tab.hold(true);
        ends(&tab, [ok(json!({ "at": "start", "set": "s 1" }))]);
        press(&mut tab, "Add to GTA VI");
        press(&mut tab, "Cancel");
        let sent = std::cell::RefCell::new(Vec::new());
        until(&mut tab, "cancel is not sent", |tab, _| {
            sent.borrow_mut().extend(tab.posts());
            sent.borrow().len() == 2
        });
        sent.borrow_mut().sort();
        assert_eq!(*sent.borrow(), [add_path(1, false), "/api/gta5/cancel?set=s%201&run=1".to_string()]);
        assert!(tab.view.gta5.works());
        // only its answer ends it: the state can still be the one from before it began
        tab.fake.lock().unwrap().gta5.state = a_car();
        let start = Instant::now();
        while start.elapsed() < EVERY * 3 {
            tab.now();
            assert!(tab.view.gta5.works());
            std::thread::sleep(Duration::from_millis(20));
        }
        // another one is refused while it works. That isn't said any more once it has ended
        tab.view.take(vec!["other.zip".into()], &tab.texts);
        let state = json!({ "at": "working", "name": "Cool Car", "i": 1, "of": 1, "step": 2 });
        tab.view.gta5.tx.send((tab.view.gta5.run, News::State(state))).unwrap();
        assert!(has(&tab.now(), BUSY));
        tab.hold(false);
        let shown = rest(&mut tab);
        assert!(!has(&shown, BUSY), "{shown:?}");
        assert!(has(&shown, "Drop a GTA V mod here") && !shown.iter().any(|t| t.starts_with("Uninstalled")), "{shown:?}");
    }

    /// The answer never came: the state says how it ended. A refusal is no lost answer, and what was still in stays to be taken out.
    #[test]
    fn a_lost_answer_is_asked_for() {
        let (mut tab, _) = found(launcher(Some("larp"), LARP), a_car());
        ends(&tab, [None]);
        tab.fake.lock().unwrap().gta5.state = json!({ "at": "working", "name": "Cool Car", "i": 2, "of": 3, "step": 2 });
        press(&mut tab, "Add to GTA VI");
        until(&mut tab, "it goes on", |_, s| has(s, "2 of 3"));
        tab.fake.lock().unwrap().gta5.state = done(&[added("car", "coolcar", "banshee", &[], Value::Null)], true);
        assert!(has(&rest(&mut tab), "Done. coolcar is in GTA VI."));
        ends(&tab, [Some(("400 Bad Request", json!(say::BUSY)))]);
        let shown = press_and_rest(&mut tab, "Undo");
        assert!(has(&shown, say::NOT_OUT) && has(&shown, say::BUSY), "{shown:?}");
        tab.posts();
        ends(&tab, [ok(json!({ "at": "start", "set": "s 1" }))]);
        press_and_rest(&mut tab, "Try again");
        assert_eq!(tab.posts(), [UNDO]);
        // the server is only heard at the third try
        let (mut tab, _) = found(launcher(Some("larp"), LARP), a_car());
        ends(&tab, [None]);
        tab.fake.lock().unwrap().gta5.lost = 3;
        tab.fake.lock().unwrap().gta5.state = done(&[added("car", "coolcar", "banshee", &[], Value::Null)], true);
        assert!(has(&press_and_rest(&mut tab, "Add to GTA VI"), "Done. coolcar is in GTA VI."));
        // it never began
        let (mut tab, _) = found(launcher(Some("larp"), LARP), a_car());
        ends(&tab, [None]);
        tab.fake.lock().unwrap().gta5.state = a_car();
        let shown = press_and_rest(&mut tab, "Add to GTA VI");
        assert!(has(&shown, say::GENERIC) && has(&shown, "Copy the details") && has(&shown, "Try again"), "{shown:?}");
    }

    /// Mods for GTA VI go the way of the other zips, whether the window sees it or the server.
    #[test]
    fn a_mod_for_gta_vi_is_installed() {
        let f = files("gta5-vi", &["ours.zip", "theirs.zip", "a.txt"]);
        std::fs::write(&f[0], b"PK vicerpf-mod.json PK").unwrap();
        let install = |name: &str| format!("/api/install?closed=1&name={name}&root={}", enc(LARP));
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        tab.posts();
        assert!(!tab.view.take(vec![f[0].clone(), f[2].clone()], &tab.texts));
        let shown = tab.settle();
        assert_eq!(tab.posts(), [install("ours.zip")]);
        assert!(has(&shown, "Not installed, only a .zip is: a.txt") && !tab.view.gta5.open, "{shown:?}");
        tab.fake.lock().unwrap().gta5.find = json!({ "at": "gtavi", "set": "s 1" });
        assert!(tab.view.take(vec![f[1].clone()], &tab.texts));
        rest(&mut tab);
        tab.settle();
        assert_eq!(tab.posts(), [NEW, "/api/gta5/file?set=s%201&path=theirs.zip", FIND, &install("theirs.zip")]);
        assert!(!tab.view.gta5.open && tab.view.gta5_news());
        // with no zip there is nothing to install
        tab.view.take(vec![f[2].clone()], &tab.texts);
        let shown = rest(&mut tab);
        assert!(has(&shown, "This mod is made for GTA VI already. Drop its .zip to install it."), "{shown:?}");
        // the page is open: the list, which says how it goes, is shown in its place
        tab.posts();
        assert!(tab.view.gta5.open && !tab.view.take(vec![f[0].clone()], &tab.texts) && !tab.view.gta5.open);
        tab.settle();
        assert_eq!(tab.posts(), [install("ours.zip")]);
        // both at once: each goes its own way
        tab.posts();
        tab.fake.lock().unwrap().gta5.find = a_car();
        assert!(tab.view.take(f[..2].to_vec(), &tab.texts));
        rest(&mut tab);
        tab.settle();
        let mut sent = tab.posts();
        sent.sort();
        assert_eq!(sent, ["/api/gta5/file?set=s%201&path=theirs.zip", FIND, NEW, &install("ours.zip")]);
        std::fs::remove_dir_all(f[0].parent().unwrap()).unwrap();
    }

    /// A folder is sent with everything in it. One with nothing in it, one that is too large and one that is gone say so.
    #[test]
    fn a_folder_is_sent_whole() {
        let f = files("gta5-folder", &["b.yft"]);
        let dir = f[0].parent().unwrap().to_path_buf();
        std::fs::create_dir_all(dir.join("in/empty")).unwrap();
        std::fs::write(dir.join("in/a b.ytd"), b"12").unwrap();
        let mut tab = Tab::player(launcher(Some("larp"), LARP));
        tab.fake.lock().unwrap().gta5.find = a_car();
        tab.posts();
        tab.view.take(vec![dir.clone()], &tab.texts);
        rest(&mut tab);
        let mut sent = tab.posts();
        sent.sort();
        let name = enc(&file_name(&dir));
        assert_eq!(sent, [format!("/api/gta5/file?set=s%201&path={name}/b.yft"), format!("/api/gta5/file?set=s%201&path={name}/in/a%20b.ytd"), FIND.into(), NEW.into()]);
        tab.view.take(vec![dir.join("in/empty")], &tab.texts);
        assert!(has(&rest(&mut tab), "That folder is empty."));
        tab.view.take(vec![dir.join("gone.zip")], &tab.texts);
        let shown = rest(&mut tab);
        assert!(shown.iter().any(|t| t.starts_with("It could not be read: ")) && has(&shown, "Drop a GTA V mod here"), "{shown:?}");
        assert_eq!(tab.posts(), [""; 0]);
        let texts = LookTexts { unread: "no: {why}".into(), empty: String::new(), too_large: "large".into() };
        let why = |most| match look(&tab.backend.api().unwrap(), std::slice::from_ref(&dir), most, &texts) {
            News::Unread(why) => why,
            _ => String::new(),
        };
        // 5 bytes and 2
        assert_eq!((why(6), why(7)), ("no: large".into(), "".into()));
        let one = dir.join("b.yft");
        assert!(matches!(look(&tab.backend.api().unwrap(), &[one], 4, &texts), News::Unread(w) if w == "no: large"));
        // it doesn't go on through a whole drive
        let (mut bytes, mut out) = (0, Vec::new());
        walk(&dir, "x", 0, &mut bytes, &mut out).unwrap();
        assert_eq!(out.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// vicerpf stopped and is opened again. The new one knows nothing of the mod: what was at work is over, what was only looked at is
    /// looked at again, and the old one's answers come too late.
    #[test]
    fn another_vicerpf_goes_on() {
        // (the page when it stops, what it says after, what the new one is asked)
        let bad = |title: Option<&str>| json!({ "at": "failed", "title": title, "why": say::CLOSE, "details": null, "replace": true, "undo": title.is_some() });
        for (at, says, asks) in [
            ("adds", &["It was not added.", say::LEFT_IN, "Try again"][..], &[][..]),
            ("undoes", &[say::NOT_OUT, say::LEFT_IN, "Try again"], &[]),
            ("failed", &["It was not added.", say::CLOSE, "Try again"], &[]),
            ("stayed in", &[say::NOT_OUT, say::CLOSE, "Try again"], &[]),
            ("found", &["Add to GTA VI"], &[FIND, NEW]),
            ("reads", &["Add to GTA VI"], &[FIND, NEW]),
            ("done", &["Drop a GTA V mod here"], &[]),
        ] {
            let (mut tab, _) = found(launcher(Some("larp"), LARP), a_car());
            let in_already = [added("car", "coolcar", "banshee", &[], Value::Null)];
            match at {
                "adds" => {
                    tab.hold(true);
                    press(&mut tab, "Add to GTA VI");
                }
                "failed" | "stayed in" => {
                    ends(&tab, [ok(bad((at == "stayed in").then_some(say::NOT_OUT)))]);
                    press_and_rest(&mut tab, "Add to GTA VI");
                }
                "undoes" | "done" => {
                    ends(&tab, [ok(done(&in_already, true))]);
                    press_and_rest(&mut tab, "Add to GTA VI");
                    if at == "undoes" {
                        tab.hold(true);
                        press(&mut tab, "Undo");
                    }
                }
                "reads" => tab.view.gta5.at = At::Reading("x.zip".into()),
                _ => {}
            }
            let mut other = Tab::player(launcher(Some("larp"), LARP));
            other.fake.lock().unwrap().gta5.find = a_car();
            other.posts();
            tab.view.forget(&tab.texts);
            assert!(!tab.view.gta5.works() && tab.view.busy == 0 && tab.view.launcher.is_none(), "{at}");
            std::mem::swap(&mut tab.backend, &mut other.backend);
            std::mem::swap(&mut tab.fake, &mut other.fake);
            let shown = rest(&mut tab);
            assert!(says.iter().all(|s| has(&shown, s)), "{at}: {shown:?}");
            let mut asked = tab.posts();
            asked.retain(|p| !p.starts_with("/api/gta5/file?"));
            asked.sort();
            assert_eq!(asked, asks, "{at}");
            // the old one ends its work after all
            if tab.view.gta5.at != At::Start && asks.is_empty() {
                ends(&other, [ok(done(&in_already, true))]);
                other.hold(false);
                std::thread::sleep(Duration::from_millis(300));
                assert_eq!(rest(&mut tab), shown, "{at}");
                // and the new one is not asked about a mod it doesn't know
                assert!(has(&press_and_rest(&mut tab, "Try again"), "Drop a GTA V mod here"), "{at}");
                assert_eq!(tab.posts(), [""; 0], "{at}");
            }
        }
    }

    /// The window's X: what is looked at is let go, what is added is waited for, and what is not in the game is said.
    #[test]
    fn closing_says_what_is_not_in_the_game() {
        use crate::backend::tests::frame;
        use egui::ViewportCommand::Close;
        let fail = json!({ "at": "failed", "title": null, "why": say::CLOSE, "details": null, "replace": false, "undo": false });
        let not = "Cool Car was not installed: Close the game, then press Try again.";
        for (end, says) in [(done(&[], false), None), (fail, Some(not)), (json!({ "at": "start" }), Some("Cool Car was not installed."))] {
            let (mut tab, _) = found(launcher(Some("larp"), LARP), a_car());
            tab.hold(true);
            ends(&tab, [ok(end)]);
            press(&mut tab, "Add to GTA VI");
            let Tab { view, backend, fake, ctx, .. } = tab;
            let mut app = crate::App::start(None);
            // or the test would write the app's settings
            app.saved = true;
            (app.langs, app.tab) = (vec![("en".into(), "English".into(), false)], crate::Tab::Changes);
            (app.changes, app.backend) = (view, Some(backend));
            frame(&mut app, &ctx, true);
            for _ in 0..5 {
                assert!(frame(&mut app, &ctx, false).1.is_empty(), "it closes while a mod is added");
            }
            fake.lock().unwrap().hold = false;
            let start = Instant::now();
            loop {
                let (shown, does) = frame(&mut app, &ctx, false);
                match says {
                    None if does == [Close] => break,
                    Some(says) if !app.changes.sending() && has(&shown, says) => break,
                    _ => assert!(start.elapsed() < Duration::from_secs(30) && (says.is_none() || !does.contains(&Close)), "{says:?}: {shown:?} {does:?}"),
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        // dropped, and not sent yet
        let mut v = ChangesView::default();
        let t = Texts::default();
        v.take(vec!["gone/a.zip".into()], &t);
        assert_eq!(v.gta5_waiting(&t).collect::<Vec<_>>(), ["a.zip is waiting."]);
        v.closing(&t);
        assert_eq!(v.unfinished(&t), ["a.zip was not installed."]);
        // looked at
        let mut v = ChangesView::default();
        v.gta5.at = At::Reading("b.rpf".into());
        // another one is refused meanwhile, and says so
        v.take(vec!["c.rpf".into()], &t);
        assert_eq!((v.gta5.given.len(), v.gta5.note.take().as_deref()), (0, Some("One moment, vicerpf is still busy with the mod before this one.")));
        v.closing(&t);
        // what was found after that comes too late
        v.gta5.tx.send((0, News::State(a_car()))).unwrap();
        assert_eq!((v.unfinished(&t), v.sending()), (vec!["b.rpf was not installed.".to_string()], false));
        assert!(v.gta5.at == At::Start && v.gta5.items.is_empty());
        // it was being taken out, and that failed
        let mut v = ChangesView::default();
        v.gta5.undoing = true;
        v.closing(&t);
        v.gta5.tx.send((0, News::State(json!({ "at": "failed", "title": say::NOT_OUT, "why": say::CLOSE, "undo": true })))).unwrap();
        assert_eq!(v.unfinished(&t), [format!("{} {}", say::NOT_OUT, say::CLOSE)]);
        // what comes of it while another tab is shown is shown
        let (mut tab, _) = found(launcher(Some("larp"), LARP), a_car());
        tab.view.gta5_news();
        let mut app = crate::App::start(None);
        app.saved = true;
        (app.langs, app.tab) = (vec![("en".into(), "English".into(), false)], crate::Tab::Browse);
        (app.changes, app.backend) = (tab.view, Some(tab.backend));
        frame(&mut app, &tab.ctx, false);
        assert!(app.tab == crate::Tab::Browse);
        app.changes.gta5.tx.send((app.changes.gta5.run, News::State(done(&[], false)))).unwrap();
        frame(&mut app, &tab.ctx, false);
        assert!(app.tab == crate::Tab::Player);
    }

    /// The server's sentences are said in the person's language with their values, and any other one as it is.
    #[test]
    fn the_server_is_heard_in_the_persons_language() {
        let t = Texts([(say::CLOSE, "Zu."), (say::MAP_IN, "Schon da: {name}!"), (say::MAN, "ein Mann")].map(|(a, b)| (a.to_string(), b.to_string())).into());
        assert_eq!(own(say::CLOSE, &t), "Zu.");
        assert_eq!(own(&say::fill(say::MAP_IN, &[("name", "a {b}. c")]), &t), "Schon da: a {b}. c!");
        assert_eq!((own(say::MAN, &t), own("banshee", &t), own("", &t)), ("ein Mann".into(), "banshee".into(), "".into()));
        for (s, ok) in [("1 2 3", true), (" -1.5,2, 3 ", true), ("1 2", false), ("1 2 3 4", false), ("1 2 x", false), ("1 2 nan", false), ("", false)] {
            assert_eq!(is_spot(s), ok, "{s}");
        }
        // a file with the handling of many cars is called by their number, and a mod by its own name
        let t = Texts([(say::MANY_CARS.to_string(), "{n} Autos".to_string())].into());
        assert_eq!(["12 cars", "Old cars", "12 cars!", "cars"].map(|s| titled(s, &t)), ["12 Autos", "Old cars", "12 cars!", "cars"]);
        let many = json!([{ "n": 0, "kind": "handling", "title": "12 cars", "name": "handling", "secs": 10 }]);
        let i = Item::read(&many[0]);
        assert_eq!(i.heading(&t), "It's a handling file: 12 Autos");
        let g = Gta5View { items: vec![i], ..Default::default() };
        assert_eq!(g.titles(&t), "12 Autos");
        let secs = |secs| Item { secs, ..Default::default() }.about(&Texts::default());
        assert_eq!([0, 18, 49, 50, 61].map(secs), ["Takes about 10 seconds.", "Takes about 20 seconds.", "Takes about 50 seconds.", "Takes about 1 min.", "Takes about 2 min."]);
        // no color chosen: the one of the game's car
        let mut i = Item::read(&a_car()["items"][0]);
        i.as_it_is = true;
        assert_eq!((&i.json()["colour"], &i.json()["name"]), (&json!(""), &json!("coolcar")));
        i.typed = "!".into();
        assert_eq!(i.json()["name"], "coolcar", "a name with nothing the game takes");
    }
}
