//! Texture stores (`.ttpf`, the RDS5 files under `data/ttdb` beside the archives): their tables read as
//! the game reads them, and a store written again with textures replaced (`<store>.ttpf/<texture>.png`
//! in a mod folder). docs/FORMAT.md, "Texture stores", has the layout and the game code it rests on.
//!
//! The game finds a texture's bytes through the chunk table alone (0x144FFD520), and what it checks is
//! kept: chunk words in ascending virtual order (a binary search, 0x144FFD5B0); a compressed chunk read
//! whole and from its start (0x144FFD65A, 0x144FFD66C), so a replaced texture keeps its chunks' virtual
//! bounds and the index (ETPF) is not touched unless a texture is added; a chunk's stored size the gap to
//! the next word's offset less its pad (0x144FFD6DC to 0x144FFD6FB); file offsets computed in 32 bits
//! (0x144FFD6FD), so a store stays under 4 GiB; at most 65,535 textures (0x143BDD92B) and a virtual space
//! under 8 GiB (a descriptor's 21-bit page). A replaced chunk is written as zlib (codec 8, as 918,223 of the package's 1,026,833
//! chunks are) or stored (codec 0, `mod live`), never BCPack, which vicerpf cannot encode. Every other
//! chunk keeps its bytes and its place within a 4 KiB page.

use crate::texture;
use anyhow::{anyhow, bail, ensure, Context, Result};
use rayon::prelude::*;
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use vicerpf_core::platform::{Platform, PLATFORMS};

const ZLIB: u64 = 8;

/// A chunk word's virtual start: bits 30 to 51 are its 4 KiB page (0x144FFD619).
fn vstart(w: u64) -> u64 {
    (w >> 18) & 0x3_FFFF_F000
}
/// Its file offset: the low 32 bits times 256, in 32 bits (0x144FFD6FD).
fn off(w: u64) -> u64 {
    (w & 0xFF_FFFF) << 8
}
/// Its codec, bits 26 to 29: 0 stored, 8 zlib, 1 to 7 BCPack of a block format (0x144FFD727).
fn codec(w: u64) -> u64 {
    (w >> 26) & 0xF
}
/// The zero bytes at the end of its stored bytes (0x144FFD6DE).
fn pad(w: u64) -> u64 {
    w >> 52
}

fn read_at(f: &mut std::fs::File, at: u64, len: usize) -> Result<Vec<u8>> {
    f.seek(SeekFrom::Start(at))?;
    let mut b = vec![0u8; len];
    f.read_exact(&mut b)?;
    Ok(b)
}

/// One chunk of a texture (`Store::chunks`).
pub struct Chunk {
    /// Its word in the chunk table.
    pub index: usize,
    /// Its file offset.
    pub offset: u64,
    /// Its stored bytes, less the pad.
    pub stored: u64,
    /// 0 stored, 8 zlib, 1 to 7 BCPack.
    pub codec: u64,
    /// Where its inflated bytes start in the texture's.
    pub start: u64,
    /// The bytes it inflates to.
    pub size: u64,
    /// The levels whose bytes it holds, 0 the largest.
    pub levels: Vec<u32>,
}

impl Chunk {
    /// The codec by name.
    pub fn how(&self) -> &'static str {
        match self.codec {
            0 => "stored",
            ZLIB => "zlib",
            _ => "bcpack",
        }
    }

    /// As JSON: offset, stored, codec, size, start, levels and the chunk table's word.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({ "offset": self.offset, "stored": self.stored, "codec": self.how(), "size": self.size, "start": self.start, "levels": self.levels, "word": self.index })
    }
}

/// A store's tables.
pub struct Store {
    pub path: PathBuf,
    /// The table at +0x10: word 0 points to the index, then one word a chunk, the last the end.
    words: Vec<u64>,
    pub textures: Vec<bcpack::ttpf::Texture>,
    /// The platform of the store, as its stores see it (its tile modes).
    platform: &'static Platform,
    /// The index as read: `ETPF`, the count, the descriptors and the hashes (`write` adds to it).
    index: Vec<u8>,
    /// A PS5 store: the index, then the virtual space as it is (no chunk table, nothing compressed), so a word's
    /// virtual start is its file offset. Its words are made up, one where each texture's levels start and end.
    plain: bool,
}

/// The textures of an index (`ETPF`, the count, a 16-byte descriptor each, then a 64-bit hash each), as
/// bcpack-rs reads them.
fn textures_of(data: &[u8]) -> Vec<bcpack::ttpf::Texture> {
    let count = u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
    let u = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
    (0..count)
        .map(|i| {
            let o = 16 + 16 * i;
            let (d0, d1, d2) = (u(o), u(o + 4), u(o + 8));
            let h = 16 + 16 * count + 8 * i;
            bcpack::ttpf::Texture {
                index: i,
                hash: u(h) as u64 | (u(h + 4) as u64) << 32,
                width: (d0 & 0x3FFF) + 1,
                height: ((d0 >> 14) & 0x3FFF) + 1,
                mips: ((d0 >> 28) + (d1 & 7)).max(1),
                non_tail: d1 & 7,
                dimension: (d1 >> 21) & 3,
                dxgi: (d1 & 0x3FF) >> 3,
                array_size: ((d1 >> 10) & 0x7FF) + 1,
                tile_mode: (d1 >> 24) & 0xF,
                vstart: ((d2 & 0x1F_FFFF) as u64) << 12,
            }
        })
        .collect()
}

impl Store {
    /// The header, the chunk table and the index (ETPF), checked as the game reads them.
    pub fn open(path: &Path) -> Result<Store> {
        Store::open_in(&PLATFORMS, path)
    }

    /// `open` for a store of one of `platforms`, the one whose magic it starts with.
    fn open_in(platforms: &[&'static Platform], path: &Path) -> Result<Store> {
        let mut f = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let size = f.metadata()?.len();
        let magics = || platforms.iter().map(|p| format!("{} for {}", String::from_utf8_lossy(p.store_magic), p.name)).collect::<Vec<_>>().join(", ");
        let h = read_at(&mut f, 0, 0x18).with_context(|| format!("not a texture store ({})", magics()))?;
        let platform = platforms.iter().find(|p| h[..4] == p.store_magic[..]).map(|p| p.stores).with_context(|| format!("not a texture store ({})", magics()))?;
        if &h[..4] == b"ETPF" {
            return Store::open_plain(f, path, platform, size);
        }
        let n = u32::from_le_bytes(h[4..8].try_into()?) as usize;
        ensure!((3..1 << 24).contains(&n), "a chunk table of {n} words");
        let t = read_at(&mut f, 0x10, 8 * n).context("the chunk table runs past the end")?;
        let words: Vec<u64> = t.chunks_exact(8).map(|w| u64::from_le_bytes(w.try_into().unwrap())).collect();
        ensure!(size < 1 << 32, "{size} bytes: the game reads a store's offsets in 32 bits");
        let end = words[n - 1];
        ensure!(off(end) == size, "the end word says {} bytes, the file is {size}", off(end));
        for k in 1..n - 1 {
            let (w, next) = (words[k], words[k + 1]);
            ensure!(vstart(next) > vstart(w), "chunk {k}: virtual starts not ascending");
            ensure!(off(next) > off(w) && pad(w) < off(next) - off(w), "chunk {k}: no stored bytes");
            ensure!(codec(w) <= ZLIB, "chunk {k}: codec {} is not one the game's stores use", codec(w));
        }
        ensure!(off(words[1]) >= 0x10 + 8 * n as u64, "the first chunk overlaps the table");
        // the index: `ETPF`, bit 1 of byte +5 (0x143BDD4EE), the count at +8, then 16-byte descriptors and the hashes
        let at = (words[0] & 0xFFFF_FFFF) << 8;
        let e = read_at(&mut f, at, 16).context("no ETPF index")?;
        ensure!(&e[..4] == b"ETPF" && e[5] & 2 != 0, "no ETPF index at 0x{at:X}");
        let count = u32::from_le_bytes(e[8..12].try_into()?) as usize;
        ensure!(count < 1 << 20 && at + 16 + 24 * count as u64 <= off(words[1]), "an index of {count} textures");
        let data = read_at(&mut f, at, 16 + 24 * count)?;
        let d = |i: usize, k: usize| u32::from_le_bytes(data[16 + 16 * i + 4 * k..][..4].try_into().unwrap());
        let mut textures = textures_of(&data);
        for (i, t) in textures.iter_mut().enumerate() {
            // the levels the store holds, as the game counts them (the platform's `store_levels`)
            t.mips = (platform.store_levels)(d(i, 0), d(i, 1));
        }
        Ok(Store { path: path.to_path_buf(), words, textures, platform, index: data, plain: false })
    }

    /// A PS5 store (`plain`): the index at the start, each texture at the 4 KiB page its descriptor names, laid out
    /// as in an Xbox store's virtual space (`ps5_stores_read_like_the_xbox_ones`).
    fn open_plain(mut f: std::fs::File, path: &Path, platform: &'static Platform, size: u64) -> Result<Store> {
        let e = read_at(&mut f, 0, 16)?;
        let count = u32::from_le_bytes(e[8..12].try_into()?) as usize;
        ensure!(count < 1 << 20 && 16 + 24 * count as u64 <= size, "an index of {count} textures");
        let data = read_at(&mut f, 0, 16 + 24 * count)?;
        let d = |i: usize, k: usize| u32::from_le_bytes(data[16 + 16 * i + 4 * k..][..4].try_into().unwrap());
        let mut textures = textures_of(&data);
        for (i, t) in textures.iter_mut().enumerate() {
            t.mips = (platform.store_levels)(d(i, 0), d(i, 1));
        }
        ensure!(size % 4096 == 0 && size < 1 << 34, "{size} bytes: not whole pages under 16 GiB");
        let word = |v: u64| v << 18; // a stored chunk at virtual (and file) offset v
        let mut st = Store { path: path.to_path_buf(), words: Vec::new(), textures, platform, index: data, plain: true };
        let mut cuts: Vec<u64> = st.textures.iter().map(|t| t.vstart).chain([size]).collect();
        // where each texture's levels end, an array's after all its slices (a cube map's faces are found otherwise),
        // when that is before the next texture: one that runs past it is laid out some other way, and is not read
        let mut starts: Vec<u64> = st.textures.iter().map(|t| t.vstart).chain([size]).collect();
        starts.sort_unstable();
        let next = |v: u64| starts[starts.partition_point(|&s| s <= v)..].first().copied().unwrap_or(size);
        cuts.extend(st.textures.iter().filter(|t| !t.is_cube()).filter_map(|t| {
            let end = t.vstart + st.form(&bcpack::ttpf::Texture { array_size: 1, ..t.clone() }).ok()?.1 * t.array_size as u64;
            (end <= next(t.vstart)).then_some(end)
        }));
        cuts.retain(|&v| v >= 16 + 24 * count as u64 && v <= size);
        cuts.sort_unstable();
        cuts.dedup();
        st.words = [0].into_iter().chain(cuts.into_iter().map(word)).collect();
        ensure!(st.words.len() >= 3, "a store with no textures");
        Ok(st)
    }

    /// Whether `len` bytes from `t`'s start stay in its own space: in a PS5 store (`plain`) a made-up chunk can end
    /// where another texture starts.
    fn fits(&self, t: &bcpack::ttpf::Texture, len: u64) -> bool {
        !self.plain || self.textures.iter().all(|o| o.vstart <= t.vstart || o.vstart >= t.vstart + len)
    }

    /// Whether a PS5 store holds only zeros from `len` bytes after `t`'s start up to the next texture, as it does
    /// after the levels of the textures vicerpf reads. Bytes there mean slices laid out otherwise (an R16 array of
    /// ttdb_graphics fills twice the room its tiles give, as on Xbox). True for an Xbox store.
    fn zeros_after(&self, t: &bcpack::ttpf::Texture, len: u64) -> bool {
        if !self.plain {
            return true;
        }
        let next = self.textures.iter().map(|o| o.vstart).filter(|&v| v > t.vstart).min().unwrap_or(vstart(*self.words.last().unwrap()));
        let Some(gap) = next.checked_sub(t.vstart + len) else { return false };
        std::fs::File::open(&self.path).and_then(|mut f| {
            f.seek(SeekFrom::Start(t.vstart + len))?;
            let mut b = vec![0u8; gap as usize];
            f.read_exact(&mut b)?;
            Ok(b.iter().all(|&x| x == 0))
        }).unwrap_or(false)
    }

    /// Where a PS5 store's cube maps `t` start, after the snapshots streamed before them: with no chunks to name,
    /// the whole cube from level n down to level 1 (n the tile mode less 9), as the Xbox build's chunks hold them,
    /// each with 2 more pages a face from 128 px up (as ViceViewerVI's notes have it, MIT). All 375 cube maps of
    /// lighting.ttpf read the same as the Xbox build's this way.
    fn snapshots(&self, t: &bcpack::ttpf::Texture) -> Result<u64> {
        (1..=(t.tile_mode.saturating_sub(9)).min(t.mips - 1))
            .map(|l| {
                let (w, h) = ((t.width >> l).max(1), (t.height >> l).max(1));
                let chain = self.form(&bcpack::ttpf::Texture { array_size: 1, tile_mode: 1, width: w, height: h, mips: t.mips - l, ..t.clone() })?.1;
                Ok((chain + if w.max(h) >= 128 { 0x2000 } else { 0 }) * t.array_size as u64)
            })
            .sum()
    }

    /// Whether this is a PS5 store (`plain`).
    pub fn is_plain(&self) -> bool {
        self.plain
    }

    /// The texture a file stem names: 16 hex digits, or a name (its name64, the store's key).
    pub fn find(&self, stem: &str) -> Option<&bcpack::ttpf::Texture> {
        let hash = key(stem);
        self.textures.iter().find(|t| t.hash == hash)
    }

    /// The texture a new one of `w` x `h` takes its form from (format, tile mode, levels, chunk cuts):
    /// one vicerpf reads, of that size, BC7 sRGB (DXGI 99) before BC7 (98), BC3 sRGB (78), BC3 (77) and
    /// any other format; among those of one format, the form most textures of that size have. With `dxgi`, the format
    /// of a DDS, only one of that format does: its own, or else its sRGB or UNORM form.
    fn donor(&self, w: u32, h: u32, dxgi: Option<u32>) -> Option<&bcpack::ttpf::Texture> {
        let same: Vec<_> = self.textures.iter().filter(|t| t.width == w && t.height == h && dxgi.is_none_or(|f| texture::unorm(f) == texture::unorm(t.dxgi)) && readable(self.platform, t)).collect();
        let count = |t: &&bcpack::ttpf::Texture| same.iter().filter(|x| (x.dxgi, x.tile_mode, x.mips) == (t.dxgi, t.tile_mode, t.mips)).count();
        let rank = |t: &&bcpack::ttpf::Texture| [99, 98, 78, 77].iter().position(|&f| f == t.dxgi).unwrap_or(4);
        same.iter().copied().min_by_key(|t| (dxgi.is_some_and(|f| f != t.dxgi), rank(&t), std::cmp::Reverse(count(&t)), t.index))
    }

    /// The smallest other size that holds `w` x `h` and at which `donor` gives BC7 or BC3.
    fn soft_size(&self, w: u32, h: u32) -> Option<(u32, u32)> {
        let fits = |t: &&bcpack::ttpf::Texture| t.width >= w && t.height >= h && (t.width, t.height) != (w, h) && [99, 98, 78, 77].contains(&t.dxgi) && readable(self.platform, t);
        self.textures.iter().filter(fits).map(|t| (t.width, t.height)).min_by_key(|&(a, b)| (a as u64 * b as u64, a))
    }

    /// `t` for texture.rs (without its bytes), and the chunk words its levels fill.
    fn layout(&self, t: &bcpack::ttpf::Texture) -> Result<(texture::Texture, Range<usize>)> {
        let (tex, total) = self.form(t)?;
        let k0 = self.word_at(t.vstart).context("the texture does not start a chunk")?;
        let k1 = self.word_at(t.vstart + total).filter(|_| self.fits(t, total)).context("the texture's levels do not end a chunk")?;
        Ok((tex, k0..k1))
    }

    /// `t` for texture.rs (without its bytes), and its levels' size.
    fn form(&self, t: &bcpack::ttpf::Texture) -> Result<(texture::Texture, u64)> {
        ensure!(readable(self.platform, t), "DXGI format {}, tile mode {}, {} slices: vicerpf reads a store's textures of one slice, in a format and a tile mode its platform and src/texture.rs lay out", t.dxgi, t.tile_mode, t.array_size);
        let tex = texture::Texture {
            name: format!("{:016x}", t.hash),
            width: t.width,
            height: t.height,
            depth: 1,
            kind: 1,
            levels: t.mips,
            format: (self.platform.format)(t.dxgi as u8),
            tile_mode: t.tile_mode as u8,
            platform: self.platform,
            data: Vec::new(),
            at: 0,
        };
        let tiling = (self.platform.tiling)(tex.tile_mode).with_context(|| format!("tile mode {} is not supported", t.tile_mode))?;
        let elem = tex.format.bytes.with_context(|| format!("DXGI format {} is not supported", t.dxgi))?;
        let pat = (tiling.pattern)(elem, tex.format.block).with_context(|| format!("no tile pattern for DXGI format {}", t.dxgi))?;
        let (_, total) = (tiling.mips)(pat, elem as u64, if tex.format.block { 4 } else { 1 }, t.width, t.height, t.mips).context("unsupported mip layout")?;
        Ok((tex, total))
    }

    /// Where each texture is in the file: its hash and the stored bytes from its first chunk to the next
    /// texture's (a texture that does not start a chunk is left out).
    pub fn spans(&self) -> Vec<(u64, Range<u64>)> {
        let mut starts: Vec<u64> = self.textures.iter().map(|t| t.vstart).collect();
        starts.sort_unstable();
        self.textures
            .iter()
            .filter_map(|t| {
                let k0 = self.word_at(t.vstart)?;
                let end = starts[starts.partition_point(|&v| v <= t.vstart)..].first().copied().unwrap_or(u64::MAX);
                let k1 = (1 + self.words[1..].partition_point(|&w| vstart(w) < end)).min(self.words.len() - 1);
                Some((t.hash, off(self.words[k0])..off(self.words[k1])))
            })
            .collect()
    }

    /// The word whose chunk starts at virtual offset `v` (the end word for the end).
    fn word_at(&self, v: u64) -> Option<usize> {
        self.words[1..].binary_search_by_key(&v, |&w| vstart(w)).ok().map(|i| i + 1)
    }

    /// The decoded bytes of chunks `k` (stored, zlib, or BCPack of the texture's block format `mode`).
    fn read(&self, f: &mut std::fs::File, k: Range<usize>, mode: Option<bcpack::format::Mode>) -> Result<Vec<u8>> {
        let (window, quads) = (bcpack::bc1::Window::default_table(), bcpack::bc1::QuadTable::default_table());
        let mut out = Vec::new();
        for k in k {
            let (w, next) = (self.words[k], self.words[k + 1]);
            let vlen = (vstart(next) - vstart(w)) as usize;
            let raw = if self.plain { read_at(f, vstart(w), vlen)? } else { read_at(f, off(w), (off(next) - off(w)) as usize)? };
            let bytes = match codec(w) {
                0 => raw.get(..vlen).context("a stored chunk shorter than its virtual size")?.to_vec(),
                ZLIB => {
                    let mut v = Vec::with_capacity(vlen);
                    flate2::read::ZlibDecoder::new(&raw[..raw.len() - pad(w) as usize]).take(vlen as u64).read_to_end(&mut v)?;
                    v
                }
                c => {
                    let m = mode.filter(|m| m.codec() as u64 == c << 2).with_context(|| format!("chunk {k} is BCPack (codec {c}), which bcpack-rs does not decode for this texture's format"))?;
                    bcpack::decode_chunk(m, &raw, vlen / m.block_bytes(), &window, &quads).map_err(|e| anyhow::anyhow!("chunk {k}: {e}"))?.blocks
                }
            };
            ensure!(bytes.len() == vlen, "chunk {k}: {} bytes decoded, {vlen} expected", bytes.len());
            out.extend_from_slice(&bytes);
        }
        Ok(out)
    }

    /// The chunks of `t` as the game reads them, in order: where each is in the file, how it is stored, the bytes it
    /// inflates to and the levels whose bytes it holds (`texture chunks`).
    pub fn chunks(&self, t: &bcpack::ttpf::Texture) -> Result<Vec<Chunk>> {
        let (tex, k) = self.layout(t)?;
        // texture.rs lays the levels out against bytes of the chunks' length
        let tex = texture::Texture { data: vec![0; (vstart(self.words[k.end]) - vstart(self.words[k.start])) as usize], ..tex };
        let places = texture::level_places(&tex)?;
        let base = vstart(self.words[k.start]);
        Ok(k.map(|i| {
            let (w, next) = (self.words[i], self.words[i + 1]);
            let (from, to) = (vstart(w) - base, vstart(next) - base);
            Chunk {
                index: i,
                offset: if self.plain { vstart(w) } else { off(w) },
                stored: if self.plain { to - from } else { off(next) - off(w) - pad(w) },
                codec: if self.plain { 0 } else { codec(w) },
                start: from,
                size: to - from,
                levels: places.iter().enumerate().filter(|(_, (o, l))| *o < to && o + l > from).map(|(n, _)| n as u32).collect(),
            }
        })
        .collect())
    }

    /// The texture whose chunks hold file offset `at`, and that chunk's place among them.
    pub fn at_offset(&self, at: u64) -> Option<(&bcpack::ttpf::Texture, usize)> {
        self.textures.iter().find_map(|t| {
            let cs = self.chunks(t).ok()?;
            cs.iter().position(|c| (c.offset..c.offset + c.stored.max(1)).contains(&at)).map(|i| (t, i))
        })
    }

    /// `t` with `img` at level 0 and every other level made from it (`texture::replace`), cut into its chunks'
    /// inflated bytes: what each of the game's reads of them gives once inflated (`texture encode --store`).
    pub fn encode_chunks(&self, t: &bcpack::ttpf::Texture, img: &texture::Image) -> Result<Vec<(Chunk, Vec<u8>)>> {
        let (tex, _) = self.texture(t)?;
        let mut data = tex.data.clone();
        texture::replace(&mut data, &tex, img)?;
        Ok(self.chunks(t)?.into_iter().map(|c| {
            let b = data[c.start as usize..(c.start + c.size) as usize].to_vec();
            (c, b)
        }).collect())
    }

    /// `t` as a dictionary texture holding all its levels' bytes.
    pub fn texture(&self, t: &bcpack::ttpf::Texture) -> Result<(texture::Texture, Range<usize>)> {
        let (mut tex, k) = self.layout(t)?;
        let mode = bcpack::pixels::mode_from_dxgi(t.dxgi).map(|m| m.0);
        tex.data = self.read(&mut std::fs::File::open(&self.path)?, k.clone(), mode)?;
        Ok((tex, k))
    }

    /// Level 0 of `t` as PNG the way `convert` writes it: texture.rs over the texture's own chunks (bcpack-rs
    /// decodes BCPack chunks). bcpack-rs's own whole-store reading counts a texture's levels otherwise and gets
    /// level 0 of some small textures wrong (a 4 x 4 one of ttdb_maps_5_7 comes out black).
    pub fn png(&self, t: &bcpack::ttpf::Texture) -> Result<Vec<u8>> {
        let (tex, _) = self.texture(t)?;
        texture::png(&tex, &texture::level0(&tex)?)
    }

    /// An array or cube maps of a pixel format, which bcpack-rs does not lay out, as texture.rs's slices. In an
    /// array each level holds every slice in turn (a tail tile a slice), as bcpack-rs reads arrays of block
    /// formats: of the eight that tell the orders apart, every one's level 1 is its level 0 halved read this
    /// way (`pixel_arrays_read_level_major`). Cube maps are read as bcpack-rs reads them: faces in turn, each
    /// a whole chain in the 4 KiB tiles of tile mode 1, from the chunk the tile mode (9 to 12) names.
    pub fn array_slices(&self, t: &bcpack::ttpf::Texture) -> Result<(texture::Texture, Vec<Vec<Vec<u8>>>)> {
        if t.is_cube() {
            ensure!(t.array_size % 6 == 0 && t.width == t.height, "cube maps of {} faces, {} x {}", t.array_size, t.width, t.height);
            let (tex, total) = self.form(&bcpack::ttpf::Texture { array_size: 1, tile_mode: 1, ..t.clone() })?;
            let k0 = self.word_at(t.vstart).context("the cube maps do not start a chunk")?;
            let base = if self.plain {
                self.snapshots(t)?
            } else {
                vstart(*self.words.get(k0 + (t.tile_mode - 9) as usize).context("no chunk for the tile mode's snapshot")?) - t.vstart
            };
            let end = base + total * t.array_size as u64;
            let k1 = (k0..self.words.len()).find(|&k| vstart(self.words[k]) >= t.vstart + end).context("the faces run past the store")?;
            let data = self.read(&mut std::fs::File::open(&self.path)?, k0..k1, None)?;
            ensure!(data.len() as u64 >= end, "{} bytes for faces that end at {end}", data.len());
            let faces = (0..t.array_size as u64).map(|f| texture::levels(&texture::Texture { data: data[(base + f * total) as usize..(base + (f + 1) * total) as usize].to_vec(), name: String::new(), ..tex })).collect::<Result<Vec<_>>>()?;
            return Ok((texture::Texture { depth: t.array_size, kind: 2, ..tex }, faces));
        }
        let (tex, places, total, data) = self.array_bytes(t)?;
        let slices = (0..t.array_size as u64).map(|s| texture::levels(&texture::Texture { data: level_major(&data, &places, total, t.array_size as u64, s), name: String::new(), ..tex })).collect::<Result<Vec<_>>>()?;
        Ok((texture::Texture { depth: t.array_size, ..tex }, slices))
    }

    /// For `array_slices`: one slice's layout, its levels' places and size, and the array's decoded bytes.
    fn array_bytes(&self, t: &bcpack::ttpf::Texture) -> Result<(texture::Texture, Vec<vicerpf_core::platform::Place>, u64, Vec<u8>)> {
        ensure!(t.array_size > 1 && !t.is_cube(), "not an array of 2D textures");
        let (tex, _) = self.form(&bcpack::ttpf::Texture { array_size: 1, ..t.clone() })?;
        let tiling = (self.platform.tiling)(tex.tile_mode).context("tile mode")?;
        let elem = tex.format.bytes.context("format")?;
        let pat = (tiling.pattern)(elem, tex.format.block).context("pattern")?;
        let (places, total) = (tiling.mips)(pat, elem as u64, if tex.format.block { 4 } else { 1 }, t.width, t.height, t.mips).context("unsupported mip layout")?;
        let k0 = self.word_at(t.vstart).context("the array does not start a chunk")?;
        // an array whose slices take more room than the tile pattern gives (an R16 one of 1.0.2.1: twice) is laid out
        // some way vicerpf does not know: not read, as volumes are, rather than a failure
        let Some(k1) = self.word_at(t.vstart + total * t.array_size as u64).filter(|_| self.fits(t, total * t.array_size as u64) && self.zeros_after(t, total * t.array_size as u64)) else {
            return Err(anyhow::Error::new(crate::convert::NotRead("store arrays laid out otherwise")).context(format!("{} slices of DXGI {}: they take more room than their tiles give, a layout vicerpf does not know", t.array_size, t.dxgi)));
        };
        let data = self.read(&mut std::fs::File::open(&self.path)?, k0..k1, bcpack::pixels::mode_from_dxgi(t.dxgi).map(|m| m.0))?;
        Ok((tex, places, total, data))
    }

    /// The store as bcpack-rs reads it, for `slices_dds`.
    pub fn upstream(&self) -> Result<(bcpack::ttpf::Store, Vec<bcpack::ttpf::Texture>)> {
        let st = bcpack::ttpf::Store::open(&self.path)?;
        let t = st.textures()?;
        Ok((st, t))
    }
}

impl Store {
    /// An array or cube maps of a PS5 store as DDS, the file `slices_dds` writes for the same texture of an Xbox
    /// store: block formats through bcpack-rs's DDS writer, pixel formats through texture.rs's.
    pub fn plain_slices_dds(&self, t: &bcpack::ttpf::Texture) -> Result<Vec<u8>> {
        let (tex, slices) = self.array_slices(t)?;
        if !tex.format.block {
            return Ok(texture::dds_slices(&tex, &slices));
        }
        let chains: Vec<Vec<&[u8]>> = slices.iter().map(|l| l.iter().map(Vec::as_slice).collect()).collect();
        let refs: Vec<&[&[u8]]> = chains.iter().map(Vec::as_slice).collect();
        Ok(bcpack::ttpf::dds_subresources(&refs, t.width, t.height, t.dxgi, t.is_cube())?)
    }
}

/// Slice `s` of `n` of an array whose levels each hold every slice in turn, as one texture's bytes.
fn level_major(data: &[u8], places: &[vicerpf_core::platform::Place], total: u64, n: u64, s: u64) -> Vec<u8> {
    let mut own = vec![0u8; total as usize];
    for p in places {
        let at = (p.off * n + p.len * s) as usize;
        own[p.off as usize..(p.off + p.len) as usize].copy_from_slice(&data[at..at + p.len as usize]);
    }
    own
}

/// An array or a cube map of a store as DDS: every slice (cube faces +X, -X, +Y, -Y, +Z, -Z) with its levels,
/// bcpack-rs's decoding and layout. texture.rs lays out one slice only.
pub fn slices_dds(up: &(bcpack::ttpf::Store, Vec<bcpack::ttpf::Texture>), hash: u64) -> Result<Vec<u8>> {
    let tex = up.1.iter().find(|x| x.hash == hash).context("bcpack-rs does not list the texture")?;
    ensure!((1..=2048).contains(&tex.array_size), "{} slices", tex.array_size);
    let (window, quads) = (bcpack::bc1::Window::default_table(), bcpack::bc1::QuadTable::default_table());
    let surfaces = bcpack::TextureDecoder::new(&up.0, &window, &quads).subresources(tex)?;
    let m = surfaces.first().and_then(|l| l.first()).context("no slices")?;
    let chains: Vec<Vec<&[u8]>> = surfaces.iter().map(|l| l.iter().map(|m| m.blocks.as_slice()).collect()).collect();
    let refs: Vec<&[&[u8]]> = chains.iter().map(Vec::as_slice).collect();
    Ok(bcpack::ttpf::dds_subresources(&refs, m.width, m.height, tex.dxgi, tex.is_cube())?)
}

/// Whether vicerpf reads `t` of a store of `platform`: one slice, a tile mode the platform lays out (0 to 3
/// on Xbox Series), a format whose elements texture.rs lays out in that tile mode. The stores' other
/// textures (arrays, cube maps, and pixel formats of 2, 4 and 8 bytes in 64 KiB tiles, whose patterns are
/// not known) are not read.
fn readable(platform: &Platform, t: &bcpack::ttpf::Texture) -> bool {
    let f = (platform.format)(t.dxgi as u8);
    t.array_size == 1 && f.bytes.zip((platform.tiling)(t.tile_mode as u8)).is_some_and(|(b, tl)| (tl.pattern)(b, f.block).is_some())
}

/// The hash a file stem names: 16 hex digits (also as the last part after a label, as `convert` writes a
/// labelled texture: `jet.sticker_3.38bd28950eaed980`), or a name (its name64, the store's key).
pub(crate) fn key(stem: &str) -> u64 {
    let last = stem.rsplit('.').next().unwrap_or(stem);
    match u64::from_str_radix(last, 16) {
        Ok(h) if last.len() == 16 => h,
        _ => vicerpf_core::hash::name64(stem),
    }
}

/// A texture's new chunks.
pub struct Edit {
    pub hash: u64,
    /// its chunk words; empty for a texture the store did not have (`new`)
    k: Range<usize>,
    /// an added texture: its donor's descriptor and the virtual length of each chunk
    new: Option<([u8; 16], Vec<u64>)>,
    codec: u64,
    chunks: Vec<Vec<u8>>,
    /// level 0's elements as they now are (texture.rs), for reading the store back
    level0: Vec<u8>,
    /// the member it comes from (the last file of the texture)
    file: String,
    /// a texture the store has, given at another size: written as an added one, its old entry replaced
    replaces: bool,
    /// its picture has half see-through pixels and its format, BC1, none: the smallest larger size with a form that keeps them
    hard: Option<Option<(u32, u32)>>,
}

impl Edit {
    /// The member that adds a texture the store did not have; None for a replacement.
    pub fn added(&self) -> Option<&str> {
        self.new.as_ref().filter(|_| !self.replaces).map(|_| self.file.as_str())
    }
}

/// The width and height that the file of a texture gives, a `.dds` or a PNG by its `name`, and the DXGI format of a DDS.
fn file_form((name, path): &(String, PathBuf)) -> Result<(u32, u32, Option<u32>)> {
    let b = std::fs::read(path)?;
    if name.to_ascii_lowercase().ends_with(".dds") {
        let d = texture::dds_form(&b, "")?;
        return Ok((d.width, d.height, Some(d.dxgi)));
    }
    let p = texture::read_png(&b)?;
    Ok((p.width, p.height, None))
}

/// ` in DXGI format 83`, for a DDS.
fn in_format(dxgi: Option<u32>) -> String {
    dxgi.map_or_else(String::new, |f| format!(" in DXGI format {f}"))
}

/// The textures `files` (`<texture>.png` or `.dds`, in mod order: a later file of one texture wins)
/// replace, as new chunks: zlib, or stored when `stored`. A texture whose image is already its level 0
/// (a DDS: whose bytes are already its levels') gets none, unless `stored` (`mod live` then writes its
/// edits in place). Two files for one texture in one folder are an error. Errors name the file's member.
pub fn edits(st: &Store, files: &[(String, PathBuf)], stored: bool) -> (Vec<Edit>, Vec<String>) {
    let (edits, errors) = edits_or_errors(st, files, stored);
    (edits, errors.iter().map(|(f, e)| format!("{f}: {e:#}")).collect())
}

/// `edits`, with each error as (the file's name, its cause).
fn edits_or_errors(st: &Store, files: &[(String, PathBuf)], stored: bool) -> (Vec<Edit>, Vec<(String, anyhow::Error)>) {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let mut by: Vec<(u64, Vec<&(String, PathBuf)>)> = Vec::new();
    for f in files {
        let Some(stem) = f.0.rsplit_once('.').filter(|x| ["png", "dds"].contains(&x.1.to_ascii_lowercase().as_str())).map(|x| x.0) else {
            errors.push((f.0.clone(), anyhow!("a texture of a store is replaced by a .png or a .dds")));
            continue;
        };
        let hash = key(stem);
        match by.iter_mut().find(|b| b.0 == hash) {
            Some(b) => b.1.push(f),
            None => by.push((hash, vec![f])),
        }
    }
    // in the order of the files, the errors too
    let mut jobs = Vec::new();
    for (hash, fs) in by {
        // a texture the store does not have is added, in the form of one of its size (`donor`)
        let (t, new, replaces) = match st.textures.iter().find(|t| t.hash == hash) {
            // a file of another size than the texture's takes the form of one of its new size, as an added one does
            Some(t) => match file_form(fs.last().unwrap()) {
                Ok((w, h, dxgi)) if (w, h) != (t.width, t.height) => match st.donor(w, h, dxgi) {
                    Some(d) => (d, true, true),
                    None => {
                        jobs.push(Err((fs.last().unwrap().0.clone(), anyhow!("texture {hash:016x} is {} x {}; at {w} x {h} it takes the form of a texture of that size{}, and {} has none vicerpf reads", t.width, t.height, in_format(dxgi), st.path.display()))));
                        continue;
                    }
                },
                _ => (t, false, false),
            },
            None => {
                let f = fs.last().unwrap();
                // a store named `_<i>_<n>` holds the textures whose hash & n is i (docs/FORMAT.md, the index reader)
                let stem = st.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let mut split = stem.rsplitn(3, '_');
                if let (Some(n), Some(i), Some(base)) = (split.next(), split.next(), split.next()) {
                    if let (Ok(n), Ok(i)) = (n.parse::<u64>(), i.parse::<u64>()) {
                        if n.checked_add(1).is_some_and(u64::is_power_of_two) && i <= n && hash & n != i {
                            jobs.push(Err((f.0.clone(), anyhow!("texture {hash:016x} belongs in {base}_{}_{n}.ttpf: {stem}.ttpf holds only the textures whose hash & {n} is {i}", hash & n))));
                            continue;
                        }
                    }
                }
                let (w, h, dxgi) = match file_form(f).with_context(|| format!("reading {}", f.1.display())) {
                    Ok(p) => p,
                    Err(e) => {
                        jobs.push(Err((f.0.clone(), e)));
                        continue;
                    }
                };
                match st.donor(w, h, dxgi) {
                    Some(d) => (d, true, false),
                    None => {
                        jobs.push(Err((f.0.clone(), anyhow!("{} has no texture {hash:016x}, and none of {w} x {h}{} vicerpf reads to take a new one's form from", st.path.display(), in_format(dxgi)))));
                        continue;
                    }
                }
            }
        };
        if let Some((a, b)) = fs.iter().enumerate().find_map(|(i, a)| fs[i + 1..].iter().find(|b| b.1.parent() == a.1.parent()).map(|b| (a, b))) {
            jobs.push(Err((b.0.clone(), anyhow!("two files for texture {hash:016x} in one folder ({}, {}); only one can be applied", a.1.display(), b.1.display()))));
            continue;
        }
        jobs.push(Ok((hash, fs, t, new, replaces)));
    }
    // packing one takes seconds, so they are made side by side, at most 8 at once: a 4096 x 4096 one can take 350 MB
    let one = |hash: u64, fs: &[&(String, PathBuf)], t: &bcpack::ttpf::Texture, new: bool, replaces: bool| -> Result<Option<Edit>> {
        let (mut tex, k) = st.texture(t)?;
        let (mut changed, mut soft) = (false, false);
        for (m, p) in fs {
            let file = std::fs::read(p)?;
            let mut bytes = tex.data.clone();
            changed |= if m.to_ascii_lowercase().ends_with(".dds") {
                soft = false;
                texture::replace_dds(&mut bytes, &tex, &texture::read_dds(&tex, &file).with_context(|| format!("reading {}", p.display()))?)?
            } else {
                let img = texture::read_png(&file).with_context(|| format!("reading {}", p.display()))?;
                soft = img.half_clear();
                texture::replace(&mut bytes, &tex, &img)?
            };
            tex.data = bytes;
        }
        if !changed && !stored && !new {
            return Ok(None);
        }
        let level0 = texture::level0(&tex)?;
        let mut chunks = Vec::new();
        let mut at = 0;
        for k in k.clone() {
            let piece = &tex.data[at..at + (vstart(st.words[k + 1]) - vstart(st.words[k])) as usize];
            at += piece.len();
            chunks.push(if stored {
                piece.to_vec()
            } else {
                let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
                z.write_all(piece)?;
                let z = z.finish()?;
                vicerpf_core::write::unpacks_to(flate2::read::ZlibDecoder::new(&z[..]), piece)?;
                z
            });
        }
        let new = new.then(|| {
            let i = 16 + 16 * t.index;
            (st.index[i..i + 16].try_into().unwrap(), k.clone().map(|k| vstart(st.words[k + 1]) - vstart(st.words[k])).collect())
        });
        let k = if new.is_some() { 0..0 } else { k };
        Ok(Some(Edit { hash, k, new, codec: if stored { 0 } else { ZLIB }, chunks, level0, file: fs.last().unwrap().0.clone(), replaces, hard: (soft && (70..=72).contains(&t.dxgi)).then(|| st.soft_size(t.width, t.height)) }))
    };
    let all = || -> Vec<_> {
        jobs.into_par_iter()
            .map(|job| {
                let (hash, fs, t, new, replaces) = job?;
                one(hash, &fs, t, new, replaces).map_err(|e| (fs.last().unwrap().0.clone(), e))
            })
            .collect()
    };
    let made = match rayon::ThreadPoolBuilder::new().num_threads(rayon::current_num_threads().min(8)).build() {
        Ok(pool) => pool.install(all),
        Err(_) => all(),
    };
    for m in made {
        match m {
            Ok(e) => out.extend(e),
            Err(e) => errors.push(e),
        }
    }
    out.sort_by_key(|e| e.k.start);
    (out, errors)
}

/// A warning for each of `edits` that adds a texture: a misspelt name adds one too, and nothing reads it.
pub fn added(edits: &[Edit]) -> Vec<String> {
    edits.iter().filter(|e| !e.replaces).filter_map(|e| Some(format!("{}: no such texture, so it is added as {:016x}; the game reads it only where something names it", e.added()?, e.hash))).collect()
}

/// A warning for each of `edits` whose picture is half see-through in a format that is not (BC1).
pub fn hardened(edits: &[Edit]) -> Vec<String> {
    let size = |s: Option<(u32, u32)>| s.map_or(String::new(), |(w, h)| format!("; saved at {w} x {h} it keeps them"));
    edits.iter().filter_map(|e| Some(format!("{}: it has half see-through pixels, but at its size it is stored as BC1, where each pixel is solid or clear{}", e.file, size(e.hard?)))).collect()
}

/// `st` with `edits` (from `edits`) into `out`: the header, table and index as they were but for the
/// chunk words (unless a texture is added: see `added_head`), every chunk in table order, each one not
/// replaced copied as it is. Refused: a store of 4 GiB or more, more than 65,535 textures, a virtual
/// space of 8 GiB or more.
pub fn write(st: &Store, edits: &[Edit], out: &mut dyn Write) -> Result<()> {
    write_or_check(st, edits, Some(out))
}

/// What `write` would refuse (`mod check`), with no chunk read or written.
pub fn check(st: &Store, edits: &[Edit]) -> Result<()> {
    write_or_check(st, edits, None)
}

fn write_or_check(st: &Store, edits: &[Edit], out: Option<&mut dyn Write>) -> Result<()> {
    ensure!(!st.plain, "vicerpf does not write PS5 texture stores yet");
    let n = st.words.len();
    let mut words = st.words.clone();
    let mut f = std::fs::File::open(&st.path)?;
    let mut head = read_at(&mut f, 0, off(st.words[1]) as usize)?;
    let adds: Vec<&Edit> = edits.iter().filter(|e| e.new.is_some()).collect();
    if !adds.is_empty() {
        head = added_head(st, &head, &adds)?;
    }
    let mut pos = head.len() as u64;
    let mut plan: Vec<std::result::Result<Range<u64>, (usize, usize)>> = Vec::new(); // a copy, or (edit, chunk)
    let mut k = 1;
    while k < n - 1 {
        if let Some((i, e)) = edits.iter().enumerate().find(|(_, e)| e.k.start == k) {
            for (j, c) in e.chunks.iter().enumerate() {
                let w = st.words[k + j];
                let end = pos + c.len() as u64;
                // the chunks after keep their place within a 4 KiB page
                let pad = off(st.words[k + j + 1]).wrapping_sub(end) & 0xFFF;
                words[k + j] = (w & 0x000F_FFFF_C000_0000) | pad << 52 | e.codec << 26 | pos >> 8;
                plan.push(Err((i, j)));
                pos = end + pad;
            }
            k = e.k.end;
        } else {
            let w = st.words[k];
            words[k] = (w & !0xFF_FFFF) | pos >> 8;
            let len = off(st.words[k + 1]) - off(w);
            match plan.last_mut() {
                Some(Ok(r)) if r.end == off(w) => r.end += len,
                _ => plan.push(Ok(off(w)..off(w) + len)),
            }
            pos += len;
            k += 1;
        }
    }
    // added textures: their chunks after the last, at the end of the virtual space too, in `adds` order (the order `added_head` gives their pages)
    let mut v = vstart(st.words[n - 1]);
    let mut tail = Vec::new();
    for e in &adds {
        for (c, vlen) in e.chunks.iter().zip(&e.new.as_ref().unwrap().1) {
            let pad = (c.len() as u64).next_multiple_of(256) - c.len() as u64;
            tail.push((v >> 12) << 30 | pad << 52 | e.codec << 26 | pos >> 8);
            pos += c.len() as u64 + pad;
            v += vlen;
        }
    }
    ensure!(pos < 1 << 32, "the store would be {pos} bytes: the game reads a store's offsets in 32 bits");
    ensure!(v >> 12 < 1 << 21, "the store's virtual space would pass 8 GiB");
    words.truncate(n - 1);
    words.extend(&tail);
    words.push((st.words[n - 1] & !0x000F_FFFF_C0FF_FFFF) | (v >> 12) << 30 | pos >> 8);
    if !adds.is_empty() {
        words[0] = (st.words[0] & !0xFFFF_FFFF) | index_at(words.len()) >> 8;
        head[4..8].copy_from_slice(&(words.len() as u32).to_le_bytes());
        let h = u64::from_le_bytes(head[8..16].try_into().unwrap());
        head[8..16].copy_from_slice(&((h & !0xFF_FFFF_FFFF) | v).to_le_bytes());
    }
    for (i, w) in words.iter().enumerate() {
        head[0x10 + 8 * i..0x18 + 8 * i].copy_from_slice(&w.to_le_bytes());
    }
    let Some(out) = out else { return Ok(()) };
    out.write_all(&head)?;
    for p in plan {
        match p {
            Ok(r) => {
                f.seek(SeekFrom::Start(r.start))?;
                let n = std::io::copy(&mut (&mut f).take(r.end - r.start), out)?;
                ensure!(n == r.end - r.start, "{} ended early", st.path.display());
            }
            Err((i, j)) => {
                let (e, c) = (&edits[i], &edits[i].chunks[j]);
                out.write_all(c)?;
                out.write_all(&vec![0; (off(words[e.k.start + j + 1]) - off(words[e.k.start + j])) as usize - c.len()])?;
            }
        }
    }
    for c in adds.iter().flat_map(|e| &e.chunks) {
        out.write_all(c)?;
        out.write_all(&vec![0; (c.len() as u64).next_multiple_of(256) as usize - c.len()])?;
    }
    Ok(())
}

/// Where the index goes after a table of `n` words: the game reads the 16 bytes after the table too
/// (0x140F435F0), and the index starts on 256 bytes (word 0's offset is in 256-byte units).
fn index_at(n: usize) -> u64 {
    (0x10 + 8 * n as u64 + 16).next_multiple_of(256)
}

/// The bytes before the first chunk of `st` with `adds` in: the table with room for their chunk words
/// (filled by `write`), the index with their descriptors and hashes put in hash order (the game finds a
/// texture by its hash among them in order, 0x143BDD932), its count, and the bytes after the hashes as
/// they were: what the index's +0x0C sizes (the reader skips it, 0x143BDD5F4) and what follows up to the
/// first chunk (not read by the game's readers named in docs/FORMAT.md). The head grows by whole 4 KiB, so
/// every chunk keeps its place within a page. An added texture's descriptor is its donor's with its own
/// virtual page in d2's bits 0 to 20; the pages follow the store's end in `adds` order.
fn added_head(st: &Store, head: &[u8], adds: &[&Edit]) -> Result<Vec<u8>> {
    let n = st.words.len() + adds.iter().map(|e| e.chunks.len()).sum::<usize>();
    let at = ((st.words[0] & 0xFFFF_FFFF) << 8) as usize;
    let count = st.textures.len();
    let after = at + 16 + 24 * count;
    let mut descs: Vec<([u8; 16], u64)> = (0..count)
        .map(|i| (st.index[16 + 16 * i..32 + 16 * i].try_into().unwrap(), u64::from_le_bytes(st.index[16 + 16 * count + 8 * i..][..8].try_into().unwrap())))
        .collect();
    let mut v = vstart(st.words[st.words.len() - 1]);
    for e in adds {
        let (d, vlens) = e.new.as_ref().unwrap();
        match descs.iter().position(|x| x.1 == e.hash) {
            // a texture given at another size: its old entry goes, its old chunks stay unread
            Some(i) if e.replaces => drop(descs.remove(i)),
            Some(_) => bail!("texture {:016x} is in the store already", e.hash),
            None => {}
        }
        let mut d = *d;
        let d2 = u32::from_le_bytes(d[8..12].try_into().unwrap());
        d[8..12].copy_from_slice(&((d2 & !0x1F_FFFF) | (v >> 12) as u32).to_le_bytes());
        descs.push((d, e.hash));
        v += vlens.iter().sum::<u64>();
    }
    descs.sort_by_key(|x| x.1);
    ensure!(descs.len() <= 0xFFFF, "a store holds at most 65,535 textures (0x143BDD92B)");
    let mut out = head[..0x10].to_vec();
    out.resize(index_at(n) as usize, 0);
    out.extend_from_slice(&head[at..at + 16]);
    out[index_at(n) as usize + 8..][..4].copy_from_slice(&(descs.len() as u32).to_le_bytes());
    descs.iter().for_each(|x| out.extend_from_slice(&x.0));
    descs.iter().for_each(|x| out.extend_from_slice(&x.1.to_le_bytes()));
    out.extend_from_slice(&head[after..]);
    let first = head.len();
    out.resize(first + (out.len().saturating_sub(first)).next_multiple_of(0x1000), 0);
    Ok(out)
}

/// A store just written, read back: its tables as the game reads them, and each replaced texture's
/// level 0 the elements written, and, where it has a PNG form, the pixels `convert` reads (through
/// bcpack-rs for the block formats).
pub fn read_back(path: &Path, edits: &[Edit]) -> Result<()> {
    let st = Store::open(path)?;
    for e in edits {
        let t = st.textures.iter().find(|t| t.hash == e.hash).context("a replaced texture is missing")?;
        let (tex, _) = st.texture(t)?;
        let lv0 = texture::level0(&tex)?;
        ensure!(lv0 == e.level0, "texture {:016x} does not read back as written", e.hash);
        if let Ok(px) = texture::pixels(&tex, &lv0) {
            ensure!(texture::read_png(&st.png(t)?)? == px, "texture {:016x} does not read back as written", e.hash);
        }
    }
    Ok(())
}

/// `mod live`: what `files` change in the store `rebuilt` (packed by `mod live` in stored chunks, so a
/// texture's size never changes), as `write_in_place` takes it: (where in the file, the bytes).
pub fn in_place(rebuilt: &Path, files: &[(String, PathBuf)]) -> Result<Vec<(u64, Vec<u8>)>> {
    let st = Store::open(rebuilt)?;
    let (edits, mut errors) = edits_or_errors(&st, files, true);
    // `mod live` tries again when the system refused a file, so that error is the one kept as the cause
    errors.sort_by_key(|(_, e)| crate::live::may_end(e));
    if let Some((f, e)) = errors.pop() {
        let others: String = errors.iter().map(|(f, e)| format!("{f}: {e:#}; ")).collect();
        return Err(e.context(format!("{others}{f}")));
    }
    if let Some(e) = edits.iter().find(|e| e.replaces) {
        let size = st.textures.iter().find(|t| t.hash == e.hash).map_or(String::new(), |t| format!("{} x {}", t.width, t.height));
        bail!("{}: texture {:016x} is {size} in the archive the game has open, and mod live writes only a picture of that size: save it at that size, or stop the game and run mod live again", e.file, e.hash);
    }
    ensure!(edits.iter().all(|e| e.new.is_none()), "a texture the store does not have is added by mod pack, not live: run mod live again");
    let mut writes = Vec::new();
    for e in edits {
        ensure!(e.k.clone().all(|k| codec(st.words[k]) == 0), "texture {:016x} is not stored for live edits in {}: run mod live again", e.hash, rebuilt.display());
        writes.extend(e.k.map(|k| off(st.words[k])).zip(e.chunks));
    }
    Ok(writes)
}

/// Writes what `in_place` gave into the store `rebuilt`.
pub fn write_in_place(rebuilt: &Path, writes: &[(u64, Vec<u8>)]) -> Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).open(rebuilt).with_context(|| format!("opening {}", rebuilt.display()))?;
    for (at, c) in writes {
        f.seek(SeekFrom::Start(*at))?;
        f.write_all(c)?;
    }
    f.sync_data()?;
    Ok(())
}

/// `verify` of a store: its tables, and every texture vicerpf reads starting and ending on a chunk. With
/// `data` also that each one's chunks decode.
pub fn verify(path: &Path, data: bool) -> Result<Vec<String>> {
    let st = Store::open(path)?;
    let mut problems = Vec::new();
    for t in st.textures.iter().filter(|t| readable(st.platform, t)) {
        let read = if data { st.texture(t).map(drop) } else { st.layout(t).map(drop) };
        if let Err(e) = read {
            problems.push(format!("texture {:016x} ({}x{}, {} levels, DXGI {}, tile mode {}): {e:#}", t.hash, t.width, t.height, t.mips, t.dxgi, t.tile_mode));
        }
    }
    Ok(problems)
}

/// The store a mod path goes into, and the texture file in it: (`data/ttdb/ui/x.ttpf`, `tex.png`).
pub fn split(rel: &str) -> Option<(&str, &str)> {
    let (store, member) = rel.rsplit_once('/')?;
    store.to_ascii_lowercase().ends_with(".ttpf").then_some((store, member))
}

#[cfg(test)]
pub(crate) mod tests {

    /// A file stem names its texture by 16 hex digits, also after a label as `convert` writes it, or by its name.
    #[test]
    fn a_stem_names_its_texture_after_a_label_too() {
        assert_eq!(key("38bd28950eaed980"), 0x38bd_2895_0eae_d980);
        assert_eq!(key("jet.sticker_6.de78289907531ad3"), 0xde78_2899_0753_1ad3);
        assert_eq!(key("filter_story"), vicerpf_core::hash::name64("filter_story"));
        assert_eq!(key("a.b.not_hex_here"), vicerpf_core::hash::name64("a.b.not_hex_here"));
    }

    use super::*;
    use vicerpf_core::platform::XBOX_SERIES;

    /// A made-up second platform: its stores start with other bytes, count levels from d0 alone and number
    /// their tile modes differently. Only these values name it: the store reads as the platform it starts
    /// with, with no edit in this file.
    static OTHER: Platform = Platform { name: "Made-up", letter: b'q', store_magic: b"QDS9", store_levels: |d0, _| d0 >> 28, stores: &OTHER_STORE, ..XBOX_SERIES };
    static OTHER_STORE: Platform = Platform { name: "Made-up store", tiling: |mode| (XBOX_SERIES.stores.tiling)(mode).filter(|_| mode == 1), stores: &OTHER_STORE, ..OTHER };

    #[test]
    fn a_store_reads_as_the_platform_it_starts_with() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ttpf-platform-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let xbox = dir.join("x.ttpf");
        let mut bytes = store(&xbox);
        let platforms: [&'static Platform; 2] = [&XBOX_SERIES, &OTHER];
        let st = Store::open_in(&platforms, &xbox).unwrap();
        assert!(std::ptr::eq(st.platform, XBOX_SERIES.stores));
        assert_eq!(st.textures.iter().map(|t| t.mips).collect::<Vec<_>>(), [1, 1]);
        assert!(st.textures.iter().all(|t| readable(st.platform, t)));
        // the same bytes under the other's magic: its levels, and only the tile mode it numbers
        bytes[..4].copy_from_slice(b"QDS9");
        let other = dir.join("q.ttpf");
        std::fs::write(&other, &bytes).unwrap();
        let st = Store::open_in(&platforms, &other).unwrap();
        assert!(std::ptr::eq(st.platform, OTHER.stores));
        assert_eq!(st.textures.iter().map(|t| t.mips).collect::<Vec<_>>(), [1, 0]);
        assert_eq!(st.textures.iter().map(|t| readable(st.platform, t)).collect::<Vec<_>>(), [true, false]);
        // a platform that is not among those given does not read it
        let e = format!("{:#}", Store::open_in(&[&XBOX_SERIES], &other).err().unwrap());
        assert!(e.contains("not a texture store") && e.contains("RDS5 for Xbox Series"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A PNG of `side` x `side` pixels of one colour.
    pub(crate) fn flat_png(side: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, side, side);
        enc.set_color(png::ColorType::Rgba);
        enc.write_header().unwrap().write_image_data(&rgba.repeat((side * side) as usize)).unwrap();
        out
    }

    /// A PS5 cube map's faces start where the Xbox build's chunk for its tile mode does: 73,728 bytes in for
    /// 0025241fc5854675 of lighting.ttpf (128 px, 8 levels, mode 11), 270,336 for 006c24a91df06cbc (256 px, 9
    /// levels, mode 12), and at once for mode 9.
    #[test]
    fn ps5_cube_maps_start_after_their_snapshots() {
        let st = Store { path: PathBuf::new(), words: vec![0], textures: Vec::new(), platform: vicerpf_core::platform::PS5.stores, index: Vec::new(), plain: true };
        let cube = |side: u32, mips: u32, tile_mode: u32| bcpack::ttpf::Texture { index: 0, hash: 0, width: side, height: side, mips, non_tail: 0, dimension: 2, dxgi: 98, array_size: 6, tile_mode, vstart: 0 };
        assert_eq!([cube(128, 8, 11), cube(256, 9, 12), cube(256, 1, 9)].map(|t| st.snapshots(&t).unwrap()), [73_728, 270_336, 0]);
    }

    /// A PS5 store: the index at 0, then a 256x256 BC1 texture in the PS5's 64 KiB tiles at page 1 and zeros after
    /// it, as the game's PS5 stores pad textures. It reads back as written, and is not written to.
    #[test]
    fn a_ps5_store_is_its_index_then_its_textures() {
        let ps5 = vicerpf_core::platform::PS5.stores;
        let tiling = (ps5.tiling)(0).unwrap();
        let total = (tiling.mips)((tiling.pattern)(8, true).unwrap(), 8, 4, 256, 256, 1).unwrap().1 as usize;
        let t = texture::Texture { name: String::new(), width: 256, height: 256, depth: 1, kind: 1, levels: 1, format: (ps5.format)(71), tile_mode: 0, platform: ps5, data: vec![0; total], at: 0 };
        let px: Vec<u8> = (0..256 * 256).flat_map(|i| [(i % 256) as u8 & 0xF8, (i / 256) as u8 & 0xFC, 0, 255]).collect();
        let mut bytes = t.data.clone();
        texture::replace(&mut bytes, &t, &texture::Image { width: 256, height: 256, kind: texture::Px::Rgba8, px }).unwrap();
        let mut f = b"ETPF\x70\x02\0\0\x01\0\0\0\0\0\0\0".to_vec();
        for d in [255 | 255 << 14, 71 << 3 | 1 << 21 | 1, 1, 0u32] {
            f.extend_from_slice(&d.to_le_bytes());
        }
        f.extend_from_slice(&7u64.to_le_bytes());
        f.resize(0x1000, 0);
        f.extend_from_slice(&bytes);
        f.resize(0x1000 + 2 * total, 0);
        let path = std::env::temp_dir().join(format!("vicerpf-ttpf-ps5-{}.ttpf", std::process::id()));
        std::fs::write(&path, &f).unwrap();
        let st = Store::open(&path).unwrap();
        assert!(std::ptr::eq(st.platform, ps5) && st.plain);
        // the same picture as the Xbox store's texture 2, the same pixels in the Xbox's 64 KiB tiles
        let xbox = path.with_extension("xbox.ttpf");
        store(&xbox);
        let x = Store::open(&xbox).unwrap();
        assert_eq!(st.png(st.find("0000000000000007").unwrap()).unwrap(), x.png(x.find("0000000000000002").unwrap()).unwrap());
        assert_ne!((tiling.pattern)(8, true), (XBOX_SERIES.stores.tiling)(0).and_then(|t| (t.pattern)(8, true))); // tiled otherwise
        assert!(check(&st, &[]).is_err());
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(&xbox).unwrap();
    }

    /// A store laid out as the game's are, written to `path` (and returned): texture 1, 64x64 BC1 in 4 KiB
    /// tiles, one zlib chunk; texture 2, 256x256 BC1 in one 64 KiB tile, two stored chunks of 32 KiB.
    pub(crate) fn store(path: &Path) -> Vec<u8> {
        let tiled = |w: u32, tm: u8, px: Vec<u8>| {
            let tiling = (XBOX_SERIES.stores.tiling)(tm).unwrap();
            let total = (tiling.mips)((tiling.pattern)(8, true).unwrap(), 8, 4, w, w, 1).unwrap().1 as usize;
            let t = texture::Texture { name: String::new(), width: w, height: w, depth: 1, kind: 1, levels: 1, format: (XBOX_SERIES.stores.format)(71), tile_mode: tm, platform: XBOX_SERIES.stores, data: vec![0; total], at: 0 };
            let mut bytes = t.data.clone();
            texture::replace(&mut bytes, &t, &texture::Image { width: w, height: w, kind: texture::Px::Rgba8, px }).unwrap();
            bytes
        };
        let a = tiled(64, 1, [200, 40, 90, 255].repeat(64 * 64));
        let b = tiled(256, 0, (0..256 * 256).flat_map(|i| [(i % 256) as u8 & 0xF8, (i / 256) as u8 & 0xFC, 0, 255]).collect());
        assert_eq!((a.len(), b.len()), (0x1000, 0x10000));
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&a).unwrap();
        let za = z.finish().unwrap();
        // the header and 5 words, the index of 2 textures at 0x100, the chunks from 0x200
        let word = |off: u64, v: u64, codec: u64, pad: u64| (v >> 12) << 30 | pad << 52 | codec << 26 | off >> 8;
        let pad_a = 0x100 - za.len() as u64 % 0x100;
        let at = [0x200, 0x200 + za.len() as u64 + pad_a];
        let words = [0x1, word(at[0], 0x1000, ZLIB, pad_a), word(at[1], 0x2000, 0, 0), word(at[1] + 0x8000, 0xA000, 0, 0), word(at[1] + 0x10000, 0x12000, 1, 0)];
        let mut f = b"RDS5".to_vec();
        f.extend_from_slice(&5u32.to_le_bytes());
        f.extend_from_slice(&0x12000u64.to_le_bytes());
        for w in words {
            f.extend_from_slice(&w.to_le_bytes());
        }
        f.resize(0x100, 0);
        f.extend_from_slice(b"ETPF\x7a\x02\0\0\x02\0\0\0\0\0\0\0");
        // one level each, counted as the game counts them: d0's top bits plus d1's low 3 (1 + 0 for the
        // first, as the tile mode 1 icons of ttdb_ui have it, which bcpack-rs would read as 2 levels; 0 + 1)
        for (side, tm, v, top, low) in [(64u32, 1u32, 0x1000u32, 1u32, 0u32), (256, 0, 0x2000, 0, 1)] {
            // d1 bit 21: a 2D texture (dimension 1), as every one of the game's stores has it
            for d in [(side - 1) | (side - 1) << 14 | top << 28, 71 << 3 | 1 << 21 | tm << 24 | low, v >> 12, 0] {
                f.extend_from_slice(&d.to_le_bytes());
            }
        }
        f.extend_from_slice(&1u64.to_le_bytes());
        f.extend_from_slice(&2u64.to_le_bytes());
        f.resize(0x200, 0);
        f.extend_from_slice(&za);
        f.resize(at[1] as usize, 0);
        f.extend_from_slice(&b);
        std::fs::write(path, &f).unwrap();
        f
    }

    /// The synthetic store reads as the game reads it. An unedited PNG or DDS gives the store's own bytes;
    /// `verify` with --data reads every texture, so a damaged chunk is found; without it only the tables are.
    #[test]
    fn verify_with_data_finds_a_damaged_chunk() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ttpf-verify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("s.ttpf");
        let mut bytes = store(&p);
        assert_eq!(verify(&p, true).unwrap(), Vec::<String>::new());
        for b in &mut bytes[0x204..0x20C] {
            *b ^= 0xFF;
        }
        std::fs::write(&p, &bytes).unwrap();
        assert_eq!(verify(&p, false).unwrap(), Vec::<String>::new());
        let found = verify(&p, true).unwrap();
        assert!(found.len() == 1 && found[0].starts_with("texture 0000000000000001 "), "{found:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// a texture replaced reads back (through bcpack-rs, as convert reads it) as the image, in zlib chunks,
    /// and the other texture keeps its bytes, moved by whole 4 KiB pages; another size is refused, and a
    /// PNG and a DDS of one texture in one folder.
    #[test]
    fn a_texture_replaced_reads_back_and_nothing_else_changes() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ttpf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("s.ttpf");
        let orig = store(&src);
        let st = Store::open(&src).unwrap();
        assert_eq!(st.textures.iter().map(|t| t.mips).collect::<Vec<_>>(), [1, 1]);
        let own = dir.join("0000000000000002.png");
        std::fs::write(&own, st.png(&st.textures[1]).unwrap()).unwrap();
        let (e, errors) = edits(&st, &[("0000000000000002.png".into(), own.clone())], false);
        assert!(e.is_empty() && errors.is_empty(), "{errors:?}");
        let mut out = Vec::new();
        write(&st, &e, &mut out).unwrap();
        assert!(out == orig, "an unedited round trip changes the store");
        let (tex, _) = st.texture(&st.textures[1]).unwrap();
        let own_dds = dir.join("0000000000000002.dds");
        std::fs::write(&own_dds, texture::dds(&tex, &texture::levels(&tex).unwrap())).unwrap();
        let (e, errors) = edits(&st, &[("0000000000000002.dds".into(), own_dds.clone())], false);
        assert!(e.is_empty() && errors.is_empty(), "{errors:?}");
        let (_, errors) = edits(&st, &[("0000000000000002.png".into(), own.clone()), ("0000000000000002.dds".into(), own_dds)], false);
        assert!(errors.len() == 1 && errors[0].contains("two files for texture 0000000000000002 in one folder"), "{errors:?}");
        // a DDS of BC1 blocks of one colour (magenta) for texture 1, written as it is
        let (tex, _) = st.texture(&st.textures[0]).unwrap();
        let magenta_dds = dir.join("magenta.dds");
        std::fs::write(&magenta_dds, texture::dds(&tex, &[[0x1F, 0xF8, 0x1F, 0xF8, 0, 0, 0, 0].repeat(16 * 16)])).unwrap();
        let (e, errors) = edits(&st, &[("0000000000000001.dds".into(), magenta_dds)], false);
        assert!(e.len() == 1 && errors.is_empty(), "{errors:?}");
        assert!(super::added(&e).is_empty(), "a replaced texture is not added");
        let rebuilt = dir.join("dds.ttpf");
        write(&st, &e, &mut std::fs::File::create(&rebuilt).unwrap()).unwrap();
        read_back(&rebuilt, &e).unwrap();
        let new = Store::open(&rebuilt).unwrap();
        assert!(texture::read_png(&new.png(&new.textures[0]).unwrap()).unwrap().px.chunks_exact(4).all(|p| p == [255, 0, 255, 255]));

        let magenta = dir.join("magenta.png");
        std::fs::write(&magenta, flat_png(64, [255, 0, 255, 255])).unwrap();
        let files = vec![("0000000000000001.png".to_string(), magenta.clone())];
        let (e, errors) = edits(&st, &files, false);
        assert!(e.len() == 1 && errors.is_empty(), "{errors:?}");
        let rebuilt = dir.join("out.ttpf");
        write(&st, &e, &mut std::fs::File::create(&rebuilt).unwrap()).unwrap();
        read_back(&rebuilt, &e).unwrap();
        let new = Store::open(&rebuilt).unwrap();
        assert!(texture::read_png(&new.png(&new.textures[0]).unwrap()).unwrap().px.chunks_exact(4).all(|p| p == [255, 0, 255, 255]));
        assert_eq!(codec(new.words[1]), ZLIB);
        assert_eq!((off(new.words[2]) - off(st.words[2])) % 4096, 0);
        let bytes = std::fs::read(&rebuilt).unwrap();
        assert_eq!(&bytes[off(new.words[2]) as usize..], &orig[off(st.words[2]) as usize..]);
        assert_eq!(&bytes[0x100..0x200], &orig[0x100..0x200], "the index is kept");

        // a 256 x 256 image for the 64 x 64 texture gives it that size (a_texture_takes_a_new_size)
        let (e, errors) = edits(&st, &[("0000000000000001.png".into(), own.clone())], false);
        assert!(e.len() == 1 && e[0].replaces && errors.is_empty(), "{errors:?}");
        // a texture the store does not have is added in the form of one of its size, after the others;
        // the index stays in hash order and the textures there keep their bytes
        let (e, errors) = edits(&st, &[("0000000000000000.png".into(), magenta.clone())], false);
        assert!(e.len() == 1 && errors.is_empty(), "{errors:?}");
        assert_eq!(super::added(&e), ["0000000000000000.png: no such texture, so it is added as 0000000000000000; the game reads it only where something names it"]);
        let added = dir.join("added.ttpf");
        write(&st, &e, &mut std::fs::File::create(&added).unwrap()).unwrap();
        read_back(&added, &e).unwrap();
        let new = Store::open(&added).unwrap();
        assert_eq!(new.textures.iter().map(|t| t.hash).collect::<Vec<_>>(), [0, 1, 2]);
        assert!(texture::read_png(&new.png(&new.textures[0]).unwrap()).unwrap().px.chunks_exact(4).all(|p| p == [255, 0, 255, 255]));
        assert_eq!(new.png(&new.textures[2]).unwrap(), st.png(&st.textures[1]).unwrap());
        assert_eq!(new.textures[0].vstart, 0x12000);
        assert_eq!((off(new.words[1]) - off(st.words[1])) % 4096, 0);
        let (_, errors) = edits(&st, &[("nothing.png".into(), {
            let p = dir.join("32.png");
            std::fs::write(&p, flat_png(32, [0, 0, 0, 255])).unwrap();
            p
        })], false);
        assert!(errors.len() == 1 && errors[0].contains("none of 32 x 32"), "{errors:?}");
        // one texture given twice (the same file name; a hash against a name is not covered, the test store has no name that hashes to a texture): in one folder an error, in two mods' folders the later wins
        let (m, other) = (dir.join("a.png"), dir.join("m2/b.png"));
        let same = [("0000000000000001.png".to_string(), magenta.clone()), ("0000000000000001.png".to_string(), m)];
        let (_, errors) = edits(&st, &same, false);
        assert!(errors.len() == 1 && errors[0].contains("two files for texture 0000000000000001 in one folder"), "{errors:?}");
        let (_, errors) = edits(&st, &[same[0].clone(), ("0000000000000001.png".to_string(), other)], false);
        assert!(errors.iter().all(|e| !e.contains("two files")), "{errors:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two textures added in one write with a replacement: their pages follow the old end in file order,
    /// the header's virtual size is the new end; added in stored chunks (`mod live`'s first pack), one
    /// then takes a new image in place. A split store (`_<i>_<n>`) refuses a texture of another split,
    /// naming the store it belongs in; an unreadable PNG for a new texture is told as unreadable.
    #[test]
    fn textures_are_added_with_a_replacement_stored_and_by_split() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ttpfadd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("s.ttpf");
        store(&src);
        let st = Store::open(&src).unwrap();
        let (magenta, red) = (dir.join("magenta.png"), dir.join("red.png"));
        std::fs::write(&magenta, flat_png(64, [255, 0, 255, 255])).unwrap();
        std::fs::write(&red, flat_png(64, [255, 0, 0, 255])).unwrap();
        let px = |st: &Store, i: usize, c: [u8; 4]| texture::read_png(&st.png(&st.textures[i]).unwrap()).unwrap().px.chunks_exact(4).all(|p| p == c);
        let files = [("0000000000000000.png".to_string(), magenta.clone()), ("0000000000000003.png".to_string(), magenta.clone()), ("0000000000000001.png".to_string(), red.clone())];
        let (e, errors) = edits(&st, &files, false);
        assert!(e.len() == 3 && errors.is_empty(), "{errors:?}");
        assert_eq!(e.iter().map(|e| e.added()).collect::<Vec<_>>(), [Some("0000000000000000.png"), Some("0000000000000003.png"), None]);
        let out = dir.join("two.ttpf");
        write(&st, &e, &mut std::fs::File::create(&out).unwrap()).unwrap();
        read_back(&out, &e).unwrap();
        let new = Store::open(&out).unwrap();
        assert_eq!(new.textures.iter().map(|t| (t.hash, t.vstart)).collect::<Vec<_>>(), [(0, 0x12000), (1, 0x1000), (2, 0x2000), (3, 0x13000)]);
        assert!(px(&new, 0, [255, 0, 255, 255]) && px(&new, 1, [255, 0, 0, 255]) && px(&new, 3, [255, 0, 255, 255]));
        assert_eq!(new.png(&new.textures[2]).unwrap(), st.png(&st.textures[1]).unwrap());
        let bytes = std::fs::read(&out).unwrap();
        let end = vstart(*new.words.last().unwrap());
        assert_eq!((u64::from_le_bytes(bytes[8..16].try_into().unwrap()) & 0xFF_FFFF_FFFF, end), (0x14000, 0x14000));

        // half see-through in BC1: a warning, with a size that keeps it where the store has one
        let glass = dir.join("glass.png");
        std::fs::write(&glass, flat_png(64, [255, 0, 255, 71])).unwrap();
        let glass = [("0000000000000003.png".to_string(), glass)];
        let mut st2 = Store::open(&src).unwrap();
        assert!(hardened(&edits(&st2, &files, false).0).is_empty());
        let w = hardened(&edits(&st2, &glass, false).0);
        assert!(w.len() == 1 && w[0].starts_with("0000000000000003.png: ") && w[0].ends_with("solid or clear"), "{w:?}");
        st2.textures[1].dxgi = 99;
        let w = hardened(&edits(&st2, &glass, false).0);
        assert!(w.len() == 1 && w[0].ends_with("; saved at 256 x 256 it keeps them"), "{w:?}");

        // stored, as `mod live` packs first; then edited in place
        let (e, errors) = edits(&st, &files[..1], true);
        assert!(e.len() == 1 && errors.is_empty(), "{errors:?}");
        let live = dir.join("live.ttpf");
        write(&st, &e, &mut std::fs::File::create(&live).unwrap()).unwrap();
        read_back(&live, &e).unwrap();
        let new = Store::open(&live).unwrap();
        assert_eq!(codec(new.words[new.word_at(new.textures[0].vstart).unwrap()]), 0);
        let size = || std::fs::metadata(&live).unwrap().len();
        let packed_size = size();
        write_in_place(&live, &in_place(&live, &[("0000000000000000.png".into(), red.clone())]).unwrap()).unwrap();
        assert_eq!(size(), packed_size);
        assert!(px(&Store::open(&live).unwrap(), 0, [255, 0, 0, 255]));

        // a split store: hash & 3 must be 1
        let split = dir.join("x_1_3.ttpf");
        store(&split);
        let sp = Store::open(&split).unwrap();
        let (_, errors) = edits(&sp, &files[..1], false);
        assert!(errors.len() == 1 && errors[0].contains("texture 0000000000000000 belongs in x_0_3.ttpf"), "{errors:?}");
        let (e, errors) = edits(&sp, &[("0000000000000005.png".into(), magenta)], false);
        assert!(e.len() == 1 && errors.is_empty(), "{errors:?}");

        // a DDS takes the form of a texture of its size and format, or is refused
        let dds = |name: &str, fourcc: Option<&[u8; 4]>| {
            let tex = st.texture(&st.textures[0]).unwrap().0;
            let mut d = texture::dds(&tex, &texture::levels(&tex).unwrap());
            if let Some(f) = fourcc {
                d.drain(128..148);
                d[84..88].copy_from_slice(f);
            }
            let p = dir.join(name);
            std::fs::write(&p, d).unwrap();
            [("0000000000000003.dds".to_string(), p)]
        };
        for (name, fourcc) in [("own.dds", None), ("dxt1.dds", Some(b"DXT1"))] {
            let (e, errors) = edits(&st, &dds(name, fourcc), false);
            assert!(e.len() == 1 && errors.is_empty(), "{errors:?}");
            let out = dir.join("dds.ttpf");
            write(&st, &e, &mut std::fs::File::create(&out).unwrap()).unwrap();
            read_back(&out, &e).unwrap();
            let new = Store::open(&out).unwrap();
            assert_eq!(new.png(new.find("0000000000000003").unwrap()).unwrap(), st.png(&st.textures[0]).unwrap());
        }
        let (_, errors) = edits(&st, &dds("dxt5.dds", Some(b"DXT5")), false);
        assert!(errors.len() == 1 && errors[0].contains("none of 64 x 64 in DXGI format 77 vicerpf reads"), "{errors:?}");

        // an unreadable PNG for a texture the store does not have
        let bad = dir.join("bad.png");
        std::fs::write(&bad, b"\x89PNG broken").unwrap();
        let (_, errors) = edits(&st, &[("0000000000000000.png".into(), bad)], false);
        assert!(errors.len() == 1 && errors[0].contains("not a whole PNG") && !errors[0].contains("a new one is added"), "{errors:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A PNG of another size than its texture's gives it that size, in the form of a texture of the new
    /// size; the store keeps its count, and a size the store has no texture of is refused.
    #[test]
    fn a_texture_takes_a_new_size() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ttpfsize-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("s.ttpf");
        store(&src);
        let st = Store::open(&src).unwrap();
        assert_eq!((st.textures[0].hash, st.textures[0].width), (1, 64));
        let big = dir.join("big.png");
        std::fs::write(&big, flat_png(256, [0, 255, 0, 255])).unwrap();
        let (e, errors) = edits(&st, &[("0000000000000001.png".into(), big.clone())], false);
        assert!(e.len() == 1 && errors.is_empty(), "{errors:?}");
        assert!(e[0].added().is_none() && added(&e).is_empty(), "a new size is not an added texture");
        let out = dir.join("big.ttpf");
        write(&st, &e, &mut std::fs::File::create(&out).unwrap()).unwrap();
        read_back(&out, &e).unwrap();
        let new = Store::open(&out).unwrap();
        assert_eq!(new.textures.iter().map(|t| (t.hash, t.width, t.height)).collect::<Vec<_>>(), [(1, 256, 256), (2, 256, 256)]);
        assert!(texture::read_png(&new.png(&new.textures[0]).unwrap()).unwrap().px.chunks_exact(4).all(|p| p == [0, 255, 0, 255]));
        assert_eq!(new.png(&new.textures[1]).unwrap(), st.png(&st.textures[1]).unwrap());
        // mod live has no room for it, and says the size it takes
        let e = in_place(&src, &[("0000000000000001.png".into(), big)]).unwrap_err().to_string();
        assert!(e.starts_with("0000000000000001.png: texture 0000000000000001 is 64 x 64 ") && e.contains("save it at that size"), "{e}");
        // no texture of 128 x 128 to take the form of
        let mid = dir.join("mid.png");
        std::fs::write(&mid, flat_png(128, [0, 0, 255, 255])).unwrap();
        let (e, errors) = edits(&st, &[("0000000000000001.png".into(), mid)], false);
        assert!(e.is_empty() && errors.len() == 1 && errors[0].contains("is 64 x 64; at 128 x 128"), "{errors:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `mod live`: a texture packed in stored chunks takes a new image in place; one that is not is refused.
    #[test]
    fn a_stored_texture_is_edited_in_place() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ttpflive-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("s.ttpf");
        store(&src);
        let st = Store::open(&src).unwrap();
        let (magenta, red) = (dir.join("magenta.png"), dir.join("red.png"));
        std::fs::write(&magenta, flat_png(64, [255, 0, 255, 255])).unwrap();
        std::fs::write(&red, flat_png(64, [255, 0, 0, 255])).unwrap();
        let (e, _) = edits(&st, &[("0000000000000001.png".into(), magenta)], true);
        let rebuilt = dir.join("live.ttpf");
        write(&st, &e, &mut std::fs::File::create(&rebuilt).unwrap()).unwrap();
        let len = std::fs::metadata(&rebuilt).unwrap().len();
        write_in_place(&rebuilt, &in_place(&rebuilt, &[("0000000000000001.png".into(), red.clone())]).unwrap()).unwrap();
        let new = Store::open(&rebuilt).unwrap();
        assert!(texture::read_png(&new.png(&new.textures[0]).unwrap()).unwrap().px.chunks_exact(4).all(|p| p == [255, 0, 0, 255]));
        assert_eq!(std::fs::metadata(&rebuilt).unwrap().len(), len);
        let err = in_place(&src, &[("0000000000000001.png".into(), red)]).unwrap_err();
        assert!(format!("{err:#}").contains("not stored for live edits"), "{err:#}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The pictures are made side by side, but the errors come in the order of the files, whatever stopped each one.
    #[test]
    fn the_errors_come_in_the_order_of_the_files() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ttpforder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, good, bad) = (dir.join("s.ttpf"), dir.join("good.png"), dir.join("bad.png"));
        store(&src);
        std::fs::write(&good, flat_png(64, [255, 0, 0, 255])).unwrap();
        std::fs::write(&bad, b"not a picture").unwrap();
        let st = Store::open(&src).unwrap();
        // the first and the last fail while they are made, the one between them before that
        let names = ["0000000000000002.png", "00000000000000ff.dds", "0000000000000001.png"];
        let files = [(names[0].to_string(), bad.clone()), (names[1].to_string(), bad.clone()), (names[2].to_string(), bad)];
        let (e, errors) = edits(&st, &files, false);
        assert!(e.is_empty() && errors.len() == 3, "{errors:?}");
        assert!(errors.iter().zip(names).all(|(e, n)| e.starts_with(&format!("{n}: "))), "{errors:?}");
        // a good one next to a wrong one is still made
        let (e, errors) = edits(&st, &[files[0].clone(), (names[2].to_string(), good)], false);
        assert!(e.len() == 1 && e[0].hash == 1 && errors.len() == 1, "{errors:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A picture that another program holds, of a texture the store has or of a new one, gives an error `mod
    /// live` tries again after, also next to one that stays wrong.
    #[test]
    fn a_held_picture_is_an_error_that_may_end() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ttpfheld-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, png) = (dir.join("s.ttpf"), dir.join("a.png"));
        store(&src);
        std::fs::write(&png, flat_png(64, [255, 0, 0, 255])).unwrap();
        let wrong = ("a.txt".to_string(), png.clone());
        let e = in_place(&src, &[wrong.clone()]).unwrap_err();
        assert_eq!((crate::live::may_end(&e), format!("{e:#}").as_str()), (false, "a.txt: a texture of a store is replaced by a .png or a .dds"));
        if let Some(free) = crate::live::tests::hold(&png) {
            for name in ["0000000000000001.png", "00000000000000ff.png"] {
                let held = (name.to_string(), png.clone());
                let e = in_place(&src, &[held.clone()]).unwrap_err();
                assert!(crate::live::may_end(&e) && format!("{e:#}").starts_with(&format!("{name}: ")), "{e:#}");
                let e = in_place(&src, &[held, wrong.clone()]).unwrap_err();
                assert!(crate::live::may_end(&e) && format!("{e:#}").starts_with(&format!("a.txt: a texture of a store is replaced by a .png or a .dds; {name}: ")), "{e:#}");
            }
            free();
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The package's stores (VICERPF_GAME_DIR), from the game folder down.
    fn game_stores() -> Vec<PathBuf> {
        let Ok(dir) = std::env::var("VICERPF_GAME_DIR") else { return Vec::new() };
        let (mut out, mut dirs) = (Vec::new(), vec![PathBuf::from(dir)]);
        while let Some(d) = dirs.pop() {
            for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttpf")) {
                    out.push(p);
                }
            }
        }
        out.sort();
        out
    }

    /// Every store of the package (tables only) reads as the game reads it, and every texture whose
    /// format vicerpf lays out starts a chunk and ends one. Prints per store the textures and how many
    /// are laid out.
    /// With VICERPF_GAME_DIR: in the UI store, the first texture of 128 x 128 vicerpf reads is given at
    /// 256 x 256; the store is written, reads back, keeps its count and every other texture's pixels.
    #[test]
    #[ignore]
    fn a_texture_of_the_ui_store_takes_a_new_size() {
        let Some(p) = game_stores().into_iter().find(|p| p.ends_with("data/ttdb/ui/ttdb_ui.ttpf") || p.ends_with("data\\ttdb\\ui\\ttdb_ui.ttpf")) else { return };
        let st = Store::open(&p).unwrap();
        let t = st.textures.iter().find(|t| (t.width, t.height) == (128, 128) && st.layout(t).is_ok()).unwrap();
        let dir = std::env::temp_dir().join(format!("vicerpf-uisize-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("big.png");
        std::fs::write(&png, flat_png(256, [0, 200, 0, 255])).unwrap();
        let (e, errors) = edits(&st, &[(format!("{:016x}.png", t.hash), png)], false);
        assert!(e.len() == 1 && errors.is_empty(), "{errors:?}");
        let out = dir.join("ui.ttpf");
        write(&st, &e, &mut std::fs::File::create(&out).unwrap()).unwrap();
        read_back(&out, &e).unwrap();
        let new = Store::open(&out).unwrap();
        assert_eq!(new.textures.len(), st.textures.len());
        let n = new.textures.iter().find(|x| x.hash == t.hash).unwrap();
        assert_eq!((n.width, n.height), (256, 256));
        // the others: the same pixels, a sample of 200 spread through the store
        for o in st.textures.iter().filter(|o| o.hash != t.hash && st.layout(o).is_ok()).step_by(st.textures.len() / 200 + 1) {
            let m = new.textures.iter().find(|x| x.hash == o.hash).unwrap();
            assert_eq!(new.png(m).ok(), st.png(o).ok(), "{:016x}", o.hash);
        }
        println!("{:016x}: 128 x 128 -> 256 x 256 in {}", t.hash, p.display());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// With VICERPF_GAME_DIR: the six reads ViceHook saw the game make of ttdb_vehicles_loose_1_1.ttpf (larp, 1.0.2.1,
    /// 2026-12-19: file offset, compressed size, inflated size; zlib) are each a texture's chunk by `at_offset`, with
    /// those sizes, and `encode_chunks` with the texture's own level 0 gives each chunk's bytes as the game inflates them.
    #[test]
    #[ignore]
    fn a_stores_chunks_are_the_reads_the_game_makes() {
        let Some(p) = game_stores().into_iter().find(|p| p.to_string_lossy().replace('\\', "/").ends_with("data/ttdb/vehicles/ttdb_vehicles_loose_1_1.ttpf")) else { return };
        let st = Store::open(&p).unwrap();
        let reads = [(0x1ff8_3900u64, 3108u64, 8192u64), (0x6ab_b500, 11492, 131_072), (0x380_9000, 9957, 32768), (0xa5d_db00, 8125, 16384), (0x3165_f500, 19879, 131_072), (0x2b03_8f00, 18856, 65536)];
        for (at, stored, size) in reads {
            let (t, i) = st.at_offset(at).unwrap_or_else(|| panic!("no chunk at 0x{at:x}"));
            let c = &st.chunks(t).unwrap()[i];
            assert_eq!((c.offset, c.stored, c.size, c.how()), (at, stored, size, "zlib"), "0x{at:x}");
        }
        let (t, _) = st.at_offset(0x380_9000).unwrap();
        let img = texture::read_png(&st.png(t).unwrap()).unwrap();
        let mut f = std::fs::File::open(&p).unwrap();
        for (c, bytes) in st.encode_chunks(t, &img).unwrap() {
            let mut inflated = Vec::new();
            flate2::read::ZlibDecoder::new(&read_at(&mut f, c.offset, c.stored as usize).unwrap()[..]).read_to_end(&mut inflated).unwrap();
            assert_eq!(bytes, inflated[..c.size as usize], "chunk at 0x{:x}", c.offset);
        }
        println!("{} reads matched, {:016x}'s chunks given back as inflated, in {}", reads.len(), t.hash, p.display());
    }

    #[test]
    #[ignore]
    fn every_store_reads_as_the_game_reads_it() {
        let stores = game_stores();
        let (mut all, mut laid, mut bad) = (0, 0, std::collections::BTreeMap::<String, usize>::new());
        for p in &stores {
            let st = Store::open(p).unwrap();
            let problems = verify(p, false).unwrap();
            for x in &problems {
                // the kind: tile mode and whether square, and the message
                let t = st.textures.iter().find(|t| x.contains(&format!("{:016x}", t.hash))).unwrap();
                *bad.entry(format!("tile mode {}, {}: {}", t.tile_mode, if t.width == t.height { "square" } else { "not square" }, x.rsplit(": ").next().unwrap())).or_default() += 1;
            }
            let n = st.textures.iter().filter(|t| st.layout(t).is_ok()).count();
            println!("{}: {} chunks, {} textures, {n} laid out, {} problems", p.display(), st.words.len() - 2, st.textures.len(), problems.len());
            (all, laid) = (all + st.textures.len(), laid + n);
        }
        println!("{} stores, {all} textures, {laid} laid out by vicerpf; problems: {bad:#?}", stores.len());
        assert!(!stores.is_empty() && bad.is_empty());
    }

    /// Every `step`th texture (VICERPF_STEP, default 50) of every store whose format vicerpf lays out:
    /// level 0 read through texture.rs from all its levels' bytes is the image bcpack-rs reads (`convert`).
    #[test]
    #[ignore]
    fn store_textures_read_through_texture_rs_as_bcpack_reads_them() {
        let step: usize = std::env::var("VICERPF_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(50);
        let (mut n, mut by) = (0, std::collections::BTreeMap::<(u32, u32), usize>::new());
        for p in game_stores() {
            let st = Store::open(&p).unwrap();
            for t in st.textures.iter().step_by(step) {
                let Ok((tex, _)) = st.texture(t) else { continue };
                let Ok(png) = st.png(t) else { continue };
                let ours = texture::pixels(&tex, &texture::level0(&tex).unwrap()).unwrap();
                let theirs = texture::read_png(&png).unwrap();
                if ours != theirs {
                    let (a, b) = (&ours.px, &theirs.px);
                    let diff = a.iter().zip(b.iter()).filter(|(x, y)| x != y).count();
                    let max = a.iter().zip(b.iter()).map(|(x, y)| (*x as i32 - *y as i32).abs()).max().unwrap_or(0);
                    panic!("{}: {:016x} dxgi {} tile {} {}x{} mips {}: {} of {} bytes differ, by at most {max}; sizes {}x{} {:?} and {}x{} {:?}; first {:?} {:?}", p.display(), t.hash, t.dxgi, t.tile_mode, t.width, t.height, t.mips, diff, a.len(), ours.width, ours.height, ours.kind, theirs.width, theirs.height, theirs.kind, &a[..8.min(a.len())], &b[..8.min(b.len())]);
                }
                n += 1;
                *by.entry((t.dxgi, t.tile_mode)).or_default() += 1;
            }
        }
        println!("{n} textures read alike; by (DXGI, tile mode): {by:?}");
        assert!(n > 0);
    }

    /// Every BC6H texture (DXGI 95 and 96) of every store of the package reads, those in BCPack chunks too, which
    /// failed before bcpack-rs 95da8ca (134 of them); its levels go to a DDS and back as no change.
    #[test]
    #[ignore]
    fn every_bc6h_texture_of_the_stores_reads() {
        let dir = std::env::temp_dir().join(format!("vicerpf-bc6h-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut packed, mut plain, mut failed) = (0, 0, Vec::new());
        for p in game_stores() {
            let st = Store::open(&p).unwrap();
            for t in st.textures.iter().filter(|t| readable(st.platform, t) && (t.dxgi == 95 || t.dxgi == 96)) {
                let one = || -> Result<bool> {
                    let (tex, k) = st.texture(t)?;
                    let bcpack = k.clone().any(|k| codec(st.words[k]) != 0 && codec(st.words[k]) != ZLIB);
                    let dds = dir.join(format!("{:016x}.dds", t.hash));
                    std::fs::write(&dds, texture::dds(&tex, &texture::levels(&tex)?))?;
                    let (e, errors) = edits(&st, &[(format!("{:016x}.dds", t.hash), dds.clone())], false);
                    let _ = std::fs::remove_file(&dds);
                    ensure!(e.is_empty() && errors.is_empty(), "{errors:?}, {} edits", e.len());
                    Ok(bcpack)
                };
                match one() {
                    Ok(true) => packed += 1,
                    Ok(false) => plain += 1,
                    Err(e) => failed.push(format!("{}: {:016x}: {e:#}", p.display(), t.hash)),
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        println!("BC6H read: {packed} in BCPack chunks, {plain} in zlib or stored chunks; failed: {}", failed.len());
        for f in failed.iter().take(10) {
            println!("  {f}");
        }
        assert!(packed > 0 && failed.is_empty());
    }

    /// How the 64 KiB tile patterns of 2- and 4-byte pixels were found: of every way to place x and y in the
    /// low 256 bytes (above them every known pattern has `yxyxyxyx`), the smoothest level 0 of 40 textures.
    #[test]
    #[ignore = "reads the game's stores"]
    fn pixel_patterns_of_64k_tiles() {
        use std::collections::BTreeMap;
        let mut wins: BTreeMap<(usize, String), u32> = BTreeMap::new();
        let mut seen: BTreeMap<usize, u32> = BTreeMap::new();
        for p in game_stores() {
            let st = Store::open(&p).unwrap();
            let mut f = std::fs::File::open(&p).unwrap();
            for t in &st.textures {
                let elem = match (st.platform.format)(t.dxgi as u8).bytes { Some(e @ (2 | 4)) if !(st.platform.format)(t.dxgi as u8).block => e, _ => continue };
                if t.tile_mode != 0 || t.array_size != 1 || t.width < 64 || t.height < 64 || seen.get(&elem).copied().unwrap_or(0) >= 40 {
                    continue;
                }
                let low = 8 - elem.trailing_zeros() as usize;
                let xs = (low + 1) / 2;
                let mut best: Option<(f64, String)> = None;
                for m in 0u32..1 << low {
                    if m.count_ones() as usize != xs {
                        continue;
                    }
                    let lo: String = (0..low).map(|i| if m >> i & 1 == 1 { 'x' } else { 'y' }).collect();
                    let pat = format!("{lo}yxyxyxyx");
                    let Some((places, total)) = (vicerpf_core::platform::GFX10_64K.mips)(&pat, elem as u64, 1, t.width, t.height, t.mips) else { continue };
                    let (Some(k0), Some(k1)) = (st.word_at(t.vstart), st.word_at(t.vstart + total)) else { continue };
                    let Ok(data) = st.read(&mut f, k0..k1, None) else { continue };
                    let pl = &places[0];
                    let bytes = &data[pl.off as usize..(pl.off + pl.len) as usize];
                    let order = bcpack::ttpf::untile_order(bytes.len() / elem, pl.pw as usize, pl.ph as usize, &pat);
                    let mut lin = vec![0u8; pl.pw as usize * pl.ph as usize * elem];
                    for (i, d) in order.iter().enumerate() {
                        if let Some(d) = d {
                            lin[d * elem..][..elem].copy_from_slice(&bytes[i * elem..][..elem]);
                        }
                    }
                    let (w, h, row) = (pl.w as usize, pl.h as usize, pl.pw as usize * elem);
                    let mut s = 0f64;
                    for y in 0..h - 1 {
                        for x in 0..(w - 1) * elem {
                            let a = lin[y * row + x] as f64;
                            s += (a - lin[y * row + x + elem] as f64).abs() + (a - lin[(y + 1) * row + x] as f64).abs();
                        }
                    }
                    if best.as_ref().is_none_or(|b| s < b.0) {
                        best = Some((s, pat));
                    }
                }
                if let Some((_, pat)) = best {
                    *wins.entry((elem, pat)).or_default() += 1;
                    *seen.entry(elem).or_default() += 1;
                }
            }
        }
        for ((e, p), n) in &wins {
            println!("{e} bytes: {p} wins {n}");
        }
        for (e, n) in seen {
            let pat = (vicerpf_core::platform::GFX10_64K.pattern)(e, false).unwrap();
            assert!(wins[&(e, pat.to_string())] * 10 >= n * 9, "{e} bytes: {pat} is the smoothest for under 9 in 10");
        }
    }

    /// The arrays of pixel formats read level-major: slice 1's level 1 is its level 0 halved, read that way,
    /// and not read slice-major (each slice's chain in turn), for every array of more than one level. Read
    /// slice-major the smaller levels are other pictures, smoother where they take in padding.
    #[test]
    #[ignore = "reads the game's stores"]
    fn pixel_arrays_read_level_major() {
        let (mut level, mut slice, mut same) = (0, 0, 0);
        for p in game_stores() {
            let st = Store::open(&p).unwrap();
            for t in st.textures.iter().filter(|t| t.array_size > 1 && !t.is_cube() && !(st.platform.format)(t.dxgi as u8).block) {
                let (tex, places, total, data) = match st.array_bytes(t) {
                    Ok(x) => x,
                    Err(e) => {
                        println!("{} {:016x}: {e:#}", p.display(), t.hash);
                        continue;
                    }
                };
                let n = t.array_size as u64;
                // how far level 1 is from level 0 halved (a box of four elements, byte by byte): small when
                // both are the slice's own; a misread can be smooth (padding) but is not the same picture
                let rough = |own: Vec<u8>| {
                    let x = texture::Texture { data: own, name: String::new(), ..tex };
                    let lv = texture::levels(&x).unwrap();
                    let (e, w, h) = (x.format.bytes.unwrap(), x.width as usize, x.height as usize);
                    let mut sum = 0u64;
                    for y in 0..h / 2 {
                        for xx in 0..w / 2 {
                            for c in 0..e {
                                let at = |yy: usize, xs: usize| lv[0][(yy * w + xs) * e + c] as u64;
                                let avg = (at(2 * y, 2 * xx) + at(2 * y, 2 * xx + 1) + at(2 * y + 1, 2 * xx) + at(2 * y + 1, 2 * xx + 1)) / 4;
                                sum += avg.abs_diff(lv[1][(y * (w / 2) + xx) * e + c] as u64);
                            }
                        }
                    }
                    sum
                };
                if t.mips < 2 {
                    same += 1;
                    continue;
                }
                let (l, s) = (rough(level_major(&data, &places, total, n, 1)), rough(data[total as usize..2 * total as usize].to_vec()));
                println!("{} {:016x}: {} levels, level-major {l}, slice-major {s}", p.display(), t.hash, t.mips);
                if l < s { level += 1 } else { slice += 1 }
            }
        }
        println!("level 1 nearer level 0 halved, level-major: {level}, slice-major: {slice}, one level: {same}");
        assert!(level > 0 && slice == 0);
    }

    /// A BC6H texture of the stores previewed at -2, 0 and +2 stops (written to the temp folder to look at).
    #[test]
    #[ignore = "reads the game's stores"]
    fn a_bc6h_texture_previews_at_three_exposures() {
        for p in game_stores() {
            let st = Store::open(&p).unwrap();
            let Some(t) = st.textures.iter().find(|t| t.dxgi == 95 && t.width >= 256 && readable(st.platform, t)) else { continue };
            let (tex, _) = st.texture(t).unwrap();
            let lv0 = texture::level0(&tex).unwrap();
            for ev in [-2.0f32, 0.0, 2.0] {
                std::fs::write(std::env::temp_dir().join(format!("bc6h_{ev}.png")), texture::hdr_png(&tex, &lv0, ev).unwrap()).unwrap();
            }
            println!("{} {:016x} {}x{}", p.display(), t.hash, t.width, t.height);
            return;
        }
    }

    /// Every array and cube map of the stores comes out as one DDS holding all its slices.
    #[test]
    #[ignore = "reads every store of the game"]
    fn every_array_and_cube_of_the_stores_exports() {
        let (mut arrays, mut cubes, mut blank, mut failed) = (0, 0, 0, Vec::new());
        for p in game_stores() {
            let st = Store::open(&p).unwrap();
            let up = st.upstream().unwrap();
            for t in st.textures.iter().filter(|t| t.array_size > 1 || t.is_cube()) {
                let one = || -> Result<bool> {
                    // as convert does: an array of pixels through texture.rs
                    let d = slices_dds(&up, t.hash).or_else(|_| st.array_slices(t).map(|(tex, s)| texture::dds_slices(&tex, &s)))?;
                    let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
                    ensure!(&d[..4] == b"DDS " && &d[84..88] == b"DX10", "no DX10 header");
                    let cube = u(136) & 4 != 0;
                    ensure!(cube == t.is_cube(), "cube flag {cube}");
                    ensure!(u(140) * if cube { 6 } else { 1 } == t.array_size, "array size {} of {}", u(140), t.array_size);
                    // all of the pixel bytes zero would say the slices were not found
                    Ok(d[148..].iter().all(|&b| b == 0))
                };
                match one() {
                    Ok(zero) => {
                        blank += zero as u32;
                        if t.is_cube() { cubes += 1 } else { arrays += 1 }
                    }
                    Err(e) => failed.push(format!("{}: {:016x}: {e:#} (cube {}, {} slices, tile mode {}, {}x{}, {} levels)", p.display(), t.hash, t.is_cube(), t.array_size, t.tile_mode, t.width, t.height, t.mips)),
                }
            }
        }
        println!("arrays: {arrays}, cube maps: {cubes}, all zero: {blank}; failed: {}", failed.len());
        for f in failed.iter() {
            println!("  {f}");
        }
        // shortcut: an R16 array is left out (not read): its slices take twice the 4 KiB tiles' room, and no tile
        // pattern stood out of its 8 slices; find it when a mod needs that texture
        assert!(arrays + cubes > 0 && failed.len() <= 1 && failed.iter().all(|f| f.contains("a layout vicerpf does not know")));
    }

    /// Every texture of every store that vicerpf lays out but bcpack-rs does not decode (the pixel formats,
    /// BC2, BC6H): its DDS (every level), and its PNG where it has one, go back as no change. Only textures
    /// in BCPack chunks (of BC6H) may fail: bcpack-rs decodes BCPack for other formats. Prints the textures
    /// by DXGI format and tile mode, and the ones that failed, by format and tile mode.
    #[test]
    #[ignore]
    fn store_textures_bcpack_does_not_decode_come_back_from_their_dds_and_png() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ttpfback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut by, mut failed) = (std::collections::BTreeMap::<(u32, u32, &str), usize>::new(), std::collections::BTreeMap::<String, usize>::new());
        for p in game_stores() {
            let st = Store::open(&p).unwrap();
            for t in st.textures.iter().filter(|t| readable(st.platform, t) && bcpack::pixels::mode_from_dxgi(t.dxgi).is_none()) {
                let one = || -> Result<&str> {
                    let (tex, _) = st.texture(t)?;
                    let dds = dir.join("t.dds");
                    std::fs::write(&dds, texture::dds(&tex, &texture::levels(&tex)?))?;
                    let mut files = vec![(format!("{:016x}.dds", t.hash), dds)];
                    let png = st.png(t).ok().map(|b| std::fs::write(dir.join("t.png"), b)).transpose()?.is_some();
                    if png {
                        files.push((format!("{:016x}.png", t.hash), dir.join("png").join("t.png")));
                        std::fs::create_dir_all(dir.join("png"))?;
                        std::fs::rename(dir.join("t.png"), dir.join("png").join("t.png"))?;
                    }
                    let (e, errors) = edits(&st, &files, false);
                    ensure!(e.is_empty() && errors.is_empty(), "{errors:?}, {} edits", e.len());
                    Ok(if png { "DDS and PNG" } else { "DDS" })
                };
                match one() {
                    Ok(how) => *by.entry((t.dxgi, t.tile_mode, how)).or_default() += 1,
                    Err(e) => {
                        let why = format!("{e:#}");
                        assert!(why.contains("is BCPack"), "{}: {:016x}: {why}", p.display(), t.hash);
                        *failed.entry(format!("DXGI {}, tile mode {}: BCPack", t.dxgi, t.tile_mode)).or_default() += 1
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        println!("no change from their own files, by (DXGI, tile mode, files): {by:?}
not read: {failed:?}");
        assert!(!by.is_empty());
    }

    #[test]
    fn mod_paths_name_their_store() {
        assert_eq!(split("data/ttdb/ui/ttdb_ui.ttpf/filter_story.png"), Some(("data/ttdb/ui/ttdb_ui.ttpf", "filter_story.png")));
        assert_eq!(split("data.rpf/x.ztd/a.png"), None);
    }
}
