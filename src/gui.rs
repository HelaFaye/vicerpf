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
//! indexes) as jobs: this program again, with arguments the server makes (`job_args`).
//!
//! API: GET /api/ls?p= (a folder's children), /api/find?q=, /api/info?p= (what the entry is and its
//! previews; a resource's block sizes, location words and RSC8 header), /api/raw?p= (&loose=1: a resource under its
//! RSC8 header), /api/text?p= (table JSON, PSIN XML, or the text), /api/plugin?p= (the output of the plugin that takes the entry), /api/tex?p=&i= (PNG; with
//! &staged=1 the staged replacement, a staged DDS's level 0; with &ev= an HDR texture at that exposure, in stops), /api/audio?p=&i= (Ogg Opus, or WAV for a PCM sound), /api/staged,
//! /api/loader (why the mod loader is missing, or null, and whether it lies beside the program), /api/mods (the installed
//! mods), /api/staged-file?f=, /api/glb?p= (a model as glTF binary; p=/world/<tile>/<kind> a terrain tile's collision,
//! navmesh, lights, water or height, src/world.rs), /api/world (the terrain tiles), /api/search?q= (full-text hits), /api/jobs,
//! /api/job-log?id=&from=; POST /api/stage?p=&as= (body: the file), /api/unstage?f=, /api/loader (copy it from beside the program, or the file
//! in the body), /api/build?name=&version=&author=&description=, /api/uninstall?name=, /api/order?name=&to=,
//! /api/job?kind=[&other=], /api/job-stop?id=.
//!
//! Only this page may call the API: the page is served with a token made at start, every /api/ request carries it
//! (`&t=`), the Host must be this server's own address and an Origin its own page. All of that is checked, and the
//! length a route takes is capped, before a body is read.

use crate::dav::{pct_decode, Node, Tree};
use crate::{awc, convert, map, mods, modpack, search, texttable, texture, ttpf, unconvert, Ctx};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const PAGE: &str = include_str!("gui.html");

/// The tree's archive number of a texture store; its entry number is its place in `App::stores`.
const STORE: usize = usize::MAX;

struct App<'a> {
    ctx: &'a Ctx,
    game: PathBuf,
    /// the executable and the name list this window was started with: its jobs get the same
    exe: PathBuf,
    names: Option<PathBuf>,
    /// the commands run for the page (`job_args`), in the order they were started
    jobs: Mutex<Vec<Arc<Job>>>,
    tree: Tree,
    /// staged changes, laid out as a mod folder
    work: PathBuf,
    mods_root: PathBuf,
    dict: HashMap<u32, String>,
    cache: Mutex<Vec<((usize, usize), Arc<Vec<u8>>)>>,
    /// the texture stores of the game folder, and the one whose tables were read last
    stores: Vec<PathBuf>,
    store: Mutex<Option<(usize, Arc<ttpf::Store>)>>,
    /// the port served on, the token of this run, and the page with the token in it
    port: u16,
    token: String,
    page: String,
    /// held while the installed mods change: two deploys at once would rebuild the same archives
    install: Mutex<()>,
    /// songs by the snake_case forms of their titles, from credits.tsv in the data folder (`credits`)
    credits: HashMap<String, String>,
}

/// The data folder's credits.tsv (a line a song: station, artist and title, tab-separated; a list the user
/// gives, vicerpf ships none) as "Artist: Title" by the forms of the title a radio entry is named by: lowercase,
/// accents dropped, other characters _, with and without what is in brackets, & as is and as "and", an
/// apostrophe dropped or as _ (good 4 u: good_4_u, Hold On, We're Going Home: hold_on_were_going_home).
fn credits() -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(text) = vicerpf_core::names::Names::data_dir().and_then(|d| std::fs::read_to_string(d.join("credits.tsv")).ok()) else { return out };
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
    vicerpf_core::names::Names::data_dir().map(|d| d.join("lang"))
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

impl App<'_> {
    fn file(&self, p: &str) -> Result<(usize, usize)> {
        match self.tree.find(p).map(|n| &self.tree.nodes[n]) {
            Some(Node::File { archive, entry, .. }) => Ok((*archive, *entry)),
            _ => bail!("{p}: not an entry"),
        }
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
        let (a, e) = self.tree.entry(k.0, k.1);
        let d = Arc::new(a.read(&self.ctx.exe, e)?);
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
        self.ctx.plugins.iter().find(|pl| pl.handles(p.trim_start_matches('/'), d)).map(|b| &**b as &dyn Converter)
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
        Ok(self.tree.entry(a, e).1.virt)
    }

    /// Resource `p`'s location (column 0xBA180AFB232D1B4B), or None for an entry that is not a resource.
    fn resource_location(&self, p: &str) -> Result<Option<Vec<u8>>> {
        let k = self.file(p)?;
        if k.0 == STORE || self.virt(p)? == 0 {
            return Ok(None);
        }
        let (a, e) = self.tree.entry(k.0, k.1);
        a.resource_location(&self.ctx.exe, e).map(Some)
    }

    /// Entry `p` as a loose streamed resource: its decoded bytes under the 16-byte RSC8 header the game
    /// builds from its resource location (`vicerpf cat --loose`).
    fn loose(&self, p: &str) -> Result<Vec<u8>> {
        let rsc = self.resource_location(p)?.with_context(|| format!("{p} is not a resource, so it has no loose streamed form"))?;
        vicerpf_core::write::loose_resource(&rsc, &self.bytes(p)?, Some(self.virt(p)?))
    }

    fn ls(&self, p: &str) -> Result<Value> {
        let n = self.tree.find(p).context("no such folder")?;
        let Node::Dir(c) = &self.tree.nodes[n] else { bail!("{p} is an entry") };
        let items: Vec<Value> = c
            .iter()
            .map(|(k, &v)| match &self.tree.nodes[v] {
                Node::Dir(c) => json!({ "name": k, "dir": true, "n": c.len() }),
                Node::File { size, archive, .. } => json!({ "name": k, "dir": false, "size": size, "store": *archive == STORE }),
            })
            .collect();
        Ok(json!(items))
    }

    fn find(&self, q: &str) -> Value {
        let q = q.to_ascii_lowercase();
        let mut out = Vec::new();
        let mut stack = vec![(0usize, String::new())];
        while let Some((n, path)) = stack.pop() {
            if let Node::Dir(c) = &self.tree.nodes[n] {
                for (k, &v) in c {
                    let p = format!("{path}/{k}");
                    if k.to_ascii_lowercase().contains(&q) && out.len() < 500 {
                        out.push(json!({ "path": p, "dir": matches!(self.tree.nodes[v], Node::Dir(_)), "store": matches!(self.tree.nodes[v], Node::File { archive: STORE, .. }) }));
                    }
                    if matches!(self.tree.nodes[v], Node::Dir(_)) {
                        stack.push((v, p));
                    }
                }
            }
        }
        json!(out)
    }

    fn info(&self, p: &str) -> Result<Value> {
        if let Some(st) = self.store(p)? {
            let size = std::fs::metadata(&st.path)?.len();
            // a name from the name list, else a label of where it is used (texlabels) beside the hash
            let name = |h: u64| match (self.ctx.names.get(h), crate::texlabels::get().get(&h)) {
                (Some(n), _) => crate::safe(n),
                (None, Some(l)) => format!("{l} {h:016x}"),
                (None, None) => format!("{h:016x}"),
            };
            let file = |h: u64| crate::texlabels::stem(h, self.ctx.names.get(h));
            let textures: Vec<Value> = st.textures.iter().enumerate().map(|(i, t)| json!({ "i": i, "name": name(t.hash), "file": file(t.hash), "w": t.width, "h": t.height, "dxgi": t.dxgi, "levels": t.mips })).collect();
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
        let pf = self.ctx.exe.platform;
        // a text table is a PSO resource too: pso_resource leaves it out, is_table takes any resource
        let kind = if d.starts_with(b"PSIN") || convert::pso_resource(&d) || d.starts_with(crate::rbf::MAGIC) {
            v["what"] = (if d.starts_with(b"PSIN") { "compiled game data (PSIN)" } else if d.starts_with(crate::rbf::MAGIC) { "menu or HUD layout (RBF0)" } else { "game data (PSO resource)" }).into();
            "xml"
        } else if texttable::is_table(&d) {
            "table"
        } else if ["dr", "dd", "ft"].iter().any(|x| p.ends_with(&pf.ext(x))) && self.virt(p)? > 0 {
            "model"
        } else if p.ends_with(&self.ctx.exe.platform.ext("td")) && self.virt(p)? > 0 {
            let texs = texture::dictionary(self.ctx.exe.platform, &d, self.virt(p)? as usize)?;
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

    fn text(&self, p: &str) -> Result<Reply> {
        let d = self.bytes(p)?;
        let lookup = |h: u32| self.dict.get(&h).cloned();
        let dict = crate::psin::Dict(&lookup);
        let (body, kind) = if d.starts_with(b"PSIN") {
            (convert::psin_xml(&d, &dict)?.into_bytes(), "application/xml")
        } else if convert::pso_resource(&d) {
            (crate::pso::to_xml(&d, self.virt(p)?, &dict)?.context("its data does not decode")?.into_bytes(), "application/xml")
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
            let stem = self.ctx.names.get(t.hash).map(crate::safe).unwrap_or_else(|| format!("{:016x}", t.hash));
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
        let texs = texture::dictionary(self.ctx.exe.platform, &d, self.virt(p)? as usize)?;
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
        let dir = under(&self.work, p.trim_start_matches('/'))?;
        match std::fs::read(dir.join(format!("{stem}.png"))) {
            Ok(png) => Ok(png),
            Err(_) => {
                let t = t()?;
                texture::png(&t, &texture::read_dds(&t, &std::fs::read(dir.join(format!("{stem}.dds")))?)?[0])
            }
        }
    }

    /// Texture `stem` of `p` (a dictionary or a store), with its bytes.
    fn texture(&self, p: &str, stem: &str) -> Result<texture::Texture> {
        if let Some(st) = self.store(p)? {
            return Ok(st.texture(st.find(stem).with_context(|| format!("{p} has no texture {stem}"))?)?.0);
        }
        let texs = texture::dictionary(self.ctx.exe.platform, &self.bytes(p)?, self.virt(p)? as usize)?;
        texs.into_iter().find(|t| crate::safe(&t.name) == stem).with_context(|| format!("{p} has no texture {stem}"))
    }

    fn audio(&self, p: &str, i: usize) -> Result<Reply> {
        let d = self.bytes(p)?;
        let ss = awc::streams(&d)?;
        let s = ss.get(i).context("no such stream")?;
        let (kind, body, ext) = if s.codec == 0x00 { ("audio/wav", awc::wav(s)?, "wav") } else { ("audio/ogg", awc::ogg_opus(s)?, "opus") };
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

    /// Where a dropped file goes in the mod folder: the entry's path, plus `.json`/`.opus`/`.wav` for a
    /// converted form of the whole entry, or `/<file>` for a texture or one of several sounds.
    /// An entity of map file `p` (found by `x`, `y`, `z` and its archetype `a`, hex) moved (`do=move`),
    /// copied (`do=copy`) to `tx`, `ty`, `tz`, or deleted (`do=delete`): the edit goes into the file's
    /// staged XML (the entry's own when none is staged yet), which is staged again.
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
        let staged = under(&self.work, &format!("{}.xml", p.trim_start_matches('/')))?;
        let xml = match std::fs::read(&staged) {
            Ok(b) => String::from_utf8(b)?,
            Err(_) => String::from_utf8(self.text(p)?.body)?,
        };
        let xml = map::edit(&xml, pos, a, what).map_err(|e| anyhow::Error::new(Refused(crate::explain(&e))))?;
        self.stage(p, ".xml", xml.as_bytes())
    }

    fn stage(&self, p: &str, as_: &str, body: &[u8]) -> Result<Value> {
        // what is wrong with the request (no such entry, a file of the wrong form or size) is the caller's: 400
        self.check_stage(p, as_, body).map_err(|e| anyhow::Error::new(Refused(crate::explain(&e))))?;
        let rel = format!("{}{as_}", p.trim_start_matches('/'));
        let to = under(&self.work, &rel)?;
        std::fs::create_dir_all(to.parent().unwrap())?;
        // a texture's PNG and DDS replace each other: the build refuses both
        for (a, b) in [(".png", ".dds"), (".dds", ".png")] {
            if let Some(stem) = rel.strip_suffix(a) {
                let _ = std::fs::remove_file(self.work.join(format!("{stem}{b}")));
            }
        }
        // a link in the work folder is replaced, not written through to the file it names
        let _ = std::fs::remove_file(&to);
        std::fs::write(&to, body).with_context(|| format!("writing {}", to.display()))?;
        self.staged()
    }

    /// Whether `body` may be staged for `p` as `as_`: an entry of the package, in a form it takes.
    fn check_stage(&self, p: &str, as_: &str, body: &[u8]) -> Result<()> {
        let (a, e) = self.file(p)?;
        ensure!(a != STORE || as_.ends_with(".png") || as_.ends_with(".dds"), "a texture store is not replaced whole: give a PNG or a DDS to one of its textures");
        converted_form(as_, body, || Ok(self.bytes(p)?.starts_with(PNG) || self.bytes(p)?.starts_with(DDS)))?;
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
            let (_, ent) = self.tree.entry(a, e);
            let tmp = std::env::temp_dir().join(format!("vicerpf-gui-check-{}-{}", std::process::id(), as_.rsplit(['/', '.']).next().unwrap_or("x")));
            std::fs::write(&tmp, body)?;
            let m = as_.strip_prefix('/').unwrap_or(as_).to_string();
            let back = unconvert::entry(&self.ctx.plugins, self.ctx.exe.platform, &self.bytes(p)?, &self.ctx.name(ent), ent.virt, &[(m, tmp.clone())]);
            let _ = std::fs::remove_file(&tmp);
            back?;
        }
        // a whole file for an entry is judged as `mod check` judges it
        if as_.is_empty() {
            let (arch, ent) = self.tree.entry(a, e);
            let mut r = modpack::Report::default();
            modpack::check_raw(self.ctx, arch, ent, body, p.trim_start_matches('/'), &mut r);
            if let Some(first) = r.errors.first() {
                let hint = if first.ends_with("the file holds none") { ": give a texture dictionary file, or drop a PNG or DDS on one texture's picture" } else { "" };
                bail!("{first}{hint}");
            }
        }
        Ok(())
    }

    fn staged(&self) -> Result<Value> {
        let files = if self.work.is_dir() { modpack::files(&self.work)? } else { Vec::new() };
        Ok(json!(files.into_iter().map(|f| f.0).filter(|f| f != mods::MANIFEST).collect::<Vec<_>>()))
    }

    fn unstage(&self, f: &str) -> Result<Value> {
        let p = under(&self.work, f)?;
        if p.is_file() {
            std::fs::remove_file(&p)?;
        }
        self.staged()
    }

    fn build(&self, name: &str, version: &str, author: &str, description: &str) -> Result<Value> {
        let _held = self.install.lock().unwrap_or_else(|e| e.into_inner());
        // the manager's rule, so that the window and `mod install` refuse the same names
        mods::check_name(name).with_context(|| format!("{name:?}: a mod name is a plain folder name"))?;
        let build = mods::game_build(&self.game)?;
        let version = if version.trim().is_empty() { "1.0" } else { version.trim() };
        let description = if description.trim().is_empty() { "made in vicerpf gui" } else { description.trim() };
        mods::init(&self.work, name, version, author.trim(), description, &build)?;
        // a failed install leaves the mods folder as it was (an earlier mod of that name stays): nothing to undo
        mods::install(self.ctx, &self.game, &self.mods_root, &self.work, false)?;
        // the page shows the warning: nobody reads the console of a window they double-clicked
        Ok(json!({ "installed": name, "mods": self.mods_root, "warning": mods::loader_missing(&self.mods_root) }))
    }

    /// The installed mods (the manager's `mod list`), and the folder they are in.
    fn mods(&self) -> Result<Value> {
        let list: Vec<Value> = mods::manifests(&self.mods_root)?.iter().map(|m| json!({ "name": m["name"], "version": m["version"], "author": m["author"], "description": m["description"], "build": m["build"], "files": m["files"].as_array().map_or(0, Vec::len) })).collect();
        let live = self.jobs.lock().unwrap().iter().any(|j| j.kind == "live" && j.running());
        Ok(json!({ "root": self.mods_root, "mods": list, "live": live }))
    }

    /// `mod order`: `name` to place `to` (1 = first, lowest priority), its archives rebuilt.
    fn order(&self, name: &str, to: usize) -> Result<Value> {
        let _held = self.install.lock().unwrap_or_else(|e| e.into_inner());
        mods::order(self.ctx, &self.game, &self.mods_root, name, to)?;
        self.mods()
    }

    /// A model as glTF binary, as `convert` writes it (its textures in it as PNG).
    fn glb(&self, p: &str) -> Result<Reply> {
        let d = self.bytes(p)?;
        let (a, e) = self.file(p)?;
        let (_, ent) = self.tree.entry(a, e);
        let dir = std::env::temp_dir().join(format!("vicerpf-gui-glb-{}-{:x}", std::process::id(), vicerpf_core::hash::joaat(p)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let lookup = |h: u32| self.dict.get(&h).cloned();
        let made = convert::entry_to(self.ctx, &d, &self.ctx.name(ent), ent.virt, &dir.join("m"), &crate::psin::Dict(&lookup));
        let glb = made.and_then(|_| std::fs::read(dir.join("m.glb")).context("the model has no drawable vicerpf reads"));
        let _ = std::fs::remove_dir_all(&dir);
        let name = format!("{}.glb", p.rsplit('/').next().unwrap_or("model"));
        Ok(Reply { status: "200 OK", kind: "model/gltf-binary", body: glb?, name: Some(name) })
    }

    /// The terrain tiles: the archives `map/terrain/<group>/<tile>.rpf` whose name is a tile's (src/world.rs).
    fn tiles(&self) -> Value {
        let mut t: Vec<&str> = self.tree.archives.iter().filter(|a| a.label.contains("/map/terrain/")).filter_map(|a| a.label.rsplit('/').next()?.strip_suffix(".rpf")).filter(|n| crate::world::tile_box(n).is_some()).collect();
        t.sort();
        t.dedup();
        json!(t)
    }

    /// The archive whose label ends with `end`, and its entry of name `stem` and type `ty`, decoded, with its virtual size.
    fn named(&self, end: &str, stem: &str, ty: u8) -> Result<Option<(Vec<u8>, usize)>> {
        let h = vicerpf_core::hash::name64(stem);
        for a in self.tree.archives.iter().filter(|a| a.label.ends_with(end)) {
            if let Some(e) = a.entries.iter().find(|e| e.name == h && e.ty == Some(ty)) {
                return Ok(Some((a.read(&self.ctx.exe, e)?, e.virt as usize)));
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
                let a = self.tree.archives.iter().find(|a| a.label.contains("/map/terrain/") && a.label.ends_with(&format!("/{tile}.rpf"))).with_context(|| format!("no archive of tile {tile}"))?;
                // the hi@ shapes are the same ground in more detail (for vehicles): left out when the names are known
                for e in a.entries.iter().filter(|e| e.ty == Some(6) && !self.ctx.names.get(e.name).is_some_and(|n| n.starts_with("hi@"))) {
                    let ms = crate::bound::meshes(&a.read(&self.ctx.exe, e)?, e.virt as usize)?;
                    let more = crate::world::collision(&self.ctx.name(e), ms, parts.len());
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
                let t = texture::dictionary(self.ctx.exe.platform, &d, virt)?.into_iter().next().context("an empty texture dictionary")?;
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
            for (ai, a) in self.tree.archives.iter().enumerate() {
                for (ei, e) in a.entries.iter().enumerate().filter(|(_, e)| e.ty == Some(73)) {
                    let Some(n) = self.ctx.names.get(e.name).filter(|n| n.contains("_distlodlights")) else { continue };
                    let partner = vicerpf_core::hash::name64(&n.replace("_distlodlights", "_lodlights"));
                    files.push((ai, ei, a.entries.iter().position(|p| p.name == partner && p.ty == Some(73))));
                }
            }
            *index = files
                .into_par_iter()
                .filter_map(|(ai, ei, lod)| {
                    let (a, e) = self.tree.entry(ai, ei);
                    let x = crate::lights::xml(&a.read(&self.ctx.exe, e).ok()?, e.virt).ok()?;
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
                let (a, e) = self.tree.entry(ai, ei);
                let lod = lod.map(|li| crate::lights::xml(&a.read(&self.ctx.exe, &a.entries[li])?, a.entries[li].virt)).transpose()?;
                Ok((crate::lights::xml(&a.read(&self.ctx.exe, e)?, e.virt)?, lod))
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

    /// Starts a job of `kind` (`job_args`); `other` is the folder of the build to compare with, for diff.
    fn start_job(&self, kind: &str, other: Option<&str>) -> Result<Value> {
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
        let args = job_args(kind, &self.game, &self.work, &self.mods_root, other.as_deref()).map_err(|e| anyhow::Error::new(Refused(e.to_string())))?;
        if kind == "live" {
            ensure!(self.mods_root.join("vicerpf").join("mods.json").is_file(), Refused("live edits go into the mods folder's archives with the installed mods: build and install the mod once first".into()));
            ensure!(self.work.is_dir() && !self.staged()?.as_array().is_some_and(Vec::is_empty), Refused("nothing is staged to keep live".into()));
        }
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(j) = jobs.iter().find(|j| j.kind == kind && j.running()) {
            bail!(Refused(format!("a {kind} job is running already (job {})", j.id)));
        }
        let mut all: Vec<OsString> = vec!["--exe".into(), self.exe.clone().into()];
        if let Some(n) = &self.names {
            all.extend(["--names".into(), n.clone().into()]);
        }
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

    /// `mod uninstall`: the mod and its archives go, the others are rebuilt.
    fn uninstall(&self, name: &str) -> Result<Value> {
        let _held = self.install.lock().unwrap_or_else(|e| e.into_inner());
        mods::uninstall(self.ctx, &self.game, &self.mods_root, name)?;
        self.mods()
    }

    /// Why the loader is missing (or null), whether the page may offer to copy it from beside the program, and the mods folder.
    fn loader(&self) -> Value {
        json!({ "warning": mods::loader_missing(&self.mods_root), "beside": mods::loader_beside().is_some(), "root": self.mods_root })
    }

    /// Put the file a person chose (the body of the request) into the mods folder as the mod loader, if it is one.
    fn loader_from(&self, body: &[u8]) -> Result<()> {
        // the loader is a program the game runs: only a DLL that names itself (it writes `vicerpf_mods.log`, in wide characters) is taken
        let tag: Vec<u8> = "vicerpf_mods".encode_utf16().flat_map(u16::to_le_bytes).collect();
        ensure!(body.starts_with(b"MZ") && body.windows(tag.len()).any(|w| w == tag), "that file is not the mod loader: choose vicerpf_mods.dll");
        let from = std::env::temp_dir().join(format!("vicerpf_mods.{}.dll", std::process::id()));
        std::fs::write(&from, body)?;
        let done = mods::install_loader(&self.mods_root, &from);
        let _ = std::fs::remove_file(&from);
        done.map(|_| ())
    }

    fn route(&self, method: &str, target: &str, body: &[u8]) -> Result<Reply> {
        let q = query(target);
        let p = q.get("p").map(String::as_str).unwrap_or("/");
        let i = || q.get("i").and_then(|i| i.parse().ok()).context("i: a number");
        match (method, target.split('?').next().unwrap_or("")) {
            ("GET", "/") => Ok(Reply { status: "200 OK", kind: "text/html; charset=utf-8", body: self.page.as_bytes().to_vec(), name: None }),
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
                let f = under(&self.work, q.get("f").map(String::as_str).unwrap_or(""))?;
                Ok(Reply { status: "200 OK", kind: "text/plain; charset=utf-8", body: std::fs::read(&f).with_context(|| format!("{} is not staged", f.display()))?, name: None })
            }
            ("GET", "/api/loader") => ok_json(self.loader()),
            ("GET", "/api/mods") => ok_json(self.mods()?),
            ("POST", "/api/loader") => {
                if body.is_empty() {
                    // beside the program (a release zip up to 0.3.4) it is copied; else the pinned release is downloaded and checked
                    match mods::loader_beside() {
                        Some(f) => drop(mods::install_loader(&self.mods_root, &f)?),
                        None => drop(mods::write_loader(&self.mods_root, &mods::fetch_loader()?)?),
                    }
                } else {
                    self.loader_from(body)?;
                }
                ok_json(self.loader())
            }
            ("GET", "/api/refs") => {
                // entries that mention this one (refs index; empty when there is none)
                let mut out = Vec::new();
                let users: Vec<String> = match crate::refs::query(self.ctx, &self.game, p.trim_start_matches('/'), false, &mut out) {
                    Ok(()) => String::from_utf8_lossy(&out).lines().filter_map(|l| l.strip_prefix("used by  ")).map(|l| l.rsplit_once("  (").map_or(l, |x| x.0).to_string()).collect(),
                    Err(_) => Vec::new(),
                };
                ok_json(json!(users))
            }
            ("POST", "/api/stage") => ok_json(self.stage(p, q.get("as").map(String::as_str).unwrap_or(""), body)?),
            ("POST", "/api/entity") => ok_json(self.entity(p, &q)?),
            ("POST", "/api/unstage") => ok_json(self.unstage(q.get("f").map(String::as_str).unwrap_or(""))?),
            ("POST", "/api/uninstall") => ok_json(self.uninstall(q.get("name").map(String::as_str).unwrap_or(""))?),
            ("POST", "/api/build") => {
                let f = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
                ok_json(self.build(Some(f("name")).filter(|n| !n.is_empty()).unwrap_or("gui-mod"), f("version"), f("author"), f("description"))?)
            }
            ("POST", "/api/order") => {
                let to = q.get("to").and_then(|t| t.parse().ok()).context("to: a number")?;
                ok_json(self.order(q.get("name").map(String::as_str).unwrap_or(""), to)?)
            }
            // a tile's world data (/world/<tile>/<kind>) comes as a model, so the model view draws it
            ("GET", "/api/glb") if p.starts_with("/world/") => self.world_glb(p),
            ("GET", "/api/glb") => self.glb(p),
            // the terrain tiles the World tab offers
            ("GET", "/api/world") => ok_json(self.tiles()),
            ("GET", "/api/search") => ok_json(self.search(q.get("q").map(String::as_str).unwrap_or(""))),
            ("POST", "/api/job") => ok_json(self.start_job(q.get("kind").map(String::as_str).unwrap_or(""), q.get("other").map(String::as_str))?),
            ("GET", "/api/jobs") => ok_json(self.jobs()),
            // the world map's index (vicerpf map build), as it is: the page reads it
            ("GET", "/api/map") => match crate::map::index_path().filter(|p| p.is_file()) {
                Some(p) => Ok(Reply { status: "200 OK", kind: "application/octet-stream", body: std::fs::read(p)?, name: None }),
                None => bail!("no map index yet: Tools, Build map index (vicerpf map build <game>)"),
            },
            // how many names the list holds (0: none yet, entries show as hashes)
            ("GET", "/api/names") => ok_json(json!({ "n": self.ctx.names.len() })),
            ("GET", "/api/joaat") => ok_json(json!(q.get("h").and_then(|h| u32::from_str_radix(h.trim_start_matches("0x"), 16).ok()).and_then(|h| self.dict.get(&h).cloned()))),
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
                None => {
                    // what arrives, not what the header declares, takes the memory
                    let mut body = Vec::new();
                    r.by_ref().take(len as u64).read_to_end(&mut body)?;
                    ensure!(body.len() == len, "request cut short");
                    self.route(&method, &target, &body)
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

/// One line of a request's head, at most 16 KB (read before the gate, so it takes only so much memory from whoever is connected).
fn head_line(r: &mut impl BufRead, line: &mut String) -> Result<usize> {
    let n = r.by_ref().take(16 << 10).read_line(line)?;
    ensure!(n < 16 << 10 || line.ends_with('\n'), "request line too long");
    Ok(n)
}

/// A name Windows takes for another: a trailing dot or space is dropped (`x.` is `x`), and a device name (`CON`, `COM1`, `nul.txt`)
/// is the device. Refused on every system: the staged folder becomes a mod folder that is used on Windows.
fn aliased(c: &str) -> bool {
    let stem = c.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
    device || c.ends_with(['.', ' '])
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const DDS: &[u8] = b"DDS ";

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
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: a window double-clicked has no console to show it in
        }
        let mut child = cmd.spawn().context("starting vicerpf for the job")?;
        let log = Arc::new(Mutex::new(vec![format!("vicerpf {}", args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" "))]));
        for out in [child.stdout.take().map(|o| Box::new(o) as Box<dyn Read + Send>), child.stderr.take().map(|o| Box::new(o) as Box<dyn Read + Send>)].into_iter().flatten() {
            let log = log.clone();
            std::thread::spawn(move || keep_lines(out, &log));
        }
        Ok(Job { id, kind: kind.to_string(), child: Mutex::new(child), log, ended: Mutex::new(None), stopped: Default::default() })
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
        json!({ "lines": lines, "next": next, "running": self.running() })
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

/// The most a request to a route may send: a file to stage, or a loader to copy; the rest take no body.
fn body_cap(method: &str, target: &str) -> usize {
    match (method, target.split('?').next().unwrap_or("")) {
        ("POST", "/api/stage") => 1 << 30,
        ("POST", "/api/loader") => 1 << 24,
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

/// How the page is shown.
#[derive(Clone, Copy, PartialEq)]
pub enum Open {
    Window,
    Browser,
    No,
}

pub fn run(ctx: &Ctx, game: &Path, exe: &Path, names: Option<PathBuf>, work: Option<PathBuf>, mods_root: PathBuf, open: Open) -> Result<()> {
    eprintln!("reading the archives of {} ...", game.display());
    // a plugin this window runs can read the package itself: `"$VICERPF_BIN" cat "$VICERPF_GAME/<archive>/<entry>"`
    std::env::set_var("VICERPF_GAME", game);
    std::env::set_var("VICERPF_EXE", exe);
    if let Ok(me) = std::env::current_exe() {
        std::env::set_var("VICERPF_BIN", me);
    }
    // a vehicle's model comes with its wheels, which convert finds in the game folder
    let _ = convert::GAME.set(game.to_path_buf());
    let mut tree = Tree::build(ctx, game)?;
    // the texture stores, at their paths in the game folder
    let mut stores = Vec::new();
    let mut dirs = vec![game.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for p in std::fs::read_dir(&d)?.flatten().map(|e| e.path()) {
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttpf")) {
                let rel = p.strip_prefix(game).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                tree.add(&rel, STORE, stores.len(), p.metadata()?.len());
                stores.push(p);
            }
        }
    }
    let work = match work {
        Some(w) => w,
        None => std::env::var_os("LOCALAPPDATA").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))).context("no data folder: give --work")?.join("vicerpf").join("gui-work"),
    };
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let token = new_token();
    let page = PAGE.replace("__TOKEN__", &token);
    let app = App { ctx, game: game.to_path_buf(), exe: exe.to_path_buf(), names, jobs: Mutex::new(Vec::new()), tree, work, mods_root, dict: convert::dictionary(&ctx, exe), cache: Mutex::new(Vec::new()), stores, store: Mutex::new(None), port, token, page, install: Mutex::new(()), credits: credits() };
    let url = format!("http://127.0.0.1:{port}/");
    println!("vicerpf gui at {url} (staged changes in {})", app.work.display());
    std::thread::scope(|scope| -> Result<()> {
        let app = &app;
        scope.spawn(move || {
            for s in listener.incoming().flatten() {
                scope.spawn(move || app.handle(s));
            }
        });
        match open {
            Open::Window => window(&url),
            Open::Browser => open_browser(&url),
            Open::No => {
                // for a program that runs this as its backend (the native app): the token its calls carry
                println!("token {}", app.token);
                println!("Ctrl+C stops");
                loop {
                    std::thread::park();
                }
            }
        }
    })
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

#[cfg(any(windows, target_os = "macos"))]
fn window(url: &str) -> Result<()> {
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoop};
    let event_loop = EventLoop::new();
    let builder = tao::window::WindowBuilder::new().with_title("vicerpf").with_window_icon(window_icon()).with_inner_size(tao::dpi::LogicalSize::new(1400.0, 900.0));
    // on Windows the title bar's icon is the window icon, and the taskbar's is set apart
    #[cfg(windows)]
    let builder = tao::platform::windows::WindowBuilderExtWindows::with_taskbar_icon(builder, window_icon());
    let window = builder.build(&event_loop)?;
    let _view = wry::WebViewBuilder::new().with_url(url).build(&window)?;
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
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            std::process::exit(0);
        }
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn window(url: &str) -> Result<()> {
    open_browser(url)
}

fn open_browser(url: &str) -> Result<()> {
    let cmd = if cfg!(windows) { ("cmd", vec!["/C", "start", "", url]) } else if cfg!(target_os = "macos") { ("open", vec![url]) } else { ("xdg-open", vec![url]) };
    let _ = std::process::Command::new(cmd.0).args(cmd.1).status();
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
        ctx.names = vicerpf_core::names::Names::load(vicerpf_core::names::Names::default_path()).unwrap();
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
        // the native app (whose texts these are), and the server for what it sends to be shown (why a pack has no name)
        let page = concat!(include_str!("../app/src/main.rs"), include_str!("../app/src/browse.rs"), include_str!("../app/src/map.rs"), include_str!("../app/src/sound.rs"), include_str!("../app/src/changes.rs"), include_str!("../app/src/tools.rs"), include_str!("../app/src/model.rs"), include_str!("../app/src/world.rs"), include_str!("gui.rs"));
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
    fn a_job_runs_only_what_the_server_puts_together() {
        let (g, w, m) = (Path::new("G"), Path::new("W"), Path::new("M"));
        let a = |k: &str, o: Option<&Path>| job_args(k, g, w, m, o).map(|v| v.iter().map(|s| s.to_string_lossy().into_owned()).collect::<Vec<_>>());
        assert_eq!(a("verify-deep", None).unwrap(), ["verify", "G", "--deep"]);
        assert_eq!(a("diff", Some(Path::new("Old"))).unwrap(), ["diff", "Old", "G"]);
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
        for (m, t) in [("POST", "/api/unstage?f=x"), ("POST", "/api/build"), ("POST", "/api/uninstall?name=x"), ("GET", "/api/raw?p=/x"), ("GET", "/"), ("POST", "/api/stage/../loader")] {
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
}
