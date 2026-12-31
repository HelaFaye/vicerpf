//! `vicerpf gui`: a desktop browser for the package, made of a page (gui.html) and a JSON API served
//! on 127.0.0.1, shown in a native window (the system WebView, through wry) on Windows and macOS and
//! in the web browser elsewhere.
//!
//! Browse archives (nested ones as folders) and the texture stores beside them (`data/ttdb/**/*.ttpf`,
//! shown as their textures), search names or (with the full-text index) the text inside entries,
//! preview (text, hex, text tables, PSIN, PSO and RBF0 data as XML, textures, audio, models in a WebGL
//! view), edit (text tables, the XML of PSIN, PSO and RBF0 data), extract (buttons, drag an entry out of
//! the window, a model as glTF), replace (drop a file on an entry, a texture or a sound: the converted
//! forms of `mod pack`), build the changes into a mod installed for the mod loader (`mods.rs`), order,
//! check, redeploy and keep a mod live, and run the long commands (verify, diff, the name list and the
//! indexes) as jobs: this program again, with arguments the server makes (`job_args`). Without a whole name list the window
//! opens all the same, and one of those jobs makes the list behind it (`names_job`): the entries show as numbers until then.
//!
//! API: GET /api/ls?p= (a folder's children), /api/find?q=, /api/info?p= (what the entry is and its
//! previews; a resource's block sizes, location words and RSC8 header), /api/raw?p= (&loose=1: a resource under its
//! RSC8 header), /api/text?p= (table JSON, PSIN XML, or the text), /api/plugin?p= (the output of the plugin that takes the entry), /api/tex?p=&i= (PNG; with
//! &staged=1 the staged replacement, a staged DDS's level 0; with &ev= an HDR texture at that exposure, in stops), /api/audio?p=&i= (Ogg Opus, WAV for a PCM sound or an impulse response, or an XMA2 sound's .xma), /api/staged,
//! /api/loader (why the mod loader is missing, or null, and whether it lies beside the program), /api/mods (the installed
//! mods, and what a removed one left), /api/launcher (the launcher they are installed for, and the ones to pick from), /api/staged-file?f=, /api/glb?p= (a model as glTF binary; p=/world/<tile>/<kind> a terrain tile's collision,
//! navmesh, lights, water or height, src/world.rs), /api/world (the terrain tiles), /api/search?q= (full-text hits), /api/jobs,
//! /api/job-log?id=&from=; POST /api/stage?p=&as= (body: the file), /api/unstage?f=, /api/loader (copy it from beside the program, or the file
//! in the body), /api/build?name=&version=&author=&description=, /api/install?name=[&force=1] (body: a mod's zip;
//! 409 with {error, want, have} for a mod of another game version, which force=1 installs), /api/uninstall?name=, /api/order?name=&to=,
//! (&closed=1 with install and uninstall from the Player page, and with every change of the mods from the native app but Live: refused
//! while a game is open),
//! /api/switch (the Player page: turns one mod of its list on or off), /api/page (keeps which page the window was on),
//! /api/names (GET: how far the name list is; POST /api/names/show: use the one on the disk now),
//! /api/job?kind=[&other=], /api/job-stop?id=, /api/launcher?id=[&folder=][&ask=1][&usual=1] (the folder of VODKA or darner: this one, or asked for; or darner's usual one again).
//! A mod made for GTA V (gta5add.rs): POST /api/gta5/new, /api/gta5/file?set=&path= (body: a dropped file), /api/gta5/find?set=,
//! /api/gta5/add?set=[&replace=1] (body: what to add, as JSON), /api/gta5/cancel?set=, /api/gta5/undo?set=; GET /api/gta5/state?set=.
//! What changes the mods folder (/api/loader, build, install, uninstall, switch, order, gta5/add, the jobs redeploy and live) takes &root=, the
//! mods folder the page showed, and is refused when the launcher was changed since (`App::same_mods_root`).
//!
//! Only this page may call the API: the page is served with a token made at start, every /api/ request carries it
//! (`&t=`), the Host must be this server's own address and an Origin its own page. All of that is checked, and the
//! length a route takes is capped, before a body is read. A body is held in memory, but a mod's file (it can be many GB) is written
//! to a temporary file as it arrives.

use crate::dav::{pct_decode, Node, Tree};
use crate::gta5texts::{BUSY, CLOSING, LIST_CHANGED, NO_LAUNCHER};
use crate::{awc, convert, launcher::Launcher, map, mods, modpack, search, texttable, texture, ttpf, unconvert, Ctx};
use anyhow::{bail, ensure, Context, Result};
use vicerpf_core::names::Names;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[path = "gta5add.rs"]
mod gta5add;
pub(crate) use gta5add::{convert, Convert};

const PAGE: &str = include_str!("gui.html");

/// The tree's archive number of a texture store; its entry number is its place in `App::stores`.
const STORE: usize = usize::MAX;

// Told when `stage_on` on this thread has made its check and has not taken the lock yet.
#[cfg(test)]
thread_local!(static CHECKED: std::cell::RefCell<Option<std::sync::mpsc::Sender<()>>> = const { std::cell::RefCell::new(None) });

/// The game with the names of a list that was made after the window opened (`App::show_names`), and the ones shown after it.
struct Fresh {
    ctx: Ctx,
    tree: Tree,
    dict: HashMap<u32, String>,
    next: OnceLock<Box<Fresh>>,
}

struct App<'a> {
    /// what the window opened with. `ctx()`, `tree()` and `dict()` give what it shows now
    ctx: &'a Ctx,
    game: PathBuf,
    /// the executable and the name list this window was started with: its jobs get the same
    exe: PathBuf,
    names: Option<PathBuf>,
    /// the commands run for the page (`job_args`), in the order they were started
    jobs: Arc<Mutex<Vec<Arc<Job>>>>,
    tree: Tree,
    /// staged changes, laid out as a mod folder
    work: PathBuf,
    launcher: std::sync::RwLock<Launcher>,
    /// A person is asked, so nothing goes into a mods folder before a launcher is picked (`--serve` keeps VIctory's, as its program
    /// may have nothing to ask with, unless `--ask-launcher` says it does).
    asks: bool,
    /// This process may open the system's folder dialog for VODKA's folder. Not with `--ask-launcher`: that program asks.
    vodka_dialog: bool,
    dict: HashMap<u32, String>,
    /// what was shown since the window opened. Nothing in it is dropped: a request may still read it
    fresh: OnceLock<Box<Fresh>>,
    /// by archive and entry number, which stay the same when names are shown
    cache: Mutex<Vec<((usize, usize), Arc<Vec<u8>>)>>,
    /// the texture stores of the game folder, and the one whose tables were read last
    stores: Vec<PathBuf>,
    store: Mutex<Option<(usize, Arc<ttpf::Store>)>>,
    /// every texture hash of the stores, with its store: read by the first search for one
    hashes: OnceLock<Vec<(u64, usize)>>,
    /// the port served on, the token of this run, and the page with the token in it
    port: u16,
    token: String,
    page: String,
    /// held while the installed mods change: two deploys at once would rebuild the same archives, and the window does not end during one
    install: Arc<Mutex<()>>,
    /// the mods folders `put_right` looked at, each with what it had to say. Said until the next change of the mods, which looks again
    righted: Mutex<HashMap<PathBuf, Vec<String>>>,
    /// held while the names of a new list are read (`show_names`)
    showing: Mutex<()>,
    /// held while a staged file is written. No other lock is taken under it
    staging: Arc<Mutex<()>>,
    /// held while a GTA V mod is added or taken out, all of it (gta5add.rs). `install` is taken under it, never the other way round
    adding: Arc<Mutex<()>>,
    /// set once this program is to end: no new change of the mods starts
    closing: Arc<AtomicBool>,
    /// songs by the snake_case forms of their titles, from credits.tsv in the data folder (`credits`)
    credits: HashMap<String, String>,
    /// the mod made for GTA V that the page shows
    gta5: gta5add::Sets,
}

/// The data folder's credits.tsv (a line a song: station, artist and title, tab-separated; a list the user
/// gives, vicerpf ships none) as "Artist: Title" by the forms of the title a radio entry is named by: lowercase,
/// accents dropped, other characters _, with and without what is in brackets, & as is and as "and", an
/// apostrophe dropped or as _ (good 4 u: good_4_u, Hold On, We're Going Home: hold_on_were_going_home).
fn credits() -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(text) = Names::data_dir().and_then(|d| std::fs::read_to_string(d.join("credits.tsv")).ok()) else { return out };
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [_, artist, title] = f[..] else { continue };
        for key in title_keys(title) {
            out.entry(key).or_insert_with(|| format!("{artist}: {title}"));
        }
    }
    out
}

/// The native app's languages, built in (src/lang; English is the list of texts the others translate), served by /api/langs and /api/lang.
const LANGS: &[(&str, &str)] = &[
    ("en", include_str!("lang/en.json")),
    ("de", include_str!("lang/de.json")),
    ("es", include_str!("lang/es.json")),
    ("fr", include_str!("lang/fr.json")),
    ("ja", include_str!("lang/ja.json")),
    ("ko", include_str!("lang/ko.json")),
    ("pl", include_str!("lang/pl.json")),
    ("pt-BR", include_str!("lang/pt-BR.json")),
    ("ru", include_str!("lang/ru.json")),
    ("tr", include_str!("lang/tr.json")),
    ("zh-CN", include_str!("lang/zh-CN.json")),
    ("zh-TW", include_str!("lang/zh-TW.json")),
];

/// `<data folder>/lang`, where a user's `<code>.json` adds a language or takes a built-in one's place.
fn lang_dir() -> Option<PathBuf> {
    Names::data_dir().map(|d| d.join("lang"))
}

/// The languages by code: { name, machine (made by machine translation), texts (English text: its translation) },
/// the built-in ones and then the files in `dir`, read each time (a new file shows with no rebuild or restart).
fn languages(dir: Option<&Path>) -> std::collections::BTreeMap<String, Value> {
    let mut out: std::collections::BTreeMap<String, Value> = LANGS.iter().filter_map(|(c, t)| Some((c.to_string(), serde_json::from_str(t).ok()?))).collect();
    for p in dir.and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|f| f.path()) {
        let Some(code) = p.file_stem().filter(|_| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json"))).map(|s| s.to_string_lossy().into_owned()) else { continue };
        // a file that does not read as a language is left out (the language check says why)
        if let Some(v) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Value>(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b)).ok()).filter(|v| v["texts"].is_object()) {
            out.insert(code, v);
        }
    }
    out
}

/// Why a sound pack shows no name, when its entry (the last part of its path) has none: 594 of the 3,008 music
/// packs (the score's 254 stems among them) are known only by their hash.
fn unnamed(last: &str) -> Option<&'static str> {
    let n = last.trim_end_matches(".awc");
    (n.len() == 16 && n.bytes().all(|b| b.is_ascii_hexdigit())).then_some("no name in the game's files: the name list, the executable's strings and the audio metadata's 37,475 strings were checked, and none has this hash")
}

/// The snake_case forms of a song title (`credits`).
fn title_keys(title: &str) -> Vec<String> {
    let fold = |c: char| match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a', 'é' | 'è' | 'ê' | 'ë' => 'e', 'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o', 'ú' | 'ù' | 'û' | 'ü' => 'u', 'ñ' => 'n', 'ç' => 'c', 'ÿ' => 'y',
        c => c,
    };
    let lower: String = title.to_lowercase().chars().map(fold).collect();
    let bare = { let mut b = String::new(); let mut depth = 0; for c in lower.chars() { match c { '(' => depth += 1, ')' => depth -= 1, c if depth == 0 => b.push(c), _ => {} } } b };
    let mut keys = Vec::new();
    for v in [lower.clone(), bare.clone(), lower.replace('&', "and"), bare.replace('&', "and")] {
        for a in [v.replace('\'', ""), v.replace('\'', "_")] {
            let snake = a.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("_");
            if !snake.is_empty() && !keys.contains(&snake) {
                keys.push(snake);
            }
        }
    }
    keys
}

struct Reply {
    status: &'static str,
    kind: &'static str,
    body: Vec<u8>,
    name: Option<String>,
}

fn ok_json(v: Value) -> Result<Reply> {
    Ok(Reply { status: "200 OK", kind: "application/json", body: v.to_string().into_bytes(), name: None })
}

fn query(target: &str) -> HashMap<String, String> {
    let q = target.split_once('?').map_or("", |(_, q)| q);
    q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), pct_decode(&v.replace('+', " ")))).collect()
}

/// A staged whole file: where it is, its length and its time (`App::whole`).
type Whole = Option<(PathBuf, u64, std::time::SystemTime)>;

/// The first 500 files and folders whose name has `q` in it, without case.
fn hits(tree: &Tree, q: &str) -> Vec<Value> {
    let q = q.to_ascii_lowercase();
    let (mut out, mut lower) = (Vec::new(), String::new());
    let mut stack = vec![(0usize, String::new())];
    while let Some((n, path)) = stack.pop() {
        let Node::Dir(c) = &tree.nodes[n] else { continue };
        for (k, &v) in c {
            lower.clear();
            lower.push_str(k);
            lower.make_ascii_lowercase();
            let dir = matches!(tree.nodes[v], Node::Dir(_));
            // a path is made only for what is shown or gone into
            if lower.contains(&q) {
                out.push(json!({ "path": format!("{path}/{k}"), "dir": dir, "store": matches!(tree.nodes[v], Node::File { archive: STORE, .. }) }));
                if out.len() == 500 {
                    return out;
                }
            }
            if dir {
                stack.push((v, format!("{path}/{k}")));
            }
        }
    }
    out
}

impl App<'_> {
    fn last(&self) -> Option<&Fresh> {
        std::iter::successors(self.fresh.get(), |f| f.next.get()).last().map(|f| &**f)
    }

    fn ctx(&self) -> &Ctx {
        self.last().map_or(self.ctx, |f| &f.ctx)
    }

    fn tree(&self) -> &Tree {
        self.last().map_or(&self.tree, |f| &f.tree)
    }

    fn dict(&self) -> &HashMap<u32, String> {
        self.last().map_or(&self.dict, |f| &f.dict)
    }

    /// The name list this window's jobs make and read.
    fn list_path(&self) -> Option<PathBuf> {
        self.names.clone().or_else(Names::default_path)
    }

    /// The name list and what is to be said of it: `n` names are shown, and `state` is `building` (`line`: how far it is), `failed`
    /// (`line`: why), `none` or `ok`. `ready`: a list is there that is not shown yet, also the first names of one that is being
    /// made. `part`: why names are missing in it. While only the last names are missing, which that job goes on with by itself, the list
    /// counts as made. `finishing`: that job is at them now.
    fn names_state(&self) -> Value {
        let n = self.ctx().names.len();
        let path = self.list_path();
        let now = path.as_deref().and_then(Names::stamp);
        let shown = self.ctx().names.read;
        let part = path.filter(|_| now.is_some()).and_then(|p| Names::part(&p));
        let quick = part.as_deref() == Some(vicerpf_core::names::PART_QUICK);
        let job = self.jobs.lock().unwrap().iter().rev().find(|j| names_job(&j.kind)).cloned();
        let finishing = quick && job.as_ref().is_some_and(|j| j.kind == "names-build-quick" && j.running());
        let job = job.filter(|j| !quick || j.kind != "names-build-quick");
        let running = job.as_ref().is_some_and(|j| j.running());
        let failed = job.clone().filter(|j| !running && j.ended.lock().unwrap().as_deref() != Some("done"));
        let state = if running {
            "building"
        } else if failed.is_some() {
            "failed"
        } else if n == 0 {
            "none"
        } else {
            "ok"
        };
        let secs = job.as_ref().filter(|_| running).map(|j| j.since.elapsed().as_secs());
        // the step it is at, or why it failed. The first line of a job's log is its command
        let line = job.filter(|_| running || failed.is_some()).and_then(|j| {
            let log = j.log.lock().unwrap();
            let mut lines = log.iter().skip(1).rev();
            if running { lines.find(|l| l.starts_with("step ")).and_then(|l| l.split(':').next()).map(str::to_string) } else { lines.next().cloned() }
        });
        json!({ "n": n, "state": state, "line": line, "secs": secs, "ready": now.is_some() && now != shown, "part": part.filter(|_| !quick), "finishing": finishing })
    }

    /// Shows the names of the list as it is now, in the open window: staged files, installs and jobs go on. Everything open keeps its
    /// archive and entry number, so a game folder that changed since the window opened is refused.
    fn show_names(&self) -> Result<Value> {
        let _one = self.showing.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.list_path();
        let names = Names::load(path)?;
        ensure!(names.len() > 0, Refused("there is no name list yet".into()));
        let ctx = Ctx { exe: self.ctx.exe.clone(), names, failed: Default::default(), json: false, plugins: crate::plugins()?, overwrite: Default::default(), models: Default::default() };
        let (mut tree, dict) = tree_and_names(&ctx, &self.game, &self.exe)?;
        ensure!(same_entries(&self.tree.archives, &tree.archives), Refused("the game's files changed since the window opened. Close vicerpf and open it again".into()));
        add_stores(&mut tree, &self.game, &self.stores)?;
        let n = ctx.names.len();
        let mut at = &self.fresh;
        while let Some(f) = at.get() {
            at = &f.next;
        }
        // not while a file is staged: it is looked up by its name and its number
        let _held = self.staging.lock().unwrap_or_else(|e| e.into_inner());
        let _ = at.set(Box::new(Fresh { ctx, tree, dict, next: OnceLock::new() }));
        Ok(json!({ "n": n }))
    }

    /// The archive a folder of the work folder stands for, by its shown path or, inside the game's own archives, by the hashes that
    /// were shown before there were names.
    fn archive_at(&self, dir: &str) -> Option<usize> {
        let archives = &self.tree().archives;
        let named = |l: &str| archives.iter().position(|a| a.label.eq_ignore_ascii_case(l));
        if let Some(a) = named(dir) {
            return Some(a);
        }
        let parts: Vec<&str> = dir.split('/').collect();
        let (mut a, mut at) = (1..parts.len()).rev().find_map(|n| Some((named(&parts[..n].join("/"))?, n)))?;
        while at < parts.len() {
            // an archive's name in another can hold folders
            (a, at) = (at + 1..=parts.len()).rev().find_map(|n| {
                let name = parts[at..n].join("/");
                let e = archives[a].entries.iter().find(|e| archives[a].is_archive(e) && self.ctx().names_entry(&name, e))?;
                Some((named(&format!("{}/{}", archives[a].label, self.ctx().name(e)))?, n))
            })?;
        }
        Some(a)
    }

    fn file(&self, p: &str) -> Result<(usize, usize)> {
        // one tree for the search and its number: `show_names` can put in a newer one between two calls
        let tree = self.tree();
        match tree.find(p).map(|n| &tree.nodes[n]) {
            Some(Node::File { archive, entry, .. }) => Ok((*archive, *entry)),
            _ => bail!("{p}: not an entry"),
        }
    }

    /// The entry a file of the work folder (`/<archive>/<name>`) is for, as a build finds it: by the shown name, or by the entry's hash
    /// or its name where the other one is shown.
    fn shown_at(&self, f: &str) -> Option<(usize, usize)> {
        if let Ok(at) = self.file(f) {
            return Some(at);
        }
        let (dir, name) = f.trim_start_matches('/').rsplit_once('/')?;
        let archives = &self.tree().archives;
        let a = self.archive_at(dir)?;
        // only the entries with a hash that the name can stand for are looked at closely: an archive can hold very many
        let lower = name.to_ascii_lowercase();
        let stems = lower.match_indices('.').map(|(i, _)| &lower[..i]).chain([lower.as_str()]);
        let hashes: Vec<u64> = stems.flat_map(|s| [Some(vicerpf_core::hash::name64(s)), u64::from_str_radix(s, 16).ok()]).flatten().collect();
        Some((a, archives[a].entries.iter().position(|e| hashes.contains(&e.name) && self.ctx().names_entry(name, e))?))
    }

    /// The name of the work folder's file `f` with its entry as the window shows it (`x.rpf/m.xml` for `x.rpf/<hash of m>.xml`).
    /// None for a file of no entry, or of a texture store.
    fn shown_name(&self, f: &str) -> Option<String> {
        let at = |stem: &str| self.shown_at(&format!("/{stem}")).filter(|at| at.0 != STORE);
        let (at, rest) = at(f).map(|at| (at, "")).or_else(|| {
            let i = f.rfind('.').filter(|i| [".xml", ".json", ".wav", ".opus"].iter().any(|x| f[*i..].eq_ignore_ascii_case(x)));
            i.and_then(|i| Some((at(&f[..i])?, &f[i..]))).or_else(|| f.rfind('/').and_then(|i| Some((at(&f[..i])?, &f[i..]))))
        })?;
        let shown = format!("{}/{}", self.tree().archives[at.0].label, self.ctx().name(self.tree().entry(at.0, at.1).1));
        // two entries can be shown alike: the first one has the name
        (self.file(&format!("/{shown}")).ok()? == at).then(|| shown + rest)
    }

    /// The staged files: the name shown for each and its name in the work folder. They are the same for a file of no entry, and
    /// when the shown name is taken by another file.
    fn staged_names(&self) -> Result<Vec<(String, String)>> {
        let files = if self.work.is_dir() { modpack::files(&self.work)? } else { Vec::new() };
        let mut taken: std::collections::HashSet<String> = files.iter().map(|f| f.0.to_ascii_lowercase()).collect();
        Ok(files.into_iter().map(|f| f.0).filter(|f| f != mods::MANIFEST).map(|f| {
            let shown = self.shown_name(&f).filter(|s| s.eq_ignore_ascii_case(&f) || taken.insert(s.to_ascii_lowercase()));
            (shown.unwrap_or_else(|| f.clone()), f)
        }).collect())
    }

    /// The name in the work folder of the staged file shown as `f`, or `f` itself when there is none.
    fn kept_as(&self, f: &str) -> Result<String> {
        if under(&self.work, f)?.is_file() {
            return Ok(f.to_string());
        }
        Ok(self.staged_names()?.into_iter().find(|(shown, _)| shown.eq_ignore_ascii_case(f)).map_or_else(|| f.to_string(), |n| n.1))
    }

    /// The texture store `p` is, if it is one.
    fn store(&self, p: &str) -> Result<Option<Arc<ttpf::Store>>> {
        let (a, i) = self.file(p)?;
        if a != STORE {
            return Ok(None);
        }
        let mut last = self.store.lock().unwrap();
        if let Some((j, st)) = &*last {
            if *j == i {
                return Ok(Some(st.clone()));
            }
        }
        let st = Arc::new(ttpf::Store::open(&self.stores[i])?);
        *last = Some((i, st.clone()));
        Ok(Some(st))
    }

    fn bytes(&self, p: &str) -> Result<Arc<Vec<u8>>> {
        let k = self.file(p)?;
        ensure!(k.0 != STORE, "{p} is a texture store: its textures are shown, and extracted as PNG");
        if let Some((_, d)) = self.cache.lock().unwrap().iter().find(|(c, _)| *c == k) {
            return Ok(d.clone());
        }
        let (a, e) = self.tree().entry(k.0, k.1);
        let d = Arc::new(a.read(&self.ctx().exe, e)?);
        let mut c = self.cache.lock().unwrap();
        c.push((k, d.clone()));
        if c.len() > 6 {
            c.remove(0);
        }
        Ok(d)
    }

    /// The plugin that takes entry `p` holding `d`, the first that does, as `convert` picks it.
    fn plugin(&self, p: &str, d: &[u8]) -> Option<&dyn vicerpf_core::plugin::Converter> {
        use vicerpf_core::plugin::Converter;
        self.ctx().plugins.iter().find(|pl| pl.handles(p.trim_start_matches('/'), d)).map(|b| &**b as &dyn Converter)
    }

    /// The plugin's output for entry `p`: an image as itself (png, jpg, gif, svg), anything else as text.
    fn plugin_out(&self, p: &str) -> Result<Reply> {
        let d = self.bytes(p)?;
        let pl = self.plugin(p, &d).context("no plugin takes this entry")?;
        let body = pl.convert(p.trim_start_matches('/'), &d)?;
        let kind = match pl.ext().to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "svg" => "image/svg+xml",
            _ => "text/plain; charset=utf-8",
        };
        let name = format!("{}.{}", p.rsplit('/').next().unwrap_or("entry"), pl.ext());
        Ok(Reply { status: "200 OK", kind, body, name: Some(name) })
    }

    fn virt(&self, p: &str) -> Result<u64> {
        let (a, e) = self.file(p)?;
        Ok(self.tree().entry(a, e).1.virt)
    }

    /// Resource `p`'s location (column 0xBA180AFB232D1B4B), or None for an entry that is not a resource.
    fn resource_location(&self, p: &str) -> Result<Option<Vec<u8>>> {
        let k = self.file(p)?;
        if k.0 == STORE || self.virt(p)? == 0 {
            return Ok(None);
        }
        let (a, e) = self.tree().entry(k.0, k.1);
        a.resource_location(&self.ctx().exe, e).map(Some)
    }

    /// Entry `p` as a loose streamed resource: its decoded bytes under the 16-byte RSC8 header the game
    /// builds from its resource location (`vicerpf cat --loose`).
    fn loose(&self, p: &str) -> Result<Vec<u8>> {
        let rsc = self.resource_location(p)?.with_context(|| format!("{p} is not a resource, so it has no loose streamed form"))?;
        vicerpf_core::write::loose_resource(&rsc, &self.bytes(p)?, Some(self.virt(p)?))
    }

    fn ls(&self, p: &str) -> Result<Value> {
        let tree = self.tree();
        let n = tree.find(p).context("no such folder")?;
        let Node::Dir(c) = &tree.nodes[n] else { bail!("{p} is an entry") };
        let items: Vec<Value> = c
            .iter()
            .map(|(k, &v)| match &tree.nodes[v] {
                Node::Dir(c) => json!({ "name": k, "dir": true, "n": c.len() }),
                Node::File { size, archive, .. } => json!({ "name": k, "dir": false, "size": size, "store": *archive == STORE }),
            })
            .collect();
        Ok(json!(items))
    }

    /// The textures of the stores whose hash has the hex digits `q` in it (8 or more, with or without `0x`), each with its store.
    fn textures_by_hash(&self, q: &str) -> Vec<(String, usize)> {
        let q = q.strip_prefix("0x").unwrap_or(q);
        if q.len() < 8 || !q.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Vec::new();
        }
        // a store that does not read is left out here: it says why when it is opened
        let all = self.hashes.get_or_init(|| self.stores.iter().enumerate().filter_map(|(i, p)| Some((i, ttpf::Store::open(p).ok()?))).flat_map(|(i, st)| st.textures.iter().map(|t| (t.hash, i)).collect::<Vec<_>>()).collect());
        all.iter().map(|&(h, i)| (format!("{h:016x}"), i)).filter(|(h, _)| h.contains(q)).take(500).collect()
    }

    /// The entries with `q` in their name; before them the stores of the textures with `q` in their hash, each with that hash.
    fn find(&self, q: &str) -> Value {
        let stores = self.textures_by_hash(&q.to_ascii_lowercase()).into_iter().map(|(h, i)| json!({ "path": format!("/{}", store_path(&self.game, &self.stores[i])), "dir": false, "store": true, "texture": h }));
        json!(stores.chain(hits(&self.tree(), q)).take(500).collect::<Vec<Value>>())
    }

    fn info(&self, p: &str) -> Result<Value> {
        if let Some(st) = self.store(p)? {
            let size = std::fs::metadata(&st.path)?.len();
            // a name from the name list, else a label of where it is used (texlabels) beside the hash
            let name = |h: u64| match (self.ctx().names.get(h), crate::texlabels::get().get(&h)) {
                (Some(n), _) => crate::safe(n),
                (None, Some(l)) => format!("{l} {h:016x}"),
                (None, None) => format!("{h:016x}"),
            };
            let file = |h: u64| crate::texlabels::stem(h, self.ctx().names.get(h));
            let textures: Vec<Value> = st.textures.iter().enumerate().map(|(i, t)| json!({ "i": i, "name": name(t.hash), "file": file(t.hash), "hash": format!("{:016x}", t.hash), "w": t.width, "h": t.height, "dxgi": t.dxgi, "levels": t.mips })).collect();
            return Ok(json!({ "path": p, "size": size, "kind": "textures", "what": "texture store", "textures": textures }));
        }
        let d = self.bytes(p)?;
        let mut v = json!({ "path": p, "size": d.len() });
        // a resource: its two blocks' sizes (exact, the virtual block first in the bytes), the location's
        // first two words with their flag bits, and the RSC8 header a loose file of it starts with
        if let Some(rsc) = self.resource_location(p)? {
            let (w0, w1) = (u32::from_le_bytes(rsc[..4].try_into()?), u32::from_le_bytes(rsc[4..8].try_into()?));
            let header: String = vicerpf_core::write::loose_header(&rsc).iter().map(|b| format!("{b:02x}")).collect();
            v["resource"] = json!({ "virtual": w0 & 0x7FFF_FFF0, "physical": w1 & 0xFFFF_FFF0, "words": [w0, w1], "header": header });
        }
        // a plugin that takes the entry: the page offers its output as a preview of its own (/api/plugin)
        if let Some(pl) = self.plugin(p, &d) {
            v["plugin"] = json!({ "name": pl.name(), "ext": pl.ext() });
        }
        let pf = self.ctx().exe.platform;
        // a text table is a PSO resource too: pso_resource leaves it out, is_table takes any resource
        let kind = if d.starts_with(b"PSIN") || convert::pso_resource(&d) || d.starts_with(crate::rbf::MAGIC) {
            v["what"] = (if d.starts_with(b"PSIN") { "compiled game data (PSIN)" } else if d.starts_with(crate::rbf::MAGIC) { "menu or HUD layout (RBF0)" } else { "game data (PSO resource)" }).into();
            "xml"
        } else if texttable::is_table(&d) {
            "table"
        } else if ["dr", "dd", "ft"].iter().any(|x| p.ends_with(&pf.ext(x))) && self.virt(p)? > 0 {
            "model"
        } else if p.ends_with(&self.ctx().exe.platform.ext("td")) && self.virt(p)? > 0 {
            let texs = texture::dictionary(self.ctx().exe.platform, &d, self.virt(p)? as usize)?;
            v["textures"] = texs.iter().enumerate().map(|(i, t)| json!({ "i": i, "name": t.name, "file": crate::safe(&t.name), "w": t.width, "h": t.height, "dxgi": t.format.dxgi, "levels": t.levels })).collect();
            "textures"
        } else if d.starts_with(b"ADAT") {
            let ss = awc::streams(&d)?;
            v["streams"] = ss.iter().enumerate().map(|(i, s)| json!({ "i": i, "hash": format!("{:08x}", s.hash), "samples": s.samples, "codec": s.codec, "rate": s.rate, "packets": s.packets.len(), "music": s.src.is_none(), "n": ss.len() })).collect();
            // a radio song: its artist and title from the user's credits.tsv, by its entry's name or a short form of it
            let stem = p.rsplit('/').next().unwrap_or("").trim_end_matches(".awc");
            if let Some(c) = self.credits.get(stem).or_else(|| (stem.len() >= 4).then(|| self.credits.iter().filter(|(k, _)| k.starts_with(&format!("{stem}_"))).map(|(_, v)| v).min()).flatten()) {
                v["credit"] = c.as_str().into();
            }
            if let Some(why) = unnamed(p.rsplit('/').next().unwrap_or("")) {
                v["unnamed"] = why.into();
            }
            "audio"
        } else if std::str::from_utf8(&d[..d.len().min(4096)]).is_ok_and(|s| !s.contains('\0')) && !d.is_empty() {
            "text"
        } else {
            "binary"
        };
        v["kind"] = kind.into();
        Ok(v)
    }

    /// What an XML edit of `p` is made of and applied to, with its virtual length: the whole file staged for it, as `mod pack`
    /// takes the two, or the game's own. Only a whole file that is not there counts as none. An entry that does not read as
    /// XML is the game's own.
    fn base(&self, p: &str) -> Result<(Arc<Vec<u8>>, u64)> {
        let own = self.bytes(p)?;
        let at = self.file(p)?;
        let e = self.tree().entry(at.0, at.1).1;
        if !own.starts_with(b"PSIN") && !own.starts_with(crate::rbf::MAGIC) && !convert::pso_resource(&own) {
            return Ok((own, e.virt));
        }
        let f = under(&self.work, p.trim_start_matches('/'))?;
        // a folder there holds files staged for parts of the entry
        if f.is_dir() {
            return Ok((own, e.virt));
        }
        // it can be there by the entry's other name
        let f = if f.is_file() { f } else { self.staged_as(at, p, "")?.unwrap_or(f) };
        match std::fs::read(&f) {
            Ok(d) => {
                let virt = if e.virt > 0 { (d.len() as u64).saturating_sub(e.size - e.virt) } else { 0 };
                Ok((Arc::new(d), virt))
            }
            Err(x) if x.kind() == std::io::ErrorKind::NotFound => Ok((own, e.virt)),
            Err(x) => Err(x).with_context(|| format!("reading {}, the whole file staged for this entry", f.display())),
        }
    }

    /// Entry `p` as text. XML is that of the whole file staged for it, if there is one (`base`).
    fn text(&self, p: &str) -> Result<Reply> {
        let (d, virt) = self.base(p)?;
        let lookup = |h: u32| self.dict().get(&h).cloned();
        let dict = crate::psin::Dict(&lookup);
        let (body, kind) = if d.starts_with(b"PSIN") {
            (convert::psin_xml(&d, &dict)?.into_bytes(), "application/xml")
        } else if convert::pso_resource(&d) {
            (crate::pso::to_xml(&d, virt, &dict)?.context("its data does not decode")?.into_bytes(), "application/xml")
        } else if d.starts_with(crate::rbf::MAGIC) {
            (crate::rbf::to_xml(&d)?.into_bytes(), "application/xml")
        } else if texttable::is_table(&d) {
            let list = texttable::entries(&d)?.unwrap_or_default();
            let map: serde_json::Map<String, Value> = list.into_iter().map(|(k, v)| (lookup(k).unwrap_or_else(|| format!("0x{k:08X}")), v.into())).collect();
            (serde_json::to_vec_pretty(&map)?, "application/json")
        } else {
            (d.to_vec(), "text/plain; charset=utf-8")
        };
        Ok(Reply { status: "200 OK", kind, body, name: None })
    }

    /// Texture `i` of `p` as PNG; with `ev` (stops), an HDR texture's preview at that exposure (`texture::hdr_png`).
    fn tex(&self, p: &str, i: usize, staged: bool, ev: Option<f32>) -> Result<Reply> {
        if let Some(st) = self.store(p)? {
            let t = st.textures.get(i).context("no such texture")?;
            let stem = self.ctx().names.get(t.hash).map(crate::safe).unwrap_or_else(|| format!("{:016x}", t.hash));
            let png = match ev {
                Some(ev) if !staged && texture::is_hdr(t.dxgi) => {
                    let (tex, _) = st.texture(t)?;
                    texture::hdr_png(&tex, &texture::level0(&tex)?, ev)?
                }
                _ if staged => self.staged_png(p, &stem, || Ok(st.texture(t)?.0))?,
                _ => st.png(t)?,
            };
            return Ok(Reply { status: "200 OK", kind: "image/png", body: png, name: Some(format!("{stem}.png")) });
        }
        let d = self.bytes(p)?;
        let texs = texture::dictionary(self.ctx().exe.platform, &d, self.virt(p)? as usize)?;
        let t = texs.get(i).context("no such texture")?;
        let stem = crate::safe(&t.name);
        // the card shows the staged replacement (what the mod will hold); its PNG button gets the game's own
        let png = match ev {
            Some(ev) if !staged && texture::is_hdr(t.format.dxgi) => texture::hdr_png(t, &texture::level0(t)?, ev)?,
            _ if staged => self.staged_png(p, &stem, || Ok(texture::Texture { data: Vec::new(), name: t.name.clone(), ..*t }))?,
            _ => texture::png(t, &texture::level0(t)?)?,
        };
        Ok(Reply { status: "200 OK", kind: "image/png", body: png, name: Some(format!("{stem}.png")) })
    }

    /// The PNG staged for texture `stem` of `p`, or the level 0 of the DDS staged for it (`t`: the texture).
    fn staged_png(&self, p: &str, stem: &str, t: impl FnOnce() -> Result<texture::Texture>) -> Result<Vec<u8>> {
        ensure!(!stem.contains("..") && !stem.contains(['/', '\\']), "bad name");
        let file = |x: &str| under(&self.work, &self.kept_as(&format!("{}/{stem}.{x}", p.trim_start_matches('/')))?);
        match std::fs::read(file("png")?) {
            Ok(png) => Ok(png),
            Err(_) => {
                let t = t()?;
                texture::png(&t, &texture::read_dds(&t, &std::fs::read(file("dds")?)?)?[0])
            }
        }
    }

    /// Texture `stem` of `p` (a dictionary or a store), with its bytes.
    fn texture(&self, p: &str, stem: &str) -> Result<texture::Texture> {
        if let Some(st) = self.store(p)? {
            return Ok(st.texture(st.find(stem).with_context(|| format!("{p} has no texture {stem}"))?)?.0);
        }
        let texs = texture::dictionary(self.ctx().exe.platform, &self.bytes(p)?, self.virt(p)? as usize)?;
        texs.into_iter().find(|t| crate::safe(&t.name) == stem).with_context(|| format!("{p} has no texture {stem}"))
    }

    fn audio(&self, p: &str, i: usize) -> Result<Reply> {
        let d = self.bytes(p)?;
        let ss = awc::streams(&d)?;
        let s = ss.get(i).context("no such stream")?;
        let (kind, body, ext) = match s.codec {
            0x00 => ("audio/wav", awc::wav(s)?, "wav"),
            // read, not replaced: an impulse response's WAV and an XMA2 sound's file, which a browser can't play
            0x02 | 0x05 => {
                let (ext, body) = awc::kept(s)?;
                (if ext == "wav" { "audio/wav" } else { "application/octet-stream" }, body, ext)
            }
            0x0B => ("audio/ogg", awc::ogg_opus(s)?, "opus"),
            c => bail!("stream {i} is codec 0x{c:02X}, which is not decoded"),
        };
        Ok(Reply { status: "200 OK", kind, body, name: Some(format!("{i:03}_{:08x}.{ext}", s.hash)) })
    }

    fn pcm(&self, p: &str, i: usize) -> Result<Reply> {
        let d = self.bytes(p)?;
        let ss = awc::streams(&d)?;
        let s = ss.get(i).context("no such stream")?;
        let body = match s.codec {
            0x00 => awc::wav(s)?,
            0x0B => {
                let ch = if s.packets.first().is_some_and(|p| p.first().is_some_and(|t| t & 4 != 0)) { 2 } else { 1 };
                let pcm = crate::sound::decode_opus(&s.packets, ch)?;
                // the encoder's delay left out, as the game's sample count has it
                let skip = (awc::PRE_SKIP as usize * ch).min(pcm.len());
                crate::sound::wav16(&crate::sound::Pcm { samples: pcm[skip..].iter().map(|&v| v as f32 / 32768.0).collect(), channels: ch, rate: 48_000 })
            }
            c => bail!("stream {i} is codec 0x{c:02X}, which is not decoded"),
        };
        Ok(Reply { status: "200 OK", kind: "audio/wav", body, name: Some(format!("{i:03}_{:08x}.wav", s.hash)) })
    }

    /// An entity of map file `p` (found by `x`, `y`, `z` and its archetype `a`, hex) moved (`do=move`),
    /// copied (`do=copy`) to `tx`, `ty`, `tz`, or deleted (`do=delete`): the edit goes into the file's
    /// staged XML (that of `text` when none is staged yet), which is staged again. A staged XML that does not
    /// read stops it: starting afresh would undo what is in there.
    fn entity(&self, p: &str, q: &HashMap<String, String>) -> Result<Value> {
        let f = |k: &str| -> Result<f32> { q.get(k).and_then(|v| v.parse().ok()).with_context(|| format!("{k} is not a number")) };
        let pos = [f("x")?, f("y")?, f("z")?];
        let a = q.get("a").and_then(|h| u32::from_str_radix(h.trim_start_matches("0x"), 16).ok()).context("a is not a hex archetype")?;
        let what = match q.get("do").map(String::as_str) {
            Some("move") => map::Edit::Move([f("tx")?, f("ty")?, f("tz")?]),
            Some("copy") => map::Edit::Copy([f("tx")?, f("ty")?, f("tz")?]),
            Some("delete") => map::Edit::Delete,
            _ => bail!("do is move, copy or delete"),
        };
        let seen = self.whole(p)?;
        let staged = under(&self.work, &self.kept_as(&format!("{}.xml", p.trim_start_matches('/')))?)?;
        let xml = match std::fs::read(&staged) {
            Ok(b) => String::from_utf8(b)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::from_utf8(self.text(p)?.body)?,
            Err(e) => return Err(e).with_context(|| format!("reading {}, your staged edit of this file", staged.display())),
        };
        let xml = map::edit(&xml, pos, a, what).map_err(|e| anyhow::Error::new(Refused(crate::explain(&e))))?;
        self.stage_on(p, ".xml", xml.as_bytes(), seen)
    }

    /// Where a dropped file goes in the mod folder: the entry's path, plus `.json`/`.opus`/`.wav` for a
    /// converted form of the whole entry, or `/<file>` for a texture or one of several sounds.
    fn stage(&self, p: &str, as_: &str, body: &[u8]) -> Result<Value> {
        let seen = self.whole(p).map_err(|e| anyhow::Error::new(Refused(crate::explain(&e))))?;
        self.stage_on(p, as_, body, seen)
    }

    /// `stage` for a `body` made while `seen` was the whole file staged for the entry (`whole`).
    fn stage_on(&self, p: &str, as_: &str, body: &[u8], seen: Whole) -> Result<Value> {
        // what is wrong with the request (no such entry, a file of the wrong form or size) is the caller's: 400
        let refused = |e: anyhow::Error| anyhow::Error::new(Refused(crate::explain(&e)));
        self.check_stage(p, as_, body).map_err(refused)?;
        #[cfg(test)]
        CHECKED.with_borrow(|t| t.iter().for_each(|t| t.send(()).unwrap()));
        let _held = self.staging.lock().unwrap_or_else(|e| e.into_inner());
        self.not_closing()?;
        // the check is made without the lock, and a staged file can come or go in that time
        self.not_mixed(p, as_).map_err(refused)?;
        ensure!(as_.is_empty() || self.whole(p)? == seen, Refused("The whole file staged for this entry changed while this edit was checked. Choose the entry again and repeat the edit.".into()));
        let rel = format!("{}{as_}", p.trim_start_matches('/'));
        put_staged(&self.work, &self.kept_as(&rel)?, body)?;
        // a texture's PNG and DDS replace each other (the build refuses both), also where the other one is under the
        // entry's other name. Whole entries named x.png and x.dds are two entries
        let twin = rel.strip_suffix(".png").map(|s| format!("{s}.dds")).or_else(|| rel.strip_suffix(".dds").map(|s| format!("{s}.png")));
        if let Some(twin) = twin.filter(|_| as_.starts_with('/')) {
            let _ = std::fs::remove_file(under(&self.work, &self.kept_as(&twin)?)?);
        }
        self.staged()
    }

    /// The whole file staged for entry `p`: where it is, its length and its time.
    fn whole(&self, p: &str) -> Result<Whole> {
        let Some(f) = self.staged_as(self.file(p)?, p, "")? else { return Ok(None) };
        let m = f.metadata().with_context(|| format!("reading {}", f.display()))?;
        Ok(Some((f, m.len(), m.modified()?)))
    }

    /// Whether a file is staged for entry `p` as `as_` (empty: the whole file, `/`: any part of it).
    fn is_staged(&self, p: &str, as_: &str) -> Result<bool> {
        Ok(self.staged_as(self.file(p)?, p, as_)?.is_some())
    }

    /// The file staged for the entry `(a, e)` as `as_` (`is_staged`). `p` is its path, in any letter case, and the file may also have the
    /// entry's hash where `p` has its name, or its name where `p` has the hash (a names file came or went since, or it was put there by hand).
    fn staged_as(&self, (a, e): (usize, usize), p: &str, as_: &str) -> Result<Option<PathBuf>> {
        // a texture store takes no such file, and it is in no archive
        if a == STORE || !self.work.is_dir() {
            return Ok(None);
        }
        let ent = self.tree().entry(a, e).1;
        let (dir, _) = p.rsplit_once('/').unwrap_or(("", p));
        // `m.xml` can be an entry of its own beside `m`, also where only its hash is shown
        let other = |f: &str| self.file(f).is_ok_and(|at| at != (a, e));
        let hidden = |f: &str| self.shown_at(f).is_some_and(|at| at != (a, e));
        Ok(modpack::files(&self.work)?.into_iter().find(|(f, _)| {
            let mut f = format!("/{f}");
            if as_ == "/" {
                f.truncate(f.rfind('/').unwrap_or(0) + 1);
            }
            let Some((stem, end)) = f.split_at_checked(f.len().saturating_sub(as_.len())) else { return false };
            let same = || stem.rsplit_once('/').is_some_and(|(d, n)| d.eq_ignore_ascii_case(dir) && self.ctx().names_entry(n, ent));
            end.eq_ignore_ascii_case(as_) && (stem.eq_ignore_ascii_case(p) || same()) && !other(stem) && if as_.is_empty() { !other(&f) } else { !hidden(&f) }
        }).map(|(_, at)| at))
    }

    /// Refuses a file that cannot be beside the ones that are staged for the entry already.
    fn not_mixed(&self, p: &str, as_: &str) -> Result<()> {
        let (a, _) = self.file(p)?;
        // a build puts an edit into the whole file, so an edit made before it would undo it. An XML or a sound made now goes into
        // that file, but the page's text edits hold every label of the game's table. The files for parts of an entry are in a
        // folder of its name, where the whole file goes
        if as_.is_empty() {
            let edited = [".xml", ".json", ".wav", ".opus", "/"].iter().map(|x| self.is_staged(p, x)).collect::<Result<Vec<_>>>()?;
            ensure!(!edited.contains(&true), "This entry has a staged edit that would undo this file. Remove it under Changes first.");
        }
        ensure!(as_ != ".json" || !self.is_staged(p, "")?, "This entry has a whole file staged, and this edit would undo it. Remove that file under Changes first.");
        ensure!(a == STORE || !as_.starts_with('/') || !self.is_staged(p, "")?, "This entry has a whole file staged, so a part of it can't be replaced. Remove that file under Changes first.");
        Ok(())
    }

    /// Whether `body` may be staged for `p` as `as_`: an entry of the package, in a form it takes.
    fn check_stage(&self, p: &str, as_: &str, body: &[u8]) -> Result<()> {
        let (a, e) = self.file(p)?;
        ensure!(a != STORE || as_.ends_with(".png") || as_.ends_with(".dds"), "a texture store is not replaced whole: give a PNG or a DDS to one of its textures");
        converted_form(as_, body, || Ok(self.bytes(p)?.starts_with(PNG) || self.bytes(p)?.starts_with(DDS)))?;
        self.not_mixed(p, as_)?;
        // a texture takes an image of its own size: a DDS also of its own format, as it is (a PNG is encoded)
        if let Some((stem, dds)) = as_.strip_prefix('/').and_then(|s| s.strip_suffix(".dds").map(|s| (s, true)).or_else(|| s.strip_suffix(".png").map(|s| (s, false)))) {
            let t = self.texture(p, stem)?;
            if dds {
                texture::read_dds(&t, body)?;
            } else {
                let img = texture::read_png(body)?;
                ensure!((img.width, img.height) == (t.width, t.height), "the image is {}x{}, and texture {} takes {}x{}: give a PNG of exactly that size", img.width, img.height, t.name, t.width, t.height);
            }
        }
        // a converted form of the whole entry, or of one sound, is taken back here as `mod pack` takes it: a
        // broken XML or JSON (an added map entity it cannot copy, a value out of range) is refused now, not at Build
        if [".xml", ".json", ".opus", ".wav"].iter().any(|x| as_.ends_with(x)) {
            let (_, ent) = self.tree().entry(a, e);
            // two files may be checked at once: each gets a folder of its own, gone when this is done, however it ends
            let tmp = vicerpf_core::temp::folder("check")?;
            let file = tmp.join(format!("x.{}", as_.rsplit(['/', '.']).next().unwrap_or("x")));
            std::fs::write(&file, body).with_context(|| format!("writing {}", file.display()))?;
            let m = as_.strip_prefix('/').unwrap_or(as_).to_string();
            // an XML is of the whole file staged before it, if there is one, and goes back into that
            let (base, virt) = if as_ == ".xml" { self.base(p)? } else { (self.bytes(p)?, ent.virt) };
            unconvert::entry(&self.ctx().plugins, self.ctx().exe.platform, &base, &self.ctx().name(ent), virt, &[(m, file)])?;
        }
        // a whole file for an entry is judged as `mod check` judges it
        if as_.is_empty() {
            let (arch, ent) = self.tree().entry(a, e);
            let mut r = modpack::Report::default();
            modpack::check_raw(self.ctx(), arch, ent, body, p.trim_start_matches('/'), &mut r);
            if let Some(first) = r.errors.first() {
                let hint = if first.ends_with("the file holds none") { ": give a texture dictionary file, or drop a PNG or DDS on one texture's picture" } else { "" };
                bail!("{first}{hint}");
            }
        }
        Ok(())
    }

    /// The staged files, by the names shown for them (`staged_names`).
    fn staged(&self) -> Result<Value> {
        Ok(json!(self.staged_names()?.into_iter().map(|n| n.0).collect::<Vec<_>>()))
    }

    /// Takes the staged file `f` away. Not a whole file while an XML edit is staged for its entry: the edit was made of that
    /// file (`check_stage` refuses the other order), holds every value of it, and a build would put them all in.
    fn unstage(&self, f: &str) -> Result<Value> {
        let _held = self.staging.lock().unwrap_or_else(|e| e.into_inner());
        let p = under(&self.work, &self.kept_as(f)?)?;
        if p.is_file() {
            let entry = format!("/{f}");
            let edit = self.shown_at(&entry).map(|at| self.staged_as(at, &entry, ".xml")).transpose()?.flatten();
            if edit.is_some() {
                return Err(anyhow::Error::new(Refused("The staged XML edit of this entry was made from this file and holds all its values. Remove that edit first.".into())));
            }
            std::fs::remove_file(&p)?;
        }
        self.staged()
    }

    fn build(&self, shown: Option<&str>, name: &str, version: &str, author: &str, description: &str, closed: bool) -> Result<Value> {
        let _held = self.install.lock().unwrap_or_else(|e| e.into_inner());
        self.not_closing()?;
        self.launcher_known()?;
        let root = self.same_mods_root(shown)?;
        only_closed(closed)?;
        // the manager's rule, so that the window and `mod install` refuse the same names
        if !name.is_empty() {
            mods::check_name(name).with_context(|| format!("{name:?}: a mod name is a plain folder name"))?;
        }
        let build = mods::game_build(&self.game)?;
        let name = mods::init(&self.work, name, version.trim(), author.trim(), description.trim(), &build)?;
        // a failed install leaves the mods folder as it was (an earlier mod of that name stays): nothing to undo
        let done = mods::install(self.ctx(), &self.game, &root, &self.work, false)?;
        // the page shows these as warnings: nobody reads the console of a window they double-clicked. Building their own mod
        // again replaces it every time, so that is not one
        let notes: Vec<&String> = done.notes.iter().filter(|n| !done.same_author || Some(*n) != done.replaced.as_ref()).collect();
        Ok(json!({ "installed": name, "mods": crate::shown(&root), "warning": mods::loader_missing(&root), "old": old_loader(&root), "notes": notes, "leftovers": mods::leftover_paths(&root)? }))
    }

    /// `mod install` of the zip that is `len` bytes of `r`, called `name` in the person's own folder: written to a temporary
    /// file first, however long it takes, then installed by one request at a time. A mod it does not take is the caller's error, with every word of the reason.
    fn install(&self, r: &mut impl Read, len: u64, shown: Option<&str>, name: &str, force: bool, closed: bool) -> Result<Reply> {
        let (_gone, zip) = receive(r, len, name, vicerpf_core::temp::folder("install"))?;
        let _held = self.install.lock().unwrap_or_else(|e| e.into_inner());
        self.not_closing()?;
        self.launcher_known()?;
        let root = self.same_mods_root(shown)?;
        only_closed(closed)?;
        match mods::install_zip(self.ctx(), &self.game, &root, &zip, force) {
            Ok(i) => {
                let notes: Vec<String> = i.notes.into_iter().map(crate::no_temp).collect();
                ok_json(json!({ "installed": i.name, "mods": crate::shown(&root), "warning": mods::loader_missing(&root), "old": old_loader(&root), "notes": notes, "leftovers": mods::leftover_paths(&root)? }))
            }
            Err(e) => Ok(not_installed(&e)),
        }
    }

    /// The installed mods (the manager's `mod list`), and the folder they are in.
    fn mods(&self) -> Result<Value> {
        // read once: the list and the folder named with it are the same launcher's
        let root = self.mods_root();
        let said = self.put_right(&root);
        let list: Vec<Value> = mods::manifests(&root)?.iter().map(|m| json!({ "name": m["name"], "version": m["version"], "author": m["author"], "description": m["description"], "build": m["build"], "files": m["files"].as_array().map_or(0, Vec::len) })).collect();
        // for the Player page: the ones that are off too, and what ViceHook loads
        let all: Vec<Value> = mods::off::all(&root)?.iter().map(|(m, on)| json!({ "kind": "archive", "id": m["name"], "name": m["name"], "version": m["version"], "author": m["author"], "description": m["description"], "on": on })).chain(crate::plugins::list(&root)).collect();
        let live = self.jobs.lock().unwrap().iter().any(|j| j.kind == "live" && j.running());
        let left: Vec<String> = said.into_iter().chain(mods::leftover_note(&root)?).collect();
        let left = (!left.is_empty()).then(|| left.join("\n"));
        Ok(json!({ "root": crate::shown(&root), "all": all, "mods": list, "live": live, "leftover": left, "leftovers": mods::leftover_paths(&root)? }))
    }

    /// Puts right, the first time the mods folder `root` is shown, what a change left that was stopped (vicerpf ended, or the PC): the
    /// game may not wait for the next change. What there is to say of it. Not while the mods change, nor in a folder nobody picked.
    fn put_right(&self, root: &Path) -> Vec<String> {
        let mut righted = self.righted.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(said) = righted.get(root) {
            return said.clone();
        }
        let Ok(_held) = self.install.try_lock() else { return Vec::new() };
        if self.not_closing().is_err() || self.launcher_known().is_err() {
            return Vec::new();
        }
        let Some(said) = mods::put_right_first(root, &self.game) else { return Vec::new() };
        righted.insert(root.to_path_buf(), said.clone());
        said
    }

    /// `mods` after a change, with what the change warned of. A note that begins with one of `leftovers` says what `leftover` does:
    /// both windows leave it out.
    fn mods_after(&self, notes: Vec<String>) -> Result<Value> {
        // the change put right what was left before it did anything
        for said in self.righted.lock().unwrap_or_else(|e| e.into_inner()).values_mut() {
            said.clear();
        }
        let mut v = self.mods()?;
        v["notes"] = json!(notes);
        Ok(v)
    }

    /// `mod order`: `name` to place `to` (1 = first, lowest priority), its archives rebuilt.
    fn order(&self, shown: Option<&str>, name: &str, to: usize, closed: bool) -> Result<Value> {
        let _held = self.install.lock().unwrap_or_else(|e| e.into_inner());
        self.not_closing()?;
        only_closed(closed)?;
        let notes = mods::order(self.ctx(), &self.game, &self.same_mods_root(shown)?, name, to)?;
        self.mods_after(notes)
    }

    /// A model as glTF binary, as `convert` writes it (its textures in it as PNG).
    fn glb(&self, p: &str) -> Result<Reply> {
        let d = self.bytes(p)?;
        let (a, e) = self.file(p)?;
        let (_, ent) = self.tree().entry(a, e);
        let dir = vicerpf_core::temp::folder("gui-glb")?;
        let lookup = |h: u32| self.dict().get(&h).cloned();
        let made = convert::entry_to(self.ctx(), &d, &self.ctx().name(ent), ent.virt, &dir.join("m"), &crate::psin::Dict(&lookup));
        let glb = made.and_then(|_| std::fs::read(dir.join("m.glb")).context("the model has no drawable vicerpf reads"));
        let name = format!("{}.glb", p.rsplit('/').next().unwrap_or("model"));
        Ok(Reply { status: "200 OK", kind: "model/gltf-binary", body: glb?, name: Some(name) })
    }

    /// The terrain tiles: the archives `map/terrain/<group>/<tile>.rpf` whose name is a tile's (src/world.rs).
    fn tiles(&self) -> Value {
        let mut t: Vec<&str> = self.tree().archives.iter().filter(|a| a.label.contains("/map/terrain/")).filter_map(|a| a.label.rsplit('/').next()?.strip_suffix(".rpf")).filter(|n| crate::world::tile_box(n).is_some()).collect();
        t.sort();
        t.dedup();
        json!(t)
    }

    /// The archive whose label ends with `end`, and its entry of name `stem` and type `ty`, decoded, with its virtual size.
    fn named(&self, end: &str, stem: &str, ty: u8) -> Result<Option<(Vec<u8>, usize)>> {
        let h = vicerpf_core::hash::name64(stem);
        for a in self.tree().archives.iter().filter(|a| a.label.ends_with(end)) {
            if let Some(e) = a.entries.iter().find(|e| e.name == h && e.ty == Some(ty)) {
                return Ok(Some((a.read(&self.ctx().exe, e)?, e.virt as usize)));
            }
        }
        Ok(None)
    }

    /// `/world/<tile>/<kind>` as glTF binary: the tile's collision, navmesh, lights, water or height map (src/world.rs).
    fn world_glb(&self, p: &str) -> Result<Reply> {
        use crate::world::{palette, Part};
        let mut it = p.trim_start_matches("/world/").split('/');
        let (tile, kind) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        let b = crate::world::tile_box(tile).with_context(|| format!("{tile} is not a tile's name (n05_w12, s03_e07)"))?;
        let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        let part = |name: String, colour| Part { name, positions: Vec::new(), indices: Vec::new(), colour };
        let mut parts = Vec::new();
        match kind {
            "collision" => {
                let a = self.tree().archives.iter().find(|a| a.label.contains("/map/terrain/") && a.label.ends_with(&format!("/{tile}.rpf"))).with_context(|| format!("no archive of tile {tile}"))?;
                // the hi@ shapes are the same ground in more detail (for vehicles): left out when the names are known
                for e in a.entries.iter().filter(|e| e.ty == Some(6) && !self.ctx().names.get(e.name).is_some_and(|n| n.starts_with("hi@"))) {
                    let ms = crate::bound::meshes(&a.read(&self.ctx().exe, e)?, e.virt as usize)?;
                    let more = crate::world::collision(&self.ctx().name(e), ms, parts.len());
                    parts.extend(more);
                }
            }
            "navmesh" => {
                for n in crate::navmesh::names(b) {
                    // navmeshes0.rpf to navmeshes9.rpf: the others hold swaps and vehicles' meshes
                    let found = (0..10).find_map(|k| self.named(&format!("/navmeshes/navmeshes{k}.rpf"), &n, 79).transpose()).transpose()?;
                    let Some((d, virt)) = found else { continue };
                    parts.push(crate::world::navmesh(n, crate::navmesh::read(&d, virt)?, palette(parts.len())));
                }
            }
            "height" => {
                let name = crate::heightmap::name(cx, cy);
                let (d, _) = self.named("/terrain/heightmap.rpf", &name, 105)?.with_context(|| format!("the height map has no {name}"))?;
                let h = crate::heightmap::read(&d)?;
                let (w, cell) = (h.width, (h.max[0] - h.min[0]) / h.width as f32);
                let positions: Vec<[f32; 3]> = (0..w * h.height).map(|i| [h.min[0] + (i % w) as f32 * cell + cell / 2.0, h.min[1] + (i / w) as f32 * cell + cell / 2.0, h.metres(h.high[i])]).collect();
                // eight bands of colour from the lowest ground of the tile to the highest
                let (lo, hi) = positions.iter().fold((f32::MAX, f32::MIN), |(l, u), p| (l.min(p[2]), u.max(p[2])));
                const BANDS: [[u8; 4]; 8] = [[40, 110, 60, 255], [70, 140, 70, 255], [110, 165, 80, 255], [160, 180, 90, 255], [195, 180, 100, 255], [180, 140, 90, 255], [150, 120, 100, 255], [230, 230, 230, 255]];
                let mut bands: Vec<Part> = BANDS.iter().enumerate().map(|(i, c)| Part { name: format!("{name}_band{i}"), positions: positions.clone(), indices: Vec::new(), colour: *c }).collect();
                for y in 0..h.height - 1 {
                    for x in 0..w - 1 {
                        let i = (y * w + x) as u32;
                        let q = [i, i + 1, i + 1 + w as u32, i + w as u32];
                        let z = q.iter().map(|&k| positions[k as usize][2]).sum::<f32>() / 4.0;
                        let band = (((z - lo) / (hi - lo).max(0.01)) * 8.0).clamp(0.0, 7.0) as usize;
                        bands[band].indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
                    }
                }
                parts = bands;
            }
            "water" => {
                let name = crate::water::name(cx, cy);
                let (d, virt) = self.named("/watersystemheightmap/watersystemheightmap.rpf", &name, 5)?.with_context(|| format!("the water height map has no {name}"))?;
                let t = texture::dictionary(self.ctx().exe.platform, &d, virt)?.into_iter().next().context("an empty texture dictionary")?;
                let texels: Vec<u16> = texture::level0(&t)?.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
                parts = crate::water::sea(&texels, b[0], b[3]);
                ensure!(!parts.is_empty(), Refused(format!("no sea on {tile}: the ground of {name} is above 0 m everywhere")));
            }
            "lights" => {
                let mut by_colour: HashMap<[u8; 3], Part> = HashMap::new();
                for (d, l) in self.lights_over(b)? {
                    for li in crate::lights::read(&d, l.as_deref())?.into_iter().filter(|l| (b[0]..b[2]).contains(&l.pos[0]) && (b[1]..b[3]).contains(&l.pos[1])) {
                        // a colour of 3 bits a channel, so lights of one colour share a part
                        let c = li.colour.map(|v| v & 0xE0 | 0x10);
                        let q = by_colour.entry(c).or_insert_with(|| part(format!("lights_{:02x}{:02x}{:02x}", c[0], c[1], c[2]), [c[0], c[1], c[2], 255]));
                        crate::world::mark(li.pos, li.range.map_or(0.5, |r| (r / 8.0).clamp(0.25, 3.0)), q);
                    }
                }
                parts = by_colour.into_values().collect();
                ensure!(!parts.is_empty(), Refused(format!("no lights on {tile}")));
            }
            _ => bail!("{kind}: not one of collision, navmesh, lights, water, height"),
        }
        ensure!(parts.iter().any(|p| !p.indices.is_empty()), Refused(format!("nothing of {kind} on {tile}")));
        Ok(Reply { status: "200 OK", kind: "model/gltf-binary", body: crate::world::glb(&format!("{tile}_{kind}"), parts)?, name: Some(format!("{tile}_{kind}.glb")) })
    }

    /// The XML of the distlodlights maps whose extents meet the box, each with its lodlights partner's. Which maps
    /// hold what is read once (all 2,766 maps), on the first call that finds them.
    fn lights_over(&self, b: [f32; 4]) -> Result<Vec<(String, Option<String>)>> {
        use rayon::prelude::*;
        static INDEX: Mutex<Vec<(usize, usize, Option<usize>, [f32; 4])>> = Mutex::new(Vec::new());
        let mut index = INDEX.lock().unwrap_or_else(|e| e.into_inner());
        if index.is_empty() {
            let mut files = Vec::new();
            for (ai, a) in self.tree().archives.iter().enumerate() {
                for (ei, e) in a.entries.iter().enumerate().filter(|(_, e)| e.ty == Some(73)) {
                    let Some(n) = self.ctx().names.get(e.name).filter(|n| n.contains("_distlodlights")) else { continue };
                    let partner = vicerpf_core::hash::name64(&n.replace("_distlodlights", "_lodlights"));
                    files.push((ai, ei, a.entries.iter().position(|p| p.name == partner && p.ty == Some(73))));
                }
            }
            *index = files
                .into_par_iter()
                .filter_map(|(ai, ei, lod)| {
                    let (a, e) = self.tree().entry(ai, ei);
                    let x = crate::lights::xml(&a.read(&self.ctx().exe, e).ok()?, e.virt).ok()?;
                    let (lo, hi) = crate::lights::extents(&x)?;
                    Some((ai, ei, lod, [lo[0], lo[1], hi[0], hi[1]]))
                })
                .collect();
        }
        ensure!(!index.is_empty(), Refused("no lights maps found: they are found by their names (`*_distlodlights_*.zmap`), so the name list is needed".into()));
        index
            .par_iter()
            .filter(|f| f.3[0] <= b[2] && f.3[2] >= b[0] && f.3[1] <= b[3] && f.3[3] >= b[1])
            .map(|&(ai, ei, lod, _)| {
                let (a, e) = self.tree().entry(ai, ei);
                let lod = lod.map(|li| crate::lights::xml(&a.read(&self.ctx().exe, &a.entries[li])?, a.entries[li].virt)).transpose()?;
                Ok((crate::lights::xml(&a.read(&self.ctx().exe, e)?, e.virt)?, lod))
            })
            .collect()
    }

    /// Entries whose decoded text holds the words of `q` (the full-text index of `vicerpf search`).
    fn search(&self, q: &str) -> Value {
        let mut out = Vec::new();
        match search::search(self.names.as_deref(), &self.game, q, true, &mut out) {
            Ok(_) => {
                let hits: Vec<Value> = String::from_utf8_lossy(&out).lines().filter_map(|l| serde_json::from_str(l).ok()).take(500).collect();
                json!({ "built": true, "hits": hits })
            }
            Err(e) => json!({ "built": false, "why": crate::explain(&e) }),
        }
    }

    fn changes(&self) -> Changes {
        Changes { install: self.install.clone(), adding: self.adding.clone(), staging: self.staging.clone(), jobs: self.jobs.clone(), closing: self.closing.clone() }
    }

    fn not_closing(&self) -> Result<()> {
        ensure!(!self.closing.load(Ordering::SeqCst), Refused(CLOSING.into()));
        Ok(())
    }

    /// Starts a job of `kind` (`job_args`); `other` is the folder of the build to compare with, for diff; `shown` the
    /// mods folder the page showed, for the two that change it.
    fn start_job(&self, kind: &str, other: Option<&str>, shown: Option<&str>) -> Result<Value> {
        let other = match (kind, other) {
            ("diff", Some(o)) if !o.is_empty() => Some(PathBuf::from(o)),
            #[cfg(windows)]
            ("diff", _) => match crate::browse_folder("vicerpf: choose the other build's game folder (compared as the older one)") {
                Ok(Some(p)) => Some(p),
                Ok(None) => return Ok(json!({ "cancelled": true })),
                Err(e) => bail!(Refused(e.to_string())),
            },
            _ => None,
        };
        let other = other.map(|o| crate::game_folder(&o).ok_or_else(|| anyhow::Error::new(Refused(format!("{} is not a game folder: neither it nor a folder above it holds the game's executable and archives", o.display()))))).transpose()?;
        // held from here until the job is in the list: the launcher is not changed between reading its folder and starting on it
        let mut jobs = self.jobs.lock().unwrap();
        // it changes the installed mods too, and would only fail on the mods folder's lock. Not waited for: `finish` takes this
        // lock first, then the jobs
        let changes = matches!(kind, "redeploy" | "live");
        let held = changes.then(|| self.install.try_lock());
        ensure!(!matches!(held, Some(Err(std::sync::TryLockError::WouldBlock))), Refused(BUSY.into()));
        let root = if changes { self.same_mods_root(shown)? } else { self.mods_root() };
        let args = job_args(kind, &self.game, &self.work, &root, other.as_deref()).map_err(|e| anyhow::Error::new(Refused(e.to_string())))?;
        let installed = root.join("vicerpf").join("mods.json").is_file();
        // it would only make an empty folder there, which then looks like a launcher that was found
        ensure!(kind != "redeploy" || installed || self.launcher_known().is_ok(), Refused("no launcher is picked yet and no mods are installed, so there is nothing to rebuild".into()));
        if kind == "live" {
            self.launcher_known()?;
            ensure!(installed, Refused("live edits go into the mods folder's archives with the installed mods: build and install the mod once first".into()));
            ensure!(self.work.is_dir() && !self.staged()?.as_array().is_some_and(Vec::is_empty), Refused("nothing is staged to keep live".into()));
        }
        if let Some(j) = jobs.iter().find(|j| (j.kind == kind || names_job(kind) && names_job(&j.kind)) && j.running()) {
            bail!(Refused(format!("a {} job is running already (job {})", j.kind, j.id)));
        }
        let mut all = job_head(kind, &self.exe, self.names.as_deref());
        all.extend(args);
        let job = Arc::new(Job::start(jobs.len(), kind, &all)?);
        jobs.push(job.clone());
        Ok(json!({ "id": job.id }))
    }

    fn jobs(&self) -> Value {
        json!(self.jobs.lock().unwrap().iter().map(|j| j.summary()).collect::<Vec<_>>())
    }

    fn job(&self, id: usize) -> Result<Arc<Job>> {
        self.jobs.lock().unwrap().get(id).cloned().context("no such job")
    }

    /// The mods folder now: the launcher picked in the window can change it. A change of the installed mods reads it after taking `install`.
    fn mods_root(&self) -> PathBuf {
        // with no launcher's folder to name (Linux, nothing picked) the list is of a folder that is not there
        self.launcher.read().unwrap_or_else(|e| e.into_inner()).root.clone().unwrap_or_else(|| self.work.join("no-launcher"))
    }

    /// The mods folder, if it is still the one the page showed (`shown`, the request's `root`); refused when the launcher
    /// was changed since, in another tab or while this waited. Call it with `install` or `jobs` held, and use the folder it
    /// gives. Only `--serve` without `--ask-launcher` may send none: its program shows no launcher.
    fn same_mods_root(&self, shown: Option<&str>) -> Result<PathBuf> {
        let now = self.mods_root();
        ensure!(shown.map_or(!self.asks, |s| Path::new(s) == now || s == crate::shown(&now)), Refused(LIST_CHANGED.into()));
        Ok(now)
    }

    /// Refuse to put anything into a mods folder nobody picked. The page asks first, so this is for a page that did not.
    fn launcher_known(&self) -> Result<()> {
        let l = self.launcher.read().unwrap_or_else(|e| e.into_inner());
        ensure!(l.chosen() || (!self.asks && l.root.is_some()), Refused(NO_LAUNCHER.into()));
        Ok(())
    }

    /// The launcher mods are installed for, and the ones to pick from.
    fn launcher(&self) -> Value {
        self.launcher.read().unwrap_or_else(|e| e.into_inner()).json(&|k| std::env::var_os(k))
    }

    /// Pick the launcher. VODKA has no fixed place: its folder is `folder`, else the one known (not with `ask`), else asked for.
    /// darner has one, so the folder beside it is only taken with `folder` or `ask`, and kept until `usual`.
    fn set_launcher(&self, id: &str, folder: Option<&str>, ask: bool, usual: bool) -> Result<Value> {
        let refuse = |e: anyhow::Error| anyhow::Error::new(Refused(format!("{e:#}")));
        let env = |k: &str| std::env::var_os(k);
        let layer = mods::Layer::from_id(id).ok_or_else(|| Refused(format!("{id:?}: no such launcher (victory, larp, darner or vodka)")))?;
        // a job was given its folder when it started: half of it would be in the old one
        let busy = |jobs: &[Arc<Job>]| match jobs.iter().find(|j| matches!(j.kind.as_str(), "redeploy" | "live") && j.running()) {
            Some(j) => Err(anyhow::Error::new(Refused(format!("a {} job is running in the mods folder: stop it or let it end, then change the launcher", j.kind)))),
            None => Ok(()),
        };
        busy(&self.jobs.lock().unwrap())?;
        let now = self.launcher.read().unwrap_or_else(|e| e.into_inner()).clone();
        let exe = crate::launcher::program(layer).unwrap_or_default();
        let give = || Refused(format!("give the folder {} is in (the one with {exe})", layer.name()));
        let beside = match folder.filter(|f| !f.trim().is_empty()) {
            // LARP_MODS_DIR names VODKA's folder to VODKA too, so there is nothing to ask
            _ if now.fixed || usual || exe.is_empty() || (layer == mods::Layer::Vodka && mods::layer_root(layer, env).is_ok()) => None,
            Some(f) => Some(PathBuf::from(f)),
            None if !ask && now.root_of(layer, &env).is_ok() => None,
            None if !self.vodka_dialog => bail!(give()),
            #[cfg(windows)]
            None => match crate::browse_folder(&format!("vicerpf: choose the folder {} is in (the one with {exe})", layer.name())) {
                Ok(Some(p)) => Some(p),
                Ok(None) => return Ok(json!({ "cancelled": true })),
                Err(e) => bail!(Refused(e.to_string())),
            },
            #[cfg(not(windows))]
            None => bail!(give()),
        };
        let beside = beside.map(|v| crate::launcher::mods_beside(layer, &v)).transpose().map_err(refuse)?;
        // not while mods are being installed, nor while a job starts
        let _held = self.install.lock().unwrap_or_else(|e| e.into_inner());
        self.not_closing()?;
        let jobs = self.jobs.lock().unwrap();
        busy(&jobs)?;
        let mut l = self.launcher.write().unwrap_or_else(|e| e.into_inner());
        // (a pick that fails changes nothing)
        let mut to = l.clone();
        if usual && !to.fixed {
            to.usual();
        }
        let unsaved = to.pick(layer, beside, &env).map_err(refuse)?;
        *l = to;
        drop(l);
        let mut v = self.launcher();
        v["unsaved"] = json!(unsaved);
        Ok(v)
    }

    /// `mod uninstall`: the mod and its archives go, the others are rebuilt.
    fn uninstall(&self, shown: Option<&str>, name: &str, closed: bool) -> Result<Value> {
        let _held = self.install.lock().unwrap_or_else(|e| e.into_inner());
        self.not_closing()?;
        only_closed(closed)?;
        let notes = mods::uninstall(self.ctx(), &self.game, &self.same_mods_root(shown)?, name)?;
        self.mods_after(notes)
    }

    /// Turns the mod `id` of the Player page's list on or off, with every game closed.
    fn switch(&self, shown: Option<&str>, kind: &str, id: &str, on: bool) -> Result<Value> {
        // a file beside the archives does not wait for a rebuild, which can take minutes
        static PLUGINS: Mutex<()> = Mutex::new(());
        let of = if kind == "archive" { &*self.install } else { &PLUGINS };
        let _held = of.lock().unwrap_or_else(|e| e.into_inner());
        self.not_closing()?;
        let root = self.same_mods_root(shown)?;
        only_closed(true)?;
        let notes = match kind {
            "archive" if on => crate::newped::turn_on(self.ctx(), &self.game, &root, id)?,
            "archive" => crate::newped::turn_off(self.ctx(), &self.game, &root, id)?,
            _ => crate::plugins::turn(&root, kind, id, on).map_err(refused)?.into_iter().map(|o| format!("{} is off now: only one menu is on at a time.", o.trim_end_matches(".asi"))).collect(),
        };
        self.mods_after(notes)
    }

    /// Why the loader is missing (or null), what to say when it is too old, whether the page may offer to copy it from beside the program, and the mods folder.
    fn loader(&self) -> Value {
        let root = self.mods_root();
        json!({ "warning": mods::loader_missing(&root), "old": old_loader(&root), "beside": mods::loader_beside().is_some(), "root": crate::shown(&root) })
    }

    /// Put the mod loader into the mods folder: the file in the body; with none, the one beside the program (a release zip
    /// up to 0.3.4), else the pinned release (`fetch`: downloaded and checked).
    fn put_loader(&self, shown: Option<&str>, body: &[u8], fetch: impl Fn() -> Result<Vec<u8>>) -> Result<Value> {
        let beside = mods::loader_beside();
        // the download can take long, so nothing is held while it runs, and both checks are made again after it
        let fetched = if body.is_empty() && beside.is_none() {
            self.launcher_known()?;
            self.same_mods_root(shown)?;
            Some(fetch()?)
        } else {
            None
        };
        let _held = self.install.lock().unwrap_or_else(|e| e.into_inner());
        self.not_closing()?;
        self.launcher_known()?;
        let root = self.same_mods_root(shown)?;
        match (fetched, beside) {
            (Some(bytes), _) => drop(mods::write_loader(&root, &bytes)?),
            (None, Some(f)) if body.is_empty() => drop(mods::install_loader(&root, &f)?),
            _ => loader_from(&root, body)?,
        }
        Ok(self.loader())
    }

    fn route(&self, method: &str, target: &str, body: &[u8]) -> Result<Reply> {
        let q = query(target);
        let p = q.get("p").map(String::as_str).unwrap_or("/");
        // the mods folder the page showed
        let root = q.get("root").map(String::as_str);
        let i = || q.get("i").and_then(|i| i.parse().ok()).context("i: a number");
        match (method, target.split('?').next().unwrap_or("")) {
            ("GET", "/") => Ok(Reply { status: "200 OK", kind: "text/html; charset=utf-8", body: self.page.replace("__PAGE__", self.launcher.read().unwrap_or_else(|e| e.into_inner()).page()).into_bytes(), name: None }),
            ("POST", "/api/page") => {
                self.launcher.read().unwrap_or_else(|e| e.into_inner()).keep_page(p)?;
                ok_json(json!(p))
            }
            ("GET", "/api/ls") => ok_json(self.ls(p)?),
            ("GET", "/api/find") => ok_json(self.find(q.get("q").map(String::as_str).unwrap_or(""))),
            ("GET", "/api/info") => ok_json(self.info(p)?),
            // with &loose=1 a resource under its RSC8 header, as the mod loader's stream folder takes it
            ("GET", "/api/raw") => {
                let body = if q.contains_key("loose") { self.loose(p)? } else { self.bytes(p)?.to_vec() };
                Ok(Reply { status: "200 OK", kind: "application/octet-stream", body, name: Some(p.rsplit('/').next().unwrap_or("entry").to_string()) })
            }
            ("GET", "/api/text") => self.text(p),
            ("GET", "/api/plugin") => self.plugin_out(p),
            ("GET", "/api/tex") => self.tex(p, i()?, q.contains_key("staged"), q.get("ev").and_then(|e| e.parse::<f32>().ok()).filter(|e| e.is_finite())),
            ("GET", "/api/audio") => self.audio(p, i()?),
            // a stream decoded, as 16-bit WAV (the native app plays and draws it without an Opus decoder)
            ("GET", "/api/pcm") => self.pcm(p, i()?),
            ("GET", "/api/staged") => ok_json(self.staged()?),
            // a staged file's own bytes (the XML editor shows a staged edit again)
            ("GET", "/api/staged-file") => {
                let f = under(&self.work, &self.kept_as(q.get("f").map(String::as_str).unwrap_or(""))?)?;
                let body = std::fs::read(&f).map_err(|e| {
                    let why = if e.kind() == std::io::ErrorKind::NotFound { format!("{} is not staged", f.display()) } else { format!("reading {}, your staged edit of this file", f.display()) };
                    anyhow::Error::new(e).context(why)
                })?;
                Ok(Reply { status: "200 OK", kind: "text/plain; charset=utf-8", body, name: None })
            }
            (_, t) if t.starts_with("/api/gta5/") => self.g5_route(method, &t["/api/gta5/".len()..], &q, body),
            ("GET", "/api/loader") => ok_json(self.loader()),
            ("GET", "/api/mods") => ok_json(self.mods()?),
            ("GET", "/api/launcher") => ok_json(self.launcher()),
            ("POST", "/api/launcher") => ok_json(self.set_launcher(q.get("id").map(String::as_str).unwrap_or(""), q.get("folder").map(String::as_str), q.contains_key("ask"), q.contains_key("usual"))?),
            ("POST", "/api/loader") => ok_json(self.put_loader(root, body, mods::fetch_loader)?),
            ("GET", "/api/refs") => {
                // entries that mention this one (refs index; empty when there is none)
                let mut out = Vec::new();
                let users: Vec<String> = match crate::refs::query(self.ctx(), &self.game, p.trim_start_matches('/'), false, &mut out) {
                    Ok(()) => String::from_utf8_lossy(&out).lines().filter_map(|l| l.strip_prefix("used by  ")).map(|l| l.rsplit_once("  (").map_or(l, |x| x.0).to_string()).collect(),
                    Err(_) => Vec::new(),
                };
                ok_json(json!(users))
            }
            ("POST", "/api/stage") => ok_json(self.stage(p, q.get("as").map(String::as_str).unwrap_or(""), body)?),
            ("POST", "/api/entity") => ok_json(self.entity(p, &q)?),
            ("POST", "/api/unstage") => ok_json(self.unstage(q.get("f").map(String::as_str).unwrap_or(""))?),
            ("POST", "/api/switch") => {
                let f = |k: &str| q.get(k).map_or("", String::as_str);
                ok_json(self.switch(root, f("kind"), f("id"), f("on") == "1")?)
            }
            ("POST", "/api/uninstall") => ok_json(self.uninstall(root, q.get("name").map(String::as_str).unwrap_or(""), q.contains_key("closed"))?),
            ("POST", "/api/build") => {
                let f = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
                ok_json(self.build(root, f("name"), f("version"), f("author"), f("description"), q.contains_key("closed"))?)
            }
            ("POST", "/api/order") => {
                let to = q.get("to").and_then(|t| t.parse().ok()).context("to: a number")?;
                ok_json(self.order(root, q.get("name").map(String::as_str).unwrap_or(""), to, q.contains_key("closed"))?)
            }
            // a tile's world data (/world/<tile>/<kind>) comes as a model, so the model view draws it
            ("GET", "/api/glb") if p.starts_with("/world/") => self.world_glb(p),
            ("GET", "/api/glb") => self.glb(p),
            // the terrain tiles the World tab offers
            ("GET", "/api/world") => ok_json(self.tiles()),
            ("GET", "/api/search") => ok_json(self.search(q.get("q").map(String::as_str).unwrap_or(""))),
            ("POST", "/api/job") => {
                only_closed(q.contains_key("closed"))?;
                ok_json(self.start_job(q.get("kind").map(String::as_str).unwrap_or(""), q.get("other").map(String::as_str), root)?)
            }
            ("GET", "/api/jobs") => ok_json(self.jobs()),
            // the world map's index (vicerpf map build), as it is: the page reads it
            ("GET", "/api/map") => match crate::map::index_path().filter(|p| p.is_file()) {
                Some(p) => Ok(Reply { status: "200 OK", kind: "application/octet-stream", body: std::fs::read(p)?, name: None }),
                None => bail!("no map index yet: build it here, or with vicerpf map build <game>"),
            },
            // how many names the list holds (0: none yet, entries show as hashes), and whether one is being made
            ("GET", "/api/names") => ok_json(self.names_state()),
            ("POST", "/api/names/show") => ok_json(self.show_names()?),
            ("GET", "/api/joaat") => ok_json(json!(q.get("h").and_then(|h| u32::from_str_radix(h.trim_start_matches("0x"), 16).ok()).and_then(|h| self.dict().get(&h).cloned()))),
            ("GET", "/api/langs") => ok_json(languages(lang_dir().as_deref()).iter().map(|(c, v)| json!({ "code": c, "name": v["name"], "machine": v["machine"] })).collect()),
            ("GET", "/api/lang") => ok_json(languages(lang_dir().as_deref()).remove(q.get("l").map(String::as_str).unwrap_or("")).map_or(json!({}), |v| v["texts"].clone())),
            ("GET", "/api/job-log") => {
                let from = q.get("from").and_then(|f| f.parse().ok()).unwrap_or(0);
                ok_json(self.job(q.get("id").and_then(|i| i.parse().ok()).context("id: a number")?)?.log_from(from))
            }
            ("POST", "/api/job-stop") => {
                self.job(q.get("id").and_then(|i| i.parse().ok()).context("id: a number")?)?.stop();
                ok_json(self.jobs())
            }
            _ => Ok(Reply { status: "404 Not Found", kind: "text/plain", body: b"not found".to_vec(), name: None }),
        }
    }

    fn handle(&self, s: TcpStream) -> Result<()> {
        let mut r = BufReader::new(s.try_clone()?);
        let mut s = s;
        loop {
            let mut line = String::new();
            if head_line(&mut r, &mut line)? == 0 {
                return Ok(());
            }
            let mut parts = line.split_whitespace();
            let (method, target) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("/").to_string());
            let mut headers = HashMap::new();
            loop {
                let mut h = String::new();
                if head_line(&mut r, &mut h)? == 0 || h.trim().is_empty() {
                    break;
                }
                ensure!(headers.len() < 100, "too many headers");
                // a header sent twice is not one any browser sends: the pair fails every check that compares it (Host, Origin)
                if let Some((k, v)) = h.split_once(':') {
                    headers.entry(k.trim().to_ascii_lowercase()).and_modify(|e: &mut String| e.push_str(", again")).or_insert_with(|| v.trim().to_string());
                }
            }
            let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
            // who may call and how much the route takes are decided before a body is read; a refused request's body never is
            let refused = refusal(&target, &headers, self.port, &self.token).or_else(|| (len > body_cap(&method, &target)).then_some(("413 Payload Too Large", "too large")));
            let reply = match refused {
                Some((status, why)) => Ok(Reply { status, kind: "text/plain", body: why.into(), name: None }),
                // not read into memory: a mod's zip can be larger than that
                None if method == "POST" && target.split('?').next() == Some("/api/install") => {
                    let q = query(&target);
                    self.install(&mut r, len as u64, q.get("root").map(String::as_str), q.get("name").map_or("mod.zip", String::as_str), q.get("force").is_some_and(|f| f == "1"), q.contains_key("closed"))
                }
                None if method == "POST" && target.split('?').next() == Some("/api/gta5/file") => {
                    let q = query(&target);
                    self.g5_file(&mut r, len as u64, q.get("set").map_or("", String::as_str), q.get("path").map_or("", String::as_str))
                }
                None => {
                    // what arrives, not what the header declares, takes the memory
                    let mut body = Vec::new();
                    r.by_ref().take(len as u64).read_to_end(&mut body)?;
                    ensure!(body.len() == len, "request cut short");
                    let free = if method == "POST" { self.not_closing() } else { Ok(()) };
                    free.and_then(|()| self.route(&method, &target, &body))
                }
            };
            let reply = reply.unwrap_or_else(|e| {
                Reply { status: status_of(&e), kind: "text/plain; charset=utf-8", body: crate::explain(&e).into_bytes(), name: None }
            });
            let mut h = format!("HTTP/1.1 {}\r\nServer: vicerpf\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: frame-ancestors 'none'\r\n", reply.status, reply.kind, reply.body.len());
            if let Some(n) = &reply.name {
                h.push_str(&format!("Content-Disposition: inline; filename=\"{}\"\r\n", n.replace('"', "")));
            }
            if refused.is_some() {
                h.push_str("Connection: close\r\n");
            }
            h.push_str("\r\n");
            s.write_all(h.as_bytes())?;
            s.write_all(&reply.body)?;
            if refused.is_some() {
                return Ok(());
            }
        }
    }
}

/// A folder that is removed when this goes out of use.
struct Gone(PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Writes the next `len` bytes of `r` to the file `to`. A disk that does not take them fails it only once all of them are read:
/// the page gets the reason instead of a connection that closed on it.
fn spool(r: &mut impl Read, len: u64, to: Result<PathBuf>) -> Result<PathBuf> {
    let mut out = to.and_then(|to| Ok((std::fs::File::create(&to).with_context(|| format!("writing {}", to.display()))?, to)));
    let (mut buf, mut left) = (vec![0u8; 1 << 20], len);
    while left > 0 {
        let n = r.read(&mut buf[..left.min(1 << 20) as usize])?;
        ensure!(n > 0, "request cut short");
        left -= n as u64;
        let wrote = out.as_mut().map_or(Ok(()), |(f, to)| f.write_all(&buf[..n]).with_context(|| format!("writing {}", to.display())));
        if let Err(e) = wrote {
            out = Err(e);
        }
    }
    out.map(|(_, to)| to)
}

/// The zip `name` that is `len` bytes of `r`, written into the new folder `dir` (`spool`), and what removes that folder. A name
/// that can't be a file here is the mod name `mod install` makes of it, so the mod is called the same either way.
fn receive(r: &mut impl Read, len: u64, name: &str, dir: std::io::Result<vicerpf_core::temp::Temp>) -> Result<(Option<vicerpf_core::temp::Temp>, PathBuf)> {
    let (gone, zip) = match dir {
        Ok(d) => {
            let zip = under(&d, name).or_else(|_| under(&d, &format!("{}.zip", mods::zip_name(Path::new(name)))));
            (Some(d), zip)
        }
        Err(e) => (None, Err(e.into())),
    };
    Ok((gone, spool(r, len, zip)?))
}

/// The reply for a zip that was not installed: 409 with both versions for a mod of another game version, which the page asks
/// about, else 400 with the reason.
fn not_installed(e: &anyhow::Error) -> Reply {
    let Some(w) = e.downcast_ref::<mods::WrongBuild>() else {
        return Reply { status: "400 Bad Request", kind: "text/plain; charset=utf-8", body: crate::explain(e).into_bytes(), name: None };
    };
    let why = if w.want.is_empty() {
        format!("{} does not say which game version it was made for, and this game is {}.", w.name, w.have)
    } else {
        format!("{} was made for game version {}, and this game is {}.", w.name, w.want, w.have)
    };
    Reply { status: "409 Conflict", kind: "application/json", body: json!({ "error": why, "want": w.want, "have": w.have }).to_string().into_bytes(), name: None }
}

/// One line of a request's head, at most 16 KB (read before the gate, so it takes only so much memory from whoever is connected).
fn head_line(r: &mut impl BufRead, line: &mut String) -> Result<usize> {
    let n = r.by_ref().take(16 << 10).read_line(line)?;
    ensure!(n < 16 << 10 || line.ends_with('\n'), "request line too long");
    Ok(n)
}

/// A name Windows takes for another: a trailing dot or space is dropped (`x.` is `x`), and a device name (`CON`, `COM1`, `nul.txt`)
/// is the device. Refused on every system: the staged folder becomes a mod folder that is used on Windows.
fn aliased(c: &str) -> bool {
    crate::device(c) || c.ends_with(['.', ' '])
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const DDS: &[u8] = b"DDS ";

/// What to say when the loader in the mods folder `root` is too old for the mods installed there (or null).
fn old_loader(root: &Path) -> Option<String> {
    let m = mods::manifests(root).ok()?;
    mods::loader_too_old(root, mods::files_of(&m), mods::any_adds_car(root, &m))
}

/// Put the file a person chose (the body of the request) into the mods folder `root` as the mod loader, if it is one.
fn loader_from(root: &Path, body: &[u8]) -> Result<()> {
    mods::write_loader(root, body).map(|_| ())
}

/// A request the server will not take (a file of the wrong size, form or entry), answered 400 with
/// its reason; any other failure is the server's, 500.
#[derive(Debug)]
struct Refused(String);
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Refused {}

fn refused(e: anyhow::Error) -> anyhow::Error {
    anyhow::Error::new(Refused(format!("{e:#}")))
}

/// Refuses a change of the mods folder that is `asked` for only with every game closed while one is open.
fn only_closed(asked: bool) -> Result<()> {
    if asked { crate::plugins::no_game_open().map_err(refused) } else { Ok(()) }
}

/// Whether a job of this kind makes the name list. Only one of them runs at a time.
pub(crate) fn names_job(kind: &str) -> bool {
    kind.starts_with("names-build")
}

/// Whether two readings of the game's archives gave the same archives and entries. Their labels can differ: names were found.
fn same_entries(a: &[vicerpf_core::rpf::Archive], b: &[vicerpf_core::rpf::Archive]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.entries.len() == b.entries.len() && a.entries.iter().zip(&b.entries).all(|(x, y)| (x.name, x.ty, x.size) == (y.name, y.ty, y.size)))
}

/// The tree of the game's files and the names for reading them, made beside each other: both only read, and neither needs the
/// other. A tree that can't be made is the error, once the names are done too; the names can't fail.
fn tree_and_names(ctx: &Ctx, game: &Path, exe: &Path) -> Result<(Tree, HashMap<u32, String>)> {
    let (tree, dict) = rayon::join(|| Tree::build(ctx, game), || convert::dictionary(ctx, exe));
    Ok((tree?, dict))
}

/// The texture stores of the game folder.
fn stores_in(game: &Path) -> Result<Vec<PathBuf>> {
    let (mut stores, mut dirs) = (Vec::new(), vec![game.to_path_buf()]);
    while let Some(d) = dirs.pop() {
        for p in std::fs::read_dir(&d)?.flatten().map(|e| e.path()) {
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttpf")) {
                stores.push(p);
            }
        }
    }
    Ok(stores)
}

/// A texture store's path in the tree.
fn store_path(game: &Path, store: &Path) -> String {
    store.strip_prefix(game).unwrap_or(store).to_string_lossy().replace('\\', "/")
}

/// Puts the texture stores into the tree, at their paths in the game folder.
fn add_stores(tree: &mut Tree, game: &Path, stores: &[PathBuf]) -> Result<()> {
    for (i, p) in stores.iter().enumerate() {
        tree.add(&store_path(game, p), STORE, i, p.metadata()?.len());
    }
    Ok(())
}

/// The arguments every job starts with: the game's executable and the name list. A list that is not there yet is
/// named only to the job that builds it: any other command refuses it, and shows names as hashes without one.
fn job_head(kind: &str, exe: &Path, names: Option<&Path>) -> Vec<OsString> {
    let mut v = vec!["--exe".into(), exe.into()];
    if let Some(n) = names.filter(|n| n.is_file() || names_job(kind)) {
        v.extend(["--names".into(), n.into()]);
    }
    v
}

/// The arguments of a job of `kind` for the game `game`, the window's staged changes `work` and mods folder
/// `mods`; `other` is the other build's game folder, for diff. Nothing the page sent but the kind (and that
/// folder, checked as a game folder) goes into them.
fn job_args(kind: &str, game: &Path, work: &Path, mods: &Path, other: Option<&Path>) -> Result<Vec<OsString>> {
    let (g, w, m) = (game.as_os_str().to_owned(), work.as_os_str().to_owned(), mods.as_os_str().to_owned());
    let s = |x: &str| OsString::from(x);
    Ok(match kind {
        "verify" => vec![s("verify"), g],
        "verify-deep" => vec![s("verify"), g, s("--deep")],
        // the other build is the older one: what this game changed since it
        "diff" => vec![s("diff"), other.context("diff needs the other build's game folder")?.as_os_str().to_owned(), g],
        "names-build" => vec![s("names"), s("build"), g],
        // from the game's files only: no download
        "names-build-offline" => vec![s("names"), s("build"), g, s("--offline")],
        // the window's own: a list that can be used after its quick part, then the rest
        "names-build-quick" => vec![s("names"), s("build"), g, s("--quick-first")],
        "search-build" => vec![s("search"), g, s("build")],
        "refs-build" => vec![s("refs"), g, s("build")],
        "map-build" => vec![s("map"), s("build"), g],
        "mod-check" => vec![s("mod"), s("check"), g, w, s("--mods"), m],
        "redeploy" => vec![s("mod"), s("redeploy"), g, s("--mods"), m],
        "live" => vec![s("mod"), s("live"), g, w, s("-o"), mods.join("rpf").into_os_string(), s("--stop-on-stdin-close")],
        _ => bail!("{kind:?} is not a job the window runs"),
    })
}

/// A command run for the page: this program again (`job_args`), its output kept line by line.
struct Job {
    id: usize,
    kind: String,
    child: Mutex<std::process::Child>,
    log: Arc<Mutex<Vec<String>>>,
    since: Instant,
    /// how it ended, once it has
    ended: Mutex<Option<String>>,
    /// Stop was asked for: a job killed reports exit 1 on Windows, and is "stopped", not "failed"
    stopped: std::sync::atomic::AtomicBool,
}

impl Job {
    fn start(id: usize, kind: &str, args: &[OsString]) -> Result<Job> {
        use std::process::{Command, Stdio};
        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: a window double-clicked has no console to show it in. BELOW_NORMAL_PRIORITY_CLASS for the name list,
            // which takes every core while the person works in the window
            cmd.creation_flags(0x0800_0000 | if names_job(kind) { 0x4000 } else { 0 });
        }
        if names_job(kind) {
            // and a quarter of the cores stay free: with every core taken the window answered several times slower
            let n = rayon::current_num_threads();
            cmd.env("RAYON_NUM_THREADS", (n - n / 4).to_string());
        }
        let mut child = cmd.spawn().context("starting vicerpf for the job")?;
        let log = Arc::new(Mutex::new(vec![format!("vicerpf {}", args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" "))]));
        for out in [child.stdout.take().map(|o| Box::new(o) as Box<dyn Read + Send>), child.stderr.take().map(|o| Box::new(o) as Box<dyn Read + Send>)].into_iter().flatten() {
            let log = log.clone();
            std::thread::spawn(move || keep_lines(out, &log));
        }
        Ok(Job { id, kind: kind.to_string(), child: Mutex::new(child), log, since: Instant::now(), ended: Mutex::new(None), stopped: Default::default() })
    }

    fn running(&self) -> bool {
        let mut ended = self.ended.lock().unwrap();
        if ended.is_none() {
            if let Ok(Some(st)) = self.child.lock().unwrap().try_wait() {
                let asked = self.stopped.load(std::sync::atomic::Ordering::SeqCst);
                *ended = Some(match st.code() { Some(0) if asked => "stopped (cleanly)".into(), Some(0) => "done".into(), _ if asked => "stopped".into(), Some(c) => format!("failed (exit {c})"), None => "stopped".into() });
            }
        }
        ended.is_none()
    }

    fn summary(&self) -> Value {
        let running = self.running();
        json!({ "id": self.id, "kind": self.kind, "running": running, "ended": *self.ended.lock().unwrap(), "lines": self.log.lock().unwrap().len() })
    }

    fn log_from(&self, from: usize) -> Value {
        let (lines, next) = {
            let log = self.log.lock().unwrap();
            (log.get(from..).unwrap_or_default().to_vec(), log.len())
        };
        let running = self.running();   // sets `ended`
        json!({ "lines": lines, "next": next, "running": running, "ended": *self.ended.lock().unwrap() })
    }

    /// `mod live` is stopped by closing its input (it then rebuilds the archives without its edits); any other job is killed.
    fn stop(&self) {
        self.stopped.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut c = self.child.lock().unwrap();
        if self.kind == "live" {
            drop(c.stdin.take());
        } else {
            let _ = c.kill();
        }
    }

    /// Kills it, `mod live` too, and waits a little until it is gone: what it left half done is for the next mod command to put right.
    fn cut_off(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let _ = self.child.lock().unwrap().kill();
        for _ in 0..50 {
            if !self.running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Reads `out` into `log`, a line at each `\n` or `\r` (progress lines rewrite themselves with `\r`), keeping
/// the last 20,000 lines.
fn keep_lines(mut out: Box<dyn Read + Send>, log: &Mutex<Vec<String>>) {
    let (mut buf, mut line) = ([0u8; 8192], Vec::new());
    while let Ok(n) = out.read(&mut buf) {
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            if b == b'\n' || b == b'\r' {
                if !line.is_empty() {
                    let mut l = log.lock().unwrap();
                    l.push(String::from_utf8_lossy(&line).into_owned());
                    if l.len() > 20_000 {
                        l.drain(1..5_000);
                    }
                }
                line.clear();
            } else {
                line.push(b);
            }
        }
    }
    if !line.is_empty() {
        log.lock().unwrap().push(String::from_utf8_lossy(&line).into_owned());
    }
}

/// The status of a failed request: 400 for one the server will not take, else 500.
fn status_of(e: &anyhow::Error) -> &'static str {
    if e.is::<Refused>() { "400 Bad Request" } else { "500 Internal Server Error" }
}

/// The status and reason of a request that is not taken, judged by its head alone: only this page may call. The Host must be
/// this server's own address (a page that made its own name point here is refused: DNS rebinding), an Origin its own page, and
/// every /api/ request must carry the token the page was served with.
fn refusal(target: &str, h: &HashMap<String, String>, port: u16, token: &str) -> Option<(&'static str, &'static str)> {
    let own = |v: &str, scheme: &str| ["127.0.0.1", "localhost"].iter().any(|n| v.eq_ignore_ascii_case(&format!("{scheme}{n}:{port}")));
    if !h.get("host").is_some_and(|v| own(v, "")) {
        return Some(("403 Forbidden", "wrong host"));
    }
    if h.get("origin").is_some_and(|o| !own(o, "http://")) {
        return Some(("403 Forbidden", "forbidden"));
    }
    if target.starts_with("/api/") && query(target).get("t").map(String::as_str) != Some(token) {
        return Some(("403 Forbidden", "no token"));
    }
    None
}

/// The most a request to a route may send: a file to stage, a loader to copy, what to add of a GTA V mod, or a mod's zip or file
/// (written to disk as it arrives, so its size costs no memory); the rest take no body.
fn body_cap(method: &str, target: &str) -> usize {
    match (method, target.split('?').next().unwrap_or("")) {
        ("POST", "/api/stage") => 1 << 30,
        ("POST", "/api/loader") => 1 << 24,
        ("POST", "/api/install" | "/api/gta5/file") => 1 << 34,
        ("POST", "/api/gta5/add") => 1 << 20,
        _ => 0,
    }
}

/// `rel` (a name a page or an agent gave, `/` or `\` between its parts) below the folder `base`, which is made if it is not
/// there: a relative path of plain parts (no root, drive, stream `:`, `.`, `..` or empty part), not out of `base` through a link.
pub(crate) fn under(base: &Path, rel: &str) -> Result<PathBuf> {
    ensure!(!rel.is_empty() && rel.split(['/', '\\']).all(|c| !matches!(c, "" | "." | "..") && !c.contains(':') && !aliased(c)), "{rel:?}: only a relative path of plain names is taken (no root, drive, :, . or .., no trailing dot or space, no device name)");
    std::fs::create_dir_all(base).with_context(|| format!("making {}", base.display()))?;
    let to = rel.split(['/', '\\']).fold(base.to_path_buf(), |p, c| p.join(c));
    // the deepest part that exists, links followed, must still be below `base`
    let mut near = to.as_path();
    while near.symlink_metadata().is_err() {
        near = near.parent().unwrap_or(base);
    }
    ensure!(near.canonicalize()?.starts_with(base.canonicalize()?), "{rel:?} leads out of {}", base.display());
    Ok(to)
}

/// The token of one run: 128 bits of the random keys the system gives `RandomState`.
fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    (0..2).map(|_| format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())).collect()
}

/// A texture is replaced by a PNG or DDS file and a sound by an Ogg file (a PCM sound by a WAV file): anything else dropped there would
/// fail only at the build, so it is refused when staged, by its first bytes. A PNG or DDS for a whole entry is refused too, unless the
/// entry is an image itself (`entry_is_image` is asked only then): it would make a texture dictionary a picture.
fn converted_form(as_: &str, body: &[u8], entry_is_image: impl FnOnce() -> Result<bool>) -> Result<()> {
    if as_.ends_with(".png") || as_.ends_with(".dds") {
        ensure!(body.starts_with(PNG) || body.starts_with(DDS), "a texture is replaced by a PNG or a DDS file, and this is neither");
    } else if as_.is_empty() && (body.starts_with(PNG) || body.starts_with(DDS)) {
        ensure!(entry_is_image()?, "a PNG or a DDS replaces one texture: drop it on that texture's picture in its texture dictionary, not on the entry");
    } else if as_.ends_with(".opus") {
        ensure!(body.starts_with(b"OggS"), "a sound is replaced by an Ogg Opus file, and this is not one");
    } else if as_.ends_with(".wav") {
        ensure!(body.starts_with(b"RIFF"), "a PCM sound is replaced by a WAV file, and this is not one");
    }
    Ok(())
}

/// What a pick of VODKA is refused with when nothing here can ask for its folder.
#[cfg(test)]
const GIVE_VODKA: &str = "give the folder VODKA is in (the one with vodka.exe)";

/// How the page is shown.
#[derive(Clone, Copy, PartialEq)]
pub enum Open {
    Window,
    Browser,
    /// Only served. `until_stdin_closes`: the program that started this one closes its standard input to end it.
    /// `asks`: that program asks the person which launcher they play with.
    No { until_stdin_closes: bool, asks: bool },
}

/// How long a server that is to end waits for a change of the mods. Then it stops the command that makes it.
const SERVER_WAITS: Duration = Duration::from_secs(15 * 60);

/// `first`: started by a double click, so a name list that is not there, or lacks the downloaded part, is made at once.
#[allow(clippy::too_many_arguments)]
pub fn run(ctx: &Ctx, game: &Path, exe: &Path, names: Option<PathBuf>, first: bool, work: Option<PathBuf>, mods_root: Option<PathBuf>, open: Open) -> Result<()> {
    let saved = Names::default_path().map(|p| p.with_file_name("gui-launcher.txt"));
    let launcher = Launcher::open(mods_root, mods::layer(), saved, &|k| std::env::var_os(k))?;
    let serves = matches!(open, Open::No { .. });
    let asks = !matches!(open, Open::No { asks: false, .. });
    if !asks && launcher.root.is_none() {
        // served for a program that does not ask, and no launcher's folder to name: said at start, as before there was a pick
        mods::default_root()?;
    }
    // not looked at without the flag: a program may start the server with its input closed
    let changes: Arc<OnceLock<Changes>> = Default::default();
    let ends = matches!(open, Open::No { until_stdin_closes: true, .. });
    if ends {
        let (input, changes) = (to_null(0)?, changes.clone());
        std::thread::spawn(move || {
            when_closed(input, &changes, SERVER_WAITS, || {
                remove_own_temp(&std::env::temp_dir(), std::process::id());
                std::process::exit(0);
            })
        });
    }
    eprintln!("reading the archives of {} ...", game.display());
    // a plugin this window runs can read the package itself: `"$VICERPF_BIN" cat "$VICERPF_GAME/<archive>/<entry>"`
    std::env::set_var("VICERPF_GAME", game);
    std::env::set_var("VICERPF_EXE", exe);
    if let Ok(me) = std::env::current_exe() {
        std::env::set_var("VICERPF_BIN", me);
    }
    // a vehicle's model comes with its wheels, which convert finds in the game folder
    let _ = convert::GAME.set(game.to_path_buf());
    let (mut tree, dict) = tree_and_names(ctx, game, exe)?;
    let stores = stores_in(game)?;
    add_stores(&mut tree, game, &stores)?;
    let work = match work {
        Some(w) => w,
        None => std::env::var_os("LOCALAPPDATA").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))).context("no data folder: give --work")?.join("vicerpf").join("gui-work"),
    };
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let token = new_token();
    let page = PAGE.replace("__TOKEN__", &token);
    let app = App { ctx, game: game.to_path_buf(), exe: exe.to_path_buf(), names, jobs: Default::default(), tree, work, launcher: std::sync::RwLock::new(launcher), asks, vodka_dialog: !serves || !asks, dict, cache: Mutex::new(Vec::new()), stores, store: Mutex::new(None), hashes: OnceLock::new(), port, token, page, install: Default::default(), righted: Default::default(), showing: Default::default(), fresh: OnceLock::new(), staging: Default::default(), adding: Default::default(), closing: Default::default(), credits: credits(), gta5: Default::default() };
    let _ = changes.set(app.changes());
    if first && (app.ctx.names.len() == 0 || app.list_path().is_some_and(|p| p.is_file() && Names::part(&p).is_some())) {
        // the window works without it, and says why there are no names
        if let Err(e) = app.start_job("names-build-quick", None, None) {
            eprintln!("warning: the name list was not started ({e:#})");
        }
    }
    let url = format!("http://127.0.0.1:{port}/");
    println!("vicerpf gui at {url} (staged changes in {})", app.work.display());
    if serves {
        // for a program that runs this as its backend (the native app): the token its calls carry
        println!("token {}", app.token);
        println!("Ctrl+C stops");
        if ends {
            // the program that read this may be gone before a change is through, and a print that fails would stop the change. Done
            // before the first request is answered
            std::io::stdout().flush()?;
            std::mem::forget((to_null(1)?, to_null(2)?));
        }
    }
    std::thread::scope(|scope| -> Result<()> {
        let app = &app;
        scope.spawn(move || {
            for s in listener.incoming().flatten() {
                scope.spawn(move || app.handle(s));
            }
        });
        match open {
            Open::Window => window(&url, app.changes()),
            Open::Browser => open_browser(&url),
            Open::No { .. } => loop {
                std::thread::park();
            },
        }
    })
}

/// Renames `part` over `to`. Windows does not rename over a read-only file, so `to` loses that mark first, and gets it back when it
/// stays after all (another program holds it open).
fn rename_over(part: &Path, to: &Path) -> std::io::Result<()> {
    let done = std::fs::rename(part, to);
    #[cfg(windows)]
    if done.is_err() {
        if let Some(locked) = std::fs::symlink_metadata(to).ok().filter(|m| m.is_file() && m.permissions().readonly()).map(|m| m.permissions()) {
            let mut open = locked.clone();
            open.set_readonly(false);
            std::fs::set_permissions(to, open)?;
            return std::fs::rename(part, to).inspect_err(|_| drop(std::fs::set_permissions(to, locked)));
        }
    }
    done
}

/// Writes the staged file `rel` of the work folder. This program may end at any moment, so the staged edit it replaces stays until the
/// new one is whole: written beside it, then renamed over it.
fn put_staged(work: &Path, rel: &str, body: &[u8]) -> Result<()> {
    let to = under(work, rel)?;
    std::fs::create_dir_all(to.parent().unwrap())?;
    let mut part = to.clone().into_os_string();
    part.push(modpack::PART);
    let part = PathBuf::from(part);
    // a link in the work folder is replaced, not written through to the file it names. The rename does the same
    let _ = std::fs::remove_file(&part);
    if let Err(e) = std::fs::write(&part, body).and_then(|_| rename_over(&part, &to)) {
        let _ = std::fs::remove_file(&part);
        return Err(e).with_context(|| format!("writing {}", to.display()));
    }
    Ok(())
}

/// Points this program's standard stream `n` (0 input, 1 output, 2 errors) at the null device. Gives what it was.
#[cfg(windows)]
fn to_null(n: u32) -> std::io::Result<std::fs::File> {
    use std::os::windows::io::{FromRawHandle, IntoRawHandle};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(which: u32) -> *mut std::ffi::c_void;
        fn SetStdHandle(which: u32, handle: *mut std::ffi::c_void) -> i32;
    }
    let null = std::fs::OpenOptions::new().read(true).write(true).open("NUL")?;
    let which = (-10 - n as i32) as u32; // STD_INPUT_HANDLE is -10, output -11, error -12
    unsafe {
        let was = GetStdHandle(which);
        if SetStdHandle(which, null.into_raw_handle()) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(std::fs::File::from_raw_handle(was))
    }
}

#[cfg(unix)]
fn to_null(n: u32) -> std::io::Result<std::fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    extern "C" {
        fn dup(fd: i32) -> i32;
        fn dup2(from: i32, to: i32) -> i32;
    }
    let null = std::fs::OpenOptions::new().read(true).write(true).open("/dev/null")?;
    unsafe {
        let was = dup(n as i32);
        if was < 0 || dup2(null.as_raw_fd(), n as i32) < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(std::fs::File::from_raw_fd(was))
    }
}

/// Reads `input` until it is closed: the program that started this one is done with it, or gone. Then `finish`, for no longer than
/// `limit`, and `end` while no other change can start. Closed before there is anything to serve, only `end`.
fn when_closed(mut input: impl Read, changes: &OnceLock<Changes>, limit: Duration, end: impl FnOnce()) {
    let _ = std::io::copy(&mut input, &mut std::io::sink());
    let since = Instant::now();
    let _held = changes.get().map(|c| finish(c, &|| since.elapsed() >= limit));
    end();
}

/// The window and taskbar icon, assets/icon-256.png (assets/src/icon.py makes it), as RGBA.
#[cfg(any(windows, target_os = "macos"))]
fn window_icon() -> Option<tao::window::Icon> {
    let mut d = png::Decoder::new(std::io::Cursor::new(&include_bytes!("../assets/icon-256.png")[..]));
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = d.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    tao::window::Icon::from_rgba(buf, info.width, info.height).ok()
}

/// What tells whether the installed mods are being changed, and keeps a new change from starting (`App`).
#[derive(Clone, Default)]
struct Changes {
    install: Arc<Mutex<()>>,
    adding: Arc<Mutex<()>>,
    staging: Arc<Mutex<()>>,
    jobs: Arc<Mutex<Vec<Arc<Job>>>>,
    closing: Arc<AtomicBool>,
}

/// Whether a command this program runs is changing the installed mods. It writes to this program as it goes, so it is not left alone.
fn changing(jobs: &[Arc<Job>]) -> bool {
    jobs.iter().any(|j| ["redeploy", "live"].contains(&j.kind.as_str()) && j.running())
}

/// Waits until nothing changes the installed mods and no staged file is being written, for this program to end.
/// Gives both locks: while they are kept, no other change starts. `mod live` puts the archives back without its edits when it is
/// stopped, which needs the mods folder: it is stopped only after an install is through. One that was started since is stopped too. Once `give_up` says so, the command that is
/// still changing them is cut off. An install that hangs keeps its lock then, and ends with this program. A GTA V mod that is being added is
/// waited for first, without the install lock, which it needs.
fn finish<'a>(c: &'a Changes, give_up: &dyn Fn() -> bool) -> (Option<std::sync::MutexGuard<'a, ()>>, std::sync::MutexGuard<'a, Vec<Arc<Job>>>) {
    use std::sync::TryLockError::{Poisoned, WouldBlock};
    c.closing.store(true, Ordering::SeqCst);
    // it changes no mods, and leaves the old list or none: the next start makes it
    let list_jobs = |list: &[Arc<Job>]| list.iter().filter(|j| names_job(&j.kind) && j.running()).for_each(|j| j.cut_off());
    let (mut held, mut added) = (None, false);
    loop {
        let adding = matches!(c.adding.try_lock(), Err(WouldBlock));
        // one more round after it: its answer is still on its way out
        let adds = std::mem::replace(&mut added, adding) || adding;
        if held.is_none() && !adding {
            held = match c.install.try_lock() {
                Ok(g) => Some(g),
                Err(Poisoned(e)) => Some(e.into_inner()),
                Err(WouldBlock) => None,
            };
        }
        let list = c.jobs.lock().unwrap_or_else(|e| e.into_inner());
        // not kept: a stage that comes later sees that this closes
        let staging = matches!(c.staging.try_lock(), Err(WouldBlock));
        if held.is_some() && !adds && !staging && !changing(&list) {
            list_jobs(&list);
            return (held, list);
        }
        let busy = list.iter().filter(|j| ["redeploy", "live"].contains(&j.kind.as_str()) && j.running());
        if give_up() {
            busy.for_each(|j| j.cut_off());
            list_jobs(&list);
            return (held, list);
        }
        if held.is_some() {
            busy.filter(|j| j.kind == "live").for_each(|j| j.stop());
        }
        drop(list);
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Removes what process `pid` left in the temporary folder `dir`: the zips the page sent, their unpacked copies and the window's
/// other files. The folders of another vicerpf that runs stay.
fn remove_own_temp(dir: &Path, pid: u32) {
    let own = |name: &str| {
        name == format!("vicerpf_mods.{pid}.dll")
            || ["install", "zip", "foreign", "check", "check-zip", "foreign-check", "original", "window", "gui-check", "gui-glb"].iter().any(|k| name.strip_prefix(&format!("vicerpf-{k}-{pid}")).is_some_and(|rest| rest.is_empty() || rest.starts_with('-')))
    };
    for again in [true, false] {
        let mut left = false;
        for f in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|f| own(&f.file_name().to_string_lossy())) {
            let folder = f.file_type().is_ok_and(|t| t.is_dir());
            left |= if folder { std::fs::remove_dir_all(f.path()) } else { std::fs::remove_file(f.path()) }.is_err();
        }
        if !left || !again {
            break;
        }
        // an upload that is still arriving, or a virus scanner, has a file open
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// The clicks on the window's X. The first one closes it when the change to the mods is through. That may hang, so one that comes
/// `limit` or more after it closes the window anyway.
#[cfg(any(windows, target_os = "macos", test))]
struct Closing {
    first: Option<Instant>,
    limit: Duration,
    told: bool,
}

#[cfg(any(windows, target_os = "macos", test))]
#[derive(Debug, PartialEq)]
enum Click {
    Finish,
    Wait,
    Stop,
}

#[cfg(any(windows, target_os = "macos", test))]
impl Closing {
    fn click(&mut self, now: Instant) -> Click {
        match self.first {
            None => {
                self.first = Some(now);
                Click::Finish
            }
            Some(t) if now.duration_since(t) >= self.limit => Click::Stop,
            Some(_) => Click::Wait,
        }
    }

    /// When the title is to say that another click stops the change: none before the first click, and once it says so.
    fn tells_at(&self) -> Option<Instant> {
        self.first.filter(|_| !self.told).map(|t| t + self.limit)
    }

    /// Whether the title is to say it now. True once.
    fn tells(&mut self, now: Instant) -> bool {
        let due = self.tells_at().is_some_and(|t| now >= t);
        self.told |= due;
        due
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn window(url: &str, changes: Changes) -> Result<()> {
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoop};
    let event_loop = EventLoop::new();
    let builder = tao::window::WindowBuilder::new().with_title("vicerpf").with_window_icon(window_icon()).with_inner_size(tao::dpi::LogicalSize::new(1400.0, 900.0));
    // on Windows the title bar's icon is the window icon, and the taskbar's is set apart
    #[cfg(windows)]
    let builder = tao::platform::windows::WindowBuilderExtWindows::with_taskbar_icon(builder, window_icon());
    let window = builder.build(&event_loop)?;
    // the page's links open in the person's own browser
    let link = |to: String, _| {
        if to.starts_with("https://") && to.bytes().all(|b| b.is_ascii_alphanumeric() || b"/:.-_#".contains(&b)) {
            show_in_browser(&to);
        }
        wry::NewWindowResponse::Deny
    };
    let view = wry::WebViewBuilder::new().with_url(url).with_new_window_req_handler(link).build(&window)?;
    // started with no arguments is the double click (main's desktop_folder): its console has shown the
    // reading of the archives and goes out of the way now. It is hidden, not freed, so what the program
    // prints still has somewhere to go. Windows Terminal (the default terminal of Windows 11) ignores
    // SW_HIDE for its window and only minimizes it (checked with Terminal 1.25), so both are asked for.
    #[cfg(windows)]
    if std::env::args_os().len() == 1 {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetConsoleWindow() -> *mut std::ffi::c_void;
        }
        #[link(name = "user32")]
        extern "system" {
            fn ShowWindow(window: *mut std::ffi::c_void, show: i32) -> i32;
        }
        unsafe {
            let console = GetConsoleWindow();
            ShowWindow(console, 6); // SW_MINIMIZE
            ShowWindow(console, 0); // SW_HIDE
        }
    }
    let mut closing = Closing { first: None, limit: Duration::from_secs(30), told: false };
    let stop = Arc::new(AtomicBool::new(false));
    event_loop.run(move |event, _, flow| {
        if closing.tells(Instant::now()) {
            window.set_title("vicerpf: still finishing the change to your mods. Close the window again to stop it");
        }
        *flow = closing.tells_at().map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
        let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event else { return };
        match closing.click(Instant::now()) {
            Click::Finish => {}
            Click::Wait => return,
            Click::Stop => return stop.store(true, Ordering::SeqCst),
        }
        *flow = closing.tells_at().map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
        // a change of the installed mods is finished first: stopped half way, it would leave them to the next command to put right.
        // An upload that is still arriving has changed nothing, and is dropped
        let free = !matches!(changes.install.try_lock(), Err(std::sync::TryLockError::WouldBlock));
        if !free || changing(&changes.jobs.lock().unwrap_or_else(|e| e.into_inner())) {
            window.set_title("vicerpf: finishing the change to your mods, then this window closes");
            let _ = view.evaluate_script("closing()");
        }
        let (changes, stop) = (changes.clone(), stop.clone());
        std::thread::spawn(move || {
            // kept to the end, so that no other change starts
            let _held = finish(&changes, &|| stop.load(Ordering::SeqCst));
            remove_own_temp(&std::env::temp_dir(), std::process::id());
            std::process::exit(0);
        });
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn window(url: &str, _: Changes) -> Result<()> {
    open_browser(url)
}

fn show_in_browser(url: &str) {
    let cmd = if cfg!(windows) { ("cmd", vec!["/C", "start", "", url]) } else if cfg!(target_os = "macos") { ("open", vec![url]) } else { ("xdg-open", vec![url]) };
    let _ = std::process::Command::new(cmd.0).args(cmd.1).status();
}

fn open_browser(url: &str) -> Result<()> {
    show_in_browser(url);
    println!("Ctrl+C stops");
    loop {
        std::thread::park();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With VICERPF_GAME_DIR: every pack of audio.rpf that holds a music stream (radio songs, score stems) shows a
    /// name or why it has none, and with a credits.tsv in the data folder, how many radio songs get artist and title.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_music_pack_has_a_name_or_a_reason() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        // the name list as the window loads it (VICERPF_NAMES, else the data folder's)
        ctx.names = Names::load(Names::default_path()).unwrap();
        let cr = credits();
        let (mut named, mut why, mut songs, mut credited) = (0, 0, 0, 0);
        for a in ctx.archives(&dir).unwrap().iter().filter(|a| a.label.starts_with("audio.rpf")) {
            for e in a.entries.iter().filter(|e| e.chunks.is_empty() && e.cipher.is_none() && e.stored >= 16) {
                let head = a.src.read_at(a.base + e.offset, 16).unwrap();
                if !head.starts_with(b"ADAT") {
                    continue;
                }
                let end = u32::from_le_bytes(head[12..16].try_into().unwrap()) as u64;
                if !awc::is_music(&a.src.read_at(a.base + e.offset, end.min(e.size) as usize).unwrap()).unwrap() {
                    continue;
                }
                let name = ctx.name(e);
                match unnamed(&name) {
                    Some(_) => why += 1,
                    None => {
                        assert!(!name.is_empty());
                        named += 1;
                    }
                }
                if a.label.contains("core.radiostation.") && unnamed(&name).is_none() {
                    songs += 1;
                    credited += cr.contains_key(name.trim_end_matches(".awc")) as usize;
                }
            }
        }
        println!("{} music packs: {named} named, {why} showing why they have no name; {songs} named radio packs, {credited} by credits.tsv", named + why);
        assert!(named > 0 && why > 0);
    }

    /// The language check: every built-in language has a name, says whether it is machine-made, and translates
    /// exactly the English texts (none left out, none stale), each with the same `{placeholders}`; every English
    /// text is one the native app shows; and a file in the user's folder adds a language.
    #[test]
    fn every_language_translates_every_text() {
        let holes = |s: &str| -> std::collections::BTreeSet<String> { s.split('{').skip(1).filter_map(|x| x.split_once('}')).map(|x| x.0.to_string()).collect() };
        let langs = languages(None);
        let en = langs["en"]["texts"].as_object().unwrap();
        // the native app (whose texts these are), the window's page, and the server for what it sends to be shown (why a pack has no name)
        let page = concat!(include_str!("../app/src/main.rs"), include_str!("../app/src/browse.rs"), include_str!("../app/src/map.rs"), include_str!("../app/src/sound.rs"), include_str!("../app/src/changes.rs"), include_str!("../app/src/names.rs"), include_str!("../app/src/player.rs"), include_str!("../app/src/search.rs"), include_str!("../app/src/tools.rs"), include_str!("../app/src/model.rs"), include_str!("../app/src/world.rs"), include_str!("../app/src/gta5.rs"), include_str!("gta5texts.rs"), include_str!("gui.rs"), include_str!("gui.html"));
        for k in en.keys().filter(|k| !k.contains('{') && *k != "machine-made") {
            let forms = [k.clone(), k.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"), k.replace('\'', "\\'"), k.replace('"', "\\\"")];
            assert!(forms.iter().any(|f| page.contains(f.as_str())), "the page does not show {k:?}");
        }
        assert!(langs.len() >= 11, "{} languages", langs.len());
        for (code, v) in &langs {
            let t = v["texts"].as_object().unwrap();
            assert!(v["name"].as_str().is_some_and(|n| !n.is_empty()) && v["machine"].is_boolean(), "{code}: name and machine");
            let missing: Vec<_> = en.keys().filter(|k| !t.contains_key(*k)).collect();
            let stale: Vec<_> = t.keys().filter(|k| !en.contains_key(*k)).collect();
            assert!(missing.is_empty() && stale.is_empty(), "{code}: missing {missing:?}, stale {stale:?}");
            for (k, x) in t {
                let x = x.as_str().unwrap_or("");
                assert!(!x.trim().is_empty() && holes(k) == holes(x), "{code}: {k:?} as {x:?}");
            }
            println!("{code}: {} texts{}", t.len(), if v["machine"] == true { ", machine-made" } else { "" });
        }
        let dir = std::env::temp_dir().join(format!("vicerpf-lang-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("xx.json"), r#"{"name": "Test", "machine": false, "texts": {"Tools": "Werkzeug"}}"#).unwrap();
        std::fs::write(dir.join("bad.json"), "not json").unwrap();
        let l = languages(Some(&dir));
        assert_eq!(l["xx"]["texts"]["Tools"], "Werkzeug");
        assert!(!l.contains_key("bad") && l.len() == langs.len() + 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The first 500 hits, in the order the tree is walked.
    #[test]
    fn a_search_gives_the_first_500_names_with_the_word_in_them() {
        let mut t = Tree { nodes: vec![Node::Dir(Default::default())], archives: Vec::new() };
        for i in 0..700 {
            t.add(&format!("a.rpf/Doors/door_{i:03}.zdr"), 0, i, 1);
        }
        t.add("b.rpf/x/Red_DOOR.ztd", STORE, 0, 1);
        t.add("b.rpf/x/\u{c9}t\u{e9}", 1, 1, 1);
        let paths = |q: &str| hits(&t, q).iter().map(|h| h["path"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(hits(&t, "red_d"), [json!({ "path": "/b.rpf/x/Red_DOOR.ztd", "dir": false, "store": true })]);
        assert_eq!(hits(&t, "DOORS"), [json!({ "path": "/a.rpf/Doors", "dir": true, "store": false })]);
        // the archive that comes last is gone into first, then a.rpf: its folder, then the files in their order
        let all = paths("door");
        assert_eq!((all.len(), &all[0][..], &all[1][..], &all[2][..], &all[499][..]), (500, "/b.rpf/x/Red_DOOR.ztd", "/a.rpf/Doors", "/a.rpf/Doors/door_000.zdr", "/a.rpf/Doors/door_497.zdr"));
        assert_eq!(paths("t\u{e9}"), ["/b.rpf/x/\u{c9}t\u{e9}"]);
        assert!(paths("nosuchname").is_empty());
    }

    /// A song title's forms are the ones the radio's entries are named by.
    #[test]
    fn a_title_gives_the_names_of_its_entry() {
        let has = |t: &str, k: &str| title_keys(t).contains(&k.to_string());
        assert!(has("good 4 u", "good_4_u") && has("Hold On, We're Going Home", "hold_on_were_going_home"));
        assert!(has("Tú Con Él", "tu_con_el") && has("Blow My Mind (CA7RIEL & Paco Amoroso Version)", "blow_my_mind"));
        assert!(has("Jack & Diane", "jack_and_diane") && has("Rock 'n' Roll Fantasy", "rock_n_roll_fantasy"));
    }

    /// A file staged for a texture must be a PNG or a DDS and one for a sound an Ogg file; a whole entry takes anything but an image.
    #[test]
    fn a_texture_takes_a_png_and_a_sound_an_ogg_file() {
        let no = || Ok(false);
        assert!(converted_form("/a.png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", no).is_ok());
        assert!(converted_form("/a.png", b"\xff\xd8\xff\xe0\0\x10JFIF", no).is_err());
        assert!(converted_form("/a.dds", b"DDS |\0\0\0", no).is_ok() && converted_form("/a.dds", b"this is text", no).is_err());
        assert!(converted_form(".opus", b"OggS\0\x02", no).is_ok());
        assert!(converted_form("/000_0badf00d.opus", b"RIFF\0\0\0\0WAVE", no).is_err());
        assert!(converted_form("", b"anything", no).is_ok());
        // a PNG or a DDS for a whole entry would make a texture dictionary a picture: refused, unless the entry is an image
        for image in [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], b"DDS |\0\0\0"] {
            let e = converted_form("", image, no).unwrap_err().to_string();
            assert!(e.contains("drop it on that texture's picture"), "{e}");
            assert!(converted_form("", image, || Ok(true)).is_ok());
        }
    }

    /// A job's arguments hold the server's paths and nothing else; an unknown kind and a diff without its
    /// other folder are refused; live stops on its input closing.
    #[test]
    fn a_name_list_that_is_not_there_is_named_only_to_the_job_that_builds_it() {
        let d = std::env::temp_dir().join(format!("vicerpf-gui-names-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (exe, n) = (Path::new("E"), d.join("names.txt"));
        let without: Vec<OsString> = vec!["--exe".into(), "E".into()];
        let mut with = without.clone();
        with.extend(["--names".into(), n.clone().into()]);
        let jobs = ["verify", "verify-deep", "diff", "search-build", "refs-build", "map-build", "mod-check", "redeploy", "live"];
        for k in jobs {
            assert_eq!(job_head(k, exe, Some(&n)), without, "{k}");
        }
        for k in ["names-build", "names-build-offline", "names-build-quick"] {
            assert_eq!(job_head(k, exe, Some(&n)), with, "{k}");
        }
        assert_eq!(job_head("verify", exe, None), without);
        std::fs::write(&n, "").unwrap();
        for k in jobs {
            assert_eq!(job_head(k, exe, Some(&n)), with, "{k}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_job_runs_only_what_the_server_puts_together() {
        let (g, w, m) = (Path::new("G"), Path::new("W"), Path::new("M"));
        let a = |k: &str, o: Option<&Path>| job_args(k, g, w, m, o).map(|v| v.iter().map(|s| s.to_string_lossy().into_owned()).collect::<Vec<_>>());
        assert_eq!(a("verify-deep", None).unwrap(), ["verify", "G", "--deep"]);
        assert_eq!(a("diff", Some(Path::new("Old"))).unwrap(), ["diff", "Old", "G"]);
        assert_eq!(a("names-build-quick", None).unwrap(), ["names", "build", "G", "--quick-first"]);
        assert_eq!(a("mod-check", None).unwrap(), ["mod", "check", "G", "W", "--mods", "M"]);
        let live = a("live", None).unwrap();
        assert_eq!(live[..4], ["mod", "live", "G", "W"]);
        assert!(live.contains(&Path::new("M").join("rpf").to_string_lossy().into_owned()) && live.last().unwrap() == "--stop-on-stdin-close");
        assert!(a("diff", None).is_err());
        for bad in ["", "rm", "verify; rm", "../verify"] {
            assert!(a(bad, None).is_err(), "{bad}");
        }
    }

    /// A job's output becomes lines at each line end or carriage return (a progress line rewriting itself).
    #[test]
    fn a_jobs_output_is_kept_line_by_line() {
        let log = Mutex::new(Vec::new());
        keep_lines(Box::new(&b"one\ntwo\r\nthree 10%\rthree 20%\rlast"[..]), &log);
        assert_eq!(*log.lock().unwrap(), ["one", "two", "three 10%", "three 20%", "last"]);
    }

    /// A mod's zip goes to disk as it arrives; one the disk does not take is read to its end, and a request that stops early fails.
    #[test]
    fn a_zip_is_written_as_it_arrives() {
        let dir = Gone(std::env::temp_dir().join(format!("vicerpf-spool-{}", std::process::id())));
        let sent = [7u8; 3000];
        let to = under(&dir.0, "a mod.zip").unwrap();
        let mut r = &sent[..];
        assert_eq!(std::fs::read(spool(&mut r, 2000, Ok(to.clone())).unwrap()).unwrap(), &sent[..2000]);
        assert_eq!(r.len(), 1000, "the next request's bytes stay");
        let mut r = &sent[..];
        // a folder of that name: the file cannot be made
        assert!(spool(&mut r, 2000, Ok(dir.0.clone())).unwrap_err().to_string().starts_with("writing "));
        assert_eq!(r.len(), 1000);
        assert_eq!(spool(&mut &sent[..], 3001, Ok(to)).unwrap_err().to_string(), "request cut short");
        for bad in ["../x.zip", "a/../../x.zip", "C:x.zip", "nul.zip", ""] {
            assert!(under(&dir.0, bad).is_err(), "{bad}");
        }
        let gone = dir.0.clone();
        drop(dir);
        assert!(!gone.exists());
    }

    /// /api/install over a socket: without the token it is refused with only its head sent, a body that stops early installs
    /// nothing, and a mod for another game version is a 409 that force=1 installs.
    #[test]
    fn a_zip_installs_over_the_socket() {
        let _one = mods::tests::one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = Gone(std::env::temp_dir().join(format!("vicerpf-socket-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        let game = mods::tests::game(&ctx, &dir.0);
        let root = dir.0.join("mods");
        let z = dir.0.join("old.zip");
        let man = serde_json::to_vec(&json!({ "name": "old", "build": "1.0.1.0", "files": ["a.rpf/hello.txt"] })).unwrap();
        mods::tests::a_zip(&z, &[("vicerpf-mod.json", &man), ("a.rpf/hello.txt", b"from old")]);
        let zip = std::fs::read(&z).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = App { ctx: &ctx, game, exe: PathBuf::new(), names: None, jobs: Default::default(), tree: Tree::from_archives(&ctx, Vec::new()), work: dir.0.join("work"), launcher: std::sync::RwLock::new(Launcher::open(Some(root.clone()), None, None, &|_| None).unwrap()), asks: true, vodka_dialog: true, dict: HashMap::new(), cache: Mutex::new(Vec::new()), stores: Vec::new(), store: Mutex::new(None), hashes: OnceLock::new(), port, token: "t0".into(), page: String::new(), install: Default::default(), righted: Default::default(), showing: Default::default(), fresh: OnceLock::new(), staging: Default::default(), adding: Default::default(), closing: Default::default(), credits: HashMap::new(), gta5: Default::default() };
        let hex = |p: &Path| p.to_str().unwrap().bytes().map(|b| format!("%{b:02X}")).collect::<String>();
        let (shown, other) = (format!("&root={}", hex(&root)), format!("&root={}", hex(&dir.0.join("other"))));
        // the answer to a request that declares the whole zip and sends `body`, and how `handle` ended. `ends`: nothing more is sent
        let ask = |name: &str, args: &str, body: &[u8], ends: bool| {
            let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
            c.set_read_timeout(Some(std::time::Duration::from_secs(30))).unwrap();
            let s = listener.accept().unwrap().0;
            std::thread::scope(|scope| {
                let served = scope.spawn(|| app.handle(s).map_err(|e| e.to_string()));
                write!(c, "POST /api/install?name={name}{args} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n\r\n", zip.len()).unwrap();
                c.write_all(body).unwrap();
                if ends {
                    c.shutdown(std::net::Shutdown::Write).unwrap();
                }
                // by its length, not to the end: a command another test starts can have a copy of the socket, which keeps it open
                let mut got = Vec::new();
                let whole = |got: &[u8]| {
                    let text = String::from_utf8_lossy(got);
                    let (head, body) = text.split_once("\r\n\r\n")?;
                    let len: usize = head.lines().find_map(|l| l.strip_prefix("Content-Length: "))?.parse().ok()?;
                    Some(body.len() >= len)
                };
                let read = loop {
                    let mut buf = [0u8; 4096];
                    match c.read(&mut buf) {
                        Ok(n) if n > 0 => got.extend(&buf[..n]),
                        end => break end.map(|_| ()),
                    }
                    if whole(&got) == Some(true) {
                        break Ok(());
                    }
                };
                // the server ends such a request by itself, while its body has not come and this side is still open
                let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
                while !ends && !served.is_finished() && std::time::Instant::now() < until {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                let by_itself = ends || served.is_finished();
                // closed whatever was read, so `handle` ends and a failure does not hang here
                let _ = c.shutdown(std::net::Shutdown::Both);
                drop(c);
                read.unwrap();
                assert!(by_itself, "waited for the body of a refused request");
                (String::from_utf8(got).unwrap(), served.join().unwrap())
            })
        };
        let left = |name: &str| {
            let own = format!("vicerpf-install-{}-", std::process::id());
            std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().any(|d| d.file_name().to_string_lossy().starts_with(&own) && d.path().join(name).exists())
        };
        // no token: answered and closed while the body has not come
        for args in ["", "&t=wrong"] {
            let (got, served) = ask("none.zip", args, b"", false);
            assert!(got.starts_with("HTTP/1.1 403 ") && got.contains("Connection: close\r\n"), "{got}");
            assert_eq!(served, Ok(()));
        }
        let (got, served) = ask("short.zip", "&force=1&t=t0", &zip[..zip.len() - 1], true);
        assert!(got.starts_with("HTTP/1.1 500 ") && got.ends_with("request cut short"), "{got}");
        assert_eq!(served, Ok(()));
        assert!(!root.join("vicerpf/packages").exists());
        // the page showed another launcher's folder, or none
        for args in [format!("&force=1&t=t0{other}"), "&force=1&t=t0".into()] {
            let (got, _) = ask("old.zip", &args, &zip, true);
            assert!(got.starts_with("HTTP/1.1 400 ") && got.contains("The launcher was changed"), "{got}");
            assert!(!root.exists() && !dir.0.join("other").exists());
        }
        let (got, served) = ask("old.zip", &format!("&t=t0{shown}"), &zip, true);
        let (head, body) = got.split_once("\r\n\r\n").unwrap();
        let v: Value = serde_json::from_str(body).unwrap();
        assert!(head.starts_with("HTTP/1.1 409 "), "{head}");
        assert_eq!((&v["want"], &v["have"], served), (&json!("1.0.1.0"), &json!("1.0.2.1"), Ok(())));
        assert!(mods::manifests(&root).unwrap().is_empty() && !root.join("vicerpf/packages").exists() && !root.join("rpf").exists());
        let (got, _) = ask("old.zip", &format!("&force=1&t=t0{shown}"), &zip, true);
        assert!(got.starts_with("HTTP/1.1 200 ") && got.contains(r#""installed":"old""#), "{got}");
        assert_eq!(std::fs::read(root.join("vicerpf/packages/old/a.rpf/hello.txt")).unwrap(), b"from old");
        assert!(!left("none.zip") && !left("short.zip") && !left("old.zip"));
    }

    /// A command that ends when its input is closed, as `mod live` does, in the place of a job of `kind`.
    fn waiting_job(id: usize, kind: &str) -> Arc<Job> {
        use std::process::{Command, Stdio};
        let mut cmd = if cfg!(windows) { Command::new("findstr") } else { Command::new("cat") };
        if cfg!(windows) {
            cmd.arg("x");
        }
        let child = cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        Arc::new(Job { id, kind: kind.into(), child: Mutex::new(child), log: Default::default(), since: Instant::now(), ended: Mutex::new(None), stopped: Default::default() })
    }

    /// Ends the commands of a test however it ends.
    struct Ends(Arc<Mutex<Vec<Arc<Job>>>>);
    impl Drop for Ends {
        fn drop(&mut self) {
            for j in self.0.lock().unwrap_or_else(|e| e.into_inner()).iter() {
                let mut c = j.child.lock().unwrap();
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    /// The log of a job says how it ended, so a failed one is not shown as finished.
    #[test]
    fn a_job_log_says_how_the_job_ended() {
        let job = waiting_job(0, "redeploy");
        assert_eq!((&job.log_from(0)["running"], &job.log_from(0)["ended"]), (&json!(true), &json!(null)));
        drop(std::mem::replace(&mut *job.child.lock().unwrap(), {
            let mut c = if cfg!(windows) { std::process::Command::new("cmd") } else { std::process::Command::new("sh") };
            c.args(if cfg!(windows) { ["/c", "exit 3"] } else { ["-c", "exit 3"] }).spawn().unwrap()
        }).stdin.take());   // the waiting command's input ends, so it does too
        job.child.lock().unwrap().wait().unwrap();
        let r = job.log_from(0);
        assert_eq!((&r["running"], &r["ended"]), (&json!(false), &json!("failed (exit 3)")));
    }

    /// The name list is made behind the window: one job of it at a time, the page gets its last line, an install does not wait for it,
    /// and the window that closes does not either. The list is not a change to the mods.
    #[test]
    fn a_window_that_closes_ends_its_name_list() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("names-close").unwrap();
        let mut app = window(&ctx, &dir, true, &|_| None);
        app.names = Some(dir.join("names.txt"));
        let _ends = Ends(app.jobs.clone());
        let (list, other) = (waiting_job(0, "names-build-quick"), waiting_job(1, "search-build"));
        list.log.lock().unwrap().extend(["vicerpf names build".into(), "step 2 of 5: the name lists".into()]);
        app.jobs.lock().unwrap().extend([list.clone(), other.clone()]);
        let s = get(&app, "/api/names");
        assert_eq!((&s["state"], &s["line"], &s["finishing"]), (&json!("building"), &json!("step 2 of 5"), &json!(false)));
        // its quick part is through: the page waits for nothing more, and says that the job is at the last names
        std::fs::write(dir.join("names.txt"), "m\n").unwrap();
        Names::set_part(&dir.join("names.txt"), Some(vicerpf_core::names::PART_QUICK)).unwrap();
        let s = get(&app, "/api/names");
        assert_eq!((&s["state"], &s["ready"], &s["part"], &s["line"], &s["finishing"]), (&json!("none"), &json!(true), &json!(null), &json!(null), &json!(true)));
        for kind in ["names-build", "names-build-offline", "names-build-quick"] {
            let r = post(&app, &format!("/api/job?kind={kind}"), None, b"");
            assert!(r.0.starts_with("400") && r.1.contains("running already"), "{kind}: {} {}", r.0, r.1);
        }
        assert!(app.install.try_lock().is_ok());
        let since = Instant::now();
        drop(finish(&app.changes(), &|| false));
        assert!(since.elapsed() < Duration::from_secs(20) && !list.running() && other.running());
        // ended in the rest it says nothing, in the quick part it does
        let s = get(&app, "/api/names");
        assert_eq!((&s["state"], &s["finishing"]), (&json!("none"), &json!(false)));
        Names::set_part(&dir.join("names.txt"), Some(vicerpf_core::names::PART_STOPPED)).unwrap();
        assert_eq!(get(&app, "/api/names")["state"], json!("failed"));
    }

    /// The window closes: an install is through before Live is told to stop, a Live started while it closes is stopped too, a
    /// Redeploy is waited for and not stopped, and no change starts after that.
    #[test]
    fn closing_waits_for_the_change_to_the_mods() {
        use std::sync::atomic::Ordering::SeqCst;
        let changes = Changes { jobs: Arc::new(Mutex::new(vec![waiting_job(0, "live"), waiting_job(1, "redeploy"), waiting_job(2, "index")])), ..Default::default() };
        let (install, jobs) = (changes.install.clone(), changes.jobs.clone());
        let _ends = Ends(jobs.clone());
        let job = |i: usize| jobs.lock().unwrap()[i].clone();
        let installing = install.lock().unwrap();
        let (say, done) = std::sync::mpsc::channel();
        let (let_go, held) = std::sync::mpsc::channel::<()>();
        let closing = std::thread::spawn({
            let changes = changes.clone();
            move || {
                let _held = finish(&changes, &|| false);
                say.send(()).unwrap();
                let _ = held.recv();
            }
        });
        let soon = |j: &Job| (0..200).any(|_| !j.running() || { std::thread::sleep(Duration::from_millis(50)); false });
        // while the install has the lock, Live is left alone
        assert!(done.recv_timeout(Duration::from_millis(500)).is_err());
        assert!(!job(0).stopped.load(SeqCst) && job(0).running(), "Live was stopped during the install");
        drop(installing);
        assert!(soon(&job(0)), "Live was not stopped after the install");
        // the closing is on its way now, held up by the Redeploy
        let late = waiting_job(3, "live");
        jobs.lock().unwrap().push(late.clone());
        assert!(soon(&late), "a Live started while closing was not stopped");
        assert!(done.recv_timeout(Duration::from_millis(300)).is_err(), "closed during a Redeploy");
        let redeploy = job(1);
        assert!(!redeploy.stopped.load(SeqCst) && redeploy.running());
        drop(redeploy.child.lock().unwrap().stdin.take());
        done.recv_timeout(Duration::from_secs(10)).expect("still waiting with nothing left to wait for");
        assert!(install.try_lock().is_err() && jobs.try_lock().is_err(), "another change could start");
        drop(let_go);
        closing.join().unwrap();
        assert!(job(2).running());
    }

    /// The server the native app started: once its input is closed it waits for the Redeploy that runs, and no longer than its limit.
    /// Then it stops it, and a Live too. An install that hangs does not keep it either. Input that stays open ends nothing.
    #[test]
    fn a_server_ends_after_its_input_is_closed() {
        let run = |c: &Changes, input: Box<dyn Read + Send>, limit: Duration| {
            let (say, done) = std::sync::mpsc::channel();
            let state = OnceLock::from(c.clone());
            std::thread::spawn(move || when_closed(input, &state, limit, || say.send(()).unwrap()));
            done
        };
        let (long, short) = (Duration::from_secs(600), Duration::from_millis(700));
        let busy = |kinds: &[&str]| Changes { jobs: Arc::new(Mutex::new(kinds.iter().enumerate().map(|(i, k)| waiting_job(i, k)).collect())), ..Default::default() };
        // nothing changes: at once, but only once the input is closed
        let idle = busy(&["index"]);
        let _ends = Ends(idle.jobs.clone());
        let (server, app) = (TcpListener::bind(("127.0.0.1", 0)).unwrap(), Mutex::new(None));
        *app.lock().unwrap() = Some(TcpStream::connect(server.local_addr().unwrap()).unwrap());
        let done = run(&idle, Box::new(server.accept().unwrap().0), long);
        assert!(done.recv_timeout(Duration::from_millis(400)).is_err() && !idle.closing.load(Ordering::SeqCst), "ended with its input open");
        drop(app.lock().unwrap().take());
        done.recv_timeout(Duration::from_secs(10)).expect("its input is closed");
        // a Redeploy is waited for
        let c = busy(&["redeploy"]);
        let _ends = Ends(c.jobs.clone());
        let done = run(&c, Box::new(std::io::empty()), long);
        assert!(done.recv_timeout(Duration::from_millis(500)).is_err(), "ended during a Redeploy");
        let job = c.jobs.lock().unwrap()[0].clone();
        assert!(job.running() && c.closing.load(Ordering::SeqCst));
        drop(job.child.lock().unwrap().stdin.take());
        done.recv_timeout(Duration::from_secs(10)).expect("the Redeploy is through");
        assert!(!job.stopped.load(Ordering::SeqCst));
        // but not for ever, and an install that hangs is not either
        let c = busy(&["redeploy", "live", "index"]);
        let _ends = Ends(c.jobs.clone());
        let hung = c.install.lock().unwrap();
        let list = c.jobs.lock().unwrap().clone();
        run(&c, Box::new(std::io::empty()), short).recv_timeout(Duration::from_secs(20)).expect("waits for ever on a hung command");
        assert_eq!(list.iter().map(|j| j.running()).collect::<Vec<_>>(), [false, false, true]);
        drop(hung);
    }

    /// The window's X: the first click waits for the change, the next ones do nothing until the limit, and then one stops it. The title
    /// says so once, when the limit is over.
    #[test]
    fn a_later_click_on_the_x_stops_a_hung_change() {
        let (t, limit) = (Instant::now(), Duration::from_secs(30));
        let at = |s: u64| t + Duration::from_secs(s);
        let mut c = Closing { first: None, limit, told: false };
        assert!(c.tells_at().is_none() && !c.tells(at(100)));
        assert_eq!(c.click(at(100)), Click::Finish);
        assert_eq!(c.tells_at(), Some(at(130)));
        assert_eq!((c.click(at(101)), c.click(at(129))), (Click::Wait, Click::Wait));
        assert!(!c.tells(at(129)) && c.tells(at(130)) && !c.tells(at(131)) && c.tells_at().is_none());
        assert_eq!((c.click(at(130)), c.click(at(200))), (Click::Stop, Click::Stop));
    }

    /// Once vicerpf is closing it takes no change, one that waited behind the last included. What only reads still answers.
    #[test]
    fn no_change_is_taken_while_it_closes() {
        let _one = mods::tests::one_temp();
        let (d, env) = crate::launcher::tests::world("gui-closing");
        let ctx = no_game();
        let app = window(&ctx, &d, false, &env);
        app.closing.store(true, Ordering::SeqCst);
        let ask = |head: &str| {
            let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let mut c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
            write!(c, "{head} HTTP/1.1\r\nHost: 127.0.0.1:0\r\nContent-Length: 0\r\n\r\n").unwrap();
            c.shutdown(std::net::Shutdown::Write).unwrap();
            app.handle(l.accept().unwrap().0).unwrap();
            let mut out = String::new();
            // Windows sometimes ends the connection with a reset once the whole answer is here, while other tests start programs
            let _ = c.read_to_string(&mut out);
            out
        };
        for what in ["install?name=m.zip&", "uninstall?name=m&", "job?kind=redeploy&", "loader?"] {
            let r = ask(&format!("POST /api/{what}t="));
            assert!(r.starts_with("HTTP/1.1 400 ") && r.contains("vicerpf is closing"), "{what}: {r}");
        }
        assert!(ask("GET /api/jobs?t=").starts_with("HTTP/1.1 200 "));
        // these were let in before it closed and waited for the install in front of them
        let late = ["uninstall?name=m", "order?name=m&to=1", "build?name=m", "loader?", "launcher?id=larp"].map(|what| (what, post(&app, &format!("/api/{what}"), None, b"MZ")));
        let through: Vec<_> = late.iter().filter(|(_, r)| r.0 != "400 Bad Request" || !r.1.contains("vicerpf is closing")).collect();
        assert!(through.is_empty(), "{through:?}");
        std::fs::remove_dir_all(d).unwrap();
    }

    /// A stage that is being written is through before vicerpf ends, and none starts after that. The wait has a limit too.
    #[test]
    fn closing_waits_for_a_staged_file() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("stage-closing").unwrap();
        let (app, paths) = window_on(&ctx, &dir, vec![("m", a_map(7))]);
        let stage = |v: u32| post(&app, &format!("/api/stage?p={}&as=", paths[0]), None, &a_map(v));
        assert_eq!(stage(8).0, "200 OK");
        let c = app.changes();
        let writing = app.staging.lock().unwrap();
        let (say, done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(finish(&c, &|| false));
            say.send(()).unwrap();
        });
        assert!(done.recv_timeout(Duration::from_millis(500)).is_err(), "closed during a stage");
        drop(finish(&app.changes(), &|| true));
        drop(writing);
        done.recv_timeout(Duration::from_secs(10)).expect("still waiting with no stage");
        let r = stage(9);
        assert!(r.0.starts_with("400") && r.1.contains("vicerpf is closing"), "{r:?}");
        assert_eq!(std::fs::read(app.work.join(&paths[0][1..])).unwrap(), a_map(8));
    }

    /// The page hears how its last add went: vicerpf stays one more round after it, for the answer to go out.
    #[test]
    fn closing_leaves_time_for_the_answer_of_an_add() {
        for _ in 0..3 {
            let c = Changes::default();
            let adding = c.adding.lock().unwrap();
            let closing = c.clone();
            let t = std::thread::spawn(move || {
                drop(finish(&closing, &|| false));
                Instant::now()
            });
            std::thread::sleep(Duration::from_millis(250));
            let through = Instant::now();
            drop(adding);
            let stayed = t.join().unwrap() - through;
            assert!(stayed >= Duration::from_millis(100), "{stayed:?}");
        }
    }

    #[test]
    fn a_read_only_staged_file_is_replaced() {
        let d = vicerpf_core::temp::folder("read-only").unwrap();
        let (w, f) = (&*d, d.join("x.rpf").join("a.xml"));
        let lock = || {
            let mut p = std::fs::metadata(&f).unwrap().permissions();
            p.set_readonly(true);
            std::fs::set_permissions(&f, p).unwrap();
        };
        put_staged(w, "x.rpf/a.xml", b"old").unwrap();
        lock();
        put_staged(w, "x.rpf/a.xml", b"new").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");

        // one that another program holds open stays as it was, still read-only
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            lock();
            let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&f).unwrap(); // FILE_SHARE_READ
            assert!(put_staged(w, "x.rpf/a.xml", b"third").is_err());
            assert!(std::fs::metadata(&f).unwrap().permissions().readonly());
            assert_eq!(std::fs::read(&f).unwrap(), b"new");
            assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1, "the part file is gone");
            drop(held);
            put_staged(w, "x.rpf/a.xml", b"third").unwrap();
            assert_eq!(std::fs::read(&f).unwrap(), b"third");
        }
    }

    /// Whenever vicerpf ends, a staged file is the old edit or the new one, whole.
    #[test]
    fn a_staged_edit_stays_until_the_new_one_is_written() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("stage-whole").unwrap();
        let (app, _) = window_on(&ctx, &dir, vec![]);
        let w = &app.work;
        let list = || app.staged().unwrap();
        let (old, new) = (vec![1u8; 1 << 20], vec![2u8; 1 << 20]);
        put_staged(w, "x.rpf/a.xml", &old).unwrap();
        let end = AtomicBool::new(false);
        let seen = std::thread::scope(|s| {
            let watch = s.spawn(|| {
                let mut bad = Vec::new();
                while !end.load(Ordering::SeqCst) && bad.is_empty() {
                    match std::fs::read(w.join("x.rpf/a.xml")) {
                        Ok(b) if b == old || b == new => {}
                        Ok(b) => bad.push(format!("{} bytes", b.len())),
                        Err(e) => bad.push(e.to_string()),
                    }
                    let l = list();
                    if l != json!(["x.rpf/a.xml"]) {
                        bad.push(l.to_string());
                    }
                }
                bad
            });
            let done: Vec<_> = (0..200).map(|i| put_staged(w, "x.rpf/a.xml", if i % 2 == 0 { &new } else { &old })).collect();
            end.store(true, Ordering::SeqCst);
            let bad = watch.join().unwrap();
            done.into_iter().for_each(|r| r.unwrap());
            bad
        });
        assert!(seen.is_empty(), "{seen:?}");
        // one that cannot be written leaves the file beside it, and nothing half done
        std::fs::remove_dir_all(w).unwrap();
        put_staged(w, "x.rpf/t/a.dds", b"dds").unwrap();
        std::fs::create_dir_all(w.join("x.rpf/t/a.png/in")).unwrap();
        assert!(put_staged(w, "x.rpf/t/a.png", b"png").is_err());
        assert_eq!(list(), json!(["x.rpf/t/a.dds"]));
        assert_eq!(std::fs::read_dir(w.join("x.rpf/t")).unwrap().count(), 2);
        std::fs::remove_dir_all(w.join("x.rpf/t/a.png")).unwrap();
        std::fs::remove_file(w.join("x.rpf/t/a.dds")).unwrap();
        put_staged(w, "x.rpf/t/a.png", b"png").unwrap();
        assert_eq!(list(), json!(["x.rpf/t/a.png"]));
        // what an exit left half written is not staged, and is no matter to the next stage
        let part = w.join(format!("x.rpf/t/a.png{}", modpack::PART));
        std::fs::write(&part, b"pn").unwrap();
        assert_eq!(list(), json!(["x.rpf/t/a.png"]));
        assert_eq!(modpack::mod_files(w, &mut Vec::new()).unwrap().len(), 1);
        put_staged(w, "x.rpf/t/a.png", b"png2").unwrap();
        assert!(!part.exists() && std::fs::read(w.join("x.rpf/t/a.png")).unwrap() == b"png2");
    }

    /// Whole files for the entries x.png and x.dds of one folder are two edits: both stay staged.
    #[test]
    fn two_whole_entries_with_one_stem_both_stay_staged() {
        let mut ctx = no_game();
        assert!(ctx.names.add("x.png") && ctx.names.add("x.dds"));
        let dir = vicerpf_core::temp::folder("one-stem").unwrap();
        let (app, paths) = window_on(&ctx, &dir, vec![("x.png", b"\x89PNG\r\n\x1a\nold".to_vec()), ("x.dds", b"DDS |old".to_vec())]);
        for (p, body) in [(0, &b"\x89PNG\r\n\x1a\nnew"[..]), (1, &b"DDS |new"[..]), (0, &b"\x89PNG\r\n\x1a\nnew2"[..])] {
            let r = post(&app, &format!("/api/stage?p={}&as=", paths[p]), None, body);
            assert_eq!(r.0, "200 OK", "{}", r.1);
        }
        assert_eq!(app.staged().unwrap(), json!(["x.rpf/x.dds", "x.rpf/x.png"]));
    }

    /// A texture has one staged picture: its PNG and its DDS replace each other, once the new one is written.
    #[test]
    fn a_textures_png_and_dds_replace_each_other() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("one-picture").unwrap();
        let (mut app, _) = window_on(&ctx, &dir, vec![]);
        ttpf::tests::store(&dir.join("s.ttpf"));
        app.stores = vec![dir.join("s.ttpf")];
        app.tree.add("s.ttpf", STORE, 0, 1);
        let t = app.texture("/s.ttpf", "0000000000000001").unwrap();
        let (png, dds) = (ttpf::tests::flat_png(64, [255, 0, 0, 255]), texture::dds(&t, &texture::levels(&t).unwrap()));
        let stage = |end: &str, body: &[u8]| post(&app, &format!("/api/stage?p=/s.ttpf&as=/0000000000000001{end}"), None, body);
        let file = |end: &str| format!("s.ttpf/0000000000000001{end}");
        for (new, body, old) in [(".png", &png, ".dds"), (".dds", &dds, ".png"), (".png", &png, ".dds")] {
            // one that cannot be written leaves the other form, and nothing half done
            let was = app.staged().unwrap();
            std::fs::create_dir_all(app.work.join(file(new)).join("in")).unwrap();
            assert_ne!(stage(new, body).0, "200 OK");
            assert_eq!(app.staged().unwrap(), was);
            assert_eq!(std::fs::read_dir(app.work.join("s.ttpf")).unwrap().count(), 1 + app.work.join(file(old)).exists() as usize);
            std::fs::remove_dir_all(app.work.join(file(new))).unwrap();
            let r = stage(new, body);
            assert_eq!(r.0, "200 OK", "{}", r.1);
            assert_eq!(app.staged().unwrap(), json!([file(new)]));
        }
    }

    /// A hash, or 8 and more of its digits, finds the store its texture is in, before the entries with it in their name;
    /// fewer digits, and what is no hash, look at names only.
    #[test]
    fn a_texture_hash_finds_its_store() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("texture-hash").unwrap();
        let (mut app, _) = window_on(&ctx, &dir, vec![]);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        ttpf::tests::store(&dir.join("data/s.ttpf"));
        std::fs::write(dir.join("broken.ttpf"), b"no store").unwrap();
        app.game = dir.to_path_buf();
        app.stores = vec![dir.join("broken.ttpf"), dir.join("data/s.ttpf")];
        let (game, stores) = (app.game.clone(), app.stores.clone());
        add_stores(&mut app.tree, &game, &stores).unwrap();
        let hashes: Vec<String> = ttpf::Store::open(&stores[1]).unwrap().textures.iter().map(|t| format!("{:016x}", t.hash)).collect();
        assert_eq!(hashes.len(), 2);
        for h in &hashes {
            let want = json!([{ "path": "/data/s.ttpf", "dir": false, "store": true, "texture": h }]);
            for q in [h.clone(), format!("0x{h}"), format!("0X{}", h.to_uppercase()), h[6..].to_string()] {
                assert_eq!(app.find(&q), want, "{q}");
            }
        }
        for q in ["0000001", "0x0000001", "ffffffffffffffff", "00000000000000001", "0000000g"] {
            assert_eq!(app.find(q), json!([]), "{q}");
        }
        assert_eq!(app.find("s.ttpf"), json!([{ "path": "/data/s.ttpf", "dir": false, "store": true }]));
        assert_eq!(app.info("/data/s.ttpf").unwrap()["textures"][0]["hash"], json!(hashes[0]));
    }

    /// Not a test of its own: the server that the next one starts as a program, in the folder VICERPF_TEST_SERVE.
    #[test]
    #[ignore = "started by a_server_outlives_the_program_that_started_it"]
    fn serve_for_a_test() {
        let Some(d) = std::env::var_os("VICERPF_TEST_SERVE").map(PathBuf::from) else { return };
        let ends = std::env::var_os("VICERPF_TEST_ENDS").is_some();
        // "asks" or "keeps": no mods folder is given, so the launcher's counts
        let launcher = std::env::var("VICERPF_TEST_LAUNCHER").ok();
        let mods = launcher.is_none().then(|| d.join("mods"));
        run(&crate::modpack::tests::ctx(), &d.join("game"), &d.join("game.exe"), None, false, Some(d.join("work")), mods, Open::No { until_stdin_closes: ends, asks: launcher.as_deref() == Some("asks") }).unwrap();
    }

    /// A real server program. The program that started it is gone, its output pipes too: a change still goes through, though it
    /// prints. It ends when its input is closed, without its own temporary files. Without the flag a closed input ends nothing.
    #[test]
    fn a_server_outlives_the_program_that_started_it() {
        use std::process::{Child, Command, Stdio};
        struct Stop(Child);
        impl Drop for Stop {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let ctx = crate::modpack::tests::ctx();
        let dir = Gone(std::env::temp_dir().join(format!("vicerpf-serve-test-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        let game = mods::tests::game(&ctx, &dir.0);
        let root = dir.0.join("mods");
        for m in ["m1", "m2"] {
            mods::install(&ctx, &game, &root, &mods::tests::a_mod(&dir.0, m, &[("a.rpf/hello.txt", m.as_bytes())]), false).unwrap();
        }
        // started, its address and token read, then its output closed
        let start = |ends: bool| {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            cmd.args(["--exact", "gui::tests::serve_for_a_test", "--ignored", "--nocapture"]).env("VICERPF_TEST_SERVE", &dir.0).env_remove("VICERPF_TEST_ENDS");
            if ends {
                cmd.env("VICERPF_TEST_ENDS", "1");
            }
            let mut s = Stop(cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap());
            let (mut port, mut token) = (0u16, String::new());
            for l in BufReader::new(s.0.stdout.take().unwrap()).lines().map_while(|l| l.ok()) {
                if let Some(i) = l.find("http://127.0.0.1:") {
                    port = l[i + 17..].split('/').next().unwrap().parse().unwrap();
                } else if let Some(t) = l.strip_prefix("token ") {
                    token = t.to_string();
                } else if l == "Ctrl+C stops" {
                    break;
                }
            }
            drop(s.0.stderr.take());
            // nothing to wait for: it answers a request only once it writes to these pipes no more
            assert!(port != 0 && !token.is_empty(), "the server did not start");
            (s, port, token)
        };
        let ask = |port: u16, head: String| {
            let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(c, "{head} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\n\r\n").unwrap();
            let _ = c.shutdown(std::net::Shutdown::Write);
            let mut out = String::new();
            let _ = c.read_to_string(&mut out);
            out
        };
        let (mut s, port, token) = start(true);
        let own = Gone(std::env::temp_dir().join(format!("vicerpf-zip-{}-0", s.0.id())));
        std::fs::create_dir_all(&own.0).unwrap();
        let r = ask(port, format!("POST /api/uninstall?name=m1&t={token}"));
        assert!(r.starts_with("HTTP/1.1 200 "), "a change failed after the output was closed: {r}");
        assert!(s.0.try_wait().unwrap().is_none(), "ended with its input open");
        drop(s.0.stdin.take());
        let ended = (0..200).find_map(|_| s.0.try_wait().unwrap().or_else(|| { std::thread::sleep(Duration::from_millis(50)); None }));
        assert!(ended.expect("still there with its input closed").success());
        assert!(!own.0.exists(), "its own temporary folder is left");
        let (mut s, port, token) = start(false);
        drop(s.0.stdin.take());
        std::thread::sleep(Duration::from_millis(700));
        assert!(s.0.try_wait().unwrap().is_none() && ask(port, format!("GET /api/jobs?t={token}")).starts_with("HTTP/1.1 200 "), "ended without the flag");
    }

    /// At its end the window removes its own temporary files, and none of another vicerpf's.
    #[test]
    fn only_its_own_temporary_files_are_removed() {
        let dir = Gone(std::env::temp_dir().join(format!("vicerpf-own-temp-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        let (own, other) = (["vicerpf-install-12-0", "vicerpf-check-12-5", "vicerpf-zip-12-3", "vicerpf-foreign-12-4", "vicerpf-gui-glb-12-ab", "vicerpf-install-12-0123456789abcdef", "vicerpf-check-zip-12-0123456789abcdef", "vicerpf-foreign-check-12-0123456789abcdef"], ["vicerpf-install-123-0", "vicerpf-check-123-0", "vicerpf-install-1-12", "vicerpf-zip-112-3", "vicerpf-check-zip-123-0123456789abcdef", "vicerpf-names-12", "other-12"]);
        for d in own.iter().chain(&other) {
            std::fs::create_dir_all(dir.0.join(d).join("a")).unwrap();
            std::fs::write(dir.0.join(d).join("a/f"), b"x").unwrap();
        }
        for f in ["vicerpf-gui-check-12-m.xml", "vicerpf_mods.12.dll", "vicerpf_mods.123.dll"] {
            std::fs::write(dir.0.join(f), b"x").unwrap();
        }
        remove_own_temp(&dir.0, 12);
        let mut left: Vec<String> = std::fs::read_dir(&dir.0).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        let mut want: Vec<&str> = other.into_iter().chain(["vicerpf_mods.123.dll"]).collect();
        want.sort();
        assert_eq!(left, want);
    }

    /// A zip that is not installed: another game version is a question (409, both versions), anything else its own reason (400),
    /// without the temporary folders it went through.
    #[test]
    fn a_zip_that_is_not_installed_says_why() {
        let wrong = |want: &str| not_installed(&anyhow::Error::new(mods::WrongBuild { name: "m1".into(), want: want.into(), have: "1.0.2.1".into() }).context("installing m1.zip"));
        let r = wrong("1.0.1.0");
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!((r.status, &v["want"], &v["have"]), ("409 Conflict", &json!("1.0.1.0"), &json!("1.0.2.1")));
        assert_eq!(v["error"], "m1 was made for game version 1.0.1.0, and this game is 1.0.2.1.");
        assert!(serde_json::from_slice::<Value>(&wrong("").body).unwrap()["error"].as_str().unwrap().contains("does not say which game version"));
        let tmp = |s: &str| std::env::temp_dir().join(s);
        let r = not_installed(&anyhow::anyhow!("no manifest").context(format!("installing {}", tmp("vicerpf-install-12-0").join("m1.zip").display())));
        assert_eq!((r.status, String::from_utf8(r.body).unwrap().as_str()), ("400 Bad Request", "installing m1.zip: no manifest"));
        assert_eq!(crate::no_temp(format!("{}: a package", tmp("vicerpf-zip-12").display())), "the mod: a package");
        // the mod folder made of another tool's package is not in the zip; a folder of that name in the zip is
        let made = tmp("vicerpf-foreign-12-1").join("mod");
        assert_eq!(crate::no_temp(format!("{}: not in an archive", made.join("a.rpf").join("x").display())), format!("{}: not in an archive", Path::new("a.rpf").join("x").display()));
        assert_eq!(crate::no_temp(format!("{}: no file", made.display())), "the mod: no file");
        assert_eq!(crate::no_temp(format!("{}", tmp("vicerpf-foreign-12-1").join("mod-patch0.json").display())), "mod-patch0.json");
        assert_eq!(crate::no_temp(format!("{}", tmp("vicerpf-zip-12-1").join("mod").join("x").display())), Path::new("mod").join("x").display().to_string());
        // a GTA V mod that `gta5 convert` has a copy of
        let copy = tmp("vicerpf-convert-12-1").join("in");
        assert_eq!(crate::no_temp(format!("reading {}", copy.join("car.zip").join("a.yft").display())), format!("reading {}", Path::new("car.zip").join("a.yft").display()));
        assert_eq!(crate::no_temp(format!("reading {}", copy.display())), "reading the mod");
        assert_eq!(crate::no_temp(tmp("vicerpf-convert-12-1").join("into").display().to_string()), "into");
        assert_eq!(crate::no_temp("conflict: a/b".into()), "conflict: a/b");
    }

    /// A file the server will not take is the caller's error (400), with its reason; a failure of its own is 500.
    #[test]
    fn a_refused_file_is_a_bad_request() {
        let e = anyhow::Error::new(Refused("the image is 10x10, and texture t takes 64x64".into()));
        assert_eq!((status_of(&e), e.to_string().as_str()), ("400 Bad Request", "the image is 10x10, and texture t takes 64x64"));
        assert_eq!(status_of(&anyhow::anyhow!("writing x: the disk is full")), "500 Internal Server Error");
    }

    /// The names the reviewer's scripts sent: nothing outside the folder is taken, and what is taken lands below it.
    #[test]
    fn a_name_stays_below_its_folder() {
        let base = std::env::temp_dir().join(format!("vicerpf-gui-under-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let outside = std::env::temp_dir().join(format!("vicerpf-gui-outside-{}.txt", std::process::id()));
        std::fs::write(&outside, "canary").unwrap();
        for hostile in [
            outside.to_str().unwrap(), // an absolute path (the unstage that deleted any file)
            "/etc/passwd",
            "C:\\Windows\\win.ini",
            "\\\\server\\share\\x",
            "..\\x.png",
            "/..\\x.png",
            "a/../../b",
            "a/./b",
            "a//b",
            ":ads.png", // an NTFS alternate stream
            "global_defaults.ztd:ads.png",
            "",
            ".",
            "CON", // names Windows aliases
            "textures.rpf/COM1",
            "nul.txt",
            "x.txt.",
            "x.txt ",
            ".. ",
            "...",
        ] {
            let e = under(&base, hostile).unwrap_err().to_string();
            assert!(e.contains("only a relative path"), "{hostile:?}: {e}");
        }
        assert!(outside.is_file());
        let ok = under(&base, "textures.rpf/textures/x.ztd/blank_white.png").unwrap();
        assert!(ok.starts_with(&base) && ok.ends_with("blank_white.png"));
        assert_eq!(under(&base, "a\\b").unwrap(), base.join("a").join("b"));
        // a link in the way must not lead out of the folder
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.parent().unwrap(), base.join("link")).unwrap();
            assert!(under(&base, "link/new.png").unwrap_err().to_string().contains("leads out"));
            std::os::unix::fs::symlink(outside.with_extension("gone"), base.join("dangling")).unwrap();
            assert!(under(&base, "dangling").is_err());
        }
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_file(&outside);
    }

    fn head(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    /// Two top-level names that are the same stop the whole script of the page, so nothing in the window works. No cargo test
    /// runs the script, so this one looks at the names (and CI has node parse it).
    #[test]
    fn no_name_of_the_pages_script_is_used_twice() {
        let script = PAGE.split_once("<script>").unwrap().1.split_once("</script>").unwrap().0;
        let mut seen = std::collections::BTreeSet::new();
        for l in script.lines() {
            // the top level is what starts at the first column
            let Some(rest) = ["async function ", "function ", "const ", "let ", "class "].iter().find_map(|k| l.strip_prefix(k)) else { continue };
            let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || "_$".contains(*c)).collect();
            assert!(name.is_empty() || seen.insert(name.clone()), "{name} is there twice");
        }
        assert!(seen.len() > 50, "{}", seen.len());
    }

    /// Who may call: this page (its Host, its Origin or none, the token), nobody else; refused before any body is read.
    #[test]
    fn only_this_page_with_its_token_may_call() {
        let (port, token) = (5555, "0123abcd");
        let call = |target: &str, h: &[(&str, &str)]| refusal(target, &head(h), port, token);
        let own = ("host", "127.0.0.1:5555");
        assert!(call("/api/ls?p=/&t=0123abcd", &[own]).is_none());
        assert!(call("/api/ls?p=/&i=1&t=0123abcd", &[own, ("origin", "http://127.0.0.1:5555")]).is_none());
        assert!(call("/api/ls?t=0123abcd", &[("host", "LocalHost:5555"), ("origin", "http://localhost:5555")]).is_none());
        // the page itself is served without a token (it is how the page gets one), to its own host only
        assert!(call("/", &[own]).is_none());
        assert!(call("/", &[("host", "attacker.example:5555")]).is_some());
        // no token, a wrong one, another port's origin, another host
        assert_eq!(call("/api/unstage?f=x", &[own]).unwrap().1, "no token");
        assert!(call("/api/ls?t=wrong", &[own]).is_some() && call("/api/ls?t=", &[own]).is_some() && call("/api/ls?token=0123abcd", &[own]).is_some());
        assert!(call("/api/ls?t=0123abcd", &[own, ("origin", "http://127.0.0.1:9999")]).is_some());
        assert!(call("/api/ls?t=0123abcd", &[own, ("origin", "null")]).is_some());
        assert!(call("/api/ls?t=0123abcd", &[own, ("origin", "https://evil.example")]).is_some());
        assert!(call("/api/ls?t=0123abcd", &[("host", "attacker.example")]).is_some());
        assert!(call("/api/ls?t=0123abcd", &[("host", "attacker.example:5555")]).is_some());
        assert!(call("/api/ls?t=0123abcd", &[("host", "127.0.0.1:9999")]).is_some());
        assert!(call("/api/ls?t=0123abcd", &[]).is_some());
    }

    /// A route takes only what it can use: a staged file or a loader, nothing for the rest.
    #[test]
    fn a_route_takes_only_what_it_can_use() {
        assert_eq!(body_cap("POST", "/api/stage?p=/x&as=&t=1"), 1 << 30);
        assert_eq!(body_cap("POST", "/api/loader?t=1"), 1 << 24);
        // a mod's zip goes to disk, not to memory
        assert_eq!(body_cap("POST", "/api/install?name=m.zip&t=1"), 1 << 34);
        for (m, t) in [("POST", "/api/unstage?f=x"), ("POST", "/api/build"), ("POST", "/api/uninstall?name=x"), ("GET", "/api/install"), ("GET", "/api/raw?p=/x"), ("GET", "/"), ("POST", "/api/stage/../loader")] {
            assert_eq!(body_cap(m, t), 0, "{m} {t}");
        }
    }

    /// A request's head is read a line at a time and a line is capped.
    #[test]
    fn a_head_line_is_capped() {
        let mut ok = std::io::Cursor::new(b"GET / HTTP/1.1\r\nHost: x\r\n".to_vec());
        assert_eq!(head_line(&mut ok, &mut String::new()).unwrap(), 16);
        let mut long = std::io::Cursor::new(vec![b'a'; 1 << 20]);
        assert!(head_line(&mut long, &mut String::new()).is_err());
        assert_eq!(long.position(), 16 << 10);
    }

    #[test]
    fn the_token_is_made_for_each_run() {
        let (a, b) = (new_token(), new_token());
        assert!(a.len() == 32 && a.bytes().all(|c| c.is_ascii_hexdigit()) && a != b, "{a} {b}");
    }

    const CHANGED: &str = "The launcher was changed, so nothing was done.";
    const NOT_PICKED: &str = "no launcher is picked yet";

    fn no_game() -> Ctx {
        Ctx { exe: vicerpf_core::exe::Exe::empty(), names: Default::default(), failed: Default::default(), json: false, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() }
    }

    /// A zip that `mod install` refuses is refused by the window's install too, also when the person says to install it anyway:
    /// the mods folder, the folders beside it and the temp folder stay as they were.
    #[test]
    fn a_refused_zip_leaves_nothing_behind() {
        use mods::tests::{a_zip, left_in_temp, lml, snapshot, Field};
        let f = Field::new("window-refuses");
        let mut app = window(&f.ctx, &f.dir, true, &|_| None);
        app.launcher = std::sync::RwLock::new(Launcher::open(Some(f.root.clone()), None, None, &|_| None).unwrap());
        let z = f.dir.join("sent.zip");
        let own = |files: Value| json!({ "name": "x", "build": "1.0.2.1", "files": files }).to_string();
        let send = |force: bool| {
            let zip = std::fs::read(&z).unwrap();
            app.install(&mut &zip[..], zip.len() as u64, f.root.to_str(), "sent.zip", force, false).unwrap()
        };
        let hello = ("a.rpf/hello.txt", &b"evil"[..]);
        for p in f.hostile() {
            let (manifest, entry, other) = (own(json!(["a.rpf/hello.txt", p])), own(json!(["a.rpf/hello.txt"])), lml("x", &p, "b.txt"));
            for files in [
                vec![("vicerpf-mod.json", manifest.as_bytes()), hello],
                vec![("vicerpf-mod.json", entry.as_bytes()), hello, (p.as_str(), b"evil")],
                vec![("install.xml", other.as_bytes()), ("b.txt", b"evil")],
            ] {
                a_zip(&z, &files);
                let before = snapshot(&f.dir);
                for force in [false, true] {
                    let r = send(force);
                    let said = String::from_utf8_lossy(&r.body);
                    let what = format!("{} with {p:?}, force {force}: {said}", files[0].0);
                    assert!(r.status.starts_with('4') && !said.is_empty(), "{} {what}", r.status);
                    let after = snapshot(&f.dir);
                    let changed: Vec<_> = after.iter().filter(|x| !before.contains(x)).map(|x| &x.0).collect();
                    assert!(changed.is_empty() && after.len() == before.len(), "{what}: {changed:?}");
                    assert_eq!(std::fs::read(f.dir.join("victim.txt")).unwrap(), b"untouched", "{what}");
                    assert_eq!(left_in_temp(), Vec::<String>::new(), "{what}");
                }
            }
        }
        // the same way in takes a mod with nothing wrong in it
        let good = own(json!(["a.rpf/hello.txt"]));
        a_zip(&z, &[("vicerpf-mod.json", good.as_bytes()), hello]);
        assert_eq!(send(false).status, "200 OK");
        assert_eq!(app.mods().unwrap()["mods"].as_array().unwrap().len(), 2);
    }

    /// A window with no game, its folders all in `d` and its launcher file too.
    pub(super) fn window<'a>(ctx: &'a Ctx, d: &Path, asks: bool, env: crate::launcher::Env) -> App<'a> {
        App {
            ctx,
            game: d.join("game"),
            exe: d.join("game.exe"),
            names: None,
            jobs: Default::default(),
            tree: Tree::from_archives(ctx, vec![]),
            work: d.join("work"),
            launcher: std::sync::RwLock::new(Launcher::open(None, None, Some(d.join("gui-launcher.txt")), env).unwrap()),
            asks,
            vodka_dialog: true,
            dict: HashMap::new(),
            cache: Default::default(),
            stores: Vec::new(),
            store: Default::default(),
            hashes: OnceLock::new(),
            port: 0,
            token: String::new(),
            page: String::new(),
            install: Default::default(), righted: Default::default(), showing: Default::default(), fresh: OnceLock::new(),
            staging: Default::default(),
            adding: Default::default(),
            closing: Default::default(),
            credits: HashMap::new(),
            gta5: Default::default(),
        }
    }

    /// POST `what` with the mods folder the page showed: the status and the reason it was refused with.
    pub(super) fn post(app: &App, what: &str, shown: Option<&Path>, body: &[u8]) -> (&'static str, String) {
        let root = shown.map(|r| "&root=".to_string() + &r.to_str().unwrap().bytes().map(|b| format!("%{b:02X}")).collect::<String>());
        match app.route("POST", &format!("{what}{}", root.unwrap_or_default()), body) {
            Ok(r) => (r.status, String::from_utf8_lossy(&r.body).into_owned()),
            Err(e) => (status_of(&e), format!("{e:#}")),
        }
    }

    pub(super) fn get(app: &App, what: &str) -> Value {
        serde_json::from_slice(&app.route("GET", what, b"").unwrap().body).unwrap()
    }

    fn put_mod(root: &Path) -> PathBuf {
        let f = root.join("vicerpf").join("mods.json");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, r#"{"mods":[{"name":"my-mod","version":"1.0","files":[]}]}"#).unwrap();
        f
    }

    /// A file that passes for the mod loader.
    pub(super) fn fake_loader() -> Vec<u8> {
        b"MZ".iter().copied().chain("vicerpf_mods".encode_utf16().flat_map(u16::to_le_bytes)).collect()
    }

    #[test]
    fn nothing_goes_into_a_mods_folder_nobody_picked() {
        let (d, env) = crate::launcher::tests::world("gui-nobody");
        let ctx = no_game();
        let app = window(&ctx, &d, true, &env);
        let root = d.join("victory").join("mods");
        assert_eq!(get(&app, "/api/mods")["root"], json!(root));
        let l = get(&app, "/api/launcher");
        assert_eq!((&l["chosen"], l["choices"].as_array().unwrap().len()), (&json!(false), 4));
        for what in ["/api/build?name=my-mod", "/api/loader?", "/api/job?kind=live", "/api/job?kind=redeploy"] {
            let (status, why) = post(&app, what, Some(&root), &fake_loader());
            assert!(status.starts_with("400") && why.contains(NOT_PICKED), "{what}: {status} {why}");
        }
        let no_download = app.put_loader(root.to_str(), b"", || panic!("downloaded for a folder nobody picked"));
        assert!(mods::loader_beside().is_some() || no_download.unwrap_err().to_string().contains(NOT_PICKED));
        assert!(!root.exists() && app.jobs.lock().unwrap().is_empty());
        // picked, the same request goes through, and the page is told so
        app.launcher.write().unwrap().pick(mods::Layer::Victory, None, &env).unwrap();
        assert_eq!(post(&app, "/api/loader?", Some(&root), &fake_loader()).0, "200 OK");
        assert!(root.join("vicerpf_mods.dll").is_file());
        let l = get(&app, "/api/launcher");
        assert_eq!((&l["chosen"], &l["id"], &l["root"]), (&json!(true), &json!("victory"), &json!(root)));
        std::fs::remove_dir_all(d).unwrap();
    }

    /// A window on one archive, `x.rpf` in `d`, with these files: the window and the files' paths.
    fn window_on<'a>(ctx: &'a Ctx, d: &Path, files: Vec<(&str, Vec<u8>)>) -> (App<'a>, Vec<String>) {
        use vicerpf_core::rpf::{Archive, COL_LOC, COL_NAME};
        let names: Vec<u64> = files.iter().map(|f| vicerpf_core::hash::name64(f.0)).collect();
        modpack::tests::archive(ctx, &d.join("x.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], files.into_iter().map(|(n, b)| (n, None, b)).collect());
        let mut a = Archive::open(&ctx.exe, &d.join("x.rpf")).unwrap();
        a.label = "x.rpf".into();
        let paths = names.iter().map(|n| format!("/x.rpf/{}", ctx.name(a.entries.iter().find(|e| e.name == *n).unwrap()))).collect();
        let mut app = window(ctx, d, false, &|_| None);
        app.tree = Tree::from_archives(ctx, vec![a]);
        (app, paths)
    }

    /// The window opens without names. Those of a list that is made later come into the open window, also twice, and what is staged
    /// stays with its entry. A game that changed meanwhile is refused: the entries would not be the ones shown.
    #[test]
    fn names_come_into_an_open_window() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("names-come").unwrap();
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        let (mut app, paths) = window_on(&ctx, &game, vec![("m", a_map(7)), ("n", a_map(8))]);
        let list = dir.join("names.txt");
        (app.game, app.work, app.names) = (game.clone(), dir.join("work"), Some(list.clone()));
        let state = |n: usize, state: &str, ready: bool, part: Option<&str>| assert_eq!(get(&app, "/api/names"), json!({ "n": n, "state": state, "line": null, "secs": null, "ready": ready, "part": part, "finishing": false }));
        let show = || post(&app, "/api/names/show?", None, b"");
        state(0, "none", false, None);
        let r = show();
        assert!(r.0.starts_with("400") && r.1.contains("no name list yet"), "{} {}", r.0, r.1);
        assert_eq!(post(&app, &format!("/api/stage?p={}&as=", paths[0]), None, &a_map(9)).0, "200 OK");
        assert_eq!(app.staged().unwrap(), json!([paths[0][1..]]));
        // the first names of a list that is still being made
        std::fs::write(&list, "m\n").unwrap();
        Names::set_part(&list, Some(vicerpf_core::names::PART_STOPPED)).unwrap();
        state(0, "none", true, Some(vicerpf_core::names::PART_STOPPED));
        assert_eq!(show().0, "200 OK");
        state(1, "ok", false, Some(vicerpf_core::names::PART_STOPPED));
        assert_eq!(app.staged().unwrap(), json!(["x.rpf/m"]));
        assert_eq!(*app.bytes("/x.rpf/m").unwrap(), a_map(7));
        assert_eq!(*app.bytes(&paths[1]).unwrap(), a_map(8));
        // the whole list
        std::fs::write(&list, "m\nn\n").unwrap();
        Names::set_part(&list, None).unwrap();
        state(1, "ok", true, None);
        assert_eq!(show().0, "200 OK");
        state(2, "ok", false, None);
        assert_eq!(*app.bytes("/x.rpf/n").unwrap(), a_map(8));
        let staged = post(&app, "/api/unstage?f=x.rpf/m", None, b"");
        assert_eq!((staged.0, app.staged().unwrap()), ("200 OK", json!([])), "{}", staged.1);
        // another game folder's archive in its place
        window_on(&ctx, &dir, vec![("m", a_map(7))]);
        std::fs::copy(dir.join("x.rpf"), game.join("y.rpf")).unwrap();
        let r = show();
        assert!(r.0.starts_with("400") && r.1.contains("open it again"), "{} {}", r.0, r.1);
        state(2, "ok", false, None);
    }

    const POSITION: (u32, &str) = (0x01166164, "position");

    /// A map file with one entity at 1, 2, 3 and a value beside it.
    fn a_map(value: u32) -> Vec<u8> {
        let entity: &[_] = &[(POSITION.0, 0, 50, 0, 0), (0xA023A02C, 12, 74, 0, 0), (0xBF74DFA7, 16, 33, 0, 0)];
        let top: &[_] = &[(0xCCAB9307, 0, 82, 1, 0), (0x100, 0, 7, 0, 0), (0x99, 0x10, 21, 0, 0)];
        let mut e: Vec<u8> = [1f32, 2.0, 3.0].iter().flat_map(|f| f.to_le_bytes()).collect();
        e.extend(0x1234u32.to_le_bytes());
        e.extend(600f32.to_le_bytes());
        let mut root = 2u64.to_le_bytes().to_vec();
        root.extend([1, 0, 1, 0, 0, 0, 0, 0]);
        root.extend(value.to_le_bytes());
        root.extend([0; 12]);
        crate::pso::tests::psin(&[(0xCE501483, e), (0xB3, 1u64.to_le_bytes().to_vec()), (0xC1, root)], &[(0xCE501483, 20, entity), (0xC1, 0x20, top)], 3)
    }

    /// With a changed whole file staged, an edit starts from that file: Build applies the edit to it, so an edit made of the
    /// game's file would undo the rest. Here an entity moved on the map.
    #[test]
    fn a_map_edit_keeps_what_a_staged_whole_file_changes() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("edit-whole").unwrap();
        let (mut app, paths) = window_on(&ctx, &dir, vec![("m", a_map(7))]);
        app.dict.insert(POSITION.0, POSITION.1.into());
        let m = &paths[0];
        let text = |p: &str| String::from_utf8(app.route("GET", &format!("/api/text?p={p}"), b"").unwrap().body).unwrap();
        let staged = |p: &str| std::fs::read_to_string(app.work.join(format!("{}.xml", &p[1..]))).unwrap();
        let ok = |what: String, body: &[u8]| assert_eq!(post(&app, &what, None, body).0, "200 OK", "{}", post(&app, &what, None, body).1);
        let game = text(m);
        assert!(game.contains(">7</_0x00000099>") && game.contains("<position>1, 2, 3</position>"), "{game}");

        ok(format!("/api/stage?p={m}&as="), &a_map(8));
        ok(format!("/api/entity?p={m}&x=1&y=2&z=3&a=1234&do=move&tx=4&ty=5&tz=6"), b"");
        let x = staged(m);
        assert!(x.contains("<position>4, 5, 6</position>") && x.contains(">8</_0x00000099>"), "{x}");
    }

    /// The same for a value changed in what the text editor shows.
    #[test]
    fn a_text_edit_keeps_what_a_staged_whole_file_changes() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("edit-text").unwrap();
        let rbf = crate::rbf::tests::sample(Some(1));
        let (app, paths) = window_on(&ctx, &dir, vec![("r", rbf.clone())]);
        let r = &paths[0];
        let text = |p: &str| String::from_utf8(app.route("GET", &format!("/api/text?p={p}"), b"").unwrap().body).unwrap();
        let staged = |p: &str| std::fs::read_to_string(app.work.join(format!("{}.xml", &p[1..]))).unwrap();
        let ok = |what: String, body: &[u8]| assert_eq!(post(&app, &what, None, body).0, "200 OK", "{}", post(&app, &what, None, body).1);
        let whole = crate::rbf::apply(&text(r).replace("float:-1.5", "float:-3.5")).unwrap();
        assert_ne!(whole, rbf);
        ok(format!("/api/stage?p={r}&as="), &whole);
        let shown = text(r);
        assert!(shown.contains("float:-3.5"), "{shown}");
        ok(format!("/api/stage?p={r}&as=.xml"), shown.replace("<Visible value=\"bool:false\"/>", "<Visible value=\"bool:true\"/>").as_bytes());
        let x = staged(r);
        assert!(x.contains("float:-3.5") && x.contains("<Visible value=\"bool:true\"/>"), "{x}");
        // with no whole file staged, the game's again
        std::fs::remove_file(app.work.join(&r[1..])).unwrap();
        assert!(text(r).contains("float:-1.5"));
    }

    /// An edited array of a staged whole file that is longer than the game's is checked against that file.
    #[test]
    fn an_edit_is_checked_against_the_staged_whole_file() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("edit-check").unwrap();
        let (mut app, paths) = window_on(&ctx, &dir, vec![("m", a_map(7))]);
        app.dict.insert(POSITION.0, POSITION.1.into());
        let m = &paths[0];
        let text = || String::from_utf8(app.route("GET", &format!("/api/text?p={m}"), b"").unwrap().body).unwrap();
        let two = map::edit(&text(), [1.0, 2.0, 3.0], 0x1234, map::Edit::Copy([4.0, 5.0, 6.0])).unwrap();
        let longer = crate::pso::apply(&a_map(7), 0, &two).unwrap();
        let (status, why) = post(&app, &format!("/api/stage?p={m}&as="), None, &longer);
        assert_eq!(status, "200 OK", "{why}");
        // both are the file's own now, so the second moves without being an added one
        let (status, why) = post(&app, &format!("/api/entity?p={m}&x=4&y=5&z=6&a=1234&do=move&tx=7&ty=8&tz=9"), None, b"");
        assert_eq!(status, "200 OK", "{why}");
        let xml = std::fs::read_to_string(app.work.join(format!("{}.xml", &m[1..]))).unwrap();
        let built = crate::pso::apply(&longer, 0, &xml).unwrap();
        let x = crate::pso::to_xml(&built, 0, &crate::psin::Dict(&|h| app.dict.get(&h).cloned())).unwrap().unwrap();
        assert!(x.contains("<position>1, 2, 3</position>") && x.contains("<position>7, 8, 9</position>") && !x.contains("4, 5, 6"), "{x}");
        // the second can go too, which the game's file has no second one for
        let (status, why) = post(&app, &format!("/api/entity?p={m}&x=7&y=8&z=9&a=1234&do=delete"), None, b"");
        assert_eq!(status, "200 OK", "{why}");
        let xml = std::fs::read_to_string(app.work.join(format!("{}.xml", &m[1..]))).unwrap();
        let built = crate::pso::apply(&longer, 0, &xml).unwrap();
        let x = crate::pso::to_xml(&built, 0, &crate::psin::Dict(&|h| app.dict.get(&h).cloned())).unwrap().unwrap();
        assert!(x.contains("<position>1, 2, 3</position>") && !x.contains("7, 8, 9") && !x.contains("4, 5, 6"), "{x}");
    }

    /// A build puts an edit into the whole file staged for its entry, so the one that came first would undo the other.
    #[test]
    fn a_whole_file_and_an_older_edit_do_not_undo_each_other() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("edit-first").unwrap();
        let table = texttable::tests::table();
        let (mut app, paths) = window_on(&ctx, &dir, vec![("m", a_map(7)), ("lang", table.clone()), ("free", a_map(7))]);
        app.dict.insert(POSITION.0, POSITION.1.into());
        let (m, lang) = (&paths[0], &paths[1]);
        let stage = |p: &str, as_: &str, body: &[u8]| post(&app, &format!("/api/stage?p={p}&as={as_}"), None, body);
        let ok = |r: (&str, String)| assert_eq!(r.0, "200 OK", "{}", r.1);
        let no = |r: (&str, String), why: &str| assert!(r.0.starts_with("400") && r.1.starts_with(why) && r.1.contains("under Changes"), "{} {}", r.0, r.1);
        let moved = |to: &str| post(&app, &format!("/api/entity?p={m}&x=1&y=2&z=3&a=1234&do=move&{to}"), None, b"");
        let at = |rel: String| app.work.join(rel);
        let xml = at(format!("{}.xml", &m[1..]));

        // the edit first
        ok(moved("tx=4&ty=5&tz=6"));
        let mine = std::fs::read(&xml).unwrap();
        no(stage(m, "", &a_map(8)), "This entry has a staged edit");
        assert!(!at(m[1..].into()).exists() && std::fs::read(&xml).unwrap() == mine);
        // in other letters, and by its name (this window has no names, so it shows the hash)
        for other in [format!("{}.XML", m[1..].to_uppercase()), "x.rpf/m.xml".to_string()] {
            std::fs::remove_dir_all(&app.work).unwrap();
            std::fs::create_dir_all(at(other.clone()).parent().unwrap()).unwrap();
            std::fs::write(at(other.clone()), &mine).unwrap();
            no(stage(m, "", &a_map(8)), "This entry has a staged edit");
        }
        std::fs::remove_dir_all(&app.work).unwrap();

        // a whole file, an edit of it, then a newer whole file
        ok(stage(m, "", &a_map(8)));
        ok(stage(m, "", &a_map(8)));
        ok(moved("tx=4&ty=5&tz=6"));
        no(stage(m, "", &a_map(9)), "This entry has a staged edit");
        assert_eq!(std::fs::read(at(m[1..].into())).unwrap(), a_map(8));
        // an edit of another entry is no reason
        ok(stage(&paths[2], "", &a_map(9)));

        // the edit holds every value of the whole file, so that file stays as long as the edit does
        let unstage = |f: &str| post(&app, &format!("/api/unstage?f={f}"), None, b"");
        let r = unstage(&m[1..]);
        assert!(r.0.starts_with("400") && r.1.contains("Remove that edit first"), "{} {}", r.0, r.1);
        assert_eq!(std::fs::read(at(m[1..].into())).unwrap(), a_map(8));
        ok(unstage(&paths[2][1..]));
        ok(unstage(&format!("{}.xml", &m[1..])));
        ok(unstage(&m[1..]));
        assert_eq!(app.staged().unwrap(), json!([]));

        // a text table: the window sends every label of the game's
        let whole = texttable::apply(&table, &[(0x7C40_7083, "Whole".into())]).unwrap();
        let mut page: serde_json::Map<String, Value> = serde_json::from_slice(&app.route("GET", &format!("/api/text?p={lang}"), b"").unwrap().body).unwrap();
        page.insert("0x00002222".into(), json!("Mine"));
        let page = serde_json::to_vec(&page).unwrap();
        ok(stage(lang, "", &whole));
        no(stage(lang, ".json", &page), "This entry has a whole file staged");
        std::fs::remove_file(at(lang[1..].into())).unwrap();
        ok(stage(lang, ".json", &page));
        ok(stage(lang, ".json", &page));
        no(stage(lang, "", &whole), "This entry has a staged edit");
    }

    /// An entry shown by its hash whose file was put into the work folder by its name, and the other way round, is the same entry.
    #[test]
    fn a_name_and_a_hash_are_the_same_entry() {
        let mut ctx = no_game();
        let dir = vicerpf_core::temp::folder("by-name").unwrap();
        let hash = |n: &str| format!("x.rpf/{:016x}", vicerpf_core::hash::name64(n));
        for (named, two) in [(false, true), (false, false), (true, true), (true, false)] {
            if named && two {
                assert!(ctx.names.add("m") && ctx.names.add("m.xml"));
            }
            // `m.xml` can be an entry of its own beside `m`
            let mut files = vec![("m", a_map(7)), ("m.xml", a_map(7))];
            files.truncate(1 + two as usize);
            let (mut app, paths) = window_on(&ctx, &dir, files);
            app.dict.insert(POSITION.0, POSITION.1.into());
            app.tree.add("textures", STORE, 0, 1);
            let other = |n: &str| if named { hash(n) } else { format!("x.rpf/{n}") };
            assert_eq!(paths[0], format!("/{}", if named { "x.rpf/m".into() } else { hash("m") }));
            let stage = |p: &str, as_: &str, body: &[u8]| post(&app, &format!("/api/stage?p={p}&as={as_}"), None, body);
            let unstage = |f: &str| post(&app, &format!("/api/unstage?f={f}"), None, b"");
            let put = |f: &str, body: &[u8]| {
                let _ = std::fs::remove_dir_all(&app.work);
                std::fs::create_dir_all(app.work.join("x.rpf")).unwrap();
                std::fs::write(app.work.join(f), body).unwrap();
            };
            // a whole file for `m.xml` is no XML edit of `m`
            if two {
                put(&other("m.xml"), &a_map(8));
                let r = stage(&paths[0], "", &a_map(9));
                assert_eq!(r.0, "200 OK", "named {named}: {}", r.1);
                assert!(app.is_staged(&paths[1], "").unwrap());
                continue;
            }

            // a whole file for `m`: an edit starts from it, and it stays as long as the edit does
            put(&other("m"), &a_map(8));
            assert_eq!(app.base(&paths[0]).unwrap().0.as_slice(), a_map(8), "named {named}");
            let r = post(&app, &format!("/api/entity?p={}&x=1&y=2&z=3&a=1234&do=move&tx=4&ty=5&tz=6", paths[0]), None, b"");
            assert_eq!(r.0, "200 OK", "{}", r.1);
            let r = unstage(&other("m"));
            assert!(r.0.starts_with("400") && r.1.contains("Remove that edit first"), "named {named}: {} {}", r.0, r.1);
            assert_eq!(unstage(&format!("{}.xml", &paths[0][1..])).0, "200 OK");
            assert_eq!(unstage(&other("m")).0, "200 OK");
            assert_eq!(app.staged().unwrap(), json!([]));

            // a texture store that was put there by hand is no entry of an archive
            put("textures", b"x");
            assert_eq!(unstage("textures").0, "200 OK");
        }
    }

    /// A file staged under the entry's other name is listed, read, edited and removed by the shown name, so that an open editor
    /// finds it, and a second edit goes into it instead of beside it.
    #[test]
    fn a_file_staged_by_the_other_name_is_found_by_the_shown_one() {
        let mut ctx = no_game();
        let dir = vicerpf_core::temp::folder("other-name").unwrap();
        let hash = |n: &str| format!("x.rpf/{:016x}", vicerpf_core::hash::name64(n));
        for named in [false, true] {
            if named {
                assert!(ctx.names.add("m"));
            }
            let (mut app, paths) = window_on(&ctx, &dir, vec![("m", a_map(7))]);
            app.dict.insert(POSITION.0, POSITION.1.into());
            let (shown, other) = (&paths[0][1..], if named { hash("m") } else { "x.rpf/m".into() });
            let on_disk = || crate::modpack::files(&app.work).unwrap().into_iter().map(|f| f.0).collect::<Vec<_>>();
            let get = |f: &str| app.route("GET", &format!("/api/staged-file?f={f}"), b"").map(|r| String::from_utf8(r.body).unwrap()).map_err(|e| format!("{e:#}"));
            let put = |f: &str, body: &[u8]| {
                let _ = std::fs::remove_dir_all(&app.work);
                let f = app.work.join(f);
                std::fs::create_dir_all(f.parent().unwrap()).unwrap();
                std::fs::write(f, body).unwrap();
            };
            let xml = String::from_utf8(app.text(&paths[0]).unwrap().body).unwrap().replace(">7<", ">8<");
            put(&format!("{other}.xml"), xml.as_bytes());
            assert_eq!(app.staged().unwrap(), json!([format!("{shown}.xml")]), "named {named}");
            assert_eq!(get(&format!("{shown}.xml")).unwrap(), xml);
            // an entity edit goes on with it: the 8 stays, and there is still one file
            let r = post(&app, &format!("/api/entity?p={}&x=1&y=2&z=3&a=1234&do=move&tx=4&ty=5&tz=6", paths[0]), None, b"");
            assert_eq!((r.0, r.1), ("200 OK", json!([format!("{shown}.xml")]).to_string()));
            assert_eq!(on_disk(), [format!("{other}.xml")]);
            let moved = get(&format!("{shown}.xml")).unwrap();
            assert!(moved.contains("<position>4, 5, 6</position>") && moved.contains(">8<"), "{moved}");
            let r = post(&app, &format!("/api/unstage?f={shown}.xml"), None, b"");
            assert_eq!((r.0, r.1.as_str()), ("200 OK", "[]"));
            assert!(on_disk().is_empty());
            // both are there: each keeps a name of its own
            put(&format!("{other}.xml"), b"a");
            std::fs::write(app.work.join(format!("{shown}.xml")), b"b").unwrap();
            let mut both = [format!("{other}.xml"), format!("{shown}.xml")];
            both.sort();
            assert_eq!(app.staged().unwrap(), json!(both));
            // a part of it, and a file for no entry
            put(&format!("{other}/a.png"), b"x");
            assert_eq!(app.staged().unwrap(), json!([format!("{shown}/a.png")]));
            put("x.rpf/none.xml", b"x");
            assert_eq!(app.staged().unwrap(), json!(["x.rpf/none.xml"]));
        }
    }

    /// A staged file that comes or goes while another one is checked: what the check saw is looked at again before it is put in.
    #[test]
    fn a_check_does_not_miss_a_change_made_during_it() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("stage-race").unwrap();
        let (mut app, paths) = window_on(&ctx, &dir, vec![("m", a_map(7))]);
        app.dict.insert(POSITION.0, POSITION.1.into());
        let (app, p) = (&app, &paths[0]);
        let file = app.work.join(&p[1..]);
        // `body` is staged as `as_`, and `change` is made after its check
        let during = |as_: &str, body: &[u8], change: &dyn Fn()| {
            std::thread::scope(|s| {
                let held = app.staging.lock().unwrap();
                let (tell, checked) = std::sync::mpsc::channel();
                let t = s.spawn(move || {
                    CHECKED.set(Some(tell));
                    post(app, &format!("/api/stage?p={p}&as={as_}"), None, body)
                });
                checked.recv_timeout(Duration::from_secs(60)).expect("the check was not made");
                change();
                drop(held);
                t.join().unwrap()
            })
        };
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, a_map(8)).unwrap();
        let xml = app.text(p).unwrap().body;
        let r = during(".xml", &xml, &|| std::fs::remove_file(&file).unwrap());
        assert!(r.0.starts_with("400") && r.1.contains("changed"), "{} {}", r.0, r.1);
        assert_eq!(app.staged().unwrap(), json!([]));
        // an edit that comes while a whole file is checked
        let r = during("", &a_map(9), &|| std::fs::write(app.work.join(format!("{}.xml", &p[1..])), &xml).unwrap());
        assert!(r.0.starts_with("400") && r.1.contains("staged edit"), "{} {}", r.0, r.1);
        // nothing came between
        std::fs::remove_dir_all(&app.work).unwrap();
        assert_eq!(during("", &a_map(9), &|| ()).0, "200 OK");
    }

    /// Every kind of sound is saved as its own kind of file; another codec is an error and not a broken file.
    #[test]
    fn a_sound_is_saved_as_what_it_is() {
        use crate::awc::tests::{pack, pcm16, response};
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("sound-kinds").unwrap();
        let mut raw = vec![7u8; 4096];
        raw[0] = 5 << 2;
        raw[2048] = 3 << 2 | 1;
        let d = pack(&[(0, 4, 44100, pcm16(&[1; 4])), (2, 2500, 48000, response(&[0.0; 2500])), (5, 8 * 512, 32000, raw), (9, 4, 32000, vec![0; 16])]);
        let (app, paths) = window_on(&ctx, &dir, vec![("kinds", d.clone())]);
        let s = awc::streams(&d).unwrap();
        for (i, kind, ext) in [(0, "audio/wav", "wav"), (1, "audio/wav", "wav"), (2, "application/octet-stream", "xma")] {
            let r = app.audio(&paths[0], i).unwrap();
            assert_eq!((r.kind, r.name.unwrap()), (kind, format!("{i:03}_{:08x}.{ext}", s[i].hash)));
            assert!(r.body.starts_with(b"RIFF"), "sound {i}");
            assert!(i == 0 || r.body == awc::kept(&s[i]).unwrap().1, "sound {i}");
        }
        let e = app.audio(&paths[0], 3).map(|_| ()).unwrap_err();
        assert!(e.to_string().contains("codec 0x09"), "{e:#}");
    }

    /// The same for sounds and pictures: a build puts a staged sound into the whole file, and files for parts of an entry are
    /// in a folder where the whole file goes.
    #[test]
    fn a_whole_file_and_its_sounds_or_pictures_do_not_mix() {
        use crate::awc::tests::{pack, pcm16};
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("part-first").unwrap();
        let one = |v: i16| pack(&[(0, 4, 44100, pcm16(&[v; 4]))]);
        let two = |v: i16| pack(&[(0, 4, 44100, pcm16(&[v; 4])), (0, 2, 44100, pcm16(&[v; 2]))]);
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0data\x06\0\0\0".to_vec();
        wav.extend(pcm16(&[7, 8, 9]));
        let (app, paths) = window_on(&ctx, &dir, vec![("one", one(1)), ("two", two(1)), ("m", a_map(7))]);
        let stage = |p: &str, as_: &str, body: &[u8]| post(&app, &format!("/api/stage?p={p}&as={as_}"), None, body);
        let ok = |r: (&str, String)| assert_eq!(r.0, "200 OK", "{}", r.1);
        let no = |r: (&str, String), why: &str| assert!(r.0.starts_with("400") && r.1.starts_with(why) && r.1.contains("under Changes"), "{} {}", r.0, r.1);
        let put = |rel: &str, body: &[u8]| {
            let _ = std::fs::remove_dir_all(&app.work);
            let f = app.work.join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, body).unwrap();
        };
        let (edit, whole) = ("This entry has a staged edit", "This entry has a whole file staged");

        // one sound: its file is beside the whole one
        ok(stage(&paths[0], ".wav", &wav));
        ok(stage(&paths[0], ".wav", &wav));
        no(stage(&paths[0], "", &one(5)), edit);
        put(&format!("{}.OPUS", &paths[0][1..]), b"any");
        no(stage(&paths[0], "", &one(5)), edit);

        // the other way round it is taken: a build puts the sound into the whole file
        std::fs::remove_dir_all(&app.work).unwrap();
        ok(stage(&paths[0], "", &one(5)));
        ok(stage(&paths[0], ".wav", &wav));
        assert_eq!(app.staged().unwrap().as_array().unwrap().len(), 2);

        // one of two sounds
        std::fs::remove_dir_all(&app.work).unwrap();
        let (a, b) = ("/000_00001000.wav", "/001_00001001.wav");
        ok(stage(&paths[1], a, &wav));
        ok(stage(&paths[1], a, &wav));
        ok(stage(&paths[1], b, &wav));
        no(stage(&paths[1], "", &two(5)), edit);
        assert_eq!(app.staged().unwrap().as_array().unwrap().len(), 2);
        std::fs::remove_dir_all(&app.work).unwrap();
        ok(stage(&paths[1], "", &two(5)));
        no(stage(&paths[1], a, &wav), whole);
        assert_eq!(std::fs::read(app.work.join(&paths[1][1..])).unwrap(), two(5));
        // another entry's sound is no reason
        ok(stage(&paths[0], ".wav", &wav));

        // a picture, also under the entry's name (this window has no names) and in other letters
        for folder in [paths[2][1..].to_uppercase(), "x.rpf/m".to_string()] {
            put(&format!("{folder}/tex.png"), PNG);
            no(stage(&paths[2], "", &a_map(8)), edit);
        }
        put(&paths[2][1..], &a_map(8));
        no(stage(&paths[2], "/tex.png", PNG), whole);
    }

    /// A staged whole file that cannot be read is not taken for none: the edit would be made of the game's file.
    #[test]
    fn a_staged_whole_file_that_does_not_read_is_said() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("whole-unread").unwrap();
        let (mut app, paths) = window_on(&ctx, &dir, vec![("m", a_map(7))]);
        app.dict.insert(POSITION.0, POSITION.1.into());
        let m = &paths[0];
        let game = app.route("GET", &format!("/api/text?p={m}"), b"").unwrap().body;
        assert_eq!(post(&app, &format!("/api/stage?p={m}&as="), None, &a_map(8)).0, "200 OK");
        let f = app.work.join(&m[1..]);
        let (unread, said) = unreadable(&f, || {
            [
                app.route("GET", &format!("/api/text?p={m}"), b"").map(|_| ()).map_err(|e| format!("{e:#}")),
                Err(post(&app, &format!("/api/entity?p={m}&x=1&y=2&z=3&a=1234&do=move&tx=4&ty=5&tz=6"), None, b"").1),
                Err(post(&app, &format!("/api/stage?p={m}&as=.xml"), None, &game).1),
            ]
        });
        if unread {
            for r in said {
                assert!(r.as_ref().is_err_and(|w| w.contains("the whole file staged for this entry")), "{r:?}");
            }
            assert!(!app.work.join(format!("{}.xml", &m[1..])).exists());
        }
    }

    /// What `run` gives while `f` can't be read, and whether that holds here (root reads it all the same).
    fn unreadable<T>(f: &Path, run: impl FnOnce() -> T) -> (bool, T) {
        // another program has it open and lets others only delete it
        #[cfg(windows)]
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 4).open(f).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(f, std::os::unix::fs::PermissionsExt::from_mode(0)).unwrap();
        let r = (std::fs::read(f).is_err(), run());
        #[cfg(windows)]
        drop(held);
        #[cfg(unix)]
        std::fs::set_permissions(f, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        r
    }

    /// A staged edit that cannot be read is not taken for none: a new edit would replace it.
    #[test]
    fn a_staged_edit_that_does_not_read_stays() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("edit-unread").unwrap();
        let (mut app, paths) = window_on(&ctx, &dir, vec![("m", a_map(7))]);
        app.dict.insert(POSITION.0, POSITION.1.into());
        let go = |to: &str| post(&app, &format!("/api/entity?p={}&x=1&y=2&z=3&a=1234&do=move&{to}", paths[0]), None, b"");
        let f = app.work.join(format!("{}.xml", &paths[0][1..]));
        assert_eq!(go("tx=1&ty=2&tz=3").0, "200 OK");
        let mine = std::fs::read_to_string(&f).unwrap().replace(">7</_0x00000099>", ">9</_0x00000099>");
        std::fs::write(&f, &mine).unwrap();
        let shown = || app.route("GET", &format!("/api/staged-file?f={}.xml", &paths[0][1..]), b"").map(|_| ()).map_err(|e| format!("{e:#}"));
        let (unread, ((status, why), shown)) = unreadable(&f, || (go("tx=4&ty=5&tz=6"), shown()));
        if unread {
            assert!(status != "200 OK" && why.starts_with("reading "), "{status} {why}");
            // the editor shows this in the edit's place
            assert!(shown.as_ref().is_err_and(|w| w.starts_with("reading ") && w.contains("your staged edit of this file")), "{shown:?}");
            assert_eq!(std::fs::read_to_string(&f).unwrap(), mine);
        }
    }

    /// Two files dropped at once: each is checked by its own text.
    #[test]
    fn two_files_staged_at_once_are_checked_apart() {
        let ctx = no_game();
        let dir = vicerpf_core::temp::folder("two-at-once").unwrap();
        let rbf = crate::rbf::tests::sample(Some(1));
        let (app, paths) = window_on(&ctx, &dir, vec![("a", rbf.clone()), ("b", rbf.clone())]);
        let good = crate::rbf::to_xml(&rbf).unwrap();
        let bad = "<Root".repeat(good.len() / 5);
        let start = std::sync::Barrier::new(2);
        let run = |p: &str, body: &str| {
            let one = || {
                start.wait();
                post(&app, &format!("/api/stage?p={p}&as=.xml"), None, body.as_bytes()).0 == "200 OK"
            };
            (0..300).filter(|_| one()).count()
        };
        let taken = std::thread::scope(|s| {
            let b = s.spawn(|| run(&paths[1], &bad));
            (run(&paths[0], &good), b.join().unwrap())
        });
        assert_eq!(taken, (300, 0));
        // nothing stays behind (another test may be at it right now, so what is there gets a moment to go)
        let own = [format!("vicerpf-gui-check-{}-", std::process::id()), format!("vicerpf-check-{}-", std::process::id())];
        let mut left: Vec<PathBuf> = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().filter(|d| own.iter().any(|o| d.file_name().to_string_lossy().starts_with(o))).map(|d| d.path()).collect();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !left.is_empty() && std::time::Instant::now() < until {
            left.retain(|d| d.exists());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(left.is_empty(), "{left:?}");
    }

    /// Building the same mod again replaces it, which is no warning. A conflict is one, each time.
    #[test]
    fn a_second_build_warns_only_of_what_is_wrong() {
        let ctx = crate::modpack::tests::ctx();
        let dir = vicerpf_core::temp::folder("rebuild").unwrap();
        let root = dir.join("mods");
        let mut app = window(&ctx, &dir, false, &|_| None);
        app.launcher = std::sync::RwLock::new(Launcher::open(Some(root.clone()), None, None, &|_| None).unwrap());
        app.game = mods::tests::game(&ctx, &dir);
        std::fs::create_dir_all(app.work.join("a.rpf")).unwrap();
        std::fs::write(app.work.join("a.rpf/hello.txt"), b"mine").unwrap();
        let build = || {
            let (status, body) = post(&app, "/api/build?name=mine", Some(&root), b"");
            assert_eq!(status, "200 OK", "{body}");
            serde_json::from_str::<Value>(&body).unwrap()["notes"].clone()
        };
        assert_eq!((build(), build()), (json!([]), json!([])));
        mods::install(&ctx, &app.game, &root, &mods::tests::a_mod(&dir, "other", &[("a.rpf/hello.txt", b"other")]), false).unwrap();
        let notes = build();
        assert!(notes.as_array().unwrap().len() == 1 && notes[0].as_str().unwrap().starts_with("conflict: a.rpf/hello.txt"), "{notes}");
    }

    /// A build that takes the place of another author's mod says so. One of the same author is their own, built again.
    #[test]
    fn a_build_over_another_authors_mod_says_so() {
        let ctx = crate::modpack::tests::ctx();
        let dir = vicerpf_core::temp::folder("build-over").unwrap();
        let root = dir.join("mods");
        let mut app = window(&ctx, &dir, false, &|_| None);
        app.launcher = std::sync::RwLock::new(Launcher::open(Some(root.clone()), None, None, &|_| None).unwrap());
        app.game = mods::tests::game(&ctx, &dir);
        let ann = mods::tests::a_mod(&dir, "Realism", &[("a.rpf/hello.txt", b"ann")]);
        let mut v: Value = serde_json::from_slice(&std::fs::read(ann.join(mods::MANIFEST)).unwrap()).unwrap();
        (v["author"], v["version"]) = (json!("Ann"), json!("3.0"));
        std::fs::write(ann.join(mods::MANIFEST), v.to_string()).unwrap();
        mods::install(&ctx, &app.game, &root, &ann, false).unwrap();
        std::fs::create_dir_all(app.work.join("a.rpf")).unwrap();
        std::fs::write(app.work.join("a.rpf/hello.txt"), b"mine").unwrap();
        let build = |author: &str| {
            let (status, body) = post(&app, &format!("/api/build?name=Realism&author={author}"), Some(&root), b"");
            assert_eq!(status, "200 OK", "{body}");
            serde_json::from_str::<Value>(&body).unwrap()["notes"].clone()
        };
        assert_eq!(build("Bob"), json!(["Realism was installed already, version 3.0 by Ann. Version 1.0 replaced it."]));
        assert_eq!(build("Bob"), json!([]));
        assert_eq!(build("Cid"), json!(["Realism was installed already, version 1.0 by Bob. Version 1.0 replaced it."]));
        // a field left empty keeps the author the manifest has
        assert_eq!(build(""), json!([]));
    }

    /// With `closed=1` every change of the mods is refused while a game is open, and nothing is changed.
    #[test]
    fn a_change_for_a_closed_game_is_refused_while_one_is_open() {
        let ctx = crate::modpack::tests::ctx();
        let dir = vicerpf_core::temp::folder("closed").unwrap();
        let root = dir.join("mods");
        let mut app = window(&ctx, &dir, false, &|_| None);
        app.launcher = std::sync::RwLock::new(Launcher::open(Some(root.clone()), None, Some(dir.join("gui-launcher.txt")), &|_| None).unwrap());
        app.game = mods::tests::game(&ctx, &dir);
        for m in ["m1", "m2"] {
            mods::install(&ctx, &app.game, &root, &mods::tests::a_mod(&dir, m, &[("b.rpf/lang.json", br#"{"0x7C407083": "Edit"}"#)]), false).unwrap();
        }
        let list = || std::fs::read(root.join("vicerpf").join("mods.json")).unwrap();
        let was = list();
        crate::plugins::OPEN.set(Some("larp.exe"));
        for what in ["/api/order?name=m2&to=1", "/api/build?name=my-mod", "/api/uninstall?name=m1", "/api/job?kind=redeploy"] {
            let (status, body) = post(&app, &format!("{what}&closed=1"), Some(&root), b"");
            assert_eq!((status, body.as_str()), ("400 Bad Request", "close the game first: larp.exe is open"), "{what}");
        }
        assert!(list() == was && get(&app, "/api/jobs").as_array().unwrap().is_empty());
        // not asked for, it is not refused for that
        assert_eq!(post(&app, "/api/order?name=m2&to=1", Some(&root), b"").0, "200 OK");
        crate::plugins::OPEN.set(None);
    }

    /// The Player page's list has every mod with its switch, and the switch does what `mod off` and `mod on` do.
    #[test]
    fn the_player_page_lists_and_switches_every_mod() {
        let ctx = crate::modpack::tests::ctx();
        let dir = vicerpf_core::temp::folder("player").unwrap();
        let root = dir.join("mods");
        let mut app = window(&ctx, &dir, false, &|_| None);
        app.launcher = std::sync::RwLock::new(Launcher::open(Some(root.clone()), None, Some(dir.join("gui-launcher.txt")), &|_| None).unwrap());
        app.game = mods::tests::game(&ctx, &dir);
        for m in ["m1", "m2"] {
            mods::install(&ctx, &app.game, &root, &mods::tests::a_mod(&dir, m, &[("b.rpf/lang.json", br#"{"0x7C407083": "Edit"}"#)]), false).unwrap();
        }
        std::fs::write(root.join("Horn.asi"), b"MZ").unwrap();
        let on = || get(&app, "/api/mods")["all"].as_array().unwrap().iter().map(|m| format!("{} {} {}", m["kind"].as_str().unwrap(), m["name"].as_str().unwrap(), m["on"])).collect::<Vec<_>>();
        assert_eq!(on(), ["archive m1 true", "archive m2 true", "asi Horn true"]);
        // (a game that is open on this PC refuses it, and says so)
        if crate::plugins::no_game_open().is_ok() {
            for (what, now) in [
                ("kind=archive&id=m1&on=0", ["archive m1 false", "archive m2 true", "asi Horn true"]),
                ("kind=asi&id=Horn.asi&on=0", ["archive m1 false", "archive m2 true", "asi Horn false"]),
                ("kind=archive&id=m1&on=1", ["archive m1 true", "archive m2 true", "asi Horn false"]),
                ("kind=asi&id=Horn.asi&on=1", ["archive m1 true", "archive m2 true", "asi Horn true"]),
            ] {
                let (status, body) = post(&app, &format!("/api/switch?{what}"), Some(&root), b"");
                assert_eq!(status, "200 OK", "{what}: {body}");
                assert_eq!(on(), now, "{what}");
            }
            for what in ["kind=asi&id=..%2Fx.asi&on=0", "kind=x&id=m1&on=0", "kind=archive&id=m9&on=0", "kind=asi&id=None.asi&on=0"] {
                assert_ne!(post(&app, &format!("/api/switch?{what}"), Some(&root), b"").0, "200 OK", "{what}");
            }
        }
        // the page it opens on
        app.page = PAGE.into();
        let opens = || String::from_utf8(app.route("GET", "/", b"").unwrap().body).unwrap();
        assert!(opens().contains("<body data-page=\"player\">"));
        assert_eq!(post(&app, "/api/page?p=files", None, b"").0, "200 OK");
        assert!(opens().contains("<body data-page=\"files\">"));
        assert_ne!(post(&app, "/api/page?p=x", None, b"").0, "200 OK");
    }

    /// An archive of a removed mod that could not be deleted: the list names it, and the next change clears it.
    #[test]
    fn the_page_hears_of_a_leftover_archive() {
        let ctx = crate::modpack::tests::ctx();
        let dir = vicerpf_core::temp::folder("left").unwrap();
        let root = dir.join("mods");
        let mut app = window(&ctx, &dir, false, &|_| None);
        app.launcher = std::sync::RwLock::new(Launcher::open(Some(root.clone()), None, None, &|_| None).unwrap());
        app.game = mods::tests::game(&ctx, &dir);
        let edit: &[(&str, &[u8])] = &[("b.rpf/lang.json", br#"{"0x7C407083": "Edit"}"#)];
        for m in ["m1", "m2"] {
            mods::install(&ctx, &app.game, &root, &mods::tests::a_mod(&dir, m, edit), false).unwrap();
        }
        assert_eq!(get(&app, "/api/mods")["leftover"], Value::Null);
        for what in ["/api/order?name=m2&to=1", "/api/uninstall?name=m1"] {
            mods::tests::leave(&root, "a.rpf", b"left");
            let said = get(&app, "/api/mods")["leftover"].clone();
            assert!(said.as_str().is_some_and(|s| s.contains("a.rpf") && s.contains("Close the game")), "{said}");
            let (status, body) = post(&app, what, Some(&root), b"");
            assert_eq!(status, "200 OK", "{body}");
            let v: Value = serde_json::from_str(&body).unwrap();
            assert!(v["leftover"].is_null() && v["notes"].is_array() && !root.join("rpf/a.rpf").exists(), "{what}: {v}");
        }
        // with no mod installed the list still names it, and the file Redeploy goes by is there
        post(&app, "/api/uninstall?name=m2", Some(&root), b"");
        mods::tests::leave(&root, "a.rpf", b"left");
        let v = get(&app, "/api/mods");
        assert!(v["mods"] == json!([]) && v["leftover"].is_string() && root.join("vicerpf/mods.json").is_file(), "{v}");
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            mods::install(&ctx, &app.game, &root, &mods::tests::a_mod(&dir, "m1", edit), false).unwrap();
            let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(root.join("rpf/b.rpf")).unwrap();
            let (_, body) = post(&app, "/api/uninstall?name=m1", Some(&root), b"");
            drop(held);
            let v: Value = serde_json::from_str(&body).unwrap();
            assert!(v["notes"][0].as_str().is_some_and(|n| n.contains("could not be removed")) && v["leftover"].is_string(), "{v}");
            // the windows go by this to say it once, and only while it is so
            let at = |v: &Value| v["leftovers"][0].as_str().map(String::from);
            assert!(at(&v).is_some_and(|p| v["notes"][0].as_str().unwrap().starts_with(&(p + " "))), "{v}");
            mods::redeploy(&ctx, &app.game, &root).unwrap();
            let v = get(&app, "/api/mods");
            assert!(v["leftovers"] == json!([]) && v["leftover"].is_null(), "{v}");
        }
    }

    /// vicerpf was ended in the middle of a change: the first look at the mods folder puts it right, not the next change.
    #[test]
    fn the_first_look_puts_right_what_a_stopped_change_left() {
        let ctx = crate::modpack::tests::ctx();
        let dir = vicerpf_core::temp::folder("right").unwrap();
        let root = dir.join("mods");
        let mut app = window(&ctx, &dir, false, &|_| None);
        app.launcher = std::sync::RwLock::new(Launcher::open(Some(root.clone()), None, None, &|_| None).unwrap());
        app.game = mods::tests::game(&ctx, &dir);
        mods::install(&ctx, &app.game, &root, &mods::tests::a_mod(&dir, "m1", &[("b.rpf/lang.json", br#"{"0x7C407083": "Edit"}"#)]), false).unwrap();
        let (rpf, packages, list) = (root.join("rpf"), root.join("vicerpf/packages"), root.join("vicerpf/mods.json"));
        let (was, good) = (std::fs::read(rpf.join("b.rpf")).unwrap(), std::fs::read(&list).unwrap());
        // as it is in the middle of another mod's install: one archive replaced, one added, one half written
        let stop = || {
            std::fs::rename(rpf.join("b.rpf"), crate::modpack::aside(&rpf.join("b.rpf"))).unwrap();
            for f in ["b.rpf", "a.rpf", "c.rpf.1-0.partial"] {
                std::fs::write(rpf.join(f), b"half").unwrap();
            }
            std::fs::create_dir_all(packages.join("m2~new")).unwrap();
            let mut v: Value = serde_json::from_slice(&good).unwrap();
            v["undo"] = json!([["b.rpf", true], ["a.rpf", false]]);
            std::fs::write(&list, v.to_string()).unwrap();
        };
        let right = || std::fs::read(rpf.join("b.rpf")).unwrap() == was && !rpf.join("a.rpf").exists() && !rpf.join("c.rpf.1-0.partial").exists() && !packages.join("m2~new").exists();
        stop();
        // not while the mods change here or in another program, and not when the window is about to go. Each time nothing is said
        let held = app.install.lock().unwrap();
        assert!(get(&app, "/api/mods")["leftover"].is_null() && !right());
        drop(held);
        let held = mods::lock(&root).unwrap();
        assert!(get(&app, "/api/mods")["leftover"].is_null() && !right());
        drop(held);
        app.closing.store(true, Ordering::SeqCst);
        assert!(app.mods().unwrap()["leftover"].is_null() && !right());
        app.closing.store(false, Ordering::SeqCst);
        let v = get(&app, "/api/mods");
        assert!(right() && v["leftover"].is_null() && v["mods"].as_array().unwrap().len() == 1, "{v}");
        // once: what is there later is another program's that works on it, or the next change's
        std::fs::write(rpf.join("c.rpf.1-0.partial"), b"half").unwrap();
        get(&app, "/api/mods");
        assert!(rpf.join("c.rpf.1-0.partial").exists());
        // what can't be put right is said until a change has done it
        app.righted.lock().unwrap().clear();
        stop();
        std::fs::remove_file(rpf.join("b.rpf")).unwrap();
        std::fs::create_dir_all(rpf.join("b.rpf/x")).unwrap();
        for _ in 0..2 {
            let v = get(&app, "/api/mods");
            assert!(v["leftover"].as_str().is_some_and(|s| s.contains("did not finish") && s.contains("b.rpf")), "{v}");
        }
        std::fs::remove_dir_all(rpf.join("b.rpf")).unwrap();
        let (status, body) = post(&app, "/api/order?name=m1&to=1", Some(&root), b"");
        let v: Value = serde_json::from_str(&body).unwrap();
        assert!(status == "200 OK" && v["leftover"].is_null() && right(), "{v}");
        // nor in a folder nobody picked
        app.righted.lock().unwrap().clear();
        stop();
        app.asks = true;
        app.launcher = std::sync::RwLock::new(Launcher::open(None, None, None, &|_| None).unwrap());
        app.launcher.write().unwrap().root = Some(root.clone());
        get(&app, "/api/mods");
        assert!(!right());
    }

    #[test]
    fn a_job_that_changes_mods_waits_its_turn() {
        let (d, env) = crate::launcher::tests::world("gui-busy");
        let ctx = no_game();
        let app = window(&ctx, &d, true, &env);
        app.launcher.write().unwrap().pick(mods::Layer::Victory, None, &env).unwrap();
        let root = d.join("victory").join("mods");
        put_mod(&root);
        let install = app.install.lock().unwrap();
        for kind in ["redeploy", "live"] {
            let (status, why) = post(&app, &format!("/api/job?kind={kind}"), Some(&root), b"");
            assert!(status.starts_with("400") && why.contains(BUSY), "{kind}: {status} {why}");
        }
        assert!(app.jobs.lock().unwrap().is_empty());
        drop(install);
        let (_, why) = post(&app, "/api/job?kind=live", Some(&root), b"");
        assert!(why.contains("nothing is staged"), "{why}");
        std::fs::remove_dir_all(d).unwrap();
    }

    /// What an install gets from the page: the zip's bytes are read whatever goes wrong with its folder, and a name that can't
    /// be a file here gives the mod the name that `mod install` gives it.
    #[test]
    fn a_dropped_zip_is_read_whole_and_keeps_its_name() {
        let sent = vec![7u8; 3000];
        let mut r = &sent[..];
        assert!(receive(&mut r, 2000, "mod.zip", vicerpf_core::temp::folder("none/there")).is_err());
        assert_eq!(r.len(), 1000, "the next request's bytes stay");
        for name in ["con.zip", "nul (1).zip", "better: hello.zip", "what?.zip ", "hello.zip"] {
            let (gone, zip) = receive(&mut &sent[..], 3000, name, vicerpf_core::temp::folder("receive")).unwrap();
            assert_eq!(std::fs::read(&zip).unwrap(), sent);
            assert_eq!(mods::zip_name(&zip), mods::zip_name(Path::new(name)), "{name}");
            assert_ne!(mods::zip_name(&zip), "mod", "{name}");
            let dir = zip.parent().unwrap().to_path_buf();
            drop(gone);
            assert!(!dir.exists());
        }
    }

    #[test]
    fn a_change_is_refused_when_the_launcher_is_not_the_one_shown() {
        let (d, env) = crate::launcher::tests::world("gui-shown");
        let ctx = no_game();
        let app = window(&ctx, &d, true, &env);
        app.launcher.write().unwrap().pick(mods::Layer::Victory, None, &env).unwrap();
        let (victory, larp) = (d.join("victory").join("mods"), d.join("larp").join("mods"));
        let files = [put_mod(&victory), put_mod(&larp)];
        let before = files.each_ref().map(|f| std::fs::read(f).unwrap());
        // the page lists VIctory's mods, then the launcher is changed in another tab
        let list = get(&app, "/api/mods");
        assert_eq!((&list["root"], &list["mods"][0]["name"]), (&json!(victory), &json!("my-mod")));
        app.launcher.write().unwrap().pick(mods::Layer::Larp, None, &env).unwrap();
        let all = ["/api/uninstall?name=my-mod", "/api/switch?kind=archive&id=my-mod&on=0", "/api/order?name=my-mod&to=1", "/api/build?name=my-mod", "/api/loader?", "/api/job?kind=redeploy", "/api/job?kind=live"];
        for what in all {
            // a page that names no folder is as good as one that names another
            for shown in [Some(victory.as_path()), None] {
                let (status, why) = post(&app, what, shown, &fake_loader());
                assert!(status.starts_with("400") && why.contains(CHANGED), "{what} {shown:?}: {status} {why}");
            }
        }
        assert_eq!(files.each_ref().map(|f| std::fs::read(f).unwrap()), before);
        assert!(!larp.join("vicerpf_mods.dll").exists() && app.jobs.lock().unwrap().is_empty());
        // the folder it is now gets past the check
        for what in ["/api/uninstall?name=other", "/api/order?name=other&to=1"] {
            let (_, why) = post(&app, what, Some(&larp), b"");
            assert!(why.contains("other") && !why.contains(CHANGED), "{what}: {why}");
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    /// A program that starts the server with `--serve` alone may have nothing to ask with: it never picks and names no folder.
    #[test]
    fn a_server_alone_needs_no_pick_and_no_folder() {
        let (d, env) = crate::launcher::tests::world("gui-serve");
        let ctx = no_game();
        let app = window(&ctx, &d, false, &env);
        assert_eq!(post(&app, "/api/loader?", None, &fake_loader()).0, "200 OK");
        assert!(d.join("victory").join("mods").join("vicerpf_mods.dll").is_file());
        for what in ["/api/uninstall?name=other", "/api/order?name=other&to=1", "/api/build?name=my-mod"] {
            let (_, why) = post(&app, what, None, b"");
            assert!(!why.contains(CHANGED) && !why.contains(NOT_PICKED), "{what}: {why}");
        }
        // a folder that is named is checked here too
        assert!(post(&app, "/api/uninstall?name=other", Some(&d), b"").1.contains(CHANGED));
        std::fs::remove_dir_all(d).unwrap();
    }

    /// The native app's server (`--serve --ask-launcher`) refuses what the page's does: no pick, no folder named, another folder
    /// named. It never opens a dialog of its own for VODKA: the app sends the folder.
    #[test]
    fn a_server_whose_program_asks_waits_for_the_pick() {
        let (d, env) = crate::launcher::tests::world("gui-ask");
        let ctx = no_game();
        let mut app = window(&ctx, &d, true, &env);
        app.vodka_dialog = false;
        let (victory, larp) = (d.join("victory").join("mods"), d.join("larp").join("mods"));
        for what in ["/api/loader?", "/api/build?name=my-mod", "/api/job?kind=live"] {
            let (status, said) = post(&app, what, Some(&victory), &fake_loader());
            assert!(status.starts_with("400") && said.contains(NOT_PICKED), "{what}: {status} {said}");
            // with no folder named either, some say the one and some the other
            let (status, said) = post(&app, what, None, &fake_loader());
            assert!(status.starts_with("400") && (said.contains(NOT_PICKED) || said.contains(CHANGED)), "{what}: {status} {said}");
        }
        if mods::layer_root(mods::Layer::Vodka, |k| std::env::var_os(k)).is_err() {
            for what in ["/api/launcher?id=vodka", "/api/launcher?id=vodka&ask=1", "/api/launcher?id=vodka&folder="] {
                assert_eq!(post(&app, what, None, b""), ("400 Bad Request", GIVE_VODKA.into()), "{what}");
            }
        }
        // darner is not asked about unless it is for its other folder
        let (status, said) = post(&app, "/api/launcher?id=darner&ask=1", None, b"");
        assert!(status.starts_with("400") && said == "give the folder darner is in (the one with darner.exe)", "{said}");
        let (status, said) = post(&app, &format!("/api/launcher?id=darner&folder={}", d.join("larp").display().to_string().replace('\\', "%5C")), None, b"");
        assert!(status.starts_with("400") && said.contains("there is no darner.exe in"), "{said}");
        assert!(!app.launcher.read().unwrap().chosen());
        app.launcher.write().unwrap().pick(mods::Layer::Larp, None, &env).unwrap();
        for shown in [None, Some(&victory)] {
            for what in ["/api/loader?", "/api/build?name=my-mod", "/api/job?kind=live", "/api/job?kind=redeploy", "/api/uninstall?name=x", "/api/order?name=x&to=1"] {
                let (_, said) = post(&app, what, shown.map(|p| p.as_path()), &fake_loader());
                assert!(said.contains(CHANGED), "{what} {shown:?}: {said}");
            }
        }
        assert!(!victory.exists() && !larp.exists());
        assert_eq!(post(&app, "/api/loader?", Some(&larp), &fake_loader()).0, "200 OK");
        assert!(larp.join("vicerpf_mods.dll").is_file() && !victory.exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    /// With no launcher's folder on the PC at all, a server whose program asks starts and lists the choices. One that does not ask
    /// still says at its start that there is no mods folder.
    #[test]
    fn a_server_whose_program_asks_starts_without_a_launcher() {
        use std::process::{Child, Command, Stdio};
        struct Stop(Child);
        impl Drop for Stop {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let ctx = crate::modpack::tests::ctx();
        let dir = Gone(std::env::temp_dir().join(format!("vicerpf-serve-ask-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        mods::tests::game(&ctx, &dir.0);
        let start = |launcher: &str| {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            cmd.args(["--exact", "gui::tests::serve_for_a_test", "--ignored", "--nocapture"]).env("VICERPF_TEST_SERVE", &dir.0).env("VICERPF_TEST_LAUNCHER", launcher).env("HOME", &dir.0);
            for k in ["VICERPF_TEST_ENDS", "LOCALAPPDATA", "VICTORY_HOME", "LARP_MODS_DIR", "XDG_DATA_HOME", "VICERPF_NAMES"] {
                cmd.env_remove(k);
            }
            let mut s = Stop(cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap());
            let (mut port, mut token) = (0u16, String::new());
            // ends with the "Ctrl+C stops" of a server that runs, or with a server that did not start
            for l in BufReader::new(s.0.stdout.take().unwrap()).lines().map_while(|l| l.ok()) {
                if let Some(i) = l.find("http://127.0.0.1:") {
                    port = l[i + 17..].split('/').next().unwrap().parse().unwrap();
                } else if let Some(t) = l.strip_prefix("token ") {
                    token = t.to_string();
                } else if l == "Ctrl+C stops" {
                    break;
                }
            }
            (s, port, token)
        };
        assert_eq!(start("keeps").1, 0, "started with no mods folder to use and nobody to ask");
        let (_s, port, token) = start("asks");
        assert!(port != 0 && !token.is_empty(), "the server did not start");
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(c, "GET /api/launcher?t={token} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\n\r\n").unwrap();
        let mut out = String::new();
        let _ = c.read_to_string(&mut out);
        let l: Value = serde_json::from_str(out.split_once("\r\n\r\n").expect("an answer").1).unwrap();
        assert_eq!((&l["chosen"], &l["root"], &l["fixed"]), (&json!(false), &Value::Null, &json!(false)));
        assert_eq!(l["choices"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect::<Vec<_>>(), ["victory", "larp", "darner", "vodka"]);
    }

    #[test]
    fn a_loader_download_holds_nothing_and_the_launcher_is_checked_after_it() {
        if mods::loader_beside().is_some() {
            return; // copied from there, not downloaded
        }
        let (d, env) = crate::launcher::tests::world("gui-download");
        let ctx = no_game();
        let app = window(&ctx, &d, true, &env);
        app.launcher.write().unwrap().pick(mods::Layer::Victory, None, &env).unwrap();
        let (victory, larp) = (d.join("victory").join("mods"), d.join("larp").join("mods"));
        let free = || assert!(app.install.try_lock().is_ok() && app.jobs.try_lock().is_ok(), "a slow download would hold up the others");
        let e = app.put_loader(victory.to_str(), b"", || {
            free();
            app.launcher.write().unwrap().pick(mods::Layer::Larp, None, &env)?;
            Ok(fake_loader())
        });
        assert!(e.unwrap_err().to_string().contains(CHANGED));
        assert!(!victory.exists() && !larp.exists());
        app.put_loader(larp.to_str(), b"", || Ok(fake_loader())).unwrap();
        assert!(larp.join("vicerpf_mods.dll").is_file() && !victory.exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_launcher_is_not_changed_while_a_job_uses_its_folder() {
        let (d, env) = crate::launcher::tests::world("gui-busy");
        let ctx = no_game();
        for kind in ["live", "redeploy"] {
            let app = window(&ctx, &d, true, &env);
            app.launcher.write().unwrap().pick(mods::Layer::Victory, None, &env).unwrap();
            let before = get(&app, "/api/mods")["root"].clone();
            // sort waits for its input to end, so it runs until it is killed
            let child = std::process::Command::new("sort").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
            let job = Arc::new(Job { id: 0, kind: kind.into(), child: Mutex::new(child), log: Default::default(), since: Instant::now(), ended: Default::default(), stopped: Default::default() });
            app.jobs.lock().unwrap().push(job.clone());
            let (status, why) = post(&app, "/api/launcher?id=larp", None, b"");
            let after = get(&app, "/api/mods")["root"].clone();
            let mut child = job.child.lock().unwrap();
            child.kill().unwrap();
            child.wait().unwrap();
            assert!(status.starts_with("400") && why.contains(&format!("a {kind} job is running")), "{status} {why}");
            assert_eq!(before, after);
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}
