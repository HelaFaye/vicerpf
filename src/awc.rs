//! AWC audio to Ogg Opus, without decoding: GTA VI's AWC streams (codec 0x0B) carry Opus packets, which
//! the console's audio processor (xapu) decodes. They go into an Ogg Opus file as they are. Streams of
//! codec 0x00 (16-bit PCM) go into a WAV file. Impulse responses (codec 0x02, stored as blocks of
//! frequencies) are turned back into samples, a WAV file of 32-bit floats. Codec 0x05 is XMA2: its packets
//! go into an XMA file as they are. Another codec is listed and not read.
//!
//! - Header: "ADAT", u32 flags (0xFF00_0001 masked), u32 stream count n, u32 end of the tags; then,
//!   each when its flag is set, one u32 (0x400000), n u16 = each stream's first tag (0x10000), one u32
//!   and n u32 (0x200000); then n u32 = hash (29 bits) | tag count << 29, then the tags. Without the
//!   three flags this is vgmstream's layout (GTA V).
//! - Tag: u64 = type << 56 | size << 28 | offset. 0x55 data, 0x48 music header (blocked data), 0x76
//!   sound header (u32 samples, u32 loop start at +4 (0xFFFFFFFF: none), u16 rate at +8, codec at +0x1C;
//!   for codecs 0x02 and 0x05 the samples are the u32 at +0xC). An Opus sound's count at +0 is over all its
//!   channels (u8 at +0x1D), as its seek table's are; the one at +0xC is per channel.
//!   A PCM sound's data is its samples, mono, as the header's count says (size = samples x 2).
//! - Data: 2 KiB pages of u16 length + Opus packet, until a zero length. Music data is blocks of the
//!   header's block size: per channel { start, pages, skip, samples, 0, 0 } (24 bytes), a u32 per page (its first sample),
//!   padding to 2 KiB, then each channel's pages.

use anyhow::{bail, ensure, Context, Result};

pub(crate) const PAGE: usize = 0x800;

/// A tag: type, size, offset, and where the tag itself is.
type Tag = (u8, usize, usize, usize);
/// Samples at 48 kHz an Opus encoder (libopus) puts ahead of the signal: an AWC's packets decode to
/// this many more samples than its header gives.
pub const PRE_SKIP: u16 = 312;

#[derive(Default)]
pub struct Stream {
    pub hash: u32,
    /// The header's codec byte: 0x0B Opus, 0x00 16-bit PCM, 0x02 impulse response, 0x05 XMA2; another is
    /// not read.
    pub codec: u8,
    /// The header's sample rate (a PCM sound's; an Opus stream decodes at 48 kHz whatever it says).
    pub rate: u16,
    /// A PCM sound's samples, as stored.
    pub pcm: Vec<u8>,
    /// The data of an impulse response (0x02) or an XMA2 sound (0x05), as stored (`kept`).
    pub raw: Vec<u8>,
    pub packets: Vec<Vec<u8>>,
    /// Samples (per channel) the header gives, when it does.
    pub samples: Option<u64>,
    /// A sound: its stream (tag list) in the file; None for a channel of a music stream.
    pub src: Option<usize>,
    /// A channel of a music stream: (its stream's tag list, the channel).
    pub music: Option<(usize, usize)>,
}

fn rd32(d: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(d.get(o..o + 4).context("AWC: read past the end")?.try_into()?))
}
fn rd64(d: &[u8], o: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(d.get(o..o + 8).context("AWC: read past the end")?.try_into()?))
}

/// The packets of one 2 KiB page.
fn page(d: &[u8], out: &mut Vec<Vec<u8>>) {
    let mut o = 0;
    while o + 2 <= d.len() {
        let n = u16::from_le_bytes([d[o], d[o + 1]]) as usize;
        if n == 0 || o + 2 + n > d.len() {
            break;
        }
        out.push(d[o + 2..o + 2 + n].to_vec());
        o += 2 + n;
    }
}

/// Each stream's tags: (hash, [(type, size, offset, where the tag is)]). The header is walked as the
/// game's reader 0x1401107C0 walks it: after 16 bytes, one u32 when flag 0x400000 is set, n u16 (each
/// stream's first tag) when 0x10000 is, one u32 and n u32 when 0x200000 is; then the stream words.
/// In all 71,676 AWC files of the package the stream words' tag counts add up to the tags before the
/// header's end, and with 0x10000 each stream's first tag by them is its u16, so the u16s are not read.
pub(crate) fn tags(d: &[u8]) -> Result<Vec<(u32, Vec<Tag>)>> {
    ensure!(d.starts_with(b"ADAT"), "not an AWC file");
    let flags = rd32(d, 4)?;
    ensure!(flags & 0xFF00_FFFF == 0xFF00_0001, "AWC flags 0x{flags:08X} are not known");
    let (n, end) = (rd32(d, 8)? as usize, rd32(d, 12)? as usize);
    ensure!(n <= end / 4 && end <= d.len(), "AWC header out of range");
    let tag = |o: usize| -> Result<Tag> {
        let v = rd64(d, o)?;
        Ok(((v >> 56) as u8, ((v >> 28) & 0xFFF_FFFF) as usize, (v & 0xFFF_FFFF) as usize, o))
    };
    let mut at = 0x10;
    for (flag, skip) in [(0x40_0000, 4), (0x1_0000, 2 * n), (0x20_0000, 4 + 4 * n)] {
        if flags & flag != 0 {
            at += skip;
        }
    }
    let mut t = at + 4 * n;
    ensure!(t <= end, "AWC tags out of range");
    let mut out = Vec::new();
    for i in 0..n {
        let v = rd32(d, at + 4 * i)?;
        let mut list = Vec::new();
        for _ in 0..v >> 29 {
            list.push(tag(t)?);
            t += 8;
        }
        out.push((v & 0x1FFF_FFFF, list));
    }
    Ok(out)
}

/// The streams of an AWC file: one per sound, or one per channel of a music stream. Opus ones have
/// packets, PCM ones samples, impulse responses and XMA2 ones their data; another codec's stream has none
/// of these (`codec` says which).
pub fn streams(d: &[u8]) -> Result<Vec<Stream>> {
    let mut out = Vec::new();
    for (k, (hash, list)) in tags(d)?.into_iter().enumerate() {
        let find = |ty: u8| list.iter().find(|t| t.0 == ty).copied();
        let Some((_, size, off, _)) = find(0x55) else { continue };
        let data = d.get(off..off + size).context("AWC data out of range")?;
        if let Some((_, _, m, _)) = find(0x48) {
            let (blocks, block, channels) = (rd32(d, m)? as usize, rd32(d, m + 4)? as usize, rd32(d, m + 8)? as usize);
            ensure!(channels > 0 && channels <= 32 && block >= PAGE, "AWC music header out of range");
            let codec = d[m + 0xC + 0xC];
            if codec != 0x0B {
                bail!("AWC codec 0x{codec:02X} is not Opus");
            }
            let mut chans: Vec<Stream> = (0..channels)
                .map(|c| Ok(Stream { hash: rd32(d, m + 0xC + 0x10 * c)?, codec, music: Some((k, c)), ..Default::default() }))
                .collect::<Result<_>>()?;
            let mut read_to = vec![0u64; channels]; // the unit each channel has been read up to
            for b in 0..blocks.max(1) {
                let Some(blk) = data.get(b * block..) else { break };
                let pages: Vec<usize> = (0..channels).map(|c| rd32(blk, 0x18 * c + 4).map(|v| v as usize)).collect::<Result<_>>()?;
                let head = 0x18 * channels + 4 * pages.iter().sum::<usize>();
                let mut at = head.div_ceil(PAGE) * PAGE;
                let mut table = 0x18 * channels; // each page's first unit
                for (c, &np) in pages.iter().enumerate() {
                    let from = chans[c].packets.len();
                    for p in 0..np {
                        let s = at + p * PAGE;
                        page(blk.get(s..s + PAGE).context("AWC page out of range")?, &mut chans[c].packets);
                    }
                    at += np * PAGE;
                    // a page that crosses a block's start is stored in both blocks: its packets before the
                    // unit the channel has been read up to are not taken twice
                    if np > 0 {
                        let mut unit = rd32(blk, table)? as u64;
                        let mut repeated = 0;
                        for p in &chans[c].packets[from..] {
                            repeated += (unit < read_to[c]) as usize;
                            unit += units(p);
                        }
                        chans[c].packets.drain(from..from + repeated);
                        read_to[c] = unit;
                    }
                    table += 4 * np;
                }
            }
            // the header's length (in units: samples times the Opus stream's channels) trims the end
            for (c, s) in chans.iter_mut().enumerate() {
                let per = if s.packets.first().is_some_and(|p| p[0] & 4 != 0) { 2 } else { 1 };
                s.samples = Some(rd32(d, m + 0xC + 0x10 * c + 4)? as u64 / per);
            }
            out.extend(chans);
        } else {
            let (codec, rate, samples) = match find(0x76) {
                Some((_, _, h, _)) => {
                    let codec = *d.get(h + 0x1C).context("AWC header out of range")?;
                    // the first count is of stored values for 0x02 and of whole XMA2 frames for 0x05
                    let (first, second) = (rd32(d, h)? as u64, rd32(d, h + 0xC)? as u64);
                    // and over all channels for 0x0B, where the second is the length of one. A stereo sound
                    // that vicerpf up to 0.17.0 wrote has the length of one in both
                    let count = match codec {
                        0x02 | 0x05 => second,
                        0x0B if second > 0 => second,
                        _ => first,
                    };
                    (codec, u16::from_le_bytes(d.get(h + 8..h + 10).context("AWC header out of range")?.try_into()?), Some(count))
                }
                None => (0x0B, 0, None),
            };
            let mut s = Stream { hash, codec, rate, samples, src: Some(k), ..Default::default() };
            match codec {
                0x0B => data.chunks(PAGE).for_each(|p| page(p, &mut s.packets)),
                0x00 => s.pcm = data.to_vec(),
                0x02 | 0x05 => s.raw = data.to_vec(),
                // no other codec is in the game's files
                _ => {}
            }
            out.push(s);
        }
    }
    Ok(out)
}

/// Whether an AWC file (its header is enough: up to the end the header gives) holds a music stream.
#[cfg(test)]
pub(crate) fn is_music(d: &[u8]) -> Result<bool> {
    Ok(tags(d)?.iter().any(|(_, l)| l.iter().any(|t| t.0 == 0x48)))
}

/// Each stream's (as `streams` gives them) hashes a stream file's name may carry: the one `convert` writes,
/// and for a sound of a file with flag 0x200000 the one builds before 2026-12-02 wrote (that block's u32
/// of its stream), which older mod folders still hold.
pub fn names(d: &[u8]) -> Result<Vec<Vec<u32>>> {
    let (flags, n) = (rd32(d, 4)?, rd32(d, 8)? as usize);
    let block = (flags & 0x20_0000 != 0).then(|| 0x10 + if flags & 0x40_0000 != 0 { 4 } else { 0 } + if flags & 0x1_0000 != 0 { 2 * n } else { 0 });
    Ok(streams(d)?.iter().map(|s| [Some(s.hash), block.zip(s.src).and_then(|(b, k)| rd32(d, b + 4 * k).ok())].into_iter().flatten().collect()).collect())
}

/// Samples at 48 kHz in one Opus packet (RFC 6716 3.1), or None if it is malformed.
fn packet_samples(p: &[u8]) -> Option<u64> {
    let toc = *p.first()?;
    let config = toc >> 3;
    let frame = match config {
        0..=11 => [480, 960, 1920, 2880][(config & 3) as usize],
        12..=15 => [480, 960][(config & 1) as usize],
        _ => [120, 240, 480, 960][(config & 3) as usize],
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => (*p.get(1)? & 0x3F) as u64,
    };
    Some(frame * frames)
}

/// One stream as an Ogg Opus file.
pub fn ogg_opus(s: &Stream) -> Result<Vec<u8>> {
    let first = s.packets.first().context("no Opus packets")?;
    let channels: u8 = if first[0] & 4 != 0 { 2 } else { 1 };
    let mut head = b"OpusHead".to_vec();
    head.push(1);
    head.push(channels);
    head.extend_from_slice(&PRE_SKIP.to_le_bytes());
    head.extend_from_slice(&48_000u32.to_le_bytes());
    head.extend_from_slice(&[0, 0, 0]); // gain, mapping family 0
    let mut tags = b"OpusTags".to_vec();
    let vendor = concat!("vicerpf ", env!("CARGO_PKG_VERSION"));
    tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    tags.extend_from_slice(vendor.as_bytes());
    tags.extend_from_slice(&0u32.to_le_bytes());
    let mut out = Vec::new();
    {
        use ogg::writing::{PacketWriteEndInfo as End, PacketWriter};
        let mut w = PacketWriter::new(&mut out);
        let serial = s.hash;
        w.write_packet(head, serial, End::EndPage, 0)?;
        w.write_packet(tags, serial, End::EndPage, 0)?;
        let total: u64 = s.packets.iter().map(|p| packet_samples(p).unwrap_or(0)).sum();
        // the header's count, when it fits, trims the end
        let end = PRE_SKIP as u64 + s.samples.filter(|&n| n + PRE_SKIP as u64 <= total).unwrap_or(total.saturating_sub(PRE_SKIP as u64));
        let mut pos = 0u64;
        for (i, p) in s.packets.iter().enumerate() {
            pos += packet_samples(p).context("malformed Opus packet")?;
            let last = i + 1 == s.packets.len();
            let gp = if last { end } else { pos.min(end) };
            w.write_packet(p.clone(), serial, if last { End::EndStream } else if i % 50 == 49 { End::EndPage } else { End::NormalPacket }, gp)?;
        }
    }
    Ok(out)
}

/// A PCM stream (codec 0x00) as a WAV file: mono, 16-bit integers.
pub fn wav(s: &Stream) -> Result<Vec<u8>> {
    let (tag, bits) = match s.codec {
        0x00 => (1u16, 16u16),
        c => bail!("AWC codec 0x{c:02X} is not PCM"),
    };
    let rate = s.rate as u32;
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(36 + (s.pcm.len() + s.pcm.len() % 2) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    for v in [16u32, tag as u32 | 1 << 16, rate, rate * bits as u32 / 8, bits as u32 / 8 | (bits as u32) << 16] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(s.pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(&s.pcm);
    out.resize(out.len() + s.pcm.len() % 2, 0); // a chunk of an odd size is followed by a pad byte
    Ok(out)
}

/// Values in a block of an impulse response: the frequencies of as many samples.
const BLOCK: usize = 2048;
/// Bytes of the table after the blocks. It starts with this word.
const TABLE: usize = 8192;
const TABLE_WORD: u32 = 0xFFFF_ACE1;

/// The inverse discrete Fourier transform of `v` (real and imaginary parts; a power of two of them), not scaled.
fn inverse(v: &mut [(f64, f64)]) {
    let n = v.len();
    for i in 1..n {
        let j = i.reverse_bits() >> (usize::BITS - n.trailing_zeros());
        if i < j {
            v.swap(i, j);
        }
    }
    let mut half = 1;
    while half < n {
        for k in 0..half {
            let (sin, cos) = (std::f64::consts::PI * k as f64 / half as f64).sin_cos();
            for a in (k..n).step_by(2 * half) {
                let (x, y) = (v[a], v[a + half]);
                let t = (y.0 * cos - y.1 * sin, y.0 * sin + y.1 * cos);
                v[a] = (x.0 + t.0, x.1 + t.1);
                v[a + half] = (x.0 - t.0, x.1 - t.1);
            }
        }
        half *= 2;
    }
}

/// The 2,048 samples of one block of an impulse response: value 0 is the lowest frequency, value 1 is 0 in
/// every block of the game, then come 1,023 frequencies as real and imaginary part.
fn block_samples(b: &[u8]) -> Vec<f32> {
    let f: Vec<f64> = b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap()) as f64).collect();
    let mut v = vec![(0.0, 0.0); BLOCK];
    v[0].0 = f[0];
    // the upper half mirrors these, so twice the lower half has the same real part
    for k in 1..BLOCK / 2 {
        v[k] = (2.0 * f[2 * k], 2.0 * f[2 * k + 1]);
    }
    inverse(&mut v);
    v.iter().map(|x| (x.0 / BLOCK as f64) as f32).collect()
}

/// The blocks of an impulse response's data, without the table after them.
fn blocks(raw: &[u8]) -> Result<&[u8]> {
    let n = raw.len().saturating_sub(TABLE);
    ensure!(n > 0 && n % (4 * BLOCK) == 0 && rd32(raw, n)? == TABLE_WORD, "an impulse response of {} bytes that is not blocks and a table", raw.len());
    Ok(&raw[..n])
}

/// An impulse response (codec 0x02) as a WAV file: mono, 32-bit floats. Block k has the samples from
/// (k - 1) x 1,024 to (k + 1) x 1,024, so the sound is the second half of each.
fn impulse(s: &Stream) -> Result<Vec<u8>> {
    let mut out: Vec<f32> = blocks(&s.raw)?.chunks_exact(4 * BLOCK).flat_map(|b| block_samples(b).split_off(BLOCK / 2)).collect();
    let n = s.samples.context("an impulse response without a sample count")? as usize;
    ensure!(n <= out.len(), "an impulse response of {n} samples in blocks for {}", out.len());
    out.truncate(n);
    let rate = s.rate as u32;
    let mut w = b"RIFF".to_vec();
    w.extend_from_slice(&(50 + 4 * n as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    for v in [18u32, 3 | 1 << 16, rate, rate * 4, 4 | 32 << 16] {
        w.extend_from_slice(&v.to_le_bytes());
    }
    w.extend_from_slice(&0u16.to_le_bytes()); // nothing more in the format
    w.extend_from_slice(b"fact");
    w.extend_from_slice(&4u32.to_le_bytes());
    w.extend_from_slice(&(n as u32).to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(4 * n as u32).to_le_bytes());
    out.iter().for_each(|v| w.extend_from_slice(&v.to_le_bytes()));
    Ok(w)
}

/// An XMA2 sound (codec 0x05) as an XMA file (RIFF, format 0x0166): mono, its packets as they are.
fn xma(s: &Stream) -> Result<Vec<u8>> {
    ensure!(!s.raw.is_empty() && s.raw.len() % PAGE == 0, "an XMA2 sound of {} bytes, which is not whole packets", s.raw.len());
    // a packet starts with its count of frames (6 bits), each of 512 samples
    let whole = s.raw.chunks(PAGE).map(|p| (p[0] >> 2) as u32 * 512).sum::<u32>();
    let n = s.samples.context("an XMA2 sound without a sample count")? as u32;
    let (rate, size) = (s.rate as u32, s.raw.len() as u32);
    let mut w = b"RIFF".to_vec();
    w.extend_from_slice(&(72 + size).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    for v in [52u32, 0x166 | 1 << 16, rate, rate * 2, 2 | 16 << 16] {
        w.extend_from_slice(&v.to_le_bytes());
    }
    w.extend_from_slice(&34u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // streams
    // speakers (the middle one), samples of whole frames, bytes per block, first sample and count played, loop start, length
    for v in [4, whole, PAGE as u32, 0, n, 0, 0] {
        w.extend_from_slice(&v.to_le_bytes());
    }
    w.extend_from_slice(&[0, 4]); // loop count, version of the encoder
    w.extend_from_slice(&((size / PAGE as u32) as u16).to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&size.to_le_bytes());
    w.extend_from_slice(&s.raw);
    Ok(w)
}

/// The file of a sound that is read and not replaced, with its extension: an impulse response's WAV or an
/// XMA2 sound's XMA.
pub fn kept(s: &Stream) -> Result<(&'static str, Vec<u8>)> {
    match s.codec {
        0x02 => Ok(("wav", impulse(s)?)),
        0x05 => Ok(("xma", xma(s)?)),
        c => bail!("AWC codec 0x{c:02X} is not an impulse response or XMA2"),
    }
}

/// A WAV file's (format tag, channels, rate, bits, data). Only the plain `fmt ` and `data` chunks are read.
/// The extensible form (tag 0xFFFE) gives the tag of its sub-format.
fn read_wav(b: &[u8]) -> Result<(u16, u16, u32, u16, &[u8])> {
    ensure!(b.len() >= 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WAVE", "not a WAV file");
    let (mut fmt, mut at) = (None, 12);
    while at + 8 <= b.len() {
        let size = rd32(b, at + 4)? as usize;
        let body = b.get(at + 8..(at + 8 + size).min(b.len())).context("WAV: a chunk past the end")?;
        let tag = |body: &[u8]| match u16::from_le_bytes([body[0], body[1]]) {
            0xFFFE if body.len() >= 26 => u16::from_le_bytes([body[24], body[25]]),
            t => t,
        };
        match &b[at..at + 4] {
            b"fmt " if body.len() >= 16 => fmt = Some((tag(body), u16::from_le_bytes([body[2], body[3]]), rd32(body, 4)?, u16::from_le_bytes([body[14], body[15]]))),
            b"data" => {
                let (tag, channels, rate, bits) = fmt.context("WAV: no fmt chunk before the data")?;
                return Ok((tag, channels, rate, bits, body));
            }
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    bail!("WAV: no data chunk")
}

/// The packets, the samples per channel (pre-skip removed, from the last granule position) and the
/// channel count of an Ogg Opus file.
pub fn read_ogg(bytes: &[u8]) -> Result<(Vec<Vec<u8>>, u64, u8)> {
    const AGAIN: &str = "export the sound again as one Ogg Opus stream";
    let bad = || format!("not one whole Ogg Opus stream (cut short, damaged, or streams chained): {AGAIN}");
    let mut r = ogg::PacketReader::new(std::io::Cursor::new(bytes));
    let head = r.read_packet().with_context(bad)?.with_context(|| format!("an empty file: {AGAIN}"))?;
    ensure!(head.data.starts_with(b"OpusHead") && head.data.len() >= 19, "not an Ogg Opus file (Vorbis, or another codec): {AGAIN}");
    let (channels, pre_skip) = (head.data[9], u16::from_le_bytes([head.data[10], head.data[11]]));
    // An AWC stream has no place for a pre-skip (its sound header gives samples, loop start, rate and codec):
    // its packets are read with libopus's 312, so another one would move the sound
    ensure!(
        pre_skip == PRE_SKIP,
        "its pre-skip is {pre_skip} samples, and an AWC stream is read with {PRE_SKIP}, so the sound would move by {} samples: encode it with libopus's default application and frames of 10 ms or more (ffmpeg -c:a libopus, without -application lowdelay)",
        PRE_SKIP.abs_diff(pre_skip)
    );
    let tags = r.read_packet().with_context(bad)?.with_context(|| format!("no OpusTags: {AGAIN}"))?;
    ensure!(tags.data.starts_with(b"OpusTags"), "no OpusTags: {AGAIN}");
    let (mut packets, mut end) = (Vec::new(), 0);
    while let Some(p) = r.read_packet().with_context(bad)? {
        end = p.absgp_page();
        packets.push(p.data);
    }
    ensure!(!packets.is_empty(), "no audio packets: {AGAIN}");
    Ok((packets, end.saturating_sub(pre_skip as u64), channels))
}

/// Packets in 2 KiB pages (u16 length + packet, a page ending where the next packet does not fit),
/// and the seek table (tag 0xA3): each page's first unit (`units`), then the last packet's.
pub(crate) fn paged(packets: &[Vec<u8>]) -> Result<(Vec<u8>, Vec<u32>)> {
    let (mut data, mut table, mut at, mut used) = (Vec::new(), Vec::new(), 0u64, PAGE);
    for p in packets {
        ensure!(!p.is_empty() && p.len() + 4 <= PAGE, "an Opus packet of {} bytes does not fit a page", p.len());
        if used + 2 + p.len() + 2 > PAGE {
            data.resize(data.len().next_multiple_of(PAGE), 0);
            table.push(at as u32);
            used = 0;
        }
        data.extend_from_slice(&(p.len() as u16).to_le_bytes());
        data.extend_from_slice(p);
        used += 2 + p.len();
        packet_samples(p).context("malformed Opus packet")?;
        at += units(p);
    }
    data.resize(data.len().next_multiple_of(PAGE), 0);
    table.push((at - packets.last().map_or(0, |p| units(p))) as u32);
    Ok((data, table))
}

/// New bytes for tags, by the tag's own place in the header.
type Repl = std::collections::BTreeMap<usize, Vec<u8>>;

/// `d` (a file whose tags' bytes may have been edited in place) laid out again with `repl`'s bytes for
/// their tags, so that no replaced byte remains. As the game's own files have it (every AWC file of the
/// package, `every_awc_layout`): the header, then each tag's bytes in the order of their offsets, the
/// first at the header's end and each after the one before, up to the padding that puts it where the
/// original has it, and nothing after the last. That padding is kept as the original has it: the
/// smallest alignment of 2, 4, 16 and 2048 that puts the original's offset after the end of the extent
/// before it (an even offset where they touched), but no less than what its kind always has (`aligned`),
/// else the gap itself (seen: 8 bytes before 57,859 tags 0x5C). A replacement of the same size therefore
/// gives the original's offsets and length.
fn relayout(d: &[u8], all: &[(u32, Vec<Tag>)], repl: &Repl) -> Result<Vec<u8>> {
    let end = rd32(d, 12)? as usize;
    let tl: Vec<(Tag, usize, bool)> = all.iter().flat_map(|(_, l)| l.iter().map(|t| (*t, t.3, false))).collect();
    lay(d, d.get(..end).context("AWC header out of range")?.to_vec(), &tl, repl)
}

/// The alignment each tag's bytes have in every file of the package (`every_awc_layout`), by the tag's place
/// in the header: 16 for a music stream's data (3,781) and a PCM sound's (19), 2 KiB for a sound's of codec
/// 0x02 or 0x05 (2,045), 4 for 0xBD (all but 22 of 648,937), 0x5A and 0xD9, and 2 for the rest. Where the
/// extents touch, the offsets alone don't show it.
fn aligned(d: &[u8]) -> Result<std::collections::BTreeMap<usize, usize>> {
    let mut m = std::collections::BTreeMap::new();
    for (_, l) in tags(d)? {
        let codec = l.iter().find(|t| t.0 == 0x76 && t.1 > 0x1C).and_then(|t| d.get(t.2 + 0x1C));
        let data = match codec {
            _ if l.iter().any(|t| t.0 == 0x48) => 16,
            Some(0) => 16,
            Some(2 | 5) => PAGE,
            _ => 2,
        };
        m.extend(l.iter().map(|t| (t.3, if t.0 == 0x55 { data } else if matches!(t.0, 0xBD | 0x5A | 0xD9) { 4 } else { 2 })));
    }
    Ok(m)
}

/// `relayout` with a new header `out`: each tag of `tags` is (the tag in `d`, its place in `out`, new). A new
/// tag is a copy of `d`'s and goes after the rest (its data at a 2 KiB page, as the package's sounds have it).
fn lay(d: &[u8], mut out: Vec<u8>, tags: &[(Tag, usize, bool)], repl: &Repl) -> Result<Vec<u8>> {
    let mut was = rd32(d, 12)? as usize;
    let least = aligned(d)?;
    // flag 0x400000's u32 (at 0x10) is where the part the game loads ends: the end of one tag's bytes, in
    // all 47 flagged banks of 400 sampled, the rest streamed. It moves with that tag.
    let (loaded, mut loaded_now) = (if rd32(d, 4)? & 0x40_0000 != 0 { Some(rd32(d, 0x10)? as usize) } else { None }, None);
    let mut ex: Vec<&(Tag, usize, bool)> = tags.iter().filter(|x| !x.2 && x.0 .1 > 0).collect();
    ex.sort_by_key(|x| (x.0 .2, x.0 .3));
    // a replaced tag that had no bytes goes last, and a new one
    let extra = tags.iter().filter(|x| if x.2 { x.0 .1 > 0 } else { x.0 .1 == 0 && repl.get(&x.0 .3).is_some_and(|b| !b.is_empty()) });
    // each tag: where the original has it (None: after the rest) and where it goes
    for (old, &(t, place, new)) in ex.into_iter().map(|x| (Some(x.0 .2), x)).chain(extra.map(|x| (None, x))) {
        let bytes = match repl.get(&t.3).filter(|_| !new) {
            Some(b) => b.as_slice(),
            None => d.get(t.2..t.2 + t.1).context("AWC tag out of range")?,
        };
        let at = out.len();
        let own = least.get(&t.3).copied().unwrap_or(2);
        let off = match old {
            Some(o) => {
                ensure!(o >= was, "AWC tags overlap, so the file cannot be laid out again");
                let a = [2usize, 4, 16, 2048].into_iter().find(|&a| was.next_multiple_of(a) == o);
                let gap = o - was;
                was = o + t.1;
                let own = if o % own == 0 { own } else { 1 };
                a.map_or((at + gap).next_multiple_of(own), |a| at.next_multiple_of(a.max(own)))
            }
            None => at.next_multiple_of(if new && t.0 == 0x55 { PAGE } else { own }),
        };
        ensure!(bytes.len() < 1 << 28 && off < 1 << 28, "the AWC file would pass 256 MiB");
        out.resize(off, 0);
        out.extend_from_slice(bytes);
        if old.is_some_and(|o| Some(o + t.1) == loaded) {
            loaded_now = Some(out.len());
        }
        let v = (t.0 as u64) << 56 | (bytes.len() as u64) << 28 | off as u64;
        out[place..place + 8].copy_from_slice(&v.to_le_bytes());
    }
    if let Some(x) = loaded_now {
        out[0x10..0x14].copy_from_slice(&(x as u32).to_le_bytes());
    }
    Ok(out)
}

/// The name64 of the audio metadata entry that lists the loaded banks' sizes
/// (`audio.rpf/core.metadata.rpf/85428c98e5b4a8a6`).
pub const BANK_TABLE: u64 = 0x8542_8C98_E5B4_A8A6;

/// The hash the bank table gives a bank: the joaat of `<pack>/<bank>`, as `core.resident/hud` for
/// `audio.rpf/sfx/core.resident.rpf/hud.awc`.
pub fn bank_hash(pack: &str, bank: &str) -> u32 {
    let strip = |s: &'static str, x: &str| -> String { x.strip_suffix(s).unwrap_or(x).to_string() };
    vicerpf_core::hash::joaat(&format!("{}/{}", strip(".rpf", pack), strip(".awc", bank)))
}

/// The sounds of the AWC that entry `e` holds, from its header alone. None if it is something else, or packed.
pub(crate) fn sounds_in(a: &vicerpf_core::rpf::Archive, e: &vicerpf_core::rpf::Entry) -> Option<Vec<u32>> {
    if !e.chunks.is_empty() || e.cipher.is_some() || e.stored < 16 {
        return None;
    }
    let head = a.src.read_at(a.base + e.offset, 16).ok().filter(|h| h.starts_with(b"ADAT"))?;
    let d = a.src.read_at(a.base + e.offset, (rd32(&head, 12).ok()? as u64).min(e.size) as usize).ok()?;
    Some(tags(&d).ok()?.iter().map(|t| t.0).collect())
}

/// How many of the bank table's records give bank `hash` at `size` bytes: none for a bank the game streams.
/// The table (`meta`) keeps two records per loaded bank (746 banks, 234 of them twice; every value matches
/// its bank in the package): { hash, size, loaded, header, slot, 4 } and { header, size, hash, 0,
/// min(size, loaded + header), slot, 0, 0, ?, 0xAAAAAAAA, 0 }, where loaded is flag 0x400000's u32 (else the
/// size) and header the header's end rounded up to 2 KiB. Such a bank must keep its size. In the twelfth
/// launch the game read 229 banks of core.resident.rpf but not the one a sound had been added to, with the
/// table as it was; in the thirteenth, with the bank's records set to its new sizes, the game read the
/// table and then hung at start. Where the banks' memory is sized was not found.
pub fn listed(meta: &[u8], hash: u32, size: usize) -> usize {
    let at = |o: usize| meta.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let size = Some(size as u32);
    (8..=meta.len().saturating_sub(24))
        .step_by(4)
        .filter(|&o| at(o) == Some(hash) && ((at(o + 4) == size && at(o + 20) == Some(4)) || (at(o - 4) == size && at(o + 4) == Some(0) && at(o + 28) == Some(0xAAAA_AAAA))))
        .count()
}

/// The hash a new stream named `name` takes: its 8 hex digits, else the joaat of the name in 29 bits, as
/// the streams' hashes are.
pub fn stream_hash(name: &str) -> u32 {
    match u32::from_str_radix(name, 16) {
        Ok(h) if name.len() == 8 => h & 0x1FFF_FFFF,
        _ => vicerpf_core::hash::joaat(name) & 0x1FFF_FFFF,
    }
}

/// `d` with one more sound, `hash`: a copy of sound stream `like` (its tags and their bytes), whose sound is
/// then replaced as any other's (`import`, at the index this returns). It goes where its hash sorts, as
/// all 71,676 banks of the package keep their streams in the order of their hashes
/// (`every_awc_header_reads_as_the_games_reader_walks_it`).
/// Flag 0x10000's table gets its first tag; flag 0x200000's block a 0 for it (what that block's values
/// are is not known; the music stream's is 0, and sounds whose data changed keep theirs and play).
pub fn add(d: &[u8], like: usize, hash: u32) -> Result<(Vec<u8>, usize)> {
    let all = tags(d)?;
    let k = streams(d)?.get(like).and_then(|s| s.src).with_context(|| format!("stream {like} is not a sound, so it cannot be copied"))?;
    ensure!(hash != 0 && hash >> 29 == 0, "a stream hash is 29 bits and not 0, not {hash:08x}");
    ensure!(all.iter().all(|s| s.0 != hash), "the file already has a stream {hash:08x}");
    let (flags, n, end) = (rd32(d, 4)?, all.len(), rd32(d, 12)? as usize);
    let pos = all.iter().position(|s| s.0 > hash).unwrap_or(n);
    let mut list: Vec<(u32, Vec<(Tag, bool)>)> = all.iter().map(|(h, l)| (*h, l.iter().map(|t| (*t, false)).collect())).collect();
    list.insert(pos, (hash, all[k].1.iter().map(|t| (*t, true)).collect()));
    let mut head = d[..0x10].to_vec();
    head[8..12].copy_from_slice(&(n as u32 + 1).to_le_bytes());
    let mut a = 0x10;
    if flags & 0x40_0000 != 0 {
        head.extend_from_slice(&d[a..a + 4]);
        a += 4;
    }
    if flags & 0x1_0000 != 0 {
        let mut first = 0;
        for (_, l) in &list {
            ensure!(first <= u16::MAX as usize, "the AWC file would have too many tags");
            head.extend_from_slice(&(first as u16).to_le_bytes());
            first += l.len();
        }
        a += 2 * n;
    }
    if flags & 0x20_0000 != 0 {
        let mut v: Vec<&[u8]> = (0..=n).map(|i| &d[a + 4 * i..a + 4 * i + 4]).collect();
        v.insert(pos + 1, &[0; 4]);
        v.into_iter().for_each(|x| head.extend_from_slice(x));
        a += 4 + 4 * n;
    }
    for (h, l) in &list {
        head.extend_from_slice(&(h | (l.len() as u32) << 29).to_le_bytes());
    }
    let mut tl = Vec::new();
    for (_, l) in &list {
        for &(t, new) in l {
            tl.push((t, head.len(), new));
            head.extend_from_slice(&d[t.3..t.3 + 8]);
        }
    }
    // what lies between the tags and the header's end, as it was
    head.extend_from_slice(&d[a + 4 * n + 8 * all.iter().map(|s| s.1.len()).sum::<usize>()..end]);
    let len = head.len() as u32;
    head[12..16].copy_from_slice(&len.to_le_bytes());
    let out = lay(d, head, &tl, &Repl::new())?;
    let i = streams(&out)?.iter().position(|s| s.hash == hash && s.src.is_some()).context("the new stream does not read")?;
    Ok((out, i))
}

/// Units the seek tables, music tables and a sound's first count are in: samples times the channels of
/// the Opus stream.
fn units(p: &[u8]) -> u64 {
    packet_samples(p).unwrap_or(0) * if p.first().is_some_and(|t| t & 4 != 0) { 2 } else { 1 }
}

/// Packets into 2 KiB pages, each page with the units before it.
fn pages(packets: &[Vec<u8>]) -> Result<Vec<(Vec<u8>, u64)>> {
    let mut out: Vec<(Vec<u8>, u64)> = Vec::new();
    let mut at = 0;
    for p in packets {
        ensure!(!p.is_empty() && p.len() + 4 <= PAGE, "an Opus packet of {} bytes does not fit a page", p.len());
        if out.last().is_none_or(|(pg, _)| pg.len() + 2 + p.len() + 2 > PAGE) {
            out.push((Vec::with_capacity(PAGE), at));
        }
        let pg = &mut out.last_mut().unwrap().0;
        pg.extend_from_slice(&(p.len() as u16).to_le_bytes());
        pg.extend_from_slice(p);
        at += units(p);
    }
    for (pg, _) in &mut out {
        pg.resize(PAGE, 0);
    }
    Ok(out)
}

/// A music stream's data from each channel's packets: blocks of `block` bytes (the last cut to its
/// pages), each taking as many packets from every channel as fit: per channel { -1, pages, 0, units,
/// 0, 0 }, each page's first unit, padding to 2 KiB, then each channel's pages. Also each block's
/// first unit (tag 0xA3).
fn music_data(chans: &[Vec<Vec<u8>>], block: usize) -> Result<(Vec<u8>, Vec<u32>)> {
    let ch = chans.len();
    let (mut pos, mut at) = (vec![0usize; ch], vec![0u64; ch]);
    let (mut data, mut a3) = (Vec::new(), Vec::new());
    let layout = |pos: &[usize], k: usize| -> Result<Vec<Vec<(Vec<u8>, u64)>>> {
        (0..ch).map(|c| pages(&chans[c][pos[c]..(pos[c] + k).min(chans[c].len())])).collect()
    };
    let size = |l: &[Vec<(Vec<u8>, u64)>]| {
        let n: usize = l.iter().map(Vec::len).sum();
        (0x18 * ch + 4 * n).next_multiple_of(PAGE) + n * PAGE
    };
    while (0..ch).any(|c| pos[c] < chans[c].len()) {
        let most = (0..ch).map(|c| chans[c].len() - pos[c]).max().unwrap();
        // the most packets per channel that fit the block
        let (mut lo, mut hi) = (1, most);
        ensure!(size(&layout(&pos, 1)?) < block, "one packet per channel does not fit a {block}-byte block");
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if size(&layout(&pos, mid)?) < block { lo = mid } else { hi = mid - 1 }
        }
        let l = layout(&pos, lo)?;
        let mut blk = Vec::with_capacity(block);
        for (c, ps) in l.iter().enumerate() {
            let n = (pos[c] + lo).min(chans[c].len()) - pos[c];
            let mut u: u64 = chans[c][pos[c]..pos[c] + n].iter().map(|p| units(p)).sum();
            // a channel's last block does not count its last packet (as a sound's seek table)
            if n > 0 && pos[c] + n == chans[c].len() {
                u -= units(&chans[c][pos[c] + n - 1]);
            }
            for v in [u32::MAX, ps.len() as u32, 0, u as u32, 0, 0] {
                blk.extend_from_slice(&v.to_le_bytes());
            }
        }
        for (c, ps) in l.iter().enumerate() {
            for (_, first) in ps {
                blk.extend_from_slice(&((at[c] + first) as u32).to_le_bytes());
            }
        }
        blk.resize(blk.len().next_multiple_of(PAGE), 0);
        for ps in &l {
            for (pg, _) in ps {
                blk.extend_from_slice(pg);
            }
        }
        a3.push(at[0] as u32);
        for c in 0..ch {
            let n = (pos[c] + lo).min(chans[c].len()) - pos[c];
            at[c] += chans[c][pos[c]..pos[c] + n].iter().map(|p| units(p)).sum::<u64>();
            pos[c] += n;
        }
        if (0..ch).any(|c| pos[c] < chans[c].len()) {
            blk.resize(block, 0);
        }
        data.extend_from_slice(&blk);
    }
    Ok((data, a3))
}

/// `d` with music channels replaced: the stream at tag list `k` laid out again (data, block table,
/// header block count and per-channel lengths); `edits` are (channel, packets, samples per channel).
fn import_music(out: &mut Vec<u8>, repl: &mut Repl, d: &[u8], list: &[Tag], chans: Vec<Vec<Vec<u8>>>, edits: &[(usize, u64)]) -> Result<()> {
    let find = |ty: u8| list.iter().find(|t| t.0 == ty).copied();
    let (_, _, m, _) = find(0x48).context("not a music stream")?;
    let block = rd32(d, m + 4)? as usize;
    let (data, a3) = music_data(&chans, block)?;
    repl.insert(find(0x55).unwrap().3, data);
    if let Some(t) = find(0xA3) {
        repl.insert(t.3, a3.iter().flat_map(|v| v.to_le_bytes()).collect());
    }
    out[m..m + 4].copy_from_slice(&(a3.len() as u32).to_le_bytes());
    for &(c, samples) in edits {
        let stereo = chans[c].first().is_some_and(|p| p[0] & 4 != 0);
        let u = samples * if stereo { 2 } else { 1 };
        ensure!(u <= u32::MAX as u64, "channel {c} is too long");
        let r = m + 0xC + 0x10 * c + 4;
        out[r..r + 4].copy_from_slice(&(u as u32).to_le_bytes());
    }
    Ok(())
}

/// `d` with streams replaced: (index in `streams`, Ogg Opus file; a WAV file for a PCM stream, whose
/// samples and rate then follow the file, 16-bit and mono). A sound's new pages, seek table and peak list
/// replace the old ones and its format header (0x76) gets the new sample count; a music stream (one or
/// more channels replaced) is laid out again, block by block (`music_data`). Then the whole file is laid
/// out again (`relayout`), so that no replaced byte stays in it. Streams whose packets and length are
/// unchanged are left alone.
/// shortcut: an Opus sound's peak levels (0x36, one u16 per 4096 samples) are the old ones, cut or
/// extended with the last, not measured: that needs an Opus decoder. A PCM sound's are measured
/// (`pcm_peaks`).
pub fn import(d: &[u8], edits: &[(usize, Vec<u8>)]) -> Result<Vec<u8>> {
    let all = tags(d)?;
    let ss = streams(d)?;
    let mut out = d.to_vec();
    let mut repl = Repl::new();
    let mut music: std::collections::BTreeMap<usize, Vec<(usize, Vec<Vec<u8>>, u64)>> = Default::default();
    let stereo = |p: &[Vec<u8>]| p.first().is_some_and(|p| p[0] & 4 != 0);
    for (i, file) in edits {
        let s = ss.get(*i).with_context(|| format!("there is no stream {i}"))?;
        let is_wav = file.starts_with(b"RIFF");
        if s.codec == 0x00 {
            const WAV: &str = "save it as a 16-bit PCM mono WAV";
            ensure!(is_wav, "stream {i} is PCM (16-bit, mono) and the file is not a WAV file: {WAV}");
            let (tag, channels, rate, bits, data) = read_wav(file).map_err(|e| anyhow::anyhow!("{e}: {WAV}"))?;
            let kind = match tag {
                1 => format!("{bits}-bit PCM"),
                3 => format!("{bits}-bit float"),
                t => format!("of format {t}, not PCM"),
            };
            ensure!((tag, bits) == (1, 16), "stream {i}: the WAV is {kind}, the stream 16-bit PCM: {WAV}");
            ensure!(channels == 1, "stream {i}: the WAV has {channels} channels, the stream 1: {WAV}");
            ensure!(rate <= u16::MAX as u32, "stream {i}: a sample rate of {rate} does not fit the header");
            let samples = data.len() as u64 / 2;
            ensure!(samples > 0 && samples <= u32::MAX as u64, "stream {i}: the WAV holds {samples} samples");
            let data = &data[..samples as usize * 2];
            if data == s.pcm && rate == s.rate as u32 {
                continue;
            }
            let list = &all[s.src.context("stream without tags")?].1;
            let find = |ty: u8| list.iter().find(|t| t.0 == ty).copied();
            let ((_, _, h, _), data_tag) = (find(0x76).context("stream without a sound header")?, find(0x55).context("stream without data")?);
            repl.insert(data_tag.3, data.to_vec());
            out[h..h + 4].copy_from_slice(&(samples as u32).to_le_bytes());
            out[h + 0xC..h + 0x10].copy_from_slice(&(samples as u32).to_le_bytes());
            out[h + 8..h + 10].copy_from_slice(&(rate as u16).to_le_bytes());
            // a loop start past the new end is none (0xFFFFFFFF, and 0xFFFF in the u16 at +0x16 that repeats it)
            let loop_start = rd32(&out, h + 4)?;
            if loop_start != u32::MAX && loop_start as u64 >= samples {
                out[h + 4..h + 8].copy_from_slice(&u32::MAX.to_le_bytes());
                out[h + 0x16..h + 0x18].copy_from_slice(&u16::MAX.to_le_bytes());
            }
            if let Some(t) = find(0x36) {
                repl.insert(t.3, pcm_peaks(data));
            }
            continue;
        }
        // an impulse response's or XMA2 sound's own file, not edited, changes nothing
        if kept(s).is_ok_and(|(_, f)| f == *file) {
            continue;
        }
        ensure!(s.codec == 0x0B, "stream {i} is codec 0x{:02X}, which vicerpf reads at most, so it cannot be replaced", s.codec);
        ensure!(!is_wav, "stream {i} is Opus: it is replaced by an .opus file, not a .wav one");
        let (packets, samples, channels) = read_ogg(file)?;
        if packets == s.packets && Some(samples) == s.samples {
            continue;
        }
        ensure!(stereo(&packets) == stereo(&s.packets), "stream {i}: {channels} channel(s), it has {}", if stereo(&s.packets) { 2 } else { 1 });
        if let Some((k, c)) = s.music {
            music.entry(k).or_default().push((c, packets, samples));
            continue;
        }
        let k = s.src.context("stream without tags")?;
        let ch: usize = if stereo(&packets) { 2 } else { 1 };
        ensure!(samples * ch as u64 <= u32::MAX as u64, "stream {i} is too long");
        let (data, table) = paged(&packets)?;
        let list = &all[k].1;
        let find = |ty: u8| list.iter().find(|t| t.0 == ty).copied();
        repl.insert(find(0x55).unwrap().3, data);
        if let Some(t) = find(0xA3) {
            repl.insert(t.3, table.iter().flat_map(|v| v.to_le_bytes()).collect());
        }
        if let Some(t) = find(0x36) {
            // measured again from the new sound, as for a PCM one: decoded, the pre-skip left out, the louder channel.
            // The game drops new speech wherever the old peaks are 0: issue #14's dropouts were these, not 0xB2
            let pcm = crate::sound::decode_opus(&packets, ch).with_context(|| format!("stream {i}: decoding it to measure its peaks"))?;
            let mono: Vec<u8> = pcm.chunks_exact(ch).skip(PRE_SKIP as usize).take(samples as usize).flat_map(|f| (f.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0).min(i16::MAX as u16) as i16).to_le_bytes()).collect();
            repl.insert(t.3, pcm_peaks(&mono));
        }
        if let Some(t) = find(0xB2) {
            // measured again from the new sound, so the records match it. They do not decide what is heard: old
            // records caused no dropouts in scripted speech (issue #14), and ambient speech played the same with
            // every record at -100 dB (V35)
            let heard = |p: &[Vec<u8>], n: u64| -> Result<Vec<i16>> {
                let pcm = crate::sound::decode_opus(p, ch).with_context(|| format!("stream {i}: decoding it to measure its loudness"))?;
                Ok(pcm.into_iter().skip(PRE_SKIP as usize * ch).take(n as usize * ch).collect())
            };
            let old = heard(&s.packets, s.samples.unwrap_or(u64::MAX))?;
            repl.insert(t.3, loudness(&d[t.2..t.2 + t.1], &old, &heard(&packets, samples)?, ch, samples));
        }
        if let Some((_, _, h, _)) = find(0x76) {
            out[h..h + 4].copy_from_slice(&((samples * ch as u64) as u32).to_le_bytes());
            out[h + 0xC..h + 0x10].copy_from_slice(&(samples as u32).to_le_bytes());
        }
    }
    for (k, edits) in music {
        let mut chans: Vec<Vec<Vec<u8>>> = ss.iter().filter(|s| s.music.is_some_and(|m| m.0 == k)).map(|s| s.packets.clone()).collect();
        let mut lens = Vec::new();
        for (c, packets, samples) in edits {
            chans[c] = packets;
            lens.push((c, samples));
        }
        import_music(&mut out, &mut repl, d, &all[k].1, chans, &lens)?;
    }
    if repl.is_empty() {
        return Ok(out);
    }
    relayout(&out, &all, &repl)
}

/// Samples from one loudness record to the next, and the samples one record measures (400 ms).
const LOUDNESS_STEP: usize = 4800;
const LOUDNESS_WINDOW: usize = 19_200;
/// BS.1770's absolute gate, in LUFS: the level of a window at or below it, silence included.
const GATE_LUFS: f64 = -70.0;
/// BS.1770's K-weighting at 48 kHz, its high shelf then its high pass, as [b0, b1, b2, a1, a2].
const SHELF: [f64; 5] = [1.53512485958697, -2.69169618940638, 1.19839281085285, -1.69065929318241, 0.73248077421585];
const HIGH_PASS: [f64; 5] = [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621];

/// The K-weighted energy of `pcm` (interleaved, `ch` channels, each weighing 1) up to each sample frame.
fn k_energy(pcm: &[i16], ch: usize) -> Vec<f64> {
    let frames = pcm.len() / ch;
    let mut energy = vec![0.0f64; frames + 1];
    for c in 0..ch {
        let (mut x1, mut x2, mut y1, mut y2, mut z1, mut z2, mut w1, mut w2) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let mut sum = 0.0;
        for (t, s) in pcm.iter().skip(c).step_by(ch).take(frames).enumerate() {
            let x0 = f64::from(*s) / 32768.0;
            let y0 = SHELF[0] * x0 + SHELF[1] * x1 + SHELF[2] * x2 - SHELF[3] * y1 - SHELF[4] * y2;
            (x2, x1, y2, y1) = (x1, x0, y1, y0);
            let w0 = HIGH_PASS[0] * y0 + HIGH_PASS[1] * z1 + HIGH_PASS[2] * z2 - HIGH_PASS[3] * w1 - HIGH_PASS[4] * w2;
            (z2, z1, w2, w1) = (z1, y0, w1, w0);
            sum += w0 * w0;
            energy[t + 1] += sum;
        }
    }
    energy
}

/// BS.1770 momentary loudness, in LUFS, of the 400 ms from sample frame `start`.
fn momentary(energy: &[f64], start: usize) -> f64 {
    let frames = energy.len() - 1;
    let (a, b) = (start.min(frames), (start + LOUDNESS_WINDOW).min(frames));
    let mean = (energy[b] - energy[a]) / LOUDNESS_WINDOW as f64;
    if mean > 0.0 { (-0.691 + 10.0 * mean.log10()).max(GATE_LUFS) } else { GATE_LUFS }
}

/// An Opus sound's loudness records (tag 0xB2) for its new samples: {u32 sample, f32 level} for each
/// 400 ms window from every 4800th sample that fits the sound, as the game's own are. The level is
/// BS.1770's momentary loudness plus how far the old records sat from it on the old sound (their
/// median over the windows that have sound): each stream's records sit a distance of their own from
/// BS.1770 (-25 to -2.5 dB on the story pack's speech), and this lands within 2 to 3 dB of them.
fn loudness(old_records: &[u8], old: &[i16], new: &[i16], ch: usize, samples: u64) -> Vec<u8> {
    let before = k_energy(old, ch);
    let records: Vec<(usize, f64)> = old_records.chunks_exact(8)
        .map(|r| (u32::from_le_bytes([r[0], r[1], r[2], r[3]]) as usize, f64::from(f32::from_le_bytes([r[4], r[5], r[6], r[7]]))))
        .collect();
    let mut sound: Vec<f64> = records.iter().map(|&(at, level)| (level, momentary(&before, at)))
        .filter(|&(level, measured)| level.is_finite() && level > -200.0 && measured > -60.0)
        .map(|(level, measured)| level - measured).collect();
    if sound.is_empty() {
        sound = records.iter().map(|&(at, level)| level - momentary(&before, at)).filter(|d| d.is_finite()).collect();
    }
    sound.sort_by(f64::total_cmp);
    let offset = sound.get(sound.len() / 2).copied().unwrap_or(0.0);
    let after = k_energy(new, ch);
    // a sound shorter than one window still gets one record at 0, as the game's short sounds have
    let n = (samples as usize).checked_sub(LOUDNESS_WINDOW).map_or(1, |rest| rest / LOUDNESS_STEP + 1);
    (0..n).flat_map(|i| {
        let at = i * LOUDNESS_STEP;
        (at as u32).to_le_bytes().into_iter().chain(((momentary(&after, at) + offset) as f32).to_le_bytes())
    }).collect()
}

/// A PCM sound's peak levels (tag 0x36): one u16 for each 4096 samples after the first block, up to
/// floor(samples / 4096) - 1 of them (as in all 4 PCM sounds of the package that have the tag), each
/// twice the largest absolute sample of the block after the one before it. The originals' values are
/// that within 2 of 65535 (8 of the 13 values equal): the game's own measure is not known more exactly.
fn pcm_peaks(data: &[u8]) -> Vec<u8> {
    let x: Vec<i32> = data.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]]) as i32).collect();
    (1..x.len() / 4096).flat_map(|k| (x[k * 4096..(k + 1) * 4096].iter().map(|v| v.unsigned_abs() * 2).max().unwrap_or(0).min(0xFFFF) as u16).to_le_bytes()).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// With VICERPF_AWC_FILES (AWC files, separated by ;): each Opus sound's loudness records, measured again
    /// from its own samples, land near the game's own (the median difference per sound under 3 dB).
    #[test]
    #[ignore]
    fn loudness_records_measured_again_land_near_the_games() {
        let Some(files) = std::env::var_os("VICERPF_AWC_FILES") else { return };
        let (mut n, mut near, mut worst) = (0, 0, 0.0f64);
        for f in files.to_string_lossy().split(';') {
            let d = std::fs::read(f).unwrap();
            let all = tags(&d).unwrap();
            for s in streams(&d).unwrap() {
                let (Some(k), None, Some(samples)) = (s.src, s.music, s.samples) else { continue };
                let Some(t) = all[k].1.iter().find(|t| t.0 == 0xB2).copied() else { continue };
                let ch = if s.packets.first().is_some_and(|p| p[0] & 4 != 0) { 2 } else { 1 };
                let Ok(pcm) = crate::sound::decode_opus(&s.packets, ch) else { continue };
                let pcm: Vec<i16> = pcm.into_iter().skip(PRE_SKIP as usize * ch).take(samples as usize * ch).collect();
                let rec = &d[t.2..t.2 + t.1];
                let again = loudness(rec, &pcm, &pcm, ch, samples);
                let level = |b: &[u8]| -> Vec<f64> { b.chunks_exact(8).map(|r| f64::from(f32::from_le_bytes(r[4..8].try_into().unwrap()))).collect() };
                let mut diff: Vec<f64> = level(rec).iter().zip(level(&again)).filter(|(a, _)| a.is_finite() && **a > -60.0).map(|(a, b)| (a - b).abs()).collect();
                if diff.is_empty() {
                    continue;
                }
                diff.sort_by(f64::total_cmp);
                let m = diff[diff.len() / 2];
                n += 1;
                near += (m < 3.0) as usize;
                worst = worst.max(m);
            }
        }
        println!("{near} of {n} sounds within 3 dB (median per sound), the worst {worst:.2} dB");
        assert!(n > 0 && near * 10 >= n * 9, "{near} of {n}");
    }

    #[test]
    fn loudness_records_follow_the_new_sound_at_the_old_offset() {
        // 1 s of a 1 kHz tone at two levels: the old sound with records 10 dB under BS.1770, the new one louder
        let tone = |amp: f64, n: usize| -> Vec<i16> { (0..n).map(|i| (amp * (i as f64 * std::f64::consts::TAU * 1000.0 / 48000.0).sin()) as i16).collect() };
        let (old, new) = (tone(3000.0, 48_000), tone(12_000.0, 48_000));
        let e = k_energy(&old, 1);
        let rec: Vec<u8> = (0..7).flat_map(|i| ((i * LOUDNESS_STEP) as u32).to_le_bytes().into_iter().chain(((momentary(&e, i * LOUDNESS_STEP) - 10.0) as f32).to_le_bytes())).collect();
        let out = loudness(&rec, &old, &new, 1, 48_000);
        // (48000 - 19200) / 4800 + 1 records, each at its sample, 10 dB under the new sound's own measure
        assert_eq!(out.len(), 7 * 8);
        let after = k_energy(&new, 1);
        for (i, r) in out.chunks_exact(8).enumerate() {
            assert_eq!(u32::from_le_bytes(r[..4].try_into().unwrap()) as usize, i * LOUDNESS_STEP);
            let level = f32::from_le_bytes(r[4..].try_into().unwrap()) as f64;
            assert!((level - (momentary(&after, i * LOUDNESS_STEP) - 10.0)).abs() < 0.01, "record {i}: {level}");
        }
        // four times the amplitude is 12 dB more
        let first = |b: &[u8]| f32::from_le_bytes(b[4..8].try_into().unwrap());
        assert!((first(&out) - first(&rec) - 12.04).abs() < 0.1);
        // a sound shorter than one window keeps one record, at 0
        let short = loudness(&rec, &old, &new[..17_600], 1, 17_600);
        assert_eq!(short.len(), 8);
        assert_eq!(&short[..4], &[0, 0, 0, 0]);
    }

    /// With VICERPF_AWC_FILES (AWC files, separated by ;): each one-channel music stream's packets laid
    /// out again give its own data and block table, byte for byte; a multi-channel one's read back.
    #[test]
    #[ignore]
    fn music_lays_out_as_the_game_does() {
        let Some(files) = std::env::var_os("VICERPF_AWC_FILES") else { return };
        let mut n = 0;
        for f in files.to_string_lossy().split(';') {
            let d = std::fs::read(f).unwrap();
            let all = tags(&d).unwrap();
            let ss = streams(&d).unwrap();
            for (k, (_, list)) in all.iter().enumerate() {
                let find = |ty: u8| list.iter().find(|t| t.0 == ty).copied();
                let (Some((_, _, m, _)), Some((_, size, off, _))) = (find(0x48), find(0x55)) else { continue };
                let chans: Vec<Vec<Vec<u8>>> = ss.iter().filter(|s| s.music.is_some_and(|x| x.0 == k)).map(|s| s.packets.clone()).collect();
                if chans.len() > 1 {
                    // no packet is read twice: a channel is as long as its header says, plus the encoder's
                    // delay and padding
                    for (c, p) in chans.iter().enumerate() {
                        let (read, header) = (p.iter().map(|p| units(p)).sum::<u64>(), rd32(&d, m + 0xC + 0x10 * c + 4).unwrap() as u64);
                        assert!(read >= header && read - header < 4 * units(&p[0]), "{f}: stream {k} channel {c}: {read} units read, {header} in the header");
                    }
                    // the game repeats a page that crosses a block's start (with a skip); vicerpf
                    // starts each block on a packet instead: the same packets read back
                    let (mut out, mut repl) = (d.clone(), Repl::new());
                    import_music(&mut out, &mut repl, &d, list, chans.clone(), &[]).unwrap();
                    let out = relayout(&out, &all, &repl).unwrap();
                    let back: Vec<Vec<Vec<u8>>> = streams(&out).unwrap().into_iter().filter(|s| s.music.is_some_and(|x| x.0 == k)).map(|s| s.packets).collect();
                    assert!(back == chans, "{f}: stream {k} packets");
                    n += 1;
                    continue;
                }
                let (data, a3) = music_data(&chans, rd32(&d, m + 4).unwrap() as usize).unwrap();
                if data.len() != size {
                    let blk = rd32(&d, m + 4).unwrap() as usize;
                    let recs = |x: &[u8]| (0..x.len().div_ceil(blk)).map(|b| (rd32(x, b * blk + 4).unwrap(), rd32(x, b * blk + 12).unwrap())).collect::<Vec<_>>();
                    eprintln!("ours {:?} a3 {:?}\nstored {:?}", recs(&data), a3, recs(&d[off..off + size]));
                }
                assert_eq!(data.len(), size, "{f}: stream {k} size");
                if let Some(i) = (0..size).find(|&i| data[i] != d[off + i]) {
                    eprintln!("first difference at 0x{i:x}: ours {:02x?} stored {:02x?}", &data[i.saturating_sub(8)..(i + 24).min(size)], &d[off + i.saturating_sub(8)..off + (i + 24).min(size)]);
                }
                assert!(data == d[off..off + size], "{f}: stream {k} data");
                if let Some((_, s, o, _)) = find(0xA3) {
                    let orig: Vec<u32> = d[o..o + s].chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
                    assert_eq!(a3, orig, "{f}: stream {k} block table");
                }
                n += 1;
            }
        }
        eprintln!("{n} music streams laid out as stored");
        assert!(n > 0);
    }

    /// Every AWC header of the package (VICERPF_GAME_DIR; the header bytes of each untyped entry
    /// alone): walked as the game's reader 0x1401107C0 walks it, the stream counts account for every
    /// tag before the header's end (and with bit 16 each stream's first tag is its u16), and `tags`
    /// gives the same ids and tags. Prints, per flags value: files, read the same, same tags (ids
    /// aside), accounted for.
    #[test]
    #[ignore]
    fn every_awc_header_reads_as_the_games_reader_walks_it() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let mut seen = std::collections::BTreeMap::<u32, [usize; 5]>::new();
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.chunks.is_empty() && e.cipher.is_none() && e.stored >= 16) {
                let head = a.src.read_at(a.base + e.offset, 16).unwrap();
                if !head.starts_with(b"ADAT") {
                    continue;
                }
                let d = a.src.read_at(a.base + e.offset, (rd32(&head, 12).unwrap() as u64).min(e.size) as usize).unwrap();
                let (flags, n) = (rd32(&d, 4).unwrap(), rd32(&d, 8).unwrap() as usize);
                // the game's walk: each stream's (id, where its tags are), and whether it accounts for them
                let walk = || -> Option<(Vec<(u32, Vec<usize>)>, bool)> {
                    let mut at = 0x10 + if flags & 0x40_0000 != 0 { 4 } else { 0 };
                    let starts = if flags & 0x1_0000 != 0 { Some((0..n).map(|i| d.get(at + 2 * i..at + 2 * i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))).collect::<Option<Vec<u16>>>()?) } else { None };
                    at += if starts.is_some() { 2 * n } else { 0 } + if flags & 0x20_0000 != 0 { 4 + 4 * n } else { 0 };
                    let first = at + 4 * n;
                    let (mut out, mut run, mut firsts) = (Vec::new(), 0, Vec::new());
                    for i in 0..n {
                        let w = rd32(&d, at + 4 * i).ok()?;
                        firsts.push(run as u16);
                        out.push((w & 0x1FFF_FFFF, (run..run + (w >> 29) as usize).map(|k| first + 8 * k).collect()));
                        run += (w >> 29) as usize;
                    }
                    Some((out, first + 8 * run == d.len() && starts.is_none_or(|s| s == firsts)))
                };
                let (game, accounted) = walk().unwrap_or_default();
                let ours: Option<Vec<(u32, Vec<usize>)>> = tags(&d).ok().map(|t| t.into_iter().map(|(h, l)| (h, l.iter().map(|x| x.3).collect())).collect());
                let s = seen.entry(flags).or_default();
                s[0] += 1;
                s[1] += (ours.as_ref() == Some(&game)) as usize;
                s[2] += ours.is_some_and(|o| o.iter().map(|x| &x.1).eq(game.iter().map(|x| &x.1))) as usize;
                s[3] += accounted as usize;
                // the streams in the order of their hashes, which `add` keeps (4 banks of audio.rpf have a hash twice,
                // one after the other)
                s[4] += game.windows(2).all(|w| w[0].0 <= w[1].0) as usize;
            }
        }
        for (flags, s) in &seen {
            println!("flags 0x{flags:08X}: {} files, {} read the same, {} with the same tags, {} accounted for, {} sorted by hash", s[0], s[1], s[2], s[3], s[4]);
        }
        println!("{} AWC files", seen.values().map(|s| s[0]).sum::<usize>());
        assert!(!seen.is_empty() && seen.values().all(|s| s[0] == s[1] && s[0] == s[3] && s[0] == s[4]));
    }

    /// Every AWC file of the package (VICERPF_GAME_DIR; the header and the format headers of each
    /// untyped entry alone): per codec byte, the files and streams, in sound or music form, and the sample
    /// rates. Prints a table and one example entry per codec and form.
    #[test]
    #[ignore]
    fn every_awc_codec() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        // (codec, music) -> (files, streams, rates -> streams, first example)
        let mut seen = std::collections::BTreeMap::<(u8, bool), (usize, usize, std::collections::BTreeMap<u16, usize>, String)>::new();
        let mut files = 0;
        // per PCM codec: streams, data size = samples x width, first 4 KiB reads as samples (16-bit LE smoother than BE; floats finite)
        let mut pcm = std::collections::BTreeMap::<u8, [usize; 3]>::new();
        let mut tagsets = std::collections::BTreeMap::<(u8, Vec<u8>), usize>::new();
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.chunks.is_empty() && e.cipher.is_none() && e.stored >= 16) {
                let head = a.src.read_at(a.base + e.offset, 16).unwrap();
                if !head.starts_with(b"ADAT") {
                    continue;
                }
                let d = a.src.read_at(a.base + e.offset, (rd32(&head, 12).unwrap() as u64).min(e.size) as usize).unwrap();
                files += 1;
                let mut here = std::collections::BTreeSet::new();
                for (_, list) in tags(&d).unwrap() {
                    let find = |ty: u8| list.iter().find(|t| t.0 == ty).copied();
                    let (key, rate) = if let Some((_, _, m, _)) = find(0x48) {
                        let h = a.src.read_at(a.base + e.offset + m as u64, 0x1C).unwrap();
                        ((h[0xC + 0xC], true), u16::from_le_bytes([h[0xC + 0xA], h[0xC + 0xB]]))
                    } else if let Some((_, _, o, _)) = find(0x76) {
                        let h = a.src.read_at(a.base + e.offset + o as u64, 0x20).unwrap();
                        let codec = h[0x1C];
                        if let (0 | 2, Some((_, size, off, _))) = (codec, find(0x55)) {
                            // bytes per sample, and whether the first 4 KiB reads as samples of that form
                            let width = if codec == 0 { 2 } else { 4 };
                            let n = size.min(4096) / width;
                            let b = a.src.read_at(a.base + e.offset + off as u64, n * width).unwrap();
                            let rough = |v: &[f64]| v.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (v.iter().map(|x| x.abs()).sum::<f64>() + 1e-9);
                            let ok = if codec == 0 {
                                let le: Vec<f64> = b.chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f64).collect();
                                let be: Vec<f64> = b.chunks(2).map(|c| i16::from_be_bytes([c[0], c[1]]) as f64).collect();
                                rough(&le) < rough(&be)
                            } else {
                                b.chunks(4).all(|c| f32::from_le_bytes(c.try_into().unwrap()).is_finite())
                            };
                            let t = pcm.entry(codec).or_default();
                            t[0] += 1;
                            t[1] += (size == rd32(&h, 0).unwrap_or(0) as usize * width) as usize;
                            t[2] += ok as usize;
                            tagsets.entry((codec, list.iter().map(|t| t.0).collect::<Vec<u8>>())).and_modify(|n| *n += 1).or_insert(1usize);
                        }
                        ((codec, false), u16::from_le_bytes([h[8], h[9]]))
                    } else {
                        continue;
                    };
                    let s = seen.entry(key).or_insert_with(|| (0, 0, Default::default(), format!("{}/{:016x}", a.label, e.name)));
                    s.1 += 1;
                    *s.2.entry(rate).or_default() += 1;
                    here.insert(key);
                }
                for k in here {
                    seen.get_mut(&k).unwrap().0 += 1;
                }
            }
        }
        for ((codec, music), (f, s, rates, ex)) in &seen {
            println!("codec 0x{codec:02X} {}: {f} files, {s} streams, rates {rates:?}, e.g. {ex}", if *music { "music" } else { "sound" });
        }
        for (c, t) in &pcm {
            println!("codec 0x{c:02X}: {} streams, {} with data size = samples x {} bytes, {} read as samples", t[0], t[1], if *c == 0 { 2 } else { 4 }, t[2]);
        }
        for ((c, tys), n) in &tagsets {
            println!("codec 0x{c:02X} tags {tys:02x?}: {n} streams");
        }
        println!("{files} AWC files");
        assert!(!seen.is_empty());
    }

    /// Every AWC file of the package (VICERPF_GAME_DIR): how the game lays its data out. The extents of
    /// all tags (those of some bytes) sorted by offset, each against the end of the one before: the
    /// first against the header's end, a gap other than the padding to an even offset, the order of the
    /// extents against the order of the tags in the header (tag by tag, stream by stream), the types in
    /// the order of the data, the file's end against the last extent. One pass over the headers.
    #[test]
    #[ignore]
    fn every_awc_layout() {
        use std::collections::BTreeMap;
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let mut c = BTreeMap::<String, usize>::new();
        let mut bump = |k: String| *c.entry(k).or_default() += 1;
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.chunks.is_empty() && e.cipher.is_none() && e.stored >= 16) {
                let head = a.src.read_at(a.base + e.offset, 16).unwrap();
                if !head.starts_with(b"ADAT") {
                    continue;
                }
                let d = a.src.read_at(a.base + e.offset, (rd32(&head, 12).unwrap() as u64).min(e.size) as usize).unwrap();
                let Ok(all) = tags(&d) else { continue };
                let end = rd32(&d, 12).unwrap() as usize;
                // (offset, size, type) of every tag of some bytes, in the header's order
                let header: Vec<(usize, usize, u8)> = all.iter().flat_map(|(_, l)| l.iter().map(|t| (t.2, t.1, t.0))).filter(|t| t.1 > 0).collect();
                let mut ex = header.clone();
                ex.sort();
                bump(format!("files: extents in the header's order {}", ex == header));
                bump(format!("files: two extents at one offset {}", ex.windows(2).any(|w| w[0].0 == w[1].0)));
                bump(format!("files: first extent at the header's end {}", ex.first().is_some_and(|t| t.0 == end)));
                let mut prev = end;
                for t in &ex {
                    let gap = t.0 as i64 - prev as i64;
                    let rule = t.0 == prev.next_multiple_of(2);
                    if !rule {
                        bump(format!("extents not at the previous end rounded up to even: tag 0x{:02X}, gap {}", t.2, gap.clamp(-1, 16)));
                    }
                    bump(format!("extents at the previous end rounded up to even {rule}"));
                    prev = prev.max(t.0 + t.1);
                }
                // each extent's smallest alignment (of 2, 4, 16, 2048) that puts it where it is, and the
                // largest its offset has; a data tag by its stream's form
                let form = |data_at: usize| -> String {
                    all.iter().find(|(_, l)| l.iter().any(|t| t.2 == data_at && t.0 == 0x55)).map_or("?".into(), |(_, l)| match (l.iter().find(|t| t.0 == 0x48), l.iter().find(|t| t.0 == 0x76)) {
                        (Some(_), _) => "music".into(),
                        (_, Some(h)) => format!("sound codec 0x{:02X}", a.src.read_at(a.base + e.offset + h.2 as u64 + 0x1C, 1).map_or(0xFF, |b| b[0])),
                        _ => "?".into(),
                    })
                };
                let mut prev = end;
                for t in &ex {
                    let need = [2, 4, 16, 2048].into_iter().find(|&a| t.0 == prev.next_multiple_of(a));
                    let what = if t.2 == 0x55 { format!("0x55 of a {}", form(t.0)) } else { format!("0x{:02X}", t.2) };
                    bump(format!("alignment {}: {what}", need.map_or("none of 2 4 16 2048".to_string(), |a| a.to_string())));
                    let own = [2048, 16, 4, 2, 1].into_iter().find(|&a| t.0 % a == 0).unwrap();
                    bump(format!("offset a multiple of {own} and no more: {what}"));
                    prev = prev.max(t.0 + t.1);
                }
            }
        }
        let mut v: Vec<_> = c.iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(*x.1));
        for (k, n) in v.iter().take(120) {
            println!("{n:>9}  {k}");
        }
        assert!(!c.is_empty());
    }

    /// Every AWC file of the package of at most 8 MiB (VICERPF_GAME_DIR): all its tags' bytes given back
    /// to `relayout` as replacements give the file's own bytes, in every file; and the PCM sounds' peak
    /// levels as `pcm_peaks` measures them against the stored ones. Prints the counts.
    #[test]
    #[ignore]
    fn relayout_gives_back_the_games_own_files() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (mut files, mut same, mut peaks, mut exact, mut worst) = (0, 0, 0, 0, 0i64);
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.chunks.is_empty() && e.cipher.is_none() && e.stored >= 16 && e.size <= 8 << 20) {
                let Ok(d) = a.src.read_at(a.base + e.offset, e.size as usize) else { continue };
                if !d.starts_with(b"ADAT") {
                    continue;
                }
                let Ok(all) = tags(&d) else { continue };
                files += 1;
                let repl: Repl = all.iter().flat_map(|(_, l)| l.iter()).filter(|t| t.1 > 0).map(|t| (t.3, d[t.2..t.2 + t.1].to_vec())).collect();
                match relayout(&d, &all, &repl) {
                    Ok(o) if o == d => same += 1,
                    Ok(_) => eprintln!("{}/{:016x}: laid out differently", a.label, e.name),
                    Err(err) => eprintln!("{}/{:016x}: {err:#}", a.label, e.name),
                }
                for s in streams(&d).unwrap().iter().filter(|s| s.codec == 0) {
                    let list = &all[s.src.unwrap()].1;
                    let Some(t) = list.iter().find(|t| t.0 == 0x36) else { continue };
                    let (mine, theirs) = (pcm_peaks(&s.pcm), &d[t.2..t.2 + t.1]);
                    for (m, g) in mine.chunks(2).zip(theirs.chunks(2)) {
                        let diff = u16::from_le_bytes([m[0], m[1]]) as i64 - u16::from_le_bytes([g[0], g[1]]) as i64;
                        peaks += 1;
                        exact += (diff == 0) as usize;
                        worst = worst.max(diff.abs());
                    }
                    assert_eq!(mine.len(), theirs.len(), "the peak count");
                }
            }
        }
        println!("{files} AWC files of up to 8 MiB, {same} laid out again as stored; {peaks} PCM peak values, {exact} the same as stored, the largest difference {worst}");
        assert!(files > 0 && same == files);
    }

    /// Every Opus sound of the package (VICERPF_GAME_DIR; the files of up to 64 MiB): its count at +0 is the
    /// one at +0xC times its channels, the byte at +0x1D gives the channels its packets have, and a stereo
    /// one's seek table is what `paged` makes of its packets. Prints also what its loudness records count in.
    #[test]
    #[ignore]
    fn every_opus_sound_counts_as_we_write_it() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let mut n = [[0usize; 4]; 2]; // mono, stereo: sounds, counts right, byte right, seek table right
        let mut steps = std::collections::BTreeMap::<(bool, u32), usize>::new();
        let mut last = [[0usize; 2]; 2]; // sounds with records, the count of records that the length per channel gives
        let mut odd = 0;
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.chunks.is_empty() && e.cipher.is_none() && e.stored >= 16) {
                let read = |at: usize, n: usize| a.src.read_at(a.base + e.offset + at as u64, n).unwrap();
                let head = read(0, 16);
                if !head.starts_with(b"ADAT") {
                    continue;
                }
                let d = read(0, (rd32(&head, 12).unwrap() as u64).min(e.size) as usize);
                for (hash, list) in tags(&d).unwrap() {
                    let find = |ty: u8| list.iter().find(|t| t.0 == ty).copied();
                    let (Some(f), Some(x)) = (find(0x76), find(0x55)) else { continue };
                    let h = read(f.2, 0x20);
                    if h[0x1C] != 0x0B {
                        continue;
                    }
                    let st = read(x.2, 3)[2] & 4 != 0;
                    let ch = 1 + st as u32;
                    let (first, second) = (rd32(&h, 0).unwrap(), rd32(&h, 0xC).unwrap());
                    let c = &mut n[st as usize];
                    c[0] += 1;
                    c[1] += (first == second * ch) as usize;
                    c[2] += (h[0x1D] as u32 == ch) as usize;
                    if (first != second * ch || h[0x1D] as u32 != ch) && odd < 12 {
                        odd += 1;
                        println!("{}/{:016x} {hash:08x}: {first}, {second}, {ch} channel(s), byte {}", a.label, e.name, h[0x1D]);
                    }
                    if st {
                        let mut packets = Vec::new();
                        read(x.2, x.1).chunks(PAGE).for_each(|p| page(p, &mut packets));
                        let table = paged(&packets).unwrap().1;
                        c[3] += find(0xA3).is_some_and(|t| read(t.2, t.1) == table.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()) as usize;
                    }
                    if let Some(t) = find(0xB2).filter(|t| t.1 >= 16 && (st || n[0][0] % 50 == 0)) {
                        let r = read(t.2, 16);
                        *steps.entry((st, rd32(&r, 8).unwrap() - rd32(&r, 0).unwrap())).or_default() += 1;
                        last[st as usize][0] += 1;
                        last[st as usize][1] += (t.1 / 8 == (second as usize).checked_sub(LOUDNESS_WINDOW).map_or(1, |r| r / LOUDNESS_STEP + 1)) as usize;
                    }
                }
            }
        }
        println!("[sounds, counts, channel byte, seek table (stereo alone)]: mono {:?}, stereo {:?}", n[0], n[1]);
        println!("loudness records, (stereo, step) -> sounds: {steps:?}; [sounds, as many records as the length per channel gives]: mono {:?}, stereo {:?}", last[0], last[1]);
        assert!(n[1][0] > 0);
    }

    /// The kinds of Opus packets (the first byte's config, 0 to 31) in every sound of the package (VICERPF_GAME_DIR; the
    /// files of up to 64 MiB), and in the ones vicerpf writes of them at half loudness: every fifth sound of the banks the game loads whole
    /// in the old sound's pages, those and every thousandth of the others at the encoder's own bitrate. Prints also how
    /// many sounds of the banks loaded whole have neither peaks (0x36) nor loudness (0xB2). Those banks are found by
    /// their names, so it needs a name list too (VICERPF_NAMES).
    #[test]
    #[ignore]
    fn the_opus_packets_written_are_of_the_game_s_kinds() {
        use crate::sound::{for_stream, of_stream, wav16};
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        ctx.names = crate::Names::load(crate::Names::default_path()).unwrap();
        let all = ctx.archives(&dir).unwrap();
        let table = all.iter().find_map(|a| a.entries.iter().find(|e| e.name == BANK_TABLE).map(|e| a.read(&ctx.exe, e).unwrap())).unwrap();
        let mut kinds = [[0usize; 32]; 4]; // packets: the game's, those in banks loaded whole, written to fit, written at the own bitrate
        let mut codes = [0usize; 4]; // the game's packets by frames in them
        let (mut banks, mut sounds, mut bare, mut seen, mut made) = (0, 0, 0, 0usize, 0);
        let mut low = Vec::new();
        for a in &all {
            for e in a.entries.iter().filter(|e| e.chunks.is_empty() && e.cipher.is_none() && e.stored >= 16) {
                let read = |at: usize, n: usize| a.src.read_at(a.base + e.offset + at as u64, n).unwrap();
                let head = read(0, 16);
                if !head.starts_with(b"ADAT") {
                    continue;
                }
                let name = ctx.name(e);
                let whole = listed(&table, bank_hash(a.label.rsplit('/').next().unwrap(), &name), e.size as usize) > 0;
                banks += whole as usize;
                let d = read(0, (rd32(&head, 12).unwrap() as u64).min(e.size) as usize);
                let mut pick = Vec::new();
                for (k, (_, list)) in tags(&d).unwrap().iter().enumerate() {
                    let find = |ty: u8| list.iter().find(|t| t.0 == ty).copied();
                    let (Some(f), Some(x)) = (find(0x76), find(0x55)) else { continue };
                    if whole {
                        sounds += 1;
                        bare += (find(0x36).is_none() && find(0xB2).is_none()) as usize;
                    }
                    if read(f.2, 0x20)[0x1C] != 0x0B {
                        continue;
                    }
                    let mut packets = Vec::new();
                    read(x.2, x.1).chunks(PAGE).for_each(|p| page(p, &mut packets));
                    for p in &packets {
                        kinds[0][p[0] as usize >> 3] += 1;
                        codes[p[0] as usize & 3] += 1;
                        kinds[1][p[0] as usize >> 3] += whole as usize;
                    }
                    seen += 1;
                    if e.size < 32 << 20 && seen % if whole { 5 } else { 1000 } == 0 {
                        pick.push(k);
                    }
                }
                if pick.is_empty() {
                    continue;
                }
                let ss = streams(&a.read(&ctx.exe, e).unwrap()).unwrap();
                for s in pick.iter().filter_map(|&k| ss.get(k)).filter(|s| s.codec == 0x0B && s.music.is_none()) {
                    let mut p = of_stream(s).unwrap();
                    p.samples.iter_mut().for_each(|v| *v *= 0.5);
                    made += 1;
                    for (to, keep) in [(2, true), (3, false)].into_iter().filter(|t| whole || !t.1) {
                        let packets = read_ogg(&for_stream(s, "wav", wav16(&p), keep).unwrap()).unwrap().0;
                        for q in &packets {
                            kinds[to][q[0] as usize >> 3] += 1;
                        }
                        let odd = packets.iter().filter(|q| q[0] >> 3 != 31).count();
                        if odd > 0 && low.len() < 60 {
                            let size = |v: &[Vec<u8>]| v.iter().map(|q| q.len()).sum::<usize>() * 400 / v.len();
                            low.push(format!("{name} {:08x} keep {keep}: {odd} of {} packets, the game's {} bits a second, ours {}", s.hash, packets.len(), size(&s.packets), size(&packets)));
                        }
                    }
                }
            }
        }
        let show = |k: &[usize; 32]| k.iter().enumerate().filter(|c| *c.1 > 0).map(|(i, n)| format!("{i}: {n}")).collect::<Vec<_>>().join(", ");
        println!("KINDS game {} | in banks loaded whole {} | codes {codes:?} | {seen} sounds", show(&kinds[0]), show(&kinds[1]));
        println!("KINDS written to fit {} | at the own bitrate {} | {made} sounds", show(&kinds[2]), show(&kinds[3]));
        println!("KINDS banks loaded whole {banks}, their sounds {sounds}, with neither tag {bare}");
        low.iter().for_each(|l| println!("LOW {l}"));
        assert!(banks > 0, "no bank of the bank table has a name in the list");
        for i in 0..32 {
            assert!(kinds[1][i] > 0 || kinds[2][i] == 0, "config {i} is written to fit, and no sound of a bank loaded whole has it");
            assert!(kinds[0][i] > 0 || kinds[3][i] == 0, "config {i} is written, and no sound of the game has it");
        }
    }

    /// A pack of sounds (vgmstream layout): (codec, samples, rate, data) each, headers at 0x100, data from 0x800.
    pub(crate) fn pack(sounds: &[(u8, u32, u16, Vec<u8>)]) -> Vec<u8> {
        let n = sounds.len();
        let mut offs = vec![0x800usize];
        for s in sounds {
            offs.push((offs.last().unwrap() + s.3.len()).next_multiple_of(0x800));
        }
        let mut d = b"ADAT".to_vec();
        for v in [0xFF02_0001u32, n as u32, (0x10 + 4 * n + 16 * n) as u32] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        for k in 0..n {
            d.extend_from_slice(&(0x1000 + k as u32 | 2 << 29).to_le_bytes());
        }
        for (k, s) in sounds.iter().enumerate() {
            d.extend_from_slice(&(0x55u64 << 56 | (s.3.len() as u64) << 28 | offs[k] as u64).to_le_bytes());
            d.extend_from_slice(&(0x76u64 << 56 | 0x20 << 28 | (0x100 + 0x20 * k) as u64).to_le_bytes());
        }
        for (k, s) in sounds.iter().enumerate() {
            d.resize(0x100 + 0x20 * k, 0);
            let mut h = vec![0u8; 0x20];
            h[..4].copy_from_slice(&s.1.to_le_bytes());
            h[8..10].copy_from_slice(&s.2.to_le_bytes());
            h[0xC..0x10].copy_from_slice(&s.1.to_le_bytes());
            h[0x1C] = s.0;
            d.extend_from_slice(&h);
        }
        for (k, s) in sounds.iter().enumerate() {
            d.resize(offs[k], 0);
            d.extend_from_slice(&s.3);
        }
        d
    }

    pub(crate) fn pcm16(v: &[i16]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    /// A sound added to a bank goes where its hash sorts, a copy of the sound it was made from, and takes a
    /// sound as any other; the others keep theirs, and a hash the bank has or of more than 29 bits is refused.
    #[test]
    fn a_sound_is_added_where_its_hash_sorts() {
        let d = pack(&[(0x00, 4, 44100, pcm16(&[1, -2, 300, -32768])), (0x00, 2, 22050, pcm16(&[5, 6]))]);
        let (out, i) = add(&d, 1, 0x0800).unwrap();
        assert_eq!(i, 0);
        let ss = streams(&out).unwrap();
        assert_eq!(ss.iter().map(|s| s.hash).collect::<Vec<_>>(), [0x0800, 0x1000, 0x1001]);
        assert_eq!((ss[0].rate, &ss[0].pcm), (22050, &pcm16(&[5, 6])));
        assert_eq!(ss[1].pcm, pcm16(&[1, -2, 300, -32768]));
        assert_eq!(ss[2].pcm, pcm16(&[5, 6]));
        let (out, i) = add(&out, 0, 0x1000_0000).unwrap();
        assert_eq!(i, 3);
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0data\x06\0\0\0".to_vec();
        wav.extend(pcm16(&[7, 8, 9]));
        let out = import(&out, &[(i, wav)]).unwrap();
        let ss = streams(&out).unwrap();
        assert_eq!((ss[3].hash, ss[3].rate, &ss[3].pcm), (0x1000_0000, 8000, &pcm16(&[7, 8, 9])));
        assert_eq!(ss[0].pcm, pcm16(&[5, 6]));
        assert!(add(&d, 0, 0x1000).is_err() && add(&d, 0, 0x2000_0000).is_err() && add(&d, 2, 0x0800).is_err());
        assert_eq!(stream_hash("0000abcd"), 0xABCD);
        assert_eq!(stream_hash("beep"), vicerpf_core::hash::joaat("beep") & 0x1FFF_FFFF);
    }

    /// A bank's two records in the bank table (made-up, laid out as the game's) are found at its size; a record
    /// of the same hash at another size, and another bank's, are not.
    #[test]
    fn a_bank_s_records_are_found_in_the_bank_table() {
        let w = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let h = bank_hash("core.resident.rpf", "hud.awc");
        assert_eq!(h, 0xBF77_6689, "as the game's table has it");
        let mut m = w(&[0x1A, 0, 2048, 5000, h, 0, 3000, 7, 0, 0, 9, 0xAAAA_AAAA, 0]);
        m.extend(w(&[h, 5000, 1000, 2048, 7, 4, h, 6000, 1000, 2048, 7, 4, h + 1, 7000, 1000, 2048, 7, 4]));
        assert_eq!((listed(&m, h, 5000), listed(&m, h, 6000), listed(&m, h, 7000), listed(&m, h + 1, 7000)), (2, 1, 0, 1));
    }

    /// 16-bit PCM sounds go to WAV and come back from it; a sound of another codec is not touched.
    #[test]
    fn pcm_sounds_become_wav_files_and_come_back() {
        let d = pack(&[(0x00, 4, 44100, pcm16(&[1, -2, 300, -32768])), (0x02, 3, 48000, vec![1; 12]), (0x05, 100, 32000, vec![7; 64])]);
        let s = streams(&d).unwrap();
        assert_eq!(s.iter().map(|s| (s.codec, s.rate, s.samples, s.pcm.len(), s.packets.len())).collect::<Vec<_>>(), [(0, 44100, Some(4), 8, 0), (2, 48000, Some(3), 0, 0), (5, 32000, Some(100), 0, 0)]);
        let w = wav(&s[0]).unwrap();
        assert_eq!((&w[..4], &w[8..16], read_wav(&w).unwrap()), (&b"RIFF"[..], &b"WAVEfmt "[..], (1, 1, 44100, 16, &d[0x800..0x808])));
        assert!(wav(&s[1]).is_err() && wav(&s[2]).is_err());
        // unedited files give the pack's own bytes
        assert_eq!(import(&d, &[(0, w.clone())]).unwrap(), d);
        // a WAV of another length and rate reads back as given, and the other sounds are as they were
        let mut longer = s[0].pcm.clone();
        longer.extend_from_slice(&pcm16(&[5, 6, 7]));
        let edited = wav(&Stream { rate: 22050, pcm: longer.clone(), ..Stream { codec: 0, ..Default::default() } }).unwrap();
        let e = streams(&import(&d, &[(0, edited)]).unwrap()).unwrap();
        assert_eq!((e[0].samples, e[0].rate, &e[0].pcm), (Some(7), 22050, &longer));
        assert_eq!((&e[1].codec, &e[2].samples), (&2, &s[2].samples));
        // a data size of an odd number of bytes is followed by a pad byte in the WAV, and read back without it
        let odd = wav(&Stream { codec: 0, rate: 8000, pcm: vec![1, 0, 2], ..Default::default() }).unwrap();
        assert_eq!((odd.len(), rd32(&odd, 4).unwrap() as usize), (48, 40));
        assert_eq!(read_wav(&odd).unwrap().4, &[1, 0, 2][..]);
    }

    /// The data of an impulse response of `x`, as the game stores one: blocks and the table.
    pub(crate) fn response(x: &[f64]) -> Vec<u8> {
        let mut d = Vec::new();
        for k in 0..x.len().div_ceil(BLOCK / 2) {
            // the samples from (k - 1) x 1,024 on; the transform by its definition
            let part: Vec<f64> = (0..BLOCK).map(|i| (k * BLOCK / 2 + i).checked_sub(BLOCK / 2).and_then(|i| x.get(i)).copied().unwrap_or(0.0)).collect();
            for f in 0..BLOCK / 2 {
                let sum = |g: fn(f64) -> f64| part.iter().enumerate().filter(|p| *p.1 != 0.0).map(|(i, v)| v * g(std::f64::consts::TAU * (f * i % BLOCK) as f64 / BLOCK as f64)).sum::<f64>() as f32;
                d.extend_from_slice(&sum(f64::cos).to_le_bytes());
                d.extend_from_slice(&(if f == 0 { 0.0 } else { -sum(f64::sin) }).to_le_bytes());
            }
        }
        d.extend_from_slice(&TABLE_WORD.to_le_bytes());
        d.resize(d.len() + TABLE - 4, 0);
        d
    }

    #[test]
    fn an_impulse_response_becomes_a_float_wav() {
        // no part at the highest frequency, which the blocks have no place for: each value twice in a row, in one block
        let mut x = vec![0.0; 2500];
        for (i, v) in [(0, 0.5), (1, 0.5), (700, -0.25), (701, -0.25), (1022, 0.125), (1023, 0.125), (2300, 0.0625), (2301, 0.0625)] {
            x[i] = v;
        }
        let d = pack(&[(0x02, 2500, 48000, response(&x))]);
        let s = streams(&d).unwrap();
        assert_eq!((s.len(), s[0].codec, s[0].rate, s[0].samples, s[0].pcm.len()), (1, 2, 48000, Some(2500), 0));
        let (ext, w) = kept(&s[0]).unwrap();
        assert_eq!((ext, &w[..4], rd32(&w, 4).unwrap() as usize + 8, &w[38..50]), ("wav", &b"RIFF"[..], w.len(), &b"fact\x04\0\0\0\xC4\x09\0\0"[..]));
        let (tag, channels, rate, bits, body) = read_wav(&w).unwrap();
        assert_eq!((tag, channels, rate, bits, body.len()), (3, 1, 48000, 32, 10000));
        for (i, c) in body.chunks(4).enumerate() {
            let v = f32::from_le_bytes(c.try_into().unwrap()) as f64;
            assert!((v - x[i]).abs() < 1e-6, "sample {i}: {v}, not {}", x[i]);
        }
        // its own file changes nothing, another is refused, and so is a count past the blocks
        assert_eq!(import(&d, &[(0, w.clone())]).unwrap(), d);
        let mut edited = w;
        *edited.last_mut().unwrap() ^= 1;
        assert!(format!("{:#}", import(&d, &[(0, edited)]).unwrap_err()).contains("codec 0x02"));
        assert!(kept(&streams(&pack(&[(0x02, 3073, 48000, response(&x))])).unwrap()[0]).is_err());
        assert!(kept(&streams(&pack(&[(0x02, 1, 48000, vec![0; 8192])])).unwrap()[0]).is_err());
    }

    #[test]
    fn an_xma2_sound_becomes_an_xma_file() {
        let mut raw = vec![7u8; 2 * PAGE];
        raw[0] = 5 << 2;
        raw[PAGE] = 3 << 2 | 1;
        let mut d = pack(&[(0x05, 8 * 512, 32000, raw.clone())]);
        let h = tags(&d).unwrap()[0].1.iter().find(|t| t.0 == 0x76).unwrap().2;
        d[h + 0xC..h + 0x10].copy_from_slice(&3500u32.to_le_bytes());
        let s = streams(&d).unwrap();
        assert_eq!((s[0].samples, &s[0].raw), (Some(3500), &raw), "the second count is the sound's length");
        let (ext, x) = kept(&s[0]).unwrap();
        assert_eq!((ext, x.len(), rd32(&x, 4).unwrap() as usize + 8), ("xma", 80 + raw.len(), x.len()));
        assert_eq!((&x[8..20], &x[20..24], &x[72..76], &x[80..]), (&b"WAVEfmt \x34\0\0\0"[..], &[0x66, 1, 1, 0][..], &b"data"[..], &raw[..]));
        // format, then streams and speakers: whole samples, bytes per block, first sample, samples played
        assert_eq!([24, 28, 44, 48, 52, 56, 76].map(|o| rd32(&x, o).unwrap()), [32000, 64000, 4096, 2048, 0, 3500, 4096]);
        assert_eq!(&x[68..72], &[0, 4, 2, 0]);
        // its own file changes nothing, also by its name in a mod folder; another is refused
        assert_eq!(import(&d, &[(0, x.clone())]).unwrap(), d);
        let file = std::env::temp_dir().join(format!("vicerpf-awc-{}.xma", std::process::id()));
        let back = |b: &[u8]| {
            std::fs::write(&file, b).unwrap();
            crate::unconvert::entry(&[], &vicerpf_core::platform::XBOX_SERIES, &d, "s.awc", 0, &[(".xma".into(), file.clone())])
        };
        let same = back(&x);
        let other = back(&x[..x.len() - 1]);
        let _ = std::fs::remove_file(&file);
        assert_eq!(same.unwrap(), d);
        assert!(format!("{:#}", other.unwrap_err()).contains("codec 0x05"));
        assert!(kept(&Stream { codec: 5, samples: Some(1), raw: vec![4; 100], ..Default::default() }).is_err());
    }

    /// Every impulse response and XMA2 sound of the package (VICERPF_GAME_DIR). Each block of a response
    /// starts with the second half of the one before, the first with silence, and after the samples of the
    /// header there is silence; an XMA2 sound's frames add up to the header's first count. Each file put back
    /// gives the pack's own bytes.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn every_impulse_response_and_xma2_sound() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (mut seen, mut good, mut files, mut worst) = ([0; 2], [0; 2], 0, 0f32);
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| e.chunks.is_empty() && e.cipher.is_none() && e.stored >= 16) {
                let head = a.src.read_at(a.base + e.offset, 16).unwrap();
                if !head.starts_with(b"ADAT") {
                    continue;
                }
                let top = a.src.read_at(a.base + e.offset, (rd32(&head, 12).unwrap() as u64).min(e.size) as usize).unwrap();
                let at = |l: &[Tag], ty| l.iter().find(|t| t.0 == ty).map(|t| t.2);
                let rare = |l: &[Tag]| at(l, 0x48).is_none() && at(l, 0x55).is_some() && at(l, 0x76).is_some_and(|h| matches!(a.src.read_at(a.base + e.offset + h as u64 + 0x1C, 1).unwrap()[0], 2 | 5));
                if !tags(&top).unwrap().iter().any(|(_, l)| rare(l)) {
                    continue;
                }
                files += 1;
                let d = a.read(&ctx.exe, e).unwrap();
                let (list, mut edits) = (tags(&d).unwrap(), Vec::new());
                for (i, s) in streams(&d).unwrap().iter().enumerate().filter(|(_, s)| matches!(s.codec, 2 | 5)) {
                    let k = (s.codec == 5) as usize;
                    seen[k] += 1;
                    let first = rd32(&d, at(&list[s.src.unwrap()].1, 0x76).unwrap()).unwrap() as usize;
                    let file = kept(s).unwrap().1;
                    let ok = if k == 0 {
                        let mut last = vec![0f32; BLOCK / 2];
                        let mut all = Vec::new();
                        let mut off = 0f32;
                        for b in blocks(&s.raw).unwrap().chunks_exact(4 * BLOCK) {
                            let x = block_samples(b);
                            off = x.iter().zip(&last).map(|(p, q)| (p - q).abs()).fold(off, f32::max);
                            last = x[BLOCK / 2..].to_vec();
                            all.extend_from_slice(&last);
                        }
                        let peak = all.iter().fold(0f32, |m, v| m.max(v.abs()));
                        off = all[s.samples.unwrap() as usize..].iter().fold(off, |m, v| m.max(v.abs())) / peak;
                        worst = worst.max(off);
                        off < 0.002 && first * 4 == s.raw.len()
                    } else {
                        rd32(&file, 44).unwrap() as usize == first && (384..896).contains(&(first - s.samples.unwrap() as usize))
                    };
                    good[k] += ok as usize;
                    edits.push((i, file));
                }
                assert_eq!(import(&d, &edits).unwrap(), d, "{}/{}", a.label, ctx.name(e));
            }
        }
        println!("impulse responses: PASS {} of {}, largest difference {worst} of the peak; XMA2 sounds: PASS {} of {}; {files} files", good[0], seen[0], good[1], seen[1]);
        assert!(seen[0] > 0 && seen[1] > 0 && good == seen);
    }

    /// An Ogg Opus file of another pre-skip than 312 (libopus's low-delay mode, or 2.5 ms frames) is
    /// refused with what to do, and so is one cut short.
    #[test]
    fn an_opus_file_of_another_pre_skip_is_refused() {
        let file = |pre_skip: u16| {
            use ogg::writing::{PacketWriteEndInfo as End, PacketWriter};
            let mut f = Vec::new();
            let mut w = PacketWriter::new(&mut f);
            let mut head = b"OpusHead\x01\x01".to_vec();
            head.extend_from_slice(&pre_skip.to_le_bytes());
            head.extend_from_slice(&48_000u32.to_le_bytes());
            head.extend_from_slice(&[0, 0, 0]);
            w.write_packet(head, 1, End::EndPage, 0).unwrap();
            w.write_packet(b"OpusTags\0\0\0\0\0\0\0\0".to_vec(), 1, End::EndPage, 0).unwrap();
            w.write_packet(vec![0xF8, 1, 2], 1, End::EndStream, 960).unwrap();
            drop(w);
            f
        };
        assert_eq!(read_ogg(&file(312)).unwrap(), (vec![vec![0xF8, 1, 2]], 960 - 312, 1));
        let err = format!("{:#}", read_ogg(&file(120)).unwrap_err());
        assert!(err.contains("pre-skip is 120") && err.contains("by 192 samples") && err.contains("-c:a libopus"), "{err}");
        let f = file(312);
        let err = format!("{:#}", read_ogg(&f[..f.len() - 2]).unwrap_err());
        assert!(err.contains("export the sound again as one Ogg Opus stream"), "{err}");
        assert!(format!("{:#}", read_ogg(b"").unwrap_err()).contains("export the sound again"));
    }

    #[test]
    fn a_wav_of_the_wrong_kind_is_refused() {
        let d = pack(&[(0x00, 2, 48000, pcm16(&[1, 2])), (0x02, 1, 48000, vec![0; 4]), (0x05, 9, 32000, vec![7; 64])]);
        let s = streams(&d).unwrap();
        let err = |i: usize, f: Vec<u8>| format!("{:#}", import(&d, &[(i, f)]).unwrap_err());
        let w = wav(&s[0]).unwrap();
        // an Ogg file for a PCM stream, a float WAV for a 16-bit one, two channels, streams of codecs not decoded
        assert!(err(0, b"OggS".to_vec()).contains("is PCM"));
        // an empty file is not a WAV file, and each refusal says what to save
        assert!(err(0, Vec::new()).contains("is not a WAV file: save it as a 16-bit PCM mono WAV"));
        let mut float = w.clone();
        float[20] = 3;
        float[34] = 32;
        assert!(err(0, float).contains("the WAV is 32-bit float, the stream 16-bit PCM: save it as a 16-bit PCM mono WAV"));
        let mut two = w.clone();
        two[22] = 2;
        assert!(err(0, two).contains("2 channels, the stream 1"));
        // the extensible form (0xFFFE, a fmt chunk of 40 bytes) of 16-bit PCM is taken, of float it is not
        let ext = |sub: u8| {
            let mut x = w[..12].to_vec();
            x.extend_from_slice(b"fmt \x28\0\0\0");
            x.extend_from_slice(&w[20..36]);
            x[20..22].copy_from_slice(&0xFFFEu16.to_le_bytes());
            x.extend_from_slice(&[22, 0, 16, 0, 4, 0, 0, 0, sub, 0]);
            x.extend_from_slice(&[0; 14]);
            x.extend_from_slice(&w[36..]);
            x
        };
        assert_eq!(import(&d, &[(0, ext(1))]).unwrap(), d);
        assert!(err(0, ext(3)).contains("the WAV is 16-bit float"));
        assert!(err(1, w.clone()).contains("codec 0x02"));
        assert!(err(2, w.clone()).contains("codec 0x05"));
        // and a WAV for an Opus stream
        let mut o = d.clone();
        o[0x100 + 0x1C] = 0x0B;
        assert!(format!("{:#}", import(&o, &[(0, w)]).unwrap_err()).contains("is Opus"));
    }

    /// A replaced sound leaves none of its old bytes in the file, the others keep their order and their
    /// bytes, and the header's loop start and the peak levels follow the new length.
    #[test]
    fn a_replaced_pcm_sound_leaves_no_old_data_and_a_loop_start_inside_it() {
        let mut d = pack(&[(0x00, 10_000, 48000, pcm16(&[12345; 10_000])), (0x00, 4, 48000, pcm16(&[7, 8, 9, 10]))]);
        d[0x100 + 4..0x100 + 8].copy_from_slice(&7011u32.to_le_bytes());
        d[0x100 + 0x16..0x100 + 0x18].copy_from_slice(&7011u16.to_le_bytes());
        let new = wav(&Stream { codec: 0, rate: 48000, pcm: pcm16(&[777; 5000]), ..Default::default() }).unwrap();
        let e = import(&d, &[(0, new.clone())]).unwrap();
        assert!(e.len() < d.len() && !e.windows(8).any(|w| w == pcm16(&[12345; 4])));
        let s = streams(&e).unwrap();
        assert_eq!((s[0].samples, s[0].pcm.len(), &s[1].pcm), (Some(5000), 10_000, &pcm16(&[7, 8, 9, 10])));
        let h = |o: usize| u32::from_le_bytes(e[0x100 + o..0x100 + o + 4].try_into().unwrap());
        assert_eq!((h(0), h(4), h(0xC), e[0x100 + 0x16..0x100 + 0x18].to_vec()), (5000, u32::MAX, 5000, vec![0xFF, 0xFF]));
        // a loop start inside the new length is kept
        let longer = wav(&Stream { codec: 0, rate: 48000, pcm: pcm16(&[777; 9000]), ..Default::default() }).unwrap();
        let e = import(&d, &[(0, longer)]).unwrap();
        assert_eq!(u32::from_le_bytes(e[0x104..0x108].try_into().unwrap()), 7011);
        // the same samples again give the file's own bytes; the same length of other samples, the same length
        let same = wav(&streams(&d).unwrap()[0]).unwrap();
        assert_eq!(import(&d, &[(0, same)]).unwrap(), d);
        let other = import(&d, &[(0, wav(&Stream { codec: 0, rate: 48000, pcm: pcm16(&[1; 10_000]), ..Default::default() }).unwrap())]).unwrap();
        assert_eq!(other.len(), d.len());
    }

    /// Peak levels of a PCM sound: one for each 4096 samples after the first, twice the largest sample.
    #[test]
    fn pcm_peaks_are_measured_by_block() {
        let mut x = vec![5i16; 4096];
        x.extend([1000, -3000]);
        x.resize(8192, 0);
        x.extend([-32768, 7]);
        x.resize(12_288 + 100, 0);
        let p: Vec<u16> = pcm_peaks(&pcm16(&x)).chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(p, [6000, 65535]);
        assert!(pcm_peaks(&pcm16(&vec![9; 8191])).is_empty());
    }

    /// Replaced data goes where the original has its tags' data: in the original's order, each after the
    /// one before with the original's padding (the smallest alignment that puts the original's offset
    /// after the one before it), nothing after the last.
    #[test]
    fn a_file_is_laid_out_again_as_the_game_lays_out_its_own() {
        // 0x76 at 0x40, 0x36 after it, 0x55 at the next 16, 0xA3 after it (to an odd end), 0xBD at the next 32
        let mut d = b"ADAT".to_vec();
        for v in [0xFF02_0001u32, 1, 0x3C, 0x77 | 5 << 29] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        let tag = |ty: u64, size: u64, at: u64| (ty << 56 | size << 28 | at).to_le_bytes();
        for t in [tag(0x76, 32, 0x40), tag(0x36, 6, 0x60), tag(0x55, 100, 0x70), tag(0xA3, 9, 0xD4), tag(0xBD, 8, 0xE0)] {
            d.extend_from_slice(&t);
        }
        d.resize(0xE8, 0);
        for (a, b) in [(0x40, 0x60), (0x60, 0x66), (0x70, 0xD4), (0xD4, 0xDD), (0xE0, 0xE8)] {
            d[a..b].fill(0xAB);
        }
        let all = tags(&d).unwrap();
        let pos = |ty: u8| all[0].1.iter().find(|t| t.0 == ty).unwrap().3;
        // nothing replaced: the file again
        assert_eq!(relayout(&d, &all, &Repl::new()).unwrap(), d);
        let places = |r: &Repl| {
            let e = relayout(&d, &all, r).unwrap();
            let t = tags(&e).unwrap();
            ([0x76, 0x36, 0x55, 0xA3, 0xBD].map(|ty| t[0].1.iter().find(|x| x.0 == ty).map(|x| (x.2, x.1)).unwrap()), e.len())
        };
        // 0x36 one byte longer, then 6 bytes longer: the padding to 16 before 0x55 absorbs it, and nothing moves
        let mut r = Repl::new();
        r.insert(pos(0x36), vec![1; 7]);
        assert_eq!(places(&r), ([(0x40, 32), (0x60, 7), (0x70, 100), (0xD4, 9), (0xE0, 8)], 0xE8));
        r.insert(pos(0x36), vec![1; 12]);
        assert_eq!(places(&r).0[2], (0x70, 100));
        // 0x55 30 bytes longer: 0xA3 still touches it, 0xBD still starts at a multiple of 4, and the file ends with it
        r.insert(pos(0x55), vec![2; 130]);
        assert_eq!(places(&r), ([(0x40, 32), (0x60, 12), (0x70, 130), (0xF2, 9), (0xFC, 8)], 0x104));
        // 0x55 shorter: everything after it comes forward, and no old byte remains
        r.insert(pos(0x55), vec![2; 20]);
        assert_eq!(places(&r), ([(0x40, 32), (0x60, 12), (0x70, 20), (0x84, 9), (0x90, 8)], 0x98));
    }

    /// Data that touches what is before it still starts at a multiple of what its kind always has, when the
    /// table before it gets shorter: 16 for music and PCM, 2 KiB for codecs 0x02 and 0x05, 2 for Opus.
    #[test]
    fn data_keeps_its_kinds_alignment_when_a_table_before_it_shrinks() {
        for (head, codec, data, last) in [(0x48u64, 0xFFu8, 0x7F0, 0x7F8), (0x76, 0, 0x7F0, 0x7F8), (0x76, 2, 0x800, 0x808), (0x76, 5, 0x800, 0x808), (0x76, 0x0B, 0x7EA, 0x7F4)] {
            let mut d = b"ADAT".to_vec();
            for v in [0xFF00_0001u32, 1, 0x34, 0x77 | 4 << 29] {
                d.extend_from_slice(&v.to_le_bytes());
            }
            for (ty, size, at) in [(head, 0x20u64, 0x34u64), (0xA3, 0x7AC, 0x54), (0x55, 8, 0x800), (0xBD, 8, 0x808)] {
                d.extend_from_slice(&(ty << 56 | size << 28 | at).to_le_bytes());
            }
            d.resize(0x810, 0);
            d[0x34 + 0x1C] = codec;
            let all = tags(&d).unwrap();
            let table = all[0].1.iter().find(|t| t.0 == 0xA3).unwrap().3;
            let places = |n: usize| {
                let e = relayout(&d, &all, &Repl::from([(table, vec![1; n])])).unwrap();
                let t = tags(&e).unwrap();
                [0x55, 0xBD].map(|ty| t[0].1.iter().find(|x| x.0 == ty).unwrap().2)
            };
            assert_eq!(places(0x7AC), [0x800, 0x808], "tag {head:#x}, codec {codec}");
            assert_eq!(places(0x7AC - 22), [data, last], "tag {head:#x}, codec {codec}");
            // the same with more room before the last one than any alignment asks for
            let mut d = d.clone();
            d.resize(0x814, 0);
            let at = all[0].1.iter().find(|t| t.0 == 0xBD).unwrap().3;
            d[at..at + 8].copy_from_slice(&(0xBDu64 << 56 | 8 << 28 | 0x80C).to_le_bytes());
            let all = tags(&d).unwrap();
            for (n, want) in [(0x7AC, 0x80C), (0x7AC - 22, (data + 12usize).next_multiple_of(4))] {
                let t = tags(&relayout(&d, &all, &Repl::from([(table, vec![1; n])])).unwrap()).unwrap();
                assert_eq!(t[0].1.iter().find(|x| x.0 == 0xBD).unwrap().2, want, "tag {head:#x}, codec {codec}");
            }
        }
    }

    /// A page that crosses a block's start is in both blocks, as the game's cutscene music has it: its packets
    /// come out once, and a channel without such a page keeps all of its own.
    #[test]
    fn a_music_page_stored_in_two_blocks_is_read_once() {
        // channel 0 has three packets of 20 ms a page, channel 1 two
        let chan = |id: u8, n: u8, size: usize| (0..n).map(|k| [vec![0xF8, id, k], vec![1; size]].concat()).collect::<Vec<_>>();
        let chans = [chan(0, 9, 600), chan(1, 4, 900)];
        let ps: Vec<_> = chans.iter().map(|c| pages(c).unwrap()).collect();
        assert_eq!((ps[0].len(), ps[1].len()), (3, 2));
        let mut data = Vec::new();
        for (a, b) in [(0..2, 0..1), (1..3, 1..2)] {
            let start = data.len();
            let both = [&ps[0][a], &ps[1][b]];
            for l in both {
                for v in [u32::MAX, l.len() as u32, 0, 0, 0, 0] {
                    data.extend_from_slice(&v.to_le_bytes());
                }
            }
            both.iter().flat_map(|l| l.iter()).for_each(|(_, first)| data.extend_from_slice(&(*first as u32).to_le_bytes()));
            data.resize(start + PAGE, 0);
            both.iter().flat_map(|l| l.iter()).for_each(|(pg, _)| data.extend_from_slice(pg));
        }
        let mut d = b"ADAT".to_vec();
        for v in [0xFF00_0001u32, 1, 0x24, 0x77 | 2 << 29] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        for (ty, size, at) in [(0x48u64, 0x2C, 0x24), (0x55, data.len() as u64, 0x800u64)] {
            d.extend_from_slice(&(ty << 56 | size << 28 | at).to_le_bytes());
        }
        for v in [2u32, 4 * PAGE as u32, 2, 0x1111, 9 * 960, 48000 << 16, 0x10B, 0x2222, 4 * 960, 48000 << 16, 0x10B] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.resize(0x800, 0);
        d.extend_from_slice(&data);
        let s = streams(&d).unwrap();
        assert_eq!(s.iter().map(|s| s.hash).collect::<Vec<_>>(), [0x1111, 0x2222]);
        assert!(s[0].packets == chans[0] && s[1].packets == chans[1], "{} and {} packets", s[0].packets.len(), s[1].packets.len());
    }

    /// A one-sound AWC (vgmstream layout) with two 20 ms mono packets in one page.
    #[test]
    fn a_sound_becomes_an_ogg_opus_stream() {
        let mut d = b"ADAT".to_vec();
        d.extend_from_slice(&0xFF02_0001u32.to_le_bytes());
        d.extend_from_slice(&1u32.to_le_bytes());
        d.extend_from_slice(&0x24u32.to_le_bytes());
        d.extend_from_slice(&(0x1234u32 | 2 << 29).to_le_bytes()); // hash, 2 tags
        let (data_at, hdr_at) = (0x800u64, 0x40u64);
        d.extend_from_slice(&(0x55u64 << 56 | 0x800 << 28 | data_at).to_le_bytes());
        d.extend_from_slice(&(0x76u64 << 56 | 0x20 << 28 | hdr_at).to_le_bytes());
        d.resize(0x40, 0);
        let mut h = vec![0u8; 0x20];
        h[..4].copy_from_slice(&(1920u32 - 312).to_le_bytes());
        h[8..10].copy_from_slice(&48000u16.to_le_bytes());
        h[0x1C] = 0x0B;
        d.extend_from_slice(&h);
        d.resize(0x800, 0);
        for _ in 0..2 {
            d.extend_from_slice(&3u16.to_le_bytes());
            d.extend_from_slice(&[0xF8, 0xAA, 0xBB]); // CELT FB 20 ms mono
        }
        d.resize(0x1000, 0);
        let s = streams(&d).unwrap();
        assert_eq!((s.len(), s[0].hash, s[0].packets.len(), s[0].samples), (1, 0x1234, 2, Some(1608)));
        let ogg = ogg_opus(&s[0]).unwrap();
        assert!(ogg.starts_with(b"OggS") && ogg.windows(8).any(|w| w == b"OpusHead"));

        // back: the same Ogg leaves the file as it is; other packets replace the sound's
        assert_eq!(import(&d, &[(0, ogg)]).unwrap(), d);
        let other = Stream { hash: 0x1234, packets: vec![vec![0xF8, 1, 2, 3, 4]; 200], samples: Some(200 * 960 - 312), ..Default::default() };
        let e = import(&d, &[(0, ogg_opus(&other).unwrap())]).unwrap();
        let s = streams(&e).unwrap();
        assert_eq!((s[0].packets.len(), s[0].samples), (200, Some(200 * 960 - 312)));
        assert!(s[0].packets.iter().all(|p| p == &other.packets[0]));
    }

    /// A two-sound AWC with flags 0x400000, 0x10000 and 0x200000: the streams' hashes are their ids
    /// from the stream words, not the u32s of the 0x200000 block, and a stream file of a mod folder
    /// named with the hash vicerpf gave before (that block's u32) still replaces its stream.
    #[test]
    fn a_header_with_every_flag_reads_as_the_games_reader_walks_it() {
        let mut d = b"ADAT".to_vec();
        for v in [0xFF61_0001u32, 2, 0x3C, 0, 0x1_0000, 0xAAAA_0001, 0xBBBB_0002, 0xCCCC_0003, 0x1111 | 1 << 29, 0x2222 | 1 << 29] {
            d.extend_from_slice(&v.to_le_bytes()); // flags, n, end; 0x400000; u16 starts 0 and 1; 0x200000; stream words
        }
        for at in [0x800u64, 0x1000] {
            d.extend_from_slice(&(0x55u64 << 56 | 0x800 << 28 | at).to_le_bytes());
        }
        for k in 0..2u8 {
            d.resize(0x800 * (k as usize + 1), 0);
            d.extend_from_slice(&3u16.to_le_bytes());
            d.extend_from_slice(&[0xF8, k, k]);
        }
        d.resize(0x1800, 0);
        let s = streams(&d).unwrap();
        assert_eq!(s.iter().map(|s| (s.hash, s.packets.clone())).collect::<Vec<_>>(), [(0x1111, vec![vec![0xF8, 0, 0]]), (0x2222, vec![vec![0xF8, 1, 1]])]);

        let other = Stream { hash: 0, packets: vec![vec![0xF8, 7, 7]; 3], ..Default::default() };
        let file = std::env::temp_dir().join(format!("vicerpf-awc-{}.opus", std::process::id()));
        std::fs::write(&file, ogg_opus(&other).unwrap()).unwrap();
        let e = crate::unconvert::entry(&[], &vicerpf_core::platform::XBOX_SERIES, &d, "s.awc", 0, &[("001_bbbb0002.opus".into(), file.clone())]);
        let _ = std::fs::remove_file(file);
        let s = streams(&e.unwrap()).unwrap();
        assert_eq!((s[0].packets.len(), s[1].packets.clone()), (1, other.packets));
        // a stream file whose hash part is neither of the stream's, or of a kind vicerpf does not read, is refused
        // before it is read
        assert_eq!(names(&d).unwrap(), [vec![0x1111, 0xAAAA_0001], vec![0x2222, 0xBBBB_0002]]);
        let err = |m: &str| format!("{:#}", crate::unconvert::entry(&[], &vicerpf_core::platform::XBOX_SERIES, &d, "s.awc", 0, &[(m.into(), std::path::PathBuf::from(format!("s.awc/{m}")))]).unwrap_err());
        assert!(err("001_11111111.opus").contains("s.awc/001_11111111.opus: stream 1 is 00002222, not 11111111: name the file 001_00002222.opus"));
        assert!(err("001_00002222.aac").contains("s.awc/001_00002222.aac: a sound is replaced by an .opus (Ogg Opus), .wav, .ogg (Ogg Vorbis), .flac or .mp3 file"));
        assert!(err("001_00002222.ogg").contains("reading s.awc/001_00002222.ogg"), "an .ogg is taken (Ogg Vorbis)");
        assert!(err("001_00002222.OPUS").contains("reading s.awc/001_00002222.OPUS"), "an upper-case extension is taken");
    }
}
