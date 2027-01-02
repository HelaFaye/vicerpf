//! Finding entries by their name, a texture's hash or the text inside them (/api/find, /api/search): the box and the hits, for
//! Browse and for Search.

use crate::backend::{enc, Api, Backend};
use crate::Texts;
use eframe::egui;
use serde_json::Value;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// How long nothing is typed before a search as you type starts: by name, and in the text.
const WAIT: [Duration; 2] = [Duration::from_millis(100), Duration::from_millis(250)];
/// With no index the same search is asked again this often, so the hits come once the index is built.
const AGAIN: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 3000 });

/// An entry or a folder to show in Browse, and what the entry's textures are filtered by (empty: all of them).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Goto {
    pub path: String,
    pub only: String,
    pub dir: bool,
}

impl From<String> for Goto {
    fn from(path: String) -> Goto {
        Goto { path, ..Default::default() }
    }
}

/// A search hit: the entry's path (with its leading `/`), the line that matched (text search), whether it is a folder, and the
/// hash that matched when it is a texture of this store.
#[derive(Debug, Clone, PartialEq)]
struct Hit {
    path: String,
    line: String,
    dir: bool,
    texture: String,
}

fn parse_find(v: &Value) -> Vec<Hit> {
    v.as_array().into_iter().flatten().filter_map(|h| Some(Hit { path: h["path"].as_str()?.to_string(), line: String::new(), dir: h["dir"].as_bool().unwrap_or(false), texture: h["texture"].as_str().unwrap_or("").to_string() })).collect()
}

/// /api/search: the hits (their paths come without the leading `/`), or why there is no index.
fn parse_search(v: &Value) -> Result<Vec<Hit>, String> {
    if v["built"].as_bool() != Some(true) {
        return Err(v["why"].as_str().unwrap_or("the search index is not built").to_string());
    }
    Ok(v["hits"].as_array().into_iter().flatten().filter_map(|h| Some(Hit { path: format!("/{}", h["path"].as_str()?), line: h["line"].as_str().unwrap_or("").to_string(), dir: false, texture: String::new() })).collect())
}

/// What a search found.
#[derive(Debug, PartialEq)]
enum Found {
    Hits(Vec<Hit>),
    /// there is no index for the text: why
    NoIndex(String),
    Error(String),
}

fn ask(api: &Api, q: &str, text: bool) -> Found {
    let r = if text { api.json(&format!("/api/search?q={}", enc(q))).map(|v| parse_search(&v)) } else { api.json(&format!("/api/find?q={}", enc(q))).map(|v| Ok(parse_find(&v))) };
    match r {
        Ok(Ok(h)) => Found::Hits(h),
        Ok(Err(why)) => Found::NoIndex(why),
        Err(e) => Found::Error(e),
    }
}

/// What a click on the hits asks for.
#[derive(Debug, PartialEq)]
pub enum Click {
    /// a folder or an entry
    Open(Goto),
    BuildIndex,
}

pub struct Search {
    query: String,
    text: bool,
    /// the search that is on its way (its number and words): the reply of an older one is dropped
    on: Option<(u64, String)>,
    n: u64,
    found: Option<Found>,
    /// when the next search starts by itself
    due: Option<Instant>,
    tx: Sender<(u64, Found)>,
    rx: Receiver<(u64, Found)>,
}

impl Default for Search {
    fn default() -> Self {
        let (tx, rx) = channel();
        Search { query: String::new(), text: false, on: None, n: 0, found: None, due: None, tx, rx }
    }
}

impl Search {
    /// Nothing is typed: there are no hits to show.
    pub fn is_empty(&self) -> bool {
        self.query.trim().is_empty()
    }

    /// Forgets what was found and is on its way. What is typed stays.
    pub fn clear(&mut self) {
        (self.on, self.found, self.due) = (None, None, None);
    }

    /// `clear`, and the search is made again.
    pub fn again(&mut self) {
        self.clear();
        self.due = (!self.is_empty()).then(Instant::now);
    }

    fn start(&mut self, b: &Backend) {
        let q = self.query.trim().to_string();
        self.due = None;
        if q.is_empty() {
            return self.clear();
        }
        match b.api() {
            Ok(api) => {
                self.n += 1;
                let (n, tx, text) = (self.n, self.tx.clone(), self.text);
                self.on = Some((n, q.clone()));
                std::thread::spawn(move || drop(tx.send((n, ask(&api, &q, text)))));
            }
            Err(e) => self.found = Some(Found::Error(e)),
        }
    }

    /// Takes in what was found, and starts a search that is due.
    fn poll(&mut self, b: &Backend) {
        while let Ok((n, found)) = self.rx.try_recv() {
            if self.on.as_ref().is_some_and(|o| o.0 == n) {
                self.on = None;
                if matches!(found, Found::NoIndex(_)) && self.due.is_none() {
                    self.due = Some(Instant::now() + AGAIN);
                }
                self.found = Some(found);
            }
        }
        if self.due.is_some_and(|d| d <= Instant::now()) {
            self.start(b);
        }
    }

    /// The box, and whether names or text are searched. `live`: it searches as you type, else with Enter and Search.
    pub fn field(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts, live: bool) {
        self.poll(b);
        let was = (self.query.trim().to_string(), self.text);
        let mut go = false;
        ui.horizontal(|ui| {
            let hint = if self.text { t.t("The text inside entries (words, \"a phrase\")") } else { t.t("Search entries, or a texture's hash") };
            let r = ui.add(egui::TextEdit::singleline(&mut self.query).id_salt("search-box").hint_text(hint).desired_width(if live { 230.0 } else { 300.0 }));
            go |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.selectable_value(&mut self.text, false, t.t("Names")).on_hover_text(t.t("Entries whose name contains the words"));
            ui.selectable_value(&mut self.text, true, t.t("Text")).on_hover_text(t.t("The text inside entries (words, \"a phrase\")"));
            if !live {
                go |= ui.button(t.t("Search")).clicked();
            }
        });
        if was.1 != self.text {
            // hits of the other kind are not shown as if they were this one's
            self.clear();
            go = true;
        }
        if live && was.0 != self.query.trim() {
            self.on = None;
            self.due = Some(Instant::now() + WAIT[self.text as usize]);
        }
        if go || (live && self.is_empty()) {
            self.start(b);
        }
        if let Some(d) = self.due {
            ui.ctx().request_repaint_after(d.saturating_duration_since(Instant::now()));
        }
        if self.on.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        // (not when it is only asked again whether there is an index by now)
        if self.on.is_some() && !matches!(self.found, Some(Found::NoIndex(_))) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t.t("Searching…"));
            });
        }
    }

    /// What was found, and what is clicked in it.
    pub fn hits(&self, ui: &mut egui::Ui, t: &Texts, height: f32) -> Option<Click> {
        let mut click = None;
        match self.found.as_ref()? {
            Found::NoIndex(why) => {
                ui.label(why);
                if ui.button(t.t("Build the search index")).clicked() {
                    click = Some(Click::BuildIndex);
                }
            }
            Found::Error(e) => drop(ui.colored_label(ui.visuals().error_fg_color, e)),
            Found::Hits(h) if h.is_empty() => drop(ui.label(t.t("Nothing found"))),
            Found::Hits(h) => {
                egui::ScrollArea::vertical().id_salt("hits").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                    for hit in h {
                        let r = ui.add(egui::Button::new(format!("{}{}", hit.path.trim_start_matches('/'), if hit.dir { "/" } else { "" })).frame(false));
                        if !hit.line.is_empty() {
                            ui.label(egui::RichText::new(&hit.line).weak().monospace());
                        }
                        if !hit.texture.is_empty() {
                            ui.label(egui::RichText::new(format!("{} {}", t.t("texture"), hit.texture)).weak().monospace());
                        }
                        if r.clicked() {
                            click = Some(Click::Open(Goto { path: hit.path.clone(), only: hit.texture.clone(), dir: hit.dir }));
                        }
                    }
                });
            }
        }
        click
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hits_are_read_from_the_backend_s_replies() {
        let hit = |path: &str, line: &str, dir, texture: &str| Hit { path: path.into(), line: line.into(), dir, texture: texture.into() };
        // text hits come without the leading slash, name hits with it
        assert_eq!(parse_search(&json!({ "built": true, "hits": [{ "path": "x/y.xml", "line": "hello" }] })).unwrap(), [hit("/x/y.xml", "hello", false, "")]);
        assert_eq!(parse_search(&json!({ "built": false, "why": "no index" })), Err("no index".to_string()));
        assert_eq!(parse_find(&json!([{ "path": "/a/b", "dir": true, "store": false }, { "path": "/s.ttpf", "dir": false, "texture": "00000000000000aa" }])), [hit("/a/b", "", true, ""), hit("/s.ttpf", "", false, "00000000000000aa")]);
    }

    /// The reply of an older search that comes after a newer one's is not shown.
    #[test]
    fn a_late_reply_is_dropped() {
        let b = Backend::reading("");
        let mut s = Search { query: "ab".into(), n: 2, on: Some((2, "ab".into())), ..Default::default() };
        let hits = |p: &str| Found::Hits(vec![Hit { path: p.into(), line: String::new(), dir: false, texture: String::new() }]);
        s.tx.send((1, hits("/old"))).unwrap();
        s.poll(&b);
        assert_eq!(s.found, None);
        s.tx.send((2, hits("/new"))).unwrap();
        s.poll(&b);
        assert_eq!(s.found, Some(hits("/new")));
        // and none is once the box was cleared
        s.on = Some((3, "ab".into()));
        s.clear();
        s.tx.send((3, hits("/gone"))).unwrap();
        s.poll(&b);
        assert_eq!(s.found, None);
    }
}
