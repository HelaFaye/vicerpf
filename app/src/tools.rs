//! Search and Tools: finding entries by name or by the text inside them, and the background jobs (name list,
//! indexes, verify, compare with another build) with their logs. As the old window's search box and Tools menu
//! (/api/find, /api/search, /api/job, /api/jobs, /api/job-log, /api/job-stop).

use crate::backend::{enc, Api, Backend};
use crate::Texts;
use eframe::egui;
use serde_json::Value;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// A search hit: the entry's path (with its leading `/`), the line that matched (text search), whether it is a folder.
#[derive(Debug, PartialEq)]
struct Hit {
    path: String,
    line: String,
    dir: bool,
}

/// One row of /api/jobs.
#[derive(Debug, PartialEq)]
struct JobInfo {
    id: usize,
    kind: String,
    running: bool,
    ended: String,
}

/// What a worker thread brings back.
enum Msg {
    Hits(u64, Result<Vec<Hit>, String>),
    /// The search index is missing: why.
    NoIndex(u64, String),
    Started(Result<Option<usize>, String>),
    /// The jobs, and the shown job's new log lines: (job, asked from, lines, next).
    Polled(Result<Vec<JobInfo>, String>, Option<(usize, usize, Vec<String>, usize)>),
}

fn parse_find(v: &Value) -> Vec<Hit> {
    v.as_array().into_iter().flatten().filter_map(|h| Some(Hit { path: h["path"].as_str()?.to_string(), line: String::new(), dir: h["dir"].as_bool().unwrap_or(false) })).collect()
}

/// /api/search: the hits (their paths come without the leading `/`), or why there is no index.
fn parse_search(v: &Value) -> Result<Vec<Hit>, String> {
    if v["built"].as_bool() != Some(true) {
        return Err(v["why"].as_str().unwrap_or("the search index is not built").to_string());
    }
    Ok(v["hits"].as_array().into_iter().flatten().filter_map(|h| Some(Hit { path: format!("/{}", h["path"].as_str()?), line: h["line"].as_str().unwrap_or("").to_string(), dir: false })).collect())
}

fn parse_jobs(v: &Value) -> Vec<JobInfo> {
    v.as_array().into_iter().flatten().filter_map(|j| Some(JobInfo { id: j["id"].as_u64()? as usize, kind: j["kind"].as_str()?.to_string(), running: j["running"].as_bool().unwrap_or(false), ended: j["ended"].as_str().unwrap_or("").to_string() })).collect()
}

fn parse_log(v: &Value) -> (Vec<String>, usize) {
    (v["lines"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(String::from)).collect(), v["next"].as_u64().unwrap_or(0) as usize)
}

/// (button, job kind, tooltip), as the old Tools menu.
pub(crate) const JOBS: [(&str, &str, &str); 5] = [
    ("Verify", "verify", "Signatures, layout and name hashes of every archive"),
    ("Verify deeply", "verify-deep", "Also read every entry vicerpf knows as its format (slow)"),
    ("Build name list", "names-build", "Collect names from the game's files in the background, which takes several minutes"),
    ("Build search index", "search-build", "The full-text index the Text search uses"),
    ("Build reference index", "refs-build", "The index the Used by tab uses"),
];

pub struct ToolsView {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    query: String,
    text_mode: bool,
    /// Which search the shown results belong to (a late reply of an older one is dropped).
    search_id: u64,
    searching: bool,
    hits: Option<Result<Vec<Hit>, String>>,
    /// Why the text search has no index.
    no_index: Option<String>,
    jobs: Vec<JobInfo>,
    shown: Option<usize>,
    log: String,
    log_next: usize,
    polling: bool,
    last_poll: Option<Instant>,
    other: String,
    note: String,
}

impl Default for ToolsView {
    fn default() -> Self {
        let (tx, rx) = channel();
        ToolsView { tx, rx, query: String::new(), text_mode: false, search_id: 0, searching: false, hits: None, no_index: None, jobs: Vec::new(), shown: None, log: String::new(), log_next: 0, polling: false, last_poll: None, other: String::new(), note: String::new() }
    }
}

impl ToolsView {
    fn search(&mut self, api: Api) {
        let q = self.query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.search_id += 1;
        let (id, tx, text) = (self.search_id, self.tx.clone(), self.text_mode);
        self.searching = true;
        std::thread::spawn(move || {
            let m = if text {
                match api.json(&format!("/api/search?q={}", enc(&q))) {
                    Ok(v) => match parse_search(&v) {
                        Ok(h) => Msg::Hits(id, Ok(h)),
                        Err(why) => Msg::NoIndex(id, why),
                    },
                    Err(e) => Msg::Hits(id, Err(e)),
                }
            } else {
                Msg::Hits(id, api.json(&format!("/api/find?q={}", enc(&q))).map(|v| parse_find(&v)))
            };
            let _ = tx.send(m);
        });
    }

    /// New names are in: what was found has other paths now, and more may be found.
    pub fn names_shown(&mut self) {
        self.search_id += 1;
        (self.hits, self.searching) = (None, false);
    }

    fn start(&mut self, api: Api, kind: &str, other: Option<String>) {
        let (tx, kind) = (self.tx.clone(), kind.to_string());
        self.note.clear();
        std::thread::spawn(move || {
            let path = format!("/api/job?kind={kind}{}", other.map(|o| format!("&other={}", enc(&o))).unwrap_or_default());
            let r = api.post(&path, &[]).map(|v| if v["cancelled"].as_bool() == Some(true) { None } else { v["id"].as_u64().map(|i| i as usize) });
            let _ = tx.send(Msg::Started(r));
        });
    }

    fn poll(&mut self, api: Api) {
        self.polling = true;
        self.last_poll = Some(Instant::now());
        let (tx, shown, from) = (self.tx.clone(), self.shown, self.log_next);
        std::thread::spawn(move || {
            let jobs = api.json("/api/jobs").map(|v| parse_jobs(&v));
            let log = shown.and_then(|id| api.json(&format!("/api/job-log?id={id}&from={from}")).ok().map(|v| { let (l, n) = parse_log(&v); (id, from, l, n) }));
            let _ = tx.send(Msg::Polled(jobs, log));
        });
    }

    fn show(&mut self, id: usize) {
        self.shown = Some(id);
        self.log.clear();
        self.log_next = 0;
        self.last_poll = None;
    }

    fn receive(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Hits(id, r) if id == self.search_id => {
                    self.searching = false;
                    self.no_index = None;
                    self.hits = Some(r);
                }
                Msg::NoIndex(id, why) if id == self.search_id => {
                    self.searching = false;
                    self.hits = None;
                    self.no_index = Some(why);
                }
                Msg::Hits(..) | Msg::NoIndex(..) => {}
                Msg::Started(Ok(Some(id))) => {
                    self.show(id);
                }
                Msg::Started(Ok(None)) => {}
                Msg::Started(Err(e)) => self.note = e,
                Msg::Polled(jobs, log) => {
                    self.polling = false;
                    match jobs {
                        Ok(j) => self.jobs = j,
                        Err(e) => self.note = e,
                    }
                    // only the lines asked for from where the log stands now (the shown job may have changed meanwhile)
                    if let Some((id, from, lines, next)) = log {
                        if self.shown == Some(id) && self.log_next == from {
                            for l in lines {
                                self.log.push_str(&l);
                                self.log.push('\n');
                            }
                            self.log_next = next;
                        }
                    }
                }
            }
        }
    }

    /// `goto`: set it to an entry's path to show that entry in Browse.
    pub fn ui(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts, goto: &mut Option<String>) {
        self.receive();
        let api = b.api();
        // the jobs list and the shown log, once a second
        if !self.polling && self.last_poll.is_none_or(|l| l.elapsed() >= Duration::from_secs(1)) {
            if let Ok(a) = &api {
                self.poll(a.clone());
            }
        }
        ui.ctx().request_repaint_after(Duration::from_millis(250));

        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(t.t("Search entries")).desired_width(300.0));
            let mut go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let was = self.text_mode;
            ui.selectable_value(&mut self.text_mode, false, t.t("Names")).on_hover_text(t.t("Entries whose name contains the words"));
            ui.selectable_value(&mut self.text_mode, true, t.t("Text")).on_hover_text(t.t("The text inside entries (words, \"a phrase\")"));
            go |= was != self.text_mode && !self.query.trim().is_empty();
            go |= ui.button(t.t("Search")).clicked();
            if go {
                if let Ok(a) = &api {
                    self.search(a.clone());
                }
            }
            if self.searching {
                ui.spinner();
                ui.label(t.t("Searching…"));
            }
        });
        if let Err(e) = &api {
            ui.colored_label(ui.visuals().warn_fg_color, e);
        }

        match (&self.hits, &self.no_index) {
            (_, Some(why)) => {
                ui.label(why.as_str());
                if ui.button(t.t("Build the search index")).clicked() {
                    if let Ok(a) = &api {
                        self.start(a.clone(), "search-build", None);
                    }
                }
            }
            (Some(Err(e)), _) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            (Some(Ok(h)), _) if h.is_empty() => {
                ui.label(t.t("Nothing found"));
            }
            (Some(Ok(h)), _) => {
                egui::ScrollArea::vertical().id_salt("hits").max_height(ui.available_height() * 0.4).auto_shrink([false, true]).show(ui, |ui| {
                    for hit in h {
                        let r = ui.add(egui::Button::new(format!("{}{}", hit.path, if hit.dir { "/" } else { "" })).frame(false));
                        if !hit.line.is_empty() {
                            ui.label(egui::RichText::new(&hit.line).weak().monospace());
                        }
                        if r.clicked() {
                            *goto = Some(hit.path.clone());
                        }
                    }
                });
            }
            _ => {}
        }

        ui.separator();
        ui.strong(t.t("Tools"));
        ui.label(t.t("Each runs vicerpf on this game folder in the background; its output shows below."));
        let mut start: Option<(&str, Option<String>)> = None;
        ui.horizontal_wrapped(|ui| {
            for (name, kind, tip) in &JOBS[..2] {
                if ui.button(t.t(name)).on_hover_text(t.t(tip)).clicked() {
                    start = Some((kind, None));
                }
            }
            if ui.button(t.t("Compare with another build…")).on_hover_text(t.t("What this game changed since another build: choose that build's game folder")).clicked() {
                // on Windows the backend asks for the folder itself
                start = Some(("diff", (!cfg!(windows)).then(|| self.other.clone())));
            }
            if !cfg!(windows) {
                ui.add(egui::TextEdit::singleline(&mut self.other).hint_text(t.t("The other build's game folder (compared as the older one)")).desired_width(280.0));
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (name, kind, tip) in &JOBS[2..] {
                if ui.button(t.t(name)).on_hover_text(t.t(tip)).clicked() {
                    start = Some((kind, None));
                }
            }
        });
        if let (Some((kind, other)), Ok(a)) = (start, &api) {
            self.start(a.clone(), kind, other);
        }
        if !self.note.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, format!("{} {}", t.t("Not started:"), self.note));
        }

        let mut pick = None;
        for j in self.jobs.iter().rev() {
            let state = if j.running { t.t("running") } else { j.ended.as_str() };
            if ui.selectable_label(self.shown == Some(j.id), format!("{}. {} · {}", j.id + 1, j.kind, state)).clicked() {
                pick = Some(j.id);
            }
        }
        if let Some(id) = pick {
            self.show(id);
        }
        if let Some(j) = self.shown.and_then(|id| self.jobs.iter().find(|j| j.id == id)) {
            ui.horizontal(|ui| {
                ui.strong(format!("{}: {}", j.kind, if j.running { t.t("running") } else { j.ended.as_str() }));
                if j.running && ui.button(t.t("Stop")).clicked() {
                    if let Ok(a) = &api {
                        let (a, id) = (a.clone(), j.id);
                        std::thread::spawn(move || {
                            let _ = a.post(&format!("/api/job-stop?id={id}"), &[]);
                        });
                        self.last_poll = None;
                    }
                }
            });
        }
        if self.shown.is_some() {
            egui::ScrollArea::vertical().id_salt("log").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(&self.log).monospace()).selectable(true));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn jobs_hits_and_log_are_read_from_the_backend_s_replies() {
        let jobs = parse_jobs(&json!([{ "id": 0, "kind": "verify", "running": false, "ended": "done", "lines": 4 }, { "id": 1, "kind": "names-build", "running": true, "ended": null, "lines": 0 }]));
        assert_eq!(jobs, vec![JobInfo { id: 0, kind: "verify".into(), running: false, ended: "done".into() }, JobInfo { id: 1, kind: "names-build".into(), running: true, ended: String::new() }]);
        assert_eq!(parse_log(&json!({ "lines": ["a", "b"], "next": 2, "running": true })), (vec!["a".to_string(), "b".to_string()], 2));
        // text hits come without the leading slash, name hits with it
        let hits = parse_search(&json!({ "built": true, "hits": [{ "path": "x/y.xml", "line": "hello" }] })).unwrap();
        assert_eq!(hits, vec![Hit { path: "/x/y.xml".into(), line: "hello".into(), dir: false }]);
        assert_eq!(parse_search(&json!({ "built": false, "why": "no index" })), Err("no index".to_string()));
        assert_eq!(parse_find(&json!([{ "path": "/a/b", "dir": true, "store": false }])), vec![Hit { path: "/a/b".into(), line: String::new(), dir: true }]);
    }
}
