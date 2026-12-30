//! The native app's week-one test (plan.md 4c), kept as `vicerpf-app --week-one`: before anything is built on egui, check it can do what the app
//! must. Chinese typed with an input method in a search box and an editor, the package's whole entry list (1,255,039
//! rows) scrolled, sorted and filtered under 16 ms a frame, and 5,000 pictures under a memory cap.
//!
//!     vicerpf-app --week-one <list.jsonl> [<pictures folder>] [--auto <report.txt>]
//!
//! `list.jsonl` is what `vicerpf ls <archive> -r -l --json` prints, for every archive. The pictures are PNGs, such as
//! `vicerpf convert` writes for a texture store. `--auto` runs a fixed script of scrolling, filtering, sorting and
//! paging through the pictures by itself, writes the frame times to the report, and closes.

use eframe::egui;
use rayon::prelude::*;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Instant;

const ROW_H: f32 = 18.0;
const TILE: usize = 64;
/// Pictures kept on the GPU at once: 2,048 of 64 x 64 RGBA is 32 MiB.
const PICTURE_CAP: usize = 2048;

struct Row {
    path: Box<str>,
    lower: Box<str>,
    size: u64,
    stored: u64,
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    List,
    Pictures,
    Typing,
}

struct App {
    started: Instant,
    first_frame_ms: Option<f64>,
    rows: std::sync::Arc<Vec<Row>>,
    shown: Vec<u32>,
    /// filtering and sorting run on a worker; the list shows the last result until the next is ready
    jobs: mpsc::Sender<(String, (u8, bool))>,
    results: mpsc::Receiver<(String, (u8, bool), Vec<u32>, f64)>,
    asked_for: (String, (u8, bool)),
    query: String,
    sort: (u8, bool),
    editor: String,
    tab: Tab,
    pictures: Vec<PathBuf>,
    textures: HashMap<usize, egui::TextureHandle>,
    used: VecDeque<usize>,
    asked: HashMap<usize, ()>,
    to_load: mpsc::Sender<(usize, PathBuf)>,
    loaded: mpsc::Receiver<(usize, Option<egui::ColorImage>)>,
    times: Vec<(String, f64)>,
    /// time between frames as the window shows them (building, drawing and presenting), by phase
    intervals: Vec<(String, f64)>,
    last_frame: Option<Instant>,
    phase: String,
    events: Vec<String>,
    auto: Option<(PathBuf, u64)>,
    scroll: f32,
}

fn load_list(path: &Path) -> Vec<Row> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    let lines: Vec<&str> = text.lines().collect();
    lines
        .par_iter()
        .filter_map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).ok()?;
            let p = v["path"].as_str()?;
            Some(Row { path: p.into(), lower: p.to_lowercase().into(), size: v["size"].as_u64().unwrap_or(0), stored: v["stored"].as_u64().unwrap_or(0) })
        })
        .collect()
}

/// The rows whose path holds `q` (any case), sorted by column `col` (path, size, stored), ascending or not.
fn filter_sort(rows: &[Row], q: &str, (col, asc): (u8, bool)) -> Vec<u32> {
    let q = q.to_lowercase();
    let mut shown: Vec<u32> = (0..rows.len() as u32).into_par_iter().filter(|&i| q.is_empty() || rows[i as usize].lower.contains(&q)).collect();
    shown.par_sort_unstable_by(|&a, &b| {
        let (a, b) = (&rows[a as usize], &rows[b as usize]);
        let o = match col {
            0 => a.path.cmp(&b.path),
            1 => a.size.cmp(&b.size),
            _ => a.stored.cmp(&b.stored),
        };
        if asc { o } else { o.reverse() }
    });
    shown
}

fn find_pngs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if out.len() >= 5000 {
            return;
        }
        if p.is_dir() {
            find_pngs(&p, out);
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
            out.push(p);
        }
    }
}

/// A PNG made into a TILE x TILE picture (box filter, letterboxed); None when it cannot be read.
fn thumbnail(path: &Path) -> Option<egui::ColorImage> {
    let mut d = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = d.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = info.color_type.samples();
    let px = |x: usize, y: usize| {
        let o = (y * w + x) * ch;
        match ch {
            4 => [buf[o], buf[o + 1], buf[o + 2], buf[o + 3]],
            2 => [buf[o], buf[o], buf[o], buf[o + 1]],
            _ => [buf[o], buf[o + 1], buf[o + 2], 255],
        }
    };
    let scale = (w.max(h) as f32 / TILE as f32).max(1.0);
    let (tw, th) = (((w as f32 / scale) as usize).max(1), ((h as f32 / scale) as usize).max(1));
    let mut out = vec![0u8; TILE * TILE * 4];
    for ty in 0..th {
        for tx in 0..tw {
            let (x0, y0) = ((tx as f32 * scale) as usize, (ty as f32 * scale) as usize);
            let (x1, y1) = ((((tx + 1) as f32 * scale) as usize).clamp(x0 + 1, w), (((ty + 1) as f32 * scale) as usize).clamp(y0 + 1, h));
            let mut s = [0u32; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    for (a, b) in s.iter_mut().zip(px(x, y)) {
                        *a += b as u32;
                    }
                }
            }
            let n = ((x1 - x0) * (y1 - y0)) as u32;
            let o = ((ty + (TILE - th) / 2) * TILE + tx + (TILE - tw) / 2) * 4;
            for i in 0..4 {
                out[o + i] = (s[i] / n) as u8;
            }
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([TILE, TILE], &out))
}

impl App {
    fn new(cc: &eframe::CreationContext, list: &Path, pictures: Option<&Path>, auto: Option<PathBuf>) -> Self {
        let started = Instant::now();
        let mut events = vec![];
        crate::fonts::set(&cc.egui_ctx, "en");
        let t = Instant::now();
        let rows = load_list(list);
        events.push(format!("list: {} rows read in {:.0} ms", rows.len(), t.elapsed().as_secs_f64() * 1e3));
        let mut pics = vec![];
        if let Some(d) = pictures {
            find_pngs(d, &mut pics);
        }
        events.push(format!("pictures: {}", pics.len()));
        let (to_load, rx) = mpsc::channel::<(usize, PathBuf)>();
        let (tx, loaded) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        // decoding off the frame: a few workers take the pictures asked for, newest first
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        for _ in 0..4 {
            let (rx, tx, ctx) = (rx.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || loop {
                let Ok((i, p)) = rx.lock().unwrap().recv() else { return };
                if tx.send((i, thumbnail(&p))).is_err() {
                    return;
                }
                ctx.request_repaint();
            });
        }
        let shown = (0..rows.len() as u32).collect();
        let rows = std::sync::Arc::new(rows);
        let (jobs, job_rx) = mpsc::channel::<(String, (u8, bool))>();
        let (res_tx, results) = mpsc::channel();
        {
            let (rows, ctx) = (rows.clone(), cc.egui_ctx.clone());
            std::thread::spawn(move || {
                while let Ok(mut job) = job_rx.recv() {
                    // only the newest request counts
                    while let Ok(newer) = job_rx.try_recv() {
                        job = newer;
                    }
                    let t = Instant::now();
                    let shown = filter_sort(&rows, &job.0, job.1);
                    if res_tx.send((job.0, job.1, shown, t.elapsed().as_secs_f64() * 1e3)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        App {
            started,
            first_frame_ms: None,
            rows,
            shown,
            jobs,
            results,
            asked_for: (String::new(), (0, true)),
            query: String::new(),
            sort: (0, true),
            editor: String::new(),
            tab: Tab::List,
            pictures: pics,
            textures: HashMap::new(),
            used: VecDeque::new(),
            asked: HashMap::new(),
            to_load,
            loaded,
            times: vec![],
            intervals: vec![],
            last_frame: None,
            phase: "list scroll".into(),
            events,
            auto: auto.map(|p| (p, 0)),
            scroll: 0.0,
        }
    }

    fn sort_by(&mut self, col: u8) {
        self.sort = if self.sort.0 == col { (col, !self.sort.1) } else { (col, true) };
    }

    /// The fixed script of `--auto`, one step a frame.
    fn script(&mut self, ctx: &egui::Context) {
        let Some((_, frame)) = self.auto.as_mut() else { return };
        *frame += 1;
        let f = *frame;
        ctx.request_repaint();
        match f {
            1..=600 => self.scroll += 2_000.0,
            601 => {
                self.phase = "list filtered".into();
                self.query = "pausemenu".into();
                self.scroll = 0.0;
            }
            602..=800 => self.scroll += 500.0,
            801 => {
                self.phase = "list sorted by size".into();
                self.sort = (1, false);
                self.scroll = 0.0;
            }
            802..=1000 => self.scroll += 2_000.0,
            1001 => {
                self.phase = "list unfiltered, sorted by name".into();
                self.query.clear();
                self.sort = (0, true);
                self.scroll = 0.0;
            }
            1002..=1300 => self.scroll += 50_000.0,
            1301 => {
                self.phase = "pictures".into();
                self.tab = Tab::Pictures;
                self.scroll = 0.0;
            }
            1302..=2300 => self.scroll += 40.0,
            2301..=2400 => self.scroll = 0.0,
            2401 => self.write_report(ctx),
            _ => {}
        }
    }

    fn write_report(&mut self, ctx: &egui::Context) {
        let Some((path, _)) = &self.auto else { return };
        let mut r = String::new();
        r += &format!("vicerpf-app week one, {} rows, {} pictures\n", self.rows.len(), self.pictures.len());
        r += &format!("first frame {:.0} ms after start\n", self.first_frame_ms.unwrap_or(0.0));
        let mut phases: Vec<&str> = vec![];
        for (p, _) in &self.times {
            if !phases.contains(&p.as_str()) {
                phases.push(p);
            }
        }
        r += "frame build time (the app's own work each frame), by phase:\n";
        for p in phases {
            let mut v: Vec<f64> = self.times.iter().filter(|t| t.0 == p).map(|t| t.1).collect();
            v.sort_by(f64::total_cmp);
            let q = |x: f64| v[((v.len() - 1) as f64 * x) as usize];
            r += &format!("  {p}: {} frames, median {:.2} ms, 95% {:.2} ms, 99% {:.2} ms, max {:.2} ms, over 16 ms {}\n", v.len(), q(0.5), q(0.95), q(0.99), q(1.0), v.iter().filter(|t| **t > 16.0).count());
        }
        r += "time between frames (building, drawing and presenting, no vsync), by phase:\n";
        let mut seen: Vec<&str> = vec![];
        for (p, _) in &self.intervals {
            if seen.contains(&p.as_str()) {
                continue;
            }
            seen.push(p);
            let mut v: Vec<f64> = self.intervals.iter().filter(|t| t.0 == *p).map(|t| t.1).collect();
            v.sort_by(f64::total_cmp);
            let q = |x: f64| v[((v.len() - 1) as f64 * x) as usize];
            r += &format!("  {p}: median {:.2} ms, 95% {:.2} ms, 99% {:.2} ms, max {:.2} ms, over 16 ms {}\n", q(0.5), q(0.95), q(0.99), q(1.0), v.iter().filter(|t| **t > 16.0).count());
        }
        r += &format!("pictures on the GPU at the end: {} (cap {PICTURE_CAP}, {} KiB each)\n", self.textures.len(), TILE * TILE * 4 / 1024);
        for e in &self.events {
            r += &format!("{e}\n");
        }
        std::fs::write(path, r).expect("writing the report");
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (i, name) in ["Path", "Size", "Stored"].into_iter().enumerate() {
                let mark = if self.sort.0 == i as u8 { if self.sort.1 { " ▲" } else { " ▼" } } else { "" };
                if ui.button(format!("{name}{mark}")).clicked() {
                    self.sort_by(i as u8);
                }
            }
            ui.label(format!("{} of {} rows", self.shown.len(), self.rows.len()));
        });
        let mut area = egui::ScrollArea::vertical().auto_shrink(false);
        if self.auto.is_some() {
            area = area.vertical_scroll_offset(self.scroll.min(self.shown.len() as f32 * ROW_H));
        }
        area.show_rows(ui, ROW_H, self.shown.len(), |ui, range| {
            for i in range {
                let r = &self.rows[self.shown[i] as usize];
                ui.horizontal(|ui| {
                    ui.add_sized([110.0, ROW_H], egui::Label::new(r.size.to_string()));
                    ui.add_sized([110.0, ROW_H], egui::Label::new(r.stored.to_string()));
                    ui.label(&*r.path);
                });
            }
        });
    }

    fn pictures(&mut self, ui: &mut egui::Ui) {
        while let Ok((i, img)) = self.loaded.try_recv() {
            if let Some(img) = img {
                let t = ui.ctx().load_texture(format!("pic{i}"), img, egui::TextureOptions::LINEAR);
                self.textures.insert(i, t);
                self.used.push_back(i);
            }
        }
        // the cap: the pictures used longest ago go first
        while self.textures.len() > PICTURE_CAP {
            let Some(old) = self.used.pop_front() else { break };
            if self.textures.remove(&old).is_some() {
                self.asked.remove(&old);
            }
        }
        let per_row = ((ui.available_width() / (TILE as f32 + 4.0)) as usize).max(1);
        let rows = self.pictures.len().div_ceil(per_row);
        let mut area = egui::ScrollArea::vertical().auto_shrink(false);
        if self.auto.is_some() {
            area = area.vertical_scroll_offset(self.scroll.min(rows as f32 * (TILE as f32 + 4.0)));
        }
        area.show_rows(ui, TILE as f32 + 4.0, rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    for i in row * per_row..((row + 1) * per_row).min(self.pictures.len()) {
                        let size = egui::vec2(TILE as f32, TILE as f32);
                        if let Some(t) = self.textures.get(&i) {
                            ui.image((t.id(), size));
                            self.used.push_back(i);
                        } else {
                            if self.asked.insert(i, ()).is_none() {
                                let _ = self.to_load.send((i, self.pictures[i].clone()));
                            }
                            ui.add_sized(size, egui::Spinner::new());
                        }
                    }
                });
            }
        });
        // keep the use list from growing without end
        if self.used.len() > PICTURE_CAP * 8 {
            let keep: std::collections::HashSet<usize> = self.used.iter().rev().take(PICTURE_CAP * 2).copied().collect();
            self.used.retain(|i| keep.contains(i));
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        let t = Instant::now();
        if let (Some(last), true) = (self.last_frame, self.auto.is_some()) {
            self.intervals.push((self.phase.clone(), last.elapsed().as_secs_f64() * 1e3));
        }
        self.last_frame = Some(t);
        if self.first_frame_ms.is_none() {
            self.first_frame_ms = Some(self.started.elapsed().as_secs_f64() * 1e3);
        }
        self.script(ctx);
        let want = (self.query.clone(), self.sort);
        if want != self.asked_for {
            let _ = self.jobs.send(want.clone());
            self.asked_for = want;
        }
        while let Ok((q, sort, shown, ms)) = self.results.try_recv() {
            self.events.push(format!("filter {q:?}, sort {sort:?}: {} rows in {ms:.1} ms (on the worker)", shown.len()));
            self.shown = shown;
        }
        egui::Panel::top("tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::List, "Entries");
                ui.selectable_value(&mut self.tab, Tab::Pictures, "Pictures");
                ui.selectable_value(&mut self.tab, Tab::Typing, "Typing test");
                ui.separator();
                ui.label("Search:");
                ui.add(egui::TextEdit::singleline(&mut self.query).desired_width(300.0).hint_text("名字 or name"));
            });
        });
        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::List => self.list(ui),
            Tab::Pictures => self.pictures(ui),
            Tab::Typing => {
                ui.label("Type Chinese with Microsoft Pinyin here and in the search box above. The candidate window should sit at the cursor.");
                ui.add(egui::TextEdit::multiline(&mut self.editor).desired_rows(12).desired_width(f32::INFINITY));
                ui.label(format!("{} characters", self.editor.chars().count()));
            }
        });
        let ms = t.elapsed().as_secs_f64() * 1e3;
        if self.auto.is_some() {
            self.times.push((self.phase.clone(), ms));
        }
    }
}

pub fn run(args: Vec<String>) -> eframe::Result {
    let auto = args.iter().position(|a| a == "--auto").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let plain: Vec<&String> = args.iter().enumerate().filter(|(i, a)| !a.starts_with("--") && (*i == 0 || args[i - 1] != "--auto")).map(|(_, a)| a).collect();
    let Some(list) = plain.first().map(PathBuf::from) else {
        eprintln!("usage: vicerpf-app --week-one <list.jsonl> [<pictures folder>] [--auto <report.txt>]");
        std::process::exit(2);
    };
    let pictures = plain.get(1).map(PathBuf::from);
    let mut opts = eframe::NativeOptions::default();
    opts.viewport = egui::ViewportBuilder::default().with_inner_size([1280.0, 720.0]).with_title("vicerpf (week one)");
    // no vsync in --auto, so the frame times are the app's and not the screen's
    if auto.is_some() {
        opts.wgpu_options.surface.present_mode = eframe::wgpu::PresentMode::AutoNoVsync;
    }
    eframe::run_native("vicerpf-app", opts, Box::new(move |cc| Ok(Box::new(App::new(cc, &list, pictures.as_deref(), auto)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_sort_keeps_matches_in_the_order_asked() {
        let row = |p: &str, size| Row { path: p.into(), lower: p.to_lowercase().into(), size, stored: 0 };
        let rows = vec![row("b/Pause.ztd", 5), row("a/x.rpf", 9), row("c/pausemenu.ztd", 1)];
        assert_eq!(filter_sort(&rows, "PAUSE", (0, true)), [0, 2]);
        assert_eq!(filter_sort(&rows, "", (1, false)), [1, 0, 2]);
        assert_eq!(filter_sort(&rows, "none", (0, true)), Vec::<u32>::new());
    }
}
