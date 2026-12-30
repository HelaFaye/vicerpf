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

/// One animation of a clip: its frames, duration, tracks (bone, kind, format) and the decoded slots,
/// `frames` rows of 4 x tracks values (NaN where nothing writes).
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
fn sequences(d: &[u8], x: usize) -> Result<Option<Vec<usize>>> {
    let (Some(ps), Some(_)) = (ptr(d, x + 0x40), ptr(d, x + 0x50)) else { return Ok(None) };
    let (ns, ns2, nt, nt2) = (u16_at(d, x + 0x48)?, u16_at(d, x + 0x4A)?, u16_at(d, x + 0x58)?, u16_at(d, x + 0x5A)?);
    Ok((ns == ns2 && nt == nt2 && (1..1000).contains(&ns) && (1..5000).contains(&nt)).then(|| (0..ns as usize).map(|i| ptr(d, ps + 8 * i)).collect()).flatten())
}

/// Where a decoded clip's animations are, found by their shape: (the animation's offset, the offsets of its
/// sequences).
fn heads(d: &[u8]) -> Result<Vec<(usize, Vec<usize>)>> {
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
/// body part's sequences hold more after the lists (+0x04 says how much; root motion, not known).
fn lists_end(d: &[u8], h: usize) -> Result<usize> {
    let (foff, nf, flen) = (u32_at(d, h + 12)? as usize, u16_at(d, h + 0x16)? as usize, u16_at(d, h + 0x18)? as usize);
    let fend = h + 0x20 + foff + nf * flen;
    let lists: usize = (0..11).map(|t| u16_at(d, fend + 2 * t).map(|c| (c as usize).div_ceil(4) * 4)).sum::<Result<_>>()?;
    Ok(fend + 22 + 2 * lists - h - 0x20)
}

/// A sequence written again from `rows` (its frames of 4 x tracks slots): a constant value as a static channel
/// (0 quaternion, 1 vector, 2 float), a changing one as a 16-bit quantized float (4), a changing quaternion's w
/// rebuilt (7). `hdr` is the old sequence's header, kept where its fields are not known (+0x00 among them), and
/// `extra` what the old one held after its lists.
pub(crate) fn write_sequence(hdr: &[u8], extra: &[u8], tracks: &[(u32, u32, u32)], rows: &[Vec<f32>]) -> Result<Vec<u8>> {
    let nf = rows.len();
    ensure!(nf > 0 && hdr.len() == 0x20, "clip: a sequence of no frames");
    let col = |s: usize| -> Result<Vec<f32>> { rows.iter().enumerate().map(|(f, r)| r.get(s).copied().filter(|v| v.is_finite()).with_context(|| format!("clip: slot {s} has no value in frame {f}"))).collect() };
    let flat = |c: &[f32]| c.iter().all(|v| (v - c[0]).abs() < 1e-7);
    let (mut st0, mut st1, mut st2, mut q4, mut t7) = (Vec::new(), Vec::new(), Vec::new(), Vec::<(usize, Vec<f32>)>::new(), Vec::new());
    let mut one = |s: usize, c: Vec<f32>, st2: &mut Vec<(usize, f32)>| if flat(&c) { st2.push((s, c[0])) } else { q4.push((s, c)) };
    for (i, &(_, _, fmt)) in tracks.iter().enumerate() {
        let s = 4 * i;
        match fmt {
            0 => {
                // unit length and w >= 0 (q and -q are one rotation), as a static or rebuilt w needs
                let mut q: Vec<[f32; 4]> = (0..nf).map(|f| [0, 1, 2, 3].map(|c| rows[f].get(s + c).copied().unwrap_or(f32::NAN))).collect();
                for (f, v) in q.iter_mut().enumerate() {
                    let l = v.iter().map(|c| c * c).sum::<f32>().sqrt();
                    ensure!(l.is_finite() && l > 0.0, "clip: track {i} has no rotation in frame {f}");
                    let k = if v[3] < 0.0 { -l } else { l };
                    v.iter_mut().for_each(|c| *c /= k);
                }
                if q.iter().all(|v| v.iter().zip(&q[0]).all(|(a, b)| (a - b).abs() < 1e-7)) {
                    st0.push((s, [q[0][0], q[0][1], q[0][2]]));
                } else {
                    for c in 0..3 {
                        one(s + c, q.iter().map(|v| v[c]).collect(), &mut st2);
                    }
                    t7.push(s + 3);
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
    let lists: [Vec<usize>; 11] = [st0.iter().map(|x| x.0).collect(), st1.iter().map(|x| x.0).collect(), st2.iter().map(|x| x.0).collect(), vec![], q4.iter().map(|x| x.0).collect(), vec![], vec![], t7, vec![], vec![], vec![]];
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
    out[4..8].copy_from_slice(&((n + extra.len()) as u32).to_le_bytes());
    out[12..16].copy_from_slice(&(foff as u32).to_le_bytes());
    out[16..20].copy_from_slice(&((n + 0x20) as u32).to_le_bytes());
    out[0x16..0x18].copy_from_slice(&u16::try_from(nf)?.to_le_bytes());
    out[0x18..0x1A].copy_from_slice(&u16::try_from(flen)?.to_le_bytes());
    // the words of type 5 data: no channel of that type is written
    out[0x1A..0x1C].fill(0);
    out[0x1C..0x1E].copy_from_slice(&u16::try_from(bits)?.to_le_bytes());
    out.extend(data);
    out.extend(extra);
    Ok(out)
}

/// The clip `d` (`virt` bytes of virtual block, then its physical block) with its animations' values replaced
/// by `new` (the same animations, tracks and frames, as `animations` gives them, values changed). A sequence
/// whose values did not change is kept as it is, so an unedited clip gives its own bytes; a changed one is
/// written again (`write_sequence`) at the end of the virtual block and pointed to, and its animation's largest
/// sequence length (+0x34) set.
pub fn replace(d: &[u8], virt: usize, new: &[Animation]) -> Result<Vec<u8>> {
    ensure!(virt <= d.len() && virt % 16 == 0, "clip: a virtual block of {virt} bytes");
    let heads = heads(&d[..virt])?;
    let old = animations(&d[..virt])?;
    ensure!(old.len() == new.len(), "the clip has {} animations, the new values {}", old.len(), new.len());
    let mut v = d[..virt].to_vec();
    let mut put = Vec::new();
    for (((x, seqs), o), n) in heads.iter().zip(&old).zip(new) {
        ensure!(o.tracks == n.tracks && o.frames == n.frames && n.slots.len() == n.frames, "an animation's new values do not have its tracks and frames");
        if o.frames == 0 {
            continue;
        }
        let per = u16_at(d, x + 0x16)? as usize;
        let mut longest = u32_at(d, x + 0x34)? as usize;
        let mut changed = false;
        for (k, &h) in seqs.iter().enumerate() {
            let nf = u16_at(d, h + 0x16)? as usize;
            let rows: Vec<Vec<f32>> = (0..nf).map(|f| n.slots[(k * per + f).min(n.frames - 1)].clone()).collect();
            let same = (0..nf).all(|f| {
                let (a, b) = (&o.slots[(k * per + f).min(o.frames - 1)], &rows[f]);
                a.iter().zip(b).all(|(a, b)| a == b || (a - b).abs() < 1e-4 || (a.is_nan() && b.is_nan()))
            });
            if same {
                continue;
            }
            let end = h + 0x20 + lists_end(d, h)?;
            let extra = d.get(end..h + 0x20 + u32_at(d, h + 4)? as usize).context("clip: a sequence's length runs past the end")?;
            let s = write_sequence(&d[h..h + 0x20], extra, &n.tracks, &rows)?;
            if !changed {
                longest = 0;
                changed = true;
            }
            v.resize(v.len().div_ceil(16) * 16, 0);
            let at = v.len();
            v.extend(&s);
            put.push((at, v.len()));
            let ps = ptr(d, x + 0x40).context("clip: no sequences")?;
            v[ps + 8 * k..ps + 8 * k + 8].copy_from_slice(&(BASE + at as u64).to_le_bytes());
        }
        if changed {
            // every sequence's length, the kept ones included
            for k in 0..seqs.len() {
                let h = ptr(&v, ptr(&v, x + 0x40).unwrap() + 8 * k).context("clip: a sequence pointer")?;
                longest = longest.max(u32_at(&v, h + 4)? as usize + 0x20);
            }
            v[x + 0x34..x + 0x38].copy_from_slice(&(longest as u32).to_le_bytes());
        }
    }
    // the page map has a slot for each memory block of the original (docs/FORMAT.md, Resources): a virtual block
    // that would take one more is padded to a whole 64 KiB, which is one. Without it the game stops at an
    // assert when it loads the clip (0x50046500 in a clip grown from 0x20000 to 0x46540, 2026-12-18)
    // it is also when a sequence would lie across two blocks, which the game gives memory apart
    v.resize(vicerpf_core::write::grown(virt, v.len(), &put), 0);
    v.extend(&d[virt..]);
    Ok(v)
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
fn take_name(name: &str, i: usize) -> String {
    if i == 0 { name.to_string() } else { format!("{}#{name}", i + 1) }
}

/// `glb` (a model with named bone nodes, as `convert` writes it) with `anims` added as a glTF animation named
/// `name`, and more (`2#name`) when they move one bone more than once (`takes`): each bone rotation and
/// translation track of a bone the model has (but the root's and the mover's), the game's axes (z up) turned to
/// glTF's (y up) as `convert` turns the bones, each quaternion kept in the hemisphere of the frame before it.
/// Returns the new file and how many channels went in.
pub fn add_to_glb(glb: &[u8], anims: &[Animation], name: &str) -> Result<(Vec<u8>, usize)> {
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
        let fps = if a.duration > 0.0 && a.frames > 1 { (a.frames - 1) as f32 / a.duration } else { 30.0 };
        let times: Vec<f32> = (0..a.frames).map(|f| f as f32 / fps).collect();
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
pub fn from_glb(glb: &[u8], anims: &mut [Animation], name: &str) -> Result<(usize, Vec<String>)> {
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
            // Blender cuts a name at 63 bytes
            l = by(&|n| n.len() >= 60 && want.starts_with(n));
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
    let floats = |acc: &Value| -> Result<Vec<f32>> {
        let a = &j["accessors"][acc.as_u64().context("an accessor index")? as usize];
        ensure!(a["componentType"] == 5126 && a["sparse"].is_null(), "an animation accessor that is not plain floats");
        let n = a["count"].as_u64().context("an accessor count")? as usize * match a["type"].as_str() { Some("SCALAR") => 1, Some("VEC3") => 3, Some("VEC4") => 4, t => bail!("an animation accessor of type {t:?}") };
        let bv = &j["bufferViews"][a["bufferView"].as_u64().context("an accessor without data")? as usize];
        ensure!(bv["byteStride"].is_null() || bv["byteStride"] == 4 * (n / a["count"].as_u64().unwrap() as usize), "a strided animation accessor");
        let off = bv["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let b = bin.get(off..off + 4 * n).context("an animation accessor past the end of the data")?;
        Ok(b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect())
    };
    let nodes = j["nodes"].as_array().cloned().unwrap_or_default();
    let mut set = std::collections::HashSet::new();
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
        for (at, (a, _)) in anims.iter_mut().zip(&takes).enumerate().filter(|(_, (_, t))| **t == take) {
            let Some(i) = a.tracks.iter().position(|&(b, k, fmt)| b == bone && k == kind && fmt == if n == 4 { 0 } else { 2 }) else { continue };
            ensure!(set.insert((at, i)), "the glTF animation {} sets the {} of {} twice. vicerpf 0.12.0 wrote some clips like that: convert the clip again and edit that file", anim["name"], ch["target"]["path"].as_str().unwrap_or("?"), node["name"]);
            let fps = if a.duration > 0.0 && a.frames > 1 { (a.frames - 1) as f32 / a.duration } else { 30.0 };
            for f in 0..a.frames {
                let t = f as f32 / fps;
                let k = times.partition_point(|&x| x <= t).clamp(1, times.len()) - 1;
                let k1 = (k + 1).min(times.len() - 1);
                let u = if between != "STEP" && k1 > k && times[k1] > times[k] { ((t - times[k]) / (times[k1] - times[k])).clamp(0.0, 1.0) } else { 0.0 };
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
    }
    ensure!(!set.is_empty(), "no channel of the glTF animation is a bone rotation or translation track of this clip");
    Ok((set.len(), missing))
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

/// `convert --clip`: the clip `entry` added to each `.glb` under `out` written since `since`.
pub fn add_to_written(ctx: &crate::Ctx, entry: &str, out: &std::path::Path, since: std::time::SystemTime) -> Result<()> {
    let (a, e) = ctx.open(entry)?;
    let e = e.with_context(|| format!("{entry} is an archive, not a clip"))?;
    let anims = animations(&a.read(&ctx.exe, &e)?)?;
    ensure!(!anims.is_empty(), "{entry} holds no animation vicerpf reads");
    let pf = ctx.exe.platform;
    let name = entry.rsplit(['/', '\\']).next().unwrap_or(entry).trim_end_matches(&pf.ext("cd")).trim_end_matches(&pf.ext("ad")).to_string();
    let mut n = 0;
    for (_, p) in crate::modpack::files(out)? {
        let fresh = std::fs::metadata(&p).and_then(|m| m.modified()).is_ok_and(|t| t >= since);
        if !fresh || !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("glb")) {
            continue;
        }
        let (glb, channels) = add_to_glb(&std::fs::read(&p)?, &anims, &name).with_context(|| p.display().to_string())?;
        crate::put_new(&p, &glb, true)?;
        println!("{}: animation {name}, {channels} channels ({} parts, {:.2} s)", p.display(), anims.len(), anims.iter().map(|a| a.duration).fold(0.0, f32::max));
        n += 1;
    }
    ensure!(n > 0, "no model was written to add {name} to (one that is there is written again with --overwrite)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let s = write_sequence(&hdr, &[], &tracks, &rows).unwrap();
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
        let (glb, n) = add_to_glb(&plain, &[anim()], "walk").unwrap();
        assert_eq!(n, 2);
        let mut back = [anim()];
        back[0].slots.iter_mut().for_each(|r| r[..7].fill(0.5));
        assert_eq!(from_glb(&glb, &mut back, "walk").unwrap(), (2, vec![]));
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
        let (two, n) = add_to_glb(&plain, &[anim(), other()], &long).unwrap();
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
        assert_eq!(from_glb(&two, &mut back, &long).unwrap(), (3, vec![]));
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
        assert_eq!(from_glb(&cut(&two, 0..2), &mut back, &long).unwrap(), (3, vec![]));
        assert!(near(&back[0], &anim()) && near(&back[1], &other()));
        let mut back = blank();
        assert_eq!(from_glb(&cut(&two, 1..2), &mut back, &long).unwrap(), (1, vec![long.clone()]));
        assert!(near(&back[0], &blank()[0]) && near(&back[1], &other()));
        // one animation under another name could be either of the two
        assert!(from_glb(&glb, &mut blank(), &long).is_err());
        // one bone twice in one animation has no way to say which
        let mut twice = anim();
        twice.tracks[1] = twice.tracks[0];
        assert!(add_to_glb(&plain, &[twice], "walk").is_err());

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
        let e = from_glb(&with(&two, &|j| again(&mut j["animations"])), &mut blank(), &long).unwrap_err().to_string();
        assert!(e.contains("2 animations that could be walk"), "{e}");
        let e = from_glb(&with(&glb, &|j| again(&mut j["animations"][0]["channels"])), &mut [anim()], "walk").unwrap_err().to_string();
        assert!(e.contains("sets the rotation of \"skel_a\" twice"), "{e}");
        // the whole name goes before one that is cut
        let both = with(&two, &|j| {
            again(&mut j["animations"]);
            j["animations"][2]["name"] = json!(long[..63]);
            j["animations"][2]["channels"] = json!([]);
        });
        let mut back = blank();
        assert_eq!(from_glb(&both, &mut back, &long).unwrap(), (3, vec![]));
        assert!(near(&back[0], &anim()) && near(&back[1], &other()));
        // half the rate: every second frame lies between two keys
        let half = |step: bool| {
            let mut a = anim();
            a.slots = a.slots.into_iter().step_by(2).collect();
            a.frames = 3;
            let (g, _) = add_to_glb(&plain, &[a], "walk").unwrap();
            let g = with(&g, &|j| if step { j["animations"][0]["samplers"].as_array_mut().unwrap().iter_mut().for_each(|s| s["interpolation"] = json!("STEP")) });
            let mut back = [anim()];
            from_glb(&g, &mut back, "walk").unwrap();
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
        assert_eq!(replace(&d, virt, &anims).unwrap(), d, "unchanged values give the clip's own bytes");
        // the rule `cut_sequence` checks is the game's own: no clip of this archive breaks it
        let (mut clips, mut two) = (0, 0);
        for e in a.entries.iter().filter(|e| e.virt > 0 && ctx.name(e).ends_with(".zcd")) {
            let d = a.read(&ctx.exe, e).unwrap();
            clips += 1;
            two += (e.virt > 0x1_0000 && e.virt % 0x1_0000 != 0) as usize;
            assert_eq!(cut_sequence(&d, e.virt as usize), None, "{}", ctx.name(e));
        }
        println!("{clips} clips read, {two} with a virtual block in two parts");
        assert!(two > 0, "no clip here has two blocks, so the rule was not tried");
        let arm = vicerpf_core::hash::joaat("skel_l_upperarm");
        let i = anims[0].tracks.iter().position(|&(b, k, f)| b == arm && k == ROTATION && f == 0).unwrap();
        let (s, c) = (0.3f32.sin(), 0.3f32.cos());
        for row in anims[0].slots.iter_mut() {
            let q = [row[4 * i], row[4 * i + 1], row[4 * i + 2], row[4 * i + 3]];
            // q turned 0.6 rad about x
            row[4 * i..4 * i + 4].copy_from_slice(&[c * q[0] + s * q[3], c * q[1] + s * q[2], c * q[2] - s * q[1], c * q[3] - s * q[0]]);
        }
        let out = replace(&d, virt, &anims).unwrap();
        let nv = out.len() - (e.size - e.virt) as usize;
        // one memory block as before (a whole 64 KiB): the page map has no slot for a second
        assert!(out.len() > d.len() && nv % 0x1_0000 == 0, "a virtual block of 0x{nv:x}");
        assert_eq!(cut_sequence(&out, nv), None);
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
        let out = replace(&d, virt, &anims).unwrap();
        let nv = out.len() - (e.size - e.virt) as usize;
        let h = heads(&out[..nv]).unwrap()[0].1[0];
        let end = h + 0x20 + u32_at(&out, h + 4).unwrap() as usize;
        println!("0x{virt:x} bytes, then 0x{nv:x} with the sequence at 0x{h:x} to 0x{end:x}");
        assert!(h >= virt && h < end & !0xFFFF && !end.is_multiple_of(0x1_0000), "without padding it would not cross: 0x{h:x} to 0x{end:x}");
        assert_eq!(cut_sequence(&out, nv), None);
        assert_eq!(nv, end.next_multiple_of(0x1_0000), "one block");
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
