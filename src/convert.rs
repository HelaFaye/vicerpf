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
//! - AWC audio to Ogg Opus, one file per sound or music channel, without re-encoding; PCM sounds and
//!   impulse responses to WAV, XMA2 sounds to XMA (src/awc.rs).
//! - Drawables, drawable dictionaries and fragments (`.zdr`, `.zdd`, `.zft`) to glTF binary, with their
//!   diffuse textures from the texture stores beside the executable, and a vehicle fragment's paint
//!   colour from the vehicle's metadata (src/vehicle.rs); vertex buffer dictionaries (`.zvert`) to
//!   glTF points (src/model.rs). `--join` writes the models a pattern names into one glTF on the bones
//!   of the entry `--skeleton` names: a ped's parts on the ped's skeleton.

use crate::psin::{Dict, PsinContainer};
use crate::{awc, face, model, texttable, texture, Ctx};
use anyhow::{ensure, Context, Result};
use rayon::prelude::*;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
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
    xma: usize,
    glb: usize,
    swf: usize,
    asm: usize,
    /// script programs as C-like text
    c: usize,
    plugin: usize,
    skipped: usize,
    /// of the skipped: why, for what vicerpf does not read
    not_read: std::collections::BTreeMap<&'static str, usize>,
    failed: usize,
    /// what the first of the failed said
    first: Option<String>,
    /// the lines for stderr, kept until its turn comes; None: each is printed at once
    said: Option<Vec<String>>,
}

impl Count {
    /// `err` said on stderr under `what`, and counted as not converted when it is a NotRead, else as failed.
    fn miss(&mut self, what: &str, err: anyhow::Error) {
        self.say(format!("{what}: {err:#}"));
        match err.downcast_ref::<NotRead>() {
            Some(r) => {
                self.skipped += 1;
                *self.not_read.entry(r.0).or_default() += 1;
            }
            None => {
                self.failed += 1;
                self.first.get_or_insert_with(|| format!("{err:#}"));
            }
        }
    }

    fn say(&mut self, line: String) {
        match &mut self.said {
            Some(lines) => lines.push(line),
            None => eprintln!("{line}"),
        }
    }

    /// What another counted, on top of this; its lines are said.
    fn add(&mut self, o: Count) {
        let Count { xml, json, png, dds, opus, wav, xma, glb, swf, asm, c, plugin, skipped, not_read, failed, first, said } = o;
        for (mine, more) in [
            (&mut self.xml, xml),
            (&mut self.json, json),
            (&mut self.png, png),
            (&mut self.dds, dds),
            (&mut self.opus, opus),
            (&mut self.wav, wav),
            (&mut self.xma, xma),
            (&mut self.glb, glb),
            (&mut self.swf, swf),
            (&mut self.asm, asm),
            (&mut self.c, c),
            (&mut self.plugin, plugin),
            (&mut self.skipped, skipped),
            (&mut self.failed, failed),
        ] {
            *mine += more;
        }
        for (why, k) in not_read {
            *self.not_read.entry(why).or_default() += k;
        }
        self.first = self.first.take().or(first);
        said.into_iter().flatten().for_each(|l| self.say(l));
    }
}

/// A file of the output folder; one that is there with other contents stays, unless `--overwrite` (`crate::put_new`).
/// A `.glb` goes on the list for `--clip`, but not one that was there when the run may not change it.
fn write(ctx: &Ctx, p: &Path, bytes: &[u8]) -> Result<()> {
    let overwrite = ctx.overwrite.load(std::sync::atomic::Ordering::Relaxed);
    let ours = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("glb")) && (overwrite || !p.exists());
    crate::put_new(p, bytes, overwrite)?;
    if ours {
        ctx.models.lock().unwrap().insert(p.to_path_buf());
    }
    Ok(())
}

/// `base` with `ext` added to its file name.
fn with_ext(base: &Path, ext: &str) -> PathBuf {
    let mut s = base.as_os_str().to_owned();
    s.push(".");
    s.push(ext);
    PathBuf::from(s)
}

/// The model `name` in the folder `dir`, without its `.glb`: always one file of that folder ('/' in the name becomes
/// '_'), and an error when another name already took that file.
fn glb_base(dir: &Path, name: &str) -> Result<PathBuf> {
    let base = dir.join(crate::safe(name).replace('/', "_"));
    crate::claim(&with_ext(&base, "glb"), name)?;
    Ok(base)
}

/// `glb_base` with its `.glb`.
pub fn glb_file(dir: &Path, name: &str) -> Result<PathBuf> {
    Ok(with_ext(&glb_base(dir, name)?, "glb"))
}

/// For the MCP server: one entry converted under `base`, and what was written.
pub fn entry_to(ctx: &Ctx, data: &[u8], name: &str, virt: u64, base: &Path, dict: &Dict) -> Result<String> {
    let mut n = Count::default();
    entry(ctx, data, name, virt, base, dict, false, false, None, &mut n)?;
    let written = format!("{} XML, {} JSON, {} PNG, {} DDS, {} Opus, {} WAV, {} XMA, {} glTF, {} SWF, {} script listings, {} by plugins written under {}", n.xml, n.json, n.png, n.dds, n.opus, n.wav, n.xma, n.glb, n.swf, n.asm, n.plugin, base.display());
    ensure!(n.failed == 0, "{written}; {} failed, the first: {}", n.failed, n.first.unwrap_or_default());
    Ok(written)
}

/// One entry: what it converts to, written under `base` (its own path in the output folder); of a
/// texture dictionary, with `only`, just that texture (its name, without case).
#[allow(clippy::too_many_arguments)]
fn entry(ctx: &Ctx, data: &[u8], name: &str, virt: u64, base: &Path, dict: &Dict, dds_too: bool, wav: bool, only: Option<&str>, n: &mut Count) -> Result<()> {
    use vicerpf_core::plugin::Converter;
    let pf = ctx.exe.platform;
    if let Some(p) = ctx.plugins.iter().find(|p| p.handles(name, data)) {
        write(ctx, &with_ext(base, p.ext()), &p.convert(name, data)?)?;
        n.plugin += 1;
    } else if data.starts_with(b"PSIN") {
        write(ctx, &with_ext(base, "xml"), psin_xml(data, dict)?.as_bytes())?;
        n.xml += 1;
    } else if crate::script::is_program(data) {
        write(ctx, &with_ext(base, "asm"), crate::script::disassemble(data, crate::script::named())?.as_bytes())?;
        n.asm += 1;
    } else if crate::fxdb::is_fxdb(data) {
        write(ctx, &with_ext(base, "json"), serde_json::to_string_pretty(&crate::fxdb::to_json(&crate::fxdb::parse(data)?, dict))?.as_bytes())?;
        n.json += 1;
    } else if data.starts_with(crate::rbf::MAGIC) {
        write(ctx, &with_ext(base, "xml"), crate::rbf::to_xml(data)?.as_bytes())?;
        n.xml += 1;
    } else if texttable::is_table(data) {
        match texttable::entries(data) {
            Ok(Some(list)) if !list.is_empty() => {
                let map: serde_json::Map<String, serde_json::Value> =
                    list.into_iter().map(|(k, v)| ((dict.0)(k).unwrap_or_else(|| format!("0x{k:08X}")), v.into())).collect();
                write(ctx, &with_ext(base, "json"), serde_json::to_string_pretty(&map)?.as_bytes())?;
                n.json += 1;
            }
            Ok(Some(_)) => n.skipped += 1,
            // a PSO resource of another kind: its data as XML, as a PSIN file's
            _ => match crate::pso::to_xml(data, virt, dict)? {
                Some(x) => {
                    write(ctx, &with_ext(base, "xml"), x.as_bytes())?;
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
                n.miss(&format!("{name}/{}", t.name), err);
                continue;
            }
            // one file a texture: `mod pack` refuses a PNG and a DDS of one texture in one folder
            // an array or cube maps: one DDS of every slice, a PNG would show one
            let (ext, bytes) = match (dds_too || slices.len() > 1, texture::png(&t, &slices[0][0])) {
                (false, Ok(png)) => ("png", png),
                _ => ("dds", texture::dds_slices(&t, &slices)),
            };
            match write(ctx, &with_ext(&file, ext), &bytes) {
                Ok(()) if ext == "png" => n.png += 1,
                Ok(()) => n.dds += 1,
                Err(err) => n.miss(&format!("{name}/{}", t.name), err),
            }
        }
    } else if ["dr", "dd", "ft", "vert"].iter().any(|x| name.ends_with(&pf.ext(x))) && virt > 0 {
        if name.ends_with(&pf.ext("ft")) {
            // the pieces it is made of, beside its model (src/fragment.rs)
            match crate::fragment::read(data, virt as usize) {
                Ok(f) if f.groups.is_empty() && f.shapes.is_empty() => {}
                Ok(f) => {
                    write(ctx, &with_ext(base, "json"), crate::fragment::to_json(&f).as_bytes())?;
                    n.json += 1;
                }
                Err(err) => n.say(format!("{name}: its pieces do not read: {err:#}")),
            }
        }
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
        let heads = if face::ON.get().is_some() { face::heads(name, data, virt as usize, &ds[..own])? } else { Vec::new() };
        glb(ctx, ds, name.rsplit('/').next().unwrap_or(name), base, dict, Some((data, virt as usize, own)), &heads)?;
        n.glb += 1;
    } else if (name.ends_with(&pf.ext("bn")) || name.ends_with(&pf.ext("nv"))) && virt > 0 {
        // collision and navmeshes: their triangles, in the world's place (src/bound.rs, src/navmesh.rs)
        let stem = name.rsplit('/').next().unwrap_or(name);
        let parts = if name.ends_with(&pf.ext("bn")) {
            crate::world::collision(stem, crate::bound::meshes(data, virt as usize)?, 0)
        } else {
            let mesh = crate::navmesh::read(data, virt as usize)?;
            write(ctx, &with_ext(base, "json"), crate::navmesh::to_json(&mesh).as_bytes())?;
            n.json += 1;
            let parts = crate::world::navmesh_kinds(stem, &mesh);
            if parts.is_empty() {
                return Ok(());
            }
            parts
        };
        write(ctx, &with_ext(base, "glb"), &crate::world::glb(stem, parts)?)?;
        n.glb += 1;
    } else if crate::heightmap::is(data) {
        // a tile of the height map or a map of the whole world: its highest heights as grey (src/heightmap.rs)
        write(ctx, &with_ext(base, "png"), &crate::heightmap::png(&crate::heightmap::read(data)?)?)?;
        n.png += 1;
    } else if crate::tables::contents(data).is_some() {
        // a small table, known by what is in it (src/tables.rs)
        write(ctx, &with_ext(base, "json"), crate::tables::to_json(data, &|h| ctx.names.get(h).map(str::to_string))?.as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("asd")) {
        write(ctx, &with_ext(base, "json"), crate::zasd::to_json(data, dict)?.as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("rd")) && virt > 0 {
        // animation rigs: what goes in, what comes out and the program between them (src/rig.rs)
        let d = data.get(..virt as usize).context("shorter than its virtual block")?;
        write(ctx, &with_ext(base, "json"), crate::rig::to_json(d, dict)?.as_bytes())?;
        n.json += 1;
    } else if crate::audiosettings::is(data) {
        write(ctx, &with_ext(base, "json"), crate::audiosettings::to_json(data, dict, sound_banks(ctx))?.as_bytes())?;
        n.json += 1;
    } else if crate::audiosettings::is_name_table(data) {
        write(ctx, &with_ext(base, "json"), serde_json::to_string_pretty(&crate::audiosettings::name_table(data)?)?.as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("datb")) {
        write(ctx, &with_ext(base, "json"), crate::tables::datb_json(data, dict)?.as_bytes())?;
        n.json += 1;
    } else if (name.ends_with(&pf.ext("ad")) || name.ends_with(&pf.ext("cd"))) && virt > 0 {
        // animations: every track's values, frame by frame (src/animdict.rs)
        let d = data.get(..virt as usize).context("shorter than its virtual block")?;
        let dicts = if name.ends_with(&pf.ext("ad")) { vec![crate::animdict::read(d, 0)?] } else { crate::animdict::of_clip(d)? };
        write(ctx, &with_ext(base, "json"), crate::animdict::to_json(d, &dicts, dict)?.as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("pm")) && virt > 0 {
        // named motions: the clips each one blends and how (src/motion.rs)
        let d = data.get(..virt as usize).context("shorter than its virtual block")?;
        write(ctx, &with_ext(base, "json"), crate::motion::to_json(d, dict)?.as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("fd")) && virt > 0 {
        // frame filters: how much each bone counts in a blend (src/framefilter.rs)
        let d = data.get(..virt as usize).context("shorter than its virtual block")?;
        write(ctx, &with_ext(base, "json"), crate::framefilter::to_json(d, dict)?.as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("cg")) && virt > 0 {
        // the commands of a compute graph (src/graph.rs)
        let d = data.get(..virt as usize).context("shorter than its virtual block")?;
        write(ctx, &with_ext(base, "json"), crate::graph::to_json(d)?.as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("cps")) && virt > 0 {
        // which track, joint or parameter goes into which value of a compute graph (src/graph.rs)
        let d = data.get(..virt as usize).context("shorter than its virtual block")?;
        write(ctx, &with_ext(base, "json"), crate::graph::scheme_json(d, dict)?.as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("jd")) && virt > 0 {
        // joint limits: how far each joint may turn and swing (src/jointlimit.rs)
        let d = data.get(..virt as usize).context("shorter than its virtual block")?;
        write(ctx, &with_ext(base, "json"), crate::jointlimit::to_json(d, dict)?.as_bytes())?;
        n.json += 1;
    } else if (name.ends_with(&pf.ext("mmd")) || name.ends_with(&pf.ext("pmd"))) && virt > 0 {
        // motion matchers and pose sets: the clips a movement is picked from and what is compared (src/matcher.rs)
        let d = data.get(..virt as usize).context("shorter than its virtual block")?;
        let read = if name.ends_with(&pf.ext("mmd")) { crate::matcher::to_json } else { crate::matcher::poses_json };
        write(ctx, &with_ext(base, "json"), read(d, dict, ctx.names.all())?.as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("sp")) && virt > 0 {
        // where there is free space over a square of the navmesh (src/freespace.rs)
        write(ctx, &with_ext(base, "json"), crate::freespace::to_json(&crate::freespace::read(data)?).as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("msk")) {
        // the kinds of deep surface on a tile of the map (src/surfacemask.rs)
        let m = crate::surfacemask::read(data)?;
        write(ctx, &with_ext(base, "png"), &crate::surfacemask::png(&m)?)?;
        write(ctx, &with_ext(base, "json"), crate::surfacemask::to_json(&m, name).as_bytes())?;
        n.png += 1;
        n.json += 1;
    } else if name.ends_with(&pf.ext("fid")) && virt > 0 {
        // the offsets that make the shared head one person's (src/faceshape.rs)
        write(ctx, &with_ext(base, "json"), crate::faceshape::to_json(&crate::faceshape::read(data, virt as usize)?).as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("tsl")) && virt > 0 {
        // how the normals of a face follow from its vertices
        write(ctx, &with_ext(base, "json"), crate::faceshape::normals_json(&crate::faceshape::read_normals(data, virt as usize)?).as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("pt")) && virt > 0 {
        // particle effects: what they throw out, for how long and how it looks (src/particles.rs)
        write(ctx, &with_ext(base, "json"), crate::particles::to_json(data, virt as usize, dict)?.as_bytes())?;
        n.json += 1;
    } else if (name.ends_with(&pf.ext("bdr")) || name.ends_with(&pf.ext("bft"))) && virt > 0 {
        // the ray tracing trees of a model: what they cover, not the boxes themselves (src/raytrace.rs)
        write(ctx, &with_ext(base, "json"), crate::raytrace::to_json(&crate::raytrace::read(data, virt as usize)?).as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("bdd")) && virt > 0 {
        // which trees the drawables of a dictionary have
        write(ctx, &with_ext(base, "json"), crate::raytrace::dictionary_json(&crate::raytrace::dictionary(data)?, dict).as_bytes())?;
        n.json += 1;
    } else if name.ends_with(&pf.ext("sm")) && virt > 0 {
        // cloth, hair, the shapes they bump into and small rigs: what is in it, and a glTF of what there is to see (src/cloth.rs)
        let asset = crate::cloth::read(data, virt as usize)?;
        write(ctx, &with_ext(base, "json"), crate::cloth::to_json(&asset, dict).as_bytes())?;
        n.json += 1;
        if let Some(glb) = crate::cloth::glb(&asset)? {
            write(ctx, &with_ext(base, "glb"), &glb)?;
            n.glb += 1;
        }
    } else if name.ends_with(&pf.ext("smam")) && virt > 0 {
        // which of them a model has
        write(ctx, &with_ext(base, "json"), crate::cloth::models_json(&crate::cloth::read_models(data)?).as_bytes())?;
        n.json += 1;
    } else if crate::movenet::is_network(data) {
        // an animation network: its state machines, clips and blends (src/movenet.rs)
        write(ctx, &with_ext(base, "json"), crate::movenet::to_json(data, dict)?.as_bytes())?;
        n.json += 1;
    } else if crate::menu::is_menu(data) {
        // a Flash movie under another first word (src/menu.rs)
        write(ctx, &with_ext(base, "swf"), &crate::menu::to_swf(data)?)?;
        n.swf += 1;
    } else if data.starts_with(b"ADAT") {
        let streams = awc::streams(data)?;
        let mut undecoded = None;
        for (i, s) in streams.iter().enumerate() {
            let pcm = s.codec == 0x00;
            let file_of = |ext: &str| if streams.len() == 1 { with_ext(base, ext) } else { base.join(format!("{i:03}_{:08x}.{ext}", s.hash)) };
            if matches!(s.codec, 0x02 | 0x05) {
                let (ext, bytes) = awc::kept(s)?;
                match write(ctx, &file_of(ext), &bytes) {
                    Ok(()) if ext == "xma" => n.xma += 1,
                    Ok(()) => n.wav += 1,
                    Err(err) => n.miss(name, err),
                }
                continue;
            }
            if s.packets.is_empty() && s.pcm.is_empty() {
                if s.codec != 0x0B {
                    undecoded.get_or_insert(s.codec);
                }
                continue;
            }
            let ext = if pcm || wav { "wav" } else { "opus" };
            let file = file_of(ext);
            let bytes = if pcm {
                awc::wav(s)?
            } else if wav {
                crate::sound::wav16(&crate::sound::of_stream(s)?)
            } else {
                awc::ogg_opus(s)?
            };
            match write(ctx, &file, &bytes) {
                Ok(()) if ext == "wav" => n.wav += 1,
                Ok(()) => n.opus += 1,
                Err(err) => n.miss(name, err),
            }
        }
        // the rest of the pack is written; the entry is said as not converted, so the codec is not missed
        if let Some(c) = undecoded {
            let why = format!("AWC codec 0x{c:02X} is not read: only Opus (0x0B), 16-bit PCM (0x00), impulse responses (0x02) and XMA2 (0x05) are");
            return Err(anyhow::Error::new(NotRead("sounds of a codec vicerpf does not read")).context(why));
        }
    } else {
        n.skipped += 1;
    }
    Ok(())
}

/// The drawables as `<base>.glb`, with their textures from the stores. `frag` is a single entry's
/// decoded bytes, virtual size and count of its own drawables (the rest are its wheels): a vehicle
/// fragment's glass and paint are found from them. `heads` are the drawables that get their expressions (`--face`).
fn glb(ctx: &Ctx, mut ds: Vec<model::Drawable>, name: &str, base: &Path, dict: &Dict, frag: Option<(&[u8], usize, usize)>, heads: &[face::Head]) -> Result<()> {
    // a bone that a model names by hash alone: its name when the executable's strings have it
    for b in ds.iter_mut().flat_map(|d| &mut d.bones).filter(|b| b.name.is_empty()) {
        b.name = (dict.0)(b.hash).unwrap_or_default();
    }
    let game = GAME.get().cloned();
    let mut tex = |h: u64| game.as_ref().and_then(|g| STORES.lock().unwrap().get_or_insert_with(|| open_stores(&ctx.exe, g)).png(h));
    let mut glb = model::glb(&crate::safe(name), &ds, &mut tex)?;
    if let (Some(g), Some((data, virt, own))) = (&game, frag) {
        glb = crate::vehicle::painted(&ctx.exe, g, name, data, virt, &ds[..own], glb);
    }
    if let (Some(g), Some(())) = (&game, face::ON.get()) {
        glb = face::add(&ctx.exe, g, glb, heads);
    }
    write(ctx, &with_ext(base, "glb"), &glb)
}

/// Every drawable (`.zdr`) of the archive `a` in one glTF, `<out>/<name>.glb`: an interior's models, laid out as the
/// interior has them, for its picture. Returns how many models went in.
pub fn all_models(ctx: &Ctx, exe: &Path, a: &Archive, name: &str, out: &Path) -> Result<usize> {
    if let Some(g) = exe.parent() {
        let _ = GAME.set(g.to_path_buf());
    }
    models_in_one(ctx, &joaat_names(exe)?, a, name, out)
}

/// `all_models`, with the executable's `names`.
fn models_in_one(ctx: &Ctx, names: &HashMap<u32, String>, a: &Archive, name: &str, out: &Path) -> Result<usize> {
    let base = glb_base(out, name)?;
    let lookup = |h: u32| names.get(&h).cloned();
    let (mut ds, mut n) = (Vec::new(), 0);
    for e in a.entries.iter().filter(|e| e.virt > 0 && ctx.name(e).ends_with(&ctx.exe.platform.ext("dr"))) {
        // a model vicerpf does not read is left out of the picture, and said
        match a.read(&ctx.exe, e).and_then(|d| model::drawables(&d, e.virt as usize)) {
            Ok(d) => {
                n += 1;
                ds.extend(d);
            }
            Err(err) => eprintln!("{}: left out of the picture: {err:#}", ctx.name(e)),
        }
    }
    ensure!(!ds.is_empty(), "{} has no model vicerpf reads", a.label);
    glb(ctx, ds, name, &base, &Dict(&lookup), None, &[])?;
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
    let (own, mut parts, mut heads) = (bones.len(), Vec::new(), Vec::new());
    // the first entry the first pattern matched names the file; the entries a part was taken from; the stand-in boxes left out
    let (mut first, mut took, mut boxes, mut watches) = (None, Vec::new(), Vec::new(), Vec::new());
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
            // the drawables of the entry that go in keep their number, and a drawable of the bones goes before them all
            let mut faces = if face::ON.get().is_some() { face::heads(&name, &data, e.virt as usize, &ds)? } else { Vec::new() };
            let (kit, set) = (kits.as_ref().and_then(|k| model::kit_albedo(k, &name, &data)), model::part_albedo(&name, &data));
            for (k, mut d) in ds.into_iter().enumerate() {
                if model::is_stand_in_box(&d) {
                    boxes.push(name.clone());
                    continue;
                }
                // only a watch has this bone; it is modelled at the ped's feet
                if d.bones.iter().any(|b| b.hash == hash::joaat("Watch_L_Wrist")) {
                    watches.push(name.clone());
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
                if let Some(i) = faces.iter().position(|h| h.drawable == k) {
                    heads.push(face::Head { drawable: parts.len() + 1, ..faces.remove(i) });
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
    if !watches.is_empty() {
        eprintln!("left out {} watches (modelled at the ped's feet; the game puts them on a wrist): {}", watches.len(), watches.join(", "));
    }
    ensure!(!parts.is_empty(), "the models {} matches hold no drawable", patterns.join(" or "));
    eprintln!("joined {} parts: {}", took.len(), took.join(", "));
    let ds = model::join(bones, parts)?;
    let bones = &ds[0].bones;
    if bones.len() > own {
        // the walk ends at the top bone, which is one of the skeleton's when the part's hang on it
        let stay = (own..bones.len()).filter(|&i| std::iter::successors(Some(i), |&b| bones[b].parent).last().is_some_and(|top| top >= own)).count();
        eprintln!("{} bones of the parts are not in {skeleton}: {} hang on its bones and move with them, {stay} stay where the parts put them", bones.len() - own, bones.len() - own - stay);
    }
    let mut base = out.to_path_buf();
    base.extend(a.label.split('/').chain(first.as_deref().unwrap_or_default().split('/')).map(crate::safe));
    glb(ctx, ds, first.as_deref().unwrap_or_default(), &base, dict, None, &heads)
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

/// The game's sound banks, those of audio.rpf and the packs. Read once a process, and none when there is no game folder.
fn sound_banks(ctx: &Ctx) -> &'static crate::audiosettings::Banks {
    static BANKS: std::sync::OnceLock<crate::audiosettings::Banks> = std::sync::OnceLock::new();
    BANKS.get_or_init(|| {
        let Some(game) = GAME.get() else { return Default::default() };
        let mut tops = vec![game.join("audio.rpf")];
        let inside = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path()).collect::<Vec<_>>();
        tops.extend(inside(&game.join("pack")).iter().filter(|d| d.is_dir()).flat_map(|d| inside(d)).filter(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("rpf"))));
        let mut banks = crate::audiosettings::Banks::default();
        for a in tops.iter().filter_map(|t| Archive::open(&ctx.exe, t).ok()) {
            for (e, pack) in a.entries.iter().filter(|e| a.is_archive(e)).map(|e| (e, ctx.name(e))) {
                // sfx/core.resident.rpf, audio/sfx/story000.script.rpf
                let Some(pack) = format!("/{pack}").rsplit_once("/sfx/").map(|p| p.1.trim_end_matches(".rpf").to_string()) else { continue };
                let Ok(inner) = a.nested(&ctx.exe, e, &pack) else { continue };
                for e in &inner.entries {
                    let name = ctx.name(e);
                    if let Some(bank) = name.strip_suffix(".awc") {
                        banks.names.insert(crate::awc::bank_hash(&pack, bank), format!("{pack}/{bank}"));
                    }
                    if let Some(sounds) = crate::awc::sounds_in(&inner, e) {
                        banks.sounds.push(((!name.ends_with(".awc")).then(|| format!("{pack}.rpf/{name}")), sounds));
                    }
                }
            }
        }
        banks
    })
}

/// The texture stores beside the executable, and the duplicates tables (`ttdb/globalduplicates.ztdup`)
/// of textures.rpf and the packs' archives: textures the models name by a hash the stores lack.
pub(crate) fn open_stores(exe: &vicerpf_core::exe::Exe, game: &Path) -> model::Stores {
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
fn store(ctx: &Ctx, path: &Path, only: Option<&str>, out: &Path, dds_too: bool, n: &mut Count) -> Result<()> {
    let st = crate::ttpf::Store::open(path).with_context(|| format!("reading {}", path.display()))?;
    let dir = out.join(crate::safe(&path.file_name().unwrap_or_default().to_string_lossy()));
    let textures: Vec<_> = match only {
        Some(stem) => vec![st.find(stem).with_context(|| format!("{} has no texture {stem}", path.display()))?],
        None => st.textures.iter().collect(),
    };
    let up = std::cell::OnceCell::new();
    for t in textures {
        let name = only.map(crate::safe).unwrap_or_else(|| crate::texlabels::stem(t.hash, ctx.names.get(t.hash)));
        let written = store_texture(&st, t, &up, dds_too).and_then(|(ext, bytes)| write(ctx, &with_ext(&dir.join(&name), ext), &bytes).map(|()| ext));
        match written {
            Ok("png") => n.png += 1,
            Ok(_) => n.dds += 1,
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

/// How many entries are converted at a time: few enough that a game beside it keeps its cores, and no more than four entries are in memory.
const AT_ONCE: usize = 4;

/// Whether no two of `bases` (in lower case) are one file, and none is, or is in, a folder with the name of another or of another's
/// file: `a` writes `a.json`, and `a.json` could be a folder.
fn apart(bases: &[PathBuf]) -> bool {
    let mut all = std::collections::HashSet::with_capacity(bases.len());
    bases.iter().all(|b| all.insert(b.as_path())) && bases.iter().all(|b| b.ancestors().enumerate().all(|(i, p)| (i == 0 || !all.contains(p)) && (p.extension().is_none() || !all.contains(p.with_extension("").as_path()))))
}

/// Goes with each thread of `in_order`: when an entry panics, no thread takes another one.
struct Stop<'a>(&'a std::sync::atomic::AtomicUsize, usize);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(self.1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// `one` for each number below `len`, on `workers` threads, and what each counted given to `done` in the order of the numbers, as
/// soon as those before it are done. Threads of its own, not rayon's: a rayon thread that waits takes up other work meanwhile, and
/// could then wait for a lock it holds itself (the texture stores').
fn in_order(len: usize, workers: usize, one: impl Fn(usize, &mut Count) + Sync, mut done: impl FnMut(Count)) -> Result<()> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        let (tx, rx) = std::sync::mpsc::channel();
        for _ in 0..workers.min(len) {
            let (tx, next, one) = (tx.clone(), &next, &one);
            // as much stack as the first thread of a program has at the most
            std::thread::Builder::new().stack_size(8 << 20).spawn_scoped(s, move || {
                crate::below_normal();
                let _stop = Stop(next, len);
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if k >= len {
                        break;
                    }
                    let mut n = Count { said: Some(Vec::new()), ..Count::default() };
                    one(k, &mut n);
                    if tx.send((k, n)).is_err() {
                        break;
                    }
                }
            })?;
        }
        drop(tx);
        let (mut early, mut turn) = (HashMap::new(), 0);
        for (k, n) in rx {
            early.insert(k, n);
            while let Some(n) = early.remove(&turn) {
                done(n);
                turn += 1;
            }
        }
        Ok(())
    })
}

/// The script programs among the entries `idx` of `a` as C-like text, with the archive's other programs for calls, types and vtables.
fn scripts_as_c(ctx: &Ctx, exe: &Path, a: &Archive, idx: &[usize], base_of: &dyn Fn(&Archive, &str) -> PathBuf, n: &mut Count) -> Result<()> {
    let progs = programs(ctx, a)?;
    let consts = script_consts(ctx, exe);
    let pk = crate::decompile::Package::new(&progs, crate::script::named())?.with_consts(&consts);
    for &i in idx {
        let e = &a.entries[i];
        if e.ty != Some(SCRIPT) || a.is_archive(e) {
            continue;
        }
        let name = ctx.name(e);
        let base = base_of(a, &name);
        if crate::claim(&base, &format!("{}/{name}", a.label)).is_err() {
            continue; // another entry has this file: `run` says so
        }
        match pk.program(&name, None).and_then(|text| write(ctx, &with_ext(&base, "c"), text.as_bytes())) {
            Ok(()) => n.c += 1,
            Err(err) => n.miss(&format!("{}/{name}", a.label), err),
        }
    }
    Ok(())
}

pub fn run(ctx: &Ctx, exe: &Path, path: &str, out: &Path, recursive: bool, dds_too: bool, wav: bool, join: Option<(&[String], &str)>) -> Result<()> {
    if let Some(g) = exe.parent() {
        let _ = GAME.set(g.to_path_buf());
    }
    let mut n = Count::default();
    if path.to_ascii_lowercase().ends_with(".ttpf") && Path::new(path).is_file() {
        ensure!(join.is_none(), "--join takes an archive: {path} is a texture store");
        store(ctx, Path::new(path), None, &crate::placed(exe, Path::new(path), out), dds_too, &mut n)?;
        return report(ctx, &n);
    }
    if let Some((file, stem)) = path.rsplit_once(['/', '\\']).filter(|(f, _)| f.to_ascii_lowercase().ends_with(".ttpf") && Path::new(f).is_file()) {
        ensure!(join.is_none(), "--join takes an archive: {path} is a texture of a store");
        // `<hash>.dds` asks for the DDS, as --dds does
        let dds = dds_too || stem.to_ascii_lowercase().ends_with(".dds");
        let stem = stem.rsplit_once('.').filter(|x| ["png", "dds"].contains(&x.1.to_ascii_lowercase().as_str())).map_or(stem, |x| x.0);
        store(ctx, Path::new(file), Some(stem), &crate::placed(exe, Path::new(file), out), dds, &mut n)?;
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
    let out = &crate::placed(exe, &a.path, out);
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
    // each archive's scripts, then each of its entries
    let work: Vec<(&Archive, Option<usize>)> = jobs
        .iter()
        .flat_map(|(a, idx)| {
            let plain = || idx.iter().copied().filter(|&i| !a.is_archive(&a.entries[i]));
            let scripts = plain().any(|i| a.entries[i].ty == Some(SCRIPT)).then_some((a, None));
            scripts.into_iter().chain(plain().map(move |i| (a, Some(i))))
        })
        .collect();
    let base_of = |a: &Archive, name: &str| {
        let mut base = out.to_path_buf();
        base.extend(a.label.split('/').chain(name.split('/')).map(crate::safe));
        base
    };
    // two entries whose files would come out as one, or one in the folder of the other's: the first has it, so they go one after the
    // other. A plugin is a program of someone else's, which may count on being alone.
    let bases: Vec<PathBuf> = work.iter().filter_map(|&(a, i)| i.map(|i| PathBuf::from(base_of(a, &ctx.name(&a.entries[i])).to_string_lossy().to_lowercase()))).collect();
    let workers = if ctx.plugins.is_empty() && apart(&bases) { AT_ONCE } else { 1 };
    drop(bases);
    let scripts = Mutex::new(());
    let one = |k: usize, n: &mut Count| {
        let (a, i) = work[k];
        let Some(i) = i else {
            // one archive's at a time: they take the whole name list and all cores
            let _alone = scripts.lock().unwrap();
            let idx = jobs.iter().find(|j| std::ptr::eq(&j.0, a)).map_or(&[][..], |j| &j.1);
            if let Err(err) = scripts_as_c(ctx, exe, a, idx, &base_of, n) {
                n.miss(&a.label, err);
            }
            return;
        };
        let e = &a.entries[i];
        let Ok(data) = a.read(&ctx.exe, e) else {
            n.failed += 1;
            return;
        };
        let name = ctx.name(e);
        let base = base_of(a, &name);
        let lookup = |h: u32| names.get(&h).cloned();
        if let Err(err) = crate::claim(&base, &format!("{}/{name}", a.label)).and_then(|_| entry(ctx, &data, &name, e.virt, &base, &Dict(&lookup), dds_too, wav, only.map(|o| o.0), n)) {
            n.miss(&format!("{}/{name}", a.label), err);
        }
    };
    in_order(work.len(), workers, one, |c| n.add(c))?;
    report(ctx, &n)
}

/// Whether a string reads as a name (letters, digits and `_@.:-`, a letter among them, 3 to 63 bytes).
fn name_like(t: &str) -> bool {
    t.len() >= 3 && t.len() < 64 && t.bytes().any(|b| b.is_ascii_alphabetic()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"_@.:-".contains(&b))
}

/// joaat -> name for reading: the executable's strings (`joaat_names`) and every part and stem of the name list's
/// names. Of two names with one hash the executable's stays, then one without a dot, then the first by the alphabet:
/// the same one in every run. For what people read (convert's XML, the viewer, the decompiler); code that looks for a
/// member by its hash keeps `joaat_names`.
pub fn dictionary(ctx: &Ctx, exe: &Path) -> HashMap<u32, String> {
    let (joaat, listed) = rayon::join(|| joaat_names(exe), || listed_names(&ctx.names));
    let mut joaat = joaat.unwrap_or_default();
    joaat.reserve(listed.iter().map(HashMap::len).sum());
    for (h, t) in listed.into_iter().flatten() {
        joaat.entry(h).or_insert_with(|| t.to_string());
    }
    joaat
}

/// joaat -> name for every part and stem of the list's names, in 64 tables by the hash's low bits. The rule which of two names
/// stays has no use for their order, so the names go in from all cores.
fn listed_names(names: &names::Names) -> Vec<HashMap<u32, &str>> {
    let tables: Vec<Mutex<HashMap<u32, &str>>> = (0..64).map(|_| Mutex::default()).collect();
    let all: Vec<&str> = names.all().collect();
    all.par_iter().with_min_len(1024).for_each(|n| {
        for part in n.split('/') {
            for t in [Some(part), part.split_once('.').map(|(stem, _)| stem)].into_iter().flatten().filter(|t| name_like(t)) {
                let h = hash::joaat(t);
                let mut table = tables[h as usize % 64].lock().unwrap();
                let has = table.entry(h).or_insert(t);
                if (t.contains('.'), t) < (has.contains('.'), *has) {
                    *has = t;
                }
            }
        }
    });
    tables.into_iter().map(|t| t.into_inner().unwrap()).collect()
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
        println!("{}", serde_json::json!({ "xml": n.xml, "json": n.json, "png": n.png, "dds": n.dds, "opus": n.opus, "wav": n.wav, "xma": n.xma, "glb": n.glb, "swf": n.swf, "asm": n.asm, "c": n.c, "plugin": n.plugin, "skipped": n.skipped, "not_read": n.not_read, "failed": n.failed }));
    } else {
        let why: Vec<String> = n.not_read.iter().map(|(r, c)| format!("{c} {r}")).collect();
        let why = if why.is_empty() { String::new() } else { format!(" (among them {}: not read by vicerpf)", why.join(", ")) };
        println!("{} XML, {} JSON, {} PNG, {} DDS, {} Opus, {} WAV, {} XMA, {} glTF, {} SWF, {} script listings, {} scripts as C, {} by plugins written; {} entries not converted{why}, {} failed", n.xml, n.json, n.png, n.dds, n.opus, n.wav, n.xma, n.glb, n.swf, n.asm, n.c, n.plugin, n.skipped, n.failed);
    }
    if n.glb > 0 && face::ON.get().is_some() && !face::FOUND.load(std::sync::atomic::Ordering::Relaxed) {
        eprintln!("--face: the game has no expressions for the models written. Only 201 heads have them, in their two most detailed levels");
    }
    ensure!(n.failed == 0, "{} entries failed", n.failed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `--clip` goes into the models of this run, also into one that was in the folder with the same bytes, and into no other file.
    #[test]
    fn a_clip_goes_into_the_models_of_this_run() {
        use crate::clip::{add_to_written, split_glb, tests::{body_and_fingers, one_clip, three_bones}};
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let made = |overwrite: bool| Ctx { exe: vicerpf_core::exe::Exe::with_exts(&["rpf", "zcd"]), overwrite: overwrite.into(), ..crate::modpack::tests::ctx() };
        let dir = std::env::temp_dir().join(format!("vicerpf-clip-into-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("out")).unwrap();
        let (pack, model, other) = (dir.join("a.rpf"), dir.join("out/ped.glb"), dir.join("out/other.glb"));
        let (s, parts) = body_and_fingers();
        crate::modpack::tests::archive(&made(false), &pack, &[(COL_LOC, 24), (COL_NAME, 8)], vec![("walk", Some(1), one_clip(s, &parts))]);
        let clip = format!("{}/walk.zcd", pack.display());
        let plain = three_bones();
        std::fs::write(&other, &plain).unwrap();
        let animations = |p: &Path| split_glb(&std::fs::read(p).unwrap()).unwrap().0["animations"].as_array().map_or(0, Vec::len);
        let run = |overwrite: bool| {
            let mut ctx = made(overwrite);
            ctx.names.add("walk");
            write(&ctx, &model, &plain).and_then(|()| write(&ctx, &dir.join("out/ped.json"), b"{}")).and_then(|()| add_to_written(&ctx, &clip)).map_err(|e| format!("{e:#}"))
        };
        run(false).unwrap();
        assert_eq!((animations(&model), animations(&other)), (1, 0));
        // it has the clip already, so this run leaves it as it is
        assert!(run(false).unwrap_err().contains("other contents"));
        run(true).unwrap();
        assert_eq!(animations(&model), 1, "once, not twice");
        // converted before without the clip: with --overwrite it goes in, without it the file stays
        std::fs::write(&model, &plain).unwrap();
        assert!(run(false).unwrap_err().contains("no model was written to add walk to"));
        assert_eq!(std::fs::read(&model).unwrap(), plain);
        run(true).unwrap();
        assert_eq!((animations(&model), animations(&other)), (1, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Two script programs whose names differ only after the first dot, in a made-up archive: each `.c` holds its own.
    #[test]
    fn scripts_with_one_first_name_convert_to_their_own_text() {
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let mut exts = vec![""; SCRIPT as usize + 1];
        (exts[0], exts[SCRIPT as usize]) = ("rpf", "zscript");
        let mut ctx = Ctx { exe: vicerpf_core::exe::Exe::with_exts(&exts), ..crate::modpack::tests::ctx() };
        for n in ["lib", "lib.extra"] {
            ctx.names.add(n);
        }
        // `return 1;` and `return 2;`
        let gives = |hash, op| crate::decompile::tests::program(hash, (vec![131, 0, 0, op, 0, 145, 0], Vec::new()), &[]);
        let dir = std::env::temp_dir().join(format!("vicerpf-script-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, out) = (dir.join("a.rpf"), dir.join("out"));
        crate::modpack::tests::archive(&ctx, &path, &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lib", Some(SCRIPT), gives(1, 34)), ("lib.extra", Some(SCRIPT), gives(2, 35))]);
        run(&ctx, Path::new(""), path.to_str().unwrap(), &out, false, false, false, None).unwrap();
        let text = |name: &str| {
            let mut dirs = vec![out.clone()];
            while let Some(d) = dirs.pop() {
                for f in std::fs::read_dir(d).unwrap().map(|f| f.unwrap().path()) {
                    if f.is_dir() {
                        dirs.push(f);
                    } else if f.file_name().unwrap() == name {
                        return std::fs::read_to_string(f).unwrap();
                    }
                }
            }
            panic!("no {name}");
        };
        let (one, two) = (text("lib.zscript.c"), text("lib.extra.zscript.c"));
        assert!(one.contains("// program 00000001 (lib)") && one.contains("return 1;"), "{one}");
        assert!(two.contains("// program 00000002 (lib.extra)") && two.contains("return 2;"), "{two}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Entries that end in any order are counted and said in theirs, and the first that failed stays the first.
    #[test]
    fn entries_done_at_once_are_told_in_their_order() {
        let one = |k: usize, n: &mut Count| {
            std::thread::sleep(std::time::Duration::from_millis((40 - k as u64) % 7));
            n.png += 1;
            if k % 10 == 3 {
                n.miss(&format!("entry {k}"), anyhow::anyhow!("no {k}"));
            }
        };
        for workers in [1, 4] {
            let (mut all, mut order) = (Count { said: Some(Vec::new()), ..Count::default() }, 0);
            in_order(40, workers, one, |c| {
                assert_eq!(c.failed, usize::from(order % 10 == 3), "entry {order}");
                order += 1;
                all.add(c);
            })
            .unwrap();
            assert_eq!((order, all.png, all.failed, all.first.as_deref()), (40, 40, 4, Some("no 3")));
            assert_eq!(all.said.unwrap(), ["entry 3: no 3", "entry 13: no 13", "entry 23: no 23", "entry 33: no 33"]);
        }
        in_order(0, 4, one, |_| panic!("nothing to do")).unwrap();
    }

    #[test]
    fn a_panic_ends_the_export() {
        let begun = std::sync::atomic::AtomicUsize::new(0);
        let one = |k: usize, _: &mut Count| {
            begun.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(2));
            assert!(k != 5, "this one is meant to panic");
        };
        let all = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| in_order(20_000, 4, one, |_| ())));
        assert!(all.is_err());
        // a busy computer can need more than half a second to say that it panicked, and the other threads go on until then
        assert!(begun.into_inner() < 10_000);
    }

    #[test]
    fn entries_with_one_file_are_not_converted_at_once() {
        let of = |l: &[&str]| apart(&l.iter().map(PathBuf::from).collect::<Vec<_>>());
        assert!(of(&["o/a.ztd", "o/b.ztd", "o/a.ztd2", "o/x/a.ztd"]));
        assert!(!of(&["o/a.ztd", "o/b.ztd", "o/a.ztd"]));
        assert!(!of(&["o/a.ztd/sky", "o/a.ztd"]));
        assert!(!of(&["o/a", "o/a.json"]));
        assert!(!of(&["o/a", "o/a.json/sky"]));
    }

    /// Two names of the list with one joaat: the text shows the same one in every run, whatever order the list gives.
    #[test]
    fn a_hash_two_names_share_reads_the_same_every_time() {
        let h = hash::joaat("cold_door_29");
        assert_eq!(h, hash::joaat("red_door_590"));
        for _ in 0..16 {
            // each list has an order of its own
            let mut ctx = crate::modpack::tests::ctx();
            for n in ["x/red_door_590", "x/cold_door_29"] {
                ctx.names.add(n);
            }
            assert_eq!(dictionary(&ctx, Path::new("")).get(&h).map(String::as_str), Some("cold_door_29"));
        }
    }

    /// The names for reading are the ones that going through the executable's strings and then the list one by one gives.
    #[test]
    fn the_names_for_reading_are_those_of_one_pass() {
        let dir = vicerpf_core::temp::folder("dictionary").unwrap();
        let exe = dir.join("exe");
        std::fs::write(&exe, b"\x01red_door_590\x01of_the_exe\x01two words\x01").unwrap();
        let mut ctx = crate::modpack::tests::ctx();
        for i in 0..5000 {
            ctx.names.add(&format!("dir_{}/sub.part/name_{i}.x{}.y", i % 7, i % 3));
        }
        for n in ["x/cold_door_29", "of_the_exe", "a/.dot", "q", "x/\u{e9}t\u{e9}", "levels/123", "Upper/Case.Name"] {
            ctx.names.add(n);
        }
        let mut want: HashMap<u32, String> = ["red_door_590", "of_the_exe"].map(|t| (hash::joaat(t), t.to_string())).into();
        let mut listed: HashMap<u32, &str> = HashMap::new();
        for t in ctx.names.all().flat_map(|n| n.split('/')).flat_map(|p| [p, p.split('.').next().unwrap()]).filter(|t| name_like(t)) {
            let has = listed.entry(hash::joaat(t)).or_insert(t);
            *has = std::cmp::min_by_key(t, *has, |t| (t.contains('.'), t.to_string()));
        }
        for (h, t) in listed {
            want.entry(h).or_insert(t.to_string());
        }
        assert!(want.len() > 10_000);
        assert_eq!(dictionary(&ctx, &exe), want);
        // no executable: the list's names alone
        assert_eq!(dictionary(&ctx, Path::new("")).get(&hash::joaat("cold_door_29")).map(String::as_str), Some("cold_door_29"));
    }

    /// A model's file is one file of the output folder, named as the model is when the name is a plain one, and a
    /// second name that comes out as the same file is an error.
    #[test]
    fn a_model_is_one_file_of_the_output_folder() {
        let dir = std::env::temp_dir().join(format!("vicerpf-glb-{}", std::process::id()));
        for n in ["w_pi_duke_01", "am_int_shop.v2", "it_motel", "0123456789abcdef"] {
            assert_eq!(glb_file(&dir, n).unwrap(), dir.join(format!("{n}.glb")));
            // the same name again is the same model
            glb_file(&dir, n).unwrap();
        }
        for (n, file) in [("p1/../../x", "p1_______x.glb"), ("../y", "___y.glb"), ("..\\z", "___z.glb"), ("/r/s", "r_s.glb"), ("c:/t", "c__t.glb"), ("", "_.glb")] {
            let p = glb_file(&dir, n).unwrap();
            assert_eq!(p.parent(), Some(dir.as_path()), "{n}");
            assert_eq!(p.file_name().unwrap().to_str(), Some(file), "{n}");
        }
        glb_file(&dir, "q:1").unwrap();
        let e = glb_file(&dir, "q_1").unwrap_err();
        assert!(format!("{e:#}").contains("already the file of q:1"), "{e:#}");
    }

    /// An archive's models go through the same check, before any of them is read or written.
    #[test]
    fn an_archives_models_do_not_take_another_ones_file() {
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-glbs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::modpack::tests::archive(&ctx, &dir.join("a.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("hello.txt", None, b"hello".to_vec())]);
        let a = Archive::open(&ctx.exe, &dir.join("a.rpf")).unwrap();
        let out = dir.join("out");
        let run = |n: &str| format!("{:#}", models_in_one(&ctx, &HashMap::new(), &a, n, &out).unwrap_err());
        assert!(run("room/1").contains("no model vicerpf reads"));
        assert!(run("room/1").contains("no model vicerpf reads"));
        let e = run("room_1");
        assert!(e.contains("already the file of room/1"), "{e}");
        assert!(!out.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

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
