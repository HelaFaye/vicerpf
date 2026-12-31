//! Animation clips (`.zcd`, type 67) to glTF animations. The format is in docs/FORMAT.md, "Clips"; in short:
//!
//! - A clip holds one or more animations (0x70 bytes each: frames at +0x14, frames a sequence at +0x16, the
//!   duration at +0x18, the name at +0x20, the sequences at +0x40 with their count at +0x48, the tracks at +0x50
//!   with theirs at +0x58), each sampled at its own rate over the same time: (frames - 1) / duration.
//! - A track is 12 bytes: the bone (joaat of its lowercase name), the kind (joaat: `bonerotation`,
//!   `bonetranslation`, ...) and the format (0 quaternion, 2 vec3, 4 float). Track i owns slots 4i to 4i+3.
//! - A sequence: a 32-byte header (frames at +0x1A, frame length at +0x1C, frame data at +0x20 + the u32 at
//!   +0x0C), the channel data from +0x20, the frames, then 11 u16 counts and a list of slots for each channel
//!   type (each list padded to a multiple of 4). Types: 0 static quaternion (w rebuilt), 1 static vec3, 2 static
//!   float, 4 quantized float, 5 indirect quantized float, 7 quaternion from three stored values (the list entry
//!   is 4 x track + the rebuilt component), 8 quaternion of four stored values, 10 linear float.
//! - Sequence k starts at frame k x (frames a sequence); neighbours share a frame.

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};

const BASE: u64 = 0x5000_0000;
/// The most values the animations of one file may have (the game's largest has 308,973,404).
pub(crate) const MOST: usize = 1 << 29;
/// The most values one animation may have (the game's largest has 21,414,800).
const ONE: usize = 1 << 26;
pub const ROTATION: u32 = 0x98E1_750C;
pub const TRANSLATION: u32 = 0xF791_A95F;
/// The two tracks of a clip's root motion, in the order of a sequence's index of them (docs/FORMAT.md, Clips).
const MOVER: [u32; 2] = [0x7E58_C0A0, 0x103C_A38A];

/// The least that a rotation's value may be in any frame for `write_sequence` to leave it out. The nearer it is to 0, the
/// more the 16-bit steps of the other three move it.
const REBUILT: f32 = 0.1;

/// The most bytes of a sequence. No sequence of the game is larger (11,496 animations of 2,880 `.zcd`, and one is exactly this);
/// a longer animation is in more of them.
const SEQUENCE: usize = 0x1_8000;

/// How far a glTF animation may be from the clip's length and still mean the same length, in seconds: Blender saves whole
/// frames, 24 a second unless the scene says otherwise.
pub(crate) const SAME_LENGTH: f32 = 1.0 / 24.0 + 0.001;

/// One animation of a clip: its frames, duration, tracks (bone, kind, format) and the decoded slots,
/// `frames` rows of 4 x tracks values (NaN where nothing writes).
#[derive(Clone)]
pub struct Animation {
    pub frames: usize,
    pub duration: f32,
    pub tracks: Vec<(u32, u32, u32)>,
    pub slots: Vec<Vec<f32>>,
}

pub(crate) fn u16_at(d: &[u8], o: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(d.get(o..o + 2).context("clip: read past the end")?.try_into()?))
}
pub(crate) fn u32_at(d: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(d.get(o..o + 4).context("clip: read past the end")?.try_into()?))
}
pub(crate) fn f32_at(d: &[u8], o: usize) -> Result<f32> {
    Ok(f32::from_bits(u32_at(d, o)?))
}
pub(crate) fn ptr(d: &[u8], o: usize) -> Option<usize> {
    let v = u64::from_le_bytes(d.get(o..o + 8)?.try_into().ok()?);
    (BASE..BASE + d.len() as u64).contains(&v).then(|| (v - BASE) as usize)
}

/// Bits of a little-endian bit string held in 32-bit words, word `w(i)` the i-th.
fn bits(w: &dyn Fn(usize) -> u32, p: usize, n: u32) -> u64 {
    let mut v = 0u64;
    for k in 0..n as usize {
        let b = p + k;
        v |= ((w(b / 32) >> (b % 32)) as u64 & 1) << k;
    }
    v
}

/// The sequences of the animation at `x`, when what is there has an animation's shape (two pointers and two
/// matching counts each).
pub(crate) fn sequences(d: &[u8], x: usize) -> Result<Option<Vec<usize>>> {
    let (Some(ps), Some(_)) = (ptr(d, x + 0x40), ptr(d, x + 0x50)) else { return Ok(None) };
    let (ns, ns2, nt, nt2) = (u16_at(d, x + 0x48)?, u16_at(d, x + 0x4A)?, u16_at(d, x + 0x58)?, u16_at(d, x + 0x5A)?);
    Ok((ns == ns2 && nt == nt2 && (1..1000).contains(&ns) && (1..5000).contains(&nt)).then(|| (0..ns as usize).map(|i| ptr(d, ps + 8 * i)).collect()).flatten())
}

/// Where a decoded clip's animations are, found by their shape: (the animation's offset, the offsets of its
/// sequences).
pub(crate) fn heads(d: &[u8]) -> Result<Vec<(usize, Vec<usize>)>> {
    let mut out = Vec::new();
    let mut x = 0;
    while x + 0x60 <= d.len() {
        if let Some(seqs) = sequences(d, x)? {
            out.push((x, seqs));
        }
        x += 8;
    }
    Ok(out)
}

/// The animations of a decoded clip.
pub fn animations(d: &[u8]) -> Result<Vec<Animation>> {
    let mut size = 0;
    heads(d)?.into_iter().map(|(x, _)| {
        let a = animation(d, x)?;
        add(&mut size, &a)?;
        Ok(a)
    }).collect()
}

/// Adds the values of `a` to `size`, which has to stay under `MOST`.
pub(crate) fn add(size: &mut usize, a: &Animation) -> Result<()> {
    *size += a.frames * a.tracks.len() * 4;
    ensure!(*size <= MOST, "clip: its animations have more than {MOST} values");
    Ok(())
}

/// The animation at `x`.
pub(crate) fn animation(d: &[u8], x: usize) -> Result<Animation> {
    let seqs = sequences(d, x)?.context("clip: no animation here")?;
    let (pt, nt) = (ptr(d, x + 0x50).context("clip: no tracks")?, u16_at(d, x + 0x58)? as usize);
    let (frames, per) = (u16_at(d, x + 0x14)? as usize, u16_at(d, x + 0x16)? as usize);
    let duration = f32_at(d, x + 0x18)?;
    let tracks = (0..nt).map(|i| Ok((u32_at(d, pt + 12 * i)?, u32_at(d, pt + 12 * i + 4)?, u32_at(d, pt + 12 * i + 8)?))).collect::<Result<Vec<_>>>()?;
    ensure!(frames * tracks.len() * 4 <= ONE, "clip: an animation of {frames} frames and {nt} tracks");
    let mut slots = vec![vec![f32::NAN; 4 * tracks.len()]; frames];
    let mut there = vec![false; frames];
    for (k, &h) in seqs.iter().enumerate() {
        let s = sequence(d, h, tracks.len())?;
        for (f, row) in s.into_iter().enumerate().take(frames.saturating_sub(k * per)) {
            slots[k * per + f] = row;
            there[k * per + f] = true;
        }
    }
    if let Some(f) = there.iter().position(|t| !t) {
        bail!("clip: no sequence has frame {f} of {frames}");
    }
    Ok(Animation { frames, duration, tracks, slots })
}

/// A sequence's length from its header to the end of its slot lists (what +0x10 holds less the header). The
/// body part's sequences hold an index of their root motion after the lists, which +0x04 counts too.
fn lists_end(d: &[u8], h: usize) -> Result<usize> {
    let (foff, nf, flen) = (u32_at(d, h + 12)? as usize, u16_at(d, h + 0x16)? as usize, u16_at(d, h + 0x18)? as usize);
    let fend = h + 0x20 + foff + nf * flen;
    let lists: usize = (0..11).map(|t| u16_at(d, fend + 2 * t).map(|c| (c as usize).div_ceil(4) * 4)).sum::<Result<_>>()?;
    Ok(fend + 22 + 2 * lists - h - 0x20)
}

/// A sequence written again from `rows` (its frames of 4 x tracks slots): a constant value as a static channel
/// (0 quaternion, 1 vector, 2 float), a changing one as a 16-bit quantized float (4), a changing quaternion as three
/// of its values (7) or all four (8). The game blends each stored value between two frames before it rebuilds the
/// rotation, so a quaternion never changes sign from one frame to the next: q and -q are one rotation, but halfway
/// between them is none. The value that type 7 leaves out has to stay above 0 (`REBUILT`). `hdr` is the old sequence's header, kept where its fields are not known (+0x00 among them). When it
/// counts root motion channels (+0x1F: 4 bits for each track of `MOVER`), the index of them after the lists is made
/// for the new channels.
pub(crate) fn write_sequence(hdr: &[u8], tracks: &[(u32, u32, u32)], rows: &[Vec<f32>]) -> Result<Vec<u8>> {
    let nf = rows.len();
    ensure!(nf > 0 && hdr.len() == 0x20, "clip: a sequence of no frames");
    let col = |s: usize| -> Result<Vec<f32>> { rows.iter().enumerate().map(|(f, r)| r.get(s).copied().filter(|v| v.is_finite()).with_context(|| format!("clip: slot {s} has no value in frame {f}"))).collect() };
    let flat = |c: &[f32]| c.iter().all(|v| (v - c[0]).abs() < 1e-7);
    let (mut st0, mut st1, mut st2, mut q4) = (Vec::new(), Vec::new(), Vec::new(), Vec::<(usize, Vec<f32>)>::new());
    let (mut t7, mut t8) = (Vec::new(), Vec::new());
    let mut one = |s: usize, c: Vec<f32>, st2: &mut Vec<(usize, f32)>| if flat(&c) { st2.push((s, c[0])) } else { q4.push((s, c)) };
    for (i, &(_, _, fmt)) in tracks.iter().enumerate() {
        let s = 4 * i;
        match fmt {
            0 => {
                // unit length, with the sign that is nearer to the frame before
                let mut q: Vec<[f32; 4]> = (0..nf).map(|f| [0, 1, 2, 3].map(|c| rows[f].get(s + c).copied().unwrap_or(f32::NAN))).collect();
                let mut last = [0.0, 0.0, 0.0, 1.0];
                for (f, v) in q.iter_mut().enumerate() {
                    let l = v.iter().map(|c| c * c).sum::<f32>().sqrt();
                    ensure!(l.is_finite() && l > 0.0, "clip: track {i} has no rotation in frame {f}");
                    let k = if v.iter().zip(&last).map(|(a, b)| a * b).sum::<f32>() < 0.0 { -l } else { l };
                    v.iter_mut().for_each(|c| *c /= k);
                    last = *v;
                }
                if q.iter().all(|v| v.iter().zip(&q[0]).all(|(a, b)| (a - b).abs() < 1e-7)) {
                    st0.push((s, [q[0][0], q[0][1], q[0][2]]));
                } else {
                    // how far each component stays from 0 on the side it starts on; the farthest can be left out
                    let least = [0, 1, 2, 3].map(|c| q.iter().map(|v| v[c] * q[0][c].signum()).fold(f32::MAX, f32::min));
                    let out = (0..4).max_by(|&a, &b| least[a].total_cmp(&least[b])).filter(|&c| least[c] > REBUILT);
                    let sign = out.map_or(1.0, |c| q[0][c].signum());
                    // the three that are left are in the first three slots
                    for (k, c) in (0..4).filter(|&c| Some(c) != out).enumerate() {
                        one(s + k, q.iter().map(|v| v[c] * sign).collect(), &mut st2);
                    }
                    match out {
                        Some(c) => t7.push(s + c),
                        None => t8.push(s),
                    }
                }
            }
            2 => {
                let c: Vec<Vec<f32>> = (0..3).map(|c| col(s + c)).collect::<Result<_>>()?;
                if c.iter().all(|c| flat(c)) {
                    st1.push((s, [c[0][0], c[1][0], c[2][0]]));
                } else {
                    for (k, c) in c.into_iter().enumerate() {
                        one(s + k, c, &mut st2);
                    }
                }
            }
            4 => one(s, col(s)?, &mut st2),
            _ => bail!("clip: track {i} has format {fmt}, which vicerpf does not write"),
        }
    }
    let mut data = Vec::new();
    for (_, q) in &st0 {
        q.iter().for_each(|v| data.extend(v.to_le_bytes()));
    }
    for (_, v) in &st1 {
        v.iter().for_each(|v| data.extend(v.to_le_bytes()));
    }
    for (_, v) in &st2 {
        data.extend(v.to_le_bytes());
    }
    let mut scaled = Vec::new();
    for (_, c) in &q4 {
        let (lo, hi) = c.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        let sc = (hi - lo) / 65535.0;
        data.extend(16u32.to_le_bytes());
        data.extend(sc.to_le_bytes());
        data.extend(lo.to_le_bytes());
        scaled.push(c.iter().map(|v| (((v - lo) / sc).round() as i64).clamp(0, 65535) as u64).collect::<Vec<_>>());
    }
    let bits = 16 * q4.len();
    let flen = bits.div_ceil(32) * 4;
    let foff = data.len();
    for f in 0..nf {
        let mut words = vec![0u32; flen / 4];
        for (k, c) in scaled.iter().enumerate() {
            let p = 16 * k;
            words[p / 32] |= (c[f] as u32) << (p % 32);
        }
        words.iter().for_each(|w| data.extend(w.to_le_bytes()));
    }
    let pad = u16::try_from(4 * tracks.len()).context("clip: too many tracks")?;
    let lists: [Vec<usize>; 11] = [st0.iter().map(|x| x.0).collect(), st1.iter().map(|x| x.0).collect(), st2.iter().map(|x| x.0).collect(), vec![], q4.iter().map(|x| x.0).collect(), vec![], vec![], t7, t8, vec![], vec![]];
    for l in &lists {
        data.extend((l.len() as u16).to_le_bytes());
    }
    for l in &lists {
        for k in 0..l.len().div_ceil(4) * 4 {
            data.extend(l.get(k).map_or(pad, |&s| s as u16).to_le_bytes());
        }
    }
    let n = data.len();
    let mut out = hdr.to_vec();
    if hdr[0x1F] != 0 {
        let (w1, w2) = (3 * st0.len(), 3 * (st0.len() + st1.len()));
        let w4 = w2 + st2.len();
        // (type, slot, its data in words from the channel data's start, its bit in a frame)
        let places: Vec<(u8, usize, usize, usize)> = lists[0].iter().enumerate().map(|(k, &s)| (0, s, 3 * k, 0))
            .chain(lists[1].iter().enumerate().map(|(k, &s)| (1, s, w1 + 3 * k, 0)))
            .chain(lists[2].iter().enumerate().map(|(k, &s)| (2, s, w2 + k, 0)))
            .chain(lists[4].iter().enumerate().map(|(k, &s)| (4, s, w4 + 3 * k, 16 * k)))
            .chain(lists[7].iter().map(|&s| (7, s, foff / 4, bits)))
            .chain(lists[8].iter().map(|&s| (8, s, foff / 4, bits)))
            .collect();
        let mut counts = [0u8; 2];
        for ((count, kind), had) in counts.iter_mut().zip(MOVER).zip([hdr[0x1F] >> 4, hdr[0x1F] & 15]) {
            if had == 0 {
                continue;
            }
            let mut of = tracks.iter().enumerate().filter(|(_, t)| t.1 == kind);
            let (i, _) = of.next().context("clip: a sequence with root motion and no track of it")?;
            ensure!(of.next().is_none(), "clip: a sequence with root motion and two tracks of it (0x{kind:08x})");
            for &(t, s, word, bit) in places.iter().filter(|p| p.1 / 4 == i) {
                data.extend([t, (s % 4) as u8]);
                data.extend(u16::try_from(word)?.to_le_bytes());
                data.extend(u16::try_from(bit)?.to_le_bytes());
                *count += 1;
            }
        }
        out[0x1F] = counts[0] << 4 | counts[1];
    }
    out[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
    out[12..16].copy_from_slice(&(foff as u32).to_le_bytes());
    out[16..20].copy_from_slice(&((n + 0x20) as u32).to_le_bytes());
    out[0x16..0x18].copy_from_slice(&u16::try_from(nf)?.to_le_bytes());
    out[0x18..0x1A].copy_from_slice(&u16::try_from(flen)?.to_le_bytes());
    // the words of type 5 data: no channel of that type is written
    out[0x1A..0x1C].fill(0);
    out[0x1C..0x1E].copy_from_slice(&u16::try_from(bits)?.to_le_bytes());
    out.extend(data);
    Ok(out)
}

/// `rows` (an animation's frames) as sequences of at most `SEQUENCE` bytes, and the frames a sequence (+0x16 of the
/// animation): neighbours share a frame, and the number is one less than a multiple of 16, as in the game's own. Sequence k
/// gets the header `hdrs[k]`, or the last there is.
fn write_sequences(hdrs: &[&[u8]], tracks: &[(u32, u32, u32)], rows: &[Vec<f32>]) -> Result<(usize, Vec<Vec<u8>>)> {
    let steps = rows.len().saturating_sub(1).max(1);
    let mut per = rows.len().next_multiple_of(16).max(16) - 1;
    loop {
        let seqs = (0..steps.div_ceil(per)).map(|k| write_sequence(hdrs[k.min(hdrs.len() - 1)], tracks, &rows[k * per..rows.len().min(k * per + per + 1)])).collect::<Result<Vec<_>>>()?;
        let most = seqs.iter().map(Vec::len).max().unwrap_or(0);
        if most <= SEQUENCE {
            return Ok((per, seqs));
        }
        ensure!(per > 15, "clip: 16 frames of {} tracks take more than one sequence holds", tracks.len());
        // about as many frames as fit, and at least 16 fewer
        per = ((per + 1) * SEQUENCE / most / 16 * 16).clamp(16, per - 15) - 1;
    }
}

/// What a clip plays: what a new length or a copy of it needs.
pub(crate) struct Whole {
    /// the clip object and its list, which both have the seconds
    pub clip: usize,
    pub list: usize,
    /// (the clip's entry for an animation, the animation)
    pub entries: Vec<(usize, usize)>,
}

const DAMAGED: &str = "clip: its table of clips";

/// The clip object at `clip` and why its length can't be changed, if so, or why it can't be copied either.
pub(crate) fn plays(d: &[u8], clip: usize) -> Result<std::result::Result<(Whole, Option<&'static str>), &'static str>> {
    // a clip of the other kind, whose animation has the place of the lists
    if u32_at(d, clip + 0x20)? == 1 {
        return Ok(Err("it has no list of animations"));
    }
    if u32_at(d, clip + 0x10)? != 1 || u16_at(d, clip + 0x70)? != 1 {
        return Ok(Err("it is put together from more than one list of animations"));
    }
    let list = ptr(d, clip + 0x68).context(DAMAGED)?;
    let first = ptr(d, list).context(DAMAGED)?;
    let mut entries: Vec<(usize, usize)> = Vec::new();
    let mut fixed = None;
    for e in (0..u16_at(d, list + 8)? as usize).map(|i| first + 0x38 * i) {
        // 16 bytes ahead of what `heads` finds
        let Some(x) = ptr(d, e).map(|q| q + 0x10) else { return Ok(Err("it uses an animation of another file")) };
        if entries.iter().any(|&(_, y)| y == x) {
            return Ok(Err("it uses one animation twice"));
        }
        if f32_at(d, e + 0x28)?.abs() > 1e-6 || (f32_at(d, e + 0x2C)? - f32_at(d, x + 0x18)?).abs() > 1e-4 {
            fixed = fixed.or(Some("it plays only a part of its animations"));
        }
        if u16_at(d, x + 0x14)? < 2 || f32_at(d, x + 0x18)? <= 0.0 {
            fixed = fixed.or(Some("one of its animations is a single frame"));
        }
        entries.push((e, x));
    }
    Ok(Ok((Whole { clip, list, entries }, fixed)))
}

/// The one clip of `d`, when nothing else plays its animations, or why its length can't be changed.
fn whole(d: &[u8]) -> Result<std::result::Result<Whole, &'static str>> {
    let table = ptr(d, 0x48).context(DAMAGED)?;
    let mut clips = Vec::new();
    let n = u32_at(d, 0x50)? as usize;
    ensure!(n <= d.len() / 8, DAMAGED);
    for k in 0..n {
        let mut node = ptr(d, table + 8 * k);
        while let Some(o) = node {
            clips.push(ptr(d, o + 8).context(DAMAGED)?);
            if clips.len() > 1 {
                return Ok(Err("its file has other clips, which can use the same animations"));
            }
            node = ptr(d, o + 0x10);
        }
    }
    let Some(&clip) = clips.first() else { return Ok(Err("its file has no clip")) };
    let w = match plays(d, clip)? {
        Ok((w, None)) => w,
        Ok((_, Some(why))) | Err(why) => return Ok(Err(why)),
    };
    let mut found: Vec<usize> = w.entries.iter().map(|e| e.1).collect();
    found.sort_unstable();
    if found != heads(d)?.iter().map(|h| h.0).collect::<Vec<_>>() {
        return Ok(Err("its file has animations that the clip does not use"));
    }
    Ok(Ok(w))
}

/// The seconds of the clip in `d`, a decoded `.zcd`, when `replace` can give it a new length, else why it can't.
pub fn length(d: &[u8]) -> Result<std::result::Result<f32, &'static str>> {
    Ok(match whole(d)? {
        Ok(w) => Ok(f32_at(d, w.clip + 0x78)?),
        Err(why) => Err(why),
    })
}

/// When a clip shows the frames of one of its parts. A part of few frames a second can end after the clip: it plays at its own
/// speed up to its last whole frame inside the clip, and goes through the rest in what is left.
struct Due {
    /// the part's last frame, and its frames a second
    last: f64,
    fps: f64,
    /// the last frame at its own speed, 0 when the part goes evenly from the clip's start to its end
    whole: f64,
    seconds: f64,
}

impl Due {
    fn new(frames: usize, duration: f32, seconds: f32) -> Due {
        let last = frames.saturating_sub(1).max(1) as f64;
        if frames < 2 || duration <= 0.0 || seconds <= 0.0 {
            return Due { last, fps: 30.0, whole: 0.0, seconds: last / 30.0 };
        }
        let fps = last / duration as f64;
        let fps = if fps.round() >= 1.0 && (fps - fps.round()).abs() < 0.02 { fps.round() } else { fps };
        let mut whole = if duration - seconds > 1e-3 { (seconds as f64 * fps + 2e-3).floor().min(last - 1.0) } else { 0.0 };
        // from 256 seconds on it can have the very second of the clip's end, as an f32: one frame less
        if whole > 0.0 && (whole / fps) as f32 >= seconds {
            whole -= 1.0;
        }
        Due { last, fps, whole, seconds: seconds as f64 }
    }

    /// The second of the clip that shows frame `f`.
    fn time(&self, f: usize) -> f64 {
        let (f, t) = (f as f64, self.whole / self.fps);
        if f <= self.whole { f / self.fps } else { t + (f - self.whole) / (self.last - self.whole) * (self.seconds - t) }
    }

    /// The frame, or the place between two, that the clip shows at second `t`.
    fn frame(&self, t: f64) -> f64 {
        let own = self.whole / self.fps;
        if t <= own { t * self.fps } else { (self.whole + (t - own) / (self.seconds - own) * (self.last - self.whole)).min(self.last) }
    }
}

/// What a clip shows of `a` when it plays it from second `start` to `end`, as an animation of its own. All entries of the game
/// start and end on a frame. After the end of `a` its last frame is held.
pub(crate) fn piece(a: &Animation, start: f32, end: f32) -> Result<Animation> {
    ensure!(a.frames > 1 && a.duration > 0.0 && start >= 0.0 && end > start, "clip: {start} to {end} seconds of an animation of {} frames", a.frames);
    let fps = Due::new(a.frames, a.duration, a.duration).fps;
    let (first, last) = ((start as f64 * fps).round() as usize, (end as f64 * fps - 1e-2).ceil() as usize);
    ensure!(last > first && last - first < 0xFFFF, "clip: {start} to {end} seconds at {fps} frames a second are not from 2 to 65,535 frames");
    ensure!((last - first + 1) * a.tracks.len() * 4 <= ONE, "clip: {} seconds of {} tracks are too much for one animation", end - start, a.tracks.len());
    let slots: Vec<_> = (first..=last).map(|f| a.slots[f.min(a.frames - 1)].clone()).collect();
    Ok(Animation { frames: slots.len(), duration: ((last - first) as f64 / fps) as f32, tracks: a.tracks.clone(), slots })
}

/// `a`, a part of a clip of `old` seconds, for one of `seconds`: as many frames as its own rate needs, what the clip showed
/// spread over the new time. The rate stays, so the part ends up to one frame after the clip, as the game's own do (`Due`).
fn stretch(a: &mut Animation, old: f32, seconds: f32) -> Result<()> {
    ensure!(a.frames > 1 && a.duration > 0.0 && seconds > 0.0, "clip: an animation of {} frames has no length to change", a.frames);
    let was = Due::new(a.frames, a.duration, old);
    let rate = was.fps;
    let last = (seconds as f64 * rate - 1e-3).ceil().max(1.0) as usize;
    ensure!(last < 0xFFFF, "clip: {seconds} seconds at {rate} frames a second are more frames than a clip can hold (65,535)");
    ensure!((last + 1) * a.tracks.len() * 4 <= ONE, "clip: {seconds} seconds of {} tracks are too much for one animation", a.tracks.len());
    let duration = (last as f64 / rate) as f32;
    let due = Due::new(last + 1, duration, seconds);
    let slots = (0..=last).map(|f| {
        let at = was.frame(due.time(f) * old as f64 / seconds as f64);
        let k = (at as usize).min(a.frames - 1);
        let (p, q, u) = (&a.slots[k], &a.slots[(k + 1).min(a.frames - 1)], (at - k as f64) as f32);
        if u < 1e-4 {
            return p.clone();
        }
        let mut row: Vec<f32> = p.iter().zip(q).map(|(x, y)| x * (1.0 - u) + y * u).collect();
        for (i, t) in a.tracks.iter().enumerate() {
            let s = 4 * i;
            if t.2 == 0 {
                // the shorter way between two rotations
                let flip = if (s..s + 4).map(|c| p[c] * q[c]).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
                (s..s + 4).for_each(|c| row[c] = p[c] * (1.0 - u) + flip * q[c] * u);
                let l = row[s..s + 4].iter().map(|c| c * c).sum::<f32>().sqrt();
                row[s..s + 4].iter_mut().for_each(|c| *c /= l);
            }
        }
        row
    }).collect();
    (a.frames, a.duration, a.slots) = (last + 1, duration, slots);
    Ok(())
}

/// `Block::replace` for a whole file: the clip `d` is `virt` bytes of virtual block, then its physical block.
#[cfg(test)]
pub fn replace(d: &[u8], virt: usize, new: &[Animation], seconds: Option<f32>) -> Result<Vec<u8>> {
    let mut b = Block::new(d, virt)?;
    b.replace(new, seconds)?;
    Ok(b.done())
}

/// A clip's file while it is edited: its virtual block, which only grows at its end, so every place in it stays.
pub struct Block<'a> {
    d: &'a [u8],
    virt: usize,
    pub(crate) v: Vec<u8>,
    /// (start, end) of what was put at the end
    put: Vec<(usize, usize)>,
}

impl<'a> Block<'a> {
    pub fn new(d: &'a [u8], virt: usize) -> Result<Self> {
        ensure!(virt <= d.len() && virt % 16 == 0, "clip: a virtual block of {virt} bytes");
        Ok(Block { d, virt, v: d[..virt].to_vec(), put: Vec::new() })
    }

    /// `b` at the end, 16-byte aligned: where it is.
    pub(crate) fn append(&mut self, b: &[u8]) -> usize {
        self.v.resize(self.v.len().next_multiple_of(16), 0);
        let at = self.v.len();
        self.v.extend(b);
        self.put.push((at, self.v.len()));
        at
    }

    /// Makes the pointer at `at` one to `to`.
    pub(crate) fn point(&mut self, at: usize, to: usize) {
        self.v[at..at + 8].copy_from_slice(&(BASE + to as u64).to_le_bytes());
    }

    /// The values of the file's animations replaced by `new` (the same animations and tracks, as `animations` gives them, values
    /// changed). A sequence whose values did not change is kept as it is, so an unedited clip gives its own bytes; a changed
    /// one is written again (`write_sequence`) at the end of the virtual block and pointed to, and its animation's largest
    /// sequence length (+0x38) set. An animation with one that would be larger than `SEQUENCE` is written again whole, in more
    /// sequences. `seconds` is the clip's new length, when `from_glb` gave `new` one: only then can its frames differ.
    pub fn replace(&mut self, new: &[Animation], seconds: Option<f32>) -> Result<()> {
        let d = &self.d[..self.virt];
        let (heads, old) = (heads(d)?, animations(d)?);
        ensure!(old.len() == new.len(), "the clip has {} animations, the new values {}", old.len(), new.len());
        let w = match seconds {
            Some(_) => Some(whole(d)?.map_err(|why| anyhow::anyhow!("clip: its length can't be changed: {why}"))?),
            None => None,
        };
        self.values(&heads, &old, new, seconds.zip(w.as_ref()))
    }

    /// The animations at `heads`, which hold `old`, with the values of `new`. `seconds` is the new length of the clip that plays
    /// them, and that clip.
    pub(crate) fn values(&mut self, heads: &[(usize, Vec<usize>)], old: &[Animation], new: &[Animation], seconds: Option<(f32, &Whole)>) -> Result<()> {
        for (((x, seqs), o), n) in heads.iter().zip(old).zip(new) {
            let timed = o.frames != n.frames || o.duration != n.duration;
            ensure!(o.tracks == n.tracks && n.slots.len() == n.frames && (!timed || seconds.is_some()), "an animation's new values do not have its tracks and frames");
            if o.frames == 0 {
                continue;
            }
            let per = u16_at(&self.v, x + 0x16)? as usize;
            // (the sequence, its bytes) of each that changed
            let mut changed = Vec::new();
            for (k, &h) in seqs.iter().enumerate() {
                let nf = u16_at(&self.v, h + 0x16)? as usize;
                let same = !timed && (0..nf).all(|f| {
                    let f = (k * per + f).min(n.frames - 1);
                    o.slots[f].iter().zip(&n.slots[f]).all(|(a, b)| a == b || (a - b).abs() < 1e-4 || (a.is_nan() && b.is_nan()))
                });
                if same {
                    continue;
                }
                let end = h + 0x20 + lists_end(&self.v, h)?;
                // what is after the lists is the index of the root motion, 6 bytes a channel, which is written again
                let index = 6 * ((self.v[h + 0x1F] >> 4) + (self.v[h + 0x1F] & 15)) as usize;
                ensure!(end + index == h + 0x20 + u32_at(&self.v, h + 4)? as usize, "clip: a sequence with something after its lists that vicerpf does not know");
                if !timed {
                    let rows: Vec<Vec<f32>> = (0..nf).map(|f| n.slots[(k * per + f).min(n.frames - 1)].clone()).collect();
                    changed.push((k, write_sequence(&self.v[h..h + 0x20], &n.tracks, &rows)?));
                }
            }
            if changed.is_empty() && !timed {
                continue;
            }
            let mut ps = ptr(&self.v, x + 0x40).context("clip: no sequences")?;
            let mut count = seqs.len();
            if timed || changed.iter().any(|(_, s)| s.len() > SEQUENCE) {
                let (per, all) = write_sequences(&seqs.iter().map(|&h| &self.v[h..h + 0x20]).collect::<Vec<_>>(), &n.tracks, &n.slots)?;
                if all.len() > count {
                    ps = self.append(&vec![0; 8 * all.len()]);
                    self.v[x + 0x40..x + 0x48].copy_from_slice(&(BASE + ps as u64).to_le_bytes());
                } else {
                    self.v[ps + 8 * all.len()..ps + 8 * count].fill(0);
                }
                count = all.len();
                let c = u16::try_from(count)?.to_le_bytes();
                self.v[x + 0x48..x + 0x4C].copy_from_slice(&[c, c].concat());
                self.v[x + 0x14..x + 0x16].copy_from_slice(&u16::try_from(n.frames)?.to_le_bytes());
                self.v[x + 0x16..x + 0x18].copy_from_slice(&u16::try_from(per)?.to_le_bytes());
                self.v[x + 0x18..x + 0x1C].copy_from_slice(&n.duration.to_le_bytes());
                changed = all.into_iter().enumerate().collect();
            }
            for (k, s) in &changed {
                let at = self.append(s);
                self.v[ps + 8 * k..ps + 8 * k + 8].copy_from_slice(&(BASE + at as u64).to_le_bytes());
            }
            // every sequence's length, the kept ones included
            let mut longest = 0;
            for k in 0..count {
                let h = ptr(&self.v, ps + 8 * k).context("clip: a sequence pointer")?;
                longest = longest.max(u32_at(&self.v, h + 4)? as usize + 0x20);
            }
            self.v[x + 0x38..x + 0x3C].copy_from_slice(&(longest as u32).to_le_bytes());
            // up to 0.18.0 vicerpf put it here, where the game's own clips have 0
            self.v[x + 0x34..x + 0x38].fill(0);
        }
        if let Some((s, w)) = seconds {
            for &(e, x) in &w.entries {
                let end = f32_at(&self.v, x + 0x18)?;
                self.v[e + 0x2C..e + 0x30].copy_from_slice(&end.to_le_bytes());
                self.v[e + 0x30..e + 0x34].copy_from_slice(&(end / s).to_le_bytes());
                // the map of a part that ends after the clip: (the clip's second, the second that the rate above then takes)
                let due = Due::new(u16_at(&self.v, x + 0x14)? as usize, end, s);
                self.v[e + 0x10..e + 0x1C].fill(0);
                if due.whole > 0.0 {
                    let own = due.whole / due.fps;
                    let points = [(0.0, 0.0), (own, own * s as f64 / end as f64), (s as f64, s as f64)];
                    let at = self.append(&points.iter().flat_map(|p| [p.0 as f32, p.1 as f32, 0.0, 0.0]).flat_map(f32::to_le_bytes).collect::<Vec<_>>());
                    self.v[e + 0x10..e + 0x18].copy_from_slice(&(BASE + at as u64).to_le_bytes());
                    self.v[e + 0x18..e + 0x1C].copy_from_slice(&[3, 0, 3, 0]);
                }
            }
            for at in [w.clip + 0x78, w.list + 0x10] {
                self.v[at..at + 4].copy_from_slice(&s.to_le_bytes());
            }
        }
        Ok(())
    }

    /// The file's bytes.
    pub fn done(mut self) -> Vec<u8> {
        // the page map has a slot for each memory block of the original (docs/FORMAT.md, Resources): a virtual block
        // that would take one more is padded to a whole 64 KiB, which is one. Without it the game stops at an
        // assert when it loads the clip (0x50046500 in a clip grown from 0x20000 to 0x46540, 2026-12-18)
        // it is also when a sequence would lie across two blocks, which the game gives memory apart
        self.v.resize(vicerpf_core::write::grown(self.virt, self.v.len(), &self.put), 0);
        self.v.extend(&self.d[self.virt..]);
        self.v
    }
}

/// Why the game would not read the clip `d` as it is written: a sequence across two of its memory blocks, as
/// vicerpf 0.6.0 to 0.9.9 could leave one it wrote again. None when there is none, or `d` does not read.
pub(crate) fn cut_sequence(d: &[u8], virt: usize) -> Option<String> {
    let v = d.get(..virt)?;
    let hs: Vec<usize> = heads(v).ok()?.into_iter().flat_map(|(_, s)| s).collect();
    let parts = hs.iter().map(|&h| u32_at(v, h + 4).map(|n| (h, 0x20 + n as usize))).collect::<Result<Vec<_>>>().ok()?;
    let (i, cut) = vicerpf_core::write::cut_part(virt, d.len() - virt, parts.iter().copied())?;
    let (at, len) = parts[i];
    Some(format!("a sequence (0x{len:x} bytes at 0x{at:x}) lies across two of the game's memory blocks, which part at 0x{cut:x}. Builds 0.6.0 to 0.9.9 could write this from an edited .glb: make the clip again from it"))
}

/// One sequence's frames of slots.
fn sequence(d: &[u8], h: usize, ntracks: usize) -> Result<Vec<Vec<f32>>> {
    let (foff, nf, flen) = (u32_at(d, h + 12)? as usize, u16_at(d, h + 0x16)? as usize, u16_at(d, h + 0x18)? as usize);
    let data = h + 0x20;
    let f0 = data + foff;
    let fend = f0 + nf * flen;
    let mut lists: Vec<Vec<usize>> = Vec::new();
    let mut o = fend + 22;
    for t in 0..11 {
        let c = u16_at(d, fend + 2 * t)? as usize;
        lists.push((0..c).map(|i| u16_at(d, o + 2 * i).map(|v| v as usize)).collect::<Result<_>>()?);
        o += c.div_ceil(4) * 4 * 2;
    }
    ensure!(lists[6].is_empty(), "clip channel type 6, which the game has no decoder for");
    ensure!(lists[9].is_empty() || u16_at(d, h + 0x14)? & 0x8000 == 0, "clip channel type 9 in its second form, which vicerpf does not decode yet");
    ensure!(lists[9].is_empty() || lists[10].is_empty(), "a clip sequence with channels of type 9 and of type 10, which the game reads from one place");
    let n = 4 * ntracks;
    ensure!(nf * n <= ONE, "clip: a sequence of {nf} frames and {ntracks} tracks");
    let mut s = vec![vec![f32::NAN; n]; nf];
    let set = |s: &mut Vec<Vec<f32>>, slot: usize, f: usize, v: f32| -> Result<()> {
        *s.get_mut(f).and_then(|r| r.get_mut(slot)).context("clip slot out of range")? = v;
        Ok(())
    };
    let mut o = data;
    for &sl in &lists[0] {
        let q = [f32_at(d, o)?, f32_at(d, o + 4)?, f32_at(d, o + 8)?];
        let w = (1.0 - q.iter().map(|c| c * c).sum::<f32>()).max(0.0).sqrt();
        for f in 0..nf {
            for (c, v) in q.iter().chain([&w]).enumerate() {
                set(&mut s, sl + c, f, *v)?;
            }
        }
        o += 12;
    }
    for &sl in &lists[1] {
        for c in 0..3 {
            let v = f32_at(d, o + 4 * c)?;
            for f in 0..nf {
                set(&mut s, sl + c, f, v)?;
            }
        }
        o += 12;
    }
    for &sl in &lists[2] {
        let v = f32_at(d, o)?;
        for f in 0..nf {
            set(&mut s, sl, f, v)?;
        }
        o += 4;
    }
    let mut quant = Vec::new();
    for &sl in &lists[4] {
        quant.push((sl, u32_at(d, o)?, f32_at(d, o + 4)?, f32_at(d, o + 8)?));
        o += 12;
    }
    let mut indirect = Vec::new();
    for &sl in &lists[5] {
        let (ib, vb, n, sc, of) = (u32_at(d, o)?, u32_at(d, o + 4)?, u32_at(d, o + 8)? as usize, f32_at(d, o + 12)?, f32_at(d, o + 16)?);
        ensure!(vb > 0 && vb <= 32 && ib <= 32, "clip: indirect channel of {vb}-bit values");
        let pal = o + 20;
        ensure!(n <= d.len().saturating_sub(pal) / 4, "clip: an indirect channel of {n} words");
        let w = |i: usize| u32_at(d, pal + 4 * i).unwrap_or(0);
        let values: Vec<f32> = (0..n * 32 / vb as usize).map(|k| bits(&w, k * vb as usize, vb) as f32 * sc + of).collect();
        indirect.push((sl, ib, values));
        o += 20 + 4 * n;
    }
    let mut linear = Vec::new();
    for (&sl, lanes) in lists[9].iter().map(|s| (s, 4)).chain(lists[10].iter().map(|s| (s, 8))) {
        let n = u32_at(d, o)? as usize;
        ensure!(n <= d.len() / 4, "clip: a linear float channel of {n} words");
        let words = (0..n).map(|i| u32_at(d, o + 4 * i)).collect::<Result<Vec<_>>>()?;
        linear.push((sl, words, lanes));
        o += 4 * n;
    }
    ensure!(o == f0, "clip: the channel data ends at 0x{o:x}, the frames start at 0x{f0:x}");
    for f in 0..nf {
        let base = f0 + f * flen;
        let w = |i: usize| u32_at(d, base + 4 * i).unwrap_or(0);
        let mut p = 0;
        for &sl in &lists[3] {
            set(&mut s, sl, f, f32::from_bits(bits(&w, p, 32) as u32))?;
            p += 32;
        }
        for &(sl, b, sc, of) in &quant {
            set(&mut s, sl, f, bits(&w, p, b) as f32 * sc + of)?;
            p += b as usize;
        }
        for (sl, ib, values) in &indirect {
            let i = bits(&w, p, *ib) as usize;
            set(&mut s, *sl, f, *values.get(i).context("clip: palette index out of range")?)?;
            p += *ib as usize;
        }
    }
    for (sl, words, lanes) in &linear {
        for (f, v) in linear_float(words, nf, *lanes)?.into_iter().enumerate() {
            set(&mut s, *sl, f, v)?;
        }
    }
    // 7: three stored, the fourth (component k of the entry) rebuilt; 8: four stored; both normalized
    for (t, &e) in lists[7].iter().map(|e| (7, e)).chain(lists[8].iter().map(|e| (8, e))) {
        let (tr, k) = (e >> 2, e & 3);
        for row in s.iter_mut() {
            let q = row.get_mut(4 * tr..4 * tr + 4).context("clip quaternion out of range")?;
            if t == 7 {
                let abc = [q[0], q[1], q[2]];
                let r = (1.0 - abc.iter().map(|c| c * c).sum::<f32>()).max(0.0).sqrt();
                let mut it = abc.into_iter();
                for (c, v) in q.iter_mut().enumerate() {
                    *v = if c == k { r } else { it.next().unwrap() };
                }
            }
            let l = q.iter().map(|c| c * c).sum::<f32>().sqrt();
            if l > 0.0 {
                q.iter_mut().for_each(|c| *c /= l);
            }
        }
    }
    Ok(s)
}

/// A linear float channel of 4 lanes (type 9) or 8 (type 10): chunks of 64 frames, each with a lane bit offset and
/// a start value; a field width per `lanes` frames (unary); frame f's field in lane f % `lanes` (word-interleaved);
/// a field is a zigzag second difference, summed twice.
fn linear_float(words: &[u32], nf: usize, lanes: usize) -> Result<Vec<f32>> {
    ensure!(words.len() >= 4, "clip: a linear float channel of {} words", words.len());
    let (b0, b1, rows) = ((words[1] & 255) as u32, ((words[1] >> 8) & 255) as u32, (words[1] >> 16) as usize);
    let (scale, offset) = (f32::from_bits(words[2]), f32::from_bits(words[3]));
    let nh = words.len().checked_sub(4 + lanes * rows).context("clip: a linear float channel shorter than its lanes")?;
    let head = |i: usize| words.get(4 + i).copied().unwrap_or(0);
    let lane = |l: usize| move |i: usize| words.get(4 + nh + l + lanes * i).copied().unwrap_or(0);
    let nc = nf.div_ceil(64);
    let mut p = 0;
    let mut offs = Vec::new();
    let mut starts = Vec::new();
    for _ in 0..nc {
        offs.push(bits(&head, p, b0) as usize);
        p += b0 as usize;
    }
    for _ in 0..nc {
        starts.push(bits(&head, p, b1) as i64);
        p += b1 as usize;
    }
    let mut widths = Vec::new();
    for c in 0..nc {
        let n = (nf - 64 * c).min(64) - 1;
        for _ in 0..n.div_ceil(lanes) {
            let mut k = 0;
            while bits(&head, p, 1) == 0 {
                p += 1;
                k += 1;
                ensure!(p < nh * 32, "clip: a linear float header runs out");
            }
            p += 1;
            widths.push(k as u32);
        }
    }
    let mut out = vec![0f32; nf];
    let mut g = 0;
    for c in 0..nc {
        let end = nf.min(64 * c + 64);
        let (mut v, mut vel, mut lp) = (starts[c], 0i64, offs[c]);
        for f in 64 * c..end {
            out[f] = v as f32 * scale + offset;
            let i = f - 64 * c;
            if f == end - 1 {
                break;
            }
            let k = widths[g + i / lanes];
            let n = bits(&lane(i % lanes), lp, k) as i64;
            vel += (n >> 1) ^ -(n & 1);
            v += vel;
            if i % lanes == lanes - 1 {
                lp += k as usize;
            }
        }
        g += (end - 64 * c - 1).div_ceil(lanes);
    }
    Ok(out)
}

/// Which glTF animation each of `anims` goes in, from 0: the first that has no rotation or translation of its bones yet.
/// The parts of one body share the first. A clip whose animations move the same bone needs more, as a glTF animation
/// holds one rotation and one translation for each bone. Fails when one animation has a bone twice.
pub(crate) fn takes(anims: &[Animation]) -> Result<Vec<usize>> {
    let mut used: Vec<std::collections::HashSet<(u32, u32)>> = Vec::new();
    anims.iter().map(|a| {
        let mut mine = std::collections::HashSet::new();
        for &(b, k, _) in a.tracks.iter().filter(|t| [ROTATION, TRANSLATION].contains(&t.1)) {
            ensure!(mine.insert((b, k)), "the clip has two tracks of one bone (0x{b:08x}) and kind in one animation, so a glTF channel cannot say which it sets");
        }
        let i = used.iter().position(|u| u.is_disjoint(&mine)).unwrap_or(used.len());
        if i == used.len() {
            used.push(mine);
        } else {
            used[i].extend(mine);
        }
        Ok(i)
    }).collect()
}

/// The name of glTF animation `i` of the clip `name`. The number comes first, as Blender cuts a long name at its end.
pub(crate) fn take_name(name: &str, i: usize) -> String {
    if i == 0 { name.to_string() } else { format!("{}#{name}", i + 1) }
}

/// Whether `n` is the start of the name `want`, which Blender cuts at 63 bytes.
pub(crate) fn cut_name(n: &str, want: &str) -> bool {
    n.len() >= 60 && want.starts_with(n)
}

/// `glb` (a model with named bone nodes, as `convert` writes it) with `anims` added as a glTF animation named
/// `name`, and more (`2#name`) when they move one bone more than once (`takes`): each bone rotation and
/// translation track of a bone the model has (but the root's and the mover's), the game's axes (z up) turned to
/// glTF's (y up) as `convert` turns the bones, each quaternion kept in the hemisphere of the frame before it.
/// `own` is the seconds of a `.zcd` with one clip (`length`): all its parts then end with it. Returns the new file and how
/// many channels went in.
pub fn add_to_glb(glb: &[u8], anims: &[Animation], name: &str, own: Option<f32>) -> Result<(Vec<u8>, usize)> {
    let (mut j, mut bin) = split_glb(glb)?;
    let nodes: std::collections::HashMap<u32, usize> = j["nodes"].as_array().into_iter().flatten().enumerate().filter_map(|(i, n)| Some((vicerpf_core::hash::joaat(&n["name"].as_str()?.to_ascii_lowercase()), i))).collect();
    let takes = takes(anims)?;
    let mut parts = vec![(Vec::<Value>::new(), Vec::<Value>::new()); takes.iter().max().map_or(0, |m| m + 1)];
    let push = |bin: &mut Vec<u8>, j: &mut Value, data: &[f32], ty: &str, minmax: bool| -> usize {
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let off = bin.len();
        bin.extend(data.iter().flat_map(|v| v.to_le_bytes()));
        let views = j["bufferViews"].as_array_mut().unwrap();
        views.push(json!({ "buffer": 0, "byteOffset": off, "byteLength": data.len() * 4 }));
        let n = match ty { "SCALAR" => 1, "VEC3" => 3, _ => 4 };
        let mut acc = json!({ "bufferView": views.len() - 1, "componentType": 5126, "count": data.len() / n, "type": ty });
        if minmax {
            let (lo, hi) = data.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
            acc["min"] = json!([lo]);
            acc["max"] = json!([hi]);
        }
        let accs = j["accessors"].as_array_mut().unwrap();
        accs.push(acc);
        accs.len() - 1
    };
    for key in ["bufferViews", "accessors"] {
        if !j[key].is_array() {
            j[key] = json!([]);
        }
    }
    for (a, &take) in anims.iter().zip(&takes) {
        let (samplers, channels) = &mut parts[take];
        let due = Due::new(a.frames, a.duration, own.unwrap_or(a.duration));
        let times: Vec<f32> = (0..a.frames).map(|f| due.time(f) as f32).collect();
        let mut input = None;
        for (i, &(bone, kind, fmt)) in a.tracks.iter().enumerate() {
            // the root and the mover carry the clip's facing and root motion, not the body's pose: applied to a
            // model's skeleton they turn it 180 degrees from its parts, so the model animates in place
            if [vicerpf_core::hash::joaat("skel_root"), vicerpf_core::hash::joaat("oh_mover")].contains(&bone) {
                continue;
            }
            let Some(&node) = nodes.get(&bone) else { continue };
            let (path, n) = match (kind, fmt) {
                (ROTATION, 0) => ("rotation", 4),
                (TRANSLATION, 2) => ("translation", 3),
                _ => continue,
            };
            let mut out = Vec::with_capacity(a.frames * n);
            let mut prev: Option<[f32; 4]> = None;
            for row in &a.slots {
                let v = &row[4 * i..4 * i + n];
                if v.iter().any(|x| !x.is_finite()) {
                    break;
                }
                // z up to y up: (x, y, z) -> (x, z, -y), a quaternion's vector part the same
                let mut q = [v[0], v[2], -v[1], if n == 4 { v[3] } else { 0.0 }];
                if n == 4 {
                    if prev.is_some_and(|p| p.iter().zip(&q).map(|(a, b)| a * b).sum::<f32>() < 0.0) {
                        q.iter_mut().for_each(|c| *c = -*c);
                    }
                    prev = Some(q);
                }
                out.extend(&q[..n]);
            }
            if out.len() != a.frames * n {
                continue;
            }
            let inp = *input.get_or_insert_with(|| push(&mut bin, &mut j, &times, "SCALAR", true));
            let outp = push(&mut bin, &mut j, &out, if n == 4 { "VEC4" } else { "VEC3" }, false);
            samplers.push(json!({ "input": inp, "output": outp, "interpolation": "LINEAR" }));
            channels.push(json!({ "sampler": samplers.len() - 1, "target": { "node": node, "path": path } }));
        }
    }
    let n = parts.iter().map(|p| p.1.len()).sum();
    ensure!(n > 0, "none of the clip's tracks is a bone of this model");
    let mut anims_json = j["animations"].as_array().cloned().unwrap_or_default();
    for (i, (samplers, channels)) in parts.into_iter().enumerate().filter(|(_, p)| !p.1.is_empty()) {
        anims_json.push(json!({ "name": take_name(name, i), "samplers": samplers, "channels": channels }));
    }
    j["animations"] = json!(anims_json);
    Ok((whole_glb(j, bin)?, n))
}

/// The JSON and the data of a glTF binary `convert` wrote.
pub(crate) fn split_glb(glb: &[u8]) -> Result<(Value, Vec<u8>)> {
    ensure!(glb.len() >= 20 && &glb[..4] == b"glTF", "not a glTF binary");
    let jl = u32::from_le_bytes(glb[12..16].try_into()?) as usize;
    let j = serde_json::from_slice(glb.get(20..20 + jl).context("a glTF binary cut short")?)?;
    let bin = match glb.get(20 + jl..20 + jl + 8) {
        Some(h) if &h[4..8] == b"BIN\0" => glb.get(28 + jl..28 + jl + u32::from_le_bytes(h[..4].try_into()?) as usize).context("a glTF binary cut short")?.to_vec(),
        _ => Vec::new(),
    };
    Ok((j, bin))
}

/// The glTF binary of `j` and its data.
pub(crate) fn whole_glb(mut j: Value, mut bin: Vec<u8>) -> Result<Vec<u8>> {
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    if j["buffers"].as_array().is_none_or(|b| b.is_empty()) {
        j["buffers"] = json!([{}]);
    }
    j["buffers"][0]["byteLength"] = json!(bin.len());
    let mut js = serde_json::to_vec(&j)?;
    while js.len() % 4 != 0 {
        js.push(b' ');
    }
    let total = 12 + 8 + js.len() + 8 + bin.len();
    ensure!(total <= u32::MAX as usize, "the model is over 4 GiB");
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    out.extend((js.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(&js);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(&bin);
    Ok(out)
}

/// `anims` (a clip's, as `animations` gives them) with the values of the glTF animations of `glb` put in: the ones
/// `add_to_glb` names, or the file's only one when the clip needs one. Each channel of a bone node sets that bone's rotation or translation
/// track, sampled at the track's frames (linear, a quaternion normalized), turned back from glTF's axes (y up)
/// to the game's (z up). Tracks with no channel keep their values. Returns how many tracks were set, and the names of the
/// animations `glb` does not have (their parts keep their values too).
///
/// The third is the glTF's length in seconds when it is another than the clip's: `anims` then have it, each at its own rate,
/// if `own` has the clip's seconds (`length`), and `replace` wants it. With no `own` they keep their frames, and keys after
/// the end are left out. A glTF in which nothing moves is a pose to hold and has no length. The fourth is what else there is
/// to say about its seconds.
pub fn from_glb(glb: &[u8], anims: &mut [Animation], name: &str, own: Option<f32>) -> Result<(usize, Vec<String>, Option<f32>, Vec<String>)> {
    ensure!(glb.len() >= 20 && &glb[..4] == b"glTF", "not a glTF binary");
    let jl = u32::from_le_bytes(glb[12..16].try_into()?) as usize;
    let j: Value = serde_json::from_slice(glb.get(20..20 + jl).context("a glTF binary cut short")?)?;
    let bin = match glb.get(20 + jl..20 + jl + 8) {
        Some(h) if &h[4..8] == b"BIN\0" => glb.get(28 + jl..28 + jl + u32::from_le_bytes(h[..4].try_into()?) as usize).context("a glTF binary cut short")?,
        _ => &[][..],
    };
    let all = j["animations"].as_array().cloned().unwrap_or_default();
    let takes = takes(anims)?;
    let count = takes.iter().max().map_or(0, |m| m + 1);
    let (mut found, mut missing): (Vec<(usize, &Value)>, _) = (Vec::new(), Vec::new());
    for i in 0..count {
        let want = take_name(name, i);
        let by = |f: &dyn Fn(&str) -> bool| all.iter().filter(|a| a["name"].as_str().is_some_and(f)).collect::<Vec<_>>();
        let mut l = by(&|n| n == want);
        if l.is_empty() {
            l = by(&|n| cut_name(n, &want));
        }
        ensure!(l.len() < 2, "the glTF file has {} animations that could be {want}: take the others out, or give the right one its whole name", l.len());
        match l.first() {
            Some(a) => found.push((i, *a)),
            None => missing.push(want),
        }
    }
    if found.is_empty() && all.len() == 1 && count == 1 {
        found.push((0, &all[0]));
        missing.clear();
    }
    if found.is_empty() {
        let more = if count > 1 { format!(", nor 2#{name} and so on up to {count}") } else { String::new() };
        bail!("the glTF file has {} animations and none is named {name}{more}", all.len());
    }
    let floats = |acc: &Value| floats(&j, &bin, acc);
    let nodes = j["nodes"].as_array().cloned().unwrap_or_default();
    let mut set = std::collections::HashSet::new();
    let mut channels = Vec::new();
    for (take, anim, ch) in found.iter().flat_map(|&(i, a)| a["channels"].as_array().into_iter().flatten().map(move |c| (i, a, c))) {
        let Some(node) = ch["target"]["node"].as_u64().and_then(|n| nodes.get(n as usize)) else { continue };
        let Some(bone) = node["name"].as_str().map(|s| vicerpf_core::hash::joaat(&s.to_ascii_lowercase())) else { continue };
        let (kind, n) = match ch["target"]["path"].as_str() {
            Some("rotation") => (ROTATION, 4),
            Some("translation") => (TRANSLATION, 3),
            _ => continue,
        };
        let s = &anim["samplers"][ch["sampler"].as_u64().context("a channel without a sampler")? as usize];
        let between = s["interpolation"].as_str().unwrap_or("LINEAR");
        ensure!(between != "CUBICSPLINE", "a cubic spline animation channel: bake it to linear keys first");
        let (times, values) = (floats(&s["input"])?, floats(&s["output"])?);
        ensure!(!times.is_empty() && values.len() == times.len() * n, "an animation channel whose keys and values do not match");
        for (at, (a, _)) in anims.iter().zip(&takes).enumerate().filter(|(_, (_, t))| **t == take) {
            let Some(i) = a.tracks.iter().position(|&(b, k, fmt)| b == bone && k == kind && fmt == if n == 4 { 0 } else { 2 }) else { continue };
            ensure!(set.insert((at, i)), "the glTF animation {} sets the {} of {} twice. vicerpf 0.12.0 wrote some clips like that: convert the clip again and edit that file", anim["name"], ch["target"]["path"].as_str().unwrap_or("?"), node["name"]);
            channels.push((at, i, n, between == "STEP", times.clone(), values.clone()));
        }
    }
    ensure!(!set.is_empty(), "no channel of the glTF animation is a bone rotation or translation track of this clip");
    let still = |n: usize, values: &[f32]| values.chunks_exact(n).all(|v| v.iter().zip(values).all(|(a, b)| (a - b).abs() <= 1e-6));
    let moves = channels.iter().any(|c| !still(c.2, &c.5));
    let end = channels.iter().filter_map(|c| c.4.last().copied()).fold(0.0, f32::max);
    // what `add_to_glb` wrote as the end: a part can end up to one of its frames after the clip
    let was = channels.iter().map(|c| anims[c.0].duration).fold(0.0, f32::max);
    let clip = own.unwrap_or(was);
    let mut notes = Vec::new();
    let mut other = (moves && (end < clip.min(was) - SAME_LENGTH || end > clip.max(was) + SAME_LENGTH)).then_some(end);
    if other.is_none() && end > clip + SAME_LENGTH {
        // up to 0.18.0 `add_to_glb` wrote the parts that end after the clip with their own end, which says no new length.
        // It is one when a part moves on after both ends. When one only waits there, Blender may have made the keys
        let after = |c: &(usize, usize, usize, bool, Vec<f32>, Vec<f32>)| c.4.partition_point(|&t| t <= clip.max(anims[c.0].duration) + SAME_LENGTH).max(1);
        if channels.iter().any(|c| (after(c)..c.4.len()).any(|k| (0..c.2).any(|v| (c.5[k * c.2 + v] - c.5[(k - 1) * c.2 + v]).abs() > 1e-4))) {
            other = Some(end);
        } else if channels.iter().any(|c| after(c) < c.4.len()) {
            notes.push(format!("the glTF animation ends at {end:.2} s. The clip keeps its {clip:.2} s, as nothing new moves after that. For a longer clip, let a bone move up to the end"));
        }
    }
    if let Some(s) = other.filter(|&s| s <= SAME_LENGTH) {
        notes.push(format!("the glTF animation is only {s:.3} seconds long, too short for a clip. The clip keeps its {clip:.2} s and holds the last pose"));
        other = None;
    }
    // with more than one glTF animation, one that ends before the parts it goes in
    for i in found.iter().map(|f| f.0).filter(|_| found.len() > 1) {
        let mine: Vec<_> = channels.iter().filter(|c| takes[c.0] == i).collect();
        let end = mine.iter().filter_map(|c| c.4.last().copied()).fold(0.0, f32::max);
        let parts = match own {
            Some(s) => other.unwrap_or(s),
            None => mine.iter().map(|c| anims[c.0].duration).fold(0.0, f32::max),
        };
        if end < parts - SAME_LENGTH && !mine.iter().all(|c| still(c.2, &c.5)) {
            notes.push(format!("its animation {} ends at {end:.2} s, and the clip goes on to {parts:.2} s. Its bones wait in their last pose", take_name(name, i)));
        }
    }
    if let (Some(s), Some(_)) = (other, own) {
        let mut size = 0;
        for a in anims.iter_mut() {
            stretch(a, clip, s)?;
            add(&mut size, a)?;
        }
    }
    for (at, i, n, step, times, values) in &channels {
        let (a, n) = (&mut anims[*at], *n);
        // the seconds of the glTF this part goes over: up to 0.18.0 `add_to_glb` gave its last frame its own second, not the clip's
        let last = times.last().copied().unwrap_or(0.0);
        let seconds = match own {
            Some(s) if other.is_some() || (last - s).abs() < (last - a.duration).abs() => other.unwrap_or(s),
            _ => a.duration,
        };
        let due = Due::new(a.frames, a.duration, seconds);
        for f in 0..a.frames {
            let t = due.time(f) as f32;
            let k = times.partition_point(|&x| x <= t + 1e-5).clamp(1, times.len()) - 1;
            let k1 = (k + 1).min(times.len() - 1);
            let u = if !step && k1 > k && times[k1] > times[k] { ((t - times[k]) / (times[k1] - times[k])).clamp(0.0, 1.0) } else { 0.0 };
            let (p, q) = (&values[k * n..k * n + n], &values[k1 * n..k1 * n + n]);
            // the shorter way between two quaternions
            let flip = if n == 4 && p.iter().zip(q).map(|(a, b)| a * b).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
            let mut v = [0f32; 4];
            for c in 0..n {
                v[c] = p[c] * (1.0 - u) + flip * q[c] * u;
            }
            if n == 4 {
                let l = v.iter().map(|c| c * c).sum::<f32>().sqrt();
                ensure!(l > 0.0, "a zero rotation in the glTF animation");
                v.iter_mut().for_each(|c| *c /= l);
            }
            // y up to z up: (x, y, z) -> (x, -z, y), the inverse of add_to_glb's turn
            let mut g = [v[0], -v[2], v[1], v[3]];
            // q and -q are one rotation: keep the sign the clip had, so an unedited frame reads back as it was
            let old = &a.slots[f][4 * i..4 * i + n];
            if n == 4 && old.iter().zip(&g).map(|(a, b)| a * b).sum::<f32>() < 0.0 {
                g.iter_mut().for_each(|c| *c = -*c);
            }
            a.slots[f][4 * i..4 * i + n].copy_from_slice(&g[..n]);
        }
    }
    Ok((set.len(), missing, other, notes))
}

/// What the header words of each sequence of `d` say beside its lists: whether the u16 at +0x1A is the words of its
/// type 5 data, and which of types 9 and 10 it has with what u16 at +0x14.
#[cfg(test)]
pub(crate) fn header_words(d: &[u8]) -> Result<Vec<(bool, String)>> {
    heads(d)?.into_iter().flat_map(|(_, s)| s).map(|h| {
        let (foff, nf, flen) = (u32_at(d, h + 12)? as usize, u16_at(d, h + 0x16)? as usize, u16_at(d, h + 0x18)? as usize);
        let c = (0..11).map(|t| u16_at(d, h + 0x20 + foff + nf * flen + 2 * t).map(usize::from)).collect::<Result<Vec<_>>>()?;
        let mut o = h + 0x20 + 12 * c[0] + 12 * c[1] + 4 * c[2] + 12 * c[4];
        let mut words = 0;
        for _ in 0..c[5] {
            let n = u32_at(d, o + 8)? as usize;
            words += 5 + n;
            o += 20 + 4 * n;
        }
        let b = u16_at(d, h + 0x14)?;
        Ok((words == u16_at(d, h + 0x1A)? as usize, format!("type 9 {}, type 10 {}, +0x14 {b:04X}", c[9] > 0, c[10] > 0)))
    }).collect()
}

/// The values of the accessor `acc` of the glTF file `j`, whose data is `bin`.
pub(crate) fn floats(j: &Value, bin: &[u8], acc: &Value) -> Result<Vec<f32>> {
    let a = &j["accessors"][acc.as_u64().context("an accessor index")? as usize];
    ensure!(a["componentType"] == 5126 && a["sparse"].is_null(), "an animation accessor that is not plain floats");
    let n = a["count"].as_u64().context("an accessor count")? as usize * match a["type"].as_str() { Some("SCALAR") => 1, Some("VEC3") => 3, Some("VEC4") => 4, t => bail!("an animation accessor of type {t:?}") };
    let bv = &j["bufferViews"][a["bufferView"].as_u64().context("an accessor without data")? as usize];
    ensure!(bv["byteStride"].is_null() || bv["byteStride"] == 4 * (n / a["count"].as_u64().unwrap() as usize), "a strided animation accessor");
    let off = bv["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
    let b = bin.get(off..off + 4 * n).context("an animation accessor past the end of the data")?;
    Ok(b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect())
}

/// `<file>.zcd/<clip>` in two, or `<file>.zcd` with no clip. In a `mega_` file the clip can have its dictionary before it.
fn one_of<'a>(entry: &'a str, ext: &str) -> (&'a str, Option<&'a str>) {
    let low = entry.to_ascii_lowercase();
    match ["/", "\\"].iter().filter_map(|s| low.find(&format!("{ext}{s}"))).min().map(|i| i + ext.len()) {
        Some(i) if i + 1 < entry.len() => (&entry[..i], Some(&entry[i + 1..])),
        _ => (entry.trim_end_matches(['/', '\\']), None),
    }
}

/// `convert --clip`: the clip `entry` added to each `.glb` the run wrote (`Ctx::models`). Of a `.zcd` with several clips that is
/// all of their animations as they are, or with `/<clip>` after it what that one plays.
pub fn add_to_written(ctx: &crate::Ctx, entry: &str) -> Result<()> {
    let pf = ctx.exe.platform;
    let (file, one) = one_of(entry, &pf.ext("cd"));
    let (a, e) = ctx.open(file)?;
    let e = e.with_context(|| format!("{file} is an archive, not a clip"))?;
    let d = a.read(&ctx.exe, &e)?;
    let block = d.get(..e.virt as usize).unwrap_or(&d);
    let (anims, name, own) = match one {
        Some(clip) => {
            let (anims, name, seconds) = crate::newclip::shown(block, clip).with_context(|| file.to_string())?;
            (anims, name, Some(seconds))
        }
        None => {
            let name = file.rsplit(['/', '\\']).next().unwrap_or(file).trim_end_matches(&pf.ext("cd")).trim_end_matches(&pf.ext("ad")).to_string();
            (animations(&d)?, name, length(block).ok().and_then(|l| l.ok()))
        }
    };
    ensure!(!anims.is_empty(), "{file} holds no animation vicerpf reads");
    if one.is_none() && file.to_ascii_lowercase().ends_with(&pf.ext("cd")) {
        if let Some(names) = crate::newclip::clips(block).ok().filter(|c| c.len() > 1).map(|c| crate::newclip::names(&c)) {
            println!("note: {file} holds {} clips, and most play a piece of these animations: {}. For one of them, put its name after the file: --clip <file>/{}", names.len(), listed(&names), names[0]);
        }
    }
    let models = std::mem::take(&mut *ctx.models.lock().unwrap());
    ensure!(!models.is_empty(), "no model was written to add {name} to (one that is there is written again with --overwrite)");
    for p in models {
        let (glb, channels) = add_to_glb(&std::fs::read(&p)?, &anims, &name, own).with_context(|| p.display().to_string())?;
        crate::put_new(&p, &glb, true)?;
        println!("{}: animation {name}, {channels} channels ({} parts, {:.2} s)", p.display(), anims.len(), own.unwrap_or_else(|| anims.iter().map(|a| a.duration).fold(0.0, f32::max)));
    }
    Ok(())
}

/// The names, the first 12 of them when there are more.
pub(crate) fn listed(names: &[String]) -> String {
    let more = names.len().saturating_sub(12);
    names[..names.len() - more].join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `--clip <file>/<clip>`: the file and the clip, on both kinds of slash.
    #[test]
    fn a_clip_after_its_file() {
        let one = |s: &'static str| one_of(s, ".zcd");
        assert_eq!(one("anim.rpf/a/walks.zcd"), ("anim.rpf/a/walks.zcd", None));
        assert_eq!(one("anim.rpf/a/walks.zcd/"), ("anim.rpf/a/walks.zcd", None));
        assert_eq!(one("anim.rpf/a/walks.zcd/turn_l1"), ("anim.rpf/a/walks.zcd", Some("turn_l1")));
        assert_eq!(one("D:\\g\\anim.rpf\\Mega.ZCD\\a@b/turn_l1"), ("D:\\g\\anim.rpf\\Mega.ZCD", Some("a@b/turn_l1")));
        assert_eq!(one("anim.rpf/a/cut.zad"), ("anim.rpf/a/cut.zad", None));
        let names: Vec<_> = (0..14).map(|i| format!("c{i}")).collect();
        assert_eq!(listed(&names[..2]), "c0, c1");
        assert!(listed(&names).ends_with("c11 and 2 more"));
    }

    /// With VICERPF_GAME_DIR: a female walk clip decodes into its three parts (body 30 fps, neck, head and toes
    /// 15 fps, fingers 10 fps), every frame of every rotation a unit quaternion and no slot of a track left unset.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn a_walk_clip_decodes_into_its_parts() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (a, e) = ctx.open(&format!("{}/anim.rpf/anim/ingame/gameplay/locomotion/clip_female_generic.rpf/gameplay@locomotion@female_generic@normal@standing@high_heel@var_01@walk@stance_neutral.zcd", dir.display())).unwrap();
        let anims = animations(&a.read(&ctx.exe, &e.unwrap()).unwrap()).unwrap();
        let shape: Vec<(usize, usize)> = anims.iter().map(|a| (a.tracks.len(), a.frames)).collect();
        assert_eq!(shape, [(142, 565), (6, 285), (38, 195)]);
        let fps: Vec<f32> = anims.iter().map(|a| ((a.frames - 1) as f32 / a.duration).round()).collect();
        assert_eq!(fps, [30.0, 15.0, 10.0]);
        let mut quats = 0;
        for a in &anims {
            for (i, &(_, kind, fmt)) in a.tracks.iter().enumerate() {
                let n = match fmt { 0 => 4, 2 => 3, _ => 1 };
                for row in &a.slots {
                    assert!(row[4 * i..4 * i + n].iter().all(|v| v.is_finite()), "track {i} has an unset slot");
                    if kind == ROTATION && fmt == 0 {
                        let l: f32 = row[4 * i..4 * i + 4].iter().map(|v| v * v).sum::<f32>().sqrt();
                        assert!((l - 1.0).abs() < 0.01, "track {i}: a quaternion of length {l}");
                        quats += 1;
                    }
                }
            }
        }
        println!("{shape:?}, {quats} rotations, all unit length");
    }

    /// A sequence written from frames of a turning, a still and a moving track decodes back to them: the still
    /// rotation exactly (static), the changing values within 16-bit steps, every rotation unit length.
    #[test]
    fn a_written_sequence_decodes_to_its_frames() {
        let tracks = [(1, ROTATION, 0), (2, ROTATION, 0), (3, TRANSLATION, 2), (4, 0x2DEE_FADD, 4)];
        let rows: Vec<Vec<f32>> = (0..40)
            .map(|f| {
                let a = f as f32 * 0.05;
                let s = 0.6f32.sin();
                vec![(a / 2.0).sin(), 0.0, 0.0, (a / 2.0).cos(), 0.0, s, 0.0, 0.6f32.cos(), 0.1 * f as f32, 2.0, -1.0, f32::NAN, (f % 7) as f32, f32::NAN, f32::NAN, f32::NAN]
            })
            .collect();
        let mut hdr = vec![0u8; 0x20];
        hdr[0x1E] = 11;
        hdr[0x1A] = 9;
        let s = write_sequence(&hdr, &tracks, &rows).unwrap();
        assert_eq!(u32_at(&s, 4).unwrap() as usize + 0x20, s.len());
        assert_eq!(lists_end(&s, 0).unwrap(), u32_at(&s, 4).unwrap() as usize);
        assert_eq!(u16_at(&s, 0x1A).unwrap(), 0, "no type 5 words are written");
        let back = sequence(&s, 0, tracks.len()).unwrap();
        assert_eq!(back.len(), rows.len());
        for (f, (a, b)) in rows.iter().zip(&back).enumerate() {
            for (k, (x, y)) in a.iter().zip(b).enumerate() {
                if x.is_finite() {
                    assert!((x - y).abs() < 2e-4, "frame {f} slot {k}: {x} wrote, {y} read");
                }
            }
            assert!(b[4..8].iter().zip(&a[4..8]).all(|(x, y)| (x - y).abs() < 1e-6), "the still rotation is kept");
        }
    }

    /// The rotation of `track` halfway between the frames `f` and `f + 1` as the game makes it: each stored value blended by
    /// itself, then the one left out rebuilt (type 7) or all four made unit length (type 8). With the type and component.
    fn halfway(s: &[u8], tracks: usize, track: usize, f: usize) -> ([f32; 4], (usize, usize)) {
        let rows = sequence(s, 0, tracks).unwrap();
        let mut q = [0, 1, 2, 3].map(|c| (rows[f][4 * track + c] + rows[f + 1][4 * track + c]) / 2.0);
        let (t, e) = *left_out(s, 0).iter().find(|e| e.1 / 4 == track).expect("a channel of type 7 or 8");
        if t == 7 {
            q[e % 4] = 0.0;
            q[e % 4] = (1.0 - q.iter().map(|c| c * c).sum::<f32>()).max(0.0).sqrt();
        }
        let l = q.iter().map(|c| c * c).sum::<f32>().sqrt();
        (q.map(|c| c / l), (t, e % 4))
    }

    /// The entries of the lists 7 and 8 of the sequence at `h`, each with its type.
    fn left_out(d: &[u8], h: usize) -> Vec<(usize, usize)> {
        let mut o = h + 0x20 + u32_at(d, h + 12).unwrap() as usize + u16_at(d, h + 0x16).unwrap() as usize * u16_at(d, h + 0x18).unwrap() as usize;
        let counts: Vec<usize> = (0..11).map(|t| u16_at(d, o + 2 * t).unwrap() as usize).collect();
        o += 22 + counts[..7].iter().map(|n| 2 * n.div_ceil(4) * 4).sum::<usize>();
        let mut out = Vec::new();
        for t in [7, 8] {
            out.extend((0..counts[t]).map(|k| (t, u16_at(d, o + 2 * k).unwrap() as usize)));
            o += 2 * counts[t].div_ceil(4) * 4;
        }
        out
    }

    /// A rotation that goes past half a turn stays the same rotation in and between the frames, whichever value is left out
    /// and whatever signs the frames came with. The root motion's index has the channels of each kind.
    #[test]
    fn a_rotation_past_half_a_turn_does_not_jump() {
        let tracks = [(0, MOVER[1], 0)];
        let mut hdr = vec![0u8; 0x20];
        hdr[0x1E] = 11;
        hdr[0x1F] = 1;
        let norm = |v: [f32; 3]| v.map(|c| c / v.iter().map(|c| c * c).sum::<f32>().sqrt());
        // (axis, first and last half angle in degrees, the type and component wanted, channels in the index)
        for (axis, from, to, kind) in [
            ([0.0, 0.0, 1.0], 0.0, 40.0, (7, 3)),
            ([0.0, 0.0, 1.0], 80.0, 110.0, (7, 2)),
            ([0.0, -1.0, 0.1], 60.0, 130.0, (7, 1)),
            ([1.0, 0.2, 0.0], 230.0, 300.0, (7, 0)),
            ([0.0, 0.0, 1.0], 0.0, 360.0, (8, 0)),
            ([0.3, -0.2, 1.0], 50.0, 200.0, (8, 0)),
        ] {
            let axis = norm(axis);
            let at = |f: f32| {
                let a = (from + (to - from) * f / 39.0).to_radians();
                [axis[0] * a.sin(), axis[1] * a.sin(), axis[2] * a.sin(), a.cos()]
            };
            let near = |q: &[f32], want: [f32; 4], what: &str| {
                let dot: f32 = q.iter().zip(want).map(|(a, b)| a * b).sum();
                assert!(dot.abs() > 1.0 - 2e-6, "{axis:?} {from} to {to}, {what}: {q:?} for {want:?}");
            };
            // the signs as they come, w never below 0 (as vicerpf wrote them up to 0.18.0), and every other frame turned
            for signs in 0..3 {
                let rows: Vec<Vec<f32>> = (0..40).map(|f| {
                    let q = at(f as f32);
                    let turn = match signs { 0 => false, 1 => q[3] < 0.0, _ => f % 2 == 1 };
                    q.map(|c| if turn { -c } else { c }).to_vec()
                }).collect();
                let s = write_sequence(&hdr, &tracks, &rows).unwrap();
                let back = sequence(&s, 0, 1).unwrap();
                for f in 0..40 {
                    near(&back[f], at(f as f32), &format!("frame {f}"));
                    if f < 39 {
                        let (q, k) = halfway(&s, 1, 0, f);
                        assert_eq!(k, kind, "{axis:?} {from} to {to}");
                        near(&q, at(f as f32 + 0.5), &format!("between {f} and {}", f + 1));
                    }
                }
                // four values and the row of type 8, or three and the row of type 7
                assert_eq!(s[0x1F], if kind.0 == 8 { 5 } else { 4 });
                let e = s.len() - 6;
                assert_eq!((s[e] as usize, s[e + 1] as usize), kind);
                assert_eq!((4 * u16_at(&s, e + 2).unwrap() as u32, u16_at(&s, e + 4).unwrap()), (u32_at(&s, 12).unwrap(), u16_at(&s, 0x1C).unwrap()));
                index_is_right(&s, 0, &tracks);
            }
        }
        // one that stands still past half a turn is static, whatever signs its frames came with
        let rows: Vec<Vec<f32>> = (0..4).map(|f| if f % 2 == 1 { vec![0.0, 0.0, -0.8, 0.6] } else { vec![0.0, 0.0, 0.8, -0.6] }).collect();
        let s = write_sequence(&hdr, &tracks, &rows).unwrap();
        assert_eq!((s[0x1F], s[s.len() - 6]), (1, 0));
        near_all(&sequence(&s, 0, 1).unwrap(), [0.0, 0.0, -0.8, 0.6]);
    }

    fn near_all(rows: &[Vec<f32>], want: [f32; 4]) {
        rows.iter().for_each(|r| assert!(r.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{r:?} for {want:?}"));
    }

    /// The frames in the clip's sequences where a rotation is the one before with the other sign, or near it.
    fn sign_changes(d: &[u8]) -> usize {
        let mut n = 0;
        for ((_, seqs), a) in heads(d).unwrap().into_iter().zip(animations(d).unwrap()) {
            for h in seqs {
                let rows = sequence(d, h, a.tracks.len()).unwrap();
                for i in (0..a.tracks.len()).filter(|&i| a.tracks[i].2 == 0) {
                    let dot = |w: &[Vec<f32>]| (0..4).map(|c| w[0][4 * i + c] * w[1][4 * i + c]).sum::<f32>();
                    n += rows.windows(2).filter(|w| dot(w) < -0.5).count();
                }
            }
        }
        n
    }

    /// The root motion of the sequence at `h`, read only through its index: (slot, value in frame `f`). The channels of
    /// types 7 and 8 hold no value and have to say where the data and a frame's bits end.
    fn by_index(d: &[u8], h: usize, tracks: &[(u32, u32, u32)], f: usize) -> Vec<(usize, f32)> {
        let (at16, at32) = (|o| u16_at(d, o).unwrap() as usize, |o| u32_at(d, o).unwrap());
        let (data, flen, end) = (h + 0x20, at16(h + 0x18), h + 0x20 + lists_end(d, h).unwrap());
        let frame = data + at32(h + 12) as usize + f * flen;
        let field = |p: usize, n: u32| bits(&|i| at32(frame + 4 * i), p, n);
        let counts = [(d[h + 0x1F] >> 4) as usize, (d[h + 0x1F] & 15) as usize];
        assert_eq!(at32(h + 4) as usize + 0x20, end + 6 * (counts[0] + counts[1]) - h, "the length has the index in it");
        let (mut out, mut last) = (Vec::new(), (0, 0));
        for k in 0..counts[0] + counts[1] {
            let e = end + 6 * k;
            let track = tracks.iter().position(|t| t.1 == MOVER[(k >= counts[0]) as usize]).unwrap();
            let (slot, word, bit) = (4 * track + d[e + 1] as usize, at16(e + 2), at16(e + 4));
            let o = data + 4 * word;
            let num = |o| f32_at(d, o).unwrap();
            match d[e] {
                0 | 1 => (0..3).for_each(|c| out.push((slot + c, num(o + 4 * c)))),
                2 => out.push((slot, num(o))),
                4 => {
                    out.push((slot, field(bit, at32(o)) as f32 * num(o + 4) + num(o + 8)));
                    last = last.max((word + 3, bit + at32(o) as usize));
                }
                5 => {
                    let i = field(bit, at32(o)) as usize;
                    let n = at32(o + 4);
                    out.push((slot, bits(&|w| at32(o + 20 + 4 * w), i * n as usize, n) as f32 * num(o + 12) + num(o + 16)));
                    last = last.max((word + 5 + at32(o + 8) as usize, bit + at32(o) as usize));
                }
                t => {
                    assert!((t == 7 || t == 8) && (word, bit) >= last, "type {t} at word {word}, bit {bit}");
                    // the three values of type 7 are those of the other components, in order
                    out.iter_mut().filter(|(s, _)| t == 7 && s / 4 == track && *s >= slot).for_each(|(s, _)| *s += 1);
                }
            }
        }
        out
    }

    /// The root motion read through a sequence's index is what the decoder gives, in the first, a middle and the last
    /// frame. Types 7 and 8 rebuild or normalize a rotation, so those values may differ by the 16-bit steps.
    fn index_is_right(d: &[u8], h: usize, tracks: &[(u32, u32, u32)]) {
        let rows = sequence(d, h, tracks.len()).unwrap();
        for f in [0, rows.len() / 2, rows.len() - 1] {
            for (slot, v) in by_index(d, h, tracks, f) {
                assert!((v - rows[f][slot]).abs() < 1e-3, "frame {f} slot {slot}: {v} by the index, {} decoded", rows[f][slot]);
            }
        }
    }

    /// Tracks and frames of a ped that turns and walks along y while a bone turns too: the mover's x and z stand still,
    /// its rotation turns about z, and `turn` is how far the bone goes. With `still` the ped stays where it is. Another
    /// bone's place stands still, so there are three static floats in one before the mover's. The mover's two kinds are
    /// written out, so that `MOVER` in the wrong order is seen.
    fn walk(turn: f32, still: bool) -> (Vec<(u32, u32, u32)>, Vec<Vec<f32>>) {
        let tracks = vec![(9, ROTATION, 0), (10, TRANSLATION, 2), (0, 0x7E58_C0A0, 2), (0, 0x103C_A38A, 0), (8, TRANSLATION, 2)];
        let rows = (0..40).map(|f| {
            let (a, w, y) = (turn * f as f32, if still { 0.2 } else { 0.01 * f as f32 }, if still { 0.5 } else { 0.03 * f as f32 });
            vec![a.sin(), 0.0, 0.0, a.cos(), 3.0, 4.0, 5.0, f32::NAN, 0.25, y, -0.5, f32::NAN, 0.0, 0.0, w.sin(), w.cos(), 1.0, 2.0, 0.1 * f as f32, f32::NAN]
        }).collect();
        (tracks, rows)
    }

    /// The index after a sequence's lists says where the root motion's channels are in the sequence as it is written.
    #[test]
    fn a_written_sequence_has_an_index_of_its_root_motion() {
        let mut hdr = vec![0u8; 0x20];
        hdr[0x1E] = 11;
        hdr[0x1F] = 0x35;
        // (the bone, the ped) moving or not: the channels before the mover's change with the bone
        for (turn, still, counts) in [(0.02, false, 0x34), (0.0, false, 0x34), (0.02, true, 0x11), (0.0, true, 0x11)] {
            let (tracks, rows) = walk(turn, still);
            let s = write_sequence(&hdr, &tracks, &rows).unwrap();
            assert_eq!(s[0x1F], counts, "turn {turn}, still {still}");
            assert_eq!(by_index(&s, 0, &tracks, 0).len(), 6, "every value but the rotation's w");
            index_is_right(&s, 0, &tracks);
            if !still {
                let e = s.len() - 6;
                assert_eq!((s[e], s[e + 1]), (7, 3), "the rebuilt w is last");
                assert_eq!((4 * u16_at(&s, e + 2).unwrap() as u32, u16_at(&s, e + 4).unwrap()), (u32_at(&s, 12).unwrap(), u16_at(&s, 0x1C).unwrap()));
            }
        }
        // a sequence that had none gets none
        hdr[0x1F] = 0;
        let (tracks, rows) = walk(0.02, false);
        let s = write_sequence(&hdr, &tracks, &rows).unwrap();
        assert_eq!((s[0x1F], s.len()), (0, 0x20 + lists_end(&s, 0).unwrap()));
        // and one that says it has root motion needs the tracks
        hdr[0x1F] = 0x11;
        let e = write_sequence(&hdr, &[(9, ROTATION, 0)], &rows).unwrap_err().to_string();
        assert!(e.contains("no track of it"), "{e}");
        // only a track that it counts is asked for, and two of one kind can't both be found
        let one = [tracks[0], tracks[2]];
        hdr[0x1F] = 0x10;
        let s = write_sequence(&hdr, &one, &rows).unwrap();
        assert_eq!((s[0x1F], by_index(&s, 0, &one, 0).len()), (0x10, 3));
        hdr[0x1F] = 0x01;
        let e = write_sequence(&hdr, &one, &rows).unwrap_err().to_string();
        assert!(e.contains("no track of it"), "{e}");
        hdr[0x1F] = 0x11;
        let full: Vec<Vec<f32>> = rows.iter().map(|r| r.iter().map(|v| if v.is_nan() { 0.0 } else { *v }).collect()).collect();
        for twice in [2, 3] {
            let e = write_sequence(&hdr, &[&tracks[..4], &tracks[twice..=twice]].concat(), &full).unwrap_err().to_string();
            assert!(e.contains("two tracks of it"), "{e}");
        }
    }

    /// An edited clip has its longest sequence's size at +0x38 and 0 at +0x34, as the game's own have, and the root motion
    /// of the new sequence is found through its index. An unedited one gives its own bytes.
    #[test]
    fn an_edited_clip_has_the_size_and_the_root_motion_in_place() {
        let mut hdr = vec![0u8; 0x20];
        hdr[0x1E] = 11;
        hdr[0x1F] = 0x11;
        let (tracks, rows) = walk(0.0, true);
        let seq = write_sequence(&hdr, &tracks, &rows).unwrap();
        let mut d = vec![0u8; 0x200];
        let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        put(0x54, &40u16.to_le_bytes());
        put(0x56, &47u16.to_le_bytes());
        put(0x58, &1.3f32.to_le_bytes());
        // as a clip that vicerpf up to 0.18.0 wrote
        put(0x74, &7u32.to_le_bytes());
        put(0x78, &(seq.len() as u32).to_le_bytes());
        put(0x80, &(BASE + 0xC0).to_le_bytes());
        put(0x88, &[1, 0, 1, 0]);
        put(0x90, &(BASE + 0xD0).to_le_bytes());
        put(0x98, &[5, 0, 5, 0]);
        put(0xC0, &(BASE + 0x200).to_le_bytes());
        for (i, t) in tracks.iter().enumerate() {
            put(0xD0 + 12 * i, &[t.0.to_le_bytes(), t.1.to_le_bytes(), t.2.to_le_bytes()].concat());
        }
        d.extend(&seq);
        d.resize(d.len().next_multiple_of(16), 0);
        let mut anims = animations(&d).unwrap();
        assert_eq!(replace(&d, d.len(), &anims, None).unwrap(), d, "unchanged values give the clip's own bytes");
        for (row, new) in anims[0].slots.iter_mut().zip(walk(0.02, false).1) {
            *row = new;
        }
        let out = replace(&d, d.len(), &anims, None).unwrap();
        let h = heads(&out).unwrap()[0].1[0];
        assert!(h >= d.len(), "a new sequence");
        let size = u32_at(&out, h + 4).unwrap() + 0x20;
        assert!(size > seq.len() as u32);
        assert_eq!((u32_at(&out, 0x40 + 0x34).unwrap(), u32_at(&out, 0x40 + 0x38).unwrap()), (0, size));
        index_is_right(&out, h, &tracks);
        // more after the lists than the index: not known, so not written over
        let mut odd = d.clone();
        odd[0x204..0x208].copy_from_slice(&(seq.len() as u32 - 0x20 + 6).to_le_bytes());
        let e = replace(&odd, odd.len(), &anims, None).unwrap_err().to_string();
        assert!(e.contains("after its lists"), "{e}");
    }

    /// A clip exported to glTF (`add_to_glb`, axes turned to y up) reads back (`from_glb`, turned back) to the
    /// values it had, rotation and translation, at each frame.
    #[test]
    fn a_clip_goes_to_gltf_and_back() {
        let (a, b) = (vicerpf_core::hash::joaat("skel_a"), vicerpf_core::hash::joaat("skel_b"));
        let slots: Vec<Vec<f32>> = (0..5).map(|f| {
            let h = f as f32 * 0.1;
            vec![h.sin(), 0.2, 0.0, (1.0 - h.sin().powi(2) - 0.04).sqrt(), 1.0 + f as f32, 2.0, -3.0 * f as f32, f32::NAN]
        }).collect();
        let anim = || Animation { frames: 5, duration: 4.0 / 30.0, tracks: vec![(a, ROTATION, 0), (b, TRANSLATION, 2)], slots: slots.clone() };
        let json = br#"{"asset":{"version":"2.0"},"nodes":[{"name":"skel_a"},{"name":"SKEL_B"}]}"#;
        let mut glb = b"glTF".to_vec();
        glb.extend(2u32.to_le_bytes());
        glb.extend((20 + json.len() as u32).to_le_bytes());
        glb.extend((json.len() as u32).to_le_bytes());
        glb.extend(b"JSON");
        glb.extend(json);
        let plain = glb;
        let (glb, n) = add_to_glb(&plain, &[anim()], "walk", None).unwrap();
        assert_eq!(n, 2);
        let mut back = [anim()];
        back[0].slots.iter_mut().for_each(|r| r[..7].fill(0.5));
        assert_eq!(from_glb(&glb, &mut back, "walk", None).unwrap(), (2, vec![], None, vec![]));
        for (r, s) in back[0].slots.iter().zip(&slots) {
            for k in 0..7 {
                assert!((r[k] - s[k]).abs() < 1e-5, "slot {k}: {} read, {} wanted", r[k], s[k]);
            }
        }

        // two animations of the clip that move one bone go in two glTF animations, and each gets its own back
        let other = || {
            let mut o = anim();
            o.tracks.truncate(1);
            o.slots.iter_mut().for_each(|r| { r.truncate(4); r.copy_from_slice(&[0.0, 0.6, 0.0, 0.8]) });
            o
        };
        let long = "walk".repeat(20);
        let (two, n) = add_to_glb(&plain, &[anim(), other()], &long, None).unwrap();
        assert_eq!(n, 3);
        let names = |g: &[u8]| -> Vec<String> {
            let jl = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
            let j: Value = serde_json::from_slice(&g[20..20 + jl]).unwrap();
            j["animations"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(names(&two), [long.clone(), format!("2#{long}")]);
        let near = |x: &Animation, y: &Animation| x.slots.iter().flatten().zip(y.slots.iter().flatten()).all(|(x, y)| x.is_nan() && y.is_nan() || (x - y).abs() < 1e-5);
        let blank = || {
            let mut b = [anim(), other()];
            b.iter_mut().for_each(|a| a.slots.iter_mut().for_each(|r| { let n = r.len().min(7); r[..n].fill(0.5) }));
            b
        };
        let mut back = blank();
        assert_eq!(from_glb(&two, &mut back, &long, None).unwrap(), (3, vec![], None, vec![]));
        assert!(near(&back[0], &anim()) && near(&back[1], &other()), "{:?}", back.map(|a| a.slots));
        // names cut at 63 bytes, as Blender does, still match; a glb with the second one only sets only that
        let cut = |g: &[u8], keep: std::ops::Range<usize>| {
            let jl = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
            let mut j: Value = serde_json::from_slice(&g[20..20 + jl]).unwrap();
            let list = j["animations"].as_array().unwrap()[keep].iter().map(|a| { let mut a = a.clone(); a["name"] = json!(a["name"].as_str().unwrap()[..63]); a }).collect::<Vec<_>>();
            j["animations"] = json!(list);
            let mut js = serde_json::to_vec(&j).unwrap();
            js.resize(js.len().next_multiple_of(4), b' ');
            [&g[..12], &(js.len() as u32).to_le_bytes(), b"JSON", &js, &g[20 + jl..]].concat()
        };
        let mut back = blank();
        assert_eq!(from_glb(&cut(&two, 0..2), &mut back, &long, None).unwrap(), (3, vec![], None, vec![]));
        assert!(near(&back[0], &anim()) && near(&back[1], &other()));
        let mut back = blank();
        assert_eq!(from_glb(&cut(&two, 1..2), &mut back, &long, None).unwrap(), (1, vec![long.clone()], None, vec![]));
        assert!(near(&back[0], &blank()[0]) && near(&back[1], &other()));
        // one animation under another name could be either of the two
        assert!(from_glb(&glb, &mut blank(), &long, None).is_err());
        // one bone twice in one animation has no way to say which
        let mut twice = anim();
        twice.tracks[1] = twice.tracks[0];
        assert!(add_to_glb(&plain, &[twice], "walk", None).is_err());

        // the glTF part changed: a second animation of one name, one channel twice, keys that hold until the next one
        let with = |g: &[u8], f: &dyn Fn(&mut Value)| {
            let jl = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
            let mut j: Value = serde_json::from_slice(&g[20..20 + jl]).unwrap();
            f(&mut j);
            let mut js = serde_json::to_vec(&j).unwrap();
            js.resize(js.len().next_multiple_of(4), b' ');
            [&g[..12], &(js.len() as u32).to_le_bytes(), b"JSON", &js, &g[20 + jl..]].concat()
        };
        let again = |v: &mut Value| { let l = v.as_array_mut().unwrap(); l.push(l[0].clone()) };
        let e = from_glb(&with(&two, &|j| again(&mut j["animations"])), &mut blank(), &long, None).unwrap_err().to_string();
        assert!(e.contains("2 animations that could be walk"), "{e}");
        let e = from_glb(&with(&glb, &|j| again(&mut j["animations"][0]["channels"])), &mut [anim()], "walk", None).unwrap_err().to_string();
        assert!(e.contains("sets the rotation of \"skel_a\" twice"), "{e}");
        // the whole name goes before one that is cut
        let both = with(&two, &|j| {
            again(&mut j["animations"]);
            j["animations"][2]["name"] = json!(long[..63]);
            j["animations"][2]["channels"] = json!([]);
        });
        let mut back = blank();
        assert_eq!(from_glb(&both, &mut back, &long, None).unwrap(), (3, vec![], None, vec![]));
        assert!(near(&back[0], &anim()) && near(&back[1], &other()));
        // half the rate: every second frame lies between two keys
        let half = |step: bool| {
            let mut a = anim();
            a.slots = a.slots.into_iter().step_by(2).collect();
            a.frames = 3;
            let (g, _) = add_to_glb(&plain, &[a], "walk", None).unwrap();
            let g = with(&g, &|j| if step { j["animations"][0]["samplers"].as_array_mut().unwrap().iter_mut().for_each(|s| s["interpolation"] = json!("STEP")) });
            let mut back = [anim()];
            from_glb(&g, &mut back, "walk", None).unwrap();
            back[0].slots.iter().map(|r| r[4].round() as i32).collect::<Vec<_>>()
        };
        assert_eq!((half(false), half(true)), (vec![1, 2, 3, 4, 5], vec![1, 1, 3, 3, 5]));
    }

    /// With VICERPF_GAME_DIR: the female walk's values put back unchanged give the clip's own bytes; with one
    /// bone's rotation turned (skel_l_upperarm, the body part) the clip reads back with that rotation and every
    /// other track as it was.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn a_walk_clip_takes_new_values() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (a, e) = ctx.open(&format!("{}/anim.rpf/anim/ingame/gameplay/locomotion/clip_female_generic.rpf/gameplay@locomotion@female_generic@normal@standing@high_heel@var_01@walk@stance_neutral.zcd", dir.display())).unwrap();
        let e = e.unwrap();
        let d = a.read(&ctx.exe, &e).unwrap();
        let virt = e.virt as usize;
        let mut anims = animations(&d[..virt]).unwrap();
        assert_eq!(replace(&d, virt, &anims, None).unwrap(), d, "unchanged values give the clip's own bytes");
        // the rule `cut_sequence` checks is the game's own: no clip of this archive breaks it
        let (mut clips, mut two, mut flips) = (0, 0, 0);
        let (mut shared, mut other, mut turned, mut least) = (0, 0, 0, 1f32);
        for e in a.entries.iter().filter(|e| e.virt > 0 && ctx.name(e).ends_with(".zcd")) {
            let d = a.read(&ctx.exe, e).unwrap();
            clips += 1;
            two += (e.virt > 0x1_0000 && e.virt % 0x1_0000 != 0) as usize;
            assert_eq!(cut_sequence(&d, e.virt as usize), None, "{}", ctx.name(e));
            let d = &d[..e.virt as usize];
            let n = sign_changes(d);
            if n > 0 {
                println!("{n} sign changes in {}", ctx.name(e));
                flips += n;
            }
            // neighbours share a frame: its rotations are the same in both, whichever component each leaves out
            for ((_, seqs), a) in heads(d).unwrap().into_iter().zip(animations(d).unwrap()) {
                for w in seqs.windows(2) {
                    let (x, y) = (sequence(d, w[0], a.tracks.len()).unwrap(), sequence(d, w[1], a.tracks.len()).unwrap());
                    let (kx, ky) = (left_out(d, w[0]), left_out(d, w[1]));
                    for i in (0..a.tracks.len()).filter(|&i| a.tracks[i].2 == 0) {
                        let dot: f32 = (0..4).map(|c| x[x.len() - 1][4 * i + c] * y[0][4 * i + c]).sum();
                        least = least.min(dot.abs());
                        shared += 1;
                        turned += (dot < 0.0) as usize;
                        let of = |k: &[(usize, usize)]| k.iter().find(|k| k.1 / 4 == i).copied();
                        other += matches!((of(&kx), of(&ky)), (Some(a), Some(b)) if a != b) as usize;
                    }
                }
            }
        }
        println!("{shared} rotations of a frame in two sequences, {other} with another component left out, {turned} with the other sign, the least alike {least}");
        assert!(other > 0 && turned > 0 && least > 0.99);
        assert_eq!(flips, 0, "the game's own rotations keep their sign inside a sequence");
        println!("{clips} clips read, {two} with a virtual block in two parts");
        // so are the size at +0x38 and the root motion's index, in the clip as it was and as it is written again
        let placed = |d: &[u8]| {
            let mut n = 0;
            for ((x, seqs), a) in heads(d).unwrap().into_iter().zip(animations(d).unwrap()) {
                let longest = seqs.iter().map(|&h| u32_at(d, h + 4).unwrap() + 0x20).max().unwrap();
                assert_eq!((u32_at(d, x + 0x34).unwrap(), u32_at(d, x + 0x38).unwrap()), (0, longest));
                for h in seqs {
                    index_is_right(d, h, &a.tracks);
                    n += (d[h + 0x1F] != 0) as usize;
                }
            }
            n
        };
        assert!(placed(&d[..virt]) > 0, "this clip has root motion");
        assert!(two > 0, "no clip here has two blocks, so the rule was not tried");
        let arm = vicerpf_core::hash::joaat("skel_l_upperarm");
        let i = anims[0].tracks.iter().position(|&(b, k, f)| b == arm && k == ROTATION && f == 0).unwrap();
        let (s, c) = (0.3f32.sin(), 0.3f32.cos());
        for row in anims[0].slots.iter_mut() {
            let q = [row[4 * i], row[4 * i + 1], row[4 * i + 2], row[4 * i + 3]];
            // q turned 0.6 rad about x
            row[4 * i..4 * i + 4].copy_from_slice(&[c * q[0] + s * q[3], c * q[1] + s * q[2], c * q[2] - s * q[1], c * q[3] - s * q[0]]);
        }
        let out = replace(&d, virt, &anims, None).unwrap();
        let nv = out.len() - (e.size - e.virt) as usize;
        // one memory block as before (a whole 64 KiB): the page map has no slot for a second
        assert!(out.len() > d.len() && nv % 0x1_0000 == 0, "a virtual block of 0x{nv:x}");
        assert_eq!(cut_sequence(&out, nv), None);
        assert_eq!(sign_changes(&out[..nv]), 0);
        // the walk's body with an arm turned takes more than one of the game's largest sequences
        assert_eq!((placed(&d[..virt]), placed(&out[..nv])), (1, 2));
        rules(&out[..nv]);
        let back = animations(&out[..out.len() - (e.size - e.virt) as usize]).unwrap();
        for (n, b) in anims.iter().zip(&back) {
            for (f, (r, q)) in n.slots.iter().zip(&b.slots).enumerate() {
                for (k, (x, y)) in r.iter().zip(q).enumerate() {
                    if x.is_finite() {
                        // a quaternion may come back as -q, the same rotation
                        let t = k / 4;
                        let dot: f32 = if n.tracks[t].2 == 0 { (0..4).map(|c| r[4 * t + c] * q[4 * t + c]).sum() } else { 1.0 };
                        let y = if dot < 0.0 { -y } else { *y };
                        assert!((x - y).abs() < 2e-3, "frame {f} slot {k}: {x} wanted, {y} read");
                    }
                }
            }
        }
        println!("{} bytes, then {} with the arm turned", d.len(), out.len());
    }

    /// What each clip of the game keeps, whatever its length: the frames of a sequence, how many there are, the frame that
    /// neighbours share, the largest one's size, the index of the root motion, and in a file of one clip the frames, end and
    /// rate of each part. Returns how many sequences it saw.
    fn rules(d: &[u8]) -> usize {
        let (at16, num) = (|o| u16_at(d, o).unwrap() as usize, |o| f32_at(d, o).unwrap());
        let mut n = 0;
        for ((x, seqs), a) in heads(d).unwrap().into_iter().zip(animations(d).unwrap()) {
            let per = at16(x + 0x16);
            assert_eq!((per + 1) % 16, 0, "{per} frames a sequence");
            assert_eq!(seqs.len(), (a.frames - 1).div_ceil(per).max(1), "{} frames, {per} a sequence", a.frames);
            let longest = seqs.iter().map(|&h| u32_at(d, h + 4).unwrap() + 0x20).max().unwrap();
            assert_eq!((u32_at(d, x + 0x34).unwrap(), u32_at(d, x + 0x38).unwrap()), (0, longest));
            assert!(longest as usize <= SEQUENCE, "a sequence of 0x{longest:x} bytes");
            for (k, &h) in seqs.iter().enumerate() {
                assert_eq!(at16(h + 0x16), (a.frames - k * per).min(per + 1), "the frames of sequence {k}");
                index_is_right(d, h, &a.tracks);
                n += 1;
            }
        }
        if let Ok(w) = whole(d).unwrap() {
            let s = num(w.clip + 0x78);
            assert_eq!(num(w.list + 0x10), s);
            for (e, x) in w.entries {
                let (frames, end) = (at16(x + 0x14), num(x + 0x18));
                let rate = (frames - 1) as f32 / end;
                assert!((rate - rate.round()).abs() < 0.02, "{rate} frames a second");
                assert_eq!(frames - 1, (s as f64 * rate.round() as f64 - 1e-3).ceil() as usize, "{s} seconds at {rate}");
                assert_eq!((num(e + 0x28), num(e + 0x2C)), (0.0, end));
                assert!((num(e + 0x30) - end / s).abs() < 1e-5, "a rate of {} for {end} of {s} seconds", num(e + 0x30));
                // a part that ends after the clip has a map, if a whole frame of it lies inside
                let own = (s * rate.round() + 2e-3).floor() / rate.round();
                let map: Vec<f32> = match ptr(d, e + 0x10) {
                    Some(m) if end - s > 1e-3 && own > 0.0 => (0..12).map(|i| num(m + 4 * i)).collect(),
                    None => {
                        assert!(end - s <= 1e-3 || own == 0.0, "no map for {end} of {s} seconds");
                        assert_eq!(d[e + 0x10..e + 0x1C], [0; 12]);
                        continue;
                    }
                    _ => panic!("a map for {end} of {s} seconds"),
                };
                assert_eq!(d[e + 0x18..e + 0x1C], [3, 0, 3, 0]);
                let want = [0.0, 0.0, 0.0, 0.0, own, own * s / end, 0.0, 0.0, s, s, 0.0, 0.0];
                assert!(map.iter().zip(want).all(|(a, b)| (a - b).abs() < 2e-3), "{map:?}, not {want:?}");
            }
        }
        n
    }

    /// A `.zcd` of one clip of `s` seconds that plays each of `parts`.
    pub(crate) fn one_clip(s: f32, parts: &[Animation]) -> Vec<u8> {
        let mut d = vec![0u8; 0x300 + 0x80 * parts.len()];
        let put = |d: &mut Vec<u8>, o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        let to = |o: usize| (BASE + o as u64).to_le_bytes();
        for (o, p) in [(0x48, 0x100), (0x100, 0x110), (0x118, 0x140), (0x140 + 0x68, 0x1D0), (0x1D0, 0x200)] {
            put(&mut d, o, &to(p));
        }
        for (o, v) in [(0x50, 1), (0x150, 1), (0x140 + 0x70, 0x1_0001), (0x1D8, 0x1_0001 * parts.len() as u32), (0x140 + 0x78, s.to_bits()), (0x1E0, s.to_bits())] {
            put(&mut d, o, &v.to_le_bytes());
        }
        for (i, a) in parts.iter().enumerate() {
            let (e, x) = (0x200 + 0x38 * i, 0x310 + 0x80 * i);
            put(&mut d, e, &to(x - 0x10));
            put(&mut d, e + 0x2C, &a.duration.to_le_bytes());
            put(&mut d, e + 0x30, &(a.duration / s).to_le_bytes());
            let mut hdr = [0u8; 0x20];
            hdr[0x1E] = 11;
            hdr[0x1F] = if a.tracks.iter().any(|t| t.1 == MOVER[0]) { 0x11 } else { 0 };
            let (per, seqs) = write_sequences(&[&hdr], &a.tracks, &a.slots).unwrap();
            let n = seqs.len() as u16;
            let add = |d: &mut Vec<u8>, b: &[u8]| {
                d.resize(d.len().next_multiple_of(16), 0);
                d.extend(b);
                d.len() - b.len()
            };
            let longest = seqs.iter().map(Vec::len).max().unwrap() as u32;
            let at: Vec<u8> = seqs.iter().flat_map(|s| to(add(&mut d, s))).collect();
            let ps = add(&mut d, &at);
            let pt = add(&mut d, &a.tracks.iter().flat_map(|t| [t.0, t.1, t.2]).flat_map(u32::to_le_bytes).collect::<Vec<_>>());
            let own = (s * 10.0 + 1e-3).floor() / 10.0;
            if a.duration - s > 1e-3 {
                assert_eq!(((a.frames - 1) as f32 / a.duration).round(), 10.0);
                let map = add(&mut d, &[0.0, 0.0, 0.0, 0.0, own, own * s / a.duration, 0.0, 0.0, s, s, 0.0, 0.0].map(f32::to_le_bytes).concat());
                put(&mut d, e + 0x10, &to(map));
                put(&mut d, e + 0x18, &[3, 0, 3, 0]);
            }
            put(&mut d, x + 0x14, &[a.frames as u16, per as u16].map(u16::to_le_bytes).concat());
            put(&mut d, x + 0x18, &a.duration.to_le_bytes());
            put(&mut d, x + 0x38, &longest.to_le_bytes());
            put(&mut d, x + 0x40, &to(ps));
            put(&mut d, x + 0x48, &[n, n].map(u16::to_le_bytes).concat());
            put(&mut d, x + 0x50, &to(pt));
            put(&mut d, x + 0x58, &[a.tracks.len() as u16; 2].map(u16::to_le_bytes).concat());
        }
        d.resize(d.len().next_multiple_of(16), 0);
        d
    }

    /// A body at 30 frames a second with its root motion and step phase (a rotation, as in the game), and fingers at 10, whose
    /// last frame comes after the clip's end: 4/3 seconds are 13.3 of their frames.
    pub(crate) fn body_and_fingers() -> (f32, [Animation; 2]) {
        let hash = vicerpf_core::hash::joaat;
        let body = (0..41).map(|f| {
            let t = f as f32 / 40.0;
            let (a, w) = (1.2 * t, 2.8 * t);
            vec![a.sin(), 0.0, 0.0, a.cos(), 1.0 + t, 2.0, -3.0 * t, f32::NAN, 0.0, 5.0 * t, 0.5, f32::NAN, 0.0, 0.0, w.sin(), w.cos(), 0.0, 0.0, (9.0 * t).sin(), (9.0 * t).cos()]
        }).collect();
        let fingers = (0..15).map(|f| { let a = 0.05 * f as f32; vec![0.0, a.sin(), 0.0, a.cos()] }).collect();
        let tracks = vec![(hash("skel_a"), ROTATION, 0), (hash("skel_b"), TRANSLATION, 2), (0, MOVER[0], 2), (0, MOVER[1], 0), (0, hash("footcyclephase"), 0)];
        (4.0 / 3.0, [
            Animation { frames: 41, duration: 4.0 / 3.0, tracks, slots: body },
            Animation { frames: 15, duration: 1.4, tracks: vec![(hash("skel_f"), ROTATION, 0)], slots: fingers },
        ])
    }

    /// A model with the bones of `body_and_fingers`.
    pub(crate) fn three_bones() -> Vec<u8> {
        whole_glb(json!({ "asset": { "version": "2.0" }, "nodes": [{ "name": "skel_a" }, { "name": "SKEL_B" }, { "name": "skel_f" }] }), Vec::new()).unwrap()
    }

    /// `glb` with its keys at `by` times their seconds.
    pub(crate) fn slower(glb: &[u8], by: f32) -> Vec<u8> {
        let (mut j, mut bin) = split_glb(glb).unwrap();
        let views = j["bufferViews"].clone();
        for a in j["accessors"].as_array_mut().unwrap().iter_mut().filter(|a| a["type"] == "SCALAR") {
            a["max"][0] = json!(a["max"][0].as_f64().unwrap() * by as f64);
            let o = views[a["bufferView"].as_u64().unwrap() as usize]["byteOffset"].as_u64().unwrap() as usize;
            for k in 0..a["count"].as_u64().unwrap() as usize {
                let t = f32_at(&bin, o + 4 * k).unwrap() * by;
                bin[o + 4 * k..o + 4 * k + 4].copy_from_slice(&t.to_le_bytes());
            }
        }
        whole_glb(j, bin).unwrap()
    }

    /// A glTF animation that is shorter or longer than the clip gives the clip its length: each part at its own rate, the
    /// tracks the glTF doesn't have (root motion, step phase) spread over the new time, and as many sequences as it takes.
    #[test]
    fn a_clip_takes_the_length_of_its_gltf() {
        let (s, parts) = body_and_fingers();
        let d = one_clip(s, &parts);
        assert_eq!(length(&d).unwrap(), Ok(s));
        assert_eq!(rules(&d), 2);
        let stock = animations(&d).unwrap();
        let (glb, _) = add_to_glb(&three_bones(), &stock, "walk", Some(s)).unwrap();
        // both parts end with the clip in the glTF, and one that vicerpf up to 0.18.0 wrote, where the fingers end later, is
        // no other length
        let old = add_to_glb(&three_bones(), &stock, "walk", None).unwrap().0;
        for (g, end) in [(&glb, s), (&old, 1.4)] {
            let (j, bin) = split_glb(g).unwrap();
            let inputs: Vec<&Value> = j["accessors"].as_array().unwrap().iter().filter(|a| a["type"] == "SCALAR").collect();
            assert_eq!(inputs.iter().map(|a| a["count"].as_u64().unwrap()).collect::<Vec<_>>(), [41, 15]);
            for (a, (fps, end)) in inputs.iter().zip([(30.0, s), (10.0, end)]) {
                let (n, o) = (a["count"].as_u64().unwrap() as usize, j["bufferViews"][a["bufferView"].as_u64().unwrap() as usize]["byteOffset"].as_u64().unwrap() as usize);
                for k in 0..n {
                    let (t, want) = (f32_at(&bin, o + 4 * k).unwrap(), if k == n - 1 { end } else { k as f32 / fps });
                    assert!((t - want).abs() < 1e-5, "key {k} at {t}, not {want}");
                }
            }
            // Blender saves whole frames, so it can end a little later
            for by in [1.0, 1.02] {
                let mut anims = animations(&d).unwrap();
                assert_eq!(from_glb(&slower(g, by), &mut anims, "walk", Some(s)).unwrap(), (3, vec![], None, vec![]));
                if by == 1.0 {
                    assert_eq!(replace(&d, d.len(), &anims, None).unwrap(), d, "unedited, the clip gives its own bytes");
                }
            }
        }

        let made = |by: f32| {
            let mut anims = animations(&d).unwrap();
            let (n, missing, new, notes) = from_glb(&slower(&glb, by), &mut anims, "walk", Some(s)).unwrap();
            let new = new.expect("another length");
            assert_eq!((n, missing.len(), notes.len()), (3, 0, 0));
            assert!((new - by * s).abs() < 1e-3 * by, "{new} seconds");
            assert!(replace(&d, d.len(), &anims, None).is_err(), "new frames without a new length");
            let out = replace(&d, d.len(), &anims, Some(new)).unwrap();
            assert_eq!(length(&out).unwrap(), Ok(new));
            assert_eq!(cut_sequence(&out, out.len()), None);
            assert_eq!(sign_changes(&out), 0);
            (rules(&out), animations(&out).unwrap())
        };
        let near = |a: &[f32], b: &[f32], tracks: &[(u32, u32, u32)], what: &str| for (i, t) in tracks.iter().enumerate() {
            let n = [4, 0, 3, 0, 1][t.2 as usize];
            let (p, q) = (&a[4 * i..4 * i + n], &b[4 * i..4 * i + n]);
            // q and -q are one rotation
            let flip = if n == 4 && p.iter().zip(q).map(|(x, y)| x * y).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
            assert!(p.iter().zip(q).all(|(x, y)| (x - flip * y).abs() < 2e-3), "{what}, track {i}: {p:?}, {q:?}");
        };
        // half as long: each second frame of both parts
        let (n, half) = made(0.5);
        assert_eq!((n, half[0].frames, half[1].frames), (2, 21, 8));
        for (a, b) in half.iter().zip(&stock) {
            a.slots.iter().zip(b.slots.iter().step_by(2)).enumerate().for_each(|(f, (x, y))| near(x, y, &a.tracks, &format!("half, frame {f}")));
        }
        // twice as long: the fingers' 26.7 frames become 27
        let (n, twice) = made(2.0);
        assert_eq!((n, twice[0].frames, twice[1].frames), (2, 81, 28));
        for (f, x) in stock[0].slots.iter().enumerate() {
            near(&twice[0].slots[2 * f], x, &stock[0].tracks, &format!("twice, frame {f}"));
        }
        for (f, y) in [(0, 0), (27, 14)] {
            near(&twice[1].slots[f], &stock[1].slots[y], &stock[1].tracks, &format!("twice, finger frame {f}"));
        }
        // the fingers' frames stay a tenth of a second apart, but for the last: what the clip showed at half that second
        for f in 0..=26 {
            let (k, odd) = (f / 2, f % 2 == 1);
            let q: Vec<f32> = (0..4).map(|c| if odd { (stock[1].slots[k][c] + stock[1].slots[k + 1][c]) / 2.0 } else { stock[1].slots[k][c] }).collect();
            near(&twice[1].slots[f], &q, &stock[1].tracks, &format!("twice, finger frame {f}"));
        }
        // fingers that end with the clip have no map, and get one again: 1.4 seconds are 14 of their frames. At 0.06 seconds no
        // whole frame of theirs is inside, but one of the body's is
        let (_, even) = made(1.05);
        assert_eq!((even[0].frames, even[1].frames), (43, 15));
        let e = one_clip(1.4, &even);
        assert_eq!((rules(&e), ptr(&e, 0x248)), (2, None));
        let mut back = animations(&e).unwrap();
        back.iter_mut().for_each(|a| stretch(a, 1.4, s).unwrap());
        rules(&replace(&e, e.len(), &back, Some(s)).unwrap());
        let (_, blink) = made(0.045);
        assert_eq!((blink[0].frames, blink[1].frames), (3, 2));
        // too long for one sequence
        let (n, long) = made(200.0);
        assert!(n > 2, "{n} sequences");
        assert_eq!((long[0].frames, long[1].frames), (8001, 2668));
        for (f, x) in stock[0].slots.iter().enumerate() {
            near(&long[0].slots[200 * f], x, &stock[0].tracks, &format!("long, frame {f}"));
        }

        // no length: more frames than there is room for
        let e = from_glb(&slower(&glb, 2000.0), &mut animations(&d).unwrap(), "walk", Some(s)).unwrap_err().to_string();
        assert!(e.contains("65,535"), "{e}");
        // too short for one: the clip keeps its own, holds the last pose and the caller hears of it
        let mut anims = animations(&d).unwrap();
        let (_, _, new, notes) = from_glb(&slower(&glb, 0.02), &mut anims, "walk", Some(s)).unwrap();
        assert_eq!((new, notes.len(), anims[0].frames), (None, 1, 41));
        assert!(notes[0].contains("only 0.027 seconds"), "{notes:?}");
        near(&anims[0].slots[40], &stock[0].slots[40], &stock[0].tracks[..2], "its last pose");
        near(&anims[0].slots[2], &stock[0].slots[40], &stock[0].tracks[..2], "held from the first frames on");
        // where the length can't change, the clip keeps its frames and the caller hears of the other length
        let mut anims = animations(&d).unwrap();
        let (_, _, new, _) = from_glb(&slower(&old, 2.0), &mut anims, "walk", None).unwrap();
        assert!((new.unwrap() - 2.8).abs() < 1e-3);
        assert_eq!((anims[0].frames, anims[1].frames), (41, 15));
        near(&anims[0].slots[40], &stock[0].slots[20], &stock[0].tracks[..2], "cut off");
        // a pose to hold has no length
        let mut pose = animations(&d).unwrap();
        for a in &mut pose {
            let first = a.slots[3].clone();
            a.slots.fill(first);
        }
        let g = slower(&add_to_glb(&three_bones(), &pose, "walk", Some(s)).unwrap().0, 0.1);
        let mut anims = animations(&d).unwrap();
        assert_eq!(from_glb(&g, &mut anims, "walk", Some(s)).unwrap().2, None);
        near(&anims[0].slots[40], &stock[0].slots[3], &stock[0].tracks[..2], "held");
    }

    /// A part's last frame at its own speed comes before the clip's end also where an f32 has the two at one second, and a
    /// part of almost no frames a second has a time for each.
    #[test]
    fn the_frames_of_long_and_slow_parts() {
        for (rate, from) in [(120.0f64, 256), (60.0, 512), (30.0, 1024)] {
            // a clip that ends on a whole frame which the f32 puts a little later, so the part has one frame more
            let (own, s) = (from * rate as usize..).map(|f| (f as f64, (f as f64 / rate) as f32)).find(|&(f, s)| s as f64 * rate - f > 1e-3).unwrap();
            let due = Due::new(own as usize + 2, ((own + 1.0) / rate) as f32, s);
            assert_eq!(due.whole, own - 1.0, "{s} seconds at {rate}");
            let t = [own - 1.0, own, own + 1.0].map(|f| due.time(f as usize) as f32);
            assert!(t[0] < t[1] && t[1] < t[2] && t[2] == s, "{t:?}");
        }
        let due = Due::new(3, 200.0, 200.0);
        assert_eq!([0, 1, 2].map(|f| due.time(f)), [0.0, 100.0, 200.0]);
        let due = Due::new(3, 300.0, 200.0);
        assert_eq!([0, 1, 2].map(|f| due.time(f)), [0.0, 150.0, 200.0]);
    }

    /// A glTF animation that ends between the clip's end and that of a slower part: a new length when something moves on,
    /// else one that vicerpf up to 0.18.0 wrote, and nothing is left out without a word.
    #[test]
    fn an_end_between_the_clips_and_a_parts() {
        let (s, mut parts) = body_and_fingers();
        // fingers at one frame a second: 3 frames, 2 seconds
        parts[1] = Animation { frames: 3, duration: 2.0, tracks: parts[1].tracks.clone(), slots: parts[1].slots[..3].to_vec() };
        let read = |g: &[u8]| {
            let mut anims = [0, 1].map(|i| Animation { slots: parts[i].slots.clone(), tracks: parts[i].tracks.clone(), ..parts[i] });
            let got = from_glb(g, &mut anims, "walk", Some(s)).unwrap();
            (got.2, got.3, anims)
        };
        let new = add_to_glb(&three_bones(), &parts, "walk", Some(s)).unwrap().0;
        let old = add_to_glb(&three_bones(), &parts, "walk", None).unwrap().0;
        for g in [&new, &old] {
            let (l, notes, anims) = read(g);
            assert_eq!((l, notes), (None, vec![]));
            assert!(anims.iter().zip(&parts).all(|(a, b)| a.slots.iter().flatten().zip(b.slots.iter().flatten()).all(|(x, y)| x.is_nan() || (x - y).abs() < 1e-5)));
        }
        let (l, notes, anims) = read(&slower(&new, 1.35));
        assert!((l.unwrap() - 1.8).abs() < 1e-3, "{l:?}");
        assert_eq!((notes.len(), anims[0].frames, anims[1].frames), (0, 55, 3));
        // the old one with keys for all bones up to its end, as Blender saves it
        let last = parts[0].slots[40].clone();
        let baked = Animation { frames: 61, duration: 2.0, tracks: parts[0].tracks.clone(), slots: (0..61).map(|f| parts[0].slots.get(f).unwrap_or(&last).clone()).collect() };
        let fingers = Animation { frames: 3, duration: 2.0, tracks: parts[1].tracks.clone(), slots: parts[1].slots.clone() };
        let (l, notes, anims) = read(&add_to_glb(&three_bones(), &[baked, fingers], "walk", None).unwrap().0);
        assert_eq!((l, notes.len(), anims[0].frames), (None, 1, 41));
        assert!(notes[0].starts_with("the glTF animation ends at 2.00 s. The clip keeps its 1.33 s"), "{notes:?}");
    }

    /// Keys that hold their value and lie a hair after their frame, as another program can round them: each frame still takes its own.
    #[test]
    fn a_held_key_a_hair_late_is_its_frames() {
        let (s, parts) = body_and_fingers();
        let (mut j, bin) = split_glb(&slower(&add_to_glb(&three_bones(), &parts, "walk", Some(s)).unwrap().0, 1.0 + 1e-6)).unwrap();
        j["animations"][0]["samplers"].as_array_mut().unwrap().iter_mut().for_each(|x| x["interpolation"] = json!("STEP"));
        let mut anims = parts.clone();
        assert_eq!(from_glb(&whole_glb(j, bin).unwrap(), &mut anims, "walk", Some(s)).unwrap().2, None);
        for (a, b) in anims.iter().zip(&parts) {
            for (f, (x, y)) in a.slots.iter().zip(&b.slots).enumerate() {
                assert!(x.iter().zip(y).all(|(x, y)| (x - y).abs() < 1e-5 || x.is_nan() && y.is_nan()), "frame {f}: {x:?}, not {y:?}");
            }
        }
    }

    /// A part that ends after the clip and that the glTF doesn't move goes to a new length as the clip showed it: the fingers' frames
    /// at their own speed, and their last one at the clip's end.
    #[test]
    fn a_part_the_gltf_does_not_have_is_shown_as_before() {
        let (s, [_, fingers]) = body_and_fingers();
        // frame f of the fingers is turned by 0.1 f, and the clip shows its last at 4/3 seconds
        for (by, last) in [(2.0, 27), (0.5, 7)] {
            let mut a = fingers.clone();
            stretch(&mut a, s, by * s).unwrap();
            assert_eq!(a.frames, last + 1);
            for (f, q) in a.slots.iter().enumerate() {
                let (turn, want) = (2.0 * q[1].atan2(q[3]), if f == last { 1.4 } else { 0.1 * f as f32 / by });
                assert!((turn - want).abs() < 2e-3, "{by} times as long, frame {f}: {turn}, not {want}");
            }
        }
    }

    /// Of two glTF animations only one is shorter: the clip keeps its length, and says so.
    #[test]
    fn one_of_two_gltf_animations_ends_early() {
        let (s, [body, _]) = body_and_fingers();
        let again = Animation { tracks: body.tracks.clone(), slots: body.slots.clone(), ..body };
        let mut anims = [body, again];
        let glb = add_to_glb(&three_bones(), &anims, "walk", Some(s)).unwrap().0;
        assert_eq!(from_glb(&glb, &mut anims, "walk", Some(s)).unwrap(), (6 - 2, vec![], None, vec![]));
        let (mut j, mut bin) = split_glb(&glb).unwrap();
        // the second one's keys go twice as fast
        let a = j["animations"][1]["samplers"][0]["input"].as_u64().unwrap() as usize;
        let o = j["bufferViews"][j["accessors"][a]["bufferView"].as_u64().unwrap() as usize]["byteOffset"].as_u64().unwrap() as usize;
        for k in 0..41 {
            let t = f32_at(&bin, o + 4 * k).unwrap() / 2.0;
            bin[o + 4 * k..o + 4 * k + 4].copy_from_slice(&t.to_le_bytes());
        }
        j["accessors"][a]["max"] = json!([s / 2.0]);
        let glb = whole_glb(j, bin).unwrap();
        for own in [Some(s), None] {
            let (_, _, l, notes) = from_glb(&glb, &mut anims, "walk", own).unwrap();
            assert_eq!((l, notes), (None, vec!["its animation 2#walk ends at 0.67 s, and the clip goes on to 1.33 s. Its bones wait in their last pose".to_string()]));
        }
    }

    /// Clips whose length can't be changed say why.
    #[test]
    fn a_clip_that_shares_its_animations_keeps_its_length() {
        let (s, parts) = body_and_fingers();
        let d = one_clip(s, &parts);
        let to = |o: usize| (BASE + o as u64).to_le_bytes().to_vec();
        let (x0, x1) = (0x310, 0x390);
        for (edits, why) in [
            // a second node in the chain, with the same clip
            (vec![(0x120, to(0x130 - 8)), (0x130, to(0x140))], "other clips"),
            (vec![(0x100, vec![0; 8])], "no clip"),
            (vec![(0x1B0, vec![2, 0, 2, 0])], "more than one list"),
            (vec![(0x160, vec![1])], "no list"),
            (vec![(0x238, vec![0; 8])], "another file"),
            (vec![(0x228, 0.5f32.to_le_bytes().to_vec())], "only a part"),
            (vec![(0x22C, 1f32.to_le_bytes().to_vec())], "only a part"),
            (vec![(0x238, to(x0 - 0x10)), (0x264, d[0x22C..0x230].to_vec())], "one animation twice"),
            (vec![(0x1D8, vec![1, 0, 1, 0])], "does not use"),
            (vec![(x1 + 0x14, vec![1, 0])], "a single frame"),
        ] {
            let mut d = d.clone();
            edits.iter().for_each(|(o, b)| d[*o..o + b.len()].copy_from_slice(b));
            let e = length(&d).unwrap().unwrap_err();
            assert!(e.contains(why), "{e}, not {why}");
            if let Ok(anims) = animations(&d) {
                let e = replace(&d, d.len(), &anims, Some(1.0)).unwrap_err().to_string();
                assert!(e.contains(why), "{e}, not {why}");
            }
        }
        // a table that does not read is an error, not a clip
        let mut bad = d.clone();
        bad[0x50..0x54].fill(0xFF);
        assert!(length(&bad).is_err());
    }

    /// An animation of the length it had whose new values make a sequence larger than the game's largest goes in more of them.
    #[test]
    fn a_sequence_is_never_larger_than_the_games() {
        let bones = 40;
        let tracks: Vec<_> = (1..=bones).map(|b| (b, TRANSLATION, 2)).chain([(0, MOVER[0], 2), (0, MOVER[1], 0)]).collect();
        let frames = 601;
        let row = |f: usize, moving: f32| (0..tracks.len()).flat_map(|i| {
            let v = moving * (0.01 * f as f32 + i as f32).sin();
            if i == tracks.len() - 1 { [0.0, 0.0, 0.0, 1.0] } else { [v, 1.0 + v, 2.0 - v, f32::NAN] }
        }).collect::<Vec<f32>>();
        let still = Animation { frames, duration: 20.0, tracks: tracks.clone(), slots: (0..frames).map(|f| row(f, 0.0)).collect() };
        let d = one_clip(20.0, &[still]);
        assert_eq!(rules(&d), 1);
        let mut anims = animations(&d).unwrap();
        anims[0].slots = (0..frames).map(|f| row(f, 1.0)).collect();
        let out = replace(&d, d.len(), &anims, None).unwrap();
        assert_eq!(rules(&out), 2);
        assert_eq!(cut_sequence(&out, out.len()), None);
        let back = animations(&out).unwrap();
        assert_eq!((back[0].frames, back[0].duration), (frames, 20.0));
        for (x, y) in back[0].slots.iter().flatten().zip(anims[0].slots.iter().flatten()) {
            assert!(x.is_nan() && y.is_nan() || (x - y).abs() < 1e-3, "{x}, {y}");
        }
        // and back to one that fits one sequence: the second place is empty
        let mut anims = animations(&out).unwrap();
        anims[0].slots = (0..frames).map(|f| row(f, 0.0)).collect();
        let mut short = replace(&out, out.len(), &anims, None).unwrap();
        assert_eq!(rules(&short), 2, "each sequence that is there is written again in its place");
        stretch(&mut anims[0], 20.0, 10.0).unwrap();
        short = replace(&short, short.len(), &anims, Some(10.0)).unwrap();
        assert_eq!(rules(&short), 1);
        let ps = ptr(&short, 0x310 + 0x40).unwrap();
        assert!(short[ps + 8..ps + 16].iter().all(|&b| b == 0));
        // a frame that alone is too much for one sequence is refused, not written
        let wide: Vec<_> = (1..=1200).map(|b| (b, TRANSLATION, 2)).collect();
        let rows: Vec<Vec<f32>> = (0..40).map(|f| (0..4800).map(|i| (f * i) as f32).collect()).collect();
        let e = write_sequences(&[&[0; 0x20]], &wide, &rows).unwrap_err().to_string();
        assert!(e.contains("16 frames of 1200 tracks"), "{e}");
    }

    /// With VICERPF_GAME_DIR: the game's own clips keep `rules`, and those of one clip keep them at half and twice their length.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn the_games_clips_take_a_new_length() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (mut clips, mut can, mut tried, mut seqs, mut whys) = (0, 0, 0, 0, std::collections::BTreeMap::new());
        for archive in ["locomotion/clip_female_generic.rpf", "interaction_ped/clip_interaction_ped.rpf"] {
            let (a, _) = ctx.open(&format!("{}/anim.rpf/anim/ingame/gameplay/{archive}", dir.display())).unwrap();
            for e in a.entries.iter().filter(|e| e.virt > 0 && ctx.name(e).ends_with(".zcd")) {
                let d = a.read(&ctx.exe, e).unwrap();
                let virt = e.virt as usize;
                clips += 1;
                rules(&d[..virt]);
                let s = match length(&d[..virt]).unwrap() {
                    Ok(s) => s,
                    Err(why) => { *whys.entry(why).or_insert(0) += 1; continue }
                };
                can += 1;
                if can > 200 && can % 10 != 0 {
                    continue;
                }
                tried += 1;
                for by in [0.5, 2.0] {
                    let mut anims = animations(&d[..virt]).unwrap();
                    anims.iter_mut().for_each(|a| stretch(a, s, by * s).unwrap());
                    let out = replace(&d, virt, &anims, Some(by * s)).unwrap();
                    let nv = out.len() - (e.size - e.virt) as usize;
                    seqs += rules(&out[..nv]);
                    assert_eq!(cut_sequence(&out, nv), None, "{}", ctx.name(e));
                    assert_eq!(sign_changes(&out[..nv]), 0, "{}", ctx.name(e));
                    assert_eq!(length(&out[..nv]).unwrap(), Ok(by * s));
                }
            }
        }
        println!("{clips} clips, {can} can take a new length, {tried} got two, {seqs} sequences written; the others: {whys:?}");
        assert!(can > 100);
    }

    /// With VICERPF_GAME_DIR: a stock clip of two memory blocks whose new sequence would lie across them is padded to
    /// a whole 64 KiB, so the sequence is in one block and the clip has no more of them than before.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn a_clip_of_two_memory_blocks_keeps_a_new_sequence_in_one() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (a, e) = ctx.open(&format!("{}/anim.rpf/anim/ingame/scripted/clip_businesses.rpf/scripted@businesses@strip_club@joh@club_joh_pole_dancer_pose_b.zcd", dir.display())).unwrap();
        let e = e.unwrap();
        let d = a.read(&ctx.exe, &e).unwrap();
        let virt = e.virt as usize;
        assert!(virt > 0x1_0000 && !virt.is_multiple_of(0x1_0000) && cut_sequence(&d, virt).is_none(), "0x{virt:x}");
        let mut anims = animations(&d[..virt]).unwrap();
        let v = anims[0].slots.iter_mut().flatten().find(|v| v.is_finite()).unwrap();
        *v += 0.01;
        let out = replace(&d, virt, &anims, None).unwrap();
        let nv = out.len() - (e.size - e.virt) as usize;
        rules(&out[..nv]);
        let seqs = &heads(&out[..nv]).unwrap()[0].1;
        let ends: Vec<(usize, usize)> = seqs.iter().map(|&h| (h, h + 0x20 + u32_at(&out, h + 4).unwrap() as usize)).collect();
        let end = ends[ends.len() - 1].1;
        println!("0x{virt:x} bytes, then 0x{nv:x} with the sequences at {ends:x?}");
        let cut = end & !0xFFFF;
        assert!(ends.iter().any(|&(h, e)| h >= virt && h < cut && cut < e), "without padding none would cross: {ends:x?}");
        assert_eq!(cut_sequence(&out, nv), None);
        assert_eq!(sign_changes(&out[..nv]), 0);
        assert_eq!(nv, end.next_multiple_of(0x1_0000), "one block");
    }

    /// A frame between two others takes the shorter way from one rotation to the next, also when the next is written with
    /// the other sign, and stays a rotation: half way from 0 to 120 degrees is 60. More frames or values than a clip can
    /// hold are an error.
    #[test]
    fn a_frame_between_two_rotations_is_half_way() {
        let (h, r) = (0.5f32, 0.75f32.sqrt());
        let two = |sign: f32, tracks: usize| Animation {
            frames: 2,
            duration: 1.0,
            tracks: vec![(1, ROTATION, 0); tracks],
            slots: vec![[0.0, 0.0, 0.0, 1.0].repeat(tracks), [0.0, 0.0, sign * r, sign * h].repeat(tracks)],
        };
        for sign in [1.0, -1.0] {
            let mut a = two(sign, 1);
            stretch(&mut a, 1.0, 2.0).unwrap();
            assert_eq!((a.frames, a.duration), (3, 2.0));
            assert!(a.slots[1].iter().zip([0.0, 0.0, h, r]).all(|(x, y)| (x - y).abs() < 1e-6), "{sign}: {:?}", a.slots[1]);
        }
        assert!(stretch(&mut two(1.0, 1), 1.0, 65_535.0).unwrap_err().to_string().contains("65,535"));
        assert!(stretch(&mut two(1.0, 3000), 1.0, 60_000.0).unwrap_err().to_string().contains("3000 tracks are too much"));
    }

    /// A sequence is found where it lies across the end of the virtual block's whole 64 KiB part, and not before it,
    /// after it, or in a block that is a whole 64 KiB.
    #[test]
    fn a_sequence_across_two_memory_blocks_is_found() {
        let clip = |at: usize, virt: usize| {
            let mut d = vec![0u8; virt];
            d[0x40..0x48].copy_from_slice(&(BASE + 0x60).to_le_bytes());
            d[0x48..0x4C].copy_from_slice(&[1, 0, 1, 0]);
            d[0x50..0x58].copy_from_slice(&(BASE + 0x70).to_le_bytes());
            d[0x58..0x5C].copy_from_slice(&[1, 0, 1, 0]);
            d[0x60..0x68].copy_from_slice(&(BASE + at as u64).to_le_bytes());
            d[at + 4..at + 8].copy_from_slice(&0x100u32.to_le_bytes());
            d
        };
        for (at, virt) in [(0xFEE0, 0x1_0200), (0x1_0000, 0x1_0200), (0xFF00, 0x2_0000)] {
            assert_eq!(cut_sequence(&clip(at, virt), virt), None, "0x{at:x} of 0x{virt:x}");
        }
        let why = cut_sequence(&clip(0xFF00, 0x1_0200), 0x1_0200).unwrap();
        assert!(why.starts_with("a sequence (0x120 bytes at 0xff00)") && why.contains("part at 0x10000"), "{why}");
    }

    /// A linear float channel of 3 frames: start 5, then second differences +2 and -1 (zigzag 4 and 1) in lanes 0
    /// and 1, widths 3 (one group): 5, 7, 8.
    #[test]
    fn a_linear_float_channel_sums_its_differences_twice() {
        // header bits: offset (b0 = 4) 0, start (b1 = 4) 5, then the group's width 3 in unary (0001)
        let head: u32 = 5 << 4 | 0b1000 << 8;
        let mut words = vec![0u32, 4 | 4 << 8 | 1 << 16, 1f32.to_bits(), 0f32.to_bits(), head];
        // 8 lanes, one row: lane 0 holds 4 (zigzag +2), lane 1 holds 1 (zigzag -1)
        words.extend([4, 1, 0, 0, 0, 0, 0, 0]);
        words[0] = words.len() as u32;
        assert_eq!(linear_float(&words, 3, 8).unwrap(), vec![5.0, 7.0, 8.0]);
    }

    /// The same with 4 lanes, seven frames: two groups, 3 bits wide and then 2.
    #[test]
    fn a_linear_float_channel_of_four_lanes_has_a_width_every_four_frames() {
        let head: u32 = 5 << 4 | 0b1000 << 8 | 0b100 << 12;
        let mut words = vec![0u32, 4 | 4 << 8 | 1 << 16, 1f32.to_bits(), 0f32.to_bits(), head];
        // zigzag +2, -1, 0, 0 and then, from bit 3, -1, +1
        words.extend([4 | 1 << 3, 1 | 2 << 3, 0, 0]);
        words[0] = words.len() as u32;
        assert_eq!(linear_float(&words, 7, 4).unwrap(), vec![5.0, 7.0, 8.0, 9.0, 10.0, 10.0, 11.0]);
    }

    /// A float kept whole in each frame (type 3) comes before the frame's quantized ones (type 4).
    #[test]
    fn a_raw_float_comes_first_in_each_frame() {
        let mut d = vec![0u8; 0x20];
        d[0x0C] = 12;
        d[0x16] = 2;
        d[0x18] = 8;
        d.extend([8u32.to_le_bytes(), 0.5f32.to_le_bytes(), 1f32.to_le_bytes()].concat());
        for (raw, step) in [(0.1f32, 4u32), (-7.25, 6)] {
            d.extend([raw.to_le_bytes(), step.to_le_bytes()].concat());
        }
        let counts = [0u16, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0];
        let slots = [0u16, 0, 0, 0, 4, 0, 0, 0];
        d.extend(counts.iter().chain(&slots).flat_map(|v| v.to_le_bytes()));
        let s = sequence(&d, 0, 2).unwrap();
        assert_eq!([s[0][0], s[0][4], s[1][0], s[1][4]], [0.1, 3.0, -7.25, 4.0]);
    }
}
