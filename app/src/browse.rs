//! Browse: the package as a tree (archives are folders) and the chosen entry, as the old window's left list and
//! entry view: its details, a preview of its kind (textures, a text table or XML to edit, a model, text, hex),
//! the output of a plugin that takes it, the entries that use it, and Extract, Replace… and Export glTF.
//! Everything but the tree's folders is read on a worker thread, so the window never waits on the backend.

use crate::backend::{enc, Api, Backend};
use crate::model::ModelView;
use crate::search::{Click, Goto, Search};
use crate::Texts;
use eframe::egui;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

/// BC6H and the float formats hold more than 0 to 1: their pictures are drawn at an exposure (/api/tex &ev=).
const HDR: [u64; 6] = [95, 96, 10, 34, 41, 54];
/// shortcut: egui lays out the whole text it edits, so a longer XML is shown cut, to Extract and Replace…;
/// raise it if egui gets a text editor that lays out only what shows.
const EDIT_MAX: usize = 1 << 20;
/// A text, hex or plugin output longer than this is shown cut.
const SHOW_MAX: usize = 1 << 20;
pub(crate) const WARN: egui::Color32 = egui::Color32::from_rgb(0xf0, 0xb4, 0x29);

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
pub(crate) enum Kind {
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
    /// a store's texture: its hash, 16 hex digits
    hash: String,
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
    /// its texts are the staged edit's
    mine: bool,
}

impl Table {
    /// The table as Stage edits sends it.
    fn json(&self) -> Vec<u8> {
        let all: serde_json::Map<String, Value> = self.rows.iter().map(|(k, v, _)| (k.clone(), v.as_str().into())).collect();
        serde_json::to_vec_pretty(&all).unwrap_or_default()
    }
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
    /// what the textures are filtered by, as it is typed
    only: String,
    /// texture -> the exposure asked for and its picture, once read
    images: HashMap<usize, (f32, Option<Result<egui::TextureHandle, String>>)>,
    /// how many times all of `images` was dropped to be read again: a picture asked for before the last time is an old one
    redrawn: usize,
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
    /// its staged file was replaced or removed after its text was typed
    changed: bool,
}

/// A file that is dragged over the window or was just dropped on it, and where the pointer is, when that is known.
struct Drag {
    at: Option<egui::Pos2>,
    file: Option<PathBuf>,
}

impl Drag {
    fn new(ctx: &egui::Context, pointer: fn(&egui::Context) -> Option<egui::Pos2>) -> Drag {
        // (a .zip is a mod, wherever it is dropped)
        let (over, file) = ctx.input(|i| (i.raw.hovered_files.iter().any(|f| f.path.as_ref().is_some_and(|p| !crate::changes::is_zip(p))), i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| p.is_file())));
        if over {
            // no pointer events come in meanwhile: the mark moves with the next frame
            ctx.request_repaint();
        }
        Drag { at: (over || file.is_some()).then(|| pointer(ctx)).flatten(), file }
    }

    /// Marks the card at `rect` when the pointer is on it. The file, when it was dropped there.
    fn on(&mut self, ui: &egui::Ui, rect: egui::Rect) -> Option<PathBuf> {
        if !self.at.is_some_and(|p| rect.intersect(ui.clip_rect()).contains(p)) {
            return None;
        }
        ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(2.0, WARN), egui::StrokeKind::Inside);
        self.file.take()
    }
}

/// Where the pointer is in the window while a file is dragged: the window library gives no place then, and Windows does.
#[cfg(windows)]
pub(crate) fn pointer(ctx: &egui::Context) -> Option<egui::Pos2> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetCursorPos(p: *mut Point) -> i32;
    }
    let window = ctx.input(|i| i.viewport().inner_rect)?;
    let mut p = Point { x: 0, y: 0 };
    // SAFETY: it only writes the point
    (unsafe { GetCursorPos(&mut p) } != 0).then(|| in_window((p.x, p.y), ctx.pixels_per_point(), window))
}

/// Not known: a file dropped on a card replaces the whole entry, and the card's Replace… replaces the one.
#[cfg(not(windows))]
pub(crate) fn pointer(_: &egui::Context) -> Option<egui::Pos2> {
    None
}

/// The place in the window (in points) of a pixel of the screen, `window` being where it is on the screen (in points).
#[cfg(any(windows, test))]
fn in_window(px: (i32, i32), scale: f32, window: egui::Rect) -> egui::Pos2 {
    egui::pos2(px.0 as f32 / scale - window.min.x, px.1 as f32 / scale - window.min.y)
}

/// The `as` of a file for the texture `file`: a DDS is taken as it is (the texture's own size and format), a PNG is encoded.
fn texture_as(file: &str, f: &Path) -> String {
    format!("/{file}.{}", if f.extension().is_some_and(|x| x.eq_ignore_ascii_case("dds")) { "dds" } else { "png" })
}

/// What a worker thread sends back.
enum Got {
    Entry { info: Result<Value, String>, staged: Result<Vec<String>, String>, text: Option<Result<String, String>>, mine: Option<Result<String, String>> },
    /// the staged list after a stage and the bytes that were sent, what was staged (`<entry><as>`), and the entry when a file replaced it
    Staged(Result<(Vec<String>, Vec<u8>), String>, String, Option<String>),
    Saved(Result<String, String>),
    /// a texture, the exposure it was asked for at, the entry's `redrawn` then, and its picture
    Tex(usize, f32, usize, Result<egui::ColorImage, String>),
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
    ReplaceSound(String),
    /// a file for one texture or sound
    File(String, PathBuf),
    Stage(String, Vec<u8>),
}

pub struct BrowseView {
    /// folder path -> its items, once read
    folders: HashMap<String, Result<Vec<Item>, String>>,
    open: HashSet<String>,
    entry: Option<Entry>,
    /// entries with typed text that isn't staged, by path, from when another entry was chosen
    kept: HashMap<String, Entry>,
    /// the box above the tree
    search: Search,
    /// the staged files (`<entry path><as>`, without the leading /)
    pub staged: Vec<String>,
    model: ModelView,
    note: Option<Result<String, String>>,
    tx: Sender<(u64, Got)>,
    rx: Receiver<(u64, Got)>,
    /// counts the entries chosen: a reply for an earlier one is dropped
    gen: u64,
    pub busy: usize,
    /// where the pointer is while a file is dragged (a test has its own)
    pub pointer: fn(&egui::Context) -> Option<egui::Pos2>,
}

impl Default for BrowseView {
    fn default() -> Self {
        let (tx, rx) = channel();
        BrowseView { folders: HashMap::new(), open: HashSet::new(), entry: None, kept: HashMap::new(), search: Search::default(), staged: Vec::new(), model: ModelView::default(), note: None, tx, rx, gen: 0, busy: 0, pointer }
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
pub(crate) fn strings(v: &Value) -> Vec<String> {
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
pub(crate) fn kind_name(k: Kind) -> &'static str {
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
    info["textures"].as_array().into_iter().flatten().map(|t| Tex { i: n(t, "i") as usize, name: s(t, "name"), file: s(t, "file"), hash: s(t, "hash").to_lowercase(), w: n(t, "w"), h: n(t, "h"), dxgi: n(t, "dxgi"), levels: n(t, "levels") }).collect()
}

/// The row of `rows` that is label `k` already, by its name, its hash or in other letter case.
fn same_label<'a>(rows: &'a [(String, String, bool)], k: &str) -> Option<&'a str> {
    rows.iter().find(|r| label_hash(&r.0) == label_hash(k)).map(|r| r.0.as_str())
}

/// A text label's key, as vicerpf's texttable::from_json reads it: 0x and 8 hex digits, or the name's joaat hash.
fn label_hash(k: &str) -> u32 {
    if let Some(h) = k.strip_prefix("0x").filter(|h| h.len() == 8).and_then(|h| u32::from_str_radix(h, 16).ok()) {
        return h;
    }
    let mut h = 0u32;
    for b in k.bytes() {
        h = h.wrapping_add(b.to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// A table's rows from the game's texts and the staged edit's, `mine`. Its labels may be spelled another way (a name, a
/// letter case, or 0x and the hash), and those the table does not have come first.
fn table(game: &str, mine: Option<&str>) -> Result<Table, String> {
    let read = |s: &str| -> Result<Vec<(String, String)>, String> {
        let m: serde_json::Map<String, Value> = serde_json::from_str(s).map_err(|e| e.to_string())?;
        m.into_iter().map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())).ok_or(format!("{k}: not a string"))).collect()
    };
    let mut rows: Vec<_> = read(game)?.into_iter().map(|(k, v)| (k, v, false)).collect();
    let mut new = Vec::new();
    if let Some(mine) = mine {
        let at: HashMap<u32, usize> = rows.iter().enumerate().map(|(i, r)| (label_hash(&r.0), i)).collect();
        for (k, v) in read(mine).map_err(|e| format!("your staged edit: {e}"))? {
            match at.get(&label_hash(&k)) {
                Some(&i) if rows[i].1 == v => {}
                Some(&i) => (rows[i].1, rows[i].2) = (v, true),
                None => new.push((k, v, true)),
            }
        }
    }
    new.append(&mut rows);
    Ok(Table { rows: new, mine: mine.is_some(), ..Default::default() })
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

impl Entry {
    /// Text was typed into it and not staged.
    fn typed(&self) -> bool {
        self.xml.as_ref().is_some_and(|x| x.dirty) || self.table.as_ref().is_some_and(|x| x.dirty)
    }
}

/// Whether the staged file `f` is `e`'s own: the entry, its text or something inside it.
fn of(e: &Entry, f: &str) -> bool {
    f.strip_prefix(e.path.trim_start_matches('/')).is_some_and(|r| r.is_empty() || r == ".xml" || r == ".json" || r.starts_with('/'))
}

/// The textures (their places in `texs`) with `only` in their name, or in their hash with or without 0x. All of them when it is empty.
fn chosen(texs: &[Tex], only: &str) -> Vec<usize> {
    let q = only.trim().to_lowercase();
    let h = q.strip_prefix("0x").unwrap_or(&q);
    let has = |x: &Tex| x.name.to_lowercase().contains(&q) || x.file.to_lowercase().contains(&q) || (!h.is_empty() && x.hash.contains(h));
    texs.iter().enumerate().filter(|(_, x)| q.is_empty() || has(x)).map(|x| x.0).collect()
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

    /// The staged file `f` was removed (under Changes) and `list` is left: the open entry is read again, but text that was
    /// typed and not staged is kept.
    pub fn removed(&mut self, b: &Backend, f: &str, list: &[String]) {
        self.staged = list.to_vec();
        // whether it was a file of `e`
        let of = |e: &mut Entry| {
            match f.strip_prefix(e.path.trim_start_matches('/')) {
                Some(".xml") => e.xml.iter_mut().for_each(|x| x.mine = false),
                Some(".json") => e.table.iter_mut().for_each(|x| x.mine = false),
                Some(r) if r.is_empty() || r.starts_with('/') => {}
                _ => return false,
            }
            true
        };
        for e in self.kept.values_mut() {
            e.changed |= of(e);
        }
        if self.entry.as_mut().is_some_and(of) {
            self.read_again(b);
        }
    }

    /// The staged files of the open entry changed: it is read again. Text that was typed and not staged stays, and a line says so.
    fn read_again(&mut self, b: &Backend) {
        let Some(e) = &mut self.entry else { return };
        if e.typed() {
            e.changed = true;
            return;
        }
        let note = self.note.take();
        let (path, pane, only) = (e.path.clone(), e.pane, e.only.clone());
        self.select(b, path);
        self.note = note;
        let e = self.entry.as_mut().unwrap();
        (e.pane, e.only) = (pane, only);
    }

    /// Text was typed into an entry and not staged.
    pub fn typed(&self) -> bool {
        self.entry.iter().chain(self.kept.values()).any(Entry::typed)
    }

    /// Text was typed into the entry `path` and not staged.
    fn typed_in(&self, path: &str) -> bool {
        self.kept.contains_key(path) || self.entry.as_ref().is_some_and(|e| e.path == path && e.typed())
    }

    /// New names are in, and with them other paths: what was read with the old ones is read again.
    pub fn names_shown(&mut self) {
        let mut search = std::mem::take(&mut self.search);
        search.again();
        *self = BrowseView { search, ..Default::default() };
    }

    /// Shows the entry or folder another tab or a search hit asks for. Text that is typed into the entry and not staged stays.
    pub fn open(&mut self, b: &Backend, to: Goto) {
        if to.dir {
            return self.show_folder(&to.path);
        }
        if self.entry.as_ref().is_none_or(|e| e.path != to.path || !e.typed()) {
            self.select(b, to.path);
        }
        if let Some(e) = &mut self.entry {
            e.only = to.only;
        }
    }

    /// Nothing is on its way: no staged file and no saved one, also when another tab is shown.
    pub fn idle(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts) -> bool {
        self.replies(ctx, b, t);
        self.busy == 0
    }

    pub fn select(&mut self, b: &Backend, path: String) {
        // the tree opens down to it (an entry another tab asked for)
        for (i, _) in path.match_indices('/').skip(1) {
            self.open.insert(path[..i].to_string());
        }
        // chosen again, it is read again, but not over typed text, unless that was made from an older staged file
        if self.entry.as_ref().is_some_and(|e| e.path == path && e.typed() && !e.changed) {
            return;
        }
        self.gen += 1;
        self.note = None;
        // text typed into the one that was open is there again when it is chosen again
        if let Some(e) = self.entry.take().filter(|e| e.path != path && e.typed()) {
            self.kept.insert(e.path.clone(), e);
        }
        if let Some(mut e) = self.kept.remove(&path) {
            // (a pane's reply that was still to come is dropped with the generation)
            e.asked.clear();
            self.entry = Some(e);
            return;
        }
        self.entry = Some(Entry { path: path.clone(), ..Default::default() });
        self.go(b, move |api| {
            let info = api.json(&format!("/api/info?p={}", enc(&path)));
            let staged = api.json("/api/staged").map(|v| strings(&v));
            let k = info.as_ref().map_or(Kind::Binary, kind);
            let text = matches!(k, Kind::Xml | Kind::Table | Kind::Text).then(|| api.get(&format!("/api/text?p={}", enc(&path))).map(|d| String::from_utf8_lossy(&d).into_owned()));
            // a staged edit is shown again, to go on with it. One that does not read is an error, and so is a list that does not: an
            // editor of the game's text would replace the edit
            let mine = match k {
                Kind::Xml => Some(".xml"),
                Kind::Table => Some(".json"),
                _ => None,
            };
            let mine = mine.map(|x| format!("{}{x}", path.trim_start_matches('/'))).and_then(|f| match &staged {
                Ok(list) => list.contains(&f).then(|| api.get(&format!("/api/staged-file?f={}", enc(&f))).and_then(|d| String::from_utf8(d).map_err(|e| format!("{f}: {e}")))),
                Err(why) => Some(Err(why.clone())),
            });
            Got::Entry { info, staged, text, mine }
        });
    }

    fn got(&mut self, ctx: &egui::Context, t: &Texts, gen: u64, got: Got) {
        let e = self.entry.as_mut();
        match got {
            Got::Staged(Ok((list, sent)), what, again) => {
                self.note = Some(Ok(format!("{} {what}", t.t("Staged:"))));
                // (it may be one that is kept by now, as another entry was chosen meanwhile)
                let e = e.filter(|e| of(e, &what)).or_else(|| self.kept.values_mut().find(|e| of(e, &what)));
                if let Some((e, rest)) = e.and_then(|e| what.strip_prefix(e.path.trim_start_matches('/')).map(str::to_string).map(|r| (e, r))) {
                    // a replaced texture is drawn again from the staged file
                    e.images.clear();
                    e.redrawn += 1;
                    // the editor's own Stage edits: what was typed while it was on its way is not staged. A file that replaced the
                    // entry leaves typed text unstaged
                    if again.is_some() {
                        e.changed |= e.typed();
                    } else if list.contains(&what) {
                        match (rest.as_str(), &mut e.xml, &mut e.table) {
                            (".xml", Some(x), _) => (x.dirty, x.mine, e.changed) = (x.text.as_bytes() != sent, true, false),
                            (".json", _, Some(tb)) => (tb.dirty, tb.mine, e.changed) = (tb.json() != sent, true, false),
                            _ => {}
                        }
                    }
                }
                self.staged = list;
                self.kept.retain(|_, e| e.typed());
            }
            Got::Staged(Err(why), ..) => self.note = Some(Err(format!("{} {why}", t.t("Not staged:")))),
            Got::Saved(r) => self.note = Some(r.map(|f| format!("{} {f}", t.t("Saved:"))).map_err(|e| format!("{} {e}", t.t("Not saved:")))),
            _ if gen != self.gen => {}
            got => {
                let Some(e) = e else { return };
                match got {
                    Got::Entry { info, staged, text, mine } => {
                        if let Ok(list) = staged {
                            self.staged = list;
                        }
                        if let Ok(v) = &info {
                            (e.kind, e.store, e.texs) = (kind(v), v["what"] == "texture store", textures(v));
                        }
                        match (e.kind, text, mine) {
                            (_, _, Some(Err(why))) => e.text = Some(Err(why)),
                            (Kind::Table, Some(Ok(s)), mine) => match table(&s, mine.and_then(Result::ok).as_deref()) {
                                Ok(tb) => e.table = Some(tb),
                                Err(why) => e.text = Some(Err(why)),
                            },
                            (Kind::Xml, Some(Ok(s)), mine) if s.len() <= EDIT_MAX => {
                                let mine = mine.and_then(Result::ok);
                                e.xml = Some(Xml { mine: mine.is_some(), text: mine.unwrap_or_else(|| s.clone()), game: s, dirty: false });
                            }
                            (_, text, _) => e.text = text.map(|r| r.map(|s| cut(s, SHOW_MAX))),
                        }
                        e.info = Some(info);
                    }
                    Got::Tex(i, ev, n, r) => {
                        if let Some(slot) = e.images.get_mut(&i).filter(|s| s.0 == ev && n == e.redrawn) {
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
            Act::Tex(i, ev, url) => {
                let n = e.redrawn;
                self.go(b, move |api| Got::Tex(i, ev, n, api.get(&url).and_then(|d| picture(&d, 256))))
            }
            Act::Save(url, name) => {
                let Some(to) = rfd::FileDialog::new().set_file_name(&name).save_file() else { return };
                self.go(b, move |api| Got::Saved(api.get(&url).and_then(|d| crate::put(&to, &d).map_err(|e| e.to_string())).map(|_| to.display().to_string())));
            }
            Act::Replace => {
                let Some(f) = rfd::FileDialog::new().pick_file() else { return };
                let one = e.info.as_ref().and_then(|i| i.as_ref().ok()).and_then(|i| i["streams"].as_array()).is_some_and(|s| s.len() == 1);
                let as_ = replace_as(e.kind, &f.file_name().unwrap_or_default().to_string_lossy(), one);
                self.stage(b, as_, true, move || std::fs::read(&f));
            }
            Act::ReplaceTex(file) => {
                let Some(f) = rfd::FileDialog::new().pick_file() else { return };
                self.stage(b, texture_as(&file, &f), false, move || std::fs::read(&f));
            }
            Act::ReplaceSound(as_) => {
                let Some(f) = crate::sound::pick(&as_) else { return };
                self.stage(b, as_, false, move || std::fs::read(&f));
            }
            Act::File(as_, f) => self.stage(b, as_, false, move || std::fs::read(&f)),
            Act::Stage(as_, body) => self.stage(b, as_, false, move || Ok(body)),
        }
    }

    /// POST the body `read` gives to /api/stage as `as_` of the chosen entry. `reload`: its view does not have it yet.
    fn stage(&mut self, b: &Backend, as_: String, reload: bool, read: impl FnOnce() -> std::io::Result<Vec<u8>> + Send + 'static) {
        let Some(e) = &self.entry else { return };
        let p = e.path.clone();
        let what = format!("{}{as_}", p.trim_start_matches('/'));
        let again = reload.then(|| p.clone());
        self.go(b, move |api| Got::Staged(read().map_err(|e| e.to_string()).and_then(|d| api.post(&format!("/api/stage?p={}&as={}", enc(&p), enc(&as_)), &d).map(|v| (strings(&v), d))), what, again));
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
            } else {
                let typed = self.typed_in(&p);
                let chosen = self.entry.as_ref().is_some_and(|e| e.path == p);
                let mut r = ui.selectable_label(chosen, format!("{}{}  {}", it.name, if typed { " *" } else { "" }, size(it.size)));
                if typed {
                    r = r.on_hover_text(t.t("Your typed text is not staged yet."));
                }
                // (the second click of a double click does not choose it again)
                if r.clicked() && !(chosen && (r.double_clicked() || r.triple_clicked())) {
                    self.select(b, p);
                }
            }
        }
    }

    /// Takes in what the worker threads have sent.
    fn replies(&mut self, ctx: &egui::Context, b: &Backend, t: &Texts) {
        while let Ok((gen, got)) = self.rx.try_recv() {
            self.busy -= 1;
            // the open entry's file was replaced: what is shown of it is read again
            let again = matches!((&got, &self.entry), (Got::Staged(Ok(_), _, Some(p)), Some(e)) if e.path == *p);
            self.got(ctx, t, gen, got);
            if again {
                self.read_again(b);
            }
        }
    }

    /// Whether the text search's index is to be built.
    pub fn ui(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts) -> bool {
        self.replies(ui.ctx(), b, t);
        if self.busy > 0 {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        let (mut click, mut build) = (None, false);
        egui::Panel::left("tree").resizable(true).default_size(420.0).show(ui, |ui| {
            self.search.field(ui, b, t, true);
            // (the tree has an id of its own: it stays where it was scrolled to while hits are shown)
            if self.search.is_empty() {
                egui::ScrollArea::vertical().id_salt("tree").auto_shrink(false).show(ui, |ui| self.tree(ui, b, t, "/"));
            } else {
                click = self.search.hits(ui, t, f32::INFINITY);
            }
        });
        match click {
            Some(Click::Open(to)) => self.open(b, to),
            Some(Click::BuildIndex) => build = true,
            None => {}
        }
        let mut acts = Vec::new();
        let mut drag = Drag::new(ui.ctx(), self.pointer);
        egui::CentralPanel::default().show(ui, |ui| self.view(ui, b, t, &mut acts, &mut drag));
        // a file dropped on no card replaces the chosen entry, as Replace… does
        if let (Some(f), Some(e)) = (drag.file, &self.entry) {
            let one = e.info.as_ref().and_then(|i| i.as_ref().ok()).and_then(|i| i["streams"].as_array()).is_some_and(|s| s.len() == 1);
            let as_ = replace_as(e.kind, &f.file_name().unwrap_or_default().to_string_lossy(), one);
            self.stage(b, as_, true, move || std::fs::read(&f));
        }
        for a in acts {
            self.act(b, t, a);
        }
        build
    }

    /// Shows the folder `path` open in the tree, which an empty box shows.
    fn show_folder(&mut self, path: &str) {
        self.search = Search::default();
        for (i, _) in path.match_indices('/').skip(1).chain([(path.len(), "")]) {
            self.open.insert(path[..i].to_string());
        }
    }

    fn view(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts, acts: &mut Vec<Act>, drag: &mut Drag) {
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
                Kind::Xml => Some((t.t("Extract as XML"), "/api/text", "xml")),
                Kind::Table => Some((t.t("Extract as JSON"), "/api/text", "json")),
                Kind::Model => Some((t.t("Export glTF"), "/api/glb", "glb")),
                _ => None,
            };
            if let Some((label, api, ext)) = extra {
                if ui.button(label).clicked() {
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
        if e.changed && e.typed() {
            ui.colored_label(WARN, t.t("The staged file changed. Your typed text is still here, but staging it puts back the version it was made from. Choose the entry again to start from the new one."));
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
                Kind::Textures => textures_pane(ui, e, &self.staged, t, acts, drag),
                Kind::Table if e.table.is_some() => table_pane(ui, e.table.as_mut().unwrap(), t, acts),
                Kind::Xml if e.xml.is_some() => xml_pane(ui, e.xml.as_mut().unwrap(), t, acts),
                Kind::Model => self.model.ui(ui, b, t, &path),
                Kind::Audio => sounds_pane(ui, &path, info, &self.staged, t, acts, drag),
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

/// A sound pack: a line for each sound, with the button that saves it and Replace…. They play in the Sound tab.
fn sounds_pane(ui: &mut egui::Ui, path: &str, info: &Value, staged: &[String], t: &Texts, acts: &mut Vec<Act>, drag: &mut Drag) {
    ui.label(t.t("Open it in the Sound tab."));
    let sounds = info["streams"].as_array().map_or(&[][..], Vec::as_slice);
    let h = 24.0;
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, h, sounds.len(), |ui, rows| {
        for s in &sounds[rows] {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
            let row = egui::UiBuilder::new().id_salt(s["i"].as_u64()).max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center));
            match ui.scope_builder(row, |ui| crate::sound::line(ui, path, s, staged, t)).inner {
                Some(crate::sound::Ask::Save(url, name)) => acts.push(Act::Save(url, name)),
                Some(crate::sound::Ask::Replace(as_)) => acts.push(Act::ReplaceSound(as_)),
                None => {}
            }
            if let Some(as_) = crate::sound::staged_as(s) {
                acts.extend(drag.on(ui, rect).map(|f| Act::File(as_, f)));
            }
        }
    });
}

/// A texture dictionary or store: a grid of its pictures (only the rows in view are read), each with PNG and Replace….
fn textures_pane(ui: &mut egui::Ui, e: &mut Entry, staged: &[String], t: &Texts, acts: &mut Vec<Act>, drag: &mut Drag) {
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
    // (picked before the rows are counted: only the rows in view are drawn)
    let show = chosen(&e.texs, &e.only);
    if e.texs.len() > 1 {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut e.only).id_salt("only").hint_text(if e.store { t.t("Filter by name or hash…") } else { t.t("Filter by name…") }));
            if !e.only.trim().is_empty() {
                ui.label(t.t("{n} of {m} textures").replace("{n}", &show.len().to_string()).replace("{m}", &e.texs.len().to_string()));
            }
        });
    }
    let (w, h) = (212.0, 280.0);
    let per = ((ui.available_width() / w).floor() as usize).max(1);
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, h, show.len().div_ceil(per), |ui, rows| {
        for row in rows {
            ui.horizontal(|ui| {
                for x in show.iter().skip(row * per).take(per).map(|&n| &e.texs[n]) {
                    let ev = if hdr(x) { e.ev_shown } else { 0.0 };
                    let slot = e.images.entry(x.i).or_insert((f32::NAN, None));
                    if slot.0 != ev {
                        // the card shows the staged replacement; its PNG button saves the game's own
                        let url = format!("/api/tex{q}&i={}{}{}", x.i, if rep(x) { "&staged=1" } else { "" }, if hdr(x) { format!("&ev={ev}") } else { String::new() });
                        slot.0 = ev;
                        acts.push(Act::Tex(x.i, ev, url));
                    }
                    let card = ui.allocate_ui(egui::vec2(w - 8.0, h), |ui| {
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
                            let mips = if x.levels > 1 { "mips" } else { "mip" };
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
                    acts.extend(drag.on(ui, card.response.rect).map(|f| Act::File(texture_as(&x.file, &f), f)));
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
            acts.push(Act::Stage(".json".into(), tb.json()));
        }
        if tb.mine {
            ui.colored_label(WARN, t.t("Showing your staged edit."));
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
        if let Some(was) = same_label(&tb.rows, &k) {
            tb.why = Some(t.t("{label} is in this table already: filter for it and edit its text.").replace("{label}", was));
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
    let id = ui.scope_id().with("xml");
    if ui.memory(|m| m.has_focus(id)) {
        // Tab is two spaces, as the XML has them: the field itself puts in a tab character
        ui.input_mut(|i| i.events.iter_mut().filter(|e| matches!(e, egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers, .. } if modifiers.is_none())).for_each(|e| *e = egui::Event::Text("  ".into())));
    }
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        if ui.add(egui::TextEdit::multiline(&mut x.text).id(id).code_editor().desired_width(f32::INFINITY)).changed() {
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
pub(crate) mod tests {
    use super::*;

    /// A server for the view: the replies by address (status, body), changed as a test goes on.
    pub(crate) type Replies = std::sync::Arc<std::sync::Mutex<HashMap<String, (u16, String)>>>;

    pub(crate) fn server(replies: &[(&str, u16, &str)]) -> (Backend, Replies) {
        use std::io::{BufRead, BufReader, Read, Write};
        let all: Replies = Default::default();
        all.lock().unwrap().extend(replies.iter().map(|(p, s, b)| (p.to_string(), (*s, b.to_string()))));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let b = Backend::at(format!("http://{}", l.local_addr().unwrap()));
        let shown = all.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = BufReader::new(c.unwrap());
                let (mut first, mut len) = (String::new(), 0);
                c.read_line(&mut first).unwrap();
                loop {
                    let mut h = String::new();
                    if c.read_line(&mut h).unwrap() < 3 {
                        break;
                    }
                    if let Some(n) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                }
                c.read_exact(&mut vec![0; len]).unwrap();
                let path = first.split(' ').nth(1).unwrap().rsplit_once("t=").unwrap().0.trim_end_matches(['?', '&']).to_string();
                let (status, body) = shown.lock().unwrap().get(&path).cloned().unwrap_or((404, format!("no {path}")));
                shown.lock().unwrap().insert(format!("asked {path}"), (0, String::new()));
                write!(c.get_mut(), "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (b, all)
    }

    /// Takes in replies until every worker is done.
    fn settle(v: &mut BrowseView, b: &Backend) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while v.busy > 0 {
            assert!(std::time::Instant::now() < end, "no reply");
            v.replies(&egui::Context::default(), b, &Texts::default());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    const XML: &str = r#"{"kind":"xml"}"#;
    const TABLE: &str = r#"{"kind":"table"}"#;

    /// A label is in the table already when its hash is there, by whatever spelling: staging the same label twice is refused.
    #[test]
    fn a_label_that_is_there_in_another_spelling_is_found() {
        let rows = [("0xD008E24D".to_string(), String::new(), false), ("cash".to_string(), String::new(), false)];
        assert_eq!(same_label(&rows, "MY_LABEL"), Some("0xD008E24D"));
        assert_eq!(same_label(&rows, "0xd008e24d"), Some("0xD008E24D"));
        assert_eq!(same_label(&rows, "CASH"), Some("cash"));
        assert_eq!(same_label(&rows, "CASH_2"), None);
    }

    /// The XML editor kept the old text after Replace…, and its next Stage edits put that over the new file.
    #[test]
    fn an_open_editor_is_read_again_after_its_file_is_replaced() {
        let (b, all) = server(&[("/api/info?p=/a.ymt", 200, XML), ("/api/staged", 200, "[]"), ("/api/text?p=/a.ymt", 200, "<old/>"), ("/api/stage?p=/a.ymt&as=", 200, r#"["a.ymt"]"#)]);
        let mut v = BrowseView::default();
        v.select(&b, "/a.ymt".into());
        settle(&mut v, &b);
        assert_eq!(v.entry.as_ref().unwrap().xml.as_ref().unwrap().text, "<old/>");
        all.lock().unwrap().insert("/api/text?p=/a.ymt".into(), (200, "<new/>".into()));
        all.lock().unwrap().insert("/api/staged".into(), (200, r#"["a.ymt"]"#.into()));
        v.stage(&b, String::new(), true, || Ok(b"new".to_vec()));
        settle(&mut v, &b);
        let x = v.entry.as_ref().unwrap().xml.as_ref().unwrap();
        assert_eq!((x.text.as_str(), x.mine, x.dirty), ("<new/>", false, false));
        assert_eq!((v.note.clone(), v.staged.clone()), (Some(Ok("Staged: a.ymt".into())), vec!["a.ymt".to_string()]));
    }

    /// Dropping a file on the open entry, or removing its staged file under Changes, keeps text that is typed and not staged.
    #[test]
    fn typed_text_stays_when_the_staged_file_changes() {
        let (b, all) = server(&[
            ("/api/info?p=/a.ymt", 200, XML), ("/api/staged", 200, r#"["a.ymt.xml"]"#), ("/api/text?p=/a.ymt", 200, "<old/>"), ("/api/staged-file?f=a.ymt.xml", 200, "<mine/>"),
            ("/api/stage?p=/a.ymt&as=.xml", 200, r#"["a.ymt.xml"]"#),
        ]);
        let mut v = BrowseView::default();
        let xml = |v: &BrowseView| v.entry.as_ref().unwrap().xml.as_ref().map(|x| (x.text.clone(), x.mine, x.dirty)).unwrap();
        v.select(&b, "/a.ymt".into());
        settle(&mut v, &b);
        assert_eq!(xml(&v), ("<mine/>".into(), true, false));
        // nothing typed: a dropped .xml is shown
        all.lock().unwrap().insert("/api/staged-file?f=a.ymt.xml".into(), (200, "<dropped/>".into()));
        v.stage(&b, ".xml".into(), true, || Ok(b"<dropped/>".to_vec()));
        settle(&mut v, &b);
        assert_eq!(xml(&v), ("<dropped/>".into(), true, false));
        // typed text stays, still to be staged, and the note says so
        let type_it = |v: &mut BrowseView| {
            let x = v.entry.as_mut().unwrap().xml.as_mut().unwrap();
            (x.text, x.dirty) = ("<typed/>".into(), true);
            assert!(v.typed());
        };
        type_it(&mut v);
        v.stage(&b, ".xml".into(), true, || Ok(b"<dropped/>".to_vec()));
        settle(&mut v, &b);
        assert_eq!(xml(&v), ("<typed/>".into(), true, true));
        assert_eq!((v.note.clone(), v.entry.as_ref().unwrap().changed), (Some(Ok("Staged: a.ymt.xml".into())), true));
        // the editor's own Stage edits
        v.stage(&b, ".xml".into(), false, || Ok(b"<typed/>".to_vec()));
        settle(&mut v, &b);
        assert_eq!((xml(&v), v.entry.as_ref().unwrap().changed), (("<typed/>".into(), true, false), false));

        // removed under Changes: an entry beside it does not matter, typed text stays, and without any the game's text is back
        all.lock().unwrap().insert("/api/staged".into(), (200, "[]".into()));
        v.removed(&b, "a.ymt2.xml", &[]);
        settle(&mut v, &b);
        assert_eq!(xml(&v), ("<typed/>".into(), true, false));
        type_it(&mut v);
        v.removed(&b, "a.ymt.xml", &[]);
        settle(&mut v, &b);
        assert_eq!((xml(&v), v.entry.as_ref().unwrap().changed), (("<typed/>".into(), false, true), true));
        v.entry.as_mut().unwrap().xml.as_mut().unwrap().dirty = false;
        v.removed(&b, "a.ymt.xml", &[]);
        settle(&mut v, &b);
        assert_eq!(xml(&v), ("<old/>".into(), false, false));
    }

    /// A staged edit that does not read is an error, not the game's own text: staging that would undo the edit.
    #[test]
    fn a_staged_edit_that_does_not_read_is_an_error() {
        let why = "reading W, your staged edit of this file";
        for (kind, x, text, status, reply, want) in [
            (XML, "xml", "<a/>", 400, why, why),
            (TABLE, "json", r#"{"0x00000001":"a"}"#, 400, why, why),
            (TABLE, "json", r#"{"0x00000001":"a"}"#, 200, "{", "your staged edit: "),
        ] {
            let list = format!(r#"["a.{x}"]"#);
            let (b, _) = server(&[("/api/info?p=/a", 200, kind), ("/api/staged", 200, &list), ("/api/text?p=/a", 200, text), (&format!("/api/staged-file?f=a.{x}"), status, reply)]);
            let mut v = BrowseView::default();
            v.select(&b, "/a".into());
            settle(&mut v, &b);
            let e = v.entry.as_ref().unwrap();
            assert!(e.xml.is_none() && e.table.is_none(), "{x}: an editor is shown");
            assert!(matches!(&e.text, Some(Err(w)) if w.starts_with(want)), "{:?}", e.text);
        }
    }

    /// A list of the staged files that does not come is not taken for an empty one.
    #[test]
    fn a_list_of_staged_files_that_does_not_read_is_an_error() {
        let why = "reading W";
        for (kind, text) in [(XML, "<a/>"), (TABLE, r#"{"0x00000001":"a"}"#)] {
            let (b, _) = server(&[("/api/info?p=/a", 200, kind), ("/api/staged", 400, why), ("/api/text?p=/a", 200, text)]);
            let mut v = BrowseView::default();
            v.select(&b, "/a".into());
            settle(&mut v, &b);
            let e = v.entry.as_ref().unwrap();
            assert!(e.xml.is_none() && e.table.is_none(), "{kind}: an editor is shown");
            assert!(matches!(&e.text, Some(Err(w)) if w.starts_with(why)), "{:?}", e.text);
        }
    }

    /// The table view goes on with the staged edit, however its labels are spelled.
    #[test]
    fn a_table_starts_from_its_staged_edit() {
        let (game, mine) = (r#"{"0x00000001":"one","0x74D6FEC5":"Shirt"}"#, r#"{"0x00000001":"one","MY_NEW":"New","Shirt":"Hat"}"#);
        let (b, _) = server(&[("/api/info?p=/a", 200, TABLE), ("/api/staged", 200, r#"["a.json"]"#), ("/api/text?p=/a", 200, game), ("/api/staged-file?f=a.json", 200, mine)]);
        let mut v = BrowseView::default();
        v.select(&b, "/a".into());
        settle(&mut v, &b);
        let tb = v.entry.as_ref().unwrap().table.as_ref().unwrap();
        let rows: Vec<_> = tb.rows.iter().map(|(k, t, e)| (k.as_str(), t.as_str(), *e)).collect();
        assert_eq!(rows, [("MY_NEW", "New", true), ("0x00000001", "one", false), ("0x74D6FEC5", "Hat", true)]);
        assert!(!tb.dirty && tb.mine);
    }

    fn texts_of(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match s {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts_of(s, out)),
            _ => {}
        }
    }

    /// Browse drawn without a window.
    struct Page {
        v: BrowseView,
        b: Backend,
        ctx: egui::Context,
        /// the index was asked for
        build: bool,
        /// the files over the window and the ones dropped on it, for one frame
        over: Vec<egui::HoveredFile>,
        dropped: Vec<PathBuf>,
        /// how many cards were marked in the last frame
        marked: usize,
    }

    impl Page {
        fn new(b: Backend) -> Page {
            Page { v: BrowseView::default(), b, ctx: egui::Context::default(), build: false, over: vec![], dropped: vec![], marked: 0 }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
            let dropped_files = self.dropped.drain(..).map(|p| std::sync::Arc::new(crate::tests::File(p)) as _).collect();
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), events, hovered_files: std::mem::take(&mut self.over), dropped_files, ..Default::default() };
            let (v, b, build) = (&mut self.v, &self.b, &mut self.build);
            let mut o = self.ctx.run_ui(raw, |ui| {
                v.replies(&ui.ctx().clone(), b, &Texts::default());
                *build |= v.ui(ui, b, &Texts::default());
            });
            o.textures_delta.clear(); // nothing draws them here
            self.marked = o.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.color == WARN && r.stroke.width == 2.0)).count();
            let mut now = Vec::new();
            o.shapes.iter().for_each(|s| texts_of(&s.shape, &mut now));
            now
        }

        fn texts(&mut self) -> Vec<String> {
            self.frame(vec![]).into_iter().map(|x| x.0).collect()
        }

        /// Draws until `text` is shown (or, with `not`, is gone): what is shown then.
        fn until(&mut self, text: &str, not: bool) -> Vec<String> {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                let now = self.texts();
                if now.iter().any(|t| t == text) != not {
                    return now;
                }
                assert!(std::time::Instant::now() < end, "{text:?} (gone: {not}): {now:?}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }

        fn shows(&mut self, text: &str) -> Vec<String> {
            self.until(text, false)
        }

        fn click(&mut self, label: &str) {
            self.shows(label);
            let at = self.frame(vec![]).iter().find(|(t, _)| t == label).unwrap().1.center();
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(vec![egui::Event::PointerMoved(at)]);
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            self.frame(vec![egui::Event::PointerGone]);
        }

        fn write(&mut self, s: &str) {
            self.frame(vec![egui::Event::Text(s.into())]);
        }

        fn key(&mut self, key: egui::Key) {
            for pressed in [true, false] {
                self.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
            }
        }
    }

    const BOX: &str = "Search entries, or a texture's hash";
    const STORE: &str = r#"{"kind":"textures","what":"texture store","textures":[
        {"i":0,"name":"door","file":"door","hash":"00000000000000aa","w":4,"h":4,"dxgi":95,"levels":1},
        {"i":1,"name":"wall","file":"wall","hash":"1234567890abcdef","w":4,"h":4,"dxgi":95,"levels":1},
        {"i":2,"name":"Door_lod","file":"Door_lod","hash":"00000000000000cc","w":4,"h":4,"dxgi":95,"levels":1}]}"#;
    const TREE: (&str, u16, &str) = ("/api/ls?p=/", 200, r#"[{"name":"data.rpf","dir":true,"n":1},{"name":"s.ttpf","dir":false,"size":1024},{"name":"a.ymt","dir":false,"size":1024},{"name":"b.ymt","dir":false,"size":1024}]"#);

    /// The box above the tree finds as you type, and an empty box shows the tree again. A folder that was found opens in the tree.
    #[test]
    fn the_box_above_the_tree_finds_entries_and_empty_it_shows_the_tree() {
        let (b, _) = server(&[TREE, ("/api/find?q=x", 200, r#"[{"path":"/data.rpf/sub/x.ymt","dir":false},{"path":"/data.rpf/sub","dir":true}]"#), ("/api/find?q=xq", 200, "[]"),
            ("/api/ls?p=/data.rpf", 200, r#"[{"name":"sub","dir":true,"n":1}]"#), ("/api/ls?p=/data.rpf/sub", 200, r#"[{"name":"x.ymt","dir":false,"size":1024}]"#),
            ("/api/info?p=/data.rpf/sub/x.ymt", 200, XML), ("/api/staged", 200, "[]"), ("/api/text?p=/data.rpf/sub/x.ymt", 200, "<x/>")]);
        let mut w = Page::new(b);
        w.shows("a.ymt  1.0 KB");
        w.click(BOX);
        w.write("x");
        // (no Enter and no button)
        let now = w.shows("data.rpf/sub/x.ymt");
        assert!(!now.iter().any(|t| t == "a.ymt  1.0 KB"), "the tree is still shown: {now:?}");
        w.click("data.rpf/sub/x.ymt");
        w.until("Choose an entry on the left.", true);
        assert_eq!(w.v.entry.as_ref().unwrap().path, "/data.rpf/sub/x.ymt");
        // hits stay while entries are chosen from them
        w.click("x");
        w.write("q");
        let now = w.shows("Nothing found");
        assert!(!now.iter().any(|t| t == "data.rpf/sub/x.ymt"), "{now:?}");
        w.key(egui::Key::Backspace);
        w.shows("data.rpf/sub/x.ymt");
        w.key(egui::Key::Backspace);
        w.shows("a.ymt  1.0 KB");
        w.click(BOX);
        w.write("x");
        w.click("data.rpf/sub/");
        w.shows("a.ymt  1.0 KB");
        assert!(["/data.rpf", "/data.rpf/sub"].iter().all(|p| w.v.open.contains(*p)), "{:?}", w.v.open);
        assert!(w.v.search.is_empty());
        // and so does one that was found under Tools
        w.v.open.clear();
        w.v.open(&w.b, Goto { path: "/data.rpf/sub".into(), dir: true, ..Default::default() });
        w.shows("x.ymt  1.0 KB");
        assert_eq!(w.v.entry.as_ref().unwrap().path, "/data.rpf/sub/x.ymt");
    }

    /// Without an index the text search says why and offers to build it, and it finds by itself once there is one.
    #[test]
    fn a_text_search_without_an_index_offers_to_build_it_and_goes_on_by_itself() {
        let (b, all) = server(&[TREE, ("/api/find?q=hello", 200, "[]"), ("/api/search?q=hello", 200, r#"{"built":false,"why":"no index yet"}"#)]);
        let mut w = Page::new(b);
        w.click(BOX);
        w.write("hello");
        w.shows("Nothing found");
        w.click("Text");
        w.shows("no index yet");
        assert!(!w.build);
        w.click("Build the search index");
        assert!(w.build);
        w.shows("no index yet");
        all.lock().unwrap().insert("/api/search?q=hello".into(), (200, r#"{"built":true,"hits":[{"path":"a.ymt","line":"say hello"}]}"#.into()));
        w.shows("say hello");
        w.shows("a.ymt");
    }

    /// A texture that is found by its hash opens its store with only that texture.
    #[test]
    fn a_texture_hit_opens_its_store_with_only_that_texture() {
        let (b, _) = server(&[TREE, ("/api/find?q=0x1234567890abcdef", 200, r#"[{"path":"/s.ttpf","dir":false,"texture":"1234567890abcdef"}]"#), ("/api/info?p=/s.ttpf", 200, STORE), ("/api/staged", 200, "[]")]);
        let mut w = Page::new(b);
        w.click(BOX);
        w.write("0x1234567890abcdef");
        w.shows("texture 1234567890abcdef");
        w.click("s.ttpf");
        let now = w.shows("1 of 3 textures");
        assert!(now.iter().any(|t| t == "wall") && !now.iter().any(|t| t == "door" || t == "Door_lod"), "{now:?}");
        // the picture that is read is this texture's, not the first one's
        assert_eq!(w.v.entry.as_ref().unwrap().images.keys().copied().collect::<Vec<_>>(), [1]);
    }

    /// Textures are filtered by name and hash, and the filter stays when one of them is replaced.
    #[test]
    fn the_filter_of_the_textures_stays_after_a_replace() {
        let tx = textures(&serde_json::from_str(STORE).unwrap());
        for (only, want) in [("", vec![0, 1, 2]), (" ", vec![0, 1, 2]), ("DOOR", vec![0, 2]), ("0x1234567890ABCDEF", vec![1]), ("cc", vec![2]), ("0x", vec![]), ("zz", vec![])] {
            assert_eq!(chosen(&tx, only), want, "{only:?}");
        }
        let (b, _) = server(&[TREE, ("/api/info?p=/s.ttpf", 200, STORE), ("/api/staged", 200, "[]"), ("/api/stage?p=/s.ttpf&as=/Door_lod.png", 200, r#"["s.ttpf/Door_lod.png"]"#)]);
        let mut w = Page::new(b);
        w.click("s.ttpf  1.0 KB");
        w.shows("wall");
        w.click("Filter by name or hash…");
        w.write("door");
        let now = w.shows("2 of 3 textures");
        assert!(!now.iter().any(|t| t == "wall"), "{now:?}");
        w.v.stage(&w.b, "/Door_lod.png".into(), false, || Ok(vec![1]));
        w.shows("replaced");
        w.shows("2 of 3 textures");
        // read again, as after a removal under Changes
        w.v.removed(&w.b, "s.ttpf/Door_lod.png", &[]);
        w.until("replaced", true);
        w.shows("2 of 3 textures");
    }

    /// A replaced texture shows its new picture, whichever of the old and the new one comes last.
    #[test]
    fn a_picture_asked_for_before_a_replace_is_not_shown_after_it() {
        let ctx = egui::Context::default();
        for old_last in [false, true] {
            let mut v = BrowseView::default();
            v.entry = Some(Entry { path: "/s.ttpf".into(), images: HashMap::from([(0, (0.0, None))]), ..Default::default() });
            let picture = |side: usize, n: usize| Got::Tex(0, 0.0, n, Ok(egui::ColorImage::filled([side, side], egui::Color32::RED)));
            let shown = |v: &BrowseView| v.entry.as_ref().unwrap().images[&0].1.as_ref().map(|r| r.as_ref().unwrap().resolution()[0]);
            v.got(&ctx, &Texts::default(), 0, Got::Staged(Ok((vec!["s.ttpf/door.png".into()], vec![1])), "s.ttpf/door.png".into(), None));
            // the card is drawn again and asks for the new one, while the old one is still to come
            v.entry.as_mut().unwrap().images.insert(0, (0.0, None));
            let (old, new) = (picture(1, 0), picture(2, 1));
            for got in if old_last { [new, old] } else { [old, new] } {
                v.got(&ctx, &Texts::default(), 0, got);
            }
            assert_eq!(shown(&v), Some(2), "old last: {old_last}");
        }
    }

    /// Text that is typed and not staged is still there after a search hit or another entry was opened, and the tree marks its entry.
    #[test]
    fn typed_text_stays_while_other_entries_are_opened() {
        let (b, _) = server(&[TREE, ("/api/staged", 200, "[]"), ("/api/info?p=/a.ymt", 200, XML), ("/api/text?p=/a.ymt", 200, "<a/>"), ("/api/info?p=/b.ymt", 200, XML), ("/api/text?p=/b.ymt", 200, "<b/>"), ("/api/raw?p=/a.ymt", 200, "RAWS"),
            ("/api/stage?p=/a.ymt&as=.xml", 200, r#"["a.ymt.xml"]"#)]);
        let mut w = Page::new(b);
        let xml = |w: &Page| w.v.entry.as_ref().unwrap().xml.as_ref().map(|x| (x.text.clone(), x.mine, x.dirty)).unwrap();
        let type_it = |w: &mut Page| {
            let x = w.v.entry.as_mut().unwrap().xml.as_mut().unwrap();
            (x.text, x.dirty) = ("<typed/>".into(), true);
        };
        w.click("a.ymt  1.0 KB");
        w.shows("<a/>");
        type_it(&mut w);
        // its hex was asked for and has not come when the other entry is opened
        let e = w.v.entry.as_mut().unwrap();
        e.asked.push(Pane::Hex);
        e.pane = Pane::Hex;
        // a hit of the same entry, and then another one
        w.v.open(&w.b, "/a.ymt".to_string().into());
        assert_eq!(xml(&w), ("<typed/>".into(), false, true));
        w.v.open(&w.b, "/b.ymt".to_string().into());
        w.shows("<b/>");
        assert!(w.v.typed(), "a new name list or closing would lose it");
        w.click("a.ymt *  1.0 KB");
        w.shows(hex_lines(b"RAWS", "more").trim_end());
        w.v.entry.as_mut().unwrap().pane = Pane::Preview;
        w.shows("<typed/>");
        assert_eq!(xml(&w), ("<typed/>".into(), false, true));
        // staged, and another entry chosen before the reply: it is staged, and nothing is kept
        w.v.stage(&w.b, ".xml".into(), false, || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            Ok(b"<typed/>".to_vec())
        });
        w.v.select(&w.b, "/b.ymt".into());
        assert!(w.v.kept.contains_key("/a.ymt"));
        settle(&mut w.v, &w.b);
        assert!(w.v.kept.is_empty() && !w.v.typed());
        assert_eq!(w.v.staged, ["a.ymt.xml"]);
        // one that was not typed into is not kept
        w.click("a.ymt  1.0 KB");
        w.shows("a.ymt  1.0 KB");
        assert!(w.v.kept.is_empty());
    }

    /// A page with /a.ymt open and `<typed/>` typed into it.
    fn typed_page() -> (Page, Replies) {
        let (b, all) = server(&[TREE, ("/api/staged", 200, r#"["a.ymt.xml"]"#), ("/api/info?p=/a.ymt", 200, XML), ("/api/text?p=/a.ymt", 200, "<a/>"), ("/api/staged-file?f=a.ymt.xml", 200, "<mine/>"),
            ("/api/info?p=/b.ymt", 200, XML), ("/api/text?p=/b.ymt", 200, "<b/>"), ("/api/stage?p=/a.ymt&as=.xml", 200, r#"["a.ymt.xml"]"#), ("/api/stage?p=/b.ymt&as=.xml", 200, r#"["a.ymt.xml","b.ymt.xml"]"#)]);
        let mut w = Page::new(b);
        w.click("a.ymt  1.0 KB");
        w.shows("<mine/>");
        let x = w.v.entry.as_mut().unwrap().xml.as_mut().unwrap();
        (x.text, x.dirty) = ("<typed/>".into(), true);
        (w, all)
    }

    fn has(now: &[String], part: &str) -> bool {
        now.iter().any(|t| t.contains(part))
    }

    /// Lets the time of a double click go by.
    fn wait(w: &mut Page) {
        (0..30).for_each(|_| drop(w.frame(vec![])));
    }

    /// Choosing the open entry again in the tree, by one click or a double click, threw away what was typed into it.
    #[test]
    fn typed_text_stays_when_its_entry_is_chosen_again() {
        let (mut w, _) = typed_page();
        for _ in 0..2 {
            wait(&mut w);
            w.click("a.ymt *  1.0 KB");
        }
        w.click("a.ymt *  1.0 KB");
        settle(&mut w.v, &w.b);
        assert!(has(&w.shows("<typed/>"), "a.ymt *"));
    }

    /// The staged file of an entry that is not open any more is replaced or removed: its typed text stays, and a line says so when
    /// it is chosen again. Chosen once more, the entry is read again, but not by the second click of a double click.
    #[test]
    fn typed_text_that_is_kept_says_that_its_staged_file_changed() {
        for replaced in [false, true] {
            let (mut w, all) = typed_page();
            assert!(!has(&w.shows("<typed/>"), "The staged file changed."));
            all.lock().unwrap().insert("/api/staged-file?f=a.ymt.xml".into(), (200, "<new/>".into()));
            if replaced {
                w.v.stage(&w.b, ".xml".into(), true, || {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    Ok(b"<new/>".to_vec())
                });
            }
            w.click("b.ymt  1.0 KB");
            w.shows("<b/>");
            if replaced {
                settle(&mut w.v, &w.b);
            } else {
                w.v.removed(&w.b, "a.ymt.xml", &["a.ymt.xml".into()]);
            }
            assert!(!has(&w.shows("<b/>"), "The staged file changed."));
            wait(&mut w);
            w.click("a.ymt *  1.0 KB");
            w.click("a.ymt *  1.0 KB");
            settle(&mut w.v, &w.b);
            assert!(has(&w.shows("<typed/>"), "The staged file changed."), "{replaced}");
            // a search hit or another tab that shows the entry does not throw the text away
            w.v.open(&w.b, "/a.ymt".to_string().into());
            assert!(w.v.typed());
            wait(&mut w);
            w.click("a.ymt *  1.0 KB");
            assert!(!has(&w.shows("<new/>"), "The staged file changed."));
            assert!(!w.v.typed());
        }
    }

    /// Typed text in one entry does not keep another one from being read again when its file is replaced.
    #[test]
    fn typed_text_elsewhere_does_not_stop_an_entry_from_being_read_again() {
        let (mut w, all) = typed_page();
        w.click("b.ymt  1.0 KB");
        w.shows("<b/>");
        all.lock().unwrap().extend([("/api/staged".to_string(), (200, r#"["a.ymt.xml","b.ymt.xml"]"#.to_string())), ("/api/staged-file?f=b.ymt.xml".to_string(), (200, "<dropped/>".to_string()))]);
        w.v.stage(&w.b, ".xml".into(), true, || Ok(b"<dropped/>".to_vec()));
        assert!(!has(&w.shows("<dropped/>"), "The staged file changed."));
        assert!(w.v.kept.contains_key("/a.ymt"));
    }

    /// What is typed while Stage edits is on its way is not staged yet.
    #[test]
    fn text_typed_during_stage_edits_is_still_to_be_staged() {
        let (mut w, _) = typed_page();
        let slow = |d: &[u8]| {
            let d = d.to_vec();
            move || {
                std::thread::sleep(std::time::Duration::from_millis(50));
                Ok(d)
            }
        };
        w.v.stage(&w.b, ".xml".into(), false, slow(b"<typed/>"));
        w.v.entry.as_mut().unwrap().xml.as_mut().unwrap().text = "<typed more/>".into();
        settle(&mut w.v, &w.b);
        assert!(w.v.typed());
        w.v.stage(&w.b, ".xml".into(), false, slow(b"<typed more/>"));
        settle(&mut w.v, &w.b);
        assert!(!w.v.typed());
        // a text table, as Stage edits sends it
        let (b, _) = server(&[("/api/info?p=/t", 200, TABLE), ("/api/staged", 200, "[]"), ("/api/text?p=/t", 200, r#"{"A":"one"}"#), ("/api/stage?p=/t&as=.json", 200, r#"["t.json"]"#)]);
        let mut v = BrowseView::default();
        v.select(&b, "/t".into());
        settle(&mut v, &b);
        let tb = v.entry.as_mut().unwrap().table.as_mut().unwrap();
        (tb.rows[0].1, tb.dirty) = ("two".into(), true);
        let sent = tb.json();
        tb.rows[0].1 = "three".into();
        v.stage(&b, ".json".into(), false, slow(&sent));
        settle(&mut v, &b);
        assert!(v.typed());
        let sent = v.entry.as_ref().unwrap().table.as_ref().unwrap().json();
        v.stage(&b, ".json".into(), false, slow(&sent));
        settle(&mut v, &b);
        assert!(!v.typed());
    }

    /// Drops the file `f` where `label` is shown (nowhere: the pointer is not known), and what the note says then.
    fn drop_on(w: &mut Page, label: Option<&str>, f: &Path) -> String {
        let at = label.map(|l| {
            w.shows(l);
            w.frame(vec![]).iter().find(|(t, _)| t == l).unwrap().1.center()
        });
        w.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("pointer"), at));
        w.v.pointer = |c| c.data(|d| d.get_temp(egui::Id::unique("pointer")).flatten());
        w.v.note = None;
        w.dropped = vec![f.to_path_buf()];
        w.frame(vec![]);
        settle(&mut w.v, &w.b);
        match w.v.note.take() {
            Some(Ok(n)) | Some(Err(n)) => n,
            None => "nothing".into(),
        }
    }

    /// A file dropped on one texture or sound replaces that one. Beside them, or where the pointer isn't known, it replaces the entry.
    #[test]
    fn a_file_dropped_on_a_card_replaces_that_one() {
        let dir = std::env::temp_dir().join(format!("vicerpf-app-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |name: &str| {
            std::fs::write(dir.join(name), "x").unwrap();
            dir.join(name)
        };
        let (dds, png, wav, ytd) = (f("a.DDS"), f("a.png"), f("a.wav"), f("a.ytd"));
        let sounds = r#"{"kind":"audio","streams":[{"i":0,"hash":"0000000a","samples":48000,"codec":0,"rate":48000,"packets":0,"n":4},{"i":1,"hash":"0000000b","samples":48000,"codec":11,"rate":48000,"packets":50,"n":4},
            {"i":2,"hash":"0000000c","samples":0,"codec":5,"rate":48000,"packets":0,"n":4},{"i":3,"hash":"0000000d","samples":0,"codec":2,"rate":48000,"packets":0,"n":4}]}"#;
        let (b, all) = server(&[TREE, ("/api/info?p=/d.ytd", 200, STORE), ("/api/info?p=/p.awc", 200, sounds), ("/api/staged", 200, "[]"),
            ("/api/stage?p=/d.ytd&as=/wall.png", 200, r#"["d.ytd/wall.png"]"#), ("/api/stage?p=/d.ytd&as=/wall.dds", 200, r#"["d.ytd/wall.dds"]"#), ("/api/stage?p=/d.ytd&as=", 200, r#"["d.ytd"]"#),
            ("/api/stage?p=/p.awc&as=/000_0000000a.wav", 200, r#"["p.awc/000_0000000a.wav"]"#), ("/api/stage?p=/p.awc&as=/001_0000000b.opus", 200, r#"["p.awc/001_0000000b.opus"]"#), ("/api/stage?p=/p.awc&as=", 400, "whole")]);
        let mut w = Page::new(b);
        w.v.select(&w.b, "/d.ytd".into());
        w.shows("wall");
        assert_eq!(drop_on(&mut w, Some("wall"), &png), "Staged: d.ytd/wall.png");
        assert_eq!(drop_on(&mut w, Some("wall"), &dds), "Staged: d.ytd/wall.dds");
        assert!(!all.lock().unwrap().contains_key("asked /api/stage?p=/d.ytd&as="), "the entry too");
        w.shows("wall");
        // the card is marked while a file is over it, and not for a .zip, which is a mod
        let over = |p: &str| vec![egui::HoveredFile { path: Some(p.into()), ..Default::default() }];
        w.over = over("a.png");
        w.frame(vec![]);
        assert_eq!(w.marked, 1);
        w.over = over("a.zip");
        w.frame(vec![]);
        assert_eq!(w.marked, 0);
        w.frame(vec![]);
        assert_eq!(w.marked, 0);
        assert_eq!(drop_on(&mut w, Some("Details"), &ytd), "Staged: d.ytd");
        w.shows("wall");
        assert_eq!(drop_on(&mut w, None, &ytd), "Staged: d.ytd");

        w.v.select(&w.b, "/p.awc".into());
        assert_eq!(drop_on(&mut w, Some("000 · 0000000a"), &wav), "Staged: p.awc/000_0000000a.wav");
        w.shows("replaced");
        assert_eq!(drop_on(&mut w, Some("001 · 0000000b"), &wav), "Staged: p.awc/001_0000000b.opus");
        // one that can't be replaced is no place to drop on
        for l in ["002 · 0000000c", "003 · 0000000d"] {
            assert_eq!(drop_on(&mut w, Some(l), &wav), "Not staged: whole", "{l}");
        }
        let now = w.shows("XMA");
        assert_eq!(now.iter().filter(|t| *t == "Replace…").count(), 3, "the entry's and two sounds': {now:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Each button of a sound's line in Browse asks for that sound: its own file, or the file to replace it with.
    #[test]
    fn a_sound_s_buttons_in_browse_ask_for_that_sound() {
        let info = serde_json::json!({ "streams": [{ "i": 0, "hash": "0000000a", "samples": 0, "codec": 5, "n": 2 }, { "i": 1, "hash": "0000000b", "samples": 9, "codec": 0, "rate": 48000, "n": 2 }] });
        let click = |label: &str| {
            let (ctx, t, mut acts, mut at) = (egui::Context::default(), Texts::default(), vec![], None);
            for step in 0..4 {
                let button = |pressed| egui::Event::PointerButton { pos: at.unwrap(), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                let events = match step {
                    0 => vec![],
                    1 => vec![egui::Event::PointerMoved(at.unwrap())],
                    _ => vec![button(step == 2)],
                };
                let mut o = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| sounds_pane(ui, "/p.awc", &info, &[], &t, &mut acts, &mut Drag { at: None, file: None }));
                o.textures_delta.clear();
                let mut now = vec![];
                o.shapes.iter().for_each(|s| texts_of(&s.shape, &mut now));
                at = at.or_else(|| now.iter().find(|(x, _)| x == label).map(|x| x.1.center()));
            }
            acts
        };
        assert!(matches!(&click("WAV")[..], [Act::Save(url, name)] if url == "/api/audio?p=/p.awc&i=1" && name == "001_0000000b.wav"));
        assert!(matches!(&click("XMA")[..], [Act::Save(url, name)] if url == "/api/audio?p=/p.awc&i=0" && name == "000_0000000a.xma"));
        assert!(matches!(&click("Replace…")[..], [Act::ReplaceSound(as_)] if as_ == "/001_0000000b.wav"));
    }

    #[test]
    fn a_pixel_of_the_screen_has_its_place_in_the_window() {
        let window = egui::Rect::from_min_size(egui::pos2(100.0, 40.0), egui::vec2(800.0, 600.0));
        assert_eq!(in_window((300, 120), 1.0, window), egui::pos2(200.0, 80.0));
        assert_eq!(in_window((300, 120), 1.5, window), egui::pos2(100.0, 40.0));
        assert_eq!(in_window((-1000, 120), 1.0, window.translate(egui::vec2(-1200.0, 0.0))), egui::pos2(100.0, 80.0));
    }

    /// Tab puts two spaces into the XML and the next letter goes behind them: it doesn't leave the box and puts in no tab character.
    #[test]
    fn tab_in_the_xml_editor_is_two_spaces() {
        let (b, _) = server(&[TREE, ("/api/info?p=/a.ymt", 200, XML), ("/api/staged", 200, "[]"), ("/api/text?p=/a.ymt", 200, "<a/>")]);
        let mut w = Page::new(b);
        w.v.select(&w.b, "/a.ymt".into());
        w.click("<a/>");
        w.key(egui::Key::Home);
        w.key(egui::Key::Tab);
        w.write("x");
        let x = w.v.entry.as_ref().unwrap().xml.as_ref().unwrap();
        assert_eq!((x.text.as_str(), x.dirty), ("  x<a/>", true));
    }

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
