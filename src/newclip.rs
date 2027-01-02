//! A clip added to a `.zcd` (type 67) from `new_<name>.glb`. The fields are in docs/FORMAT.md, "A clip added to a file".
//!
//! The new clip is a copy of one the file has, with animations of its own. The game sets up each object a pointer leads to
//! once, and stops when it meets one twice, so the copy shares nothing that has a pointer in it. The one part it can share are
//! the values its events and properties point back to, as the game's own clips do.

use crate::animdict::text;
use crate::clip::{add, animation, cut_name, f32_at, from_glb, heads, piece, plays, ptr, sequences, take_name, takes, u16_at, u32_at, Animation, Block, Whole, ROTATION, SAME_LENGTH, TRANSLATION};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::collections::HashSet;
use vicerpf_core::hash::joaat;

/// A clip of a file.
#[derive(Clone)]
pub(crate) struct Clip {
    at: usize,
    /// the hash of its dictionary's name, and its own name's
    dict: u32,
    key: u32,
    /// `pack:/<name>.clip`
    path: String,
}

impl Clip {
    pub(crate) fn name(&self) -> &str {
        let file = self.path.rsplit('/').next().unwrap_or(&self.path);
        file.strip_suffix(".clip").unwrap_or(file)
    }

    /// The name of its dictionary: the file's, `stem`, or in the `mega_` files the folder of its path.
    fn dictionary(&self, stem: &str) -> String {
        let folder = self.path.trim_start_matches("pack:/").rsplit_once('/').map_or("", |p| p.0);
        [stem, folder].into_iter().find(|n| joaat(&n.to_ascii_lowercase()) == self.dict).map_or(format!("0x{:08x}", self.dict), str::to_string)
    }
}

/// What `new_<name>.glb` became.
pub struct Added {
    pub name: String,
    /// the dictionary that a script asks for
    pub dict: String,
    /// the clip it is a copy of, and its seconds
    pub like: String,
    pub seconds: f32,
    /// that clip plays only a piece of its animations
    pub piece: bool,
    /// it does, and the glTF animation is as long as a whole one, so the new clip has all of it
    pub all: bool,
    /// the seconds of the glTF animation, when they are others than the clip's
    pub other: Option<f32>,
    pub notes: Vec<String>,
    /// the glTF animations it would need and does not have
    pub missing: Vec<String>,
}

/// The clips of `d`, a decoded `.zcd`.
pub(crate) fn clips(d: &[u8]) -> Result<Vec<Clip>> {
    let (n, count) = (u32_at(d, 0x50)? as usize, u32_at(d, 0x58)? as usize);
    ensure!(n <= d.len() / 8 && count <= d.len() / 0x18, "clip: {n} buckets, {count} clips");
    let mut out = Vec::new();
    for k in 0..n {
        let mut node = ptr(d, ptr(d, 0x48).context("clip: no table of clips")? + 8 * k);
        while let Some(o) = node {
            ensure!(out.len() < count, "clip: more clips than its count, {count}");
            let (key, dict) = (u32_at(d, o)?, u32_at(d, o + 4)?);
            ensure!(chain(dict, key, n) == k, "clip: a clip in another's bucket");
            let at = ptr(d, o + 8).context("clip: a clip that points nowhere")?;
            out.push(Clip { at, dict, key, path: text(d, at + 0x28)? });
            node = ptr(d, o + 0x10);
        }
    }
    ensure!(out.len() == count, "clip: {} clips, its count says {count}", out.len());
    Ok(out)
}

/// The names of `all`, sorted: with the dictionary before it where another has a clip of that name too.
pub(crate) fn names(all: &[Clip]) -> Vec<String> {
    let mut out: Vec<_> = all.iter().map(|c| match all.iter().filter(|o| o.name() == c.name()).count() {
        1 => c.name().to_string(),
        _ => c.path.trim_start_matches("pack:/").trim_end_matches(".clip").to_string(),
    }).collect();
    out.sort();
    out
}

/// What the clip `want` of the file `d` shows: each animation it plays from where it starts it to where it ends, its name and its
/// seconds. `want` is its name, with its dictionary before it where the file has several.
pub(crate) fn shown(d: &[u8], want: &str) -> Result<(Vec<Animation>, String, f32)> {
    let all = clips(d)?;
    let want = want.trim_end_matches(['/', '\\']).replace('\\', "/").to_ascii_lowercase();
    let want = want.strip_suffix(".clip").unwrap_or(&want);
    let is = |c: &&Clip| c.name().eq_ignore_ascii_case(want) || c.path.trim_start_matches("pack:/").trim_end_matches(".clip").eq_ignore_ascii_case(want);
    let found: Vec<_> = all.iter().filter(is).collect();
    let listed = |c: &[Clip]| crate::clip::listed(&names(c));
    let c = match &found[..] {
        [c] => *c,
        [] => bail!("it has no clip {want}: it has {}", listed(&all)),
        _ => bail!("{} of its dictionaries have a clip {want}: put the dictionary before it, one of {}", found.len(), crate::clip::listed(&names(&all).into_iter().filter(|n| n.to_ascii_lowercase().ends_with(&format!("/{want}"))).collect::<Vec<_>>())),
    };
    let w = plays(d, c.at)?.map_err(|why| anyhow::anyhow!("the clip {want} can't be taken by itself: {why}"))?.0;
    let mut size = 0;
    let anims = w.entries.iter().map(|&(e, x)| {
        let a = animation(d, x)?;
        add(&mut size, &a)?;
        piece(&a, f32_at(d, e + 0x28)?, f32_at(d, e + 0x2C)?)
    }).collect::<Result<Vec<_>>>()?;
    Ok((anims, c.name().to_string(), f32_at(d, c.at + 0x78)?))
}

/// The clip of `d` whose name the only animation of `glb` has, when `d` has more clips: `convert --clip <file>/<clip>` wrote it, so
/// it is that clip's piece and not the file's whole animations.
pub(crate) fn alone(d: &[u8], stem: &str, glb: &[u8]) -> Result<Option<String>> {
    let (j, _) = crate::clip::split_glb(glb)?;
    let Some([a]) = j["animations"].as_array().map(|a| &a[..]) else { return Ok(None) };
    let n = a["name"].as_str().unwrap_or_default();
    let all = clips(d).unwrap_or_default();
    Ok(all.iter().find(|c| all.len() > 1 && !named(n, stem) && named(n, c.name())).map(|c| c.name().to_string()))
}

fn chain(dict: u32, key: u32, buckets: usize) -> usize {
    (((dict as u64) << 32 | key as u64) % buckets as u64) as usize
}

/// Adds a clip to the file `b` for each of `news` (the name, the glTF binary). `stem` is the file's name, which `convert`
/// gives its glTF animations.
pub fn add_all(b: &mut Block, stem: &str, news: &[(String, Vec<u8>)]) -> Result<Vec<Added>> {
    let old = clips(&b.v)?;
    let mut made = Vec::new();
    for (name, glb) in news {
        made.push(one(b, stem, &old, name, glb).with_context(|| format!("new_{name}.glb"))?);
    }
    events(b, &old, &made.iter().map(|m| (m.1, m.2.clip)).collect::<Vec<_>>())?;
    let mut size = 0;
    made.into_iter().zip(news).map(|((mut done, _, w, anim), (name, glb))| {
        values(b, &mut done, &w, &anim, glb, &mut size).with_context(|| format!("new_{name}.glb"))?;
        Ok(done)
    }).collect()
}

/// A copy of the clip that is most like the animation of `glb`: what it is, where that clip and the copy are, and the glTF
/// animation's name. Its animations still have the sequences of that clip.
fn one(b: &mut Block, stem: &str, old: &[Clip], name: &str, glb: &[u8]) -> Result<(Added, usize, Whole, String)> {
    ensure!(!name.is_empty() && name.len() <= 100 && name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_@-^".contains(&c)), "a clip's name has letters, digits, _, @, - and ^, and up to 100 of them");
    let (j, bin) = crate::clip::split_glb(glb)?;
    let (anim, bones, end) = glb_animation(&j, &bin, name)?;
    let (like, w, piece) = most_like(&b.v, stem, old, &anim, &bones, end)?;
    let dict = like.dictionary(stem);
    ensure!(clips(&b.v)?.iter().all(|c| (c.dict, c.key) != (like.dict, joaat(name))), "the dictionary {dict} already has a clip {name}, from the game or another mod: give the new one another name");
    let seconds = f32_at(&b.v, w.clip + 0x78)?;
    let copy = copy(b, &like, &w, name)?;
    Ok((Added { name: name.into(), dict, like: like.name().into(), seconds, piece, all: false, other: None, notes: Vec::new(), missing: Vec::new() }, like.at, copy, anim))
}

/// Whether a glTF animation named `n` is the one for `want`: Blender keeps capitals and cuts a long name.
fn named(n: &str, want: &str) -> bool {
    let (n, want) = (n.to_ascii_lowercase(), want.to_ascii_lowercase());
    n == want || cut_name(&n, &want)
}

/// The animation of the glTF file `j` for the clip `name`, by its name or as the only one: its name, the (bone, kind) of
/// its channels, and its seconds.
fn glb_animation(j: &Value, bin: &[u8], name: &str) -> Result<(String, HashSet<(u32, u32)>, f32)> {
    let all = j["animations"].as_array().map_or(&[][..], |a| &a[..]);
    let by = |f: &dyn Fn(&str) -> bool| all.iter().find(|a| a["name"].as_str().is_some_and(f));
    let a = match (all, by(&|n| n == name).or_else(|| by(&|n| named(n, name)))) {
        (_, Some(a)) | ([a], None) => a,
        ([], _) => bail!("the glTF file has no animation"),
        _ => bail!("the glTF file has {} animations and none is named {name}: leave only the one for the new clip, or give it that name", all.len()),
    };
    let mut end = 0f32;
    let bones = a["channels"].as_array().into_iter().flatten().filter_map(|c| {
        let input = &a["samplers"][c["sampler"].as_u64()? as usize]["input"];
        // (`from_glb` says what is wrong with keys that can't be read)
        end = crate::clip::floats(j, bin, input).unwrap_or_default().into_iter().fold(end, f32::max);
        let node = &j["nodes"][c["target"]["node"].as_u64()? as usize];
        let kind = match c["target"]["path"].as_str()? { "rotation" => ROTATION, "translation" => TRANSLATION, _ => return None };
        Some((joaat(&node["name"].as_str()?.to_ascii_lowercase()), kind))
    }).collect();
    Ok((a["name"].as_str().unwrap_or(name).to_string(), bones, end))
}

/// The clip of `old` to copy for a glTF animation `anim` of `bones` and `seconds`: the one with that name, else one that plays
/// what `convert` gave that name, else the one that moves the most of the bones. One that moves none of them is never it. Of two alike the one of nearly the same
/// length, then the first by name. The third is whether it plays only a piece of its animations.
fn most_like(d: &[u8], stem: &str, old: &[Clip], anim: &str, bones: &HashSet<(u32, u32)>, seconds: f32) -> Result<(Clip, Whole, bool)> {
    // the animations of the file without their values, which `takes` does not read
    let heads = heads(d)?;
    let bare = heads.iter().map(|h| Ok(Animation { frames: 0, duration: 0.0, tracks: tracks(d, h.0)?, slots: Vec::new() })).collect::<Result<Vec<_>>>()?;
    let part: HashSet<usize> = takes(&bare).unwrap_or_default().into_iter().zip(&heads).filter(|(t, _)| named(anim, &take_name(stem, *t))).map(|(_, h)| h.0).collect();
    let (mut best, mut why) = (None, "it has none");
    for c in old {
        let (w, fixed) = match plays(d, c.at)? {
            Ok((w, _)) if w.entries.is_empty() => continue,
            Ok(w) => w,
            Err(no) => {
                why = no;
                continue;
            }
        };
        let (mut hit, mut still) = (0, false);
        for &(_, x) in &w.entries {
            hit += tracks(d, x)?.iter().filter(|t| bones.contains(&(t.0, t.1))).count();
            still |= u16_at(d, x + 0x14)? < 2;
        }
        let own = f32_at(d, w.clip + 0x78)?;
        if still || own <= 0.0 {
            why = "one of its animations is a single frame";
            continue;
        }
        let rank = (hit > 0, c.name().eq_ignore_ascii_case(anim), named(anim, c.name()), w.entries.iter().any(|e| part.contains(&e.1)), hit);
        let off = (own - seconds).abs();
        if best.as_ref().is_none_or(|(r, o, b, ..): &(_, f32, &Clip, _, _)| rank > *r || rank == *r && (off < *o || off == *o && c.path < b.path)) {
            best = Some((rank, off, c, w, fixed.is_some()));
        }
    }
    let (rank, _, c, w, piece) = best.with_context(|| format!("no clip of the file can be copied: {why}"))?;
    ensure!(rank.0, "no clip of the file moves a bone that the glTF animation {anim} does");
    Ok((c.clone(), w, piece))
}

fn tracks(d: &[u8], x: usize) -> Result<Vec<(u32, u32, u32)>> {
    let t = ptr(d, x + 0x50).context("clip: no tracks")?;
    (0..u16_at(d, x + 0x58)? as usize).map(|i| Ok((u32_at(d, t + 12 * i)?, u32_at(d, t + 12 * i + 4)?, u32_at(d, t + 12 * i + 8)?))).collect()
}

/// A copy of `n` bytes at `at`, at the end.
fn again(b: &mut Block, at: usize, n: usize) -> Result<usize> {
    let c = b.v.get(at..at + n).context("clip: read past the end")?.to_vec();
    Ok(b.append(&c))
}

/// Puts a node in front of the chain that starts at the pointer `head`. `node` is all of it but its last 8 bytes, the next.
fn link(b: &mut Block, head: usize, node: &[u8]) -> Result<usize> {
    let mut n = node.to_vec();
    n.extend(b.v.get(head..head + 8).context("clip: read past the end")?);
    let at = b.append(&n);
    b.point(head, at);
    Ok(at)
}

fn one_more(b: &mut Block, at: usize) -> Result<()> {
    let n = u32_at(&b.v, at)? + 1;
    b.v[at..at + 4].copy_from_slice(&n.to_le_bytes());
    Ok(())
}

/// The clip `like`, which plays `w`, again as `name`: its objects, its names and its places in the file's tables. The events
/// and the sequences are still those of `like`.
fn copy(b: &mut Block, like: &Clip, w: &Whole, name: &str) -> Result<Whole> {
    // the item that is the file's own dictionary of animations
    let items = ptr(&b.v, 0x70).context("a clip without its items")?;
    let own: Vec<usize> = (0..u16_at(&b.v, 0x78)? as usize).filter(|i| b.v.get(items + 16 * i + 12).is_some_and(|f| f & 1 != 0)).collect();
    let [own] = own[..] else { bail!("the file has {} dictionaries of animations, not one", own.len()) };
    let dict = ptr(&b.v, items + 16 * own).context("an item that points nowhere")?;
    let (buckets, second) = (u32_at(&b.v, dict + 0x50)? as usize, u32_at(&b.v, 0x88)? as usize);
    ensure!(buckets > 0 && second > 0, "the file has no table of animations");
    let (chains, chains2) = (ptr(&b.v, dict + 0x48).context("a dictionary without its buckets")?, ptr(&b.v, 0x80).context("a clip without its table of animations")?);

    let n = w.entries.len();
    let first = again(b, w.entries[0].0, 0x38 * n)?;
    let mut entries = Vec::new();
    for (i, &(e, x)) in w.entries.iter().enumerate() {
        ensure!(ptr(&b.v, x - 0x10 + 0x18) == Some(dict), "an animation of another dictionary");
        let (e2, x2) = (first + 0x38 * i, again(b, x - 0x10, 0x70)? + 0x10);
        b.point(e2, x2 - 0x10);
        // the entries that play it, and one
        b.v[x2..x2 + 4].copy_from_slice(&2u32.to_le_bytes());
        if let Some(map) = ptr(&b.v, e + 0x10) {
            let to = again(b, map, 16 * u16_at(&b.v, e + 0x18)? as usize)?;
            b.point(e2 + 0x10, to);
        }
        for (at, size) in [(0x40, 8 * u16_at(&b.v, x + 0x48)? as usize), (0x50, 12 * u16_at(&b.v, x + 0x58)? as usize)] {
            let from = ptr(&b.v, x + at).context("clip: an animation without its tracks")?;
            let to = again(b, from, size)?;
            b.point(x2 + at, to);
        }
        // the file's animations have names of their own, whatever clip plays them
        let mut k = i + 1;
        let (short, key) = loop {
            let s = if k == 1 { name.to_string() } else { format!("{name}_{k}") };
            let key = joaat(&s);
            if !has(&b.v, chains + 8 * (key as usize % buckets), 0x10, key)? && !has(&b.v, chains2 + 8 * (key as usize % second), 8, key)? {
                break (s, key);
            }
            k += 1;
        };
        // the entry has the key of what it plays too
        b.v[e2 + 8..e2 + 12].copy_from_slice(&key.to_le_bytes());
        let path = b.append(format!("pack:/{short}.anim\0").as_bytes());
        b.point(x2 - 0x10 + 0x30, path);
        let mut node = [key.to_le_bytes(), [0; 4]].concat();
        node.extend([0; 8]);
        let at = link(b, chains + 8 * (key as usize % buckets), &node)?;
        b.point(at + 8, x2 - 0x10);
        link(b, chains2 + 8 * (key as usize % second), &[key.to_le_bytes(), (own as u32).to_le_bytes()].concat())?;
        one_more(b, dict + 0x58)?;
        one_more(b, 0x90)?;
        entries.push((e2, x2));
    }

    let list = again(b, w.list, 0x18)?;
    b.point(list, first);
    let clip = again(b, like.at, 0x90)?;
    b.point(clip + 0x68, list);
    let start = like.path.rfind('/').map_or("", |i| &like.path[..=i]);
    let path = format!("{start}{name}.clip");
    let len = u16::try_from(path.len())?;
    let at = b.append(format!("{path}\0").as_bytes());
    b.point(clip + 0x28, at);
    b.v[clip + 0x30..clip + 0x38].copy_from_slice(&[len.to_le_bytes(), (len + 1).to_le_bytes(), [1, 0], [0, 0]].concat());
    let key = joaat(name);
    b.v[clip + 0x58..clip + 0x5C].copy_from_slice(&key.to_le_bytes());
    let table = ptr(&b.v, 0x48).context("clip: no table of clips")?;
    let mut node = [key.to_le_bytes(), like.dict.to_le_bytes()].concat();
    node.extend([0; 8]);
    let at = link(b, table + 8 * chain(like.dict, key, u32_at(&b.v, 0x50)? as usize), &node)?;
    b.point(at + 8, clip);
    one_more(b, 0x58)?;
    Ok(Whole { clip, list, entries })
}

/// Whether the chain that starts at the pointer `head` has a node of `key`. A node's next is `next` bytes in it.
fn has(d: &[u8], head: usize, next: usize, key: u32) -> Result<bool> {
    let (mut node, mut n) = (ptr(d, head), 0);
    while let Some(o) = node {
        if u32_at(d, o)? == key {
            return Ok(true);
        }
        n += 1;
        ensure!(n <= d.len() / 16, "clip: a table of animations that does not end");
        node = ptr(d, o + next);
    }
    Ok(false)
}

/// The two lists of a clip, its properties and its events: where the pointer to each is, and the size of a record.
const LISTS: [(usize, usize); 2] = [(0x48, 0x48), (0x40, 0x50)];

fn i64_at(d: &[u8], o: usize) -> Result<i64> {
    Ok(i64::from_le_bytes(d.get(o..o + 8).context("clip: read past the end")?.try_into()?))
}

/// Where the offset at `o` leads: it is counted from its own place, and 1 is none.
fn led(d: &[u8], o: usize) -> Result<Option<usize>> {
    let by = i64_at(d, o)?;
    if by == 1 {
        return Ok(None);
    }
    let to = o as i64 + by;
    ensure!((0..d.len() as i64).contains(&to), "clip: an event that leads past the end");
    Ok(Some(to as usize))
}

/// The records of the list at `at`, each `size` bytes.
fn records(d: &[u8], at: usize, size: usize) -> Result<Vec<usize>> {
    let n = (u32_at(d, at + 0x18)? & 0x7FFF_FFFF) as usize;
    ensure!(n <= d.len() / size, "clip: a list of {n} events");
    Ok(match led(d, at + 0x20)? {
        Some(first) if n > 0 => (0..n).map(|i| first + size * i).collect(),
        _ => Vec::new(),
    })
}

/// Where the offsets are that the lists at `lists` (place, a record's size) have in the part of the block from `from` to `to`.
fn offsets(d: &[u8], lists: &[(usize, usize)], from: usize, to: usize) -> Result<Vec<usize>> {
    let (mut seen, mut out, mut todo) = (HashSet::new(), Vec::new(), Vec::new());
    // an offset: where it leads, when that is in the part and not looked at yet
    let mut take = |o: usize| -> Result<Option<usize>> {
        if !seen.insert(o) {
            return Ok(None);
        }
        let Some(t) = led(d, o)? else { return Ok(None) };
        ensure!(t < to, "clip: an event that leads to another clip's part after its own");
        out.push(o);
        Ok((t >= from).then_some(t))
    };
    for &(at, size) in lists {
        if take(at + 0x20)?.is_some() {
            todo.extend(records(d, at, size)?);
        }
    }
    while let Some(r) = todo.pop() {
        if u32_at(d, r + 0x10)? > 0 {
            take(r + 0x18)?;
        }
        let n = u32_at(d, r + 0x20)? as usize;
        ensure!(n <= d.len() / 0x20, "clip: an event of {n} values");
        let Some(first) = (if n > 0 { take(r + 0x28)? } else { None }) else { continue };
        for a in (0..n).map(|i| first + 0x20 * i) {
            match *d.get(a + 4).context("clip: read past the end")? {
                // text of its own form, and a list inside
                0x0B => {
                    if let Some(t) = take(a + 0x18)? {
                        take(t + 0x20)?;
                    }
                }
                0x0D => todo.extend(take(a + 0x18)?),
                // a text, a piece of data, lists of numbers
                4 | 5 | 0x17 | 0x18 | 0x21 => {
                    take(a + 0x18)?;
                }
                // numbers in the value itself
                6 | 7 | 8 | 0x0E | 0x12 => {}
                kind => bail!("the clip has an event with a value of kind 0x{kind:02x}, which vicerpf does not know"),
            }
        }
    }
    Ok(out)
}

/// The events of the file written again at the end, with a copy of a clip's for each of `new` (that clip, the copy). The game
/// has the events of all clips in one block, where a clip's values can lie in the part of one before it.
fn events(b: &mut Block, old: &[Clip], new: &[(usize, usize)]) -> Result<()> {
    let d = &b.v;
    let (at, size) = (ptr(d, 0xA0).context("the clips of the file have no events")?, u32_at(d, 0xA8)? as usize);
    ensure!(at % 16 == 0 && at + size <= d.len(), "clip: events past the end");
    let inside = |p: Option<usize>| p.filter(|p| (at..at + size).contains(p)).context("clip: events outside their block");
    // each list: the pointer to it, and a record's size. A file can have one of its own
    let mut all: Vec<(usize, usize)> = old.iter().flat_map(|c| LISTS.map(|(p, s)| (c.at + p, s))).collect();
    if ptr(d, 0x60).is_some() {
        all.push((0x60, 0x48));
    }
    let mut starts = old.iter().map(|c| c.at + 0x48).chain(ptr(d, 0x60).map(|_| 0x60)).map(|p| inside(ptr(d, p))).collect::<Result<Vec<_>>>()?;
    starts.push(at + size);
    starts.sort_unstable();
    let mut block = d[at..at + size].to_vec();
    let mut parts = Vec::new();
    for &(like, clip) in new {
        let lists = LISTS.iter().map(|&(p, s)| Ok((inside(ptr(d, like + p))?, s))).collect::<Result<Vec<_>>>()?;
        let from = lists[0].0;
        let to = starts[starts.partition_point(|&s| s <= from)];
        ensure!((from..to).contains(&lists[1].0), "clip: a clip's events and properties are apart");
        // as far from a multiple of 16 as it was, as some of its values lie on one
        let start = block.len().next_multiple_of(16) + (from - at) % 16;
        block.resize(start, 0);
        block.extend(&d[from..to]);
        for o in offsets(d, &lists, from, to)? {
            let by = i64_at(d, o)?;
            if o as i64 + by < from as i64 {
                let (o, by) = (start + o - from, by - (start as i64 - (from - at) as i64));
                block[o..o + 8].copy_from_slice(&by.to_le_bytes());
            }
        }
        parts.push((clip, start, lists[1].0 - from));
    }
    let size = u32::try_from(block.len())?;
    let to = b.append(&block);
    // each list again: the pointer to it, its place, a record's size
    let mut lists = Vec::new();
    for (p, record) in all {
        lists.push((p, inside(ptr(&b.v, p))? - at + to, record));
    }
    for (clip, start, events) in parts {
        for ((p, record), list) in LISTS.into_iter().zip([to + start, to + start + events]) {
            b.point(list + 0x10, clip);
            lists.push((clip + p, list, record));
        }
    }
    for (p, list, record) in lists {
        b.point(p, list);
        for r in records(&b.v, list, record)? {
            b.point(r + 0x30, list);
        }
    }
    b.point(0xA0, to);
    b.v[0xA8..0xAC].copy_from_slice(&size.to_le_bytes());
    Ok(())
}

/// Puts the glTF animation `anim` of `glb` in the new clip `w`, and gives it sequences of its own. The clip plays them from start
/// to end, also when the one it is a copy of plays a piece: what the glTF does not have, as the root motion, is that piece's.
fn values(b: &mut Block, done: &mut Added, w: &Whole, anim: &str, glb: &[u8], size: &mut usize) -> Result<()> {
    let (mut heads, mut old) = (Vec::new(), Vec::new());
    for &(_, x) in &w.entries {
        heads.push((x, sequences(&b.v, x)?.context("clip: an animation without its sequences")?));
        let a = animation(&b.v, x)?;
        add(size, &a)?;
        old.push(a);
    }
    let mut new = old.clone();
    if done.piece {
        for (a, &(e, _)) in new.iter_mut().zip(&w.entries) {
            *a = piece(a, f32_at(&b.v, e + 0x28)?, f32_at(&b.v, e + 0x2C)?)?;
        }
    }
    (_, done.missing, done.other, done.notes) = from_glb(glb, &mut new, anim, Some(done.seconds))?;
    let mut to = done.other;
    if done.piece {
        // `convert --clip` writes the whole animations: a glTF as long as one of them goes with all of it
        if let Some(s) = to.filter(|s| old.iter().any(|a| (s - a.duration).abs() <= SAME_LENGTH)) {
            new = old.iter().map(|a| piece(a, 0.0, s)).collect::<Result<_>>()?;
            (_, done.missing, _, done.notes) = from_glb(glb, &mut new, anim, Some(s))?;
            done.all = true;
        }
        for &(e, _) in &w.entries {
            b.v[e + 0x28..e + 0x2C].fill(0);
        }
        to = to.or(Some(done.seconds));
    }
    b.values(&heads, &old, &new, to.map(|s| (s, w)))?;
    for (x, seqs) in &heads {
        own_sequences(b, *x, seqs)?;
    }
    Ok(())
}

/// Gives the animation at `x` a copy of each of its sequences that is one of `shared`, another clip's.
fn own_sequences(b: &mut Block, x: usize, shared: &[usize]) -> Result<()> {
    let table = ptr(&b.v, x + 0x40).context("clip: no sequences")?;
    for at in (0..u16_at(&b.v, x + 0x48)? as usize).map(|k| table + 8 * k) {
        let h = ptr(&b.v, at).context("clip: a sequence pointer")?;
        if shared.contains(&h) {
            let to = again(b, h, 0x20 + u32_at(&b.v, h + 4)? as usize)?;
            b.point(at, to);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::clip::tests::{body_and_fingers, one_clip, slower, three_bones};
    use crate::clip::{add_to_glb, animations};
    use serde_json::json;

    fn to(o: usize) -> [u8; 8] {
        (0x5000_0000 + o as u64).to_le_bytes()
    }
    fn put(d: &mut [u8], o: usize, b: &[u8]) {
        d[o..o + b.len()].copy_from_slice(b);
    }
    /// `b` at the end of `d`, 16-byte aligned.
    fn end(d: &mut Vec<u8>, b: &[u8]) -> usize {
        d.resize(d.len().next_multiple_of(16), 0);
        d.extend(b);
        d.len() - b.len()
    }
    fn int(d: &[u8], o: usize) -> u32 {
        u32_at(d, o).unwrap()
    }

    /// The events of `two`: `a`'s part has a record with a small value, text of its own form, a text and a list inside that has
    /// numbers, `b`'s starts 8 bytes after a multiple of 16 and its record leads to `a`'s text of its own form. The part before
    /// both is the file's own list. Returns the block and where the lists are: the file's, `a`'s two, `b`'s two.
    fn made_events() -> (Vec<u8>, [usize; 5]) {
        let mut d = Vec::new();
        let list = |d: &mut Vec<u8>, n: u32| {
            let at = d.len();
            d.resize(at + 0x28, 0);
            put(d, at + 0x18, &[n, n | 0x8000_0000].map(u32::to_le_bytes).concat());
            put(d, at + 0x20, &1i64.to_le_bytes());
            at
        };
        let lead = |d: &mut Vec<u8>, o: usize| {
            let by = d.len() as i64 - o as i64;
            put(d, o, &by.to_le_bytes());
        };
        // `size` bytes that the list, attribute or record's offset at `o` leads to, with `small` and `large` values
        let record = |d: &mut Vec<u8>, o: usize, size: usize, small: u32, large: u32| {
            lead(d, o);
            let at = d.len();
            d.resize(at + size, 0);
            put(d, at, &(0xE0 + at as u32).to_le_bytes());
            for (p, n) in [(0x10, small), (0x20, large)] {
                put(d, at + p, &[n, n].map(u32::to_le_bytes).concat());
                put(d, at + p + 8, &1i64.to_le_bytes());
            }
            at
        };
        let values = |d: &mut Vec<u8>, r: usize, kinds: &[u8]| {
            lead(d, r + 0x28);
            let at = d.len();
            for (i, &k) in kinds.iter().enumerate() {
                let mut v = [0u8; 0x20];
                v[..5].copy_from_slice(&[0xA0 + i as u8, k, 0, 0, k]);
                put(&mut v, 0x18, &1i64.to_le_bytes());
                d.extend(v);
            }
            at
        };
        let whole = |d: &mut Vec<u8>| d.resize(d.len().next_multiple_of(8), 0);

        let own = list(&mut d, 1);
        record(&mut d, own + 0x20, 0x48, 0, 0);
        d.resize(d.len().next_multiple_of(16), 0);

        let (a, ae) = (list(&mut d, 1), list(&mut d, 1));
        let r = record(&mut d, a + 0x20, 0x48, 1, 3);
        lead(&mut d, r + 0x18);
        d.extend([9, 9, 9, 9, 1, 0, 0, 0, 7, 7, 7, 7]);
        whole(&mut d);
        let v = values(&mut d, r, &[0x0B, 4, 0x0D]);
        lead(&mut d, v + 0x18);
        let blob = d.len();
        d.resize(blob + 0x30, 0);
        put(&mut d, blob + 0x18, &[5u32, 5].map(u32::to_le_bytes).concat());
        lead(&mut d, blob + 0x20);
        d.extend(b"smile\0\0\0");
        lead(&mut d, v + 0x38);
        d.extend(b"a text\0\0");
        let r = record(&mut d, v + 0x58, 0x40, 0, 2);
        // left over in the game's files too, and never followed
        put(&mut d, r + 0x30, &to(0x7777));
        let v = values(&mut d, r, &[0x17, 6]);
        put(&mut d, v + 0x10, &[2u32, 2].map(u32::to_le_bytes).concat());
        lead(&mut d, v + 0x18);
        d.extend([1.5f32, 2.5].map(f32::to_le_bytes).concat());
        let r = record(&mut d, ae + 0x20, 0x50, 0, 0);
        put(&mut d, r + 0x48, &0.25f32.to_le_bytes());
        d.resize(d.len().next_multiple_of(16) + 8, 0);

        let (b, be) = (list(&mut d, 1), list(&mut d, 0));
        let r = record(&mut d, b + 0x20, 0x48, 0, 2);
        let v = values(&mut d, r, &[0x0B, 0x12]);
        let by = blob as i64 - (v + 0x18) as i64;
        put(&mut d, v + 0x18, &by.to_le_bytes());
        whole(&mut d);
        (d, [own, a, ae, b, be])
    }

    /// A `.zcd` of two clips, `walk` and `wave`, that each play a body and fingers. `wave` moves another bone too.
    pub(crate) fn two() -> Vec<u8> {
        let (s, parts) = body_and_fingers();
        let mut d = one_clip(s, &parts);
        let mut more = parts.clone();
        more[1].tracks[0].0 = joaat("skel_w");
        let (second, by) = (one_clip(s, &more), d.len());
        let mut second = second.clone();
        for o in (0..second.len()).step_by(8) {
            if let Some(p) = ptr(&second, o) {
                put(&mut second, o, &to(p + by));
            }
        }
        d.extend(second);
        let named = |d: &mut Vec<u8>, at: usize, path: &str| {
            let t = end(d, format!("{path}\0").as_bytes());
            put(d, at, &to(t));
            t
        };
        let node = |d: &mut Vec<u8>, head: usize, words: &[u32], to_: Option<usize>| {
            let mut n = words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
            n.extend(to_.map(to).into_iter().flatten());
            n.extend(&d[head..head + 8]);
            let at = end(d, &n);
            put(d, head, &to(at));
        };
        let dict = end(&mut d, &[0; 0x70]);
        let items = end(&mut d, &[[0; 16], to(dict).iter().copied().chain([0, 0, 0, 0, 1, 0, 0, 0]).collect::<Vec<_>>().try_into().unwrap()].concat());
        let (clips, chains, chains2) = (end(&mut d, &[0; 8 * 2]), end(&mut d, &[0; 8 * 3]), end(&mut d, &[0; 8 * 5]));
        named(&mut d, dict + 0x38, "made@up");
        put(&mut d, dict + 0x40, &[7, 0, 8, 0, 1, 0, 0, 0]);
        put(&mut d, dict + 0x48, &to(chains));
        put(&mut d, dict + 0x50, &3u32.to_le_bytes());
        put(&mut d, dict + 0x58, &4u32.to_le_bytes());
        put(&mut d, dict + 0x68, &joaat("made@up").to_le_bytes());
        for (o, p) in [(0x48, clips), (0x70, items), (0x80, chains2)] {
            put(&mut d, o, &to(p));
        }
        for (o, n) in [(0x50, 2u32), (0x58, 2), (0x78, 0x2_0002), (0x88, 5), (0x90, 4)] {
            put(&mut d, o, &n.to_le_bytes());
        }
        let (events, lists) = made_events();
        let ev = end(&mut d, &events);
        put(&mut d, 0xA0, &to(ev));
        put(&mut d, 0xA8, &(events.len() as u32).to_le_bytes());
        put(&mut d, 0x60, &to(ev + lists[0]));
        for (i, name) in ["walk", "wave"].into_iter().enumerate() {
            let (o, key) = (by * i + 0x140, joaat(name));
            let path = format!("pack:/{name}.clip");
            named(&mut d, o + 0x28, &path);
            let n = path.len() as u16;
            put(&mut d, o + 0x30, &[n, n + 1, 1, 0].map(u16::to_le_bytes).concat());
            put(&mut d, o + 0x18, &to(0));
            put(&mut d, o + 0x38, &0x1234_5678u32.to_le_bytes());
            put(&mut d, o + 0x58, &[key, joaat("made@up")].map(u32::to_le_bytes).concat());
            put(&mut d, o + 0x48, &to(ev + lists[1 + 2 * i]));
            put(&mut d, o + 0x40, &to(ev + lists[2 + 2 * i]));
            node(&mut d, clips + 8 * chain(joaat("made@up"), key, 2), &[key, joaat("made@up")], Some(o));
            for k in 0..2 {
                let (a, name) = (by * i + 0x300 + 0x80 * k, if k == 0 { name.to_string() } else { format!("{name}_{}", k + 1) });
                let key = joaat(&name);
                put(&mut d, by * i + 0x200 + 0x38 * k + 8, &key.to_le_bytes());
                put(&mut d, a + 0x10, &2u32.to_le_bytes());
                put(&mut d, a + 0x18, &to(dict));
                named(&mut d, a + 0x30, &format!("pack:/{name}.anim"));
                node(&mut d, chains + 8 * (key as usize % 3), &[key, 0], Some(a));
                node(&mut d, chains2 + 8 * (key as usize % 5), &[key, 1], None);
            }
        }
        // a list knows its clip, a record its list
        for (i, l) in lists.into_iter().enumerate() {
            if i > 0 {
                put(&mut d, ev + l + 0x10, &to(by * ((i - 1) / 2) + 0x140));
            }
            for r in records(&d, ev + l, if i == 2 || i == 4 { 0x50 } else { 0x48 }).unwrap() {
                put(&mut d, r + 0x30, &to(ev + l));
            }
        }
        d.resize(d.len().next_multiple_of(16), 0);
        d
    }

    /// What the record at `r` says, with what its offsets lead to in place of them.
    fn said(d: &[u8], r: usize, size: usize) -> Vec<u8> {
        let at = |o: usize| (o as i64 + i64_at(d, o).unwrap()) as usize;
        let mut out = d[r..r + 0x18].to_vec();
        out.extend(&d[r + 0x20..r + 0x28]);
        out.extend(&d[r + 0x38..r + size]);
        let mut o = at(r + 0x18);
        for _ in 0..int(d, r + 0x10) {
            let n = 8 + match d[o + 4] { 0x0E => 16, 1 | 2 | 3 | 0x0C | 0x13 => 4, k => panic!("a small value of kind {k:x}") };
            out.extend(&d[o..o + n]);
            o += n;
        }
        for a in (0..int(d, r + 0x20) as usize).map(|i| at(r + 0x28) + 0x20 * i) {
            out.extend(&d[a..a + 0x18]);
            let none = i64_at(d, a + 0x18).unwrap() == 1;
            let t = at(a + 0x18);
            match d[a + 4] {
                0x0B if !none => {
                    out.extend(&d[t..t + 0x20]);
                    let (t, n) = (at(t + 0x20), int(d, t + 0x18) as usize);
                    out.extend(&d[t..t + n]);
                }
                0x0D if !none => out.extend(said(d, t, 0x40)),
                4 if !none => out.extend(d[t..].iter().take_while(|&&c| c != 0)),
                5 if !none => out.extend(&d[t..t + 4]),
                0x17 | 0x18 | 0x21 if !none => out.extend(&d[t..t + 4 * int(d, a + 0x10) as usize]),
                _ => out.extend(&d[a + 0x18..a + 0x20]),
            }
        }
        out
    }

    /// What the clip at `at` plays and says: all of it but its name, its animations' and its places.
    fn content(d: &[u8], at: usize) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for (p, size) in LISTS {
            let l = ptr(d, at + p).unwrap();
            assert_eq!(ptr(d, l + 0x10), Some(at), "a list of another clip");
            for r in records(d, l, size).unwrap() {
                assert_eq!(ptr(d, r + 0x30), Some(l), "a record of another list");
                out.push(said(d, r, size));
            }
        }
        out.push([&d[at..at + 0x18], &d[at + 0x38..at + 0x40], &d[at + 0x5C..at + 0x68], &d[at + 0x70..at + 0x90]].concat());
        if let Ok((w, _)) = plays(d, at).unwrap() {
            out.push(d[w.list + 8..w.list + 0x18].to_vec());
            for (e, x) in w.entries {
                out.push([&d[e + 0xC..e + 0x10], &d[e + 0x18..e + 0x38], &d[x + 0x10..x + 0x20], &d[x + 0x30..x + 0x40]].concat());
                out.push(ptr(d, e + 0x10).map_or(Vec::new(), |m| d[m..m + 16 * u16_at(d, e + 0x18).unwrap() as usize].to_vec()));
                out.push(tracks(d, x).unwrap().iter().flat_map(|t| [t.0, t.1, t.2]).flat_map(u32::to_le_bytes).collect());
                for h in sequences(d, x).unwrap().unwrap() {
                    out.push(d[h..h + 0x20 + int(d, h + 4) as usize].to_vec());
                }
            }
        }
        out
    }

    /// What holds for each `.zcd` of the game: its tables, each name with its own key, also in the entries that play it, the number of entries that play an
    /// animation, events in one block, and nothing with a pointer in it in two places. Returns its clips.
    fn sound(d: &[u8]) -> Vec<Clip> {
        let all = clips(d).unwrap();
        let mut once = HashSet::new();
        let mut own = |what: &str, at: Option<usize>| if let Some(at) = at { assert!(once.insert(at), "{what} at 0x{at:x} is in two places") };
        let items = ptr(d, 0x70).unwrap();
        let i = (0..u16_at(d, 0x78).unwrap() as usize).find(|i| d[items + 16 * i + 12] == 1).unwrap();
        let anims = crate::animdict::read(d, ptr(d, items + 16 * i).unwrap()).unwrap().anims;
        let mut used = std::collections::HashMap::new();
        for c in &all {
            assert_eq!((joaat(c.name()), int(d, c.at + 0x58), int(d, c.at + 0x5C)), (c.key, c.key, c.dict), "{}", c.path);
            assert_eq!((ptr(d, c.at + 0x18), u16_at(d, c.at + 0x32).unwrap() as usize), (Some(0), c.path.len() + 1));
            own("a clip", Some(c.at));
            own("a clip's name", ptr(d, c.at + 0x28));
            own("a list", ptr(d, c.at + 0x68));
            for l in (0..u16_at(d, c.at + 0x70).unwrap() as usize).map(|i| ptr(d, c.at + 0x68).unwrap() + 0x18 * i) {
                let first = ptr(d, l).unwrap();
                for e in (0..u16_at(d, l + 8).unwrap() as usize).map(|i| first + 0x38 * i) {
                    own("an entry", Some(e));
                    own("a map", ptr(d, e + 0x10));
                    if let Some(a) = ptr(d, e) {
                        *used.entry(a).or_insert(0) += 1;
                        let path = &anims.iter().find(|n| n.1 == a + 0x10).unwrap().0;
                        assert_eq!(int(d, e + 8), joaat(path.rsplit('/').next().unwrap().trim_end_matches(".anim")), "the entry of {} that plays {path}", c.path);
                    }
                }
            }
        }
        let mut keys = HashSet::new();
        for (path, x) in &anims {
            keys.insert(joaat(path.rsplit('/').next().unwrap().trim_end_matches(".anim")));
            assert_eq!(int(d, *x), 1 + used.get(&(x - 0x10)).copied().unwrap_or(0), "the entries that play {path}");
            own("an animation's name", ptr(d, x + 0x20));
            own("a table of sequences", ptr(d, x + 0x40));
            own("tracks", ptr(d, x + 0x50));
            sequences(d, *x).unwrap().unwrap().into_iter().for_each(|h| own("a sequence", Some(h)));
        }
        let (table, n) = (ptr(d, 0x80).unwrap(), int(d, 0x88) as usize);
        let mut second = HashSet::new();
        let mut nodes = 0;
        for k in 0..n {
            let mut node = ptr(d, table + 8 * k);
            while let Some(o) = node {
                assert_eq!(int(d, o) as usize % n, k);
                nodes += 1;
                if int(d, o + 4) as usize == i {
                    second.insert(int(d, o));
                }
                node = ptr(d, o + 8);
            }
        }
        assert_eq!(nodes, int(d, 0x90));
        assert_eq!((keys.len(), &keys), (anims.len(), &second), "the two tables of animations");
        let (ev, size) = (ptr(d, 0xA0).unwrap(), int(d, 0xA8) as usize);
        for (p, _) in all.iter().flat_map(|c| LISTS.map(|(p, s)| (c.at + p, s))) {
            assert!((ev..ev + size).contains(&ptr(d, p).unwrap()));
        }
        assert!(ptr(d, 0x60).is_none_or(|p| (ev..ev + size).contains(&p)), "the file's own list is outside the events");
        all
    }

    fn find<'a>(all: &'a [Clip], name: &str) -> &'a Clip {
        all.iter().find(|c| c.name() == name).unwrap_or_else(|| panic!("no clip {name}"))
    }
    fn glb_of(d: &[u8], clip: usize, name: &str, seconds: Option<f32>) -> Vec<u8> {
        let w = plays(d, clip).unwrap().unwrap().0;
        let anims: Vec<_> = w.entries.iter().map(|e| animation(d, e.1).unwrap()).collect();
        add_to_glb(&three_bones(), &anims, name, seconds).unwrap().0
    }

    /// A clip added to a file is a copy of the one that its glTF animation is most like: what it plays, its events and its
    /// place in each table are its own, and the clips that were there are as they were.
    #[test]
    fn a_clip_is_added_to_a_file() {
        let d = two();
        let before = sound(&d);
        assert_eq!(before.len(), 2);
        let (s, _) = body_and_fingers();
        let glb = glb_of(&d, find(&before, "walk").at, "strut", Some(s));
        let mut b = Block::new(&d, d.len()).unwrap();
        let news = [("strut".to_string(), glb.clone()), ("strut@fast-2".to_string(), slower(&glb, 0.5))];
        let made = add_all(&mut b, "walk", &news).unwrap();
        let out = b.done();
        let after = sound(&out);
        assert_eq!(after.len(), 4);
        for name in ["walk", "wave"] {
            assert_eq!(content(&out, find(&after, name).at), content(&d, find(&before, name).at), "{name}");
        }
        assert_eq!((&made[0].like[..], made[0].other, made[0].piece, made[0].missing.len(), made[0].notes.len()), ("walk", None, false, 0, 0));
        assert_eq!(content(&out, find(&after, "strut").at), content(&d, find(&before, "walk").at), "unedited, the copy has the same bytes");
        assert_eq!(find(&after, "strut").path, "pack:/strut.clip");
        // the events of the file's own list lead to it
        let own = ptr(&out, 0x60).unwrap();
        assert_eq!(ptr(&out, records(&out, own, 0x48).unwrap()[0] + 0x30), Some(own));
        // the second is half as long, with the events of the first
        assert!((made[1].other.unwrap() - s / 2.0).abs() < 1e-3);
        let c = find(&after, "strut@fast-2").at;
        assert!((f32_at(&out, c + 0x78).unwrap() - s / 2.0).abs() < 1e-3);
        let w = plays(&out, c).unwrap().unwrap().0;
        assert_eq!(w.entries.iter().map(|e| animation(&out, e.1).unwrap().frames).collect::<Vec<_>>(), [21, 8]);
        assert_eq!(content(&out, c)[..2], content(&d, find(&before, "walk").at)[..2]);
        // a part starts as far from a multiple of 16 as the one it is a copy of, also when an earlier part has what it leads to
        let mut b = Block::new(&d, d.len()).unwrap();
        let wave = find(&before, "wave").at;
        add_all(&mut b, "walk", &[("wave_b".into(), glb_of(&d, wave, "wave", Some(s)))]).unwrap();
        let out = b.done();
        let after = sound(&out);
        assert_eq!(content(&out, find(&after, "wave_b").at), content(&d, wave));
        assert_eq!(ptr(&out, find(&after, "wave_b").at + 0x48).unwrap() % 16, 8);
        assert_eq!(animations(&out).unwrap().len(), 6);
        // a clip can have the name of an animation that is there: its own get others
        let mut b = Block::new(&d, d.len()).unwrap();
        add_all(&mut b, "walk", &[("walk_2".into(), glb.clone())]).unwrap();
        let out = b.done();
        let after = sound(&out);
        assert_eq!(content(&out, find(&after, "walk_2").at), content(&d, find(&before, "walk").at));
        // an animation that two clips play counts both, and its copy only the new one
        let mut d = d;
        let [(e, _), (of, x)] = [wave, find(&before, "walk").at].map(|c| plays(&d, c).unwrap().unwrap().0.entries[0]);
        let own = ptr(&d, e).unwrap() + 0x10;
        let played = d[of..of + 12].to_vec();
        put(&mut d, e, &played);
        put(&mut d, x, &3u32.to_le_bytes());
        put(&mut d, own, &1u32.to_le_bytes());
        sound(&d);
        let mut b = Block::new(&d, d.len()).unwrap();
        add_all(&mut b, "walk", &news[..1]).unwrap();
        sound(&b.done());
    }

    /// Which clip a new one is a copy of: the one named like the glTF animation, or that plays what `convert` gave that name,
    /// or that moves the most of its bones, and of those the one of nearly its length. Blender cuts names at 63 bytes.
    #[test]
    fn a_new_clip_is_a_copy_of_the_most_alike() {
        let d = two();
        let all = clips(&d).unwrap();
        let bones = |names: &[&str]| names.iter().map(|n| (joaat(n), ROTATION)).collect::<HashSet<_>>();
        let like = |anim: &str, names: &[&str]| most_like(&d, "made@up", &all, anim, &bones(names), 1.0).map(|b| b.0.name().to_string());
        assert_eq!(like("new", &["skel_a", "skel_w"]).unwrap(), "wave");
        assert_eq!(like("new", &["skel_a", "skel_f"]).unwrap(), "walk");
        assert_eq!(like("new", &["skel_a"]).unwrap(), "walk", "the first by name");
        assert_eq!(like("wave", &["skel_a", "skel_f"]).unwrap(), "wave", "its name counts more than its bones");
        assert_eq!(like("2#made@up", &["skel_a", "skel_f"]).unwrap(), "wave", "the second that `convert` writes");
        assert_eq!(like("Wave", &["skel_a", "skel_f"]).unwrap(), "wave", "a capital");
        let long = "gameplay@locomotion@female_generic@carry@heavy@standing@one_hand@lh@run";
        let cut = &format!("2#{long}")[..63];
        assert_eq!(most_like(&d, long, &all, cut, &bones(&["skel_a", "skel_f"]), 1.0).unwrap().0.name(), "wave", "what `convert` writes, cut");
        let mut renamed = all.clone();
        for c in &mut renamed {
            c.path = format!("pack:/{}_{long}.clip", c.name());
        }
        let cut = &format!("wave_{long}")[..63];
        assert!(most_like(&d, "made@up", &renamed, cut, &bones(&["skel_a", "skel_f"]), 1.0).unwrap().0.name().starts_with("wave"), "a clip's name, cut");
        assert!(!named(&cut[..59], &format!("wave_{long}")), "a short name is not a cut one");
        // of two that move the same bones
        let mut d = d.clone();
        plays_from(&mut d, find(&all, "wave").at, 0.5, &[(0.0, 0.5), (0.0, 0.5)]);
        for (seconds, name) in [(1.2, "walk"), (0.6, "wave")] {
            assert_eq!(most_like(&d, "made@up", &all, "new", &bones(&["skel_a"]), seconds).unwrap().0.name(), name);
        }
        // one that holds a single frame, or lasts no time, has nothing to copy, also under the name that was asked for
        let of = |d: &[u8]| most_like(d, "made@up", &all, "wave", &bones(&["skel_a"]), 0.5).map(|c| c.0.name().to_string());
        assert_eq!(of(&d).unwrap(), "wave");
        let (wave, walk) = (find(&all, "wave").at, find(&all, "walk").at);
        let mut none = d.clone();
        put(&mut none, wave + 0x78, &[0; 4]);
        assert_eq!(of(&none).unwrap(), "walk");
        for (clip, left) in [(wave, Some("walk")), (walk, None)] {
            let x = plays(&d, clip).unwrap().unwrap().0.entries[1].1;
            put(&mut d, x + 0x14, &[1, 0]);
            assert_eq!(of(&d).as_deref().ok(), left);
        }
        assert!(of(&d).unwrap_err().to_string().contains("one of its animations is a single frame"));
        // the clip of that name has none of the bones, the other one does
        assert_eq!(most_like(&two(), "made@up", &all, "walk", &bones(&["skel_w"]), 1.0).unwrap().0.name(), "wave");
        // a glTF is as long as its keys say, also when its accessors don't
        let glb = glb_of(&two(), wave, "wave", Some(4.0 / 3.0));
        let (mut j, bin) = crate::clip::split_glb(&glb).unwrap();
        for a in j["accessors"].as_array_mut().unwrap() {
            a.as_object_mut().unwrap().remove("max");
        }
        let (name, bones, end) = glb_animation(&j, &bin, "new").unwrap();
        assert!(name == "wave" && !bones.is_empty() && (end - 4.0 / 3.0).abs() < 1e-3, "{end} seconds");
        // a file of several dictionaries has each one's name in the paths
        let c = Clip { at: 0, dict: joaat("made@up"), key: 0, path: "pack:/made@up/walk.clip".into() };
        assert_eq!([c.dictionary("mega_made"), c.dictionary("Made@up"), Clip { dict: 5, ..c.clone() }.dictionary("mega_made")], ["made@up", "Made@up", "0x00000005"]);
        let e = like("new", &["skel_other"]).unwrap_err().to_string();
        assert!(e.contains("no clip of the file moves a bone"), "{e}");
    }

    /// Lets the clip at `clip` play its animations from and to the seconds of `spans`, in `seconds`. A piece that ends after the
    /// clip has a map of the time, as in the game.
    fn plays_from(d: &mut [u8], clip: usize, seconds: f32, spans: &[(f32, f32)]) {
        let w = plays(d, clip).unwrap().unwrap().0;
        for (&(e, _), &(from, to)) in w.entries.iter().zip(spans) {
            match time_map(to - from, seconds) {
                Some(points) => {
                    let map = ptr(d, e + 0x10).unwrap();
                    put(d, map, &points.map(f32::to_le_bytes).concat());
                }
                None => put(d, e + 0x10, &[0; 0xC]),
            }
            put(d, e + 0x28, &[from, to, (to - from) / seconds].map(f32::to_le_bytes).concat());
        }
        for at in [clip + 0x78, w.list + 0x10] {
            put(d, at, &seconds.to_le_bytes());
        }
    }

    /// The map of a part at 10 frames a second that lasts `long` in a clip of `seconds`, if it has one.
    fn time_map(long: f32, seconds: f32) -> Option<[f32; 12]> {
        let own = (seconds * 10.0 + 1e-3).floor() / 10.0;
        (long - seconds > 1e-3).then_some([0.0, 0.0, 0.0, 0.0, own, own * seconds / long, 0.0, 0.0, seconds, seconds, 0.0, 0.0])
    }

    /// Most clips of the game play a piece of an animation that others play too. The copy of one plays all of the glTF's, from its
    /// start to its end, and what the glTF does not have (here the ped's own movement) is that piece's over the new time.
    #[test]
    fn a_copy_of_a_piece_plays_all_of_the_gltf() {
        let mut d = two();
        let walk = find(&clips(&d).unwrap(), "walk").at;
        let (s, whole) = (4.0f32 / 3.0, animations(&d).unwrap());
        let glb = glb_of(&d, walk, "walk", Some(s));
        let as_convert = add_to_glb(&three_bones(), &whole[..2], "walk", None).unwrap().0;
        // the body from its frame 15 to 35, the fingers from their frame 3 to 10: each at a place of its own
        plays_from(&mut d, walk, 2.0 / 3.0, &[(0.5, 7.0 / 6.0), (0.3, 1.0)]);
        sound(&d);
        let maps = |d: &[u8], c| plays(d, c).unwrap().unwrap().0.entries.iter().map(|&(e, _)| ptr(d, e + 0x10)).collect::<Vec<_>>();
        assert!(matches!(maps(&d, walk)[..], [None, Some(_)]), "the piece of the fingers has a map, the body's none");
        let mut still = whole[..2].to_vec();
        for a in &mut still {
            let row = a.slots[30.min(a.frames - 1)].clone();
            a.slots.fill(row);
        }
        let still = add_to_glb(&three_bones(), &still, "walk", None).unwrap().0;
        // (the glTF, its length when it is another, the clip's, frames, all of the animation, the body's frames of the root motion
        // at the start and the end, the frame of the glTF's last pose)
        for (glb, other, seconds, frames, all, mover, pose) in [
            (slower(&glb, 1.5), Some(2.0), 2.0, [61, 21], false, [15, 35], 40),
            (slower(&glb, 0.5), None, 2.0 / 3.0, [21, 8], false, [15, 35], 40),
            (as_convert, Some(1.4), 1.4, [43, 15], true, [0, 40], 40),
            (still, None, 2.0 / 3.0, [21, 8], false, [15, 35], 30),
        ] {
            let mut b = Block::new(&d, d.len()).unwrap();
            let made = add_all(&mut b, "walk", &[("part".into(), glb)]).unwrap();
            let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
            assert!((made[0].piece, made[0].all) == (true, all) && made[0].other.is_some() == other.is_some() && near(made[0].other.unwrap_or(0.0), other.unwrap_or(0.0)), "{:?}", made[0].other);
            let out = b.done();
            let after = sound(&out);
            for name in ["walk", "wave"] {
                let at = find(&after, name).at;
                assert_eq!(content(&out, at), content(&d, at), "{name}");
            }
            let c = find(&after, "part").at;
            let w = plays(&out, c).unwrap().unwrap().0;
            assert!(near(f32_at(&out, c + 0x78).unwrap(), seconds) && near(f32_at(&out, w.list + 0x10).unwrap(), seconds));
            let made: Vec<_> = w.entries.iter().map(|&(e, x)| {
                let a = animation(&out, x).unwrap();
                assert_eq!((f32_at(&out, e + 0x28).unwrap(), f32_at(&out, e + 0x2C).unwrap()), (0.0, a.duration), "from the start to the end");
                assert!(near(f32_at(&out, e + 0x30).unwrap(), a.duration / seconds) && a.duration > seconds - 1e-3);
                // nothing of the piece's map is left: there is a new one or none
                match time_map(a.duration, seconds) {
                    Some(points) => {
                        let map = ptr(&out, e + 0x10).unwrap();
                        assert!(points.iter().enumerate().all(|(i, p)| near(f32_at(&out, map + 4 * i).unwrap(), *p)), "{points:?}");
                        assert_eq!(out[e + 0x18..e + 0x1C], [3, 0, 3, 0]);
                    }
                    None => assert_eq!(out[e + 0x10..e + 0x1C], [0; 12], "a map in a clip of {seconds} seconds"),
                }
                a
            }).collect();
            assert_eq!([made[0].frames, made[1].frames], frames);
            let same = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| near(*a, *b) || a.is_nan() && b.is_nan());
            // skel_a's rotation is the glTF's, the root motion the clip's
            for (f, m) in [(0, mover[0]), (made[0].frames - 1, mover[1])] {
                assert!(same(&made[0].slots[f][8..16], &whole[0].slots[m][8..16]), "the root motion in frame {f}");
            }
            assert!(same(&made[0].slots[made[0].frames - 1][..8], &whole[0].slots[pose][..8]), "the last pose");
            let first = if mover == [15, 35] && pose == 30 { 30 } else { 0 };
            assert!(same(&made[0].slots[0][..8], &whole[0].slots[first][..8]), "the first pose");
        }
        // what a clip shows of an animation, held after its end
        let a = piece(&whole[1], 1.2, 1.6).unwrap();
        assert_eq!((a.frames, a.duration, &a.slots[2], &a.slots[4]), (5, 0.4, &whole[1].slots[14], &whole[1].slots[14]));
        for (from, to) in [(1.0, 1.0), (-1.0, 1.0), (f32::NAN, 1.0), (0.0, f32::INFINITY)] {
            assert!(piece(&whole[1], from, to).is_err(), "{from} to {to}");
        }
    }

    /// `--clip <file>/<clip>`: each part from where the clip starts it to where it ends, so all of them begin together.
    #[test]
    fn one_clip_of_a_file_is_what_it_shows() {
        let mut d = two();
        let (at, whole) = (find(&clips(&d).unwrap(), "wave").at, animations(&d).unwrap());
        plays_from(&mut d, at, 0.5, &[(0.5, 1.0), (0.3, 0.8)]);
        for want in ["wave", "Wave", "wave.clip"] {
            let (anims, name, seconds) = shown(&d, want).unwrap();
            assert_eq!((anims.len(), &name[..], seconds), (2, "wave", 0.5));
            for (a, (was, first, frames)) in anims.iter().zip([(&whole[2], 15, 16), (&whole[3], 3, 6)]) {
                assert_eq!((a.frames, a.slots.len(), &a.tracks), (frames, frames, &was.tracks));
                assert_eq!(format!("{:?}", a.slots), format!("{:?}", &was.slots[first..first + frames]));
            }
        }
        let e = shown(&d, "strut").err().unwrap().to_string();
        assert!(e.contains("it has no clip strut: it has walk, wave"), "{e}");
        // its glTF makes a new clip, and is not one for the whole file
        let (anims, name, seconds) = shown(&d, "wave").unwrap();
        let glb = add_to_glb(&three_bones(), &anims, &name, Some(seconds)).unwrap().0;
        assert_eq!(alone(&d, "walks", &glb).unwrap().as_deref(), Some("wave"));
        assert_eq!(alone(&d, "wave", &glb).unwrap(), None, "the file's own name");
        let more = add_to_glb(&glb, &whole[..2], "more", None).unwrap().0;
        assert_eq!(alone(&d, "walks", &more).unwrap(), None, "another animation beside it");
        // a file with that clip only
        let mut only = d.clone();
        let c = find(&clips(&d).unwrap(), "wave").clone();
        let node = end(&mut only, &[&c.key.to_le_bytes()[..], &c.dict.to_le_bytes(), &to(c.at), &[0; 8]].concat());
        let table = end(&mut only, &to(node));
        put(&mut only, 0x48, &to(table));
        for o in [0x50, 0x58] {
            put(&mut only, o, &1u32.to_le_bytes());
        }
        assert_eq!((clips(&only).unwrap().len(), alone(&only, "walks", &glb).unwrap()), (1, None));
        let mut b = Block::new(&d, d.len()).unwrap();
        let made = add_all(&mut b, "walks", &[("strut".into(), glb)]).unwrap();
        assert_eq!((&made[0].like[..], made[0].other, made[0].all), ("wave", None, false));
        let out = b.done();
        let slots = |c: &str, d: &[u8]| shown(d, c).unwrap().0.iter().map(|a| a.slots.concat()).collect::<Vec<_>>();
        let (new, was) = (slots("strut", &out), slots("wave", &d));
        assert_eq!(new.iter().map(Vec::len).collect::<Vec<_>>(), was.iter().map(Vec::len).collect::<Vec<_>>());
        for (a, b) in new.concat().chunks(4).zip(was.concat().chunks(4)) {
            // a turn and its opposite are the same turn
            let off = |s: f32| a.iter().zip(b).all(|(a, b)| (a - s * b).abs() < 1e-3 || a.is_nan() && b.is_nan());
            assert!(off(1.0) || off(-1.0), "unedited, the new clip shows the same: {a:?} {b:?}");
        }
        // two dictionaries with a clip of one name
        let c = |path: &str| Clip { at: 0, dict: 0, key: 0, path: path.into() };
        assert_eq!(names(&[c("pack:/b@x/turn.clip"), c("pack:/a@x/turn.clip"), c("pack:/a@x/walk.clip")]), ["a@x/turn", "b@x/turn", "walk"]);
        for (name, path) in [("walk", "pack:/a@x/turn.clip"), ("wave", "pack:/b@x/turn.clip")] {
            let at = find(&clips(&d).unwrap(), name).at;
            let t = end(&mut d, format!("{path}\0").as_bytes());
            put(&mut d, at + 0x28, &to(t));
            put(&mut d, at + 0x30, &(path.len() as u16).to_le_bytes());
        }
        assert_eq!(shown(&d, "b@x\\Turn").unwrap().2, 0.5, "the dictionary's own");
        let e = shown(&d, "Turn").err().unwrap().to_string();
        assert!(e.contains("2 of its dictionaries have a clip turn: put the dictionary before it, one of a@x/turn, b@x/turn"), "{e}");
    }

    /// What can't be added says why.
    #[test]
    fn a_clip_that_can_not_be_added_says_why() {
        let d = two();
        let (s, _) = body_and_fingers();
        let glb = glb_of(&d, clips(&d).unwrap().iter().find(|c| c.name() == "walk").unwrap().at, "walk", Some(s));
        let bare = three_bones();
        let two_anims = add_to_glb(&glb, &animations(&d).unwrap()[..1], "other", None).unwrap().0;
        for (names, glb, why) in [
            (vec!["walk"], &glb, "already has a clip walk"),
            (vec!["again", "again"], &glb, "already has a clip again"),
            (vec!["a.b"], &glb, "a clip's name has"),
            (vec![""], &glb, "a clip's name has"),
            (vec!["new"], &bare, "has no animation"),
            (vec!["new"], &two_anims, "leave only the one"),
        ] {
            let mut b = Block::new(&d, d.len()).unwrap();
            let news: Vec<_> = names.iter().map(|n| (n.to_string(), glb.clone())).collect();
            let e = format!("{:#}", add_all(&mut b, "walk", &news).err().unwrap_or_else(|| panic!("{names:?} was added")));
            assert!(e.contains(why), "{e}, not {why}");
        }
        // an event's value of a kind nobody knows could have an offset in it
        let mut odd = d.clone();
        let l = ptr(&odd, find(&clips(&d).unwrap(), "walk").at + 0x48).unwrap();
        let r = records(&odd, l, 0x48).unwrap()[0];
        let a = led(&odd, r + 0x28).unwrap().unwrap();
        odd[a + 4] = 0x99;
        let e = format!("{:#}", add_all(&mut Block::new(&odd, odd.len()).unwrap(), "walk", &[("new".into(), glb)]).err().unwrap());
        assert!(e.contains("0x99"), "{e}");
    }

    /// With VICERPF_GAME_DIR: a copy of a clip of each of the game's files is as the clip is, and the file's own are as they were.
    /// Each animation that `convert` writes finds a clip that plays it. A glTF of what a clip shows comes back as a clip that shows
    /// the same, from its start to its end.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn a_clip_is_added_to_the_games_files() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (mut files, mut added, mut whys) = (0, 0, std::collections::BTreeMap::new());
        let (mut from_gltf, mut pieces, mut others, mut taken) = (0, 0, 0, 0);
        let nodes = ["skel_pelvis", "skel_spine0", "skel_spine1", "skel_spine2", "skel_spine3", "skel_neck_1", "skel_head", "skel_l_upperarm", "skel_l_hand", "skel_r_hand", "skel_l_thigh", "skel_l_foot", "skel_r_foot"];
        let model = crate::clip::whole_glb(json!({ "asset": { "version": "2.0" }, "nodes": nodes.map(|n| json!({ "name": n })) }), Vec::new()).unwrap();
        for archive in ["anim.rpf/anim/ingame/gameplay/locomotion/clip_female_generic.rpf", "anim.rpf/anim/ingame/gameplay/interaction_ped/clip_interaction_ped.rpf", "anim.rpf/anim/ingame/scripted/clip_businesses.rpf", "pack/story000/story000.rpf/anim/cinematic/anim/csc_drt_final.rpf"] {
            let (a, _) = ctx.open(&format!("{}/{archive}", dir.display())).unwrap();
            for e in a.entries.iter().filter(|e| e.virt > 0 && ctx.name(e).ends_with(".zcd")) {
                let file = ctx.name(e);
                let d = a.read(&ctx.exe, e).unwrap();
                let v = &d[..e.virt as usize];
                files += 1;
                let before = sound(v);
                // another clip of the file each time
                let Some(c) = (0..before.len()).map(|i| &before[(files + i) % before.len()]).find(|c| matches!(plays(v, c.at).unwrap(), Ok((w, _)) if !w.entries.is_empty())) else {
                    *whys.entry(before.first().map_or("no clip", |c| plays(v, c.at).unwrap().err().unwrap_or("nothing to play"))).or_insert(0) += 1;
                    continue;
                };
                let w = plays(v, c.at).unwrap().unwrap().0;
                let mut b = Block::new(&d, v.len()).unwrap();
                let w2 = copy(&mut b, c, &w, "made_up_new_clip").unwrap();
                events(&mut b, &before, &[(c.at, w2.clip)]).unwrap();
                // sequences of its own, as `values` gives it
                for &(_, x) in &w2.entries {
                    let shared = sequences(&b.v, x).unwrap().unwrap();
                    own_sequences(&mut b, x, &shared).unwrap();
                }
                let out = b.done();
                let nv = out.len() - (d.len() - v.len());
                assert_eq!(out[nv..], d[v.len()..], "{file}: the other block");
                assert_eq!(crate::clip::cut_sequence(&out, nv), None, "{file}");
                let after = sound(&out[..nv]);
                assert_eq!(after.len(), before.len() + 1);
                assert_eq!(content(&out[..nv], w2.clip), content(v, c.at), "{file}: the copy of {}", c.path);
                for c in &before {
                    assert_eq!(content(&out[..nv], c.at), content(v, c.at), "{file}: {}", c.path);
                }
                added += 1;

                // each animation that `convert` writes, with its name as Blender cuts it
                let stem = file.rsplit('/').next().unwrap().trim_end_matches(".zcd");
                let heads = heads(v).unwrap();
                let bare: Vec<_> = heads.iter().map(|h| Animation { frames: 0, duration: 0.0, tracks: tracks(v, h.0).unwrap(), slots: Vec::new() }).collect();
                let of = takes(&bare).unwrap();
                for t in 0..=of.iter().copied().max().unwrap() {
                    let name = take_name(stem, t);
                    let name = &name[..name.len().min(63)];
                    let bones = bare.iter().zip(&of).filter(|(_, o)| **o == t).flat_map(|(a, _)| a.tracks.iter().map(|t| (t.0, t.1))).filter(|t| [ROTATION, TRANSLATION].contains(&t.1)).collect();
                    let Ok((like, w, _)) = most_like(v, stem, &before, name, &bones, 1.0) else { continue };
                    let plays_it = w.entries.iter().any(|(_, x)| heads.iter().zip(&of).any(|(h, o)| h.0 == *x && *o == t));
                    assert!(plays_it || named(name, like.name()), "{file}: {name} is a copy of {}", like.path);
                    taken += 1;
                }

                // each name leads to one clip, or says why it can't be read (outside `anim.rpf` a clip can have its animations in another file)
                for (n, c) in names(&before).iter().map(|n| (n, before.iter().find(|c| c.path.ends_with(&format!("/{n}.clip"))).unwrap())).take(20) {
                    match plays(v, c.at).unwrap() {
                        Ok(_) => assert_eq!(shown(v, n).unwrap().1, c.name(), "{file}"),
                        Err(why) => assert!(shown(v, n).err().unwrap().to_string().ends_with(why), "{file}: {n}"),
                    }
                }

                // a glTF of what the clip shows
                let seconds = f32_at(v, c.at + 0x78).unwrap();
                let shows = |c: &Clip| plays(v, c.at).unwrap().unwrap().0.entries.iter().map(|&(e, x)| piece(&animation(v, x).unwrap(), f32_at(v, e + 0x28).unwrap(), f32_at(v, e + 0x2C).unwrap()).unwrap()).collect::<Vec<_>>();
                let shown = shows(c);
                let Ok((glb, _)) = add_to_glb(&model, &shown, c.name(), Some(seconds)) else {
                    *whys.entry("none of the model's bones").or_insert(0) += 1;
                    continue;
                };
                let mut b = Block::new(&d, v.len()).unwrap();
                let made = match add_all(&mut b, stem, &[("made_up_new_clip".into(), glb)]) {
                    Ok(m) => m.into_iter().next().unwrap(),
                    Err(e) => {
                        *whys.entry(Box::leak(format!("{e:#}").into_boxed_str())).or_insert(0) += 1;
                        continue;
                    }
                };
                let out = b.done();
                let nv = out.len() - (d.len() - v.len());
                assert_eq!(out[nv..], d[v.len()..], "{file}: the other block");
                assert_eq!(crate::clip::cut_sequence(&out, nv), None, "{file}");
                let after = sound(&out[..nv]);
                for c in &before {
                    assert_eq!(content(&out[..nv], c.at), content(v, c.at), "{file}: {}", c.path);
                }
                let new = after.iter().find(|n| n.name() == "made_up_new_clip").unwrap();
                let like = before.iter().find(|n| n.name() == made.like && n.dict == new.dict).unwrap();
                assert!(like.name().eq_ignore_ascii_case(c.name()), "{file}: {} for {}", like.path, c.path);
                assert_eq!(new.dictionary(stem), made.dict);
                let long = f32_at(&out, new.at + 0x78).unwrap();
                assert!((long - seconds).abs() <= SAME_LENGTH, "{file}: {long} seconds, and {} has {seconds}", c.path);
                let w = plays(&out, new.at).unwrap().unwrap().0;
                pieces += made.piece as usize;
                from_gltf += 1;
                for (i, &(e, x)) in w.entries.iter().enumerate() {
                    let a = animation(&out, x).unwrap();
                    assert_eq!((f32_at(&out, e + 0x28).unwrap(), f32_at(&out, e + 0x2C).unwrap()), (0.0, a.duration), "{file}: {}", c.path);
                    if like.at != c.at || made.all {
                        others += (i == 0) as usize;
                        continue;
                    }
                    let was = &shown[i];
                    assert_eq!((a.frames, &a.tracks), (was.frames, &was.tracks), "{file}: {}", c.path);
                    let off = a.slots.iter().zip(&was.slots).flat_map(|(a, b)| a.chunks(4).zip(b.chunks(4))).map(|(a, b)| {
                        let by = |s: f32| a.iter().zip(b).map(|(a, b)| if a.is_nan() && b.is_nan() { 0.0 } else { (a - s * b).abs() }).fold(0f32, |m, v| if v.is_nan() { f32::INFINITY } else { m.max(v) });
                        by(1.0).min(by(-1.0)) / b.iter().fold(1f32, |m, v| m.max(v.abs()))
                    }).fold(0f32, f32::max);
                    assert!(off < 0.01, "{file}: {}, animation {i}: {off} off", c.path);
                }
            }
        }
        println!("{files} files, a clip added to {added}, and to {from_gltf} from a glTF ({pieces} of them copies of a piece, {others} without a look at the values); {taken} animations of `convert` found their clip; the others: {whys:?}");
        assert!(added > 100 && from_gltf > 100 && pieces > 100 && taken > 100);
    }
}
