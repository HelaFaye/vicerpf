//! Browse: the package as a tree (archives are folders) and the chosen entry, as the old window's left list and
//! entry view: its details, a preview of its kind (textures, a text table or XML to edit, a model, text, hex),
//! the output of a plugin that takes it, the entries that use it, and Extract, Replace… and Export glTF.
//! Everything but the tree's folders is read on a worker thread, so the window never waits on the backend.

use crate::backend::{enc, Api, Backend};
use crate::model::ModelView;
use crate::Texts;
use eframe::egui;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};

/// BC6H and the float formats hold more than 0 to 1: their pictures are drawn at an exposure (/api/tex &ev=).
const HDR: [u64; 6] = [95, 96, 10, 34, 41, 54];
/// shortcut: egui lays out the whole text it edits, so a longer XML is shown cut, to Extract and Replace…;
/// raise it if egui gets a text editor that lays out only what shows.
const EDIT_MAX: usize = 1 << 20;
/// A text, hex or plugin output longer than this is shown cut.
const SHOW_MAX: usize = 1 << 20;
const WARN: egui::Color32 = egui::Color32::from_rgb(0xf0, 0xb4, 0x29);

/// One item of a folder: its name, whether it is a folder (and how many items it holds), its size.
#[derive(Clone)]
struct Item {
    name: String,
    dir: bool,
    n: u64,
    size: u64,
}

/// What an entry is, as /api/info's `kind` says.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Kind {
    Textures,
    Table,
    Xml,
    Model,
    Audio,
    Text,
    #[default]
    Binary,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Pane {
    #[default]
    Preview,
    Plugin,
    Hex,
    Refs,
}

/// A texture of a dictionary or a store, as /api/info lists it.
struct Tex {
    i: usize,
    name: String,
    file: String,
    w: u64,
    h: u64,
    dxgi: u64,
    levels: u64,
}

/// A plugin's output: a picture, a text, or neither (a JPEG or GIF, saved to be opened).
enum Out<I> {
    Image(I),
    Text(String),
    Other,
}

/// A text table being edited: its rows (label, text, edited), the filter, a label being added.
#[derive(Default)]
struct Table {
    rows: Vec<(String, String, bool)>,
    filter: String,
    adding: Option<(String, String)>,
    why: Option<String>,
    dirty: bool,
}

/// PSIN, PSO or RBF0 data as XML being edited: the game's own, the text shown, and whether that is the staged edit.
struct Xml {
    game: String,
    text: String,
    mine: bool,
    dirty: bool,
}

/// The chosen entry and what has been read of it.
#[derive(Default)]
struct Entry {
    path: String,
    /// None while it is read
    info: Option<Result<Value, String>>,
    kind: Kind,
    store: bool,
    texs: Vec<Tex>,
    /// texture -> the exposure asked for and its picture, once read
    images: HashMap<usize, (f32, Option<Result<egui::TextureHandle, String>>)>,
    ev: f32,
    ev_shown: f32,
    table: Option<Table>,
    xml: Option<Xml>,
    /// a text entry's text, or a table's or XML's that could not be read or edited
    text: Option<Result<String, String>>,
    pane: Pane,
    asked: Vec<Pane>,
    hex: Option<Result<String, String>>,
    refs: Option<Result<Vec<String>, String>>,
    plugin: Option<Result<Out<egui::TextureHandle>, String>>,
}

/// What a worker thread sends back.
enum Got {
    Entry { info: Result<Value, String>, staged: Vec<String>, text: Option<Result<String, String>>, mine: Option<String> },
    /// the staged list after a stage, and what was staged (`<entry><as>`)
    Staged(Result<Vec<String>, String>, String),
    Saved(Result<String, String>),
    Tex(usize, f32, Result<egui::ColorImage, String>),
    Hex(Result<String, String>),
    Refs(Result<Vec<String>, String>),
    Plugin(Result<Out<egui::ColorImage>, String>),
}

/// What a click asks for, done once the frame is drawn.
enum Act {
    Select(String),
    Load(Pane),
    Tex(usize, f32, String),
    /// GET the address, save it to a file the person chooses (named as the second by default)
    Save(String, String),
    Replace,
    ReplaceTex(String),
    Stage(String, Vec<u8>),
}

pub struct BrowseView {
    /// folder path -> its items, once read
    folders: HashMap<String, Result<Vec<Item>, String>>,
    open: HashSet<String>,
    entry: Option<Entry>,
    /// the staged files (`<entry path><as>`, without the leading /)
    staged: Vec<String>,
    model: ModelView,
    note: Option<Result<String, String>>,
    tx: Sender<(u64, Got)>,
    rx: Receiver<(u64, Got)>,
    /// counts the entries chosen: a reply for an earlier one is dropped
    gen: u64,
    busy: usize,
}

impl Default for BrowseView {
    fn default() -> Self {
        let (tx, rx) = channel();
        BrowseView { folders: HashMap::new(), open: HashSet::new(), entry: None, staged: Vec::new(), model: ModelView::default(), note: None, tx, rx, gen: 0, busy: 0 }
    }
}

/// `parent` and `name` as one path (`/` is the root).
fn join(parent: &str, name: &str) -> String {
    format!("{}/{name}", parent.trim_end_matches('/'))
}

/// The items of an /api/ls reply.
fn items(v: &Value) -> Vec<Item> {
    v.as_array().into_iter().flatten().filter_map(|i| Some(Item { name: i["name"].as_str()?.to_string(), dir: i["dir"].as_bool().unwrap_or(false), n: i["n"].as_u64().unwrap_or(0), size: i["size"].as_u64().unwrap_or(0) })).collect()
}

/// A JSON list of strings (/api/staged, /api/refs).
fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|s| Some(s.as_str()?.to_string())).collect()
}

fn kind(info: &Value) -> Kind {
    match info["kind"].as_str() {
        Some("textures") => Kind::Textures,
        Some("table") => Kind::Table,
        Some("xml") => Kind::Xml,
        Some("model") => Kind::Model,
        Some("audio") => Kind::Audio,
        Some("text") => Kind::Text,
        _ => Kind::Binary,
    }
}

/// The kind's name, where /api/info gives no `what`.
fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Xml => "game data",
        Kind::Table => "text table",
        Kind::Textures => "texture dictionary",
        Kind::Audio => "audio (AWC)",
        Kind::Model => "model",
        Kind::Text => "text",
        Kind::Binary => "binary",
    }
}

fn textures(info: &Value) -> Vec<Tex> {
    let n = |t: &Value, k: &str| t[k].as_u64().unwrap_or(0);
    let s = |t: &Value, k: &str| t[k].as_str().unwrap_or("").to_string();
    info["textures"].as_array().into_iter().flatten().map(|t| Tex { i: n(t, "i") as usize, name: s(t, "name"), file: s(t, "file"), w: n(t, "w"), h: n(t, "h"), dxgi: n(t, "dxgi"), levels: n(t, "levels") }).collect()
}

/// The `as` a file chosen to replace the whole entry is staged with: an edited table's .json, an XML, or the
/// sound of an entry with one stream; else nothing (the file is the entry).
fn replace_as(kind: Kind, file: &str, one_stream: bool) -> String {
    let f = file.to_ascii_lowercase();
    match kind {
        Kind::Table if f.ends_with(".json") => ".json".into(),
        Kind::Xml if f.ends_with(".xml") => ".xml".into(),
        Kind::Audio if one_stream && (f.ends_with(".opus") || f.ends_with(".wav")) => f[f.rfind('.').unwrap_or(0)..].to_string(),
        _ => String::new(),
    }
}

/// The first 64 KB of `d` as hex lines (offset, 16 bytes, their ASCII), then how much more there is.
fn hex_lines(d: &[u8], more: &str) -> String {
    let n = d.len().min(65536);
    let mut out = String::new();
    for (k, b) in d[..n].chunks(16).enumerate() {
        let hex: Vec<String> = b.iter().map(|x| format!("{x:02x}")).collect();
        let ascii: String = b.iter().map(|&x| if (32..127).contains(&x) { x as char } else { '.' }).collect();
        out.push_str(&format!("{:08x}  {:<48}  {ascii}\n", k * 16, hex.join(" ")));
    }
    if d.len() > n {
        out.push_str(&format!("… {} {more}\n", size((d.len() - n) as u64)));
    }
    out
}

/// `s`, cut at `max` bytes (on a character's edge) with … after.
fn cut(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut at = max;
        while !s.is_char_boundary(at) {
            at -= 1;
        }
        s.truncate(at);
        s.push_str("\n…");
    }
    s
}

/// A PNG as a picture at most `max` pixels across (every n-th pixel: a preview).
fn picture(png_bytes: &[u8], max: usize) -> Result<egui::ColorImage, String> {
    let mut d = png::Decoder::new(std::io::Cursor::new(png_bytes));
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = d.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("the picture is too large")?];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h, ch) = (info.width as usize, info.height as usize, info.color_type.samples());
    let step = w.max(h).div_ceil(max).max(1);
    let mut out = Vec::new();
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let o = (y * w + x) * ch;
            out.extend(match ch {
                4 => [buf[o], buf[o + 1], buf[o + 2], buf[o + 3]],
                3 => [buf[o], buf[o + 1], buf[o + 2], 255],
                2 => [buf[o], buf[o], buf[o], buf[o + 1]],
                _ => [buf[o], buf[o], buf[o], 255],
            });
        }
    }
    Ok(egui::ColorImage::from_rgba_unmultiplied([w.div_ceil(step), h.div_ceil(step)], &out))
}

/// A long text in a scroll area that lays out only the lines in view.
fn long_text(ui: &mut egui::Ui, s: &str) {
    let h = ui.text_style_height(&egui::TextStyle::Monospace);
    egui::ScrollArea::both().auto_shrink(false).show_rows(ui, h, s.lines().count(), |ui, r| {
        for l in s.lines().skip(r.start).take(r.len()) {
            ui.monospace(l);
        }
    });
}

/// A pane's data: shown when it has come, else a spinner (and the load asked for once) or why it failed.
fn loaded<'a, T>(ui: &mut egui::Ui, slot: &'a Option<Result<T, String>>, asked: &mut Vec<Pane>, pane: Pane, acts: &mut Vec<Act>) -> Option<&'a T> {
    match slot {
        Some(Ok(v)) => Some(v),
        Some(Err(e)) => {
            ui.colored_label(egui::Color32::LIGHT_RED, e);
            None
        }
        None => {
            if !asked.contains(&pane) {
                asked.push(pane);
                acts.push(Act::Load(pane));
            }
            ui.spinner();
            None
        }
    }
}

impl BrowseView {
    fn folder(&mut self, b: &Backend, path: &str) -> Result<Vec<Item>, String> {
        self.folders.entry(path.to_string()).or_insert_with(|| b.json(&format!("/api/ls?p={}", enc(path))).map(|v| items(&v))).clone()
    }

    /// Runs `f` on a worker thread; its reply comes in `ui`.
    fn go(&mut self, b: &Backend, f: impl FnOnce(&Api) -> Got + Send + 'static) {
        match b.api() {
            Ok(api) => {
                let (tx, gen) = (self.tx.clone(), self.gen);
                self.busy += 1;
                std::thread::spawn(move || drop(tx.send((gen, f(&api)))));
            }
            Err(e) => self.note = Some(Err(e)),
        }
    }

    pub fn select(&mut self, b: &Backend, path: String) {
        // the tree opens down to it (an entry another tab asked for)
        for (i, _) in path.match_indices('/').skip(1) {
            self.open.insert(path[..i].to_string());
        }
        self.gen += 1;
        self.note = None;
        self.entry = Some(Entry { path: path.clone(), ..Default::default() });
        self.go(b, move |api| {
            let info = api.json(&format!("/api/info?p={}", enc(&path)));
            let staged = api.json("/api/staged").map(|v| strings(&v)).unwrap_or_default();
            let k = info.as_ref().map_or(Kind::Binary, kind);
            let text = matches!(k, Kind::Xml | Kind::Table | Kind::Text).then(|| api.get(&format!("/api/text?p={}", enc(&path))).map(|d| String::from_utf8_lossy(&d).into_owned()));
            // a staged edit of the XML is shown again, to go on with it
            let mine = format!("{}.xml", path.trim_start_matches('/'));
            let mine = (k == Kind::Xml && staged.contains(&mine)).then(|| api.get(&format!("/api/staged-file?f={}", enc(&mine))).ok()).flatten().map(|d| String::from_utf8_lossy(&d).into_owned());
            Got::Entry { info, staged, text, mine }
        });
    }

    fn got(&mut self, ctx: &egui::Context, t: &Texts, gen: u64, got: Got) {
        let e = self.entry.as_mut();
        match got {
            Got::Staged(Ok(list), what) => {
                self.note = Some(Ok(format!("{} {what}", t.t("Staged:"))));
                if let Some(e) = e.filter(|e| what.starts_with(e.path.trim_start_matches('/'))) {
                    // a replaced texture is drawn again from the staged file
                    e.images.clear();
                    if list.contains(&what) {
                        if let Some(x) = &mut e.xml {
                            (x.dirty, x.mine) = (false, true);
                        }
                        if let Some(tb) = &mut e.table {
                            tb.dirty = false;
                        }
                    }
                }
                self.staged = list;
            }
            Got::Staged(Err(why), _) => self.note = Some(Err(format!("{} {why}", t.t("Not staged:")))),
            Got::Saved(r) => self.note = Some(r.map(|f| format!("{} {f}", t.t("Saved:"))).map_err(|e| format!("{} {e}", t.t("Not saved:")))),
            _ if gen != self.gen => {}
            got => {
                let Some(e) = e else { return };
                match got {
                    Got::Entry { info, staged, text, mine } => {
                        self.staged = staged;
                        if let Ok(v) = &info {
                            (e.kind, e.store, e.texs) = (kind(v), v["what"] == "texture store", textures(v));
                        }
                        match (e.kind, text) {
                            (Kind::Table, Some(Ok(s))) => match serde_json::from_str::<serde_json::Map<String, Value>>(&s) {
                                Ok(m) => e.table = Some(Table { rows: m.into_iter().map(|(k, v)| (k, v.as_str().unwrap_or("").to_string(), false)).collect(), ..Default::default() }),
                                Err(why) => e.text = Some(Err(why.to_string())),
                            },
                            (Kind::Xml, Some(Ok(s))) if s.len() <= EDIT_MAX => e.xml = Some(Xml { text: mine.clone().unwrap_or_else(|| s.clone()), game: s, mine: mine.is_some(), dirty: false }),
                            (_, text) => e.text = text.map(|r| r.map(|s| cut(s, SHOW_MAX))),
                        }
                        e.info = Some(info);
                    }
                    Got::Tex(i, ev, r) => {
                        if let Some(slot) = e.images.get_mut(&i).filter(|s| s.0 == ev) {
                            slot.1 = Some(r.map(|img| ctx.load_texture(format!("browse-tex-{i}"), img, egui::TextureOptions::LINEAR)));
                        }
                    }
                    Got::Hex(r) => e.hex = Some(r),
                    Got::Refs(r) => e.refs = Some(r),
                    Got::Plugin(r) => {
                        e.plugin = Some(r.map(|o| match o {
                            Out::Image(img) => Out::Image(ctx.load_texture("browse-plugin", img, egui::TextureOptions::LINEAR)),
                            Out::Text(s) => Out::Text(s),
                            Out::Other => Out::Other,
                        }))
                    }
                    Got::Staged(..) | Got::Saved(_) => {}
                }
            }
        }
    }

    fn act(&mut self, b: &Backend, t: &Texts, a: Act) {
        let Some(e) = &self.entry else { return };
        let path = e.path.clone();
        match a {
            Act::Select(p) => self.select(b, p),
            Act::Load(Pane::Hex) => {
                let more = t.t("more").to_string();
                self.go(b, move |api| Got::Hex(api.get(&format!("/api/raw?p={}", enc(&path))).map(|d| hex_lines(&d, &more))));
            }
            Act::Load(Pane::Refs) => self.go(b, move |api| Got::Refs(api.json(&format!("/api/refs?p={}", enc(&path))).map(|v| strings(&v)))),
            Act::Load(Pane::Plugin) => {
                let ext = e.info.as_ref().and_then(|i| i.as_ref().ok()).and_then(|i| i["plugin"]["ext"].as_str()).unwrap_or("").to_ascii_lowercase();
                self.go(b, move |api| {
                    Got::Plugin(api.get(&format!("/api/plugin?p={}", enc(&path))).and_then(|d| match ext.as_str() {
                        "png" => picture(&d, 2048).map(Out::Image),
                        "jpg" | "jpeg" | "gif" => Ok(Out::Other),
                        _ => Ok(Out::Text(cut(String::from_utf8_lossy(&d).into_owned(), SHOW_MAX))),
                    }))
                });
            }
            Act::Load(Pane::Preview) => {}
            Act::Tex(i, ev, url) => self.go(b, move |api| Got::Tex(i, ev, api.get(&url).and_then(|d| picture(&d, 256)))),
            Act::Save(url, name) => {
                let Some(to) = rfd::FileDialog::new().set_file_name(&name).save_file() else { return };
                self.go(b, move |api| Got::Saved(api.get(&url).and_then(|d| std::fs::write(&to, d).map_err(|e| e.to_string())).map(|_| to.display().to_string())));
            }
            Act::Replace => {
                let Some(f) = rfd::FileDialog::new().pick_file() else { return };
                let one = e.info.as_ref().and_then(|i| i.as_ref().ok()).and_then(|i| i["streams"].as_array()).is_some_and(|s| s.len() == 1);
                let as_ = replace_as(e.kind, &f.file_name().unwrap_or_default().to_string_lossy(), one);
                self.stage(b, as_, move || std::fs::read(&f));
            }
            Act::ReplaceTex(file) => {
                let Some(f) = rfd::FileDialog::new().pick_file() else { return };
                // a DDS is taken as it is (the texture's own size and format), a PNG is encoded
                let dds = f.extension().is_some_and(|x| x.eq_ignore_ascii_case("dds"));
                self.stage(b, format!("/{file}.{}", if dds { "dds" } else { "png" }), move || std::fs::read(&f));
            }
            Act::Stage(as_, body) => self.stage(b, as_, move || Ok(body)),
        }
    }

    /// POST the body `read` gives to /api/stage as `as_` of the chosen entry.
    fn stage(&mut self, b: &Backend, as_: String, read: impl FnOnce() -> std::io::Result<Vec<u8>> + Send + 'static) {
        let Some(e) = &self.entry else { return };
        let p = e.path.clone();
        let what = format!("{}{as_}", p.trim_start_matches('/'));
        self.go(b, move |api| Got::Staged(read().map_err(|e| e.to_string()).and_then(|d| api.post(&format!("/api/stage?p={}&as={}", enc(&p), enc(&as_)), &d)).map(|v| strings(&v)), what));
    }

    fn tree(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts, path: &str) {
        let list = match self.folder(b, path) {
            Ok(l) => l,
            Err(e) => {
                ui.colored_label(egui::Color32::LIGHT_RED, format!("{} {e}", t.t("Could not read it:")));
                return;
            }
        };
        for it in list {
            let p = join(path, &it.name);
            if it.dir {
                let open = self.open.contains(&p);
                let r = ui.selectable_label(false, format!("{} {}  ({})", if open { "−" } else { "+" }, it.name, it.n));
                if r.clicked() {
                    if open {
                        self.open.remove(&p);
                    } else {
                        self.open.insert(p.clone());
                    }
                }
                if open {
                    ui.indent(&p, |ui| self.tree(ui, b, t, &p));
                }
            } else if ui.selectable_label(self.entry.as_ref().is_some_and(|e| e.path == p), format!("{}  {}", it.name, size(it.size))).clicked() {
                self.select(b, p);
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts) {
        // a file dropped on the window replaces the chosen entry, as Replace… does
        let dropped = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| p.is_file()));
        if let (Some(f), Some(e)) = (dropped, &self.entry) {
            let one = e.info.as_ref().and_then(|i| i.as_ref().ok()).and_then(|i| i["streams"].as_array()).is_some_and(|s| s.len() == 1);
            let as_ = replace_as(e.kind, &f.file_name().unwrap_or_default().to_string_lossy(), one);
            self.stage(b, as_, move || std::fs::read(&f));
        }
        while let Ok((gen, got)) = self.rx.try_recv() {
            self.busy -= 1;
            self.got(ui.ctx(), t, gen, got);
        }
        if self.busy > 0 {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        egui::Panel::left("tree").resizable(true).default_size(420.0).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.tree(ui, b, t, "/"));
        });
        let mut acts = Vec::new();
        egui::CentralPanel::default().show(ui, |ui| self.view(ui, b, t, &mut acts));
        for a in acts {
            self.act(b, t, a);
        }
    }

    fn view(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts, acts: &mut Vec<Act>) {
        let Some(e) = &mut self.entry else {
            ui.label(t.t("Choose an entry on the left."));
            return;
        };
        let path = e.path.clone();
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        ui.heading(&name);
        ui.label(&path);
        let info = match &e.info {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t.t("Reading…"));
                });
                return;
            }
            Some(Err(why)) => {
                ui.colored_label(egui::Color32::LIGHT_RED, why);
                return;
            }
            Some(Ok(v)) => v,
        };
        let what = info["what"].as_str().map_or_else(|| t.t(kind_name(e.kind)), |w| t.t(w));
        ui.label(format!("{what} · {}", size(info["size"].as_u64().unwrap_or(0))));
        let q = format!("?p={}", enc(&path));
        ui.horizontal(|ui| {
            // a store's bytes are not served and it is not replaced whole
            if !e.store && ui.button(t.t("Extract")).clicked() {
                acts.push(Act::Save(format!("/api/raw{q}"), name.clone()));
            }
            // a resource: the entry under its RSC8 header, as a loose file of the stream folder
            if info["resource"].is_object() && ui.button(t.t("Extract with RSC8 header")).clicked() {
                acts.push(Act::Save(format!("/api/raw{q}&loose=1"), name.clone()));
            }
            let extra = match e.kind {
                Kind::Xml => Some(("Extract as XML", "/api/text", "xml")),
                Kind::Table => Some(("Extract as JSON", "/api/text", "json")),
                Kind::Model => Some(("Export glTF", "/api/glb", "glb")),
                _ => None,
            };
            if let Some((label, api, ext)) = extra {
                if ui.button(t.t(label)).clicked() {
                    acts.push(Act::Save(format!("{api}{q}"), format!("{name}.{ext}")));
                }
            }
            if !e.store && ui.button(t.t("Replace…")).clicked() {
                acts.push(Act::Replace);
            }
        });
        ui.horizontal(|ui| {
            let mut tab = |ui: &mut egui::Ui, p: Pane, label: &str| {
                if ui.selectable_label(e.pane == p, label).clicked() {
                    e.pane = p;
                }
            };
            tab(ui, Pane::Preview, t.t("Preview"));
            if let Some(n) = info["plugin"]["name"].as_str() {
                tab(ui, Pane::Plugin, n);
            }
            if !e.store {
                tab(ui, Pane::Hex, t.t("Hex"));
            }
            tab(ui, Pane::Refs, t.t("Used by"));
        });
        match &self.note {
            Some(Ok(n)) => drop(ui.label(n)),
            Some(Err(n)) => drop(ui.colored_label(egui::Color32::LIGHT_RED, n)),
            None => {}
        }
        ui.collapsing(t.t("Details"), |ui| egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| ui.monospace(serde_json::to_string_pretty(info).unwrap_or_default())));
        ui.separator();
        let pane = if e.pane == Pane::Preview && e.kind == Kind::Binary { Pane::Hex } else { e.pane };
        match pane {
            Pane::Hex => {
                if let Some(h) = loaded(ui, &e.hex, &mut e.asked, Pane::Hex, acts) {
                    long_text(ui, h);
                }
            }
            Pane::Refs => {
                if let Some(users) = loaded(ui, &e.refs, &mut e.asked, Pane::Refs, acts) {
                    if users.is_empty() {
                        ui.label(t.t("No entry mentions it, or the reference index is not built (vicerpf refs <game> build)."));
                    } else {
                        ui.label(t.t("{n} entries mention it (as text, joaat or name64):").replace("{n}", &users.len().to_string()));
                        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                            for u in users {
                                if ui.link(u).clicked() {
                                    acts.push(Act::Select(format!("/{u}")));
                                }
                            }
                        });
                    }
                }
            }
            Pane::Plugin => match &e.plugin {
                Some(Err(why)) => drop(ui.colored_label(egui::Color32::LIGHT_RED, format!("{} {why}", t.t("The plugin failed:")))),
                _ => match loaded(ui, &e.plugin, &mut e.asked, Pane::Plugin, acts) {
                    Some(Out::Image(tex)) => drop(egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| ui.add(egui::Image::new(tex).max_width(ui.available_width())))),
                    Some(Out::Text(s)) => long_text(ui, s),
                    Some(Out::Other) => {
                        ui.label(t.t("This picture is not shown here: save it to open it."));
                        if ui.button(t.t("Save the output…")).clicked() {
                            let ext = info["plugin"]["ext"].as_str().unwrap_or("bin");
                            acts.push(Act::Save(format!("/api/plugin{q}"), format!("{name}.{ext}")));
                        }
                    }
                    None => {}
                },
            },
            Pane::Preview => match e.kind {
                Kind::Textures => textures_pane(ui, e, &self.staged, t, acts),
                Kind::Table if e.table.is_some() => table_pane(ui, e.table.as_mut().unwrap(), t, acts),
                Kind::Xml if e.xml.is_some() => xml_pane(ui, e.xml.as_mut().unwrap(), t, acts),
                Kind::Model => self.model.ui(ui, b, t, &path),
                Kind::Audio => drop(ui.label(t.t("Open it in the Sound tab."))),
                _ => match &e.text {
                    Some(Ok(s)) => {
                        if e.kind == Kind::Xml {
                            ui.label(t.t("Too long to edit here: Extract as XML, edit it, and Replace… with it."));
                        }
                        long_text(ui, s);
                    }
                    Some(Err(why)) => drop(ui.colored_label(egui::Color32::LIGHT_RED, format!("{} {why}", t.t("Not shown:")))),
                    None => {}
                },
            },
        }
    }
}

/// A texture dictionary or store: a grid of its pictures (only the rows in view are read), each with PNG and Replace….
fn textures_pane(ui: &mut egui::Ui, e: &mut Entry, staged: &[String], t: &Texts, acts: &mut Vec<Act>) {
    let rel = e.path.trim_start_matches('/');
    let q = format!("?p={}", enc(&e.path));
    let rep = |x: &Tex| [".png", ".dds"].iter().any(|ext| staged.iter().any(|s| *s == format!("{rel}/{}{ext}", x.file)));
    let hdr = |x: &Tex| HDR.contains(&x.dxgi) && !rep(x);
    if e.texs.iter().any(hdr) {
        ui.horizontal(|ui| {
            ui.label(t.t("Exposure"));
            let r = ui.add(egui::Slider::new(&mut e.ev, -8.0..=8.0).step_by(0.5));
            ui.label(t.t("stops (HDR textures)"));
            // read again once the slider is let go, not at every step
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                e.ev_shown = e.ev;
            }
        });
    }
    let (w, h) = (212.0, 280.0);
    let per = ((ui.available_width() / w).floor() as usize).max(1);
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, h, e.texs.len().div_ceil(per), |ui, rows| {
        for row in rows {
            ui.horizontal(|ui| {
                for x in e.texs.iter().skip(row * per).take(per) {
                    let ev = if hdr(x) { e.ev_shown } else { 0.0 };
                    let slot = e.images.entry(x.i).or_insert((f32::NAN, None));
                    if slot.0 != ev {
                        // the card shows the staged replacement; its PNG button saves the game's own
                        let url = format!("/api/tex{q}&i={}{}{}", x.i, if rep(x) { "&staged=1" } else { "" }, if hdr(x) { format!("&ev={ev}") } else { String::new() });
                        slot.0 = ev;
                        acts.push(Act::Tex(x.i, ev, url));
                    }
                    ui.allocate_ui(egui::vec2(w - 8.0, h), |ui| {
                        ui.vertical(|ui| {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(196.0, 196.0), egui::Sense::hover());
                            match &slot.1 {
                                Some(Ok(tex)) => {
                                    let s = tex.resolution_vec2();
                                    let k = (196.0 / s.x).min(196.0 / s.y);
                                    egui::Image::new(tex).paint_at(ui, egui::Rect::from_center_size(rect.center(), s * k));
                                }
                                Some(Err(why)) => drop(ui.put(rect, egui::Label::new(egui::RichText::new(why).small().color(egui::Color32::LIGHT_RED)))),
                                None => drop(ui.put(rect, egui::Spinner::new())),
                            }
                            ui.add(egui::Label::new(&x.name).truncate());
                            let mips = t.t(if x.levels > 1 { "mips" } else { "mip" });
                            ui.small(format!("{}×{} · DXGI {} · {} {mips}", x.w, x.h, x.dxgi, x.levels));
                            if rep(x) {
                                ui.colored_label(WARN, t.t("replaced"));
                            }
                            ui.horizontal(|ui| {
                                if ui.button(t.t("PNG")).clicked() {
                                    acts.push(Act::Save(format!("/api/tex{q}&i={}", x.i), format!("{}.png", x.file)));
                                }
                                if ui.button(t.t("Replace…")).clicked() {
                                    acts.push(Act::ReplaceTex(x.file.clone()));
                                }
                            });
                        });
                    });
                }
            });
        }
    });
}

/// A text table: its labels and texts to edit, a filter, Add a label…, and Stage edits (as the table's .json).
fn table_pane(ui: &mut egui::Ui, tb: &mut Table, t: &Texts, acts: &mut Vec<Act>) {
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut tb.filter).hint_text(t.t("Filter {n} labels…").replace("{n}", &tb.rows.len().to_string())));
        if ui.button(t.t("Add a label…")).clicked() {
            tb.adding = Some(Default::default());
        }
        if ui.add_enabled(tb.dirty, egui::Button::new(t.t("Stage edits"))).clicked() {
            let all: serde_json::Map<String, Value> = tb.rows.iter().map(|(k, v, _)| (k.clone(), v.as_str().into())).collect();
            acts.push(Act::Stage(".json".into(), serde_json::to_vec_pretty(&all).unwrap_or_default()));
        }
    });
    let mut added = None;
    if let Some((k, v)) = &mut tb.adding {
        let (mut add, mut cancel) = (false, false);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(k).hint_text(t.t("Its name (for example MY_MOD_TITLE), or 0x and its 8-digit hash")));
            ui.add(egui::TextEdit::singleline(v).hint_text(t.t("Its text")));
            add = ui.button(t.t("Add")).clicked();
            cancel = ui.button(t.t("Cancel")).clicked();
        });
        let k = k.trim().to_string();
        if add && !k.is_empty() {
            added = Some((k, v.clone()));
        } else if cancel {
            tb.adding = None;
        }
    }
    if let Some((k, v)) = added {
        if tb.rows.iter().any(|r| r.0 == k) {
            tb.why = Some(t.t("{label} is in this table already: filter for it and edit its text.").replace("{label}", &k));
        } else {
            tb.filter = k.clone();
            tb.rows.insert(0, (k, v, true));
            (tb.dirty, tb.adding, tb.why) = (true, None, None);
        }
    }
    if let Some(why) = &tb.why {
        ui.colored_label(egui::Color32::LIGHT_RED, why);
    }
    let f = tb.filter.to_lowercase();
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        egui::Grid::new("table").num_columns(2).striped(true).show(ui, |ui| {
            ui.strong(t.t("Label"));
            ui.strong(t.t("Text"));
            ui.end_row();
            // as the old window: the first 400 that match the filter
            for row in tb.rows.iter_mut().filter(|r| f.is_empty() || r.0.to_lowercase().contains(&f) || r.1.to_lowercase().contains(&f)).take(400) {
                ui.monospace(&row.0);
                let mut edit = egui::TextEdit::singleline(&mut row.1).desired_width(640.0);
                if row.2 {
                    edit = edit.text_color(WARN);
                }
                if ui.add(edit).changed() {
                    row.2 = true;
                    tb.dirty = true;
                }
                ui.end_row();
            }
        });
    });
}

/// PSIN, PSO or RBF0 data as XML to edit, Stage edits (taken back as `mod pack` takes it) and Back to the game's.
fn xml_pane(ui: &mut egui::Ui, x: &mut Xml, t: &Texts, acts: &mut Vec<Act>) {
    ui.horizontal(|ui| {
        if ui.add_enabled(x.dirty, egui::Button::new(t.t("Stage edits"))).clicked() {
            acts.push(Act::Stage(".xml".into(), x.text.clone().into_bytes()));
        }
        if ui.button(t.t("Back to the game's")).clicked() {
            x.text = x.game.clone();
            x.dirty = true;
        }
        if x.mine {
            ui.colored_label(WARN, t.t("Showing your staged edit."));
        }
    });
    ui.label(t.t("Values can change; in an array, copy the last <Item> to add one and raise n."));
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        if ui.add(egui::TextEdit::multiline(&mut x.text).code_editor().desired_width(f32::INFINITY)).changed() {
            x.dirty = true;
        }
    });
}

/// A size in B, KB, MB or GB.
fn size(n: u64) -> String {
    match n {
        n if n >= 1 << 30 => format!("{:.1} GB", n as f64 / (1u64 << 30) as f64),
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1u64 << 20) as f64),
        n if n >= 1 << 10 => format!("{:.1} KB", n as f64 / 1024.0),
        n => format!("{n} B"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_reply_gives_its_items_and_paths_join() {
        let v = serde_json::json!([{ "name": "data.rpf", "dir": true, "n": 3 }, { "name": "x.ttpf", "dir": false, "size": 2048, "store": true }]);
        let l = items(&v);
        assert_eq!((l[0].name.as_str(), l[0].dir, l[0].n, l[1].size), ("data.rpf", true, 3, 2048));
        assert_eq!((join("/", "a"), join("/a", "b")), ("/a".to_string(), "/a/b".to_string()));
        assert_eq!((size(2048), size(3 << 20)), ("2.0 KB".to_string(), "3.0 MB".to_string()));
    }

    #[test]
    fn an_info_reply_gives_the_kind_textures_and_the_as_of_a_replacement() {
        let v = serde_json::json!({ "kind": "textures", "what": "texture store", "textures": [{ "i": 0, "name": "a", "file": "a", "w": 64, "h": 32, "dxgi": 95, "levels": 7 }] });
        let tx = textures(&v);
        assert_eq!((kind(&v), tx.len(), tx[0].w, tx[0].dxgi, tx[0].levels), (Kind::Textures, 1, 64, 95, 7));
        assert_eq!([kind(&serde_json::json!({ "kind": "xml" })), kind(&serde_json::json!({ "kind": "table" })), kind(&serde_json::json!({}))], [Kind::Xml, Kind::Table, Kind::Binary]);
        assert_eq!(replace_as(Kind::Table, "x.JSON", false), ".json");
        assert_eq!(replace_as(Kind::Xml, "x.pso.xml", false), ".xml");
        assert_eq!(replace_as(Kind::Audio, "song.wav", true), ".wav");
        assert_eq!(replace_as(Kind::Audio, "song.wav", false), "");
        assert_eq!(replace_as(Kind::Xml, "x.ymt", false), "");
    }

    #[test]
    fn hex_lines_give_offsets_bytes_and_ascii_and_cut_at_64_kb() {
        let h = hex_lines(b"PSIN\x00\x01abcdefghijklmnop", "more");
        let l: Vec<&str> = h.lines().collect();
        assert_eq!(l[0], "00000000  50 53 49 4e 00 01 61 62 63 64 65 66 67 68 69 6a   PSIN..abcdefghij");
        assert_eq!(l[1], format!("00000010  6b 6c 6d 6e 6f 70{}  klmnop", " ".repeat(31)));
        let big = hex_lines(&vec![0u8; 65536 + 2048], "more");
        assert_eq!((big.lines().count(), big.lines().last().unwrap()), (4097, "… 2.0 KB more"));
        assert_eq!(cut("héllo".into(), 2), "h\n…");
    }

    #[test]
    fn a_png_is_read_and_made_smaller() {
        let (w, h) = (4u32, 2u32);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| [i as u8 * 10, 0, 0, 255]).collect();
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&rgba).unwrap();
        }
        let full = picture(&png_bytes, 256).unwrap();
        assert_eq!((full.resolution(), full.pixels()[5].r()), ([4, 2], 50));
        let half = picture(&png_bytes, 2).unwrap();
        assert_eq!((half.resolution(), half.pixels()[1].r()), ([2, 1], 20));
        assert!(picture(b"not a png", 2).is_err());
    }
}
