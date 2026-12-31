//! The line at the top about the name list: how it is made, when it is there and why it is not. Names that come while the window is
//! open are shown by a click, with no new start (`/api/names`, `/api/names/show`).

use crate::backend::{Api, Backend};
use crate::Texts;
use eframe::egui;
use serde_json::Value;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// The two ways to make the list: the job, its button and what the button's tip says. Only the second one downloads anything.
pub(crate) const WAYS: [(&str, &str, &str); 2] = [
    ("names-build-offline", "Build it from the game's files", "Names found in the game's own files. Nothing is downloaded."),
    ("names-build-quick", "Build it and add ViceViewerVI's list", "Also downloads ViceViewerVI's public name list from GitHub, for more names."),
];

enum Msg {
    State(Result<Value, String>),
    Started(Result<Value, String>),
    Shown(Result<Value, String>),
}

pub struct NamesLine {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    /// `/api/names`, once it was read
    state: Option<Value>,
    asking: bool,
    asked: Option<Instant>,
    /// a click is on its way: a job is started
    busy: bool,
    showing: bool,
    /// why the last click did nothing
    why: Option<String>,
}

impl Default for NamesLine {
    fn default() -> Self {
        let (tx, rx) = channel();
        NamesLine { tx, rx, state: None, asking: false, asked: None, busy: false, showing: false, why: None }
    }
}

impl NamesLine {
    /// The names are being read: the files' paths change with them, so no tab can be used until that is done.
    pub fn showing(&self) -> bool {
        self.showing
    }

    fn work(&mut self, ctx: &egui::Context, b: &Backend, f: impl FnOnce(&Api) -> Msg + Send + 'static) -> bool {
        let Ok(api) = b.api() else { return false };
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(f(&api));
            ctx.request_repaint();
        });
        true
    }

    /// Draws the line when there is something to say. `typed`: text was typed and not staged. `idle`: no tab waits for an answer.
    /// True once when new names are in: everything shown until then has the old paths.
    pub fn ui(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts, typed: bool, idle: bool) -> bool {
        let mut fresh = false;
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::State(s) => {
                    self.asking = false;
                    // one that does not come is asked for again later
                    self.state = s.ok().or(self.state.take());
                    continue;
                }
                Msg::Started(r) => self.why = r.err().map(|e| format!("{} {e}", t.t("Not started:"))),
                Msg::Shown(r) => {
                    self.showing = false;
                    fresh = r.is_ok();
                    self.why = r.err();
                }
            }
            (self.busy, self.asked) = (false, None);
        }
        let now = self.state.clone().unwrap_or_default();
        let building = now["state"] == "building";
        let every = Duration::from_secs(if building { 2 } else { 10 });
        if !self.asking && self.asked.is_none_or(|a| a.elapsed() >= every) {
            self.asked = Some(Instant::now());
            self.asking = self.work(ui.ctx(), b, |api| Msg::State(api.json("/api/names")));
        }
        ui.ctx().request_repaint_after(every);

        let ready = now["ready"] == true;
        let [state, line, part] = ["state", "line", "part"].map(|k| now[k].as_str().unwrap_or_default());
        let say = match state {
            _ if self.showing => t.t("Reading the names…").to_string(),
            "building" => t.t("The names of the game's files are being collected. This takes a few minutes, and you can go on working.").to_string(),
            _ if ready => String::new(),
            "failed" => format!("{} {line}", t.t("The name list could not be made:")),
            "none" => t.t("No name list yet, so entries show as hashes. Build it now (in the background)?").to_string(),
            _ if !part.is_empty() => format!("{} {part}", t.t("Some names are missing:")),
            _ => String::new(),
        };
        let build = !self.showing && !building && !ready && !say.is_empty();
        if say.is_empty() && !ready && self.why.is_none() {
            return fresh;
        }
        let (mut start, mut show) = (None, false);
        egui::Panel::top("names").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if self.showing || building {
                    ui.spinner();
                }
                if !say.is_empty() {
                    ui.label(say);
                }
                if build {
                    for (kind, label, tip) in WAYS {
                        if ui.add_enabled(!self.busy, egui::Button::new(t.t(label))).on_hover_text(t.t(tip)).clicked() {
                            start = Some(kind);
                        }
                    }
                }
                if ready && !self.showing {
                    ui.label(t.t("New names are ready."));
                    show = ui.add_enabled(!self.busy && idle && !typed, egui::Button::new(t.t("Show them"))).clicked();
                    if typed {
                        ui.label(t.t("Your typed text is not staged yet. Stage it first."));
                    }
                }
                if let Some(why) = &self.why {
                    ui.colored_label(ui.visuals().error_fg_color, why);
                }
            });
        });
        if let Some(kind) = start {
            self.why = None;
            self.busy = self.work(ui.ctx(), b, move |api| Msg::Started(api.post(&format!("/api/job?kind={kind}"), &[])));
        }
        if show {
            self.why = None;
            self.showing = self.work(ui.ctx(), b, |api| Msg::Shown(api.post("/api/names/show", &[])));
        }
        fresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::App;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    /// What the test's server answers with, and what it was asked.
    #[derive(Default)]
    struct Fake {
        names: Value,
        posts: Vec<String>,
        /// how often the tree's top was read, the staged files, and the list's state (null: that read fails)
        read: usize,
        staged: usize,
        /// the World tab's tiles
        tiles: Vec<&'static str>,
        asked: usize,
        /// `/api/names/show` and `/api/find` wait while this is set, and the first is refused with these words
        hold: bool,
        refuse: Option<&'static str>,
    }

    /// The whole window with a server behind it, drawn with no window and clicked with egui's own events.
    struct Win {
        app: App,
        ctx: egui::Context,
        fake: Arc<Mutex<Fake>>,
    }

    fn list(state: &str, line: Option<&str>, ready: bool, part: Option<&str>) -> Value {
        json!({ "n": 0, "state": state, "line": line, "secs": null, "ready": ready, "part": part, "finishing": false })
    }

    fn texts_of(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match s {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts_of(s, out)),
            _ => {}
        }
    }

    impl Win {
        fn new(names: Value) -> Win {
            use std::io::{BufRead, BufReader, Write};
            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let mut app = App::start(None);
            app.backend = Some(Backend::at(format!("http://{}", server.local_addr().unwrap())));
            // or the test would write the app's settings
            app.saved = true;
            let fake = Arc::new(Mutex::new(Fake { names, ..Default::default() }));
            let state = fake.clone();
            std::thread::spawn(move || {
                for s in server.incoming() {
                    let (mut s, state) = (s.unwrap(), state.clone());
                    std::thread::spawn(move || {
                        let head: Vec<String> = BufReader::new(&s).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                        let first = head.first().cloned().unwrap_or_default();
                        let path = first.split(' ').nth(1).unwrap_or_default().replace("&t=0", "").replace("?t=0", "");
                        if first.starts_with("POST ") {
                            state.lock().unwrap().posts.push(path.clone());
                        }
                        while (path == "/api/names/show" || path.starts_with("/api/find?")) && state.lock().unwrap().hold {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        let mut f = state.lock().unwrap();
                        let (mut code, mut body) = ("200 OK", json!({}).to_string());
                        match path.as_str() {
                            "/api/names" => {
                                f.asked += 1;
                                body = f.names.to_string();
                                if f.names.is_null() {
                                    code = "500 Internal Server Error";
                                }
                            }
                            "/api/staged" => f.staged += 1,
                            "/api/world" => body = json!(f.tiles).to_string(),
                            p if p.starts_with("/api/find?") => body = json!([{ "path": "/0x1234abcd", "dir": false }]).to_string(),
                            "/api/names/show" => match f.refuse {
                                Some(why) => (code, body) = ("400 Bad Request", why.into()),
                                None => f.names = list("ok", None, false, None),
                            },
                            "/api/langs" => body = json!([{ "code": "en", "name": "English", "machine": false }]).to_string(),
                            p if p.starts_with("/api/job?") => f.names = list("building", Some("step 1 of 2"), false, None),
                            p if p.starts_with("/api/ls?") => {
                                f.read += 1;
                                body = json!([]).to_string();
                            }
                            _ => {}
                        }
                        drop(f);
                        let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    });
                }
            });
            Win { app, ctx: egui::Context::default(), fake }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
            // the next look at the list doesn't wait
            self.app.names.asked = None;
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), events, ..Default::default() };
            let app = &mut self.app;
            let mut o = self.ctx.run_ui(raw, |ui| app.draw(ui));
            o.textures_delta.clear(); // nothing draws them here
            let mut now = Vec::new();
            o.shapes.iter().for_each(|s| texts_of(&s.shape, &mut now));
            now
        }

        /// Draws until `ok` says so: what is shown then.
        fn until(&mut self, what: &str, ok: impl Fn(&[String]) -> bool) -> Vec<String> {
            let mut shown = Vec::new();
            for _ in 0..1000 {
                shown = self.frame(vec![]).into_iter().map(|(t, _)| t).collect();
                if ok(&shown) {
                    return shown;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("{what}: {shown:?}")
        }

        fn shows(&mut self, text: &str) -> Vec<String> {
            self.until(text, |s| s.iter().any(|t| t == text))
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

        fn posts(&self) -> Vec<String> {
            std::mem::take(&mut self.fake.lock().unwrap().posts)
        }
    }

    const NONE: &str = "No name list yet, so entries show as hashes. Build it now (in the background)?";
    const BUILDING: &str = "The names of the game's files are being collected. This takes a few minutes, and you can go on working.";
    const BROWSE: &str = "Choose an entry on the left.";

    fn has(shown: &[String], text: &str) -> bool {
        shown.iter().any(|t| t == text)
    }

    /// From no list to a list that is shown, with the window open all the time.
    #[test]
    fn names_that_come_are_shown_by_a_click() {
        let mut w = Win::new(list("none", None, false, None));
        w.shows(NONE);
        w.click("Build it from the game's files");
        let shown = w.shows(BUILDING);
        assert_eq!(w.posts(), ["/api/job?kind=names-build-offline"]);
        assert!(has(&shown, BROWSE) && !has(&shown, NONE) && !has(&shown, "Show them") && !has(&shown, WAYS[0].1), "{shown:?}");
        // it broke: why, and both ways again. Only the second one downloads
        w.fake.lock().unwrap().names = list("failed", Some("it broke"), false, None);
        let shown = w.shows("The name list could not be made: it broke");
        assert!(has(&shown, WAYS[0].1) && !has(&shown, BUILDING), "{shown:?}");
        w.click("Build it and add ViceViewerVI's list");
        w.shows(BUILDING);
        assert_eq!(w.posts(), ["/api/job?kind=names-build-quick"]);
        // the first names are there while the rest is still collected
        w.fake.lock().unwrap().names = list("building", None, true, None);
        let shown = w.shows("New names are ready.");
        assert!(has(&shown, BUILDING) && !has(&shown, WAYS[0].1), "{shown:?}");
        let read = w.fake.lock().unwrap().read;
        w.fake.lock().unwrap().hold = true;
        w.click("Show them");
        // while they are read no tab can be used, and nothing is asked twice
        let shown = w.shows("Reading the names…");
        assert!(!has(&shown, BROWSE) && !has(&shown, "Show them"), "{shown:?}");
        assert_eq!(w.fake.lock().unwrap().read, read);
        w.fake.lock().unwrap().hold = false;
        let shown = w.until("the names are in", |s| !has(s, "Reading the names…") && !has(s, "New names are ready."));
        assert!(has(&shown, BROWSE), "{shown:?}");
        assert_eq!((w.posts(), w.fake.lock().unwrap().read), (vec!["/api/names/show".to_string()], read + 1));
    }

    /// The server does not take the new names: why is shown, the tabs stay as they are, and it can be tried again.
    #[test]
    fn names_that_are_refused_leave_the_window_as_it_is() {
        let mut w = Win::new(list("ok", None, true, None));
        const WHY: &str = "the game's files changed since the window opened. Close vicerpf and open it again";
        w.fake.lock().unwrap().refuse = Some(WHY);
        w.click("Show them");
        let shown = w.shows(WHY);
        assert!(has(&shown, BROWSE) && has(&shown, "Show them"), "{shown:?}");
        assert_eq!(w.fake.lock().unwrap().read, 1);
        w.fake.lock().unwrap().refuse = None;
        w.click("Show them");
        let shown = w.until("the names are in", |s| !has(s, "New names are ready."));
        assert!(!has(&shown, WHY), "{shown:?}");
    }

    /// A list that lacks names says so. One that is whole says nothing.
    #[test]
    fn a_list_that_is_whole_says_nothing() {
        let mut w = Win::new(list("ok", None, false, Some("the download failed")));
        let shown = w.shows("Some names are missing: the download failed");
        assert!(has(&shown, WAYS[1].1), "{shown:?}");
        // names that can be shown come first: what they lack is said once they are in
        w.fake.lock().unwrap().names = list("ok", None, true, Some("the download failed"));
        let shown = w.shows("New names are ready.");
        assert!(!shown.iter().any(|t| t.contains("names are missing")), "{shown:?}");
        w.fake.lock().unwrap().names = list("ok", None, false, None);
        let shown = w.until("no line", |s| !s.iter().any(|t| t.contains("names are missing")));
        assert!(!has(&shown, WAYS[1].1) && has(&shown, BROWSE), "{shown:?}");
    }

    /// A read of the list's state that fails changes nothing: the line stays, and it is read again.
    #[test]
    fn a_read_that_fails_leaves_the_line() {
        let mut w = Win::new(list("none", None, false, None));
        w.shows(NONE);
        w.fake.lock().unwrap().names = Value::Null;
        let from = w.fake.lock().unwrap().asked;
        while w.fake.lock().unwrap().asked < from + 5 {
            assert!(w.frame(vec![]).iter().any(|(t, _)| t == NONE));
            std::thread::sleep(Duration::from_millis(5));
        }
        w.fake.lock().unwrap().names = list("building", None, false, None);
        w.shows(BUILDING);
    }

    /// Hits found with the old names have paths that are gone: they go, and one that is still to come is not shown.
    #[test]
    fn hits_with_the_old_names_go() {
        let mut w = Win::new(list("ok", None, false, None));
        const HIT: &str = "0x1234abcd";
        w.app.tab = crate::Tab::Tools;
        w.click("Search entries, or a texture's hash");
        w.frame(vec![egui::Event::Text("abc".into())]);
        w.click("Search");
        w.shows(HIT);
        w.fake.lock().unwrap().names = list("ok", None, true, None);
        w.click("Show them");
        w.until("the names are in", |s| !has(s, "New names are ready.") && !has(s, "Reading the names…") && !has(s, HIT));
        // the next search is on its way when the names come
        w.fake.lock().unwrap().hold = true;
        w.click("Search");
        w.shows("Searching…");
        w.app.tools.names_shown();
        assert!(!has(&w.frame(vec![]).into_iter().map(|(t, _)| t).collect::<Vec<_>>(), "Searching…"));
        w.fake.lock().unwrap().hold = false;
        for _ in 0..60 {
            assert!(!w.frame(vec![]).iter().any(|(t, _)| t == HIT));
            std::thread::sleep(Duration::from_millis(5));
        }
        // and one after that is
        w.click("Search");
        w.shows(HIT);
    }

    /// The staged files are listed by their paths, so they are read again.
    #[test]
    fn the_staged_files_are_read_again() {
        // the tab reads them again by itself when it was not drawn for 700 ms, so a slow round says nothing
        for _ in 0..20 {
            let mut w = Win::new(list("ok", None, true, None));
            w.app.tab = crate::Tab::Changes;
            w.shows("New names are ready.");
            while w.fake.lock().unwrap().staged == 0 {
                w.frame(vec![]);
            }
            let before = w.fake.lock().unwrap().staged;
            let start = Instant::now();
            w.click("Show them");
            w.until("the names are in", |s| !has(s, "New names are ready.") && !has(s, "Reading the names…"));
            while start.elapsed() < Duration::from_millis(600) && w.fake.lock().unwrap().staged == before {
                w.frame(vec![]);
                std::thread::sleep(Duration::from_millis(5));
            }
            if start.elapsed() < Duration::from_millis(600) {
                return;
            }
        }
        panic!("they are not read again");
    }

    /// Without names the paths of the terrain tiles are hashes and the World tab has none. With the names it lists them.
    #[test]
    fn the_world_tiles_are_read_again() {
        let mut w = Win::new(list("ok", None, true, None));
        w.app.tab = crate::Tab::World;
        w.shows("Tile");
        assert_eq!(w.app.world.tiles(), [""; 0]);
        w.fake.lock().unwrap().tiles = vec!["s02_w01", "s02_w02"];
        w.click("Show them");
        w.until("the names are in", |s| !has(s, "New names are ready.") && !has(s, "Reading the names…") && has(s, "Tile"));
        assert_eq!(w.app.world.tiles(), ["s02_w01", "s02_w02"]);
    }

    /// Dropped before the server is ready, or with no game folder chosen: the window names the zip, and it still waits once the server is there.
    #[test]
    fn a_zip_dropped_at_the_start_waits() {
        let mut w = Win::new(list("ok", None, false, None));
        let ready = w.app.backend.take();
        let dir = std::env::temp_dir().join(format!("vicerpf-app-start-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, holds) in [("a.zip", "PK vicerpf-mod.json"), ("b.zip", "PK vicerpf-mod.json"), ("car.zip", "PK"), ("other.zip", "PK")] {
            std::fs::write(dir.join(name), holds).unwrap();
        }
        let drop_one = |w: &mut Win, name: &str| {
            let raw = egui::RawInput { dropped_files: vec![Arc::new(crate::tests::File(dir.join(name)))], ..Default::default() };
            let app = &mut w.app;
            w.ctx.run_ui(raw, |ui| app.draw(ui)).textures_delta.clear();
        };
        drop_one(&mut w, "a.zip");
        w.shows("Choose the game folder");
        w.shows("a.zip is waiting.");
        w.app.backend = Some(Backend::reading("x.rpf"));
        drop_one(&mut w, "b.zip");
        let shown = w.shows("Reading the archives: x.rpf");
        assert!(has(&shown, "a.zip is waiting.") && has(&shown, "b.zip is waiting."), "{shown:?}");
        w.app.backend = ready;
        // this server has no launcher chosen
        let shown = w.shows("Which launcher do you play with?");
        assert!(has(&shown, "a.zip is waiting.") && has(&shown, "b.zip is waiting."), "{shown:?}");
        // GTA V mods wait too, one at a time: the next one is refused with a line
        let mut w = Win::new(list("ok", None, false, None));
        w.app.backend = Some(Backend::reading("x.rpf"));
        drop_one(&mut w, "car.zip");
        let shown = w.shows("car.zip is waiting.");
        assert!(!shown.iter().any(|t| t.starts_with("One moment")), "{shown:?}");
        drop_one(&mut w, "other.zip");
        let shown = w.shows("One moment, vicerpf is still busy with the mod before this one.");
        assert!(has(&shown, "car.zip is waiting.") && !has(&shown, "other.zip is waiting."), "{shown:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file is still being staged or saved in Browse, whichever tab is shown: the names wait for it.
    #[test]
    fn a_file_on_its_way_comes_first() {
        let mut w = Win::new(list("ok", None, true, None));
        w.app.tab = crate::Tab::Tools;
        w.app.browse.busy = 1;
        w.click("Show them");
        assert!(!w.app.names.showing());
        w.app.browse.busy = 0;
        w.click("Show them");
        w.until("the names are in", |s| !has(s, "New names are ready.") && !has(s, "Reading the names…"));
        assert_eq!(w.posts(), ["/api/names/show"]);
    }

    /// Typed text that is not staged would be lost, and so would an answer that is still to come.
    #[test]
    fn typed_text_and_open_answers_come_first() {
        let (w, t) = (Win::new(list("ok", None, true, None)), Texts::default());
        let b = w.app.backend.as_ref().unwrap();
        let first = "Your typed text is not staged yet. Stage it first.";
        for (typed, idle, sends) in [(true, true, false), (false, false, false), (false, true, true)] {
            let (mut line, ctx) = (NamesLine::default(), egui::Context::default());
            let mut frame = |events| {
                let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), events, ..Default::default() };
                let mut o = ctx.run_ui(raw, |ui| {
                    line.ui(ui, b, &t, typed, idle);
                });
                o.textures_delta.clear();
                let mut now = Vec::new();
                o.shapes.iter().for_each(|s| texts_of(&s.shape, &mut now));
                (now, line.showing())
            };
            let mut at = None;
            for _ in 0..1000 {
                let (now, _) = frame(vec![]);
                if let Some(r) = now.iter().find(|(t, _)| t == "Show them") {
                    assert_eq!(now.iter().any(|(t, _)| t == first), typed);
                    at = Some(r.1.center());
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let pos = at.unwrap();
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(vec![egui::Event::PointerMoved(pos)]);
            frame(vec![button(true)]);
            assert_eq!(frame(vec![button(false)]).1, sends, "typed {typed}, idle {idle}");
        }
    }
}
