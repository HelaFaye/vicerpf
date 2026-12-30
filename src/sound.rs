//! Sound files of any common kind for an AWC stream: WAV (PCM of 8 to 32 bits, or float), Ogg Vorbis, FLAC
//! and MP3 are decoded to samples, given the stream's channels and rate, and encoded the way the stream
//! holds its sound: Ogg Opus in 20 ms frames for an Opus stream, 16-bit PCM WAV for a PCM one.

use anyhow::{bail, ensure, Context, Result};
use std::io::Cursor;

/// Decoded sound: interleaved samples from -1 to 1, its channels and rate.
pub struct Pcm {
    pub samples: Vec<f32>,
    pub channels: usize,
    pub rate: u32,
}

/// `bytes` decoded by its kind (from its first bytes, not its name).
pub fn decode(bytes: &[u8]) -> Result<Pcm> {
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        wav(bytes)
    } else if bytes.starts_with(b"fLaC") {
        let mut r = claxon::FlacReader::new(Cursor::new(bytes)).context("not a FLAC file vicerpf reads")?;
        let info = r.streaminfo();
        let scale = (1u64 << (info.bits_per_sample - 1)) as f32;
        let samples = r.samples().map(|s| s.map(|s| s as f32 / scale)).collect::<std::result::Result<Vec<_>, _>>().context("reading the FLAC samples")?;
        Ok(Pcm { samples, channels: info.channels as usize, rate: info.sample_rate })
    } else if bytes.starts_with(b"OggS") && bytes.windows(7).take(64).any(|w| w == b"\x01vorbis") {
        let mut r = lewton::inside_ogg::OggStreamReader::new(Cursor::new(bytes)).context("not an Ogg Vorbis file vicerpf reads")?;
        let (channels, rate) = (r.ident_hdr.audio_channels as usize, r.ident_hdr.audio_sample_rate);
        let mut samples = Vec::new();
        while let Some(p) = r.read_dec_packet_itl().context("reading the Vorbis packets")? {
            samples.extend(p.into_iter().map(|s| s as f32 / 32768.0));
        }
        Ok(Pcm { samples, channels, rate })
    } else if bytes.starts_with(b"ID3") || (bytes.len() > 1 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0) {
        let (header, it) = puremp3::read_mp3(Cursor::new(bytes)).map_err(|e| anyhow::anyhow!("not an MP3 file vicerpf reads: {e:?}"))?;
        let channels = header.channels.num_channels();
        let samples: Vec<f32> = if channels == 1 { it.map(|(l, _)| l).collect() } else { it.flat_map(|(l, r)| [l, r]).collect() };
        Ok(Pcm { samples, channels, rate: header.sample_rate.hz() })
    } else if bytes.starts_with(b"OggS") {
        bail!("an Ogg file that is not Vorbis: for Opus give it as .opus")
    } else {
        bail!("not a WAV, Ogg Vorbis, FLAC or MP3 file")
    }
}

/// A WAV's samples: PCM of 8, 16, 24 or 32 bits, or 32- or 64-bit float (format 1, 3, or extensible).
fn wav(b: &[u8]) -> Result<Pcm> {
    let (mut fmt, mut data) = (None, None);
    let mut at = 12;
    while at + 8 <= b.len() {
        let len = u32::from_le_bytes(b[at + 4..at + 8].try_into()?) as usize;
        let body = &b[at + 8..(at + 8 + len).min(b.len())];
        match &b[at..at + 4] {
            b"fmt " => fmt = Some(body),
            b"data" => data = Some(body),
            _ => {}
        }
        at += 8 + len + (len & 1);
    }
    let fmt = fmt.filter(|f| f.len() >= 16).context("a WAV without a format chunk")?;
    let data = data.context("a WAV without a data chunk")?;
    let mut tag = u16::from_le_bytes([fmt[0], fmt[1]]);
    let channels = u16::from_le_bytes([fmt[2], fmt[3]]) as usize;
    let rate = u32::from_le_bytes(fmt[4..8].try_into()?);
    let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
    if tag == 0xFFFE && fmt.len() >= 26 {
        tag = u16::from_le_bytes([fmt[24], fmt[25]]);
    }
    ensure!(channels > 0 && rate > 0, "a WAV of {channels} channels at {rate} Hz");
    let samples: Vec<f32> = match (tag, bits) {
        (1, 8) => data.iter().map(|&v| (v as f32 - 128.0) / 128.0).collect(),
        (1, 16) => data.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0).collect(),
        (1, 24) => data.chunks_exact(3).map(|s| (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8_388_608.0).collect(),
        (1, 32) => data.chunks_exact(4).map(|s| i32::from_le_bytes(s.try_into().unwrap()) as f32 / 2_147_483_648.0).collect(),
        (3, 32) => data.chunks_exact(4).map(|s| f32::from_le_bytes(s.try_into().unwrap())).collect(),
        (3, 64) => data.chunks_exact(8).map(|s| f64::from_le_bytes(s.try_into().unwrap()) as f32).collect(),
        _ => bail!("a WAV of format {tag} with {bits}-bit samples: give PCM (8 to 32 bits) or float"),
    };
    Ok(Pcm { samples, channels, rate })
}

/// `p` with `channels` channels (mono is the average; one channel is copied to two) at `rate` Hz.
/// shortcut: linear interpolation between samples, enough for game sound effects; a windowed-sinc
/// resampler if music sounds dull after a rate change.
pub fn conform(p: &Pcm, channels: usize, rate: u32) -> Pcm {
    let frames = p.samples.len() / p.channels.max(1);
    let frame = |i: usize| -> Vec<f32> {
        let f = &p.samples[i * p.channels..(i + 1) * p.channels];
        match (p.channels, channels) {
            (a, b) if a == b => f.to_vec(),
            (_, 1) => vec![f.iter().sum::<f32>() / f.len() as f32],
            (1, n) => vec![f[0]; n],
            (_, n) => (0..n).map(|c| f[c.min(f.len() - 1)]).collect(),
        }
    };
    let out_frames = (frames as u64 * rate as u64 / p.rate as u64) as usize;
    let mut samples = Vec::with_capacity(out_frames * channels);
    for o in 0..out_frames {
        let x = o as f64 * p.rate as f64 / rate as f64;
        let (i, t) = (x as usize, (x - x.floor()) as f32);
        let (a, b) = (frame(i.min(frames - 1)), frame((i + 1).min(frames - 1)));
        samples.extend(a.iter().zip(&b).map(|(a, b)| a + (b - a) * t));
    }
    Pcm { samples, channels, rate }
}

/// `p` (at 48 kHz) as Ogg Opus: 20 ms frames, the encoder's lookahead as the pre-skip.
pub fn ogg_opus(p: &Pcm) -> Result<Vec<u8>> {
    ogg_opus_sized(p, None)
}

/// `p` as `ogg_opus` makes it, in packets that fill `pages` of an AWC stream's 2 KiB pages: at the highest
/// constant bitrate that gives that many. None when no bitrate does.
fn ogg_opus_in(p: &Pcm, pages: usize) -> Result<Option<Vec<u8>>> {
    let frames = (p.samples.len() / p.channels.max(1) + crate::awc::PRE_SKIP as usize).div_ceil(FRAME).max(1);
    let Some(sizes) = packet_sizes(frames, pages) else { return Ok(None) };
    let file = ogg_opus_sized(p, Some(&sizes))?;
    let packets = crate::awc::read_ogg(&file)?.0;
    Ok((crate::awc::paged(&packets)?.0.len() == pages * crate::awc::PAGE).then_some(file))
}

/// The bytes for each of `frames` packets so that they fill `pages` pages: as many pages as go hold one packet
/// less than the others, so its packets are larger. None below 10 bytes a packet (4 kbit/s).
fn packet_sizes(frames: usize, pages: usize) -> Option<Vec<usize>> {
    if pages == 0 || frames < pages {
        return None;
    }
    // a page holds a u16 before each packet and stops 2 bytes short of its end; a packet of one frame has 1,275 at most
    let size = |a_page: usize| (((crate::awc::PAGE - 2) / a_page).saturating_sub(2)).min(1275);
    let few = frames / pages;
    let full = (0..=pages).rev().find(|n| n + (frames - n * few).div_ceil(few + 1) == pages)?;
    let sizes: Vec<usize> = (0..frames).map(|f| size(if f < full * few { few } else { few + 1 })).collect();
    sizes.iter().all(|&n| n >= 10).then_some(sizes)
}

/// Samples in one packet that vicerpf encodes (20 ms).
const FRAME: usize = 960;

/// `ogg_opus`, or with `sizes` each packet at a constant bitrate that gives it that many bytes.
fn ogg_opus_sized(p: &Pcm, sizes: Option<&[usize]>) -> Result<Vec<u8>> {
    ensure!(p.rate == 48_000 && (1..=2).contains(&p.channels), "Opus is written from 48 kHz mono or stereo");
    let ch = if p.channels == 2 { ropus::Channels::Stereo } else { ropus::Channels::Mono };
    let mut enc = ropus::Encoder::builder(48_000, ch, ropus::Application::Audio).build().map_err(|e| anyhow::anyhow!("making the Opus encoder: {e:?}"))?;
    if sizes.is_some() {
        // at a low bitrate the encoder would make one channel of two, and an AWC stream keeps its channels
        let force = if p.channels == 2 { ropus::ForceChannels::Stereo } else { ropus::ForceChannels::Mono };
        enc.set_vbr(false).and_then(|()| enc.set_force_channels(force)).map_err(|e| anyhow::anyhow!("setting the Opus encoder: {e:?}"))?;
    }
    let pre_skip = enc.lookahead() as u16;
    let mut out = Vec::new();
    let mut w = ogg::PacketWriter::new(&mut out);
    let serial = 0x7669_6365;
    let mut head = b"OpusHead\x01".to_vec();
    head.push(p.channels as u8);
    head.extend_from_slice(&pre_skip.to_le_bytes());
    head.extend_from_slice(&48_000u32.to_le_bytes());
    head.extend_from_slice(&[0, 0, 0]);
    w.write_packet(head, serial, ogg::PacketWriteEndInfo::EndPage, 0)?;
    let mut tags = b"OpusTags".to_vec();
    tags.extend_from_slice(&7u32.to_le_bytes());
    tags.extend_from_slice(b"vicerpf");
    tags.extend_from_slice(&0u32.to_le_bytes());
    w.write_packet(tags, serial, ogg::PacketWriteEndInfo::EndPage, 0)?;
    // the stream ends past its last sample by the pre-skip, so that sample is still sent
    let total = p.samples.len() / p.channels;
    let frames = (total + pre_skip as usize).div_ceil(FRAME).max(1);
    let mut buf = vec![0u8; 4000];
    for f in 0..frames {
        let mut pcm = vec![0f32; FRAME * p.channels];
        // the last frame can start past the last sample, when it holds only the pre-skip
        let from = (f * FRAME * p.channels).min(p.samples.len());
        let have = (p.samples.len() - from).min(pcm.len());
        pcm[..have].copy_from_slice(&p.samples[from..from + have]);
        let most = sizes.and_then(|s| s.get(f)).copied();
        if let Some(n) = most.filter(|_| f == 0 || most != sizes.and_then(|s| s.get(f - 1)).copied()) {
            // 50 packets a second
            enc.set_bitrate(ropus::Bitrate::Bits(n as u32 * 8 * 50)).map_err(|e| anyhow::anyhow!("setting the Opus bitrate: {e:?}"))?;
        }
        let n = enc.encode_float(&pcm, &mut buf[..most.unwrap_or(4000)]).map_err(|e| anyhow::anyhow!("encoding Opus: {e:?}"))?;
        let last = f + 1 == frames;
        let granule = if last { (total + pre_skip as usize) as u64 } else { ((f + 1) * FRAME) as u64 };
        w.write_packet(buf[..n].to_vec(), serial, if last { ogg::PacketWriteEndInfo::EndStream } else { ogg::PacketWriteEndInfo::NormalPacket }, granule)?;
    }
    drop(w);
    Ok(out)
}

/// Opus packets (as an AWC stream holds them) decoded to 16-bit samples at 48 kHz, interleaved.
pub fn decode_opus(packets: &[Vec<u8>], channels: usize) -> Result<Vec<i16>> {
    let ch = if channels == 2 { ropus::Channels::Stereo } else { ropus::Channels::Mono };
    let mut dec = ropus::Decoder::new(48_000, ch).map_err(|e| anyhow::anyhow!("making the Opus decoder: {e:?}"))?;
    let mut out = Vec::new();
    let mut buf = vec![0i16; 5760 * channels];
    for p in packets {
        let n = dec.decode(p, &mut buf, ropus::DecodeMode::Normal).map_err(|e| anyhow::anyhow!("decoding an Opus packet: {e:?}"))?;
        out.extend_from_slice(&buf[..n * channels]);
    }
    Ok(out)
}

/// An Opus stream decoded (`convert --wav`): 48 kHz, its pre-skip left out, to the samples its header gives.
pub fn of_stream(s: &crate::awc::Stream) -> Result<Pcm> {
    let channels = if s.packets.first().is_some_and(|p| p[0] & 4 != 0) { 2 } else { 1 };
    let pcm = decode_opus(&s.packets, channels)?;
    let skip = (crate::awc::PRE_SKIP as usize * channels).min(pcm.len());
    let end = s.samples.map_or(pcm.len(), |k| (skip + k as usize * channels).min(pcm.len()));
    Ok(Pcm { samples: pcm[skip..end].iter().map(|&v| v as f32 / 32768.0).collect(), channels, rate: 48_000 })
}

/// A file given for stream `s` of an AWC, as the stream takes it: an `.opus` file as it is; a 16-bit
/// mono WAV at a PCM stream's rate as it is, and for the WAV that `convert --wav` writes of an Opus stream
/// the stream's own packets (so an unedited one changes nothing); anything else that `decode` reads
/// converted: to Ogg Opus at 48 kHz with the stream's channels, or to a 16-bit mono WAV at the PCM
/// stream's rate. With `keep` the stream keeps its length and size, for a bank the game loads whole
/// (`awc::listed`): a shorter sound gets silence at its end, one that is longer by less than a packet (20 ms) loses
/// that, a longer one is refused, and Opus gets the bitrate that fills the old sound's pages. A sound that cannot
/// fill them is converted as without it.
pub fn for_stream(s: &crate::awc::Stream, ext: &str, bytes: Vec<u8>, keep: bool) -> Result<Vec<u8>> {
    // an impulse response or XMA2 sound takes its own file alone (awc::import)
    if ext == "opus" || matches!(s.codec, 0x02 | 0x05) {
        return Ok(bytes);
    }
    let p = decode(&bytes)?;
    let fit = |mut p: Pcm| {
        if let Some(old) = s.samples.filter(|_| keep) {
            let (new, old, rate) = (p.samples.len() / p.channels, old as usize, p.rate as usize);
            // the WAV vicerpf up to 0.17.0 made of a stereo sound is longer than the sound by a part of a packet
            ensure!(
                new < old + rate / 50,
                "it is {:.2} seconds long, the sound it replaces is {:.2}, and the game loads this bank whole, so its size cannot change: make it as long as the old one, or shorter, or add it to a streamed bank, one the audio metadata does not list",
                new as f64 / rate as f64,
                old as f64 / rate as f64
            );
            p.samples.resize(old * p.channels, 0.0);
        }
        Ok(p)
    };
    match s.codec {
        0x0B => {
            if ext == "wav" && p.rate == 48_000 && of_stream(s).and_then(|own| decode(&wav16(&own))).is_ok_and(|own| own.channels == p.channels && own.samples == p.samples) {
                return crate::awc::ogg_opus(s);
            }
            let stereo = s.packets.first().is_some_and(|p| p[0] & 4 != 0);
            let p = fit(conform(&p, if stereo { 2 } else { 1 }, 48_000))?;
            if keep && s.music.is_none() {
                if let Some(file) = ogg_opus_in(&p, crate::awc::paged(&s.packets)?.0.len() / crate::awc::PAGE)? {
                    return Ok(file);
                }
            }
            ogg_opus(&p)
        }
        0x00 => {
            let plain = bytes.len() >= 36 && u16::from_le_bytes([bytes[20], bytes[21]]) == 1 && u16::from_le_bytes([bytes[34], bytes[35]]) == 16;
            let same = !keep || Some(p.samples.len() as u64) == s.samples;
            if plain && p.channels == 1 && p.rate == s.rate as u32 && same {
                return Ok(bytes);
            }
            Ok(wav16(&fit(conform(&p, 1, s.rate as u32))?))
        }
        c => bail!("a stream of codec 0x{c:02X}, which is not read, so it cannot be replaced"),
    }
}

/// 16-bit PCM WAV of `p`.
pub fn wav16(p: &Pcm) -> Vec<u8> {
    let data: Vec<u8> = p.samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()).collect();
    let mut w = b"RIFF".to_vec();
    w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&(p.channels as u16).to_le_bytes());
    w.extend_from_slice(&p.rate.to_le_bytes());
    w.extend_from_slice(&(p.rate * 2 * p.channels as u32).to_le_bytes());
    w.extend_from_slice(&(2 * p.channels as u16).to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data.len() as u32).to_le_bytes());
    w.extend(data);
    w
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A 440 Hz tone at half scale, `secs` long.
    fn tone(rate: u32, channels: usize, secs: f32) -> Pcm {
        let n = (rate as f32 * secs) as usize;
        Pcm { samples: (0..n).flat_map(|i| vec![0.5 * (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin(); channels]).collect(), channels, rate }
    }

    /// A tone through WAV, the rate change and Opus comes back as a tone of about the same loudness.
    #[test]
    fn a_tone_survives_wav_resampling_and_opus() {
        let w = wav16(&tone(44_100, 2, 1.0));
        let p = decode(&w).unwrap();
        assert_eq!((p.channels, p.rate, p.samples.len()), (2, 44_100, 88_200));
        let m = conform(&p, 1, 48_000);
        assert_eq!((m.channels, m.rate, m.samples.len()), (1, 48_000, 48_000));
        let ogg = ogg_opus(&m).unwrap();
        let (packets, samples, channels) = crate::awc::read_ogg(&ogg).unwrap();
        assert_eq!((samples, channels), (48_000, 1));
        let back = decode_opus(&packets, 1).unwrap();
        let peak = back.iter().map(|s| s.unsigned_abs()).max().unwrap() as f32 / 32768.0;
        assert!((0.45..0.56).contains(&peak), "peak {peak}");
        assert!(decode(b"not sound").is_err());
    }

    /// A sound of any length is encoded whole, also when its last frame holds only the pre-skip (a length
    /// of 649 to 959 samples past a whole frame).
    #[test]
    fn a_sound_of_any_length_becomes_opus() {
        for channels in [1, 2] {
            for total in [0, 1, 648, 649, 959, 960, 961, 960 + 648, 960 + 649, 48_649] {
                let p = Pcm { samples: vec![0.25; total * channels], channels, rate: 48_000 };
                let (packets, samples, ch) = crate::awc::read_ogg(&ogg_opus(&p).unwrap()).unwrap();
                assert_eq!((packets.len(), samples, ch as usize), ((total + 312).div_ceil(960), total as u64, channels), "{total} samples, {channels} channels");
            }
        }
    }

    /// Every count of pages up to one a packet has its packet sizes, and they fill that many pages.
    #[test]
    fn packets_fill_the_pages_asked_for() {
        for frames in [1, 2, 7, 76, 151, 680] {
            for pages in 1..=frames {
                let Some(sizes) = packet_sizes(frames, pages) else {
                    assert!(frames / pages >= 160, "{frames} packets in {pages} pages");
                    continue;
                };
                let packets: Vec<Vec<u8>> = sizes.iter().map(|&n| [vec![0xF8], vec![1; n - 1]].concat()).collect();
                assert_eq!((packets.len(), crate::awc::paged(&packets).unwrap().0.len()), (frames, pages * 0x800), "{frames} packets");
            }
        }
        assert!(packet_sizes(3, 4).is_none() && packet_sizes(3, 0).is_none());
    }

    /// A bank of one Opus sound of `n` samples a channel, its packets of `size` bytes, and that sound's stream.
    pub(crate) fn opus_bank(channels: usize, n: usize, size: usize) -> (Vec<u8>, crate::awc::Stream) {
        let mut p = tone(48_000, channels, 4.0);
        p.samples.truncate(n * channels);
        let file = ogg_opus_sized(&p, Some(&vec![size; (n + 312).div_ceil(FRAME)])).unwrap();
        let (packets, samples, _) = crate::awc::read_ogg(&file).unwrap();
        assert!(packets.iter().all(|p| p.len() == size), "a constant bitrate");
        // the first count is over the channels, the second of one, as in the game's stereo sounds
        let mut d = crate::awc::tests::pack(&[(0x0B, (samples as usize * channels) as u32, 48_000, crate::awc::paged(&packets).unwrap().0)]);
        d[0x10C..0x110].copy_from_slice(&(samples as u32).to_le_bytes());
        d[0x11D] = channels as u8;
        let s = crate::awc::streams(&d).unwrap().remove(0);
        (d, s)
    }

    /// The WAV `convert --wav` writes of an Opus sound gives the sound's own packets back. Edited, it
    /// fills the old sound's pages when the bank keeps its size: a shorter one with silence after it, one that is
    /// longer by less than a packet without that part. One that is longer by a packet or more is refused.
    #[test]
    fn a_sound_keeps_its_size_in_a_bank_that_must() {
        for (channels, n, size) in [(1, 72_000, 60), (2, 100_000, 160), (1, 30_000, 700)] {
            let (d, s) = opus_bank(channels, n, size);
            let own = of_stream(&s).unwrap();
            assert_eq!((own.channels, own.samples.len()), (channels, n * channels));
            // the seek table counts over the channels too
            let table = crate::awc::paged(&s.packets).unwrap().1;
            assert_eq!(table.last(), Some(&(((s.packets.len() - 1) * FRAME * channels) as u32)));
            let put = |p: &Pcm, keep| {
                let file = for_stream(&s, "wav", wav16(p), keep).unwrap();
                crate::awc::import(&d, &[(0, file)]).unwrap()
            };
            assert!(put(&own, false) == d && put(&own, true) == d, "not edited");
            let quiet = |p: &Pcm, n: usize| Pcm { samples: p.samples[..n * channels].iter().map(|v| v * 0.5).collect(), channels, rate: p.rate };
            for len in [n, n - 7_000] {
                let new = put(&quiet(&own, len), true);
                assert_eq!(new.len(), d.len(), "{channels} channels, {len} of {n} samples");
                let back = crate::awc::streams(&new).unwrap().remove(0);
                let pcm = of_stream(&back).unwrap();
                assert_eq!((back.samples, pcm.channels), (Some(n as u64), channels));
                assert_eq!(new[0x100..0x120], d[0x100..0x120], "the same format header: both counts are the old ones");
                let peak = |x: &[f32]| x.iter().fold(0f32, |a, v| a.max(v.abs()));
                assert!((0.2..0.32).contains(&peak(&pcm.samples[..(len - 2_000) * channels])), "at half its loudness");
                assert!(len == n || peak(&pcm.samples[(len + 2_000) * channels..]) < 0.02, "silence after it");
            }
            let longer = |more: usize| Pcm { samples: own.samples.iter().cycle().take((n + more) * channels).map(|v| v * 0.5).collect(), channels, rate: own.rate };
            let new = put(&longer(FRAME - 1), true);
            assert_eq!((new.len(), &new[0x100..0x120]), (d.len(), &d[0x100..0x120]), "a part of a packet is left out");
            for more in [FRAME, 5 * FRAME, n] {
                let err = format!("{:#}", for_stream(&s, "wav", wav16(&longer(more)), true).unwrap_err());
                assert!(err.contains(&format!("the sound it replaces is {:.2}", n as f64 / 48_000.0)) && err.contains("or shorter"), "{more} samples more: {err}");
                assert!(put(&longer(more), false).len() >= 0x800, "a bank that may grow takes it");
            }
            // without `keep` it is encoded as before: at the encoder's own bitrate, and no longer than it is
            let plain = quiet(&own, n - 7_000);
            assert_eq!(for_stream(&s, "wav", wav16(&plain), false).unwrap(), ogg_opus(&decode(&wav16(&plain)).unwrap()).unwrap());
        }
        // 16-bit samples: a shorter WAV gets silence too
        let d = crate::awc::tests::pack(&[(0x00, 4, 44_100, crate::awc::tests::pcm16(&[1, -2, 300, -32768]))]);
        let s = crate::awc::streams(&d).unwrap().remove(0);
        let short = wav16(&Pcm { samples: vec![0.5, 0.5], channels: 1, rate: 44_100 });
        let made = |keep| crate::awc::import(&d, &[(0, for_stream(&s, "wav", short.clone(), keep).unwrap())]).unwrap();
        assert_eq!((made(true).len(), made(false).len()), (d.len(), d.len() - 4));
        assert_eq!(crate::awc::streams(&made(true)).unwrap()[0].pcm, crate::awc::tests::pcm16(&[16384, 16384, 0, 0]));
        // 20 ms at its own rate
        let long = |n| for_stream(&s, "wav", wav16(&Pcm { samples: vec![0.5; n], channels: 1, rate: 44_100 }), true);
        assert_eq!(crate::awc::streams(&crate::awc::import(&d, &[(0, long(4 + 881).unwrap())]).unwrap()).unwrap()[0].pcm.len(), 8);
        assert!(long(4 + 882).is_err());
    }

    /// With VICERPF_GAME_DIR: two sounds added to a bank of a prop's sounds from a WAV tone (`new_<name>.wav`
    /// and `new_<hash>.wav`) go in by their hashes, read back as the tone, and the bank's own sounds keep theirs.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn a_sound_is_added_to_a_game_bank() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        // a bank of 117 Opus sounds with all three of the header's tables (flags 0x400000, 0x200000 and 0x10000)
        let (a, e) = ctx.open(&format!("{}/audio.rpf/sfx/core.props.rpf/p0128_plastic_mouse.awc", dir.display())).unwrap();
        let d = a.read(&ctx.exe, &e.unwrap()).unwrap();
        assert_eq!(u32::from_le_bytes(d[4..8].try_into().unwrap()) & 0x61_0000, 0x61_0000);
        let ss = crate::awc::streams(&d).unwrap();
        let tmp = std::env::temp_dir().join(format!("vicerpf-addsound-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let f = tmp.join("tone.wav");
        std::fs::write(&f, wav16(&tone(44_100, 2, 3.0))).unwrap();
        let files = vec![("new_vicerpf_test_tone.wav".to_string(), f.clone()), ("new_00000001.wav".to_string(), f)];
        let out = crate::unconvert::entry(&[], &vicerpf_core::platform::XBOX_SERIES, &d, "bank.awc", 0, &files).unwrap();
        let back = crate::awc::streams(&out).unwrap();
        let hashes: Vec<u32> = back.iter().map(|s| s.hash).collect();
        let h = crate::awc::stream_hash("vicerpf_test_tone");
        assert_eq!(back.len(), ss.len() + 2);
        assert!(hashes.windows(2).all(|w| w[0] < w[1]), "sorted by hash");
        for s in &ss {
            let b = back.iter().find(|b| b.hash == s.hash).unwrap();
            assert!(b.packets == s.packets && b.samples == s.samples, "{:08x} kept", s.hash);
        }
        for n in [h, 1] {
            let s = back.iter().find(|b| b.hash == n).unwrap();
            let ch = if s.packets[0][0] & 4 != 0 { 2 } else { 1 };
            let pcm = decode_opus(&s.packets, ch).unwrap();
            let secs = (pcm.len() / ch) as f32 / 48_000.0;
            let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap() as f32 / 32768.0;
            assert!((2.9..3.2).contains(&secs) && (0.45..0.56).contains(&peak), "{n:08x}: {secs} s, peak {peak}");
        }
        assert_eq!(hashes[0], 1);
        // the loaded part's end (flag 0x400000) moved with the bytes it ends on
        let x = |b: &[u8]| u32::from_le_bytes(b[0x10..0x14].try_into().unwrap()) as usize;
        assert!(x(&out) > x(&d) && out[x(&out) - 64..x(&out)] == d[x(&d) - 64..x(&d)]);
        // a bank the game loads whole: the bank table lists it at its size (a props bank once), so a mod may not grow it
        let (m, me) = ctx.open(&format!("{}/audio.rpf/core.metadata.rpf/{:016x}", dir.display(), crate::awc::BANK_TABLE)).unwrap();
        let meta = m.read(&ctx.exe, &me.unwrap()).unwrap();
        assert_eq!(crate::awc::listed(&meta, crate::awc::bank_hash("core.props.rpf", "p0128_plastic_mouse.awc"), d.len()), 1);
        println!("{} streams, now {}; {h:08x} and 00000001 added", ss.len(), back.len());
        let _ = std::fs::remove_dir_all(tmp);
    }

    /// With VICERPF_GAME_DIR: the pause menu's music pack (8 Opus streams) decodes with ropus, and its
    /// first stream replaced from a WAV tone reads back as that tone, its length and its loudness.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn a_game_sound_is_replaced_from_a_wav() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (a, e) = ctx.open(&format!("{}/audio.rpf/sfx/core.streams.rpf/02d70d891ec849a9", dir.display())).unwrap();
        let d = a.read(&ctx.exe, &e.unwrap()).unwrap();
        let ss = crate::awc::streams(&d).unwrap();
        assert!(ss.len() >= 2 && ss.iter().all(|s| s.codec == 0x0B));
        for s in &ss {
            let ch = if s.packets[0][0] & 4 != 0 { 2 } else { 1 };
            let pcm = decode_opus(&s.packets, ch).unwrap();
            assert!(pcm.len() / ch >= s.samples.unwrap_or(0) as usize, "{:08x}", s.hash);
        }
        let tmp = std::env::temp_dir().join(format!("vicerpf-sound-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let f = tmp.join("tone.wav");
        std::fs::write(&f, wav16(&tone(44_100, 2, 3.0))).unwrap();
        let name = format!("000_{:08x}.wav", ss[0].hash);
        let out = crate::unconvert::entry(&[], &vicerpf_core::platform::XBOX_SERIES, &d, "music.awc", 0, &[(name, f)]).unwrap();
        let back = crate::awc::streams(&out).unwrap();
        let ch = if back[0].packets[0][0] & 4 != 0 { 2 } else { 1 };
        let pcm = decode_opus(&back[0].packets, ch).unwrap();
        let secs = (pcm.len() / ch) as f32 / 48_000.0;
        assert!((2.9..3.2).contains(&secs), "{secs} s");
        let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap() as f32 / 32768.0;
        assert!((0.45..0.56).contains(&peak), "peak {peak}");
        assert_eq!(back[1].packets, ss[1].packets, "the other streams keep their packets");
        println!("{} streams; stream 0 now {secs:.2} s at peak {peak:.2}", ss.len());
        let _ = std::fs::remove_dir_all(tmp);
    }
}
