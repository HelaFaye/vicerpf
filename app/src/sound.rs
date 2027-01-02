//! Sound packs: a pack's streams, each one's waveform and spectrogram, played alone or as layers together.
//! The streams come decoded from the backend's /api/pcm (16-bit WAV) and play through cpal.

use crate::backend::{enc, Backend};
use crate::browse::{strings, WARN};
use crate::Texts;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const NO_DEVICE: &str = "No audio device was found, so sound cannot play here.";

/// A decoded stream: 16-bit samples, channels interleaved.
struct Pcm {
    rate: u32,
    ch: usize,
    data: Vec<i16>,
}

impl Pcm {
    fn frames(&self) -> usize {
        self.data.len() / self.ch
    }
}

/// The samples of a 16-bit WAV (what /api/pcm sends).
fn wav(b: &[u8]) -> Result<Pcm, String> {
    let bad = || "The stream did not come as a 16-bit WAV.".to_string();
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err(bad());
    }
    let (mut fmt, mut at) = (None, 12);
    while at + 8 <= b.len() {
        let n = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &b[at + 8..(at + 8).saturating_add(n).min(b.len())];
        match &b[at..at + 4] {
            b"fmt " if body.len() >= 16 => fmt = Some((u16::from_le_bytes([body[2], body[3]]) as usize, u32::from_le_bytes(body[4..8].try_into().unwrap()), u16::from_le_bytes([body[14], body[15]]))),
            b"data" => {
                let (ch, rate, bits) = fmt.ok_or_else(bad)?;
                if bits != 16 || ch == 0 || rate == 0 {
                    return Err(bad());
                }
                return Ok(Pcm { rate, ch, data: body.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect() });
            }
            _ => {}
        }
        at = at.saturating_add(8 + n + (n & 1));
    }
    Err(bad())
}

/// The low and high of each of `w` columns of `d` (low > high: the column has no samples).
fn columns(d: &[f32], w: usize) -> Vec<(f32, f32)> {
    let per = (d.len() / w).max(1);
    (0..w).map(|x| d.get(x * per..((x + 1) * per).min(d.len())).unwrap_or(&[]).iter().fold((1f32, -1f32), |(lo, hi), &v| (lo.min(v), hi.max(v)))).collect()
}

/// In place, the FFT of re/im (length a power of 2).
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut b = n >> 1;
        while j & b != 0 {
            j ^= b;
            b >>= 1;
        }
        j ^= b;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let a = -2.0 * std::f32::consts::PI / len as f32;
        for i in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (a * k as f32).sin_cos();
                let (x, y) = (i + k, i + k + len / 2);
                let (tr, ti) = (re[y] * c - im[y] * s, re[y] * s + im[y] * c);
                re[y] = re[x] - tr;
                im[y] = im[x] - ti;
                re[x] += tr;
                im[x] += ti;
            }
        }
        len <<= 1;
    }
}

/// `w` columns of 1,024-sample windows over `d`, each `h` levels in dB (-100 to 0), the top row (high frequencies) first.
fn spectrogram(d: &[f32], w: usize, h: usize) -> Vec<Vec<f32>> {
    const N: usize = 1024;
    (0..w)
        .map(|x| {
            let at = x * d.len().saturating_sub(N) / w;
            let mut re: Vec<f32> = (0..N).map(|i| d.get(at + i).copied().unwrap_or(0.0) * (0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N as f32).cos())).collect();
            let mut im = vec![0f32; N];
            fft(&mut re, &mut im);
            (0..h)
                .map(|y| {
                    let k = (h - 1 - y) * (N / 2) / h;
                    (20.0 * (re[k].hypot(im[k]) / (N as f32 / 4.0) + 1e-9).log10()).clamp(-100.0, 0.0)
                })
                .collect()
        })
        .collect()
}

/// The first channel's waveform on the top half, its spectrogram on the lower.
fn picture(p: &Pcm, w: usize, h: usize) -> egui::ColorImage {
    let d: Vec<f32> = p.data.iter().step_by(p.ch).map(|&v| v as f32 / 32768.0).collect();
    let mut img = egui::ColorImage::filled([w, 2 * h], egui::Color32::from_gray(0x11));
    for (x, (lo, hi)) in columns(&d, w).into_iter().enumerate() {
        if hi >= lo {
            let top = (((0.5 - hi * 0.5) * h as f32) as usize).min(h - 1);
            let bottom = (((0.5 - lo * 0.5) * h as f32) as usize).clamp(top + 1, h);
            (top..bottom).for_each(|y| img[(x, y)] = egui::Color32::from_rgb(0x99, 0xcc, 0xff));
        }
    }
    for (x, col) in spectrogram(&d, w, h).into_iter().enumerate() {
        for (y, db) in col.into_iter().enumerate() {
            let v = (db + 100.0) * 2.55;
            img[(x, h + y)] = egui::Color32::from_rgb(v as u8, (v * 0.6) as u8, 255 - v as u8);
        }
    }
    img
}

/// What plays: the voices (a stream and its gain, 0 when muted) on one clock, `pos` in the streams' frames.
struct Mix {
    voices: Vec<(Arc<Pcm>, f32)>,
    pos: f64,
    step: f64,
    scale: f32,
}

impl Mix {
    /// The next output frame (left, right).
    fn next(&mut self) -> [f32; 2] {
        let (i, f) = (self.pos as usize, self.pos.fract() as f32);
        let mut s = [0f32; 2];
        for (p, g) in &self.voices {
            if *g == 0.0 || i + 1 >= p.frames() {
                continue;
            }
            for (c, out) in s.iter_mut().enumerate() {
                let k = c.min(p.ch - 1);
                let (a, b) = (p.data[i * p.ch + k] as f32, p.data[(i + 1) * p.ch + k] as f32);
                *out += (a + (b - a) * f) / 32768.0 * g;
            }
        }
        self.pos += self.step;
        s.map(|v| v * self.scale)
    }
}

struct Player {
    _out: cpal::Stream,
    mix: Arc<Mutex<Mix>>,
    /// the stream playing alone, or None for the layers
    what: Option<usize>,
}

fn build<T: cpal::SizedSample + cpal::FromSample<f32>>(dev: &cpal::Device, cfg: cpal::StreamConfig, m: Arc<Mutex<Mix>>) -> Result<cpal::Stream, cpal::Error> {
    let ch = cfg.channels as usize;
    let fill = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
        let mut m = m.lock().unwrap();
        for f in out.chunks_mut(ch) {
            let s = m.next();
            for (c, o) in f.iter_mut().enumerate() {
                *o = T::from_sample(s[c.min(1)]);
            }
        }
    };
    dev.build_output_stream(cfg, fill, |e| eprintln!("sound output: {e}"), None)
}

impl Player {
    /// Starts the voices together; the sum is scaled so that layers at full level do not clip.
    fn start(voices: Vec<(Arc<Pcm>, f32)>, what: Option<usize>) -> Result<Player, String> {
        let dev = cpal::default_host().default_output_device().ok_or(NO_DEVICE)?;
        let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
        let step = voices[0].0.rate as f64 / cfg.sample_rate() as f64;
        let mix = Arc::new(Mutex::new(Mix { scale: 1.0 / (voices.len() as f32).sqrt(), voices, pos: 0.0, step }));
        let out = match cfg.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&dev, cfg.into(), mix.clone()),
            cpal::SampleFormat::I16 => build::<i16>(&dev, cfg.into(), mix.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&dev, cfg.into(), mix.clone()),
            f => return Err(format!("{f} output is not supported")),
        }
        .map_err(|e| e.to_string())?;
        out.play().map_err(|e| e.to_string())?;
        Ok(Player { _out: out, mix, what })
    }

    /// Where it is and how long it is, in seconds; None once it has ended.
    fn at(&self) -> Option<(f64, f64)> {
        let m = self.mix.lock().unwrap();
        let rate = m.voices[0].0.rate as f64;
        let len = m.voices.iter().map(|v| v.0.frames()).max().unwrap_or(0) as f64;
        (m.pos < len).then(|| (m.pos / rate, len / rate))
    }
}

/// The extension of the file one sound of a pack is kept as: none for a codec vicerpf doesn't read.
fn ext(s: &Value) -> Option<&'static str> {
    match s["codec"].as_u64()? {
        0 | 2 => Some("wav"),
        5 => Some("xma"),
        11 => Some("opus"),
        _ => None,
    }
}

/// One sound's file, named as `vicerpf convert` names it.
fn file(s: &Value) -> Option<String> {
    Some(format!("{:03}_{}.{}", s["i"].as_u64()?, s["hash"].as_str()?, ext(s)?))
}

/// The `as` one sound's replacement is staged with: none for an impulse response, an XMA2 sound or an unknown codec.
pub(crate) fn staged_as(s: &Value) -> Option<String> {
    if !matches!(s["codec"].as_u64(), Some(0 | 11)) {
        return None;
    }
    // (a pack of one sound is replaced under its own name)
    if s["n"] == 1 { ext(s).map(|x| format!(".{x}")) } else { file(s).map(|f| format!("/{f}")) }
}

/// A sound's length, what it is, and whether it can be replaced.
fn about(s: &Value, t: &Texts) -> String {
    let codec = s["codec"].as_u64().unwrap_or(0);
    let mut d = String::new();
    if let (Some(n), true) = (s["samples"].as_u64().filter(|&n| n > 0), ext(s).is_some()) {
        let rate = if codec == 11 { 48_000 } else { s["rate"].as_u64().unwrap_or(48_000).max(1) };
        d += &format!("{:.2} s · ", n as f64 / rate as f64);
    }
    d += &match codec {
        0 => t.t("16-bit PCM").to_string(),
        2 => format!("{}, {}", t.t("impulse response"), t.t("can't be replaced")),
        5 => format!("XMA2, {}", t.t("can't be replaced")),
        11 => format!("{} {}", s["packets"].as_u64().unwrap_or(0), t.t("packets")),
        c => format!("{} 0x{c:02x}, {}", t.t("codec"), t.t("not decoded")),
    };
    if s["music"] == true {
        d += &format!(" · {}", t.t("music channel"));
    }
    d
}

/// What the buttons of one sound ask for.
pub(crate) enum Ask {
    /// GET the address and save it under this name: the game's own file, not what is played
    Save(String, String),
    /// a file for this `as`
    Replace(String),
}

/// One sound of the pack `path` on a line: its number and hash, the button that saves it, Replace…, and what it is.
pub(crate) fn line(ui: &mut egui::Ui, path: &str, s: &Value, staged: &[String], t: &Texts) -> Option<Ask> {
    let mut ask = None;
    ui.monospace(format!("{:03} · {}", s["i"].as_u64().unwrap_or(0), s["hash"].as_str().unwrap_or("")));
    if let (Some(x), Some(name)) = (ext(s), file(s)) {
        let label = match x {
            "wav" => "WAV",
            "xma" => "XMA",
            _ => "Ogg Opus",
        };
        if ui.button(label).clicked() {
            ask = Some(Ask::Save(format!("/api/audio?p={}&i={}", enc(path), s["i"]), name));
        }
    }
    if let Some(as_) = staged_as(s) {
        let mine = format!("{}{as_}", path.trim_start_matches('/'));
        if ui.button(t.t("Replace…")).clicked() {
            ask = Some(Ask::Replace(as_));
        }
        if staged.contains(&mine) {
            ui.colored_label(WARN, t.t("replaced"));
        }
    }
    ui.label(about(s, t));
    ask
}

/// Asks for a file to replace the sound staged as `as_`.
pub(crate) fn pick(as_: &str) -> Option<PathBuf> {
    let d = rfd::FileDialog::new();
    if as_.ends_with(".wav") { d.add_filter("WAV", &["wav"]) } else { d.add_filter("Ogg Opus", &["opus", "ogg"]) }.pick_file()
}

/// A pack shown: its /api/info, the streams decoded so far and their pictures, which layers are ticked.
struct Pack {
    path: String,
    info: Value,
    pcm: HashMap<usize, Arc<Pcm>>,
    pics: HashMap<usize, egui::TextureHandle>,
    on: HashMap<usize, bool>,
}

impl Pack {
    /// Streams `is`, decoded by the backend (the ones not decoded yet, at the same time).
    fn load(&mut self, b: &Backend, is: &[usize]) -> Result<Vec<Arc<Pcm>>, String> {
        let need: Vec<usize> = is.iter().copied().filter(|i| !self.pcm.contains_key(i)).collect();
        let path = &self.path;
        let got: Vec<Result<Pcm, String>> = std::thread::scope(|s| {
            let hs: Vec<_> = need.iter().map(|&i| s.spawn(move || wav(&b.get(&format!("/api/pcm?p={}&i={i}", enc(path)))?))).collect();
            hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("decoding failed".into()))).collect()
        });
        for (i, r) in need.into_iter().zip(got) {
            self.pcm.insert(i, Arc::new(r?));
        }
        Ok(is.iter().map(|i| self.pcm[i].clone()).collect())
    }

    /// The music streams played as layers (Opus), when the pack has more than one.
    fn layers(&self) -> Vec<usize> {
        let l: Vec<usize> = self.streams().iter().filter(|s| s["music"] == true && s["codec"] == 11).filter_map(|s| s["i"].as_u64().map(|i| i as usize)).collect();
        if l.len() > 1 { l } else { Vec::new() }
    }

    fn streams(&self) -> &[Value] {
        self.info["streams"].as_array().map_or(&[], Vec::as_slice)
    }
}

/// Work that holds the window for a moment: queued for the next frame, so "Decoding…" shows first.
enum Job {
    Picture(usize),
    Play(usize),
    Layers,
    /// the address and the file it goes to
    Save(String, PathBuf),
    /// the `as` and the file
    Replace(String, PathBuf),
}

#[derive(Default)]
pub struct SoundView {
    query: String,
    found: Vec<String>,
    err: Option<String>,
    pack: Option<Pack>,
    player: Option<Player>,
    job: Option<Job>,
    /// what was saved or staged last
    note: Option<String>,
    /// VICERPF_APP_SOUND (a pack's path) was looked at: it opens that pack and draws its first stream, for checks
    started: bool,
}

/// A sound pack's entry: a .awc, or one known only by its hash (16 hex digits, no extension).
fn is_pack(path: &str) -> bool {
    let last = path.rsplit('/').next().unwrap_or("");
    last.ends_with(".awc") || (last.len() == 16 && last.bytes().all(|b| b.is_ascii_hexdigit()))
}

impl SoundView {
    /// `staged`: the staged files, Browse's list.
    pub fn ui(&mut self, ui: &mut egui::Ui, b: &Backend, t: &Texts, staged: &mut Vec<String>) {
        if let Some(job) = self.job.take() {
            self.run(job, b, t, ui.ctx(), staged);
        }
        if self.player.as_ref().is_some_and(|p| p.at().is_none()) {
            self.player = None;
        }
        let mut open = None;
        let mut first = false;
        if !std::mem::replace(&mut self.started, true) {
            open = std::env::var("VICERPF_APP_SOUND").ok();
            first = open.is_some();
        }
        egui::Panel::left("sound-packs").resizable(true).default_size(380.0).show(ui, |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(t.t("Search entries (name contains)…").to_string()).desired_width(f32::INFINITY));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.query.trim().is_empty() {
                match b.json(&format!("/api/find?q={}", enc(self.query.trim()))) {
                    Ok(v) => {
                        self.found = v.as_array().into_iter().flatten().filter(|e| e["dir"] != true).filter_map(|e| e["path"].as_str()).filter(|p| is_pack(p)).map(str::to_string).collect();
                        self.err = self.found.is_empty().then(|| t.t("No sound packs match.").to_string());
                    }
                    Err(e) => self.err = Some(e),
                }
            }
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for p in &self.found {
                    let shown = self.pack.as_ref().is_some_and(|k| &k.path == p);
                    if ui.selectable_label(shown, p.trim_start_matches('/')).clicked() {
                        open = Some(p.clone());
                    }
                }
            });
        });
        if let Some(p) = open {
            self.player = None;
            self.pack = None;
            self.note = None;
            match b.json(&format!("/api/info?p={}", enc(&p))) {
                Ok(info) if info["kind"] == "audio" => {
                    self.err = None;
                    match b.json("/api/staged") {
                        Ok(v) => *staged = strings(&v),
                        Err(e) => self.err = Some(e),
                    }
                    self.pack = Some(Pack { path: p, info, pcm: HashMap::new(), pics: HashMap::new(), on: HashMap::new() });
                    if first {
                        self.job = Some(Job::Picture(0));
                    }
                }
                Ok(_) => self.err = Some(t.t("Not a sound pack.").to_string()),
                Err(e) => self.err = Some(t.t("Not shown: {error}").replace("{error}", &e)),
            }
        }
        if let Some(e) = &self.err {
            ui.colored_label(egui::Color32::LIGHT_RED, e);
        }
        if let Some(n) = &self.note {
            ui.label(n);
        }
        if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t.t("Decoding…"));
            });
            ui.ctx().request_repaint();
        }
        let Some(pack) = &mut self.pack else { return };
        let mut job = None;
        let mut stop = false;
        ui.heading(pack.path.rsplit('/').next().unwrap_or(""));
        ui.label(pack.path.trim_start_matches('/'));
        if let Some(c) = pack.info["credit"].as_str() {
            ui.label(c);
        }
        // the pack's streams go by its name above, or by why it has none
        if let Some(why) = pack.info["unnamed"].as_str() {
            ui.label(format!("{} {}", t.t("No name:"), t.t(why)));
        }
        let layers = pack.layers();
        let playing = self.player.as_ref().map(|p| p.what);
        if !layers.is_empty() {
            ui.horizontal(|ui| {
                if playing == Some(None) {
                    stop = ui.button(t.t("Stop")).clicked();
                } else if ui.button(t.t("Play the {n} layers together").replace("{n}", &layers.len().to_string())).clicked() {
                    job = Some(Job::Layers);
                }
                ui.label(t.t("Untick a layer to mute it."));
            });
        }
        if let Some((at, len)) = self.player.as_ref().and_then(Player::at) {
            ui.label(format!("{at:.1} s / {len:.1} s"));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        ui.separator();
        let streams = pack.streams().to_vec();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for s in &streams {
                let i = s["i"].as_u64().unwrap_or(0) as usize;
                let codec = s["codec"].as_u64().unwrap_or(0);
                let decoded = codec == 0 || codec == 11;
                // (wrapped: in some languages the buttons are wider than a small window)
                ui.horizontal_wrapped(|ui| {
                    match line(ui, &pack.path, s, staged, t) {
                        Some(Ask::Save(url, name)) => job = rfd::FileDialog::new().set_file_name(&name).save_file().map(|to| Job::Save(url, to)),
                        Some(Ask::Replace(as_)) => job = pick(&as_).map(|f| Job::Replace(as_, f)),
                        None => {}
                    }
                    if layers.contains(&i) {
                        let on = pack.on.entry(i).or_insert(true);
                        if ui.checkbox(on, t.t("layer")).changed() {
                            if let (Some(p), Some(k)) = (self.player.as_ref().filter(|p| p.what.is_none()), layers.iter().position(|&l| l == i)) {
                                p.mix.lock().unwrap().voices[k].1 = if *on { 1.0 } else { 0.0 };
                            }
                        }
                    }
                    if decoded {
                        if playing == Some(Some(i)) {
                            stop |= ui.button(t.t("Stop")).clicked();
                        } else if ui.button(t.t("Play")).clicked() {
                            job = Some(Job::Play(i));
                        }
                        if !pack.pics.contains_key(&i) && ui.button(t.t("Waveform")).clicked() {
                            job = Some(Job::Picture(i));
                        }
                    }
                });
                if let Some(tex) = pack.pics.get(&i) {
                    ui.image((tex.id(), tex.resolution_vec2()));
                }
                ui.add_space(4.0);
            }
        });
        if stop {
            self.player = None;
        }
        if job.is_some() {
            self.job = job;
            ui.ctx().request_repaint();
        }
    }

    fn run(&mut self, job: Job, b: &Backend, t: &Texts, ctx: &egui::Context, staged: &mut Vec<String>) {
        let Some(pack) = &mut self.pack else { return };
        (self.err, self.note) = (None, None);
        let r = match job {
            Job::Picture(i) => pack.load(b, &[i]).map(|p| {
                let tex = ctx.load_texture(format!("sound{i}"), picture(&p[0], 512, 128), egui::TextureOptions::LINEAR);
                pack.pics.insert(i, tex);
            }),
            Job::Play(i) => {
                self.player = None;
                pack.load(b, &[i]).and_then(|p| Player::start(vec![(p[0].clone(), 1.0)], Some(i))).map(|p| self.player = Some(p))
            }
            Job::Save(url, to) => match b.get(&url).and_then(|d| crate::put(&to, &d).map_err(|e| e.to_string())) {
                Ok(()) => Ok(self.note = Some(format!("{} {}", t.t("Saved:"), to.display()))),
                Err(e) => Err(format!("{} {e}", t.t("Not saved:"))),
            },
            Job::Replace(as_, f) => {
                let list = std::fs::read(&f).map_err(|e| e.to_string()).and_then(|d| b.api()?.post(&format!("/api/stage?p={}&as={}", enc(&pack.path), enc(&as_)), &d));
                match list {
                    Ok(v) => {
                        *staged = strings(&v);
                        Ok(self.note = Some(format!("{} {}{as_}", t.t("Staged:"), pack.path.trim_start_matches('/'))))
                    }
                    Err(e) => Err(format!("{} {e}", t.t("Not staged:"))),
                }
            }
            Job::Layers => {
                self.player = None;
                let layers = pack.layers();
                let on: Vec<f32> = layers.iter().map(|i| if *pack.on.get(i).unwrap_or(&true) { 1.0 } else { 0.0 }).collect();
                pack.load(b, &layers)
                    .and_then(|ps| Player::start(ps.into_iter().zip(on).collect(), None))
                    .map(|p| self.player = Some(p))
                    .map_err(|e| if e == NO_DEVICE { e } else { t.t("The layers did not play: {error}").replace("{error}", &e) })
            }
        };
        if let Err(e) = r {
            self.err = Some(if e == NO_DEVICE { t.t(NO_DEVICE).to_string() } else { e });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sine_s_waveform_columns_and_spectrogram_peak() {
        // 6 kHz at 48 kHz, half level: bin 128 of 512, the row 127 - 128/4 = 95 of 128
        let d: Vec<f32> = (0..48_000).map(|i| 0.5 * (2.0 * std::f32::consts::PI * 6000.0 * i as f32 / 48_000.0).sin()).collect();
        for (lo, hi) in columns(&d, 100) {
            assert!((lo + 0.5).abs() < 0.01 && (hi - 0.5).abs() < 0.01, "{lo} {hi}");
        }
        assert_eq!(columns(&d[..3], 8)[5], (1.0, -1.0), "a column past the end is empty");
        for col in spectrogram(&d, 16, 128) {
            let peak = (0..128).max_by(|&a, &b| col[a].total_cmp(&col[b])).unwrap();
            assert_eq!(peak, 95);
            assert!((col[95] + 6.0).abs() < 1.0, "half level is -6 dB, got {}", col[95]);
            assert!(col[10] < -80.0);
        }
    }

    #[test]
    fn a_16_bit_wav_is_read() {
        let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data\x08\0\0\0".to_vec();
        w.extend([1, 0, 2, 0, 3, 0, 0xff, 0xff]);
        let p = wav(&w).unwrap();
        assert_eq!((p.rate, p.ch, p.frames(), p.data), (48_000, 2, 2, vec![1, 2, 3, -1]));
        assert!(wav(b"RIFF\0\0\0\0WAVE").is_err());
    }

    /// Each codec's file name and `as`: PCM and Opus can be replaced, an impulse response and XMA2 only saved, others neither.
    #[test]
    fn a_sound_is_saved_and_staged_under_its_name() {
        let s = |codec: u64, n: u64| serde_json::json!({ "i": 7, "hash": "0badcafe", "codec": codec, "n": n });
        let names = |codec, n| (file(&s(codec, n)), staged_as(&s(codec, n)));
        let is = |x: &str| Some(x.to_string());
        assert_eq!(names(0, 9), (is("007_0badcafe.wav"), is("/007_0badcafe.wav")));
        assert_eq!(names(11, 9), (is("007_0badcafe.opus"), is("/007_0badcafe.opus")));
        assert_eq!((names(0, 1).1, names(11, 1).1), (is(".wav"), is(".opus")));
        assert_eq!(names(2, 9), (is("007_0badcafe.wav"), None));
        assert_eq!(names(5, 9), (is("007_0badcafe.xma"), None));
        assert_eq!(names(3, 9), (None, None));
    }

    /// In a narrow window the buttons of a sound go on under it: none of them is out of the window.
    #[test]
    fn the_buttons_of_a_sound_stay_in_a_narrow_window() {
        let info = r#"{"kind":"audio","streams":[{"i":0,"hash":"0000000a","samples":48000,"codec":11,"rate":48000,"packets":50,"n":1}]}"#;
        let (b, _) = crate::browse::tests::server(&[]);
        let mut v = SoundView { started: true, pack: Some(Pack { path: "/p.awc".into(), info: serde_json::from_str(info).unwrap(), pcm: HashMap::new(), pics: HashMap::new(), on: HashMap::new() }), ..Default::default() };
        let (ctx, t) = (egui::Context::default(), Texts::default());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 600.0));
        let mut shown = Vec::new();
        for _ in 0..3 {
            let mut o = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| v.ui(ui, &b, &t, &mut vec![]));
            o.textures_delta.clear();
            shown = o.shapes.iter().filter_map(|c| if let egui::Shape::Text(x) = &c.shape { Some((x.galley.text().to_string(), x.visual_bounding_rect())) } else { None }).collect();
        }
        for label in ["Ogg Opus", "Replace…", "Play", "Waveform"] {
            let r = shown.iter().find(|(l, _)| l == label).unwrap_or_else(|| panic!("no {label}: {shown:?}")).1;
            assert!(screen.contains_rect(r), "{label} is at {r:?}");
        }
    }

    /// The Sound tab saves the game's own file of a sound (/api/audio, not the decoded /api/pcm) and stages a replacement.
    #[test]
    fn the_sound_tab_saves_and_replaces_one_sound() {
        let info = r#"{"kind":"audio","streams":[{"i":0,"hash":"0000000a","samples":48000,"codec":11,"rate":48000,"packets":50,"n":2},{"i":1,"hash":"0000000b","samples":48000,"codec":11,"rate":48000,"packets":50,"n":2}]}"#;
        let (b, _) = crate::browse::tests::server(&[("/api/audio?p=/p.awc&i=1", 200, "OggS"), ("/api/stage?p=/p.awc&as=/001_0000000b.opus", 200, r#"["p.awc/001_0000000b.opus"]"#)]);
        let mut v = SoundView { started: true, pack: Some(Pack { path: "/p.awc".into(), info: serde_json::from_str(info).unwrap(), pcm: HashMap::new(), pics: HashMap::new(), on: HashMap::new() }), ..Default::default() };
        let (ctx, t, mut staged) = (egui::Context::default(), Texts::default(), Vec::new());
        // the buttons of the second sound ask for it
        let s = v.pack.as_ref().unwrap().streams()[1].clone();
        let ask = |label: &str| {
            let mut at = None;
            for step in 0..4 {
                let button = |pressed| egui::Event::PointerButton { pos: at.unwrap(), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                let events = match step {
                    0 => vec![],
                    1 => vec![egui::Event::PointerMoved(at.unwrap())],
                    _ => vec![button(step == 2)],
                };
                let mut got = None;
                let mut o = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| got = got.take().or(line(ui, "/p.awc", &s, &[], &t)));
                o.textures_delta.clear();
                at = at.or_else(|| o.shapes.iter().find_map(|c| if let egui::Shape::Text(x) = &c.shape { (x.galley.text() == label).then(|| x.visual_bounding_rect().center()) } else { None }));
                if got.is_some() {
                    return got;
                }
            }
            None
        };
        let Some(Ask::Save(url, name)) = ask("Ogg Opus") else { panic!("no Save") };
        assert_eq!(name, "001_0000000b.opus");
        let Some(Ask::Replace(as_)) = ask("Replace…") else { panic!("no Replace") };
        let to = std::env::temp_dir().join(format!("vicerpf-app-sound-{}.opus", std::process::id()));
        v.run(Job::Save(url, to.clone()), &b, &t, &ctx, &mut staged);
        assert_eq!((v.err.clone(), v.note.take()), (None, Some(format!("Saved: {}", to.display()))));
        assert_eq!(std::fs::read(&to).unwrap(), b"OggS");
        v.run(Job::Replace(as_, to.clone()), &b, &t, &ctx, &mut staged);
        assert_eq!((v.err.clone(), v.note.take()), (None, Some("Staged: p.awc/001_0000000b.opus".into())));
        assert_eq!(staged, ["p.awc/001_0000000b.opus"]);
        // a refusal is said, and the list stays
        v.run(Job::Replace("/no".into(), to.clone()), &b, &t, &ctx, &mut staged);
        assert!(v.err.as_ref().is_some_and(|e| e.starts_with("Not staged: ")) && v.note.is_none() && staged.len() == 1, "{:?}", v.err);
        let _ = std::fs::remove_file(&to);
    }
}
