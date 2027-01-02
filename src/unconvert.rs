//! The other direction of `convert`: files as `convert` writes them, edited, back into the entry they
//! came from. The original entry is the template, so what a converted form leaves out (layout,
//! padding, values not shown) stays as it was, and an unedited file gives the entry's own bytes.
//!
//! - `<entry>.json` (text table): texts by label, `texttable::apply`.
//! - `<entry>.json` (animation network, `.mrf`): the file written again from the JSON, `movenet::from_json`.
//! - `<entry>.json` (frame filters, `.zfd`): the same, `framefilter::from_json`.
//! - `<entry>.json` (fragment, `.zft`): the numbers of its pieces, written in place, `fragment::apply`.
//! - `<entry>.json` (particle effects, `.zpt`): numbers and hashes, written in place, and the curves baked again from
//!   them, `particles::apply`.
//! - `<entry>.json` (motion matchers, `.zmmd`): weights and flags, written in place, `matcher::apply`.
//! - `<entry>.json` (audio settings, `.dat<number>.rel`): values, bytes, names and groups, `audiosettings::apply`.
//! - `<entry>.json` (data tables, `.zdatb`): texts, places, scripts and bytes, written in place, `tables::datb_apply`.
//! - `<entry>.json` (navmesh, `.znv`): the kinds and distances of polygons and the heights of links, written in place,
//!   `navmesh::apply`. The `<entry>.glb` beside it is only to look at.
//! - `<entry>.xml` (PSIN data, or a PSO resource that is not a text table): values, written in place,
//!   `pso::apply`.
//! - `<entry>.xml` (RBF0 data): the file written again from the XML, `rbf::apply`.
//! - `<entry>/<texture>.png` (texture dictionary): the texture's pixels, every mip level made from
//!   the image and encoded in the texture's own format and tiling, `texture::replace`. The image must
//!   have the texture's size. `<entry>/<texture>.dds`: its levels' bytes as they are, in the texture's
//!   own format and size, `texture::replace_dds`.
//! - `<entry>.glb` (model: a drawable, a dictionary of drawables or a fragment): the moved, reshaped or
//!   re-mapped vertices of the geometries `convert` wrote, `modeledit::apply`. For a clip dictionary
//!   (`.zcd`) or animation dictionary (`.zad`): the bone rotations and translations of the glTF animation named after the clip, `clip::Block::replace`.
//! - `<entry>.opus`, or `<entry>/<index>_<hash>.opus` when it has more than one (AWC audio): a sound's
//!   Opus packets, `awc::import`; for a music stream, one file per channel replaced. `.wav` the same
//!   way for a PCM sound's samples.

use crate::{awc, texttable, texture};
use anyhow::{bail, ensure, Context, Result};
use std::path::{Path, PathBuf};
use vicerpf_core::platform::Platform;
use vicerpf_core::plugin::Converter;

/// The extensions of the converted forms that stand for a whole entry (`<entry>.<ext>`). The sound
/// files (`SOUND_EXTS`) stand for an AWC entry's stream.
pub const WHOLE: &[&str] = &["json", "opus", "wav", "xml", "ogg", "flac", "mp3", "xma", "glb", "swf"];

/// The sound files a stream of an AWC takes (sound.rs makes each what the stream holds).
const SOUND_EXTS: &[&str] = &["opus", "wav", "ogg", "flac", "mp3"];

/// The extensions of converted forms, taken in any letter case (`.PNG` is `.png`).
const FORMS: &[&str] = &["json", "opus", "wav", "xml", "ogg", "flac", "mp3", "xma", "png", "dds", "glb", "swf"];

/// A text file a modder saved, as UTF-8: a leading byte order mark (Notepad and PowerShell write one) is
/// skipped; UTF-16 and other encodings are refused with what to do.
pub(crate) fn utf8(b: &[u8], p: &Path) -> Result<String> {
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b);
    // UTF-16 has a NUL beside every ASCII character, and text has none
    let utf16 = b.starts_with(b"\xFF\xFE") || b.starts_with(b"\xFE\xFF") || b.contains(&0);
    match std::str::from_utf8(b) {
        Ok(s) if !utf16 => Ok(s.to_string()),
        _ => bail!("{} is {}: save it as UTF-8", p.display(), if utf16 { "UTF-16 (Unicode)" } else { "not UTF-8 (another encoding)" }),
    }
}

/// `data` (the entry `name`, `virt` bytes of virtual block) rebuilt from `files`: (the file's path
/// under the entry's folder, or `.<ext>` for `<entry>.<ext>`, and where it is).
pub fn entry(plugins: &[Box<dyn Converter>], platform: &'static Platform, data: &[u8], name: &str, virt: u64, files: &[(String, PathBuf)]) -> Result<Vec<u8>> {
    entry_sized(plugins, platform, data, name, virt, files, false)
}

/// `entry`, and with `keep` a replaced sound keeps its size where it can (`sound::for_stream`), for a bank the game
/// loads whole.
pub fn entry_sized(plugins: &[Box<dyn Converter>], platform: &'static Platform, data: &[u8], name: &str, virt: u64, files: &[(String, PathBuf)], keep: bool) -> Result<Vec<u8>> {
    // patches (`.patch.json`) go last, in load order, on what the other files made of the entry
    let (patches, files): (Vec<_>, Vec<_>) = files.iter().cloned().partition(|f| f.0.eq_ignore_ascii_case(crate::patch::SUFFIX));
    if !patches.is_empty() {
        let mut bytes = if files.is_empty() { data.to_vec() } else { entry_sized(plugins, platform, data, name, virt, &files, keep)? };
        let mut v = if virt > 0 { (virt + bytes.len() as u64).saturating_sub(data.len() as u64) } else { 0 };
        for (_, p) in &patches {
            (bytes, v) = crate::patch::apply(p, data, bytes, v, name)?;
        }
        return Ok(bytes);
    }
    let files = &files[..];
    let read = |p: &PathBuf| std::fs::read(p).with_context(|| format!("reading {}", p.display()));
    // a plugin that makes this extension of this entry, and converts back
    if let [(m, p)] = files {
        if let Some(pl) = plugins.iter().find(|pl| m.strip_prefix('.') == Some(pl.ext()) && pl.handles(name, data)) {
            if let Some(r) = pl.back(name, data, &read(p)?) {
                return r;
            }
            bail!("{name}: plugin {} does not convert back", pl.name());
        }
    }
    let lower = |m: &String| match m.rsplit_once('.') {
        Some((stem, ext)) if FORMS.contains(&ext.to_ascii_lowercase().as_str()) => format!("{stem}.{}", ext.to_ascii_lowercase()),
        _ => m.clone(),
    };
    let files: Vec<(String, PathBuf)> = files.iter().map(|(m, p)| (lower(m), p.clone())).collect();
    let more = |ext: &str| format!("{name}: more than one {ext} file for this entry ({}); only one can be applied", files.iter().filter(|f| f.0 == ext).map(|f| f.1.display().to_string()).collect::<Vec<_>>().join(", "));
    let filters = virt > 0 && name.ends_with(&platform.ext("fd"));
    match &files[..] {
        // PSIN values are written in place from one file; two would leave the first one's edits out
        _ if files.iter().filter(|f| f.0 == ".xml").count() > 1 => bail!(more(".xml")),
        // these are written whole from one file
        _ if files.iter().filter(|f| f.0 == ".json").count() > 1 && (crate::movenet::is_network(data) || filters) => bail!(more(".json")),
        _ if files.iter().filter(|f| f.0 == ".swf").count() > 1 && crate::menu::is_menu(data) => bail!(more(".swf")),
        // several (one per mod): applied in order, each changing only the texts it differs from the game in
        _ if files.iter().all(|f| f.0 == ".json") && texttable::is_table(data) => {
            let mut edits = Vec::new();
            for (_, p) in &files {
                edits.extend(texttable::from_json(utf8(&read(p)?, p)?.as_bytes()).with_context(|| format!("reading {}", p.display()))?);
            }
            texttable::apply(data, &edits)
        }
        _ if !files.is_empty() && files.iter().all(|f| f.0 == ".json") && crate::audiosettings::is(data) => {
            let mut edits = Vec::new();
            for (_, p) in &files {
                edits.extend(crate::audiosettings::edits(data, &utf8(&read(p)?, p)?).with_context(|| format!("{name}: {}", p.display()))?);
            }
            crate::audiosettings::apply(data, &edits).with_context(|| name.to_string())
        }
        _ if name.ends_with(&platform.ext("datb")) && !files.is_empty() && files.iter().all(|f| f.0 == ".json") => {
            let mut edits = Vec::new();
            for (_, p) in &files {
                edits.extend(crate::tables::datb_edits(data, &utf8(&read(p)?, p)?).with_context(|| format!("{name}: {}", p.display()))?);
            }
            crate::tables::datb_apply(data, &edits).with_context(|| name.to_string())
        }
        [(m, p)] if m == ".xml" && (data.starts_with(b"PSIN") || texttable::is_table(data)) => {
            let xml = utf8(&read(p)?, p)?;
            crate::pso::apply(data, virt, &xml)
        }
        [(m, p)] if m == ".xml" && data.starts_with(crate::rbf::MAGIC) => {
            let xml = utf8(&read(p)?, p)?;
            crate::rbf::apply(&xml).with_context(|| name.to_string())
        }
        _ if files.iter().filter(|f| f.0 == ".glb").count() > 1 => bail!(more(".glb")),
        [(m, p)] if m == ".json" && crate::movenet::is_network(data) => {
            crate::movenet::from_json(&utf8(&read(p)?, p)?).with_context(|| format!("{name}: {}", p.display()))
        }
        [(m, p)] if m == ".json" && filters => {
            ensure!(data.len() as u64 == virt as u64, "{name}: frame filters with a physical block, which are not known");
            crate::framefilter::from_json(data, &utf8(&read(p)?, p)?).with_context(|| format!("{name}: {}", p.display()))
        }
        // the pieces, each mod's changes in order, and then the model. The JSON changes no size
        _ if virt > 0 && name.ends_with(&platform.ext("ft")) && files.iter().any(|f| f.0 == ".json") && files.iter().all(|f| [".json", ".glb"].contains(&f.0.as_str())) => {
            let mut edits = Vec::new();
            for (_, p) in files.iter().filter(|f| f.0 == ".json") {
                edits.extend(crate::fragment::edits(data, virt as usize, &utf8(&read(p)?, p)?).with_context(|| format!("{name}: {}", p.display()))?);
            }
            let data = crate::fragment::apply(data, virt as usize, &edits).with_context(|| name.to_string())?;
            match files.iter().find(|f| f.0 == ".glb") {
                Some((_, p)) => model(name, &data, virt, p),
                None => Ok(data),
            }
        }
        // the numbers of each mod's file in order
        _ if virt > 0 && name.ends_with(&platform.ext("pt")) && !files.is_empty() && files.iter().all(|f| f.0 == ".json") => {
            let mut edits = Vec::new();
            for (_, p) in &files {
                edits.extend(crate::particles::edits(data, virt as usize, &utf8(&read(p)?, p)?).with_context(|| format!("{name}: {}", p.display()))?);
            }
            crate::particles::apply(data, virt as usize, &edits).with_context(|| name.to_string())
        }
        // `convert` writes a model beside it, so both are there when the whole folder is taken
        _ if virt > 0 && name.ends_with(&platform.ext("nv")) && files.iter().any(|f| f.0 == ".json") && files.iter().all(|f| [".json", ".glb"].contains(&f.0.as_str())) => {
            for (_, p) in files.iter().filter(|f| f.0 == ".glb") {
                eprintln!("warning: {name}: {} is only to look at, so nothing is taken from it: the changes come from the .json", p.display());
            }
            let mut edits = Vec::new();
            for (_, p) in files.iter().filter(|f| f.0 == ".json") {
                edits.extend(crate::navmesh::edits(data, virt as usize, &utf8(&read(p)?, p)?).with_context(|| format!("{name}: {}", p.display()))?);
            }
            crate::navmesh::apply(data, virt as usize, &edits).with_context(|| name.to_string())
        }
        _ if virt > 0 && name.ends_with(&platform.ext("mmd")) && !files.is_empty() && files.iter().all(|f| f.0 == ".json") => {
            let (block, rest) = data.split_at_checked(virt as usize).with_context(|| format!("{name}: shorter than its virtual block"))?;
            let mut edits = Vec::new();
            for (_, p) in &files {
                edits.extend(crate::matcher::edits(block, &utf8(&read(p)?, p)?).with_context(|| format!("{name}: {}", p.display()))?);
            }
            let mut out = crate::matcher::apply(block, &edits).with_context(|| name.to_string())?;
            out.extend_from_slice(rest);
            Ok(out)
        }
        [(m, p)] if m == ".swf" && crate::menu::is_menu(data) => {
            crate::menu::from_swf(data, &read(p)?).with_context(|| format!("{name}: {}", p.display()))
        }
        [(m, p)] if m == ".glb" && ["dr", "dd", "ft"].iter().any(|x| name.ends_with(&platform.ext(x))) && virt > 0 => {
            model(name, data, virt, p)
        }
        // `new_<name>.glb`: a clip added to the file, beside the file's own `.glb`
        _ if virt > 0 && ["cd", "ad"].iter().any(|x| name.ends_with(&platform.ext(x))) && !files.is_empty() && files.iter().all(|f| f.0 == ".glb" || new_clip(&f.0).is_some()) => {
            let stem = name.rsplit(['/', '\\']).next().unwrap_or(name).trim_end_matches(&platform.ext("cd")).trim_end_matches(&platform.ext("ad"));
            let mut block = crate::clip::Block::new(data, virt as usize).with_context(|| name.to_string())?;
            let mut news: Vec<(String, &PathBuf)> = Vec::new();
            for (n, p) in files.iter().filter_map(|(m, p)| Some((new_clip(m)?.to_ascii_lowercase(), p))) {
                // two mods can add the same clip: the later one wins, as with all files
                match news.iter_mut().find(|o| o.0 == n) {
                    Some(o) => {
                        ensure!(o.1.parent() != p.parent(), "{name}: two files for the clip {n} ({}, {}); only one can be applied", o.1.display(), p.display());
                        eprintln!("note: {name}/new_{n}.glb: two mods add this clip, so it is the one of {}", p.display());
                        o.1 = p;
                    }
                    None => news.push((n, p)),
                }
            }
            let news = news.into_iter().map(|(n, p)| Ok((n, read(p)?))).collect::<Result<Vec<_>>>()?;
            if !news.is_empty() {
                ensure!(name.ends_with(&platform.ext("cd")), "{name}: a new clip goes in a {}, as this file has animations only", platform.ext("cd"));
                for c in crate::newclip::add_all(&mut block, stem, &news).with_context(|| name.to_string())? {
                    new_clip_said(name, &c).iter().for_each(|l| eprintln!("{l}"));
                }
            }
            if let Some((_, p)) = files.iter().find(|f| f.0 == ".glb") {
                if let Some(c) = crate::newclip::alone(&data[..virt as usize], stem, &read(p)?)? {
                    bail!("{} has the clip {c} by itself, and this file holds several. To add it as a new clip, name it {name}/new_<name>.glb. To change the file's own clips, convert the file without a clip's name and edit that", p.display());
                }
                // the glTF animation `convert --clip` named after the clip, edited, back into the clip's values
                let mut anims = crate::clip::animations(&data[..virt as usize]).with_context(|| name.to_string())?;
                // a dictionary's animations are played by clips in other files, which have the length too
                let own = match name.ends_with(&platform.ext("ad")) {
                    true => Err("the clips that play it are in other files"),
                    false => crate::clip::length(&data[..virt as usize]).unwrap_or(Err("its table of clips does not read")),
                };
                let (_, missing, seconds, notes) = crate::clip::from_glb(&read(p)?, &mut anims, stem, own.ok()).with_context(|| format!("{name}: {}", p.display()))?;
                if let Some(s) = seconds {
                    eprintln!("{}", new_length(name, p, s, own));
                }
                for n in notes {
                    eprintln!("warning: {name}: {}: {n}", p.display());
                }
                for m in missing {
                    eprintln!("warning: {name}: {} has no animation named {m}, so that part of the clip stays as it was", p.display());
                }
                block.replace(&anims, seconds.filter(|_| own.is_ok())).with_context(|| name.to_string())?;
            }
            Ok(block.done())
        }
        _ if name.ends_with(&platform.ext("td")) && virt > 0 => {
            // a PNG and a DDS of one texture in one folder: neither would be seen to win (in two mods' folders the later does)
            let stem = |m: &str| m.rsplit_once('.').map_or(m.to_string(), |x| x.0.to_string());
            if let Some((a, b)) = (0..files.len()).flat_map(|b| (0..b).map(move |a| (a, b))).find(|&(a, b)| stem(&files[a].0) == stem(&files[b].0) && files[a].1.parent() == files[b].1.parent()) {
                bail!("{name}: two files for texture {} ({}, {}); only one can be applied", stem(&files[a].0), files[a].1.display(), files[b].1.display());
            }
            let texs = texture::dictionary(platform, data, virt as usize)?;
            let mut out = data.to_vec();
            for (m, p) in &files {
                let stem = m.strip_suffix(".png").or(m.strip_suffix(".dds")).with_context(|| format!("{}: a texture is replaced by a .png or a .dds file named after it", p.display()))?;
                let Some(t) = texs.iter().find(|t| crate::safe(&t.name) == stem) else {
                    match texs.iter().find(|t| crate::safe(&t.name).eq_ignore_ascii_case(stem)) {
                        Some(t) => bail!("{name} has no texture {stem}, but has {}: texture names are case sensitive, so name the file {}{}", t.name, crate::safe(&t.name), &m[stem.len()..]),
                        None => bail!("{name} has no texture {stem}"),
                    }
                };
                let file = read(p)?;
                if m.ends_with(".dds") {
                    let levels = texture::read_dds(t, &file).with_context(|| format!("reading {}", p.display()))?;
                    texture::replace_dds(&mut out, t, &levels).with_context(|| format!("{name}/{stem}"))?;
                } else {
                    let img = texture::read_png(&file).with_context(|| format!("reading {}", p.display()))?;
                    texture::replace(&mut out, t, &img).with_context(|| format!("{name}/{stem}"))?;
                }
            }
            ensure!(out.len() == data.len());
            Ok(out)
        }
        _ if data.starts_with(b"ADAT") => {
            // `new_<name>.<ext>`: a sound added to the bank (awc::add), after the other files' streams are replaced
            let (adds, files): (Vec<_>, Vec<_>) = files.iter().cloned().partition(|(m, _)| m.starts_with("new_"));
            let mut out = if files.is_empty() { data.to_vec() } else { replace_streams(data, name, &files, read, keep)? };
            for (m, p) in &adds {
                let (stem, ext) = m.rsplit_once('.').unwrap_or((m, ""));
                ensure!(SOUND_EXTS.contains(&ext), "{}: a sound is added from an .opus (Ogg Opus), .wav, .ogg (Ogg Vorbis), .flac or .mp3 file", p.display());
                let hash = awc::stream_hash(&stem["new_".len()..]);
                // the new stream is a copy of the bank's first sound (Opus if it has one), so it is what that holds
                let ss = awc::streams(&out)?;
                let like = [0x0B, 0x00].iter().find_map(|&c| ss.iter().position(|s| s.src.is_some() && s.codec == c)).with_context(|| format!("{}: {name} has no Opus or PCM sound to copy, so a sound cannot be added to it", p.display()))?;
                let bytes = crate::sound::for_stream(&ss[like], ext, read(p)?, false).with_context(|| p.display().to_string())?;
                let (added, i) = awc::add(&out, like, hash).with_context(|| p.display().to_string())?;
                out = awc::import(&added, &[(i, bytes)]).with_context(|| p.display().to_string())?;
            }
            Ok(out)
        }
        _ => bail!("{name}: {} is not a converted form of this entry", files.iter().map(|f| f.1.display().to_string()).collect::<Vec<_>>().join(", ")),
    }
}

/// An AWC's streams replaced from `files` (`NNN_hash.<ext>`, or `.<ext>` for the first).
fn replace_streams(data: &[u8], name: &str, files: &[(String, PathBuf)], read: impl Fn(&PathBuf) -> Result<Vec<u8>>, keep: bool) -> Result<Vec<u8>> {
    // a file that does not read is refused by awc::import
    let hashes = awc::names(data).unwrap_or_default();
    let idx = files
        .iter()
        .map(|(m, p)| {
            let (stem, ext) = m.rsplit_once('.').unwrap_or((m, ""));
            // an .xma is a sound's own file, which changes nothing (awc::import)
            ensure!(SOUND_EXTS.contains(&ext) || ext == "xma", "{}: a sound is replaced by an .opus (Ogg Opus), .wav, .ogg (Ogg Vorbis), .flac or .mp3 file", p.display());
            if stem.is_empty() {
                return Ok(0);
            }
            let (i, hash) = stem.split_once('_').and_then(|(n, h)| Some((n.parse::<usize>().ok()?, h))).with_context(|| format!("{m}: not a stream file as convert names them (NNN_hash.opus or NNN_hash.wav)"))?;
            if let Some(ok) = hashes.get(i) {
                ensure!(u32::from_str_radix(hash, 16).is_ok_and(|h| ok.contains(&h)), "{}: stream {i} is {:08x}, not {hash}: name the file {i:03}_{:08x}.{ext}, as convert does", p.display(), ok[0], ok[0]);
            }
            Ok(i)
        })
        .collect::<Result<Vec<usize>>>()?;
    // convert's hash for a stream changed once, so a folder converted again can hold an old and a new name for
    // one stream; in different folders (two installed mods) the later one wins
    let same = |a: usize, b: usize| idx[a] == idx[b] && files[a].1.parent() == files[b].1.parent();
    if let Some((a, b)) = (0..idx.len()).flat_map(|a| (a + 1..idx.len()).map(move |b| (a, b))).find(|&(a, b)| same(a, b)) {
        bail!("{name}: two files for stream {} ({}, {}); only one can be applied", idx[a], files[a].1.display(), files[b].1.display());
    }
    // any sound file is made what its stream holds (sound.rs): Opus for Opus, 16-bit WAV for PCM
    let streams = awc::streams(data).unwrap_or_default();
    let edits = idx
        .into_iter()
        .zip(files)
        .map(|(i, (m, p))| {
            let ext = m.rsplit_once('.').map_or("", |x| x.1);
            let bytes = read(p)?;
            Ok((i, match streams.get(i) { Some(s) => crate::sound::for_stream(s, ext, bytes, keep).with_context(|| p.display().to_string())?, None => bytes }))
        })
        .collect::<Result<Vec<_>>>()?;
    // a refusal names the file: the one that is refused alone
    awc::import(data, &edits).map_err(|err| match edits.iter().zip(files).find_map(|(e, f)| awc::import(data, std::slice::from_ref(e)).err().map(|x| (x, f))) {
        Some((x, (_, p))) => x.context(p.display().to_string()),
        None => err,
    })
}

/// The edited model at `p` in the entry, with a note for what does not follow the edit.
fn model(name: &str, data: &[u8], virt: u64, p: &Path) -> Result<Vec<u8>> {
    let glb = std::fs::read(p).with_context(|| format!("reading {}", p.display()))?;
    let (out, notes) = crate::modeledit::apply_noted(data, virt as usize, &glb).with_context(|| format!("{name}: {}", p.display()))?;
    notes.iter().for_each(|n| eprintln!("note: {name}: {n}"));
    Ok(out)
}

/// The name of the clip that the file `m` of a `.zcd`'s folder adds.
pub(crate) fn new_clip(m: &str) -> Option<&str> {
    m.strip_prefix("new_")?.strip_suffix(".glb")
}

/// What `mod pack` says about a clip added to the file `name`.
fn new_clip_said(name: &str, c: &crate::newclip::Added) -> Vec<String> {
    let of = format!("{name}/new_{}.glb", c.name);
    let mut out = vec![format!("note: {of}: adds the clip {}, a copy of {} with this animation; the game plays it only where something asks for the dictionary {} and the clip {}", c.name, c.like, c.dict, c.name)];
    if let Some(s) = c.other {
        out.push(format!("note: {of}: the new clip is {s:.2} seconds long, and {} is {:.2}", c.like, c.seconds));
    }
    if c.all {
        out.push(format!("warning: {of}: this animation is as long as a whole one that the file's clips play pieces of, and the new clip plays all of it. If you want one piece, cut the rest off in Blender and let the piece start at frame 0"));
    }
    out.extend(c.notes.iter().map(|n| format!("warning: {of}: {n}")));
    out.extend(c.missing.iter().map(|m| format!("warning: {of}: it has no animation named {m}, so that part of the new clip is as in {}", c.like)));
    out
}

/// What `mod pack` says about a glTF animation of `s` seconds, another length than the clip's: `own` is what the clip had, or
/// why it keeps it.
fn new_length(name: &str, p: &Path, s: f32, own: std::result::Result<f32, &str>) -> String {
    match own {
        Ok(old) => format!("note: {name}: the clip is now {s:.2} seconds long, and was {old:.2}"),
        Err(why) => format!("warning: {name}: {} is {s:.2} seconds long, but the clip keeps its length: {why}", p.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `new_<name>.glb` in a `.zcd`'s folder adds a clip, also beside the file's own `.glb`; a `.zad` takes none.
    #[test]
    fn a_new_glb_in_a_clips_folder_adds_a_clip() {
        use crate::clip::tests::{body_and_fingers, slower, three_bones};
        let d = crate::newclip::tests::two();
        let pf = &vicerpf_core::platform::XBOX_SERIES;
        let anims = crate::clip::animations(&d).unwrap();
        let (s, _) = body_and_fingers();
        let dir = std::env::temp_dir().join(format!("vicerpf-new-clip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("new_Strut.glb");
        let own = dir.join("own.glb");
        std::fs::write(&p, slower(&crate::clip::add_to_glb(&three_bones(), &anims[..2], "strut", Some(s)).unwrap().0, 2.0)).unwrap();
        // the file's own, with the animation that `convert --clip` names after it turned
        let mut turned = anims.clone();
        for row in &mut turned[0].slots {
            row[..4].copy_from_slice(&[0.6, 0.0, 0.0, 0.8]);
        }
        std::fs::write(&own, crate::clip::add_to_glb(&three_bones(), &turned, "walks", None).unwrap().0).unwrap();
        let new = ("new_Strut.glb".to_string(), p.clone());
        let made = |name: &str, files: &[(String, PathBuf)]| entry(&[], pf, &d, name, d.len() as u64, files);
        let alone = made("walks.zcd", &[new.clone()]).unwrap();
        let both = made("walks.zcd", &[(".glb".to_string(), own), new.clone()]).unwrap();
        for out in [&alone, &both] {
            let mut names: Vec<_> = crate::newclip::clips(out).unwrap().iter().map(|c| c.name().to_string()).collect();
            names.sort();
            assert_eq!(names, ["strut", "walk", "wave"]);
            assert_eq!(crate::clip::animations(out).unwrap().len(), 6);
        }
        // the edit is in the clip that was there, not in the new one, which has the values that the file had
        let first = |out: &[u8], i: usize| crate::clip::animations(out).unwrap()[i].slots[20][0];
        assert!((first(&both, 0) - 0.6).abs() < 1e-3 && (first(&alone, 0) - 0.6).abs() > 1e-2);
        assert_eq!(first(&both, 4), first(&alone, 4));
        // two mods with the same new clip: the later one's. In one folder there can't be two
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let q = other.join("new_strut.glb");
        let strut = crate::clip::add_to_glb(&three_bones(), &anims[..1], "Strut", Some(s)).unwrap().0;
        std::fs::write(&q, crate::clip::add_to_glb(&strut, &turned[..1], "more", None).unwrap().0).unwrap();
        let later = ("new_strut.glb".to_string(), q);
        assert_eq!(made("walks.zcd", &[new.clone(), later.clone()]).unwrap(), made("walks.zcd", &[later.clone()]).unwrap());
        assert_eq!(made("walks.zcd", &[later, new.clone()]).unwrap(), alone);
        let e = format!("{:#}", made("walks.zcd", &[new.clone(), new.clone()]).unwrap_err());
        assert!(e.contains("two files for the clip strut"), "{e}");
        // one clip by itself is for a new clip, not for the whole file
        let one = dir.join("one.glb");
        std::fs::write(&one, crate::clip::add_to_glb(&three_bones(), &anims[..2], "wave", Some(s)).unwrap().0).unwrap();
        let e = format!("{:#}", made("walks.zcd", &[(".glb".to_string(), one)]).unwrap_err());
        assert!(e.contains("has the clip wave by itself") && e.contains("walks.zcd/new_<name>.glb"), "{e}");
        let e = format!("{:#}", made("walks.zad", &[new]).unwrap_err());
        assert!(e.contains("a new clip goes in a .zcd"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A `.zcd.glb` twice as long as the clip gives the clip its length. A dictionary and a clip that shares its animations
    /// keep theirs, and the warning says why.
    #[test]
    fn a_glb_of_another_length_gives_the_clip_its_length() {
        use crate::clip::tests::{body_and_fingers, one_clip, slower, three_bones};
        let (s, parts) = body_and_fingers();
        let d = one_clip(s, &parts);
        let glb = crate::clip::add_to_glb(&three_bones(), &crate::clip::animations(&d).unwrap(), "walk", Some(s)).unwrap().0;
        let p = std::env::temp_dir().join(format!("vicerpf-length-{}.glb", std::process::id()));
        std::fs::write(&p, slower(&glb, 2.0)).unwrap();
        let made = |d: &[u8], name: &str| {
            let out = entry(&[], &vicerpf_core::platform::XBOX_SERIES, d, name, d.len() as u64, &[(".glb".to_string(), p.clone())]).unwrap();
            (crate::clip::length(&out).unwrap(), crate::clip::animations(&out).unwrap().iter().map(|a| a.frames).collect::<Vec<_>>())
        };
        let (new, frames) = made(&d, "x/walk.zcd");
        assert!((new.unwrap() - 2.0 * s).abs() < 1e-3, "{new:?}");
        assert_eq!(frames, [81, 28]);
        assert_eq!(made(&d, "x/walk.zad"), (Ok(s), vec![41, 15]));
        let mut two = d.clone();
        two[0x1B0..0x1B4].copy_from_slice(&[2, 0, 2, 0]);
        let (why, frames) = made(&two, "x/walk.zcd");
        assert_eq!(frames, [41, 15]);
        let _ = std::fs::remove_file(&p);
        let say = |own| new_length("x/walk.zcd", Path::new("m.glb"), 2.0 * s, own);
        assert_eq!(say(Ok(s)), "note: x/walk.zcd: the clip is now 2.67 seconds long, and was 1.33");
        assert_eq!(say(why), "warning: x/walk.zcd: m.glb is 2.67 seconds long, but the clip keeps its length: it is put together from more than one list of animations");
    }

    #[test]
    fn an_rbf_entry_is_written_again_from_its_xml() {
        // RBF0, no version word, the element A with no attributes and nothing in it
        let d = b"RBF0\x00\x00\x01\x00A\x00\x00\x00\x00\x00\x00\xFF\xFF";
        let p = std::env::temp_dir().join(format!("vicerpf-rbf-{}.xml", std::process::id()));
        std::fs::write(&p, "<rbf><A/></rbf>").unwrap();
        let files = vec![(".xml".to_string(), p.clone())];
        let r = entry(&[], &vicerpf_core::platform::XBOX_SERIES, d, "x.zmt", 0, &files);
        std::fs::write(&p, "<rbf><A n=\"int:1\"/></rbf>").unwrap();
        let e = entry(&[], &vicerpf_core::platform::XBOX_SERIES, d, "x.zmt", 0, &files).unwrap();
        let _ = std::fs::remove_file(&p);
        assert_eq!(r.unwrap(), d);
        assert_eq!(e.len(), d.len() + 2 + 2 + 1 + 4, "an attribute: token, name length, name, 4 bytes");
    }

    #[test]
    fn a_png_and_a_dds_for_one_texture_in_one_folder_are_refused() {
        let files = vec![("t.png".to_string(), PathBuf::from("m/x.ztd/t.png")), ("t.dds".to_string(), PathBuf::from("m/x.ztd/t.dds"))];
        let err = format!("{:#}", entry(&[], &vicerpf_core::platform::XBOX_SERIES, b"", "x.ztd", 16, &files).unwrap_err());
        assert!(err.contains("two files for texture t") && err.contains("t.png") && err.contains("t.dds"), "{err}");
    }

    /// Every `step`th texture dictionary of the package (VICERPF_GAME_DIR; VICERPF_STEP, default 50): each
    /// texture as `convert --dds` writes it (every level), then all of them back the way `mod pack` takes
    /// them (`entry`): the entry's own bytes. A texture of a pixel format with a PNG form other than RGBA8
    /// and R16 also goes in from its PNG over zeros: its level 0 comes back. Prints the dictionaries, the
    /// textures by DXGI format, and the textures that have no DDS, by why.
    #[test]
    #[ignore]
    fn dictionaries_come_back_from_their_dds_files() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let step: usize = std::env::var("VICERPF_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(50);
        let tmp = std::env::temp_dir().join(format!("vicerpf-ddsback-{}", std::process::id()));
        let (mut seen, mut dicts, mut by, mut left) = (0, Vec::new(), std::collections::BTreeMap::<u32, usize>::new(), std::collections::BTreeMap::<String, usize>::new());
        let mut pngs = std::collections::BTreeMap::<u32, usize>::new();
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.ty == Some(5) && e.virt > 0) {
                seen += 1;
                if seen % step != 0 {
                    continue;
                }
                let (d, name) = (a.read(&ctx.exe, e).unwrap(), ctx.name(e));
                let folder = tmp.join(dicts.len().to_string());
                std::fs::create_dir_all(&folder).unwrap();
                let mut files = Vec::new();
                for t in texture::dictionary(ctx.exe.platform, &d, e.virt as usize).unwrap() {
                    match texture::levels(&t) {
                        Ok(levels) => {
                            let p = folder.join(format!("{}.dds", crate::safe(&t.name)));
                            std::fs::write(&p, texture::dds(&t, &levels)).unwrap();
                            files.push((format!("{}.dds", crate::safe(&t.name)), p));
                            *by.entry(t.format.dxgi).or_default() += 1;
                            if let (24 | 29 | 34 | 49 | 61 | 65, Ok(png)) = (t.format.dxgi, texture::png(&t, &levels[0])) {
                                let mut zeros = d.clone();
                                zeros[t.at..t.at + t.data.len()].fill(0);
                                let t0 = texture::Texture { data: vec![0; t.data.len()], name: t.name.clone(), ..t };
                                assert!(texture::replace(&mut zeros, &t0, &texture::read_png(&png).unwrap()).unwrap());
                                let back = texture::Texture { data: zeros[t0.at..t0.at + t0.data.len()].to_vec(), ..t0 };
                                assert!(texture::level0(&back).unwrap() == levels[0], "{}/{name}/{}", a.label, back.name);
                                *pngs.entry(back.format.dxgi).or_default() += 1;
                            }
                        }
                        Err(err) => *left.entry(format!("DXGI {}: {err:#}", t.format.dxgi)).or_default() += 1,
                    }
                }
                assert!(entry(&[], ctx.exe.platform, &d, &name, e.virt, &files).unwrap() == d, "{}/{name}", a.label);
                dicts.push(format!("{}/{name} ({} textures)", a.label, files.len()));
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
        println!("{} of {seen} dictionaries came back as their own bytes from {} DDS files:", dicts.len(), by.values().sum::<usize>());
        for x in &dicts {
            println!("  {x}");
        }
        println!("by DXGI format: {by:?}
level 0 back from the PNG: {pngs:?}
without a DDS: {left:#?}");
        assert!(!dicts.is_empty());
    }

    /// A JSON saved with a byte order mark (Notepad, PowerShell) and an upper-case extension is taken;
    /// UTF-16 and another encoding are refused with the file and what to do.
    #[test]
    fn a_json_with_a_byte_order_mark_is_taken() {
        let d = crate::texttable::tests::table();
        let p = std::env::temp_dir().join(format!("vicerpf-bom-{}.json", std::process::id()));
        let run = |bytes: &[u8]| {
            std::fs::write(&p, bytes).unwrap();
            entry(&[], &vicerpf_core::platform::XBOX_SERIES, &d, "t", 0, &[(".JSON".to_string(), p.clone())]).map_err(|e| format!("{e:#}"))
        };
        let want = crate::texttable::apply(&d, &[(0x7C40_7083, "Money".into())]).unwrap();
        assert_eq!(run(b"\xEF\xBB\xBF{\r\n  \"0x7C407083\": \"Money\"\r\n}\r\n").unwrap(), want);
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("{\"0x7C407083\": \"Money\"}".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let err = run(&utf16).unwrap_err();
        assert!(err.contains(&p.display().to_string()) && err.contains("is UTF-16 (Unicode): save it as UTF-8"), "{err}");
        assert!(run(b"{\"0x7C407083\": \"Tom\xE1s\"}").unwrap_err().contains("is not UTF-8 (another encoding): save it as UTF-8"));
        let _ = std::fs::remove_file(&p);
    }

    /// A texture named in another letter case than the dictionary's says so, with the name to give.
    #[test]
    fn a_texture_name_in_another_letter_case_is_named() {
        const VIRT: usize = 0x200;
        let mut d = vec![0u8; VIRT + 0x1000];
        let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        let v = |o: u64| (0x5000_0000 + o).to_le_bytes();
        put(0x20, &v(0x40)); // hashes, count, texture pointers, count
        put(0x28, &1u16.to_le_bytes());
        put(0x30, &v(0x50));
        put(0x38, &1u16.to_le_bytes());
        put(0x50, &v(0x60));
        put(0x68, &1024u32.to_le_bytes()); // 32x32 RGBA8
        put(0x6C, &4u16.to_le_bytes());
        put(0x78, &0x6000_0000u64.to_le_bytes());
        put(0x90, &v(0x120)); // the name, 8 bytes in
        put(0x128, b"Busy\0");
        put(0x98, &[32, 0, 32, 0, 1, 0]);
        put(0x9F, &[28, 5, 0, 1]);
        let files = vec![("busy.PNG".to_string(), PathBuf::from("m/x.ztd/busy.PNG"))];
        let err = format!("{:#}", entry(&[], &vicerpf_core::platform::XBOX_SERIES, &d, "x.ztd", VIRT as u64, &files).unwrap_err());
        assert!(err.contains("x.ztd has no texture busy, but has Busy: texture names are case sensitive, so name the file Busy.png"), "{err}");
    }

    #[test]
    fn two_xml_files_for_one_entry_are_refused() {
        let files = vec![(".xml".to_string(), PathBuf::from("a/x.xml")), (".xml".to_string(), PathBuf::from("b/x.xml"))];
        let err = format!("{:#}", entry(&[], &vicerpf_core::platform::XBOX_SERIES, b"PSIN", "x.pso", 0, &files).unwrap_err());
        assert!(err.contains("more than one .xml") && err.contains("a/x.xml") && err.contains("b/x.xml"), "{err}");
    }

    #[test]
    fn an_opus_and_a_wav_file_for_one_stream_are_refused() {
        let files = vec![("000_0427cff8.opus".to_string(), PathBuf::from("s/000_0427cff8.opus")), ("000_0427cff8.wav".to_string(), PathBuf::from("s/000_0427cff8.wav"))];
        let err = format!("{:#}", entry(&[], &vicerpf_core::platform::XBOX_SERIES, b"ADAT", "s.awc", 0, &files).unwrap_err());
        assert!(err.contains("two files for stream 0"), "{err}");
    }

    #[test]
    fn two_files_for_one_stream_are_refused() {
        let files = vec![("000_0427cff8.opus".to_string(), PathBuf::from("s/000_0427cff8.opus")), ("001_aa.opus".to_string(), PathBuf::from("s/001_aa.opus")), ("000_03bdb978.opus".to_string(), PathBuf::from("s/000_03bdb978.opus"))];
        let err = format!("{:#}", entry(&[], &vicerpf_core::platform::XBOX_SERIES, b"ADAT", "s.awc", 0, &files).unwrap_err());
        assert!(err.contains("two files for stream 0") && err.contains("000_0427cff8") && err.contains("000_03bdb978"), "{err}");
        // two mods' folders: not refused here (it goes on to read the files, which do not exist)
        let files = vec![("000_a.opus".to_string(), PathBuf::from("m1/s/000_a.opus")), ("000_a.opus".to_string(), PathBuf::from("m2/s/000_a.opus"))];
        let err = format!("{:#}", entry(&[], &vicerpf_core::platform::XBOX_SERIES, b"ADAT", "s.awc", 0, &files).unwrap_err());
        assert!(!err.contains("two files") && err.contains("m1"), "{err}");
    }
}
