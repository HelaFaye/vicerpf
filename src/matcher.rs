//! Motion matchers (`.zmmd`) and pose sets (`.zpmd`), to JSON: which clips the game may pick a movement from, what it
//! compares to pick one, and the poses it knows a ped by. The layout is in docs/FORMAT.md (Motion matchers and
//! pose sets). The weights of a matcher and the flags of its clips go back into the file, in place. Its rows are made
//! from its clips: they are checked here but not written.

use crate::animdict::text;
use crate::clip::{f32_at, ptr, u16_at, u32_at};
use crate::framefilter::take;
use crate::psin::Dict;
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use vicerpf_core::hash::joaat;
use vicerpf_core::names::joaat_from;

/// The clips of a matcher name their dictionary by a joaat that starts from this value, not from 0.
const DICTIONARY: u32 = 0x9DC4_309B;

/// The parts of a bone feature and of a root path feature, in the order of their numbers: the flag, the name and how
/// many numbers it has.
const BONE: [(u8, &str, usize); 4] = [(1, "position", 3), (8, "rotation", 6), (2, "velocity", 3), (4, "angular_velocity", 3)];
const PATH: [(u8, &str, usize); 4] = [(1, "position", 3), (2, "facing", 6), (4, "direction", 3), (0x20, "time", 1)];

/// What the other flags of a root path feature say.
const PATH_IS: [(u8, &str); 3] = [(8, "the other way round"), (0x10, "from the clip's end"), (0x40, "height 0")];

#[derive(Debug, PartialEq)]
struct Path {
    flags: u8,
    seconds: f32,
    step: f32,
    /// Hashes of names that are not known: of the position, of the direction, of the time and of an event.
    keys: [u32; 4],
}

#[derive(Debug, PartialEq)]
struct Feature {
    /// 0 for the ped's root.
    bone: u32,
    path: Option<Path>,
    /// Each part and what a difference in it costs: one weight for each of its numbers.
    parts: Vec<(&'static str, Vec<f32>)>,
}

/// Where on the body, and along which direction, the rows are measured from.
#[derive(Debug, PartialEq)]
enum Frame {
    /// The weighted middle of some bones, on the ground or not.
    Bones(Vec<(u32, f32)>, bool),
    /// The weighted middle of two bones, along the line between them.
    Line([(u32, f32); 2]),
}

/// Rows made from a part of a clip: from a second, so many of them each second.
#[derive(Debug, PartialEq)]
struct Range {
    start: f32,
    rate: f32,
    rows: u32,
    /// A search asks for some bits, and passes over a row that has none of them.
    flags: u32,
    /// Where the flags are: the same ones for each row.
    at: usize,
}

#[derive(Debug, PartialEq)]
struct Clip {
    name: u32,
    /// The hash of its dictionary's name, from `DICTIONARY` on.
    dictionary: u32,
    ranges: Vec<Range>,
}

#[derive(Debug, PartialEq)]
struct Matcher {
    name: String,
    rows: usize,
    numbers: usize,
    /// Where the weights are, one for each number.
    weights: usize,
    /// The rows are in boxes, and a box that is too far off is passed over.
    boxes: bool,
    frame: Option<Frame>,
    features: Vec<Feature>,
    clips: Vec<Clip>,
    bones: HashMap<u32, String>,
}

#[derive(Debug, PartialEq)]
struct Pose {
    dictionary: u32,
    clip: u32,
    points: Vec<[f32; 3]>,
}

#[derive(Debug, PartialEq)]
struct Poses {
    name: String,
    bones: Vec<(u32, f32)>,
    poses: Vec<Pose>,
    names: HashMap<u32, String>,
}

/// The bytes of the file still to read: no part of it is there twice.
struct Left<'a>(&'a [u8], usize);

impl Left<'_> {
    /// `n` things of `size` bytes each at `at`.
    fn span(&mut self, at: usize, n: usize, size: usize) -> Result<usize> {
        let len = n.checked_mul(size).context("too many parts")?;
        take(&mut self.1, len)?;
        ensure!(at.checked_add(len).is_some_and(|end| end <= self.0.len()), "a part runs past the end");
        Ok(at)
    }

    /// The array whose head is at `o`: how many things of `size` bytes it has, and where.
    fn array(&mut self, o: usize, size: usize) -> Result<(usize, usize)> {
        let (n, room) = (u32_at(self.0, o)? as usize, u32_at(self.0, o + 4)?);
        ensure!(n <= room as usize, "an array of {n} with room for {room}");
        if n == 0 {
            return Ok((0, 0));
        }
        let at = ptr(self.0, o + 8).context("an array that points nowhere")?;
        Ok((n, self.span(at, n, size)?))
    }

    fn text(&mut self, o: usize) -> Result<String> {
        let s = text(self.0, o)?;
        take(&mut self.1, s.len())?;
        Ok(s)
    }

    /// The name of the bone of each hash of the skeleton at `s`.
    fn bones(&mut self, s: usize) -> Result<HashMap<u32, String>> {
        let d = self.0;
        let n = match u16_at(d, s + 0x6C)? { 0 => u16_at(d, s + 0x6A)?, n => n } as usize;
        let at = ptr(d, s + 0x28).context("a skeleton without bones")?;
        self.span(at, n, 0x50)?;
        (0..n).map(|i| {
            let b = at + 0x50 * i;
            let name = &d[ptr(d, b + 0x30).context("a bone without a name")?..];
            let name = &name[..name.iter().take(64).position(|c| *c == 0).context("a bone's name does not end")?];
            take(&mut self.1, name.len())?;
            let name = std::str::from_utf8(name).context("a bone's name that is not text")?;
            ensure!(joaat(name) == u32_at(d, b + 0x1C)?, "the bone {name} has another name's hash");
            Ok((joaat(name), name.to_string()))
        }).collect()
    }
}

/// The number at `o`, which has to be one.
fn number(d: &[u8], o: usize) -> Result<f32> {
    let x = f32_at(d, o)?;
    ensure!(x.is_finite(), "no number at 0x{o:x}");
    Ok(x)
}

/// The name of the file at the start of the virtual block `d`, and the objects of its dictionary, each with the hash of its name.
fn root(left: &mut Left) -> Result<(String, Vec<(u32, usize)>)> {
    let d = left.0;
    let name = left.text(0x38)?;
    ensure!(u32_at(d, 0x68)? == joaat(&name), "the file {name} has another name's hash");
    let (buckets, count) = (u32_at(d, 0x50)? as usize, u32_at(d, 0x58)? as usize);
    let mut out = Vec::new();
    if buckets > 0 {
        let at = ptr(d, 0x48).context("no buckets")?;
        left.span(at, buckets, 8)?;
        for b in 0..buckets {
            let mut next = ptr(d, at + 8 * b);
            while let Some(n) = next {
                left.span(n, 1, 0x18)?;
                let key = u32_at(d, n)?;
                ensure!(key as usize % buckets == b, "an object in another's bucket");
                let o = ptr(d, n + 8).context("an object that points nowhere")?;
                ensure!(ptr(d, o + 0x18) == Some(0), "an object of another file");
                out.push((key, o));
                next = ptr(d, n + 16);
            }
        }
    }
    ensure!(out.len() == count, "{} objects, its count says {count}", out.len());
    Ok((name, out))
}

/// The name at `o` of an object, which is `pack:/`, what `key` is the hash of, and an extension.
fn named(left: &mut Left, o: usize, key: u32) -> Result<String> {
    let name = left.text(o)?;
    let file = name.rsplit('/').next().unwrap_or(&name);
    ensure!(joaat(file.rsplit_once('.').map_or(file, |x| x.0)) == key, "{name} has another name's hash");
    Ok(name)
}

fn matchers(d: &[u8]) -> Result<(String, Vec<Matcher>)> {
    let mut left = Left(d, d.len());
    let (name, objects) = root(&mut left)?;
    let all = objects.into_iter().map(|(key, m)| {
        left.span(m, 1, 0x1C0)?;
        let name = named(&mut left, m + 0x38, key)?;
        matcher(&mut left, m, name.clone()).with_context(|| name)
    }).collect::<Result<_>>()?;
    Ok((name, all))
}

fn matcher(left: &mut Left, m: usize, name: String) -> Result<Matcher> {
    let d = left.0;
    let s = ptr(d, m + 0x20).context("no rows to search")?;
    let boxes = match d.get(s + 0xC8).context("its rows run past the end")? {
        1 => false,
        3 => true,
        k => bail!("rows of kind {k}, which no file of the game has"),
    };
    left.span(s, 1, if boxes { 0x158 } else { 0x128 })?;
    let flags = left.array(s + 0x90, 4)?;
    let clips = clips(left, m, flags)?;
    let rows = flags.0;
    let bones = left.bones(ptr(d, s + 0x28).context("no skeleton")?)?;
    let frame = ptr(d, s + 0x30).map(|f| frame(left, f)).transpose().context("the place its rows are measured from")?;
    let (blocks, costs) = left.array(s + 0xB0, 32)?;
    let weights: Vec<f32> = (0..8 * blocks).map(|i| number(d, costs + 4 * i)).collect::<Result<_>>()?;
    let (n, at) = left.array(s + 0x38, 8)?;
    let (mut features, mut numbers) = (Vec::new(), 0);
    for i in 0..n {
        let o = ptr(d, at + 8 * i).context("a feature that points nowhere")?;
        ensure!(u32_at(d, o + 8)? as usize == numbers, "feature {i} does not start where the one before it ends");
        let f = feature(left, o, weights.get(numbers..).unwrap_or_default()).with_context(|| format!("feature {i}"))?;
        ensure!(f.path.is_some() || bones.contains_key(&f.bone), "feature {i} is of a bone the skeleton has not");
        numbers += f.parts.iter().map(|p| p.1.len()).sum::<usize>();
        features.push(f);
    }
    ensure!(blocks == numbers.div_ceil(8) && weights[numbers..].iter().all(|w| *w == 0.0), "{} weights for {numbers} numbers", weights.len());
    // the rows themselves: half floats, a row after the other in steps of 16, or two numbers of eight rows at a time
    let (units, at) = left.array(s + 0xE8, 32)?;
    let (own, sizes) = match boxes {
        false => (rows * numbers.div_ceil(16), [u32_at(d, s + 0xF8)? as usize, u32_at(d, s + 0xFC)? as usize]),
        true => (rows.div_ceil(8) * numbers.div_ceil(2), [u32_at(d, s + 0x128)? as usize, u16_at(d, s + 0x12E)? as usize]),
    };
    ensure!(units == own && sizes == [rows, numbers], "{} rows of {} numbers where its clips and features make {rows} of {numbers}", sizes[0], sizes[1]);
    ensure!(d[at..at + 32 * units].chunks_exact(2).all(|h| h[1] & 0x7C != 0x7C), "a row with something that is no number");
    if boxes {
        let (n, at) = left.array(s + 0xF8, 4)?;
        let order: HashSet<u32> = (0..n).map(|i| u32_at(d, at + 4 * i)).collect::<Result<_>>()?;
        ensure!(n == numbers && order.len() == n && order.iter().all(|i| (*i as usize) < n), "the order of its numbers is not one");
    }
    Ok(Matcher { name, rows, numbers, weights: costs, boxes, frame, features, clips, bones })
}

/// The clips of the matcher at `m` and the rows made from each. `flags` is how many flags there are, one for each row, and where.
fn clips(left: &mut Left, m: usize, flags: (usize, usize)) -> Result<Vec<Clip>> {
    let d = left.0;
    let (n, at) = left.array(m + 0x50, 0x18)?;
    let (rows, first) = left.array(m + 0x60, 4)?;
    let first: Vec<u32> = (0..rows).map(|i| u32_at(d, first + 4 * i)).collect::<Result<_>>()?;
    ensure!(rows == n + 1 && first[0] == 0 && first.windows(2).all(|w| w[0] < w[1]), "the first rows of its {n} ranges are not in order");
    ensure!(first[n] as usize == flags.0, "{} rows with {} flags", first[n], flags.0);
    let (ends, start) = left.array(m + 0x70, 2)?;
    let start: Vec<usize> = (0..ends).map(|i| Ok(u16_at(d, start + 2 * i)? as usize)).collect::<Result<_>>()?;
    ensure!(start.first() == Some(&0) && start.last() == Some(&n) && start.windows(2).all(|w| w[0] < w[1]), "the ranges of its clips are not in order");
    // a table of groups: 16 bytes that say which of 16 places are taken, and the places
    let (groups, used) = (u32_at(d, m + 0xA0)? as usize, u32_at(d, m + 0xA4)? as usize);
    let table = if groups > 0 { ptr(d, m + 0xA8).context("no table of clips")? } else { 0 };
    left.span(table, groups, 16 + 16 * 16)?;
    let mut keys = vec![None; ends - 1];
    for g in (0..groups).map(|g| table + (16 + 16 * 16) * g) {
        for e in (0..16).filter(|i| d[g + i] & 0x80 == 0).map(|i| g + 16 + 16 * i) {
            let i = u32_at(d, e + 8)? as usize;
            let key = keys.get_mut(i).with_context(|| format!("clip {i} of {}", ends - 1))?;
            ensure!(key.replace((u32_at(d, e)?, u32_at(d, e + 4)?)).is_none(), "clip {i} is there twice");
        }
    }
    ensure!(used == keys.len(), "{used} clips, its ranges are of {}", keys.len());
    keys.into_iter().enumerate().map(|(c, key)| {
        let (name, dictionary) = key.with_context(|| format!("clip {c} has no name"))?;
        let ranges = (start[c]..start[c + 1]).map(|i| {
            let o = at + 0x18 * i;
            ensure!(u32_at(d, o + 12)? as usize == c, "range {i} is of another clip");
            let (rows, from) = (first[i + 1] - first[i], flags.1 + 4 * first[i] as usize);
            let r = Range { start: number(d, o)?, rate: number(d, o + 4)?, rows, flags: u32_at(d, from)?, at: from };
            ensure!(d[from..from + 4 * rows as usize].chunks_exact(4).all(|f| f == &d[from..from + 4]), "range {i} has rows with other flags");
            ensure!(r.rate > 0.0, "range {i} has {} rows a second", r.rate);
            Ok(r)
        }).collect::<Result<_>>()?;
        Ok(Clip { name, dictionary, ranges })
    }).collect()
}

fn frame(left: &mut Left, o: usize) -> Result<Frame> {
    let d = left.0;
    match u32_at(d, o + 8)? {
        1 => {
            left.span(o, 1, 0x70)?;
            let ((n, bones), (weights, at)) = (left.array(o + 0x40, 4)?, left.array(o + 0x50, 4)?);
            ensure!(n == weights && n > 0, "{n} bones with {weights} weights");
            Ok(Frame::Bones((0..n).map(|i| Ok((u32_at(d, bones + 4 * i)?, number(d, at + 4 * i)?))).collect::<Result<_>>()?, d[o + 0x60] & 1 != 0))
        }
        2 => {
            left.span(o, 1, 0x30)?;
            Ok(Frame::Line([(u32_at(d, o + 0x10)?, number(d, o + 0x18)?), (u32_at(d, o + 0x14)?, number(d, o + 0x1C)?)]))
        }
        k => bail!("kind {k}, which no file of the game has"),
    }
}

/// The feature at `o`; `weights` are those of its numbers and the ones after.
fn feature(left: &mut Left, o: usize, weights: &[f32]) -> Result<Feature> {
    let d = left.0;
    let (bone, path, flags, of) = match u16_at(d, o + 14)? {
        1 => {
            left.span(o, 1, 0x28)?;
            (u32_at(d, o + 0x18)?, None, d[o + 0x1C], BONE)
        }
        5 => {
            left.span(o, 1, 0x48)?;
            let keys = [u32_at(d, o + 0x18)?, u32_at(d, o + 0x1C)?, u32_at(d, o + 0x20)?, u32_at(d, o + 0x24)?];
            let flags = d[o + 0x3C];
            (u32_at(d, o + 0x28)?, Some(Path { flags, seconds: number(d, o + 0x34)?, step: number(d, o + 0x38)?, keys }), flags, PATH)
        }
        k => bail!("kind {k}, which no file of the game has"),
    };
    let (mut parts, mut at) = (Vec::new(), 0);
    for (_, name, n) in of.into_iter().filter(|p| flags & p.0 != 0) {
        parts.push((name, weights.get(at..at + n).context("it has no weights")?.to_vec()));
        at += n;
    }
    ensure!(u16_at(d, o + 12)? as usize == at, "{} numbers, its parts have {at}", u16_at(d, o + 12)?);
    Ok(Feature { bone, path, parts })
}

fn pose_sets(d: &[u8]) -> Result<(String, Vec<Poses>)> {
    let mut left = Left(d, d.len());
    let (name, objects) = root(&mut left)?;
    let all = objects.into_iter().map(|(key, s)| {
        left.span(s, 1, 0x80)?;
        let name = named(&mut left, s + 0x40, key)?;
        poses(&mut left, s, name.clone()).with_context(|| name)
    }).collect::<Result<_>>()?;
    Ok((name, all))
}

fn poses(left: &mut Left, s: usize, name: String) -> Result<Poses> {
    let d = left.0;
    let names = left.bones(ptr(d, s + 0x50).context("no skeleton")?)?;
    let n = u16_at(d, s + 0x38)? as usize;
    let at = ptr(d, s + 0x30).context("no bones")?;
    left.span(at, n, 16)?;
    let bones: Vec<(u32, f32)> = (0..n).map(|i| Ok((u32_at(d, at + 16 * i)?, number(d, at + 16 * i + 4)?))).collect::<Result<_>>()?;
    ensure!(bones.iter().all(|b| names.contains_key(&b.0)), "a bone the skeleton has not");
    let count = u16_at(d, s + 0x28)? as usize;
    let list = ptr(d, s + 0x20).context("no poses")?;
    left.span(list, count, 8)?;
    let poses = (0..count).map(|i| {
        let p = ptr(d, list + 8 * i).context("a pose that points nowhere")?;
        left.span(p, 1, 0x30)?;
        let c = ptr(d, p + 0x20).context("a pose without points")?;
        left.span(c, 1, 0x60)?;
        // the points of the bones twice, the second time at another moment: the same ones in the game's file
        let points = u16_at(d, c + 8)? as usize;
        ensure!(points == 2 * n, "pose {i} has {points} points for {n} bones");
        let at = ptr(d, c).context("points that are nowhere")?;
        left.span(at, points, 16)?;
        let points = (0..n).map(|k| Ok([number(d, at + 16 * k)?, number(d, at + 16 * k + 4)?, number(d, at + 16 * k + 8)?])).collect::<Result<_>>()?;
        Ok(Pose { dictionary: u32_at(d, p)?, clip: u32_at(d, p + 4)?, points })
    }).collect::<Result<_>>()?;
    Ok(Poses { name, bones, poses, names })
}

/// How many matchers a `.zmmd` has, all of them read. `d` is its virtual block.
pub fn count(d: &[u8]) -> Result<usize> {
    Ok(matchers(d)?.1.len())
}

/// How many poses a `.zpmd` has, all of them read. `d` is its virtual block.
pub fn pose_count(d: &[u8]) -> Result<usize> {
    Ok(pose_sets(d)?.1.iter().map(|s| s.poses.len()).sum())
}

/// The names among `all` of the clip dictionaries of these hashes, each a joaat from `DICTIONARY` on or a plain one.
fn dictionaries<'a>(want: HashSet<u32>, all: impl Iterator<Item = &'a str>) -> HashMap<u32, &'a str> {
    all.filter(|n| n.contains('@')).flat_map(|n| [(joaat_from(DICTIONARY, n), n), (joaat(n), n)]).filter(|x| want.contains(&x.0)).collect()
}

fn quoted(s: &str) -> String {
    Value::from(s).to_string()
}

/// The name of the hash `h`, or the hash.
fn known(h: u32, name: Option<&str>) -> String {
    quoted(&name.map_or_else(|| format!("0x{h:08X}"), str::to_string))
}

/// `lines` as a JSON list or object, `open` and `close` its brackets, a line each.
fn block(lines: &[String], open: char, close: char, indent: &str) -> String {
    if lines.is_empty() { format!("{open}{close}") } else { format!("{open}\n{indent}  {}\n{indent}{close}", lines.join(&format!(",\n{indent}  "))) }
}

/// The matchers of a `.zmmd` as JSON, a line for each feature and each clip. `d` is its virtual block, `all` the names known.
pub fn to_json<'a>(d: &[u8], names: &Dict, all: impl Iterator<Item = &'a str>) -> Result<String> {
    let (name, list) = matchers(d)?;
    let dicts = dictionaries(list.iter().flat_map(|m| &m.clips).map(|c| c.dictionary).collect(), all);
    let second = |s: f64| (s * 1e4).round() / 1e4;
    let out: Vec<String> = list.iter().map(|m| {
        let bone = |h: u32| known(h, m.bones.get(&h).map(String::as_str));
        let weighed = |l: &[(u32, f32)]| l.iter().map(|(b, w)| format!("{}: {w}", bone(*b))).collect::<Vec<_>>().join(", ");
        let mut lines = vec![
            format!("\"name\": {}", quoted(&m.name)),
            format!("\"rows\": {}, \"numbers\": {}, \"search\": \"{}\"", m.rows, m.numbers, if m.boxes { "boxes" } else { "all rows" }),
        ];
        lines.extend(m.frame.as_ref().map(|f| match f {
            Frame::Bones(l, ground) => format!("\"measured_from\": {{\"middle_of\": {{{}}}, \"on_ground\": {ground}}}", weighed(l)),
            Frame::Line(l) => format!("\"measured_from\": {{\"line_between\": {{{}}}}}", weighed(l)),
        }));
        let features: Vec<String> = m.features.iter().map(|f| {
            let mut x = Vec::new();
            match &f.path {
                Some(p) => {
                    let is: Vec<String> = PATH_IS.iter().filter(|i| p.flags & i.0 != 0).map(|i| quoted(i.1)).collect();
                    x.push(format!("\"root_path\": [{}], \"seconds\": {}, \"step\": {}", is.join(", "), p.seconds, p.step));
                    x.extend(["key", "direction_key", "time_key", "event"].iter().zip(p.keys).filter(|k| k.1 != 0).map(|(what, k)| format!("\"{what}\": {}", known(k, (names.0)(k).as_deref()))));
                    x.extend((f.bone != 0).then(|| format!("\"bone\": {}", bone(f.bone))));
                }
                None => x.push(format!("\"bone\": {}", bone(f.bone))),
            }
            x.extend(f.parts.iter().map(|(name, w)| match w.iter().all(|x| x == &w[0]) {
                true => format!("\"{name}\": {}", w[0]),
                false => format!("\"{name}\": [{}]", w.iter().map(f32::to_string).collect::<Vec<_>>().join(", ")),
            }));
            format!("{{{}}}", x.join(", "))
        }).collect();
        lines.push(format!("\"features\": {}", block(&features, '[', ']', "      ")));
        let clips: Vec<String> = m.clips.iter().map(|c| {
            let ranges: Vec<String> = c.ranges.iter().map(|r| {
                let rate = r.rate as f64;
                let from = (r.start as f64 * rate).round_ties_even() / rate;
                format!("{{\"from\": {}, \"to\": {}, \"rate\": {}, \"rows\": {}, \"flags\": {}}}", second(from), second(from + (r.rows - 1) as f64 / rate), r.rate, r.rows, r.flags)
            }).collect();
            let dict = known(c.dictionary, dicts.get(&c.dictionary).copied());
            format!("{{\"dictionary\": {dict}, \"clip\": {}, \"ranges\": [{}]}}", known(c.name, (names.0)(c.name).as_deref()), ranges.join(", "))
        }).collect();
        lines.push(format!("\"clips\": {}", block(&clips, '[', ']', "      ")));
        block(&lines, '{', '}', "    ")
    }).collect();
    let units = "a range of a clip is in seconds; a feature's numbers are what a difference in it costs, of 1 for a whole row; a search passes over a range that has none of the flags it asks for";
    Ok(format!("{{\n  \"name\": {},\n  \"units\": {},\n  \"matchers\": {}\n}}\n", quoted(&name), quoted(units), block(&out, '[', ']', "  ")))
}

/// A step into JSON: the name of a member or the place in a list.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    Key(String),
    At(usize),
}

/// A number of a matcher that is to be changed.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// The weights of a matcher from one of its numbers on.
    Weights { matcher: usize, first: usize, to: Vec<f32> },
    /// The flags of so many rows, from an offset on.
    Flags { at: usize, rows: usize, to: u32 },
}

/// Whether two texts of the JSON say the same: a name says the same as its hash.
fn says(old: &str, new: &str) -> bool {
    let hash = |s: &str| s.strip_prefix("0x").and_then(|h| u32::from_str_radix(h, 16).ok());
    old == new || hash(old).is_some_and(|h| hash(new).map_or_else(|| [joaat(new), joaat_from(DICTIONARY, new)].contains(&h), |n| n == h))
}

/// The numbers and texts of `new` that are not those of `old`, each with the way to it. The weights of a part are one of them,
/// whether they are a number or a list.
fn changed<'a>(path: &mut Vec<Step>, old: &Value, new: &'a Value, out: &mut Vec<(Vec<Step>, &'a Value)>) -> Result<()> {
    let part = path.len() == 5 && path[2] == Step::Key("features".into());
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            if let Some(k) = b.keys().find(|k| !a.contains_key(*k)).or_else(|| a.keys().find(|k| !b.contains_key(*k))) {
                bail!("{}{k} is {}", way(path), if b.contains_key(k) { "not in the game's file" } else { "missing" });
            }
            for (k, v) in b {
                path.push(Step::Key(k.clone()));
                changed(path, &a[k], v, out)?;
                path.pop();
            }
        }
        (Value::Array(a), Value::Array(b)) if !part => {
            ensure!(a.len() == b.len(), "{}a list of {} where the game's file has {}: nothing can be added or taken out", way(path), b.len(), a.len());
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                path.push(Step::At(i));
                changed(path, x, y, out)?;
                path.pop();
            }
        }
        (Value::String(a), Value::String(b)) if says(a, b) => {}
        (Value::Number(a), Value::Number(b)) if a.as_f64() == b.as_f64() => {}
        _ if old == new => {}
        _ => out.push((path.clone(), new)),
    }
    Ok(())
}

/// The way to a place of the JSON, for a message.
fn way(path: &[Step]) -> String {
    let steps: Vec<String> = path.iter().map(|s| match s { Step::Key(k) => k.clone(), Step::At(i) => i.to_string() }).collect();
    if steps.is_empty() { String::new() } else { format!("{}: ", steps.join("/")) }
}

/// What the JSON of a `.zmmd` changes in the file with the virtual block `d`: weights of features and flags of ranges.
pub fn edits(d: &[u8], text: &str) -> Result<Vec<Edit>> {
    let old: Value = serde_json::from_str(&to_json(d, &Dict(&|_| None), [].into_iter())?)?;
    let new: Value = serde_json::from_str(text).context("not JSON")?;
    let (list, mut found) = (matchers(d)?.1, Vec::new());
    // the note about the units is not a part of the file
    let note = |v: &Value| v.as_object().map(|o| Value::Object(o.iter().filter(|x| x.0 != "units").map(|(k, v)| (k.clone(), v.clone())).collect()));
    let (old, new) = (note(&old).unwrap_or(old), note(&new).context("not the JSON of a motion matcher file")?);
    changed(&mut Vec::new(), &old, &new, &mut found)?;
    found.into_iter().map(|(path, v)| {
        let edit = match &path[..] {
            [_, Step::At(m), Step::Key(l), Step::At(f), Step::Key(part)] if l == "features" => {
                let features = &list[*m].features;
                let before = features[..*f].iter().flat_map(|f| &f.parts).map(|p| p.1.len()).sum::<usize>();
                let parts = &features[*f].parts;
                parts.iter().position(|p| p.0 == part).map(|i| {
                    let n = parts[i].1.len();
                    let to: Vec<f32> = match v {
                        Value::Array(l) => l.iter().map(weight).collect::<Result<_>>()?,
                        v => vec![weight(v)?; n],
                    };
                    ensure!(to.len() == n, "{} weights where it has {n} numbers", to.len());
                    Ok(Edit::Weights { matcher: *m, first: before + parts[..i].iter().map(|p| p.1.len()).sum::<usize>(), to })
                })
            }
            [_, Step::At(m), _, Step::At(c), _, Step::At(r), Step::Key(k)] if k == "flags" => {
                let r = &list[*m].clips[*c].ranges[*r];
                let to = v.as_u64().and_then(|x| u32::try_from(x).ok()).ok_or_else(|| anyhow!("{v} is not a whole number from 0 to {}", u32::MAX));
                Some(to.map(|to| Edit::Flags { at: r.at, rows: r.rows as usize, to }))
            }
            _ => None,
        };
        edit.unwrap_or_else(|| Err(anyhow!("this cannot be changed: only the weights of features and the flags of ranges go back"))).with_context(|| way(&path).trim_end_matches(": ").to_string())
    }).collect()
}

fn weight(v: &Value) -> Result<f32> {
    v.as_f64().map(|x| x as f32).filter(|x| x.is_finite() && *x >= 0.0).with_context(|| format!("{v} is not a weight, which is a number from 0 up"))
}

/// The file with the virtual block `d` and these edits. The weights of a matcher add up to 1 in all of the game's files, so
/// the ones of a changed matcher are scaled until they do.
pub fn apply(d: &[u8], edits: &[Edit]) -> Result<Vec<u8>> {
    let (list, mut out, mut touched) = (matchers(d)?.1, d.to_vec(), BTreeSet::new());
    for e in edits {
        match e {
            Edit::Weights { matcher, first, to } => {
                let at = list[*matcher].weights + 4 * first;
                to.iter().enumerate().for_each(|(i, w)| out[at + 4 * i..][..4].copy_from_slice(&w.to_le_bytes()));
                touched.insert(*matcher);
            }
            Edit::Flags { at, rows, to } => out[*at..at + 4 * rows].chunks_exact_mut(4).for_each(|f| f.copy_from_slice(&to.to_le_bytes())),
        }
    }
    for m in touched.into_iter().map(|m| &list[m]) {
        let places = || (0..m.numbers).map(|i| m.weights + 4 * i);
        let sum: f64 = places().map(|o| f32_at(&out, o).map(f64::from)).sum::<Result<_>>()?;
        ensure!(sum > 0.0, "{}: all of its weights are 0", m.name);
        // the game's own are up to 0.000002 off
        if (sum - 1.0).abs() > 1e-5 {
            for o in places() {
                let w = (f32_at(&out, o)? as f64 / sum) as f32;
                out[o..o + 4].copy_from_slice(&w.to_le_bytes());
            }
        }
    }
    matchers(&out)?;
    Ok(out)
}

/// The pose sets of a `.zpmd` as JSON, a line for each bone and each pose's point. `d` is its virtual block, `all` the names known.
pub fn poses_json<'a>(d: &[u8], names: &Dict, all: impl Iterator<Item = &'a str>) -> Result<String> {
    let (name, list) = pose_sets(d)?;
    let dicts = dictionaries(list.iter().flat_map(|s| &s.poses).map(|p| p.dictionary).collect(), all);
    let out: Vec<String> = list.iter().map(|s| {
        let bone = |h: u32| known(h, s.names.get(&h).map(String::as_str));
        let bones: Vec<String> = s.bones.iter().map(|(b, w)| format!("{}: {w}", bone(*b))).collect();
        let poses: Vec<String> = s.poses.iter().map(|p| {
            let points: Vec<String> = s.bones.iter().zip(&p.points).map(|(b, [x, y, z])| format!("{}: [{x}, {y}, {z}]", bone(b.0))).collect();
            let head = format!("\"dictionary\": {}, \"clip\": {}", known(p.dictionary, dicts.get(&p.dictionary).copied()), known(p.clip, (names.0)(p.clip).as_deref()));
            block(&[head, format!("\"points\": {}", block(&points, '{', '}', "          "))], '{', '}', "        ")
        }).collect();
        let lines = [format!("\"name\": {}", quoted(&s.name)), format!("\"weights\": {}", block(&bones, '{', '}', "      ")), format!("\"poses\": {}", block(&poses, '[', ']', "      "))];
        block(&lines, '{', '}', "    ")
    }).collect();
    let units = "metres; a point is the pelvis plus the way from it to the bone divided by the bone's weight";
    Ok(format!("{{\n  \"name\": {},\n  \"units\": {},\n  \"pose_sets\": {}\n}}\n", quoted(&name), quoted(units), block(&out, '[', ']', "  ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: u64 = 0x5000_0000;

    fn put(d: &mut [u8], o: usize, b: &[u8]) {
        d[o..o + b.len()].copy_from_slice(b);
    }

    fn put32(d: &mut [u8], o: usize, n: u32) {
        put(d, o, &n.to_le_bytes());
    }

    fn putf(d: &mut [u8], o: usize, x: f32) {
        put(d, o, &x.to_le_bytes());
    }

    /// Room for a part of `n` bytes at the end, on a whole 16.
    fn room(d: &mut Vec<u8>, n: usize) -> usize {
        let at = d.len().next_multiple_of(16);
        d.resize(at + n, 0);
        at
    }

    fn point(d: &mut [u8], o: usize, to: usize) {
        put(d, o, &(V + to as u64).to_le_bytes());
    }

    /// An array of `n` things of these bytes, its head at `o`.
    fn array(d: &mut Vec<u8>, o: usize, n: usize, bytes: &[u8]) -> usize {
        let at = room(d, bytes.len());
        put(d, at, bytes);
        put32(d, o, n as u32);
        put32(d, o + 4, n as u32);
        point(d, o + 8, at);
        at
    }

    fn words(l: &[u32]) -> Vec<u8> {
        l.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn floats(l: &[f32]) -> Vec<u8> {
        l.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn string(d: &mut Vec<u8>, o: usize, s: &str) {
        let at = room(d, s.len() + 1);
        put(d, at, s.as_bytes());
        point(d, o, at);
        put(d, o + 8, &(s.len() as u16).to_le_bytes());
        put(d, o + 10, &(s.len() as u16 + 1).to_le_bytes());
    }

    /// A file of one object of `size` bytes, and where the object is.
    fn file(name: &str, object: &str, size: usize, path: usize) -> (Vec<u8>, usize) {
        let mut d = vec![0u8; 0xD0];
        string(&mut d, 0x38, name);
        put32(&mut d, 0x68, joaat(name));
        let (buckets, node, o) = (room(&mut d, 8 * 11), room(&mut d, 0x18), room(&mut d, size));
        let key = joaat(object.rsplit_once('.').unwrap().0);
        point(&mut d, 0x48, buckets);
        put32(&mut d, 0x50, 11);
        put32(&mut d, 0x58, 1);
        point(&mut d, buckets + 8 * (key as usize % 11), node);
        put32(&mut d, node, key);
        point(&mut d, node + 8, o);
        point(&mut d, o + 0x18, 0);
        string(&mut d, o + path, &format!("pack:/{object}"));
        (d, o)
    }

    fn skeleton(d: &mut Vec<u8>, o: usize) {
        let names = ["SKEL_ROOT", "SKEL_Pelvis", "SKEL_L_Hand"];
        let s = room(d, 0x80);
        let bones = room(d, 0x50 * names.len());
        point(d, o, s);
        point(d, s + 0x28, bones);
        put(d, s + 0x6A, &(names.len() as u16).to_le_bytes());
        for (i, n) in names.iter().enumerate() {
            let at = room(d, n.len() + 1);
            put(d, at, n.as_bytes());
            put32(d, bones + 0x50 * i + 0x1C, joaat(n));
            point(d, bones + 0x50 * i + 0x30, at);
        }
    }

    /// One matcher with six rows of nine numbers, from two clips.
    fn made_up(boxes: bool) -> Vec<u8> {
        let (mut d, m) = file("test_set", "male.motionmatcher", 0x1C0, 0x38);
        let ranges: Vec<u8> = [(0.0, 30.0, 0), (0.0, 2.5, 1), (0.5, 2.5, 1)].iter()
            .flat_map(|&(start, rate, clip)| [floats(&[start, rate, -1.0]), words(&[clip, 0, 0])].concat()).collect();
        array(&mut d, m + 0x50, 3, &ranges);
        array(&mut d, m + 0x60, 4, &words(&[0, 2, 5, 6]));
        array(&mut d, m + 0x70, 3, &[0, 0, 1, 0, 3, 0]);
        let table = room(&mut d, 16 + 256);
        put32(&mut d, m + 0xA0, 1);
        put32(&mut d, m + 0xA4, 2);
        point(&mut d, m + 0xA8, table);
        put(&mut d, table, &[0x80; 16]);
        for (place, clip, name) in [(2, 0, "idle"), (7, 1, "walk")] {
            d[table + place] = 5;
            put(&mut d, table + 16 + 16 * place, &words(&[joaat(name), joaat_from(DICTIONARY, "move@slow"), clip]));
        }
        let s = room(&mut d, 0x158);
        point(&mut d, m + 0x20, s);
        d[s + 0xC8] = if boxes { 3 } else { 1 };
        array(&mut d, s + 0x90, 6, &words(&[1, 1, 15, 15, 15, 2]));
        skeleton(&mut d, s + 0x28);
        let f = room(&mut d, 0x70);
        point(&mut d, s + 0x30, f);
        if boxes {
            put32(&mut d, f + 8, 2);
            put(&mut d, f + 0x10, &words(&[joaat("SKEL_Pelvis"), joaat("SKEL_L_Hand")]));
            put(&mut d, f + 0x18, &floats(&[0.75, 0.25]));
        } else {
            put32(&mut d, f + 8, 1);
            array(&mut d, f + 0x40, 1, &words(&[joaat("SKEL_Pelvis")]));
            array(&mut d, f + 0x50, 1, &floats(&[1.0]));
            d[f + 0x60] = 7;
        }
        let (hand, path) = (room(&mut d, 0x28), room(&mut d, 0x48));
        put(&mut d, hand + 12, &[6, 0, 1, 0]);
        put32(&mut d, hand + 0x18, joaat("SKEL_L_Hand"));
        d[hand + 0x1C] = 1 | 2;
        put32(&mut d, path + 8, 6);
        put(&mut d, path + 12, &[3, 0, 5, 0]);
        put32(&mut d, path + 0x1C, 0xABCD);
        putf(&mut d, path + 0x38, 0.5);
        d[path + 0x3C] = 4 | 0x10;
        let list: Vec<u8> = [hand, path].iter().flat_map(|o| (V + *o as u64).to_le_bytes()).collect();
        array(&mut d, s + 0x38, 2, &list);
        let mut weights = vec![0.125, 0.125, 0.125, 0.0625, 0.0625, 0.0625, 0.25, 0.0625, 0.125];
        weights.resize(16, 0.0);
        array(&mut d, s + 0xB0, 2, &floats(&weights));
        let units = if boxes { 5 } else { 6 };
        array(&mut d, s + 0xE8, units, &vec![0x3C; 32 * units]);
        if boxes {
            array(&mut d, s + 0xF8, 9, &words(&[8, 0, 1, 2, 3, 4, 5, 6, 7]));
            put32(&mut d, s + 0x128, 6);
            put(&mut d, s + 0x12E, &[9, 0]);
        } else {
            put(&mut d, s + 0xF8, &words(&[6, 9]));
        }
        d
    }

    /// One set with one pose of two bones.
    fn made_up_poses() -> Vec<u8> {
        let (mut d, s) = file("test_poses", "male.pmdb", 0x80, 0x40);
        skeleton(&mut d, s + 0x50);
        let bones = room(&mut d, 32);
        for (i, (name, w)) in [("SKEL_Pelvis", 1.0), ("SKEL_L_Hand", 0.5)].iter().enumerate() {
            put32(&mut d, bones + 16 * i, joaat(name));
            put(&mut d, bones + 16 * i + 4, &floats(&[*w, 1.0 / w]));
        }
        point(&mut d, s + 0x30, bones);
        d[s + 0x38] = 2;
        let (list, pose, cloud, points) = (room(&mut d, 8), room(&mut d, 0x30), room(&mut d, 0x60), room(&mut d, 64));
        point(&mut d, s + 0x20, list);
        d[s + 0x28] = 1;
        point(&mut d, list, pose);
        put(&mut d, pose, &words(&[joaat("move@slow"), joaat("idle")]));
        point(&mut d, pose + 0x20, cloud);
        point(&mut d, cloud, points);
        d[cloud + 8] = 4;
        put(&mut d, points, &floats(&[0.0, 0.25, 0.5, 0.0, 1.0, -1.5, 0.0, 0.0]));
        d
    }

    fn name(h: u32) -> Option<String> {
        ["idle", "walk"].iter().find(|n| joaat(n) == h).map(|n| n.to_string())
    }

    const ALL: [&str; 3] = ["move", "move@fast", "move@slow"];

    #[test]
    fn a_matcher_reads() {
        let text = to_json(&made_up(false), &Dict(&name), ALL.into_iter()).unwrap();
        for line in [
            r#""name": "pack:/male.motionmatcher""#,
            r#""rows": 6, "numbers": 9, "search": "all rows""#,
            r#""measured_from": {"middle_of": {"SKEL_Pelvis": 1}, "on_ground": true}"#,
            r#"{"bone": "SKEL_L_Hand", "position": 0.125, "velocity": 0.0625}"#,
            r#"{"root_path": ["from the clip's end"], "seconds": 0, "step": 0.5, "direction_key": "0x0000ABCD", "direction": [0.25, 0.0625, 0.125]}"#,
            r#"{"dictionary": "move@slow", "clip": "idle", "ranges": [{"from": 0, "to": 0.0333, "rate": 30, "rows": 2, "flags": 1}]}"#,
            r#""clip": "walk", "ranges": [{"from": 0, "to": 0.8, "rate": 2.5, "rows": 3, "flags": 15}, {"from": 0.4, "to": 0.4, "rate": 2.5, "rows": 1, "flags": 2}]}"#,
        ] {
            assert!(text.contains(line), "{line}: {text}");
        }
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["name"], "test_set");
        let text = to_json(&made_up(true), &Dict(&|_| None), [].into_iter()).unwrap();
        assert!(text.contains(r#""search": "boxes""#) && text.contains(r#""measured_from": {"line_between": {"SKEL_Pelvis": 0.75, "SKEL_L_Hand": 0.25}}"#), "{text}");
        assert!(text.contains(&format!(r#"{{"dictionary": "0x{:08X}", "clip": "0x{:08X}", "#, joaat_from(DICTIONARY, "move@slow"), joaat("idle"))), "{text}");
        assert_eq!(count(&made_up(true)).unwrap(), 1);
    }

    /// The made-up matcher with one place of its JSON changed, put back in the file.
    fn change(boxes: bool, places: &[(&str, Value)]) -> Result<Vec<u8>> {
        let d = made_up(boxes);
        let mut v: Value = serde_json::from_str(&to_json(&d, &Dict(&name), ALL.into_iter())?)?;
        for (place, to) in places {
            *v.pointer_mut(&format!("/matchers/0/{place}")).unwrap() = to.clone();
        }
        apply(&d, &edits(&d, &v.to_string())?)
    }

    #[test]
    fn a_matcher_comes_back_the_same() {
        for boxes in [false, true] {
            let d = made_up(boxes);
            assert!(change(boxes, &[]).unwrap() == d);
            // names or hashes, it is the same file
            let text = to_json(&d, &Dict(&|_| None), [].into_iter()).unwrap();
            assert_eq!(edits(&d, &text).unwrap(), []);
        }
    }

    #[test]
    fn changed_flags_go_to_each_row() {
        let new = change(false, &[("clips/1/ranges/0/flags", 0.into())]).unwrap();
        let (old, at) = (made_up(false), matchers(&new).unwrap().1[0].clips[1].ranges[0].at);
        assert_eq!(new[at - 8..at + 16], words(&[1, 1, 0, 0, 0, 2]));
        assert!(new[..at] == old[..at] && new[at + 12..] == old[at + 12..]);
    }

    #[test]
    fn changed_weights_add_up_to_1() {
        let parts = |d: &[u8]| matchers(d).unwrap().1[0].features.iter().flat_map(|f| f.parts.clone()).map(|p| p.1).collect::<Vec<_>>();
        for boxes in [false, true] {
            // the hand's place counts three times as much: 0.375 more in all, and then each is scaled to 1.75 less
            let new = change(boxes, &[("features/0/position", 0.375.into())]).unwrap();
            assert_eq!(parts(&new), [[0.375f32 / 1.75; 3].to_vec(), [0.0625 / 1.75; 3].to_vec(), vec![0.25 / 1.75, 0.0625 / 1.75, 0.125 / 1.75]]);
            // weights that add up to 1 are put in as they are
            let new = change(boxes, &[("features/0/position", serde_json::json!([0.25, 0.125, 0])), ("features/1/direction", serde_json::json!([0, 0.1875, 0.25]))]).unwrap();
            assert_eq!(parts(&new), [vec![0.25, 0.125, 0.0], vec![0.0625; 3], vec![0.0, 0.1875, 0.25]]);
        }
    }

    #[test]
    fn what_else_changes_says_so() {
        let zero = [("features/0/position", 0.into()), ("features/0/velocity", 0.into()), ("features/1/direction", 0.into())];
        for (places, says) in [
            (&[("features/0/position", Value::from(-1))][..], "matchers/0/features/0/position: -1 is not a weight"),
            (&[("features/0/position", serde_json::json!([1, 2]))], "2 weights where it has 3 numbers"),
            (&zero, "all of its weights are 0"),
            (&[("features/0/bone", "SKEL_Pelvis".into())], "matchers/0/features/0/bone: this cannot be changed"),
            (&[("features/1/step", 1.into())], "matchers/0/features/1/step: this cannot be changed"),
            (&[("clips/0/clip", "walk".into())], "matchers/0/clips/0/clip: this cannot be changed"),
            (&[("clips/0/ranges/0/flags", (-1).into())], "matchers/0/clips/0/ranges/0/flags: -1 is not a whole number"),
            (&[("clips/0/ranges/0/rows", 3.into())], "matchers/0/clips/0/ranges/0/rows: this cannot be changed"),
            (&[("clips", serde_json::json!([]))], "matchers/0/clips: a list of 0 where the game's file has 2"),
            (&[("features/0", serde_json::json!({"bone": "SKEL_L_Hand"}))], "matchers/0/features/0: position is missing"),
            (&[("clips/0/ranges/0", serde_json::json!({"speed": 1}))], "speed is not in the game's file"),
        ] {
            let err = format!("{:#}", change(false, places).unwrap_err());
            assert!(err.contains(says), "{says}: {err}");
        }
        assert!(edits(&made_up(false), "[]").is_err() && edits(&made_up(false), "{").is_err());
    }

    #[test]
    fn a_pose_set_reads() {
        let text = poses_json(&made_up_poses(), &Dict(&name), ALL.into_iter()).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        let set = &v["pose_sets"][0];
        assert_eq!((&set["name"], &set["weights"]["SKEL_L_Hand"]), (&"pack:/male.pmdb".into(), &0.5.into()));
        let pose = &set["poses"][0];
        assert_eq!((&pose["dictionary"], &pose["clip"], &pose["points"]["SKEL_L_Hand"][1]), (&"move@slow".into(), &"idle".into(), &(-1.5).into()));
        assert_eq!(pose_count(&made_up_poses()).unwrap(), 1);
    }

    #[test]
    fn a_matcher_file_cut_short() {
        let all = |d: &[u8]| (to_json(d, &Dict(&name), ALL.into_iter()).is_ok(), poses_json(d, &Dict(&name), ALL.into_iter()).is_ok());
        for d in [made_up(false), made_up(true), made_up_poses()] {
            for i in 0..d.len() {
                for v in [0, 0xFF, d[i] ^ 0x80] {
                    let mut b = d.clone();
                    b[i] = v;
                    all(&b);
                }
                all(&d[..i]);
            }
        }
    }

    /// Every `.zmmd` and `.zpmd` of the game reads, and the JSON is JSON with as many rows.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn game_matchers() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        let seen: [AtomicUsize; 4] = Default::default();
        crate::tests::every(&["mmd", "pmd"], |name, d, virt| {
            let d = d.get(..virt).context("shorter than its virtual block")?;
            let dict = Dict(&|_| None);
            if name.ends_with("pmd") {
                let v: Value = serde_json::from_str(&poses_json(d, &dict, [].into_iter())?)?;
                ensure!(v["pose_sets"][0]["poses"].as_array().is_some_and(|l| l.len() == 17) && pose_count(d)? == 17, "other poses");
                return Ok(());
            }
            let text = to_json(d, &dict, [].into_iter())?;
            let mut v: Value = serde_json::from_str(&text)?;
            let list = matchers(d)?.1;
            ensure!(edits(d, &text)?.is_empty() && apply(d, &[])? == d, "it does not come back the same");
            ensure!(!list.is_empty() && v["matchers"].as_array().is_some_and(|l| l.len() == list.len()), "other matchers");
            for m in &list {
                let sum: f32 = m.features.iter().flat_map(|f| &f.parts).flat_map(|p| &p.1).sum();
                ensure!((sum - 1.0).abs() < 1e-3, "{} has weights of {sum}", m.name);
                ensure!(m.features.iter().flat_map(|f| &f.parts).all(|p| p.1.iter().all(|w| w == &p.1[0])), "{} has a part of several weights", m.name);
            }
            // every weight and every range changed: nothing else in the file is another
            let (mut may, mut n) = (vec![false; d.len()], [1, list.len(), 0, 0]);
            for (m, v) in list.iter().zip(v["matchers"].as_array_mut().context("no matchers")?) {
                may[m.weights..m.weights + 4 * m.numbers].fill(true);
                for (i, (f, v)) in m.features.iter().zip(v["features"].as_array_mut().context("no features")?).enumerate() {
                    f.parts.iter().for_each(|p| v[p.0] = (i + 1).into());
                    n[2] += f.parts.len();
                }
                for (c, v) in m.clips.iter().zip(v["clips"].as_array_mut().context("no clips")?) {
                    for (r, v) in c.ranges.iter().zip(v["ranges"].as_array_mut().context("no ranges")?) {
                        may[r.at..r.at + 4 * r.rows as usize].fill(true);
                        v["flags"] = (r.flags ^ 0x100).into();
                        n[3] += 1;
                    }
                }
            }
            let new = apply(d, &edits(d, &v.to_string())?)?;
            ensure!(new.len() == d.len() && (0..d.len()).all(|i| new[i] == d[i] || may[i]), "another byte has changed");
            for (a, b) in list.iter().zip(&matchers(&new)?.1) {
                let weights = |m: &Matcher| m.features.iter().flat_map(|f| f.parts.iter().map(|p| p.1[0])).collect::<Vec<_>>();
                let (w, k) = (weights(b), b.features.iter().flat_map(|f| &f.parts).flat_map(|p| &p.1).sum::<f32>());
                ensure!((k - 1.0).abs() < 1e-5 && w.last() > w.first() || a.features.len() == 1, "{} has weights of {k}", a.name);
                let flags = |m: &Matcher| m.clips.iter().flat_map(|c| c.ranges.iter().map(|r| r.flags)).collect::<Vec<_>>();
                ensure!(flags(a).iter().zip(flags(b)).all(|(a, b)| a ^ 0x100 == b), "{} has other flags", a.name);
            }
            seen.iter().zip(n).for_each(|(s, n)| _ = s.fetch_add(n, Relaxed));
            Ok(())
        });
        let seen = seen.map(|n| n.into_inner());
        println!("[files, matchers, parts, ranges] written: {seen:?}");
        assert!(seen.iter().all(|n| *n > 0), "{seen:?}");
    }
}
