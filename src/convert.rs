//! `vicerpf convert`: entries to formats other tools read, with decoders that exist already.
//!
//! - PSIN (compiled game data) to XML, with forge9's parser (src/psin.rs): the document when the
//!   entry is a binary-XML DOM, else its schema (structs, members, enums). Names are resolved through
//!   the joaat hashes of the executable's strings.
//! - RBF0 files (menu and HUD layouts, credits) to XML (src/rbf.rs).
//! - Text tables (data/lang) to JSON: label hash -> text (src/texttable.rs); other PSO resources
//!   (`0DRP` at +0x10) to XML as PSIN data (src/pso.rs).
//! - Texture dictionaries (`.ztd`) to one PNG per texture, or a DDS of every level for the formats without
//!   a PNG form (BC2, BC6H, the floats DXGI 10 and 41) and with `--dds` (src/texture.rs, with bcpack-rs);
//!   RDS5 texture stores (`.ttpf`, loose files) likewise, through src/ttpf.rs and bcpack-rs, one texture
//!   of a store when the path names it (`<store>.ttpf/<texture>`).
//! - Effect databases (`.fxdb`) to JSON: effects, their techniques, passes and parameters, and the
//!   shaders with their bindings (src/fxdb.rs).
//! - AWC audio to Ogg Opus, one file per sound or music channel, without re-encoding (src/awc.rs).
//! - Drawables, drawable dictionaries and fragments (`.zdr`, `.zdd`, `.zft`) to glTF binary, with their
//!   diffuse textures from the texture stores beside the executable, and a vehicle fragment's paint
//!   colour from the vehicle's metadata (src/vehicle.rs); vertex buffer dictionaries (`.zvert`) to
//!   glTF points (src/model.rs). `--join` writes the models a pattern names into one glTF on the bones
//!   of the entry `--skeleton` names: a ped's parts on the ped's skeleton.

use crate::psin::{Dict, PsinContainer};
use crate::{awc, model, texttable, texture, Ctx};
use anyhow::{ensure, Context, Result};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use vicerpf_core::{hash, names, rpf::Archive};

/// joaat -> string, for every string of the executable that could be a name.
pub fn joaat_names(exe: &Path) -> Result<HashMap<u32, String>> {
    let data = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    let mut map = HashMap::new();
    names::tokens(&data, |t| {
        if t.len() < 64 && !t.contains(' ') {
            map.entry(hash::joaat(t)).or_insert_with(|| t.to_string());
        }
    });
    Ok(map)
}

fn xml_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The XML of a PSIN entry.
pub fn psin_xml(data: &[u8], dict: &Dict) -> Result<String> {
    if let Some(x) = crate::pso::to_xml(data, 0, dict)? {
        return Ok(x);
    }
    let c = PsinContainer::parse(data)?;
    if let Some(dom) = &c.dom {
        return Ok(dom.to_xml(dict));
    }
    let name = |h: u32| xml_attr(&(dict.0)(h).unwrap_or_else(|| format!("0x{h:08X}")));
    let mut x = String::from("<?xml version=\"1.0\"?>\n<!-- PSIN schema: the instance data is not decoded -->\n<psin>\n");
    for s in &c.structs {
        let _ = writeln!(x, "  <struct name=\"{}\" size=\"{}\">", name(s.name_hash), s.size);
        for m in &s.members {
            let _ = writeln!(x, "    <member name=\"{}\" offset=\"{}\" type=\"{}\" />", name(m.name_hash), m.offset, m.type_code);
        }
        x.push_str("  </struct>\n");
    }
    for e in &c.enums {
        let _ = writeln!(x, "  <enum name=\"{}\">", name(e.name_hash));
        for (v, n) in &e.values {
            let _ = writeln!(x, "    <value name=\"{}\" value=\"{v}\" />", name(*n as u32));
        }
        x.push_str("  </enum>\n");
    }
    x.push_str("</psin>\n");
    Ok(x)
}

/// Whether `data` is a PSO resource that is not a text table: `convert` writes its data as XML.
pub fn pso_resource(data: &[u8]) -> bool {
    texttable::is_table(data) && !matches!(texttable::entries(data), Ok(Some(_)))
}

/// An error for what vicerpf does not read (a limit the README states): `convert` says it as not
/// converted, with this reason, and does not count it as failed.
#[derive(Debug)]
pub struct NotRead(pub &'static str);

impl std::fmt::Display for NotRead {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("not converted")
    }
}

impl std::error::Error for NotRead {}

#[derive(Default)]
struct Count {
    xml: usize,
    json: usize,
    png: usize,
    dds: usize,
    opus: usize,
    wav: usize,
    glb: usize,
    asm: usize,
    /// script programs as C-like text
    c: usize,
    plugin: usize,
    skipped: usize,
    /// of the skipped: why, for what vicerpf does not read
    not_read: std::collections::BTreeMap<&'static str, usize>,
    failed: usize,
}

impl Count {
    /// `err` said on stderr under `what`, and counted as not converted when it is a NotRead, else as failed.
    fn miss(&mut self, what: &str, err: anyhow::Error) {
        eprintln!("{what}: {err:#}");
        match err.downcast_ref::<NotRead>() {
            Some(r) => {
                self.skipped += 1;
                *self.not_read.entry(r.0).or_default() += 1;
            }
            None => self.failed += 1,
        }
    }
}

fn write(p: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(p, bytes).with_context(|| format!("writing {}", p.display()))
}

/// `base` with `ext` added to its file name.
fn with_ext(base: &Path, ext: &str) -> PathBuf {
    let mut s = base.as_os_str().to_owned();
    s.push(".");
    s.push(ext);
    PathBuf::from(s)
}

/// For the MCP server: one entry converted under `base`, and what was written.
pub fn entry_to(ctx: &Ctx, data: &[u8], name: &str, virt: u64, base: &Path, dict: &Dict) -> Result<String> {
    let mut n = Count::default();
    entry(ctx, data, name, virt, base, dict, false, false, None, &mut n)?;
    Ok(format!("{} XML, {} JSON, {} PNG, {} DDS, {} Opus, {} WAV, {} glTF, {} script listings, {} by plugins written under {}", n.xml, n.json, n.png, n.dds, n.opus, n.wav, n.glb, n.asm, n.plugin, base.display()))
}

/// One entry: what it converts to, written under `base` (its own path in the output folder); of a
/// texture dictionary, with `only`, just that texture (its name, without case).
#[allow(clippy::too_many_arguments)]
fn entry(ctx: &Ctx, data: &[u8], name: &str, virt: u64, base: &Path, dict: &Dict, dds_too: bool, wav: bool, only: Option<&str>, n: &mut Count) -> Result<()> {
    use vicerpf_core::plugin::Converter;
    let pf = ctx.exe.platform;
    if let Some(p) = ctx.plugins.iter().find(|p| p.handles(name, data)) {
        write(&with_ext(base, p.ext()), &p.convert(name, data)?)?;
        n.plugin += 1;
    } else if data.starts_with(b"PSIN") {
        write(&with_ext(base, "xml"), psin_xml(data, dict)?.as_bytes())?;
        n.xml += 1;
    } else if crate::script::is_program(data) {
        write(&with_ext(base, "asm"), crate::script::disassemble(data, crate::script::named())?.as_bytes())?;
        n.asm += 1;
    } else if crate::fxdb::is_fxdb(data) {
        write(&with_ext(base, "json"), serde_json::to_string_pretty(&crate::fxdb::to_json(&crate::fxdb::parse(data)?, dict))?.as_bytes())?;
        n.json += 1;
    } else if data.starts_with(crate::rbf::MAGIC) {
        write(&with_ext(base, "xml"), crate::rbf::to_xml(data)?.as_bytes())?;
        n.xml += 1;
    } else if texttable::is_table(data) {
        match texttable::entries(data) {
            Ok(Some(list)) if !list.is_empty() => {
                let map: serde_json::Map<String, serde_json::Value> =
                    list.into_iter().map(|(k, v)| ((dict.0)(k).unwrap_or_else(|| format!("0x{k:08X}")), v.into())).collect();
                write(&with_ext(base, "json"), serde_json::to_string_pretty(&map)?.as_bytes())?;
                n.json += 1;
            }
            Ok(Some(_)) => n.skipped += 1,
            // a PSO resource of another kind: its data as XML, as a PSIN file's
            _ => match crate::pso::to_xml(data, virt, dict)? {
                Some(x) => {
                    write(&with_ext(base, "xml"), x.as_bytes())?;
                    n.xml += 1;
                }
                None => n.skipped += 1,
            },
        }
    } else if name.ends_with(&pf.ext("td")) && virt > 0 {
        let mut texs = texture::dictionary(pf, data, virt as usize)?;
        if let Some(stem) = only {
            texs.retain(|t| t.name.eq_ignore_ascii_case(stem) || crate::safe(&t.name).eq_ignore_ascii_case(stem));
            ensure!(!texs.is_empty(), "{name} has no texture {stem}");
        }
        for t in texs {
            let slices = match texture::slices(&t) {
                Ok(b) => b,
                Err(err) => {
                    n.miss(&format!("{name}/{}", t.name), err);
                    continue;
                }
            };
            let file = base.join(crate::safe(&t.name));
            if let Err(err) = crate::claim(&file, &format!("{name}/{}", t.name)) {
                eprintln!("{name}/{}: {err:#}", t.name);
                n.failed += 1;
                continue;
            }
            // one file a texture: `mod pack` refuses a PNG and a DDS of one texture in one folder
            // an array or cube maps: one DDS of every slice, a PNG would show one
            match (dds_too || slices.len() > 1, texture::png(&t, &slices[0][0])) {
                (false, Ok(png)) => {
                    write(&with_ext(&file, "png"), &png)?;
                    n.png += 1;
                }
                _ => {
                    write(&with_ext(&file, "dds"), &texture::dds_slices(&t, &slices))?;
                    n.dds += 1;
                }
            }
        }
    } else if ["dr", "dd", "ft", "vert"].iter().any(|x| name.ends_with(&pf.ext(x))) && virt > 0 {
        let mut ds = if name.ends_with(&pf.ext("vert")) { model::vertex_sets(data, virt as usize)? } else { model::drawables(data, virt as usize)? };
        if ds.is_empty() {
            n.skipped += 1;
            return Ok(());
        }
        // a vehicle's rims and tyres are models of their own: they go into the same file, after its own drawables
        let own = ds.len();
        if let Some(g) = GAME.get() {
            ds.extend(crate::vehicle::wheels_of(&ctx.exe, g, name, data, virt as usize, &ds, &ctx.names));
        }
        glb(ctx, ds, name.rsplit('/').next().unwrap_or(name), base, dict, Some((data, virt as usize, own)))?;
        n.glb += 1;
    } else if (name.ends_with(&pf.ext("bn")) || name.ends_with(&pf.ext("nv"))) && virt > 0 {
        // collision and navmeshes: their triangles, in the world's place (src/bound.rs, src/navmesh.rs)
        let stem = name.rsplit('/').next().unwrap_or(name);
        let parts = if name.ends_with(&pf.ext("bn")) {
            crate::world::collision(stem, crate::bound::meshes(data, virt as usize)?, 0)
        } else {
            vec![crate::world::navmesh(stem.to_string(), crate::navmesh::read(data, virt as usize)?, crate::world::palette(0))]
        };
        write(&with_ext(base, "glb"), &crate::world::glb(stem, parts)?)?;
        n.glb += 1;
    } else if name.ends_with(&pf.ext("hdat")) && data.starts_with(b"PAMH") {
        // a tile of the height map: its highest heights as grey (src/heightmap.rs)
        write(&with_ext(base, "png"), &crate::heightmap::png(&crate::heightmap::read(data)?)?)?;
        n.png += 1;
    } else if data.starts_with(b"ADAT") {
        let streams = awc::streams(data)?;
        let mut undecoded = None;
        for (i, s) in streams.iter().enumerate() {
            let pcm = s.codec == 0x00;
            if s.packets.is_empty() && s.pcm.is_empty() {
                if s.codec != 0x0B {
                    undecoded.get_or_insert(s.codec);
                }
                continue;
            }
            let ext = if pcm || wav { "wav" } else { "opus" };
            let file = if streams.len() == 1 { with_ext(base, ext) } else { base.join(format!("{i:03}_{:08x}.{ext}", s.hash)) };
            if pcm {
                write(&file, &awc::wav(s)?)?;
                n.wav += 1;
            } else if wav {
                // Opus decoded at 48 kHz, its pre-skip left out, to the samples the header gives
                let ch = if s.packets.first().is_some_and(|p| p[0] & 4 != 0) { 2 } else { 1 };
                let pcm = crate::sound::decode_opus(&s.packets, ch)?;
                let skip = (awc::PRE_SKIP as usize * ch).min(pcm.len());
                let end = s.samples.map_or(pcm.len(), |k| (skip + k as usize * ch).min(pcm.len()));
                let samples = pcm[skip..end].iter().map(|&v| v as f32 / 32768.0).collect();
                write(&file, &crate::sound::wav16(&crate::sound::Pcm { samples, channels: ch, rate: 48_000 }))?;
                n.wav += 1;
            } else {
                write(&file, &awc::ogg_opus(s)?)?;
                n.opus += 1;
            }
        }
        // the rest of the pack is written; the entry is said as not converted, so the codec is not missed
        if let Some(c) = undecoded {
            let why = format!("AWC codec 0x{c:02X} is not decoded{}: only Opus (0x0B) and 16-bit PCM (0x00) are", if c == 2 { " (an impulse response in frequency-domain blocks, not samples)" } else { "" });
            return Err(anyhow::Error::new(NotRead("sounds of a codec vicerpf does not decode")).context(why));
        }
    } else {
        n.skipped += 1;
    }
    Ok(())
}

/// The drawables as `<base>.glb`, with their textures from the stores. `frag` is a single entry's
/// decoded bytes, virtual size and count of its own drawables (the rest are its wheels): a vehicle
/// fragment's glass and paint are found from them.
fn glb(ctx: &Ctx, mut ds: Vec<model::Drawable>, name: &str, base: &Path, dict: &Dict, frag: Option<(&[u8], usize, usize)>) -> Result<()> {
    // a bone that a model names by hash alone: its name when the executable's strings have it
    for b in ds.iter_mut().flat_map(|d| &mut d.bones).filter(|b| b.name.is_empty()) {
        b.name = (dict.0)(b.hash).unwrap_or_default();
    }
    let mut stores = STORES.lock().unwrap();
    let game = GAME.get().cloned();
    let mut tex = |h: u64| game.as_ref().and_then(|g| stores.get_or_insert_with(|| open_stores(&ctx.exe, g)).png(h));
    let mut glb = model::glb(&crate::safe(name), &ds, &mut tex)?;
    if let (Some(g), Some((data, virt, own))) = (&game, frag) {
        glb = crate::vehicle::painted(&ctx.exe, g, name, data, virt, &ds[..own], glb);
    }
    write(&with_ext(base, "glb"), &glb)
}

/// Every drawable (`.zdr`) of the archive `a` in one glTF, `<out>/<name>.glb`: an interior's models, laid out as the
/// interior has them, for its picture. Returns how many models went in.
pub fn all_models(ctx: &Ctx, exe: &Path, a: &Archive, name: &str, out: &Path) -> Result<usize> {
    if let Some(g) = exe.parent() {
        let _ = GAME.set(g.to_path_buf());
    }
    let names = joaat_names(exe)?;
    let lookup = |h: u32| names.get(&h).cloned();
    let (mut ds, mut n) = (Vec::new(), 0);
    for e in a.entries.iter().filter(|e| e.virt > 0 && ctx.name(e).ends_with(&ctx.exe.platform.ext("dr"))) {
        // a model vicerpf does not read is left out of the picture
        if let Ok(d) = a.read(&ctx.exe, e).and_then(|d| model::drawables(&d, e.virt as usize)) {
            n += 1;
            ds.extend(d);
        }
    }
    ensure!(!ds.is_empty(), "{} has no model vicerpf reads", a.label);
    glb(ctx, ds, name, &out.join(name), &Dict(&lookup), None)?;
    Ok(n)
}

/// `--join`: the models of `a` whose name matches one of `patterns`, in one glTF named after the first
/// entry the first pattern matched, on the bones of the entry `skeleton` (a ped's parts on the fragment that holds the ped's
/// skeleton). A pattern with a `/` or `\` is `<archive>/<pattern>`: parts of another archive (a ped's
/// arms are in metapeds_hand.rpf). A pattern that matches no model is refused. A shader that names no
/// base colour of its own gets the part's albedo (`model::part_albedo`).
fn joined(ctx: &Ctx, a: &Archive, patterns: &[String], skeleton: &str, out: &Path, dict: &Dict) -> Result<()> {
    let (sa, se) = ctx.open(skeleton)?;
    let se = se.with_context(|| format!("{skeleton} is an archive, not an entry"))?;
    let bones = model::drawables(&sa.read(&ctx.exe, &se)?, se.virt as usize)?.into_iter().map(|d| d.bones).find(|b| b.iter().any(|b| b.parent.is_some())).with_context(|| format!("{skeleton} holds no skeleton (no bone with a parent)"))?;
    let (here, dirs) = by_archive(patterns);
    let mut others = Vec::new();
    for (dir, globs) in dirs {
        let (o, e) = ctx.open(dir)?;
        ensure!(e.is_none(), "--join {dir}/{}: {dir} is an entry, not an archive", globs[0].1);
        others.push((o, globs));
    }
    let groups: Vec<(&Archive, &[(usize, &str)])> = std::iter::once((a, &here[..])).chain(others.iter().map(|(o, g)| (o, &g[..]))).collect();
    let (mut matched, mut taken) = (vec![false; patterns.len()], std::collections::HashSet::new());
    let game = GAME.get().cloned();
    // joined, not formatted: a relative entry path gives the executable an empty parent folder
    let kits = game.as_ref().and_then(|g| {
        let path = kits_file(g, &ctx.exe.platform.ext("mt"));
        let got = ctx.open(&path).and_then(|(k, e)| k.read(&ctx.exe, &e.context("it is an archive")?));
        got.map_err(|err| eprintln!("kits: {err:#}: the parts that need the kits' base colours come out without them")).ok()
    });
    let (own, mut parts) = (bones.len(), Vec::new());
    // the first entry the first pattern matched names the file; the entries a part was taken from; the stand-in boxes left out
    let (mut first, mut took, mut boxes) = (None, Vec::new(), Vec::new());
    let mut stores = STORES.lock().unwrap();
    for &(a, globs) in &groups {
        let file = std::fs::canonicalize(&a.path).unwrap_or_else(|_| a.path.clone());
        for e in a.entries.iter().filter(|e| !a.is_archive(e) && e.virt > 0) {
            let name = ctx.name(e);
            if !["dr", "dd", "ft"].iter().any(|x| name.ends_with(&ctx.exe.platform.ext(x))) {
                continue;
            }
            let hits: Vec<usize> = globs.iter().filter(|(_, p)| crate::glob(p, &name)).map(|&(i, _)| i).collect();
            hits.iter().for_each(|&i| matched[i] = true);
            // an entry once, however many patterns or names of its archive reach it
            if hits.is_empty() || !taken.insert((file.clone(), a.base + e.offset)) {
                continue;
            }
            if hits.contains(&0) {
                first.get_or_insert_with(|| name.clone());
            }
            let data = a.read(&ctx.exe, e).with_context(|| format!("{}/{name}", a.label))?;
            let ds = model::drawables(&data, e.virt as usize).with_context(|| format!("{}/{name}", a.label))?;
            let before = parts.len();
            let (kit, set) = (kits.as_ref().and_then(|k| model::kit_albedo(k, &name, &data)), model::part_albedo(&name, &data));
            for (k, mut d) in ds.into_iter().enumerate() {
                if model::is_stand_in_box(&d) {
                    boxes.push(name.clone());
                    continue;
                }
                if let Some(s) = game.as_ref().map(|g| stores.get_or_insert_with(|| open_stores(&ctx.exe, g))) {
                    // a shader's own texture first; the kit's only where the shader has a DiffuseTex
                    // (the game sets it by that name: 0x140293E90), so not on the material shaders,
                    // whose kit base colour is a black stand-in; else the texture set's
                    for t in d.diffuse.iter_mut().filter(|t| !t.is_some_and(|h| s.holds(h))) {
                        *t = t.and(kit).filter(|&h| s.holds(h)).or(set).or(*t);
                    }
                }
                parts.push(model::Drawable { name: format!("{}_{k}", crate::safe(&name)), ..d });
            }
            if parts.len() > before {
                took.push(name);
            }
        }
    }
    drop(stores);
    // a pattern that matches nothing is refused: the ped would come out without that part
    let missed: Vec<String> = groups.iter().flat_map(|(a, g)| g.iter().filter(|(i, _)| !matched[*i]).map(|(_, p)| format!("no model of {} matches {p}", a.label))).collect();
    ensure!(missed.is_empty(), "--join: {}", missed.join("; "));
    if !boxes.is_empty() {
        eprintln!("left out {} stand-in boxes (half a metre wide at the origin: what the ped archives hold for a hair or an accessory they do not draw as a model): {}", boxes.len(), boxes.join(", "));
    }
    ensure!(!parts.is_empty(), "the models {} matches hold no drawable", patterns.join(" or "));
    eprintln!("joined {} parts: {}", took.len(), took.join(", "));
    let ds = model::join(bones, parts)?;
    if ds[0].bones.len() > own {
        eprintln!("{} bones of the parts are not in {skeleton}: they stay where the parts put them", ds[0].bones.len() - own);
    }
    let mut base = out.to_path_buf();
    base.extend(a.label.split('/').chain(first.as_deref().unwrap_or_default().split('/')).map(crate::safe));
    glb(ctx, ds, first.as_deref().unwrap_or_default(), &base, dict, None)
}

/// The kits file under the game folder `g`, the executable's: empty when the path given was relative.
fn kits_file(g: &Path, mt: &str) -> String {
    g.join(format!("packs.rpf/packs/base/data/character_kits_streamed{mt}")).to_string_lossy().into_owned()
}

/// `--join` patterns by archive, as (pattern number, glob): the base archive's, and each other archive's,
/// a pattern `<archive>/<glob>` being cut at its last `/` or `\` (a Windows path), one archive once.
fn by_archive(patterns: &[String]) -> (Vec<(usize, &str)>, Vec<(&str, Vec<(usize, &str)>)>) {
    let (mut here, mut others) = (Vec::new(), Vec::<(&str, Vec<(usize, &str)>)>::new());
    for (i, p) in patterns.iter().enumerate() {
        match p.rsplit_once(['/', '\\']) {
            None => here.push((i, p.as_str())),
            Some((dir, glob)) => match others.iter_mut().find(|o| o.0 == dir) {
                Some(o) => o.1.push((i, glob)),
                None => others.push((dir, vec![(i, glob)])),
            },
        }
    }
    (here, others)
}

/// The game folder (the executable's), whose texture stores models take their textures from.
pub(crate) static GAME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
static STORES: std::sync::Mutex<Option<model::Stores>> = std::sync::Mutex::new(None);

/// The texture stores beside the executable, and the duplicates tables (`ttdb/globalduplicates.ztdup`)
/// of textures.rpf and the packs' archives: textures the models name by a hash the stores lack.
fn open_stores(exe: &vicerpf_core::exe::Exe, game: &Path) -> model::Stores {
    let mut stores = model::Stores::open(game);
    let name = hash::name64(&format!("ttdb/globalduplicates{}", exe.platform.ext("tdup")));
    let packs = std::fs::read_dir(game.join("pack")).into_iter().flatten().flatten().flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten().map(|f| f.path()));
    for p in std::iter::once(game.join("textures.rpf")).chain(packs).filter(|p| p.extension().is_some_and(|x| x == "rpf")) {
        let Ok(a) = Archive::open(exe, &p) else { continue };
        let Some(e) = a.entries.iter().find(|e| e.name == name) else { continue };
        if let Err(err) = a.read(exe, e).and_then(|d| stores.duplicates(&d)) {
            eprintln!("{}: {err:#}", p.display());
        }
    }
    stores
}

/// The textures of a loose RDS5 store (`.ttpf`), or the one `only` names (a name or 16 hex digits), as
/// a dictionary's: PNG, or DDS with `dds_too` or when there is no PNG form.
fn store(path: &Path, only: Option<&str>, out: &Path, names: &vicerpf_core::names::Names, dds_too: bool, n: &mut Count) -> Result<()> {
    let st = crate::ttpf::Store::open(path).with_context(|| format!("reading {}", path.display()))?;
    let dir = out.join(crate::safe(&path.file_name().unwrap_or_default().to_string_lossy()));
    let textures: Vec<_> = match only {
        Some(stem) => vec![st.find(stem).with_context(|| format!("{} has no texture {stem}", path.display()))?],
        None => st.textures.iter().collect(),
    };
    let up = std::cell::OnceCell::new();
    for t in textures {
        let name = only.map(crate::safe).unwrap_or_else(|| crate::texlabels::stem(t.hash, names.get(t.hash)));
        match store_texture(&st, t, &up, dds_too) {
            Ok((ext, bytes)) => {
                write(&with_ext(&dir.join(&name), ext), &bytes)?;
                if ext == "png" { n.png += 1 } else { n.dds += 1 }
            }
            Err(err) => n.miss(&format!("{}/{name}", path.display()), err),
        }
    }
    Ok(())
}

type Upstream = std::cell::OnceCell<std::result::Result<(bcpack::ttpf::Store, Vec<bcpack::ttpf::Texture>), String>>;

/// One texture of a store as `convert` writes it: its extension and bytes. `up` is the store as bcpack-rs
/// reads it, opened at the first array or cube map.
fn store_texture(st: &crate::ttpf::Store, t: &bcpack::ttpf::Texture, up: &Upstream, dds_too: bool) -> Result<(&'static str, Vec<u8>)> {
    if t.array_size > 1 || t.is_cube() {
        // every slice in one DDS: a PNG would show one of them. bcpack-rs reads Xbox stores only
        if st.is_plain() {
            return st.plain_slices_dds(t).map(|dds| ("dds", dds));
        }
        let up = up.get_or_init(|| st.upstream().map_err(|e| e.to_string())).as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
        return match crate::ttpf::slices_dds(up, t.hash) {
            Ok(dds) => Ok(("dds", dds)),
            // bcpack-rs lays out block formats only: an array or cube maps of pixels go through texture.rs
            Err(err) => st.array_slices(t).map(|(tex, slices)| ("dds", texture::dds_slices(&tex, &slices))).map_err(|e| e.context(format!("{err:#}"))),
        };
    }
    let png = (!dds_too).then(|| st.png(t));
    if let Some(Ok(png)) = png {
        return Ok(("png", png));
    }
    match st.texture(t).and_then(|(tex, _)| Ok(texture::dds(&tex, &texture::levels(&tex)?))) {
        Ok(dds) => Ok(("dds", dds)),
        // the PNG's error says more, when there is one
        Err(err) => Err(png.and_then(Result::err).unwrap_or(err)),
    }
}

pub fn run(ctx: &Ctx, exe: &Path, path: &str, out: &Path, recursive: bool, dds_too: bool, wav: bool, join: Option<(&[String], &str)>) -> Result<()> {
    if let Some(g) = exe.parent() {
        let _ = GAME.set(g.to_path_buf());
    }
    let mut n = Count::default();
    if path.to_ascii_lowercase().ends_with(".ttpf") && Path::new(path).is_file() {
        ensure!(join.is_none(), "--join takes an archive: {path} is a texture store");
        store(Path::new(path), None, out, &ctx.names, dds_too, &mut n)?;
        return report(ctx, &n);
    }
    if let Some((file, stem)) = path.rsplit_once(['/', '\\']).filter(|(f, _)| f.to_ascii_lowercase().ends_with(".ttpf") && Path::new(f).is_file()) {
        ensure!(join.is_none(), "--join takes an archive: {path} is a texture of a store");
        // `<hash>.dds` asks for the DDS, as --dds does
        let dds = dds_too || stem.to_ascii_lowercase().ends_with(".dds");
        let stem = stem.rsplit_once('.').filter(|x| ["png", "dds"].contains(&x.1.to_ascii_lowercase().as_str())).map_or(stem, |x| x.0);
        store(Path::new(file), Some(stem), out, &ctx.names, dds, &mut n)?;
        return report(ctx, &n);
    }
    let names = dictionary(ctx, exe);
    let lookup = |h: u32| names.get(&h).cloned();
    let dict = Dict(&lookup);
    // `<dictionary>.ztd/<texture>` (`.png` or `.dds` after it too): that texture alone, as of a store
    let mut only = None;
    let opened = match ctx.open(path) {
        Err(err) if err.is::<crate::NoEntry>() => match path.rsplit_once(['/', '\\']) {
            Some((d, stem)) if d.to_ascii_lowercase().ends_with(&ctx.exe.platform.ext("td")) && matches!(ctx.open(d), Ok((_, Some(_)))) => {
                let dds = stem.to_ascii_lowercase().ends_with(".dds");
                only = Some((stem.rsplit_once('.').filter(|x| ["png", "dds"].contains(&x.1.to_ascii_lowercase().as_str())).map_or(stem, |x| x.0), dds));
                ctx.open(d)?
            }
            _ => return Err(err),
        },
        r => r?,
    };
    let (a, e) = opened;
    let dds_too = dds_too || only.is_some_and(|o| o.1);
    if let Some((patterns, skeleton)) = join {
        ensure!(e.is_none(), "--join takes an archive: {path} is an entry");
        joined(ctx, &a, patterns, skeleton, out, &dict)?;
        n.glb += 1;
        return report(ctx, &n);
    }
    let mut jobs: Vec<(Archive, Vec<usize>)> = Vec::new();
    match e {
        Some(e) => {
            let i = a.entries.iter().position(|x| x.name == e.name && x.ty == e.ty).unwrap();
            jobs.push((a, vec![i]));
        }
        None => {
            let mut all = Vec::new();
            if recursive { ctx.nested_all(a, &mut all) } else { all.push(a) }
            for a in all {
                let idx = (0..a.entries.len()).collect();
                jobs.push((a, idx));
            }
        }
    }
    for (a, idx) in &jobs {
        // script programs also as C-like text, with the archive's other programs for calls, types and vtables
        if idx.iter().any(|&i| a.entries[i].ty == Some(SCRIPT) && !a.is_archive(&a.entries[i])) {
            match programs(ctx, a).and_then(|progs| {
                let consts = script_consts(ctx, exe);
                let pk = crate::decompile::Package::new(&progs, crate::script::named())?.with_consts(&consts);
                for &i in idx {
                    let e = &a.entries[i];
                    if e.ty != Some(SCRIPT) || a.is_archive(e) {
                        continue;
                    }
                    let name = ctx.name(e);
                    let mut base = out.to_path_buf();
                    for part in a.label.split('/').chain(name.split('/')) {
                        base.push(crate::safe(part));
                    }
                    match pk.program(&name, None) {
                        Ok(text) => {
                            write(&with_ext(&base, "c"), text.as_bytes())?;
                            n.c += 1;
                        }
                        Err(err) => n.miss(&format!("{}/{name}", a.label), err),
                    }
                }
                Ok(())
            }) {
                Ok(()) => {}
                Err(err) => n.miss(&a.label, err),
            }
        }
        for &i in idx {
            let e = &a.entries[i];
            if a.is_archive(e) {
                continue;
            }
            let Ok(data) = a.read(&ctx.exe, e) else { n.failed += 1; continue };
            let name = ctx.name(e);
            let mut base = out.to_path_buf();
            for part in a.label.split('/').chain(name.split('/')) {
                base.push(crate::safe(part));
            }
            if let Err(err) = crate::claim(&base, &format!("{}/{name}", a.label)).and_then(|_| entry(ctx, &data, &name, e.virt, &base, &dict, dds_too, wav, only.map(|o| o.0), &mut n)) {
                n.miss(&format!("{}/{name}", a.label), err);
            }
        }
    }
    report(ctx, &n)
}

/// Whether a string reads as a name (letters, digits and `_@.:-`, a letter among them, 3 to 63 bytes).
fn name_like(t: &str) -> bool {
    t.len() >= 3 && t.len() < 64 && t.bytes().any(|b| b.is_ascii_alphabetic()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"_@.:-".contains(&b))
}

/// joaat -> name for reading: the executable's strings (`joaat_names`) and every part and stem of the name list's
/// names. For what people read (convert's XML, the viewer, the decompiler); code that looks for a member by its
/// hash keeps `joaat_names`.
pub fn dictionary(ctx: &Ctx, exe: &Path) -> HashMap<u32, String> {
    let mut joaat = joaat_names(exe).unwrap_or_default();
    for n in ctx.names.all() {
        for part in n.split('/') {
            for t in [part, part.split('.').next().unwrap_or(part)] {
                if name_like(t) {
                    joaat.entry(hash::joaat(t)).or_insert_with(|| t.to_string());
                }
            }
        }
    }
    joaat
}

/// Names for the decompiler's constants (src/decompile.rs): `dictionary`'s names that read as names, and the English
/// text labels of `game`.
pub fn script_consts(ctx: &Ctx, exe: &Path) -> crate::decompile::Consts {
    let joaat: HashMap<u32, String> = dictionary(ctx, exe).into_iter().filter(|(_, t)| name_like(t)).collect();
    let mut labels = HashMap::new();
    {
        // a bare `game_scarlett_master.exe` (run from the game folder) has an empty parent: the game is `.`
        let game = exe.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        if let Ok((a, _)) = ctx.open(&format!("{}/data.rpf/data/lang/american_final.rpf", game.display())) {
            for e in a.entries.iter().filter(|e| !a.is_archive(e)) {
                if let Ok(Some(list)) = a.read(&ctx.exe, e).map_err(anyhow::Error::from).and_then(|d| if texttable::is_table(&d) { texttable::entries(&d) } else { Ok(None) }) {
                    labels.extend(list);
                }
            }
        }
    }
    crate::decompile::Consts { joaat, labels }
}

/// The file type of script programs (`.zscript`).
const SCRIPT: u8 = 89;

/// Every script program of archive `a`: its name and its bytes.
pub fn programs(ctx: &Ctx, a: &Archive) -> Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    for e in a.entries.iter().filter(|e| e.ty == Some(SCRIPT) && !a.is_archive(e)) {
        let d = a.read(&ctx.exe, e)?;
        if crate::script::is_program(&d) {
            out.push((ctx.name(e), d));
        }
    }
    Ok(out)
}

fn report(ctx: &Ctx, n: &Count) -> Result<()> {
    if ctx.json {
        println!("{}", serde_json::json!({ "xml": n.xml, "json": n.json, "png": n.png, "dds": n.dds, "opus": n.opus, "wav": n.wav, "glb": n.glb, "asm": n.asm, "c": n.c, "plugin": n.plugin, "skipped": n.skipped, "not_read": n.not_read, "failed": n.failed }));
    } else {
        let why: Vec<String> = n.not_read.iter().map(|(r, c)| format!("{c} {r}")).collect();
        let why = if why.is_empty() { String::new() } else { format!(" (among them {}: not read by vicerpf)", why.join(", ")) };
        println!("{} XML, {} JSON, {} PNG, {} DDS, {} Opus, {} WAV, {} glTF, {} script listings, {} scripts as C, {} by plugins written; {} entries not converted{why}, {} failed", n.xml, n.json, n.png, n.dds, n.opus, n.wav, n.glb, n.asm, n.c, n.plugin, n.skipped, n.failed);
    }
    ensure!(n.failed == 0, "{} entries failed", n.failed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every texture of every store converts as `convert` writes it, or is one vicerpf does not read (VICERPF_GAME_DIR;
    /// VICERPF_STORES= a part of the stores' paths, to run in parts).
    #[test]
    #[ignore = "converts every store texture of the game"]
    fn every_store_texture_converts() {
        use rayon::prelude::*;
        let Ok(dir) = std::env::var("VICERPF_GAME_DIR") else { return };
        let (mut stores, mut dirs) = (Vec::new(), vec![std::path::PathBuf::from(dir)]);
        while let Some(d) = dirs.pop() {
            for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
                if p.is_dir() { dirs.push(p) } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttpf")) { stores.push(p) }
            }
        }
        // VICERPF_STORES: only the stores whose path holds it (a run in parts)
        if let Ok(part) = std::env::var("VICERPF_STORES") {
            stores.retain(|p| p.to_string_lossy().contains(&part));
        }
        let results: Vec<(usize, usize, usize, Vec<String>)> = stores
            .par_iter()
            .map(|p| {
                let st = crate::ttpf::Store::open(p).unwrap();
                let (mut png, mut dds, mut not_read, mut failed) = (0, 0, 0, Vec::new());
                // textures in parallel too, so one big store does not run on one core (Upstream is not Sync: one a worker)
                let done: Vec<_> = st.textures.par_iter().map_init(Upstream::new, |up, t| (t, store_texture(&st, t, up, false).map(|(k, _)| k))).collect();
                for (t, r) in done {
                    match r {
                        Ok("png") => png += 1,
                        Ok(_) => dds += 1,
                        // what vicerpf does not read is counted apart, as `convert` counts it (not converted)
                        Err(e) if e.downcast_ref::<NotRead>().is_some() => not_read += 1,
                        Err(e) => failed.push(format!("{}: {:016x} (DXGI {}): {e:#}", p.display(), t.hash, t.dxgi)),
                    }
                }
                // one line a store, so a run cut short still says how far it got
                println!("{}: {png} PNG, {dds} DDS, {not_read} not read, {} failed", p.display(), failed.len());
                (png, dds, not_read, failed)
            })
            .collect();
        let failed: Vec<&String> = results.iter().flat_map(|r| &r.3).collect();
        println!("{} stores: {} PNG, {} DDS, {} not read, {} failed", stores.len(), results.iter().map(|r| r.0).sum::<usize>(), results.iter().map(|r| r.1).sum::<usize>(), results.iter().map(|r| r.2).sum::<usize>(), failed.len());
        for f in failed.iter().take(20) {
            println!("  {f}");
        }
        assert!(!stores.is_empty() && failed.is_empty());
    }

    /// Every texture of every dictionary converts as `convert` writes it (a PNG, or a DDS of every slice), or is
    /// one vicerpf does not read (VICERPF_GAME_DIR; VICERPF_ARCHIVES= a part of the archives' paths, to run in parts).
    #[test]
    #[ignore = "converts every dictionary texture of the game"]
    fn every_dictionary_texture_converts() {
        use rayon::prelude::*;
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (pf, part) = (ctx.exe.platform, std::env::var("VICERPF_ARCHIVES").ok());
        let archives: Vec<_> = ctx.archives(&dir).unwrap().into_iter().filter(|a| part.as_ref().is_none_or(|p| a.label.contains(p.as_str()))).collect();
        let (mut png, mut dds, mut dicts) = (0, 0, 0);
        let (mut not_read, mut failed) = (std::collections::BTreeMap::<&str, usize>::new(), Vec::new());
        for a in &archives {
            let td: Vec<_> = a.entries.iter().filter(|e| e.virt > 0 && ctx.name(e).ends_with(&pf.ext("td"))).collect();
            // (what, Ok(a PNG) or the error) for each texture, or for a dictionary that does not read
            let done: Vec<(String, Result<bool>)> = td
                .par_iter()
                .flat_map_iter(|e| {
                    let name = format!("{}/{}", a.label, ctx.name(e));
                    let texs = a.read(&ctx.exe, e).and_then(|d| texture::dictionary(pf, &d, e.virt as usize));
                    match texs {
                        Err(err) => vec![(name, Err(err))],
                        Ok(texs) => texs
                            .iter()
                            .map(|t| {
                                let r = texture::slices(t).map(|s| match (s.len(), texture::png(t, &s[0][0])) {
                                    (1, Ok(_)) => true,
                                    // a DDS of every slice, as convert writes when a PNG would not do
                                    _ => {
                                        texture::dds_slices(t, &s);
                                        false
                                    }
                                });
                                (format!("{name}/{}", t.name), r)
                            })
                            .collect(),
                    }
                })
                .collect();
            dicts += td.len();
            let before = failed.len();
            for (what, r) in done {
                match r {
                    Ok(true) => png += 1,
                    Ok(false) => dds += 1,
                    Err(e) => match e.downcast_ref::<NotRead>() {
                        Some(n) => *not_read.entry(n.0).or_default() += 1,
                        None => failed.push(format!("{what}: {e:#}")),
                    },
                }
            }
            if !td.is_empty() {
                println!("{}: {} dictionaries, {} failed", a.label, td.len(), failed.len() - before);
            }
        }
        println!("{} archives, {dicts} dictionaries: {png} PNG, {dds} DDS, not read {not_read:?}, {} failed", archives.len(), failed.len());
        for f in failed.iter().take(20) {
            println!("  {f}");
        }
        assert!(dicts > 0 && failed.is_empty());
    }

    /// `<dictionary>.ztd/<texture>` converts that texture alone, by its name without case, as a DDS
    /// with `.dds`; a name the dictionary does not hold is a failure (VICERPF_GAME_DIR).
    #[test]
    #[ignore]
    fn one_texture_of_a_dictionary() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let out = std::env::temp_dir().join(format!("vicerpf-onetex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let d = format!("{}/textures.rpf/textures/ui/ui_pausemenu.rpf/pausemenu_textures.ztd", dir.display());
        let exe = dir.join("game_scarlett_master.exe");
        run(&ctx, &exe, &format!("{d}/index_map"), &out, false, false, false, None).unwrap();
        run(&ctx, &exe, &format!("{d}/INDEX_SETTINGS.dds"), &out, false, false, false, None).unwrap();
        // the folders as the name list gives them (none here): the files, in the dictionary's own folder
        let got: Vec<String> = crate::modpack::files(&out).unwrap().into_iter().map(|f| f.0).collect();
        assert_eq!(got.iter().map(|f| f.rsplit('/').next().unwrap()).collect::<Vec<_>>(), ["index_map.png", "index_settings.dds"]);
        assert_eq!(got[0].rsplit_once('/').unwrap().0, got[1].rsplit_once('/').unwrap().0);
        assert!(run(&ctx, &exe, &format!("{d}/nope"), &out, false, false, false, None).is_err());
        let _ = std::fs::remove_dir_all(out);
    }

    /// The kits file is found from the executable's folder, which is empty for a relative entry path
    /// (it was `/packs.rpf/...`, the drive's root, and the skin images were dropped without a word).
    #[test]
    fn the_kits_file_is_found_from_a_relative_game_folder_too() {
        let f = |g: &str| kits_file(Path::new(g), ".zmt").replace('\\', "/");
        assert_eq!(f(""), "packs.rpf/packs/base/data/character_kits_streamed.zmt");
        assert_eq!(f("../game"), "../game/packs.rpf/packs/base/data/character_kits_streamed.zmt");
        assert_eq!(f("/g"), "/g/packs.rpf/packs/base/data/character_kits_streamed.zmt");
    }

    /// A `--join` pattern with a `/` or `\` names another archive; patterns of one archive go together.
    #[test]
    fn join_patterns_go_by_archive() {
        let p = ["head*.zdd", r"H:\g\packs.rpf\hand.rpf\hand*.zdd", "g/packs.rpf/f.rpf/feet*.zdd", r"H:\g\packs.rpf\hand.rpf\arm.zdd", "eyes*.zdd"].map(String::from);
        let (here, others) = by_archive(&p);
        assert_eq!(here, [(0, "head*.zdd"), (4, "eyes*.zdd")]);
        assert_eq!(others, [(r"H:\g\packs.rpf\hand.rpf", vec![(1, "hand*.zdd"), (3, "arm.zdd")]), ("g/packs.rpf/f.rpf", vec![(2, "feet*.zdd")])]);
    }

    /// What vicerpf does not read (a volume texture) is not converted, with its reason, and the run
    /// ends well; any other error is a failure.
    #[test]
    fn what_is_not_read_is_not_a_failure() {
        use vicerpf_core::platform::XBOX_SERIES;
        let t = texture::Texture { name: "v".into(), width: 4, height: 4, depth: 6, kind: 3, levels: 1, format: (XBOX_SERIES.format)(28), tile_mode: 5, platform: &XBOX_SERIES, data: vec![0; 384], at: 0 };
        let mut n = Count::default();
        n.miss("v", texture::slices(&t).unwrap_err());
        assert_eq!((n.skipped, n.failed, n.not_read.get("volume textures")), (1, 0, Some(&1)));
        n.miss("x", anyhow::anyhow!("damaged"));
        assert_eq!((n.skipped, n.failed), (1, 1));
    }
}
