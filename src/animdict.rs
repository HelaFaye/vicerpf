//! Animation dictionaries (`.zad`, type 78), and the one a clip (`.zcd`, type 67) carries, to JSON. The format is
//! in docs/FORMAT.md, "Types 78, 69, 109 and 67, 70, 102"; in short:
//!
//! - The root: the name at +0x38 (a pointer, length u16 +0x40; or, when the byte +0x47 is negative, the text itself,
//!   its length in that byte's low 7 bits), buckets at +0x48 (u32 +0x50 of them), each a chain of nodes `{ u32 key, u32, pointer, pointer to the next }`, the number
//!   of nodes at +0x58, the joaat of the name at +0x68.
//! - A node's object: the root at +0x18, the name at +0x30 (ends at a zero byte), and an animation as a clip has it (src/clip.rs), 0x10 bytes in.
//! - A clip's root has the same fields for its own nodes, and items at +0x70 (16 bytes, count u16 +0x78): a pointer
//!   and, at +0x0C, a byte that is 1 when the pointer is to a dictionary of this kind inside the clip.

use crate::clip::{animation, ptr, u16_at, u32_at, Animation};
use crate::psin::Dict;
use anyhow::{ensure, Context, Result};
use vicerpf_core::hash::joaat;

/// One dictionary: its name, and each animation's name and place (what `clip::animation` takes).
pub struct AnimDict {
    pub name: String,
    pub anims: Vec<(String, usize)>,
}

/// The kinds of track that have a name (docs/FORMAT.md, Clips).
pub(crate) const KINDS: [&str; 16] = [
    "bonerotation", "bonetranslation", "bonescale", "genericcontrol", "generictranslation", "genericrotation", "cameratranslation", "camerarotation",
    "footcyclephase", "facialtranslation", "moverabsolutetranslation", "moverabsoluterotation", "moverabsolutescale", "moverdeltatranslation",
    "moverdeltarotation", "moverdeltascale",
];

/// The text of the 16 bytes at `o`: a pointer and a length, or a short text itself with its length in the last byte.
pub(crate) fn text(d: &[u8], o: usize) -> Result<String> {
    let last = *d.get(o + 15).context("a name runs past the end")?;
    let (at, n) = if last & 0x80 != 0 { (o, (last & 0x7F) as usize) } else { (ptr(d, o).context("a name that points nowhere")?, u16_at(d, o + 8)? as usize) };
    ensure!(at != o || n < 16, "a name of {n} bytes in the place of 15");
    let b = d.get(at..at + n).context("a name runs past the end")?;
    Ok(std::str::from_utf8(b).context("a name that is not text")?.to_string())
}

/// The dictionary whose root is at `at` of the virtual block `d`.
pub fn read(d: &[u8], at: usize) -> Result<AnimDict> {
    let name = text(d, at + 0x38)?;
    ensure!(u32_at(d, at + 0x68)? == joaat(&name), "the dictionary {name} has another name's hash");
    let (buckets, count) = (u32_at(d, at + 0x50)? as usize, u32_at(d, at + 0x58)? as usize);
    ensure!(buckets <= d.len() / 8 && count <= d.len() / 24, "the dictionary {name}: {buckets} buckets, {count} animations");
    let mut anims = Vec::new();
    if buckets > 0 {
        let pb = ptr(d, at + 0x48).context("a dictionary without its buckets")?;
        for b in 0..buckets {
            let mut next = ptr(d, pb + 8 * b);
            while let Some(n) = next {
                ensure!(anims.len() < count, "the dictionary {name} has more animations than its count, {count}");
                let key = u32_at(d, n)?;
                ensure!(key as usize % buckets == b, "the dictionary {name}: an animation in another's bucket");
                let o = ptr(d, n + 8).context("an animation that points nowhere")?;
                ensure!(ptr(d, o + 0x18) == Some(at), "an animation of another dictionary");
                let at = ptr(d, o + 0x30).context("an animation whose name points nowhere")?;
                let len = d[at..].iter().position(|&b| b == 0).context("an animation's name runs past the end")?;
                let path = std::str::from_utf8(&d[at..at + len]).context("an animation's name that is not text")?.to_string();
                let file = path.rsplit(['/', ':']).next().unwrap_or(&path);
                ensure!(joaat(file.trim_end_matches(".anim")) == key, "the animation {path} has another name's key");
                anims.push((path, o + 0x10));
                next = ptr(d, n + 16);
            }
        }
    }
    ensure!(anims.len() == count, "the dictionary {name} has {} animations, its count says {count}", anims.len());
    Ok(AnimDict { name, anims })
}

/// The dictionaries a clip carries.
pub fn of_clip(d: &[u8]) -> Result<Vec<AnimDict>> {
    let n = u16_at(d, 0x78)? as usize;
    if n == 0 {
        return Ok(Vec::new());
    }
    let items = ptr(d, 0x70).context("a clip without its items")?;
    let mut out = Vec::new();
    for i in 0..n {
        let o = items + 16 * i;
        if d.get(o + 12).context("an item past the end")? & 1 != 0 {
            out.push(read(d, ptr(d, o).context("an item that points nowhere")?)?);
        }
    }
    Ok(out)
}

/// How many animations the dictionaries hold, when every value of each decodes.
pub fn count(d: &[u8], dicts: &[AnimDict]) -> Result<usize> {
    let (mut n, mut size) = (0, 0);
    for (path, at) in dicts.iter().flat_map(|x| &x.anims) {
        crate::clip::add(&mut size, &animation(d, *at).with_context(|| path.clone())?)?;
        n += 1;
    }
    Ok(n)
}

/// A number as JSON has it: the shortest text that reads back the same, null for a value no channel sets.
fn num(v: f32) -> String {
    if v.is_finite() { format!("{v}") } else { "null".into() }
}

/// Track `i`'s values: one when no frame changes it, else one for each frame.
fn values(a: &Animation, i: usize, format: u32) -> (bool, String) {
    let n = match format { 0 => 4, 2 => 3, _ => 1 };
    let one = |r: &[f32]| if n == 1 { num(r[0]) } else { format!("[{}]", r.iter().map(|v| num(*v)).collect::<Vec<_>>().join(",")) };
    let rows: Vec<&[f32]> = a.slots.iter().map(|r| &r[4 * i..4 * i + n]).collect();
    let still = rows.windows(2).all(|w| w[0].iter().zip(w[1]).all(|(x, y)| x.to_bits() == y.to_bits()));
    match rows.first() {
        Some(r) if still => (true, one(r)),
        _ => (false, format!("[{}]", rows.iter().map(|r| one(r)).collect::<Vec<_>>().join(","))),
    }
}

/// The dictionaries as JSON, a line for each track.
pub fn to_json(d: &[u8], dicts: &[AnimDict], names: &Dict) -> Result<String> {
    let kinds: Vec<(u32, &str)> = KINDS.iter().map(|k| (joaat(k), *k)).collect();
    let q = |s: &str| serde_json::Value::from(s).to_string();
    let named = |h: u32| (names.0)(h).unwrap_or_else(|| format!("0x{h:08X}"));
    let (mut out, mut size) = (Vec::new(), 0);
    for dict in dicts {
        let mut anims = Vec::new();
        for (path, x) in &dict.anims {
            let a = animation(d, *x).with_context(|| path.clone())?;
            crate::clip::add(&mut size, &a)?;
            let tracks: Vec<String> = a.tracks.iter().enumerate().map(|(i, &(bone, kind, format))| {
                let kind = kinds.iter().find(|k| k.0 == kind).map_or_else(|| named(kind), |k| k.1.to_string());
                let bone = if bone == 0 { String::new() } else { named(bone) };
                let (still, v) = values(&a, i, format);
                format!("        {{\"bone\": {}, \"kind\": {}, \"{}\": {v}}}", q(&bone), q(&kind), if still { "value" } else { "values" })
            }).collect();
            anims.push(format!("      {{\"name\": {}, \"frames\": {}, \"seconds\": {}, \"tracks\": [\n{}\n      ]}}", q(path), a.frames, num(a.duration), tracks.join(",\n")));
        }
        out.push(format!("    {{\"name\": {}, \"animations\": [\n{}\n    ]}}", q(&dict.name), anims.join(",\n")));
    }
    Ok(format!("{{\n  \"dictionaries\": [\n{}\n  ]\n}}\n", out.join(",\n")))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::clip::{write_sequence, ROTATION};

    /// A made-up dictionary of one animation: a still bone and a moving value over five frames.
    pub(crate) fn made_up() -> Vec<u8> {
        const B: u64 = 0x5000_0000;
        let tracks = [(joaat("skel_head"), ROTATION, 0), (0, joaat("genericcontrol"), 4)];
        let nan = f32::NAN;
        let rows: Vec<Vec<f32>> = (0..5).map(|f| vec![0.0, 0.0, 0.0, 1.0, f as f32 * 0.5, nan, nan, nan]).collect();
        let mut hdr = vec![0u8; 0x20];
        hdr[0x1E] = 11;
        let seq = write_sequence(&hdr, &tracks, &rows).unwrap();
        let mut d = vec![0u8; 0x300];
        let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        let name = "cin@made_up_t01";
        let path = "pack:/cinematic@made_up@60_0.anim";
        put(0x38, &(B + 0x200).to_le_bytes());
        put(0x40, &(name.len() as u16).to_le_bytes());
        put(0x48, &(B + 0x80).to_le_bytes());
        put(0x50, &3u32.to_le_bytes());
        put(0x58, &1u32.to_le_bytes());
        put(0x68, &joaat(name).to_le_bytes());
        let key = joaat("cinematic@made_up@60_0");
        put(0x80 + 8 * (key as usize % 3), &(B + 0xA0).to_le_bytes());
        put(0xA0, &key.to_le_bytes());
        put(0xA8, &(B + 0xC0).to_le_bytes());
        let o = 0xC0;
        put(o + 0x18, &B.to_le_bytes());
        put(o + 0x24, &5u16.to_le_bytes());
        put(o + 0x26, &16u16.to_le_bytes());
        put(o + 0x28, &(4.0f32 / 60.0).to_le_bytes());
        put(o + 0x30, &(B + 0x220).to_le_bytes());
        put(o + 0x50, &(B + 0x260).to_le_bytes());
        put(o + 0x58, &[1, 0, 1, 0]);
        put(o + 0x60, &(B + 0x270).to_le_bytes());
        put(o + 0x68, &[2, 0, 2, 0]);
        put(0x200, name.as_bytes());
        put(0x220, path.as_bytes());
        put(0x260, &(B + 0x300).to_le_bytes());
        for (i, t) in tracks.iter().enumerate() {
            put(0x270 + 12 * i, &[t.0.to_le_bytes(), t.1.to_le_bytes(), t.2.to_le_bytes()].concat());
        }
        d.extend(seq);
        d
    }

    #[test]
    fn a_dictionary_goes_to_json() {
        let d = made_up();
        let dict = read(&d, 0).unwrap();
        assert_eq!((dict.name.as_str(), dict.anims.len()), ("cin@made_up_t01", 1));
        let names = |h: u32| (h == joaat("skel_head")).then(|| "SKEL_Head".to_string());
        let v: serde_json::Value = serde_json::from_str(&to_json(&d, &[dict], &Dict(&names)).unwrap()).unwrap();
        let a = &v["dictionaries"][0]["animations"][0];
        assert_eq!((a["name"].as_str(), a["frames"].as_u64()), (Some("pack:/cinematic@made_up@60_0.anim"), Some(5)));
        assert_eq!(a["tracks"][0]["bone"], "SKEL_Head");
        assert_eq!(a["tracks"][0]["kind"], "bonerotation");
        assert_eq!(a["tracks"][0]["value"], serde_json::json!([0, 0, 0, 1]));
        let moving: Vec<f64> = a["tracks"][1]["values"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        assert!(moving.iter().enumerate().all(|(f, x)| (x - f as f64 * 0.5).abs() < 1e-3), "{moving:?}");
    }

    #[test]
    fn a_short_name_is_in_the_root_itself() {
        let mut d = made_up();
        d[0x38..0x48].copy_from_slice(b"sb_made_up\0\0\0\0\0\x8A");
        d[0x68..0x6C].copy_from_slice(&joaat("sb_made_up").to_le_bytes());
        assert_eq!(read(&d, 0).unwrap().name, "sb_made_up");
        d[0x47] = 0xFF;
        assert!(read(&d, 0).is_err());
    }

    #[test]
    fn a_broken_dictionary_is_an_error() {
        // a wrong count, a wrong key, a chain that comes back to itself, a cut file: an error each, no panic and no loop
        let good = made_up();
        let mut d = good.clone();
        d[0x58] = 2;
        assert!(read(&d, 0).is_err());
        let mut d = good.clone();
        d[0xA0] ^= 3;
        assert!(read(&d, 0).is_err());
        let mut d = good.clone();
        d[0xB0..0xB8].copy_from_slice(&0x5000_00A0u64.to_le_bytes());
        assert!(read(&d, 0).is_err());
        for n in 0..good.len() {
            let _ = read(&good[..n], 0).and_then(|x| to_json(&good[..n], &[x], &Dict(&|_| None)));
        }
    }

    /// Every `.zad` and `.zcd` of the package (VICERPF_GAME_DIR; with `VICERPF_EVERY` = n only each nth one, from the
    /// `VICERPF_FROM`th, so n runs side by side cover them all):
    /// the dictionary reads, holds the animations `clip::animations` finds by their shape and no other, each
    /// decodes and goes to JSON, and the values put back unchanged give the entry's own bytes. The first 40 that
    /// fail go to the folder `VICERPF_DUMP`, if it is set.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_animation_dictionary() {
        use rayon::prelude::*;
        use std::collections::BTreeMap;
        use std::sync::Mutex;
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let var = |k: &str, or: usize| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
        let (every, from) = (var("VICERPF_EVERY", 1).max(1), var("VICERPF_FROM", 0));
        let archives = ctx.archives(&dir).unwrap();
        let pf = ctx.exe.platform;
        let all: Vec<_> = archives.iter().flat_map(|a| a.entries.iter().map(move |e| (a, e))).filter(|(_, e)| e.virt > 0).filter_map(|(a, e)| {
            let name = ctx.name(e);
            let zad = name.ends_with(&pf.ext("ad"));
            (zad || name.ends_with(&pf.ext("cd"))).then_some((a, e, name, zad))
        }).skip(from).step_by(every).collect();
        let c = Mutex::new(BTreeMap::<String, usize>::new());
        let bump = |k: String, n: usize| *c.lock().unwrap().entry(k).or_default() += n;
        all.par_iter().for_each(|(a, e, name, zad)| {
            let ext = if *zad { "zad" } else { "zcd" };
            let check = || -> Result<()> {
                let data = a.read(&ctx.exe, e)?;
                let d = data.get(..e.virt as usize).context("shorter than its virtual block")?;
                bump(format!("{ext}: physical block {}", data.len() > d.len()), 1);
                let dicts = if *zad { vec![read(d, 0)?] } else { of_clip(d)? };
                bump(format!("{ext}: {} dictionaries", dicts.len()), 1);
                let file = name.rsplit('/').next().unwrap_or(name);
                bump(format!("{ext}: named as its file {}", dicts.first().is_some_and(|x| file.trim_end_matches(&format!(".{ext}")) == x.name)), 1);
                let count: usize = dicts.iter().map(|x| x.anims.len()).sum();
                let found = crate::clip::animations(d)?;
                let size: usize = found.iter().map(|a| a.frames * a.tracks.len() * 4).sum();
                bump(format!("{ext}: fewer than 2^{:02} values", size.max(1).ilog2() + 1), 1);
                ensure!(count == found.len(), "{count} animations in the dictionary, {} by their shape", found.len());
                bump(format!("{ext}: animations"), count);
                if let Some(cut) = crate::clip::cut_sequence(&data, e.virt as usize) {
                    anyhow::bail!("{cut}");
                }
                let takes = crate::clip::takes(&found)?.into_iter().max().map_or(0, |m| m + 1);
                bump(format!("{ext}: {takes} glTF animations"), 1);
                for (words, bits) in crate::clip::header_words(d)? {
                    bump(format!("{ext}: sequences whose +0x1A is their type 5 words {words}"), 1);
                    bump(format!("{ext}: sequences with {bits}"), 1);
                }
                for a in &found {
                    bump(format!("{ext}: rate {:.2}", (a.frames as f32 - 1.0) / a.duration), 1);
                    for (t, &(_, kind, format)) in a.tracks.iter().enumerate() {
                        let n = match format { 0 => 4, 2 => 3, _ => 1 };
                        let unset = a.slots.iter().any(|r| r[4 * t..4 * t + n].iter().any(|v| !v.is_finite()));
                        bump(format!("{ext}: tracks of kind {kind:08X} format {format}{}", if unset { ", a value not set" } else { "" }), 1);
                    }
                }
                let json = to_json(d, &dicts, &Dict(&|_| None))?;
                serde_json::from_str::<serde_json::Value>(&json)?;
                bump(format!("{ext}: bytes in"), data.len());
                bump(format!("{ext}: bytes of JSON"), json.len());
                ensure!(crate::clip::replace(&data, e.virt as usize, &found, None)? == data, "put back unchanged, the bytes differ");
                Ok(())
            };
            match check() {
                Ok(()) => bump(format!("{ext}: PASS"), 1),
                Err(err) => {
                    let why = format!("{err:#}");
                    bump(format!("{ext}: FAIL"), 1);
                    if c.lock().unwrap().iter().filter(|(k, _)| k.contains("e.g.")).count() < 40 {
                        bump(format!("{ext}: e.g. {}/{name}: {}", a.label, why.chars().take(140).collect::<String>()), 1);
                        if let Ok(to) = std::env::var("VICERPF_DUMP") {
                            let _ = a.read(&ctx.exe, e).map(|d| std::fs::write(std::path::Path::new(&to).join(name.rsplit('/').next().unwrap_or(name)), d));
                        }
                    }
                }
            }
        });
        let c = c.into_inner().unwrap();
        for (k, n) in &c {
            println!("{n:>12}  {k}");
        }
        assert!(c.keys().all(|k| !k.contains("FAIL")) && c.contains_key("zad: PASS"));
    }
}
