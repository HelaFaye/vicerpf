//! Textures: texture dictionaries (`.ztd` resources) and RDS5 texture stores (`.ttpf`) to PNG or DDS.
//!
//! The detiling below and the Gfx10 mip chain (in `vicerpf_core::platform`) are from bcpack-rs by
//! Ahmet Dedeler (https://github.com/Ahmet-Dedeler/bcpack-rs, src/ttpf.rs, MIT OR Apache-2.0), which keeps them
//! private for formats other than BC1; here they also take 1x1 elements (uncompressed pixels).
//! BCn blocks are decoded to pixels, and BCPack stores read, by bcpack-rs itself.
//!
//! A dictionary (resource type `ztd`) is a pgDictionary in the virtual block (pointers 0x50000000 +
//! offset) of grcTexture headers whose pixels sit in the physical block (0x60000000 + offset), the
//! layout ViceViewerVI documents for the PS5 build. On Xbox every texture seen uses tile mode 5:
//! Gfx10 4 KiB tiles. The 2- and 4-byte element patterns were found from the data: of every way to
//! assign the tile's address bits to x and y, they are the ones that give smooth images (heightmaps,
//! shore-wave data), with their sizes matching the stored ones. The tile modes, their patterns and mip
//! chain, and the format codes are the platform's (`vicerpf_core::platform`).

use anyhow::{bail, ensure, Context, Result};
use bcpack::pixels;
use vicerpf_core::platform::{Format, Place, Platform};

/// One texture of a dictionary.
pub struct Texture {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// +0x3E: 1 a texture or an array of them, 2 cube maps (faces +X, -X, +Y, -Y, +Z, -Z), 3 a volume.
    pub kind: u8,
    pub levels: u32,
    /// What the format code (+0x3F) stands for on `platform`.
    pub format: Format,
    pub tile_mode: u8,
    pub platform: &'static Platform,
    /// The texture's stored bytes (all levels), from the physical block.
    pub data: Vec<u8>,
    /// Where `data` starts in the entry.
    pub at: usize,
}

fn u16_(d: &[u8], o: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(d.get(o..o + 2).context("texture dictionary: read past the end")?.try_into()?))
}
fn u32_(d: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(d.get(o..o + 4).context("texture dictionary: read past the end")?.try_into()?))
}
fn u64_(d: &[u8], o: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(d.get(o..o + 8).context("texture dictionary: read past the end")?.try_into()?))
}

/// Whether `d` is a texture dictionary without textures, as some of the game's are: its header points to its block map,
/// and its counts and lists are all zero.
pub fn empty_dictionary(d: &[u8], virt: usize) -> bool {
    let map = u64_(d, 8).is_ok_and(|p| (0x5000_0040..0x5000_0000 + virt as u64).contains(&p));
    map && d.get(0x20..0x40).is_some_and(|l| l.iter().all(|&b| b == 0))
}

/// The textures of a decoded `.ztd` entry of `platform` whose virtual block is `virt` bytes.
pub fn dictionary(platform: &'static Platform, d: &[u8], virt: usize) -> Result<Vec<Texture>> {
    let v = |p: u64| -> Result<usize> {
        ensure!((0x5000_0000..0x5000_0000 + virt as u64).contains(&p), "pointer 0x{p:x} is not in the virtual block");
        Ok((p - 0x5000_0000) as usize)
    };
    let n = u16_(d, 0x38)? as usize;
    if n == 0 {
        return Ok(Vec::new());
    }
    ensure!(u16_(d, 0x28)? as usize == n, "hash and texture counts differ");
    let texs = v(u64_(d, 0x30)?)?;
    let mut out = Vec::with_capacity(n);
    // headers may name the same pixels and names: how much all of them together may copy, so a small file stays small
    let mut left = d.len().saturating_mul(8);
    for i in 0..n {
        let t = v(u64_(d, texs + 8 * i)?)?;
        let (width, height) = (u16_(d, t + 0x38)? as u32, u16_(d, t + 0x3A)? as u32);
        let code = *d.get(t + 0x3F).context("short texture header")?;
        let elems = u32_(d, t + 8)? as usize;
        let size = elems.checked_mul(u16_(d, t + 0xC)? as usize & 0xFFF).context("texture size overflow")?;
        let data = u64_(d, t + 0x18)?;
        ensure!(data >= 0x6000_0000, "texture {i}: pixels not in the physical block");
        let at = virt.checked_add((data - 0x6000_0000) as usize).with_context(|| format!("texture {i}: pixels past the end"))?;
        let np = u64_(d, t + 0x30)?;
        let name = if np == 0 {
            String::new()
        } else {
            let s = d.get(v(np)? + 8..).with_context(|| format!("texture {i}: its name is past the end"))?;
            let s = s.split(|&b| b == 0).next().unwrap_or_default();
            left = left.checked_sub(s.len()).context("the textures' names take up more than the file could hold")?;
            String::from_utf8_lossy(s).into_owned()
        };
        let pixels = at.checked_add(size).and_then(|end| d.get(at..end)).with_context(|| format!("texture {i}: pixels past the end"))?;
        left = left.checked_sub(size).context("the textures' pixels take up more than the file could hold")?;
        out.push(Texture {
            name: if name.is_empty() { format!("0x{:08x}", u32_(d, v(u64_(d, 0x20)?)? + 4 * i)?) } else { name },
            width,
            height,
            depth: (u16_(d, t + 0x3C)? as u32).max(1),
            kind: *d.get(t + 0x3E).context("short texture header")?,
            levels: (*d.get(t + 0x42).context("short texture header")?).max(1) as u32,
            format: (platform.format)(code),
            tile_mode: *d.get(t + 0x40).context("short texture header")?,
            platform,
            data: pixels.to_vec(),
            at,
        });
    }
    Ok(out)
}

/// Stored level bytes -> its elements, row-major and cropped (bcpack-rs `detile`).
fn detile(data: &[u8], p: &Place, pat: &str, elem: usize) -> Vec<u8> {
    let (pw, ph) = (p.pw as usize, p.ph as usize);
    let order = bcpack::ttpf::untile_order(data.len() / elem, pw, ph, pat);
    let mut lin = vec![0u8; pw * ph * elem];
    for (i, d) in order.iter().enumerate() {
        if let Some(d) = d {
            lin[d * elem..d * elem + elem].copy_from_slice(&data[i * elem..i * elem + elem]);
        }
    }
    let (w, h, ox, oy) = (p.w as usize, p.h as usize, p.ox as usize, p.oy as usize);
    let mut out = Vec::with_capacity(w * h * elem);
    for y in oy..oy + h {
        out.extend_from_slice(&lin[(y * pw + ox) * elem..(y * pw + ox + w) * elem]);
    }
    out
}

/// The places of `t`'s levels, its tile pattern and its bytes an element. The level layout must account
/// for exactly the stored bytes, which checks the tile pattern and mip rules against the data.
fn chain(t: &Texture) -> Result<(Vec<Place>, &'static str, usize)> {
    let tiling = (t.platform.tiling)(t.tile_mode).with_context(|| format!("tile mode {} is not supported", t.tile_mode))?;
    if t.depth != 1 {
        return Err(anyhow::Error::new(crate::convert::NotRead("array and volume textures")).context(format!("arrays and volumes ({} slices) are not read", t.depth)));
    }
    let elem = t.format.bytes.with_context(|| format!("DXGI format {} is not supported", t.format.dxgi))?;
    let block = t.format.block;
    let pat = (tiling.pattern)(elem, block).with_context(|| format!("no tile pattern for DXGI format {}", t.format.dxgi))?;
    let (levels, total) = (tiling.mips)(pat, elem as u64, if block { 4 } else { 1 }, t.width, t.height, t.levels)
        .context("unsupported mip layout")?;
    ensure!(total == t.data.len() as u64, "mip layout ({total} bytes) does not match the stored {} bytes", t.data.len());
    Ok((levels, pat, elem))
}

/// Where each level of `t` lies in its stored bytes, level 0 first: (offset, length). Levels in one mip-tail tile share it.
pub fn level_places(t: &Texture) -> Result<Vec<(u64, u64)>> {
    Ok(chain(t)?.0.iter().map(|p| (p.off, p.len)).collect())
}

/// Every level of `t`, level 0 first, detiled: each level's elements row-major.
pub fn levels(t: &Texture) -> Result<Vec<Vec<u8>>> {
    let (levels, pat, elem) = chain(t)?;
    Ok(levels.iter().map(|p| detile(&t.data[p.off as usize..(p.off + p.len) as usize], p, pat, elem)).collect())
}

/// Every slice of `t` (one, unless it is an array or cube maps), each with its levels as `levels` gives them.
/// An array's slices follow one another, each with its whole chain: of weapon_blood_map's five, read that way
/// slice 1 is the smoother by far (`slice_order_of_dictionary_arrays`). Volumes are not read: their slices
/// take less room than as many textures, so their tiles are laid out in three dimensions.
pub fn slices(t: &Texture) -> Result<Vec<Vec<Vec<u8>>>> {
    if t.depth == 1 {
        return Ok(vec![levels(t)?]);
    }
    if t.kind == 3 {
        // shortcut: volumes of one level and 8-byte pixels only (112 of the game's 120); the others' tiles did not
        // show one pattern (`volume_tile_pattern`): find theirs when a mod needs one
        if t.levels == 1 && t.format.bytes == Some(8) && !t.format.block {
            return volume(t);
        }
        return Err(anyhow::Error::new(crate::convert::NotRead("volume textures")).context(format!("volumes ({} slices, {} levels, DXGI {}) are not read, but for ones of one level and 8-byte pixels", t.depth, t.levels, t.format.dxgi)));
    }
    let n = t.depth as usize;
    ensure!(t.data.len() % n == 0, "{} bytes for {n} slices", t.data.len());
    t.data
        .chunks(t.data.len() / n)
        .map(|d| levels(&Texture { name: String::new(), depth: 1, data: d.to_vec(), ..*t }))
        .collect()
}

/// The 4 KiB tile of a volume of 8-byte pixels: 8 x 8 x 8 of them, the address bits x, z, y in turn from the lowest
/// (3D Morton order). Of the game's 112 such volumes (DXGI 10, the 17-cubed colour tables among them), every one
/// is smoothest read this way (`volume_tile_pattern`); the tiles go in x, then y, then z.
const VOLUME_8: &str = "xzyxzyxzy";

/// A volume of one level and 8-byte pixels as its depth slices, each a level of `width` x `height` row-major.
fn volume(t: &Texture) -> Result<Vec<Vec<Vec<u8>>>> {
    let (w, h, d) = (t.width as usize, t.height as usize, t.depth as usize);
    let (nx, ny, nz) = (w.div_ceil(8), h.div_ceil(8), d.div_ceil(8));
    ensure!(t.data.len() == nx * ny * nz * 4096, "{} bytes for a volume of {w} x {h} x {d} in 4 KiB tiles of 8 x 8 x 8", t.data.len());
    let at = |x: usize, y: usize, z: usize| {
        let tile = ((z / 8) * ny + y / 8) * nx + x / 8;
        let (mut c, mut o) = ([x % 8, z % 8, y % 8], 0);
        for (i, k) in VOLUME_8.bytes().map(|b| match b { b'x' => 0, b'z' => 1, _ => 2 }).enumerate() {
            o |= (c[k] & 1) << i;
            c[k] >>= 1;
        }
        tile * 4096 + o * 8
    };
    Ok((0..d).map(|z| vec![(0..h).flat_map(|y| (0..w).flat_map(move |x| t.data[at(x, y, z)..at(x, y, z) + 8].to_vec())).collect()]).collect())
}

/// Level 0 of `t`, detiled: its elements row-major.
pub fn level0(t: &Texture) -> Result<Vec<u8>> {
    let (levels, pat, elem) = chain(t)?;
    let p = &levels[0];
    Ok(detile(&t.data[p.off as usize..(p.off + p.len) as usize], p, pat, elem))
}

/// What an `Image`'s samples are.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Px {
    /// 8-bit RGBA
    Rgba8,
    /// 16-bit grey, little-endian: the R16 formats
    Grey16,
    /// 16-bit RGBA, little-endian: R10G10B10A2 and R16G16_FLOAT, which 8 bits would not hold
    Rgba16,
}

impl Px {
    /// Channels a pixel, bytes a sample.
    fn shape(self) -> (usize, usize) {
        match self {
            Px::Rgba8 => (4, 1),
            Px::Grey16 => (1, 2),
            Px::Rgba16 => (4, 2),
        }
    }
}

//// Pixels of a level.
#[derive(Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub kind: Px,
    pub px: Vec<u8>,
}

impl Image {
    /// Whether more than 1 in 20 of its pixels are half see-through (alpha 16 to 239): glass or smoke, not the soft
    /// edge of a cutout. BC1 cannot hold them.
    pub fn half_clear(&self) -> bool {
        let (step, at) = match self.kind {
            Px::Rgba8 => (4, 3),
            Px::Rgba16 => (8, 7),
            Px::Grey16 => return false,
        };
        self.px.chunks_exact(step).filter(|p| (16..240).contains(&p[at])).count() * 20 > self.px.len() / step
    }
}

/// The `w` x `h` elements `lv` of DXGI format `dxgi` as pixels. A format of fewer channels fills the
/// others: R8 and A8 as grey (A8's alpha in the grey), R8G8 and R16G16 with blue 0, all opaque. R16G16_FLOAT
/// keeps its bits as R16_FLOAT does in the grey; R10G10B10A2's samples are widened by repeating their
/// top bits, so that their top 10 (and 2) bits are the stored ones.
pub(crate) fn decode(dxgi: u32, w: u32, h: u32, lv: &[u8]) -> Result<Image> {
    let (kind, px) = match dxgi {
        53..=57 => (Px::Grey16, lv.to_vec()),
        27..=32 => (Px::Rgba8, lv.to_vec()),
        87..=93 => (Px::Rgba8, lv.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], if matches!(dxgi, 88 | 92 | 93) { 255 } else { p[3] }]).collect()),
        61 | 65 => (Px::Rgba8, lv.iter().flat_map(|&v| [v, v, v, 255]).collect()),
        49 => (Px::Rgba8, lv.chunks_exact(2).flat_map(|p| [p[0], p[1], 0, 255]).collect()),
        24 => {
            let px = lv.chunks_exact(4).flat_map(|p| {
                let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                let c = |s: u32| (v >> s & 0x3FF) as u16;
                [c(0) << 6 | c(0) >> 4, c(10) << 6 | c(10) >> 4, c(20) << 6 | c(20) >> 4, (v >> 30) as u16 * 0x5555]
            });
            (Px::Rgba16, px.flat_map(u16::to_le_bytes).collect())
        }
        34 => (Px::Rgba16, lv.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2], p[3], 0, 0, 255, 255]).collect()),
        11 => (Px::Rgba16, lv.to_vec()),
        d => {
            let (mode, signed) = pixels::mode_from_dxgi(d).with_context(|| format!("DXGI format {d} has no PNG form (written as DDS)"))?;
            let (bw, bh) = (w.div_ceil(4) as usize, h.div_ceil(4) as usize);
            (Px::Rgba8, pixels::blocks_to_rgba(mode, signed, lv, bw, bh, w as usize, h as usize)?)
        }
    };
    Ok(Image { width: w, height: h, kind, px })
}

/// Level 0 as pixels, when its format has a PNG form (not BC2, BC6H or the 16- and 32-bit floats of
/// more than one channel or one, DXGI 10 and 41).
pub fn pixels(t: &Texture, lv0: &[u8]) -> Result<Image> {
    decode(t.format.dxgi, t.width, t.height, lv0)
}

/// Level 0 as PNG, in the form that keeps every stored bit: 16-bit grey for R16, 16-bit RGBA for
/// R10G10B10A2, 16-bit RGB for R16G16_FLOAT, 8-bit grey for R8 and A8, 8-bit RGB for R8G8, else 8-bit RGBA.
pub fn png(t: &Texture, lv0: &[u8]) -> Result<Vec<u8>> {
    use png::{BitDepth::*, ColorType::*};
    let img = pixels(t, lv0)?;
    // the channels written, of the image's
    let (color, depth, keep): (_, _, &[usize]) = match (img.kind, t.format.dxgi) {
        (Px::Grey16, _) => (Grayscale, Sixteen, &[0]),
        (Px::Rgba16, 34) => (Rgb, Sixteen, &[0, 1, 2]),
        (Px::Rgba16, _) => (Rgba, Sixteen, &[0, 1, 2, 3]),
        (Px::Rgba8, 61 | 65) => (Grayscale, Eight, &[0]),
        (Px::Rgba8, 49) => (Rgb, Eight, &[0, 1, 2]),
        (Px::Rgba8, _) => (Rgba, Eight, &[0, 1, 2, 3]),
    };
    let (ch, size) = img.kind.shape();
    let mut data = Vec::with_capacity(img.px.len() / ch * keep.len());
    for p in img.px.chunks_exact(ch * size) {
        for &c in keep {
            data.extend(p[c * size..(c + 1) * size].iter().rev()); // PNG's samples are big-endian
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, img.width, img.height);
        enc.set_color(color);
        enc.set_depth(depth);
        enc.write_header()?.write_image_data(&data)?;
    }
    Ok(out)
}

/// The formats of more range than 0 to 1 that `hdr_png` shows: BC6H and the 16- and 32-bit floats.
pub fn is_hdr(dxgi: u32) -> bool {
    matches!(dxgi, 95 | 96 | 10 | 34 | 41 | 54)
}

/// Level 0 of an HDR texture (`is_hdr`) as a PNG to look at: its colours times 2^`ev` (stops of exposure),
/// tone mapped as bcpack-rs previews BC6H (Reinhard, x / (1 + x), then to the power 1/2.2), alpha opaque.
pub fn hdr_png(t: &Texture, lv0: &[u8], ev: f32) -> Result<Vec<u8>> {
    let (w, h) = (t.width as usize, t.height as usize);
    let f16 = |b: &[u8]| half::f16::from_le_bytes([b[0], b[1]]).to_f32();
    let f32_ = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let rgb: Vec<[f32; 3]> = match t.format.dxgi {
        95 | 96 => {
            // shortcut: bcpack-rs gives BC6H only tone mapped to 8 bits, which is undone here, so steps show in
            // the brightest values and 255 comes back as 254's (about 110); decode its halves if that matters
            let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
            let px = pixels::blocks_to_rgba(bcpack::format::Mode::Bc6h, t.format.dxgi == 96, lv0, bw, bh, w, h)?;
            let lin = |v: u8| {
                let l = (v.min(254) as f32 / 255.0).powf(2.2);
                l / (1.0 - l)
            };
            px.chunks_exact(4).map(|p| [lin(p[0]), lin(p[1]), lin(p[2])]).collect()
        }
        10 => lv0.chunks_exact(8).map(|p| [f16(&p[0..]), f16(&p[2..]), f16(&p[4..])]).collect(),
        34 => lv0.chunks_exact(4).map(|p| [f16(&p[0..]), f16(&p[2..]), 0.0]).collect(),
        54 => lv0.chunks_exact(2).map(|p| [f16(p); 3]).collect(),
        41 => lv0.chunks_exact(4).map(|p| [f32_(p); 3]).collect(),
        d => bail!("DXGI {d} ({}) is not an HDR format", dxgi_name(d)),
    };
    ensure!(rgb.len() >= w * h, "level 0 holds {} pixels, not {w} x {h}", rgb.len());
    let scale = 2f32.powf(ev);
    let map = |x: f32| {
        let x = (x * scale).max(0.0);
        let x = if x.is_finite() { x / (1.0 + x) } else { 1.0 };
        (x.powf(1.0 / 2.2) * 255.0).round() as u8
    };
    let px: Vec<u8> = rgb[..w * h].iter().flat_map(|c| [map(c[0]), map(c[1]), map(c[2]), 255]).collect();
    png(&Texture { format: (t.platform.format)(28), data: Vec::new(), name: String::new(), ..*t }, &px)
}

/// A PNG as `Image`: 16-bit grey stays 16-bit grey, other 16-bit images become 16-bit RGBA, 8-bit ones
/// 8-bit RGBA.
pub fn read_png(bytes: &[u8]) -> Result<Image> {
    let not = |e: png::DecodingError| anyhow::anyhow!("{e}: the file is not a whole PNG image (a JPEG, WebP or a damaged file?); save the image as PNG");
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut r = dec.read_info().map_err(not)?;
    let mut buf = vec![0; r.output_buffer_size().context("PNG too large")?];
    let info = r.next_frame(&mut buf).map_err(not)?;
    buf.truncate(info.buffer_size());
    let (w, h) = (info.width, info.height);
    let sixteen = info.bit_depth == png::BitDepth::Sixteen;
    if sixteen && info.color_type == png::ColorType::Grayscale {
        return Ok(Image { width: w, height: h, kind: Px::Grey16, px: buf.chunks_exact(2).flat_map(|p| [p[1], p[0]]).collect() });
    }
    let (kind, size) = if sixteen { (Px::Rgba16, 2) } else { (Px::Rgba8, 1) };
    // the channel each of R, G, B and A comes from; None: opaque
    let from = match info.color_type {
        png::ColorType::Rgba => [Some(0), Some(1), Some(2), Some(3)],
        png::ColorType::Rgb => [Some(0), Some(1), Some(2), None],
        png::ColorType::GrayscaleAlpha => [Some(0), Some(0), Some(0), Some(1)],
        png::ColorType::Grayscale => [Some(0), Some(0), Some(0), None],
        c => bail!("PNG colour type {c:?} is not supported"),
    };
    let mut px = Vec::with_capacity(w as usize * h as usize * 4 * size);
    for p in buf.chunks_exact(info.color_type.samples() * size) {
        for c in from {
            match c {
                Some(c) => px.extend(p[c * size..(c + 1) * size].iter().rev()),
                None => px.resize(px.len() + size, 255),
            }
        }
    }
    Ok(Image { width: w, height: h, kind, px })
}

/// The sRGB formats with an alpha, without BC1 (`black_under_clear`).
fn srgb_with_alpha(dxgi: u32) -> bool {
    matches!(dxgi, 29 | 75 | 78 | 91 | 99)
}

/// Whether the mips of `img`, a texture's level 0 in DXGI format `dxgi`, are made with its colour weighted by alpha:
/// a cutout (a leaf, a fence) whose see-through pixels were left black, which a plain average mixes into its edge.
/// The format is sRGB with an alpha (not BC1, whose clear pixels always read as black), at least 1 in 1,000 pixels
/// are clear (alpha under 16), and at least 99% of those are near black (R, G and B under 10). The game's own mips are
/// plain averages, and its sRGB textures can hold a mask in the alpha, so everything else stays one.
fn black_under_clear(dxgi: u32, img: &Image) -> bool {
    if !srgb_with_alpha(dxgi) || img.kind == Px::Grey16 {
        return false;
    }
    let (ch, size) = img.kind.shape();
    let (mut clear, mut black) = (0, 0);
    for p in img.px.chunks_exact(ch * size) {
        // of 16-bit samples the top byte, as `encode` takes them
        let v = |c: usize| p[c * size + size - 1];
        if v(3) < 16 {
            clear += 1;
            black += (v(0) < 10 && v(1) < 10 && v(2) < 10) as usize;
        }
    }
    clear * 1000 >= img.px.len() / (ch * size) && black * 100 >= clear * 99
}

/// `img` halved (box filter; an odd size repeats its last row or column). `by_alpha` weights the colour by alpha, so
/// a pixel nobody can see adds none (`black_under_clear` says when); the alpha itself is always the plain average, and
/// so is the colour of four pixels that are all clear, which have no weights to go by.
pub(crate) fn half(img: &Image, by_alpha: bool) -> Image {
    let (w, h) = ((img.width / 2).max(1), (img.height / 2).max(1));
    let (ch, size) = img.kind.shape();
    let sample = |x: u32, y: u32, c: usize| -> u32 {
        let (x, y) = (x.min(img.width - 1) as usize, y.min(img.height - 1) as usize);
        let o = ((y * img.width as usize + x) * ch + c) * size;
        if size == 2 { u16::from_le_bytes([img.px[o], img.px[o + 1]]) as u32 } else { img.px[o] as u32 }
    };
    let mut px = Vec::with_capacity(w as usize * h as usize * ch * size);
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = (2 * x, 2 * y);
            let four = |c: usize| [sample(sx, sy, c), sample(sx + 1, sy, c), sample(sx, sy + 1, c), sample(sx + 1, sy + 1, c)];
            let alpha = if by_alpha && ch == 4 { four(3) } else { [0; 4] };
            let a: u32 = alpha.iter().sum();
            for c in 0..ch {
                let s = four(c);
                let v = if a > 0 && c < 3 {
                    // u64: 16-bit samples times 16-bit alphas
                    let sum: u64 = s.iter().zip(alpha).map(|(&s, a)| s as u64 * a as u64).sum();
                    ((sum + a as u64 / 2) / a as u64) as u32
                } else {
                    (s.iter().sum::<u32>() + 2) / 4
                };
                if size == 2 {
                    px.extend_from_slice(&(v as u16).to_le_bytes())
                } else {
                    px.push(v as u8)
                }
            }
        }
    }
    Image { width: w, height: h, kind: img.kind, px }
}

/// The elements (row-major) of `img` in DXGI format `dxgi`: the inverse of `decode` for the pixel formats.
fn encode(dxgi: u32, img: &Image) -> Result<Vec<u8>> {
    use block_compression::{encode::compress_rgba8, BC7Settings, CompressionVariant as V};
    // 8-bit RGBA (of 16-bit samples the top byte)
    let rgba = || -> Result<Vec<u8>> {
        Ok(match img.kind {
            Px::Rgba8 => img.px.clone(),
            Px::Rgba16 => img.px.chunks_exact(2).map(|s| s[1]).collect(),
            Px::Grey16 => bail!("a 16-bit grey image for an RGBA format"),
        })
    };
    // 16-bit RGBA (8-bit samples times 257)
    let rgba16 = || -> Result<Vec<u16>> {
        Ok(match img.kind {
            Px::Rgba16 => img.px.chunks_exact(2).map(|s| u16::from_le_bytes([s[0], s[1]])).collect(),
            Px::Rgba8 => img.px.iter().map(|&v| v as u16 * 257).collect(),
            Px::Grey16 => bail!("a 16-bit grey image for an RGBA format"),
        })
    };
    Ok(match dxgi {
        53..=57 if img.kind == Px::Grey16 => img.px.clone(),
        53..=57 => rgba16()?.chunks_exact(4).flat_map(|p| p[0].to_le_bytes()).collect(),
        27..=32 => rgba()?,
        11 => rgba16()?.iter().flat_map(|v| v.to_le_bytes()).collect(),
        87..=93 => rgba()?.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect(),
        61 | 65 => rgba()?.chunks_exact(4).map(|p| p[0]).collect(),
        49 => rgba()?.chunks_exact(4).flat_map(|p| [p[0], p[1]]).collect(),
        24 => rgba16()?.chunks_exact(4).flat_map(|p| (p[0] as u32 >> 6 | (p[1] as u32 >> 6) << 10 | (p[2] as u32 >> 6) << 20 | (p[3] as u32 >> 14) << 30).to_le_bytes()).collect(),
        34 => rgba16()?.chunks_exact(4).flat_map(|p| {
            let (r, g) = (p[0].to_le_bytes(), p[1].to_le_bytes());
            [r[0], r[1], g[0], g[1]]
        }).collect(),
        // BC6H from the image's samples as values 0 to 1 (a PNG holds no more range than that)
        95 | 96 => {
            use block_compression::{encode::compress_rgba16, BC6HSettings};
            let src = rgba16()?;
            let (w, h) = (img.width as usize, img.height as usize);
            let (pw, ph) = (w.next_multiple_of(4), h.next_multiple_of(4));
            let mut padded = vec![half::f16::ZERO; pw * ph * 4];
            for y in 0..ph {
                for x in 0..pw {
                    let o = (y.min(h - 1) * w + x.min(w - 1)) * 4;
                    for c in 0..4 {
                        padded[(y * pw + x) * 4 + c] = half::f16::from_f32(src[o + c] as f32 / 65535.0);
                    }
                }
            }
            let variant = V::BC6H(BC6HSettings::basic());
            let mut out = vec![0u8; variant.blocks_byte_size(pw as u32, ph as u32)];
            compress_rgba16(variant, &padded, &mut out, pw as u32, ph as u32, pw as u32 * 4);
            out
        }
        _ => {
            let variant = match dxgi {
                70..=72 => V::BC1,
                73..=75 => V::BC2,
                76..=78 => V::BC3,
                79 | 80 => V::BC4,
                82 | 83 => V::BC5,
                97..=99 => V::BC7(BC7Settings::alpha_basic()),
                d => bail!("encoding DXGI format {d} is not supported"),
            };
            // whole blocks: pad by repeating the last column and row
            let src = rgba()?;
            let (w, h) = (img.width as usize, img.height as usize);
            let (pw, ph) = (w.next_multiple_of(4), h.next_multiple_of(4));
            let mut padded = vec![0u8; pw * ph * 4];
            for y in 0..ph {
                for x in 0..pw {
                    let o = (y.min(h - 1) * w + x.min(w - 1)) * 4;
                    padded[(y * pw + x) * 4..][..4].copy_from_slice(&src[o..o + 4]);
                }
            }
            let clear = if matches!(dxgi, 70..=72) { fill_clear(&mut padded, pw) } else { Vec::new() };
            let mut out = vec![0u8; variant.blocks_byte_size(pw as u32, ph as u32)];
            compress_rgba8(variant, &padded, &mut out, pw as u32, ph as u32, pw as u32 * 4);
            for (k, mask) in clear {
                clear_block(&mut out[k * 8..][..8], &std::array::from_fn(|i| padded[block_px(k, i, pw)..][..3].try_into().unwrap()), mask);
            }
            out
        }
    })
}

/// Where pixel `i` (of 16) of block `k` is in an RGBA image `pw` pixels wide.
fn block_px(k: usize, i: usize, pw: usize) -> usize {
    let bw = pw / 4;
    ((k / bw * 4 + i / 4) * pw + k % bw * 4 + i % 4) * 4
}

/// The blocks of `px` (whole blocks, `pw` pixels wide) with see-through pixels, alpha under 128, and a bit for each
/// of those pixels. They take the colours of the block's solid ones in turn: one colour for all of them would pull
/// at the block's two.
fn fill_clear(px: &mut [u8], pw: usize) -> Vec<(usize, u16)> {
    let mut found = Vec::new();
    for k in 0..px.len() / 64 {
        let mask = (0..16).filter(|&i| px[block_px(k, i, pw) + 3] < 128).fold(0u16, |m, i| m | 1 << i);
        if mask == 0 {
            continue;
        }
        let solid: Vec<[u8; 3]> = (0..16).filter(|i| mask >> i & 1 == 0).map(|i| px[block_px(k, i, pw)..][..3].try_into().unwrap()).collect();
        for (i, c) in (0..16).filter(|i| mask >> i & 1 == 1).zip(solid.iter().cycle()) {
            px[block_px(k, i, pw)..][..3].copy_from_slice(c);
        }
        found.push((k, mask));
    }
    found
}

/// The BC1 block `b` of the colours `px` with the pixels of `mask` see-through: its two colours the other way round,
/// which makes index 2 their middle and index 3 see-through, and each other pixel the nearest of the three.
fn clear_block(b: &mut [u8], px: &[[u8; 3]; 16], mask: u16) {
    let (p, q) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
    let (lo, hi) = (p.min(q), p.max(q));
    let rgb = |v: u16| {
        let (r, g, b) = ((v >> 11) as i32, (v >> 5 & 63) as i32, (v & 31) as i32);
        [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
    };
    let (l, h) = (rgb(lo), rgb(hi));
    let three = [l, h, std::array::from_fn(|c| (l[c] + h[c]) / 2)];
    let bits = (0..16).fold(0u32, |bits, i| {
        let far = |j: &u32| (0..3).map(|c| (three[*j as usize][c] - px[i][c] as i32).pow(2)).sum::<i32>();
        bits | if mask >> i & 1 == 1 { 3 } else { (0..3).min_by_key(far).unwrap() } << (2 * i)
    });
    b[..2].copy_from_slice(&lo.to_le_bytes());
    b[2..4].copy_from_slice(&hi.to_le_bytes());
    b[4..].copy_from_slice(&bits.to_le_bytes());
}

/// Row-major elements of one level into its stored bytes (the inverse of `detile`); the padding,
/// and the other levels sharing a mip-tail tile, keep their bytes.
fn retile(stored: &mut [u8], p: &Place, pat: &str, elem: usize, elems: &[u8]) {
    let pw = p.pw as usize;
    let order = bcpack::ttpf::untile_order(stored.len() / elem, pw, p.ph as usize, pat);
    let (w, h, ox, oy) = (p.w as usize, p.h as usize, p.ox as usize, p.oy as usize);
    for (i, d) in order.iter().enumerate() {
        let Some(d) = *d else { continue };
        let (x, y) = (d % pw, d / pw);
        if (ox..ox + w).contains(&x) && (oy..oy + h).contains(&y) {
            let s = ((y - oy) * w + x - ox) * elem;
            stored[i * elem..i * elem + elem].copy_from_slice(&elems[s..s + elem]);
        }
    }
}

/// `t`'s stored bytes in `entry` replaced by `img`, every mip level made from it (`half`). Returns false (and
/// changes nothing) when `img` is already level 0's pixels, so an unedited PNG keeps the encoding. Only
/// what the image changes is encoded again: an element of a level (a pixel, or a block of 4x4) keeps its
/// stored bytes when no pixel of level 0 it is made from (by the halving below) changed, so an edit of a
/// block-compressed texture changes the edited blocks and the mip blocks made from them, nothing else.
pub fn replace(entry: &mut [u8], t: &Texture, img: &Image) -> Result<bool> {
    ensure!((img.width, img.height) == (t.width, t.height), "{}: the image is {}x{}, the texture {}x{}: give the image at the texture's size", t.name, img.width, img.height, t.width, t.height);
    let stored_levels = levels(t)?;
    let old = pixels(t, &stored_levels[0]).ok();
    // a 16-bit image for a texture of 8-bit samples: its top bytes, which are all `encode` takes of it
    let narrowed;
    let img = match &old {
        Some(o) if o.kind == Px::Rgba8 && img.kind == Px::Rgba16 => {
            narrowed = Image { width: img.width, height: img.height, kind: Px::Rgba8, px: img.px.chunks_exact(2).map(|s| s[1]).collect() };
            &narrowed
        }
        _ => img,
    };
    if old.as_ref() == Some(img) {
        return Ok(false);
    }
    let (w0, h0) = (t.width as usize, t.height as usize);
    let size = img.kind.shape().0 * img.kind.shape().1;
    let mut changed: Vec<bool> = match &old {
        Some(o) if o.kind == img.kind => o.px.chunks_exact(size).zip(img.px.chunks_exact(size)).map(|(a, b)| a != b).collect(),
        _ => vec![true; w0 * h0],
    };
    let (levels, pat, elem) = chain(t)?;
    let stored = &mut entry[t.at..t.at + t.data.len()];
    let by_alpha = black_under_clear(t.format.dxgi, img);
    let mut level = img.clone();
    let (mut w, mut h) = (w0, h0);
    let b = if t.format.block { 4 } else { 1 };
    for (i, p) in levels.iter().enumerate() {
        if i > 0 {
            level = half(&level, by_alpha);
            // as `half` takes its pixels: 2x2, an odd size repeating its last row or column
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            changed = (0..nw * nh).map(|k| (0..4).any(|q| changed[(2 * (k / nw) + q / 2).min(h - 1) * w + (2 * (k % nw) + q % 2).min(w - 1)])).collect();
            (w, h) = (nw, nh);
        }
        let mut elems = encode(t.format.dxgi, &level)?;
        ensure!(elems.len() == stored_levels[i].len(), "level {i}: {} bytes encoded, {} stored", elems.len(), stored_levels[i].len());
        let bw = w.div_ceil(b);
        for (k, e) in elems.chunks_exact_mut(elem).enumerate() {
            let (x0, y0) = (k % bw * b, k / bw * b);
            if !(y0..(y0 + b).min(h)).any(|y| (x0..(x0 + b).min(w)).any(|x| changed[y * w + x])) {
                e.copy_from_slice(&stored_levels[i][k * elem..(k + 1) * elem]);
            }
        }
        retile(&mut stored[p.off as usize..(p.off + p.len) as usize], p, pat, elem, &elems);
    }
    Ok(true)
}

/// `vicerpf texture encode`: the stored bytes of an Xbox texture whose object header (at least 0x48 bytes, read as
/// `dictionary` reads one: width +0x38, height +0x3A, depth +0x3C, kind +0x3E, format code +0x3F, tile mode +0x40,
/// levels +0x42, stored size u32 +0x08 times u16 +0x0C & 0xFFF) is `header`, with `img` at level 0 and every other
/// level made from it, as `replace` writes them into an archive. `stored`, the texture's current bytes, keeps what the
/// image does not change; without it the texture starts from zeros. A single 2D texture only (kind 1, depth 1).
pub fn encode_stored(header: &[u8], stored: Option<&[u8]>, img: &Image) -> Result<Vec<u8>> {
    ensure!(header.len() >= 0x48, "the header is {} bytes: give at least 0x48 bytes of the texture object", header.len());
    let (kind, depth) = (header[0x3E], u16_(header, 0x3C)?.max(1));
    ensure!(kind == 1 && depth == 1, "kind {kind}, depth {depth}: only a single 2D texture (kind 1, depth 1) is written");
    let size = (u32_(header, 8)? as usize).checked_mul(u16_(header, 0xC)? as usize & 0xFFF).context("texture size overflow")?;
    let data = match stored {
        Some(s) => {
            ensure!(s.len() == size, "the stored bytes are {} long, the header says {size}", s.len());
            s.to_vec()
        }
        None => vec![0; size],
    };
    let platform = &vicerpf_core::platform::XBOX_SERIES;
    let t = Texture {
        name: "texture".into(),
        width: u16_(header, 0x38)? as u32,
        height: u16_(header, 0x3A)? as u32,
        depth: 1,
        kind,
        levels: header[0x42].max(1) as u32,
        format: (platform.format)(header[0x3F]),
        tile_mode: header[0x40],
        platform,
        data: data.clone(),
        at: 0,
    };
    let mut out = data;
    replace(&mut out, &t, img)?;
    Ok(out)
}

/// A DXGI format's name (DXGI_FORMAT_ without its prefix), for the ones textures are seen in.
fn dxgi_name(dxgi: u32) -> &'static str {
    match dxgi {
        2 => "R32G32B32A32_FLOAT",
        10 => "R16G16B16A16_FLOAT",
        11 => "R16G16B16A16_UNORM",
        24 => "R10G10B10A2_UNORM",
        26 => "R11G11B10_FLOAT",
        27 => "R8G8B8A8_TYPELESS",
        28 => "R8G8B8A8_UNORM",
        29 => "R8G8B8A8_UNORM_SRGB",
        34 => "R16G16_FLOAT",
        35 => "R16G16_UNORM",
        41 => "R32_FLOAT",
        49 => "R8G8_UNORM",
        53 => "R16_TYPELESS",
        54 => "R16_FLOAT",
        56 => "R16_UNORM",
        57 => "R16_UINT",
        61 => "R8_UNORM",
        65 => "A8_UNORM",
        71 => "BC1_UNORM",
        72 => "BC1_UNORM_SRGB",
        74 => "BC2_UNORM",
        75 => "BC2_UNORM_SRGB",
        77 => "BC3_UNORM",
        78 => "BC3_UNORM_SRGB",
        80 => "BC4_UNORM",
        81 => "BC4_SNORM",
        83 => "BC5_UNORM",
        84 => "BC5_SNORM",
        87 => "B8G8R8A8_UNORM",
        88 => "B8G8R8X8_UNORM",
        91 => "B8G8R8A8_UNORM_SRGB",
        93 => "B8G8R8X8_UNORM_SRGB",
        95 => "BC6H_UF16",
        96 => "BC6H_SF16",
        98 => "BC7_UNORM",
        99 => "BC7_UNORM_SRGB",
        _ => "a format without a name here",
    }
}

/// The UNORM form of an sRGB format: the two have the same bytes.
pub(crate) fn unorm(dxgi: u32) -> u32 {
    match dxgi {
        29 | 72 | 75 | 78 | 99 => dxgi - 1,
        91 => 87,
        93 => 88,
        d => d,
    }
}

/// The levels of DDS file `d` for `t` (up to `t.levels` of them, each its elements row-major), checked
/// against `t`: the same size, the same format (the DX10 header's DXGI number, or a FourCC that names
/// it; a format's sRGB and UNORM forms are taken for each other), one 2D texture.
pub fn read_dds(t: &Texture, d: &[u8]) -> Result<Vec<Vec<u8>>> {
    let DdsForm { width: w, height: h, mips, dxgi, start } = dds_form(d, &format!(" ({})", dxgi_name(t.format.dxgi)))?;
    ensure!(
        (w, h) == (t.width, t.height) && unorm(dxgi) == unorm(t.format.dxgi),
        "the DDS is {w}x{h} in DXGI format {dxgi} ({}); texture {} is {}x{} in DXGI format {} ({}) with {} levels: save it in that size and format, or give a PNG",
        dxgi_name(dxgi), t.name, t.width, t.height, t.format.dxgi, dxgi_name(t.format.dxgi), t.levels
    );
    let elem = t.format.bytes.with_context(|| format!("DXGI format {} is not supported", t.format.dxgi))?;
    let (mut out, mut at) = (Vec::new(), start);
    for i in 0..mips.min(t.levels) {
        let (lw, lh) = ((w >> i).max(1), (h >> i).max(1));
        let n = if t.format.block { lw.div_ceil(4) * lh.div_ceil(4) } else { lw * lh } as usize * elem;
        out.push(d.get(at..at + n).with_context(|| format!("the DDS ends inside level {i}"))?.to_vec());
        at += n;
    }
    Ok(out)
}

/// What the header of a DDS file says of its one 2D texture, and where its levels start.
pub(crate) struct DdsForm {
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub dxgi: u32,
    pub start: usize,
}

/// The header of DDS file `d`. `like` is the format to save it in, for the errors: ` (BC7_UNORM)`, or nothing.
pub(crate) fn dds_form(d: &[u8], like: &str) -> Result<DdsForm> {
    let u = |o: usize| -> Result<u32> { Ok(u32::from_le_bytes(d.get(o..o + 4).context("a DDS file shorter than its header: save it again, or give a PNG")?.try_into()?)) };
    ensure!(d.starts_with(b"DDS ") && u(4)? == 124, "not a DDS file: save the texture as DDS with a DX10 header, or give a PNG");
    let (h, w, mips, cc) = (u(12)?, u(16)?, u(28)?.max(1), u(84)?);
    ensure!(u(80)? & 4 != 0, "a DDS whose pixel format is given by masks: save it with a DX10 header{like}, or give a PNG");
    ensure!(u(112)? & (0x200 | 0x20_0000) == 0, "the DDS is a cube map or a volume, not one 2D texture");
    let (dxgi, start) = match &cc.to_le_bytes() {
        b"DX10" => {
            ensure!(u(132)? == 3 && u(136)? & 4 == 0 && u(140)? <= 1, "the DDS is not one 2D texture (an array, a cube map or a volume)");
            (u(128)?, 148)
        }
        b"DXT1" => (71, 128),
        b"DXT3" => (74, 128),
        b"DXT5" => (77, 128),
        b"ATI1" | b"BC4U" => (80, 128),
        b"BC4S" => (81, 128),
        b"ATI2" | b"BC5U" => (83, 128),
        b"BC5S" => (84, 128),
        // the D3DFMT numbers of the float formats
        _ => match cc {
            111 => (54, 128),
            112 => (34, 128),
            113 => (10, 128),
            114 => (41, 128),
            _ => bail!("the DDS's FourCC {} is not one vicerpf takes: save it with a DX10 header{like}, or give a PNG", cc.to_le_bytes().escape_ascii()),
        },
    };
    // a FourCC form followed by a DX10 header anyway (only the FourCC `DX10` has one): its levels would be read 20 bytes off
    ensure!(
        start == 148 || !(u(128).is_ok_and(|f| unorm(f) == unorm(dxgi)) && u(132).is_ok_and(|v| v == 3) && u(140).is_ok_and(|v| v == 1)),
        "the DDS has the FourCC {} and a DX10 header after it, which goes with the FourCC DX10 only: save it again with one header",
        cc.to_le_bytes().escape_ascii()
    );
    Ok(DdsForm { width: w, height: h, mips, dxgi, start })
}

/// `image` as a DDS file with one level, in a format of the game's ped pictures: `BC5` or `BC1`.
pub(crate) fn one_level(image: &Image, dxgi: u32) -> Result<Vec<u8>> {
    let platform = vicerpf_core::platform::XBOX_SERIES.stores;
    let t = Texture { name: String::new(), width: image.width, height: image.height, depth: 1, kind: 1, levels: 1, format: (platform.format)(dxgi as u8), tile_mode: 0, platform, data: Vec::new(), at: 0 };
    Ok(dds(&t, &[encode(dxgi, image)?]))
}

/// BC5_UNORM (red and green), that of the bumps.
pub(crate) const BC5: u32 = 83;
/// BC1_UNORM, one of the two of the masks.
pub(crate) const BC1: u32 = 71;

/// `t`'s stored bytes in `entry` replaced by `levels` (`read_dds`) as they are, without decoding. Levels
/// the DDS lacks are made from its last one, each from the one before as `replace` makes them, where
/// vicerpf decodes and encodes the format; else the DDS is refused. Its level 0 says how (`black_under_clear`): in the
/// smaller ones the alpha is averaged already. Returns whether a byte changed.
pub fn replace_dds(entry: &mut [u8], t: &Texture, levels: &[Vec<u8>]) -> Result<bool> {
    let (places, pat, elem) = chain(t)?;
    ensure!(!levels.is_empty(), "a DDS of no levels");
    let stored = &mut entry[t.at..t.at + t.data.len()];
    let old = stored.to_vec();
    let mut made: Option<(Image, bool)> = None;
    for (i, p) in places.iter().enumerate() {
        let elems = match levels.get(i) {
            Some(l) => l.clone(),
            None => {
                let mut more = || -> Result<((Image, bool), Vec<u8>)> {
                    let (last, by_alpha) = match made.take() {
                        Some(m) => m,
                        None => {
                            let last = decode(t.format.dxgi, (t.width >> (i - 1)).max(1), (t.height >> (i - 1)).max(1), &levels[i - 1])?;
                            let by_alpha = if i == 1 { black_under_clear(t.format.dxgi, &last) } else { srgb_with_alpha(t.format.dxgi) && black_under_clear(t.format.dxgi, &pixels(t, &levels[0])?) };
                            (last, by_alpha)
                        }
                    };
                    let img = half(&last, by_alpha);
                    let elems = encode(t.format.dxgi, &img)?;
                    Ok(((img, by_alpha), elems))
                };
                let (next, elems) = more().with_context(|| format!("the DDS has {} of the {} levels of {}, and vicerpf cannot make the others in DXGI format {}: give all {}", levels.len(), t.levels, t.name, t.format.dxgi, t.levels))?;
                made = Some(next);
                elems
            }
        };
        retile(&mut stored[p.off as usize..(p.off + p.len) as usize], p, pat, elem, &elems);
    }
    Ok(*stored != old[..])
}

// Levels as a DDS file: a DX10 header with the texture's own DXGI format, then `levels` (all of `t`'s,
// from `levels`, level 0 first).
pub fn dds(t: &Texture, levels: &[Vec<u8>]) -> Vec<u8> {
    dds_slices(t, &[levels.to_vec()])
}

/// `dds` of every slice of an array or of cube maps (`slices`), each with its levels.
pub fn dds_slices(t: &Texture, slices: &[Vec<Vec<u8>>]) -> Vec<u8> {
    let levels = &slices[0];
    let cube = t.kind == 2 && slices.len() % 6 == 0;
    // a volume (one level): its depth slices in turn are the DDS's data, as they are here
    let volume = t.kind == 3;
    let lv0 = &levels[0];
    let mut d = Vec::with_capacity(148 + slices.iter().flatten().map(Vec::len).sum::<usize>());
    let mut put = |v: u32| d.extend_from_slice(&v.to_le_bytes());
    put(0x2053_4444); // "DDS "
    put(124);
    put(0x1 | 0x2 | 0x4 | 0x1000 | 0x20000 | if t.format.block { 0x80000 } else { 0x8 } | if volume { 0x80_0000 } else { 0 }); // CAPS HEIGHT WIDTH PIXELFORMAT MIPMAPCOUNT LINEARSIZE|PITCH DEPTH
    put(t.height);
    put(t.width);
    put(if t.format.block { lv0.len() as u32 } else { lv0.len() as u32 / t.height.max(1) });
    put(if volume { slices.len() as u32 } else { 0 });
    put(levels.len() as u32);
    for _ in 0..11 {
        put(0);
    }
    put(32);
    put(0x4); // DDPF_FOURCC
    put(u32::from_le_bytes(*b"DX10"));
    for _ in 0..5 {
        put(0);
    }
    put(0x1000 | if levels.len() > 1 || slices.len() > 1 { 0x8 } else { 0 } | if levels.len() > 1 { 0x40_0000 } else { 0 }); // TEXTURE, COMPLEX, MIPMAP
    put(if cube { 0x200 | 0xFC00 } else if volume { 0x20_0000 } else { 0 }); // CUBEMAP and its six faces, VOLUME
    for _ in 0..3 {
        put(0);
    }
    put(t.format.dxgi);
    put(if volume { 4 } else { 3 }); // TEXTURE3D, TEXTURE2D
    put(if cube { 4 } else { 0 }); // TEXTURECUBE
    put(if cube { slices.len() / 6 } else if volume { 1 } else { slices.len() } as u32);
    put(0);
    for l in slices.iter().flatten() {
        d.extend_from_slice(l);
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use vicerpf_core::platform::{Tiling, XBOX_SERIES};

    fn gfx10() -> &'static Tiling {
        (XBOX_SERIES.tiling)(5).unwrap()
    }

    /// A dictionary whose name record or texture header runs past the end is an error.
    #[test]
    fn a_dictionary_cut_short_is_an_error() {
        // one 8x8 texture whose header is at `t`, with its name record at `name`; 256 bytes of pixels
        let dictionary = |t: usize, name: u64| {
            let mut d = vec![0u8; 0x300];
            let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
            put(0x20, &0x5000_0048u64.to_le_bytes());
            put(0x28, &1u16.to_le_bytes());
            put(0x30, &0x5000_0040u64.to_le_bytes());
            put(0x38, &1u16.to_le_bytes());
            put(0x40, &(0x5000_0000 + t as u64).to_le_bytes());
            put(t + 8, &64u32.to_le_bytes());
            put(t + 0xC, &4u16.to_le_bytes());
            put(t + 0x18, &0x6000_0000u64.to_le_bytes());
            put(t + 0x30, &name.to_le_bytes());
            put(t + 0x38, &[8, 0, 8, 0, 1, 0, 1, 28]);
            d
        };
        let read = |d: &[u8]| super::dictionary(&XBOX_SERIES, d, 0x100).map(|t| t[0].name.clone()).map_err(|e| format!("{e:#}"));
        assert_eq!(read(&dictionary(0x50, 0)), Ok("0x00000000".into()));
        // the name record in the file's last bytes, with no pixels behind it
        let mut d = dictionary(0x50, 0x5000_00FC);
        d.truncate(0x100);
        d[0x58] = 0;
        assert_eq!(read(&d), Err("texture 0: its name is past the end".into()));
        // the header's last bytes likewise
        let mut d = dictionary(0xC0, 0);
        d.truncate(0x100);
        d[0xC8] = 0;
        assert_eq!(read(&d), Err("short texture header".into()));
    }

    /// Many headers that name the same pixels or the same name are an error, not that many copies.
    #[test]
    fn a_dictionary_cannot_ask_for_far_more_than_it_holds() {
        // `n` entries that all point at the one header at 0x50, with 0x4000 bytes of pixels and `name` bytes of name
        let read = |n: usize, name: usize| {
            let (texs, virt) = (0x100 + name + 16, 0x100 + name + 16 + 8 * n);
            let mut d = vec![0u8; virt + 0x4000];
            let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
            put(0x20, &0x5000_0048u64.to_le_bytes());
            put(0x28, &(n as u16).to_le_bytes());
            put(0x30, &(0x5000_0000 + texs as u64).to_le_bytes());
            put(0x38, &(n as u16).to_le_bytes());
            put(0x58, &0x1000u32.to_le_bytes());
            put(0x5C, &4u16.to_le_bytes());
            put(0x68, &0x6000_0000u64.to_le_bytes());
            put(0x80, &0x5000_00F8u64.to_le_bytes());
            put(0x88, &[64, 0, 64, 0, 1, 0, 1, 28]);
            put(0x100, &vec![b'a'; name]);
            for i in 0..n {
                put(texs + 8 * i, &0x5000_0050u64.to_le_bytes());
            }
            super::dictionary(&XBOX_SERIES, &d, virt).map(|t| t.len()).map_err(|e| format!("{e:#}"))
        };
        assert_eq!(read(4, 1), Ok(4));
        assert_eq!(read(400, 1), Err("the textures' pixels take up more than the file could hold".into()));
        assert_eq!(read(20, 0x40000), Err("the textures' names take up more than the file could hold".into()));
    }

    /// An image put into a texture with a full mip chain reads back as level 0, in a pixel format and
    /// a block one (BC7 is lossy: a flat colour, which it keeps exactly).
    #[test]
    fn replace_reads_back() {
        for (dxgi, elem, block) in [(28u32, 4usize, false), (11, 8, false), (98, 16, true)] {
            let pat = (gfx10().pattern)(elem, block).unwrap();
            // the first full chain the tail rules take
            let (w, h, levels, total) = [(256u32, 128u32), (512, 512), (256, 256), (128, 128), (64, 64)]
                .into_iter()
                .flat_map(|(w, h)| (2..=10).rev().map(move |l| (w, h, l)))
                .find_map(|(w, h, l)| Some((w, h, l, (gfx10().mips)(pat, elem as u64, if block { 4 } else { 1 }, w, h, l)?.1)))
                .unwrap();
            let t = Texture { name: "t".into(), width: w, height: h, depth: 1, kind: 1, levels, format: (XBOX_SERIES.format)(dxgi as u8), tile_mode: 5, platform: &XBOX_SERIES, data: vec![0; total as usize], at: 16 };
            let mut entry = vec![0u8; 16 + total as usize];
            let n = (w * h) as usize;
            let px = if block { [200u8, 40, 90, 255].repeat(n) } else { (0..n * 4).map(|i| (i * 7 % 251) as u8).collect() };
            let img = Image { width: w, height: h, kind: Px::Rgba8, px };
            // DXGI 11 reads back as 16-bit samples
            let img = if dxgi == 11 { Image { kind: Px::Rgba16, px: img.px.iter().flat_map(|&v| (v as u16 * 257).to_le_bytes()).collect(), ..img } } else { img };
            assert!(replace(&mut entry, &t, &img).unwrap());
            let t2 = Texture { data: entry[16..].to_vec(), ..t };
            assert!(pixels(&t2, &level0(&t2).unwrap()).unwrap() == img, "DXGI {dxgi}");
            assert!(!replace(&mut entry, &t2, &img).unwrap(), "the same image again changes nothing");
        }
    }

    /// A square painted into a block-compressed texture changes the blocks it covers and the mip blocks
    /// made from them; every other block of every level keeps its stored bytes. A 16-bit image of the
    /// stored pixels changes nothing.
    #[test]
    fn an_edit_changes_its_blocks_only() {
        let t = texture(71, 64, 64, 7, 9);
        let lv = levels(&t).unwrap();
        let img = pixels(&t, &lv[0]).unwrap();
        let wide = Image { kind: Px::Rgba16, px: img.px.iter().flat_map(|&v| (v as u16 * 257).to_le_bytes()).collect(), ..img.clone() };
        let mut entry = t.data.clone();
        assert!(!replace(&mut entry, &t, &wide).unwrap() && entry == t.data);
        let mut painted = img.clone();
        for y in 8..16 {
            for x in 8..16 {
                painted.px[(y * 64 + x) * 4..][..4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        assert!(replace(&mut entry, &t, &painted).unwrap());
        let got = levels(&Texture { data: entry, ..texture(71, 64, 64, 7, 9) }).unwrap();
        let changed: Vec<Vec<usize>> = lv.iter().zip(&got).map(|(a, b)| (0..a.len() / 8).filter(|&k| a[k * 8..k * 8 + 8] != b[k * 8..k * 8 + 8]).collect()).collect();
        // level 0: blocks 2 and 3 of rows 2 and 3 (16 a row); level 1 (8 a row): block 1 of row 1; then the first
        assert_eq!(changed, [vec![34, 35, 50, 51], vec![9], vec![0], vec![0], vec![0], vec![0], vec![0]]);
        assert!(pixels(&t, &got[0]).unwrap().px.chunks_exact(4).enumerate().filter(|(i, _)| (8..16).contains(&(i % 64)) && (8..16).contains(&(i / 64))).all(|(_, p)| p == [255, 0, 0, 255]));
    }

    /// A BC1 texture's see-through pixels stay see-through, on every level made from the image, and the solid
    /// ones beside them keep their colour.
    #[test]
    fn bc1_keeps_what_is_see_through() {
        let t = texture(71, 64, 64, 7, 9);
        // red over blue, with a hole: 24 pixels from the middle and further is see-through (green under it)
        let px = |i: usize| {
            let (x, y) = ((i % 64) as i32 - 32, (i / 64) as i32 - 32);
            if x * x + y * y > 24 * 24 { [0, 255, 0, 0] } else if y < 0 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }
        };
        let img = Image { width: 64, height: 64, kind: Px::Rgba8, px: (0..64 * 64).flat_map(px).collect() };
        let mut entry = t.data.clone();
        assert!(replace(&mut entry, &t, &img).unwrap());
        let got = levels(&Texture { data: entry, ..texture(71, 64, 64, 7, 9) }).unwrap();
        let mut want = img.clone();
        for (i, lv) in got.iter().enumerate() {
            if i > 0 {
                want = half(&want, false);
            }
            let g = decode(71, want.width, want.height, lv).unwrap();
            let clear = |m: &Image| m.px.chunks_exact(4).map(|p| p[3] < 128).collect::<Vec<_>>();
            assert_eq!(clear(&g), clear(&want), "level {i}");
        }
        let g = decode(71, 64, 64, &got[0]).unwrap();
        assert!(g.px.chunks_exact(4).zip(img.px.chunks_exact(4)).all(|(g, w)| w[3] == 0 || g == w));
        // one block of `n` white and `n` black pixels, the rest see-through: both stay as they are
        for n in 1..8 {
            let px = |i| if i < n { [255; 4] } else if i < 2 * n { [0, 0, 0, 255] } else { [90, 200, 30, 0] };
            let img = Image { width: 4, height: 4, kind: Px::Rgba8, px: (0..16).flat_map(px).collect() };
            let g = decode(71, 4, 4, &encode(71, &img).unwrap()).unwrap();
            assert!(g.px.chunks_exact(4).zip(img.px.chunks_exact(4)).all(|(g, w)| if w[3] == 0 { g[3] == 0 } else { g == w }), "{n}: {:?}", g.px);
        }
    }

    /// A 64 x 64 cutout: one pixel in 16 is `clear`, the others are solid, all of one green and blue. The red
    /// goes from 0 to 255 between a pixel of level 1 made with a clear one and the next, so level 2 shows the weights too.
    fn cutout(clear: [u8; 4]) -> Image {
        let px = |i: usize| if i % 4 == 0 && i / 64 % 4 == 0 { clear } else { [if i % 4 < 2 { 0 } else { 255 }, 200, 40, 255] };
        Image { width: 64, height: 64, kind: Px::Rgba8, px: (0..64 * 64).flat_map(px).collect() }
    }

    /// The levels a 64 x 64 texture of format `dxgi` has once `replace` put `img` in, and those it should have: each
    /// halved from the one before, with its colour weighted by alpha or not.
    fn made(dxgi: u8, img: &Image, by_alpha: bool) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let t = texture(dxgi, 64, 64, 7, 9);
        let mut entry = t.data.clone();
        assert!(replace(&mut entry, &t, img).unwrap());
        let mut level = img.clone();
        let want = (0..7).map(|i| {
            if i > 0 {
                level = half(&level, by_alpha);
            }
            encode(dxgi as u32, &level).unwrap()
        });
        let want = want.collect();
        (levels(&Texture { data: entry, ..texture(dxgi, 64, 64, 7, 9) }).unwrap(), want)
    }

    /// Clear black pixels beside green ones leave the green as it was, the alpha is the plain average, and four clear
    /// pixels keep the plain average of their colour. Without the weights the black counts.
    #[test]
    fn halving_by_alpha_keeps_the_colour_beside_clear_black() {
        let (green, black) = ([30, 200, 40, 255], [0; 4]);
        let row = |a: [[u8; 4]; 6]| a.concat();
        let px = [row([green, black, black, black, [8, 4, 0, 0], black]), row([green, black, black, green, black, [8, 4, 0, 0]])].concat();
        let img = Image { width: 6, height: 2, kind: Px::Rgba8, px };
        assert_eq!(half(&img, true).px, [[30, 200, 40, 128], [30, 200, 40, 64], [4, 2, 0, 0]].concat());
        assert_eq!(half(&img, false).px, [[15, 100, 20, 128], [8, 50, 10, 64], [4, 2, 0, 0]].concat());
        // rounded to the nearest: (10 * 255 + 21 * 100) / 355 = 13.1, (0 + 5 * 100) / 355 = 1.4, (3 * 255 + 0) / 355 = 2.2
        let two = Image { width: 2, height: 1, kind: Px::Rgba8, px: vec![10, 0, 3, 255, 21, 5, 0, 100] };
        assert_eq!(half(&two, true).px, [13, 1, 2, 178]);
        // the largest 16-bit samples
        let wide = |v: &[u16]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>();
        let img = Image { width: 2, height: 1, kind: Px::Rgba16, px: wide(&[65535, 65535, 300, 65535, 65535, 0, 0, 0]) };
        assert_eq!(half(&img, true).px, wide(&[65535, 65535, 300, 32768]));
    }

    /// A cutout with black under its clear pixels keeps its colour on every level, in each sRGB format with an alpha.
    #[test]
    fn a_cutout_over_black_keeps_its_colour() {
        let img = cutout([0; 4]);
        for dxgi in [29, 75, 78, 91, 99] {
            let (got, want) = made(dxgi, &img, true);
            assert!(got == want, "DXGI {dxgi}");
            assert!(got != made(dxgi, &img, false).1, "DXGI {dxgi}: the weights make a difference");
        }
        for (i, l) in made(29, &img, true).0.iter().enumerate().skip(1) {
            assert!(l.chunks_exact(4).all(|p| p[1..3] == [200, 40]), "level {i}");
        }
    }

    /// The mips that stay plain averages: of a format that holds data (a normal map, a packed map) with the very pixels
    /// that count as a cutout in sRGB, of BC1 sRGB with clear black pixels, of an sRGB picture with a mask in its alpha
    /// and no clear pixels, and of one with leaf colour or white under the clear ones.
    #[test]
    fn other_mips_stay_plain_averages() {
        let mut mask = cutout([0; 4]);
        for (i, p) in mask.px.chunks_exact_mut(4).enumerate() {
            p[3] = 16 + (i * 7 % 240) as u8;
        }
        let cases = [
            ("data", vec![28, 74, 77, 87, 98], cutout([0; 4])),
            ("BC1 sRGB", vec![72], cutout([0; 4])),
            ("a mask in the alpha", vec![29, 78, 99], mask),
            ("leaf colour under the clear pixels", vec![29, 78, 99], cutout([30, 180, 40, 0])),
            ("white under the clear pixels", vec![29, 78, 99], cutout([255, 255, 255, 0])),
        ];
        for (what, formats, img) in cases {
            for dxgi in formats {
                let (got, want) = made(dxgi, &img, false);
                assert!(got == want, "{what}, DXGI {dxgi}");
                // the weights would show
                assert!(half(&img, true).px != half(&img, false).px, "{what}");
            }
        }
    }

    /// An opaque picture gives the same bytes with the weights as without.
    #[test]
    fn an_opaque_picture_halves_the_same_by_alpha() {
        let mut img = Image { width: 64, height: 64, kind: Px::Rgba8, px: texture(28, 64, 64, 1, 5).data[..64 * 64 * 4].to_vec() };
        img.px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        assert!(half(&img, true) == half(&img, false));
        for dxgi in [29, 72, 78, 99] {
            let (got, want) = made(dxgi, &img, false);
            assert!(got == want, "DXGI {dxgi}");
        }
    }

    /// Where the lines of `black_under_clear` are: 1 pixel in 1,000 clear, 99 in 100 of them near black, a clear pixel's
    /// alpha under 16 and a near black one's colours under 10; of 16-bit samples the top bytes.
    #[test]
    fn what_counts_as_black_under_clear() {
        let of = |parts: &[(usize, [u8; 4])]| {
            let px: Vec<u8> = parts.iter().flat_map(|&(n, p)| p.repeat(n)).collect();
            Image { width: px.len() as u32 / 4, height: 1, kind: Px::Rgba8, px }
        };
        let solid = [90, 200, 30, 255];
        let cases = [
            (of(&[(1, [0; 4]), (999, solid)]), true),
            (of(&[(1, [0; 4]), (1000, solid)]), false),
            (of(&[(1000, solid)]), false),
            (of(&[(99, [0; 4]), (1, [90, 200, 30, 0]), (900, solid)]), true),
            (of(&[(98, [0; 4]), (1, [90, 200, 30, 0]), (900, solid)]), false),
            (of(&[(10, [9, 9, 9, 15]), (90, solid)]), true),
            (of(&[(10, [0, 0, 0, 16]), (90, solid)]), false),
            (of(&[(10, [10, 0, 0, 0]), (90, solid)]), false),
            (of(&[(10, [0, 10, 0, 0]), (90, solid)]), false),
            (of(&[(10, [0, 0, 10, 0]), (90, solid)]), false),
        ];
        for (i, (img, want)) in cases.into_iter().enumerate() {
            let wide = Image { kind: Px::Rgba16, px: img.px.iter().flat_map(|&v| [255, v]).collect(), ..img.clone() };
            for dxgi in [29, 75, 78, 91, 99] {
                assert_eq!((black_under_clear(dxgi, &img), black_under_clear(dxgi, &wide)), (want, want), "case {i}, DXGI {dxgi}");
            }
            assert!([11, 28, 71, 72, 74, 77, 87, 93, 98].iter().all(|&dxgi| !black_under_clear(dxgi, &img)), "case {i}");
        }
    }

    /// The levels a DDS lacks are made by alpha when its level 0 is a cutout over black, also from a later level whose
    /// alpha is averaged already and has no clear pixel left; a DDS of data keeps the plain average.
    #[test]
    fn a_dds_goes_by_its_level_0() {
        let img = cutout([0; 4]);
        let next = half(&img, false);
        assert!(next.px.chunks_exact(4).all(|p| p[3] > 16));
        for (dxgi, by_alpha) in [(29, true), (28, false)] {
            for given in [vec![img.clone()], vec![img.clone(), next.clone()]] {
                let t = texture(dxgi, 64, 64, 7, 3);
                let lv: Vec<Vec<u8>> = given.iter().map(|g| g.px.clone()).collect();
                let mut entry = t.data.clone();
                replace_dds(&mut entry, &t, &read_dds(&t, &dds(&t, &lv)).unwrap()).unwrap();
                let got = levels(&Texture { data: entry, ..texture(dxgi, 64, 64, 7, 3) }).unwrap();
                assert!(got[..lv.len()] == lv);
                let mut last = given.last().unwrap().clone();
                for (i, l) in got.iter().enumerate().skip(lv.len()) {
                    assert!(half(&last, true).px != half(&last, false).px || i > lv.len(), "the weights would show");
                    last = half(&last, by_alpha);
                    assert!(*l == last.px, "DXGI {dxgi}, {} levels given, level {i}", lv.len());
                }
            }
        }
    }

    /// An HDR texture's preview: 1.0 is x / (1 + x) = 0.5, then to the power 1/2.2 (186 of 255); a stop
    /// either way doubles or halves it first; a value past 1 still shows (4.0 at 0 stops, 230).
    #[test]
    fn an_hdr_preview_takes_an_exposure() {
        let one = half::f16::from_f32(1.0).to_le_bytes();
        let four = half::f16::from_f32(4.0).to_le_bytes();
        let mut lv0 = Vec::new();
        for i in 0..16 {
            let v = if i == 0 { four } else { one };
            lv0.extend([v, v, v, one].concat());
        }
        let t = Texture { data: Vec::new(), ..texture(10, 4, 4, 1, 0) };
        let at = |ev: f32| read_png(&hdr_png(&t, &lv0, ev).unwrap()).unwrap().px;
        assert_eq!((at(-1.0)[4], at(0.0)[4], at(1.0)[4], at(0.0)[0]), (155, 186, 212, 230));
        assert!(hdr_png(&texture(71, 4, 4, 1, 0), &[0; 8], 0.0).is_err());
    }

    /// An array's slices are its stored bytes in turn, each a whole chain, and its DDS holds them all; cube maps
    /// say so in the DDS (the cube flag, and the array size in cubes); a volume is not read.
    #[test]
    fn arrays_and_cube_maps_read_slice_by_slice() {
        let (a, b) = (texture(71, 64, 64, 7, 1), texture(71, 64, 64, 7, 2));
        let mut t = Texture { depth: 2, kind: 1, data: [a.data.clone(), b.data.clone()].concat(), ..texture(71, 64, 64, 7, 1) };
        let s = slices(&t).unwrap();
        assert!(s.len() == 2 && s[0] == levels(&a).unwrap() && s[1] == levels(&b).unwrap());
        let u = |d: &[u8], o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
        let d = dds_slices(&t, &s);
        assert_eq!((u(&d, 136), u(&d, 140), d.len()), (0, 2, 148 + 2 * s[0].iter().map(Vec::len).sum::<usize>()));
        t.depth = 6;
        t.kind = 2;
        t.data = [&a.data[..]; 6].concat();
        let d = dds_slices(&t, &slices(&t).unwrap());
        assert_eq!((u(&d, 112) & 0xFE00, u(&d, 136), u(&d, 140)), (0xFE00, 4, 1));
        t.kind = 3;
        assert!(slices(&t).unwrap_err().downcast_ref::<crate::convert::NotRead>().is_some());
    }

    /// A texture of `w` x `h` and `levels` levels in tile mode 5, its stored bytes numbers from `seed`.
    fn texture(dxgi: u8, w: u32, h: u32, levels: u32, seed: u64) -> Texture {
        let format = (XBOX_SERIES.format)(dxgi);
        let (elem, block) = (format.bytes.unwrap(), format.block);
        let total = (gfx10().mips)((gfx10().pattern)(elem, block).unwrap(), elem as u64, if block { 4 } else { 1 }, w, h, levels).unwrap().1;
        let mut x = seed;
        let data = (0..total)
            .map(|_| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (x >> 56) as u8
            })
            .collect();
        Texture { name: "t".into(), width: w, height: h, depth: 1, kind: 1, levels, format, tile_mode: 5, platform: &XBOX_SERIES, data, at: 0 }
    }

    /// `encode_stored` from a texture's header and stored bytes writes what `replace` writes into the texture itself,
    /// starts from zeros without the stored bytes, and refuses stored bytes of another length and cube maps.
    #[test]
    fn a_texture_is_encoded_from_its_header() {
        let t = texture(71, 64, 32, 4, 7);
        let mut header = vec![0u8; 0x48];
        header[8..12].copy_from_slice(&(t.data.len() as u32 / 0x10).to_le_bytes());
        header[0xC..0xE].copy_from_slice(&0x10u16.to_le_bytes());
        header[0x38..0x3A].copy_from_slice(&64u16.to_le_bytes());
        header[0x3A..0x3C].copy_from_slice(&32u16.to_le_bytes());
        (header[0x3E], header[0x3F], header[0x40], header[0x42]) = (1, 71, 5, 4);
        let img = Image { width: 64, height: 32, kind: Px::Rgba8, px: (0..64 * 32 * 4).map(|i| (i * 7 % 251) as u8).collect() };
        let mut want = t.data.clone();
        replace(&mut want, &t, &img).unwrap();
        assert_eq!(encode_stored(&header, Some(&t.data), &img).unwrap(), want);
        let fresh = encode_stored(&header, None, &img).unwrap();
        assert_eq!(fresh.len(), t.data.len());
        // level 0 decodes the same either way: the image's pixels
        let lv0 = |data: Vec<u8>| pixels(&t, &levels(&Texture { data, ..texture(71, 64, 32, 4, 7) }).unwrap()[0]).unwrap().px;
        assert_eq!(lv0(fresh), lv0(want));
        assert!(encode_stored(&header, Some(&t.data[1..]), &img).is_err());
        header[0x3E] = 2;
        assert!(encode_stored(&header, Some(&t.data), &img).is_err());
    }

    /// A DDS written by `dds` in another header form: the legacy header with FourCC `cc`, no DX10 header.
    fn fourcc(dds: &[u8], cc: [u8; 4]) -> Vec<u8> {
        let mut d = dds[..128].to_vec();
        d[84..88].copy_from_slice(&cc);
        d.extend_from_slice(&dds[148..]);
        d
    }

    /// Every level of a texture goes out as DDS and comes back as it is, in the DX10 header form and in
    /// the FourCC forms of the same formats: into another texture's bytes it puts its own levels; into its
    /// own it changes nothing.
    #[test]
    fn a_dds_comes_back_in_each_header_form() {
        let forms: [(u8, Option<[u8; 4]>); 10] = [
            (71, None),
            (71, Some(*b"DXT1")),
            (72, Some(*b"DXT1")),
            (77, Some(*b"DXT5")),
            (83, Some(*b"ATI2")),
            (95, None),
            (10, None),
            (10, Some(113u32.to_le_bytes())),
            (41, Some(114u32.to_le_bytes())),
            (61, None),
        ];
        for (dxgi, cc) in forms {
            let (a, b) = (texture(dxgi, 256, 128, 8, 1), texture(dxgi, 256, 128, 8, 2));
            let mut d = dds(&a, &levels(&a).unwrap());
            if let Some(cc) = cc {
                d = fourcc(&d, cc);
            }
            let got = read_dds(&b, &d).unwrap();
            let mut entry = b.data.clone();
            assert!(replace_dds(&mut entry, &b, &got).unwrap());
            assert!(levels(&Texture { data: entry, ..texture(dxgi, 256, 128, 8, 2) }).unwrap() == levels(&a).unwrap(), "DXGI {dxgi}, {cc:?}");
            let mut own = a.data.clone();
            assert!(!replace_dds(&mut own, &a, &read_dds(&a, &d).unwrap()).unwrap() && own == a.data);
        }
    }

    /// A DDS of fewer levels: the others are made from its last one, each from the one before, where the
    /// format decodes and encodes (here RGBA8, exact); else, and for another size or format, it is refused
    /// with what the texture is.
    #[test]
    fn a_dds_without_the_small_levels_gets_them_made() {
        let t = texture(28, 64, 64, 7, 3);
        let all = levels(&t).unwrap();
        let d = dds(&t, &all[..2]);
        let mut entry = vec![0; t.data.len()];
        replace_dds(&mut entry, &t, &read_dds(&t, &d).unwrap()).unwrap();
        let got = levels(&Texture { data: entry, ..texture(28, 64, 64, 7, 3) }).unwrap();
        let mut img = Image { width: 32, height: 32, kind: Px::Rgba8, px: all[1].clone() };
        assert!(got[..2] == all[..2]);
        for l in &got[2..] {
            img = half(&img, false);
            assert!(*l == img.px);
        }
        let bc6 = texture(95, 64, 64, 7, 4);
        let one = dds(&bc6, &levels(&bc6).unwrap()[..1]);
        // BC6H decodes now (bcpack-rs 95da8ca), so its other levels are made as for the other block formats
        let mut made = bc6.data.clone();
        replace_dds(&mut made, &bc6, &read_dds(&bc6, &one).unwrap()).unwrap();
        assert_eq!(levels(&Texture { data: made, ..texture(95, 64, 64, 7, 4) }).unwrap().len(), 7);
        let err = format!("{:#}", read_dds(&texture(28, 32, 64, 7, 5), &d).unwrap_err());
        assert!(err.contains("the DDS is 64x64 in DXGI format 28 (R8G8B8A8_UNORM); texture t is 32x64 in DXGI format 28 (R8G8B8A8_UNORM) with 7 levels: save it in that size and format, or give a PNG"), "{err}");
        let err = format!("{:#}", read_dds(&texture(71, 64, 64, 7, 5), &d).unwrap_err());
        assert!(err.contains("DXGI format 28 (R8G8B8A8_UNORM); texture t is 64x64 in DXGI format 71 (BC1_UNORM)"), "{err}");
        // a FourCC form with a DX10 header after it anyway, and the mask form, are refused with what to do
        let t = texture(77, 64, 64, 7, 5);
        let both = [&dds(&t, &levels(&t).unwrap())[..84], b"DXT5", &dds(&t, &levels(&t).unwrap())[88..]].concat();
        assert!(format!("{:#}", read_dds(&t, &both).unwrap_err()).contains("the FourCC DXT5 and a DX10 header after it"));
        let mut masks = both.clone();
        masks[80] = 0x41;
        assert!(format!("{:#}", read_dds(&t, &masks).unwrap_err()).contains("given by masks: save it with a DX10 header (BC3_UNORM), or give a PNG"));
    }

    /// The pixel formats: each goes to PNG in the form that keeps every bit, and comes back from it as the
    /// same bytes. The floats DXGI 10 and 41 have no PNG form (they go as DDS).
    #[test]
    fn pixel_formats_come_back_from_their_png() {
        use png::{BitDepth::*, ColorType::*};
        for (dxgi, color, depth) in [(29u8, Rgba, Eight), (61, Grayscale, Eight), (65, Grayscale, Eight), (49, Rgb, Eight), (24, Rgba, Sixteen), (34, Rgb, Sixteen), (56, Grayscale, Sixteen), (87, Rgba, Eight)] {
            let t = texture(dxgi, 64, 32, 1, dxgi as u64);
            let lv0 = level0(&t).unwrap();
            let file = png(&t, &lv0).unwrap();
            let r = png::Decoder::new(std::io::Cursor::new(&file)).read_info().unwrap();
            assert_eq!((r.info().color_type, r.info().bit_depth), (color, depth), "DXGI {dxgi}");
            let img = read_png(&file).unwrap();
            assert!(img == pixels(&t, &lv0).unwrap() && encode(dxgi as u32, &img).unwrap() == lv0, "DXGI {dxgi}");
            let other = texture(dxgi, 64, 32, 1, 0);
            let mut entry = other.data.clone();
            assert!(replace(&mut entry, &other, &img).unwrap());
            assert!(level0(&Texture { data: entry, ..other }).unwrap() == lv0, "DXGI {dxgi}");
        }
        for dxgi in [10u8, 41] {
            assert!(format!("{:#}", png(&texture(dxgi, 64, 32, 1, 0), &[]).unwrap_err()).contains("has no PNG form (written as DDS)"));
        }
    }

    /// In a tile mode's tail, the levels of 1-, 2- and 4-byte pixels lie inside the tile and apart: each
    /// stored element belongs to one level at most, and every level is whole.
    #[test]
    fn tail_levels_of_pixels_lie_apart() {
        for elem in [1usize, 2, 4] {
            let pat = (gfx10().pattern)(elem, false).unwrap();
            let (places, total) = (gfx10().mips)(pat, elem as u64, 1, 256, 256, 9).expect("a mip chain");
            let mut owner = vec![None; total as usize / elem];
            for (l, p) in places.iter().enumerate() {
                let order = bcpack::ttpf::untile_order(p.len as usize / elem, p.pw as usize, p.ph as usize, pat);
                let mut n = 0;
                for (i, d) in order.iter().enumerate() {
                    let Some(d) = *d else { continue };
                    let (x, y) = ((d % p.pw as usize) as u32, (d / p.pw as usize) as u32);
                    if (p.ox..p.ox + p.w).contains(&x) && (p.oy..p.oy + p.h).contains(&y) {
                        let at = p.off as usize / elem + i;
                        assert_eq!(owner[at], None, "{elem}-byte pixels: level {l} on level {:?}", owner[at]);
                        owner[at] = Some(l);
                        n += 1;
                    }
                }
                assert_eq!(n, (p.w * p.h) as usize, "{elem}-byte pixels: level {l}");
            }
        }
    }

    /// A 128x64 BC1 texture (32x16 blocks: one 4 KiB tile) detiles to the blocks the tile mapping put in.
    /// BC6H is encoded from an image's samples as values 0 to 1, and decodes back near them.
    #[test]
    fn bc6h_is_encoded() {
        // one colour a 4 x 4 block (and a padded last row of blocks), which BC6H keeps closely
        let img = Image { width: 8, height: 6, kind: Px::Rgba8, px: (0..48).flat_map(|i| if i % 8 < 4 { [128, 40, 255, 255] } else { [10, 200, 60, 255] }).collect() };
        for dxgi in [95, 96] {
            let blocks = encode(dxgi, &img).unwrap();
            assert_eq!(blocks.len(), 2 * 2 * 16, "8 x 8 padded: four 16-byte blocks");
            let mut out = vec![half::f16::ZERO; 8 * 8 * 4];
            block_compression::decode::decompress_blocks_as_rgba16f(block_compression::CompressionVariant::BC6H(block_compression::BC6HSettings::basic()), 8, 8, &blocks, &mut out);
            for y in 0..6 {
                for x in 0..8 {
                    let want = &img.px[(y * 8 + x) * 4..][..3];
                    // the crate's BC6H decoder writes 3 values a pixel inside its 4-value rows (decode/block.rs, `j * 3`)
                    let got = &out[y * 32 + x / 4 * 16 + x % 4 * 3..][..3];
                    for (w, g) in want.iter().zip(got) {
                        assert!((*w as f32 / 255.0 - g.to_f32()).abs() < 0.02, "{dxgi}: {want:?} came back as {got:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn detiling_inverts_the_tile_pattern() {
        let pat = (gfx10().pattern)(8, true).unwrap();
        let (levels, total) = (gfx10().mips)(pat, 8, 4, 128, 64, 1).unwrap();
        assert_eq!(total, 4096);
        let p = &levels[0];
        let n = (total / 8) as usize;
        let order = bcpack::ttpf::untile_order(n, p.pw as usize, p.ph as usize, pat);
        let mut tiled = vec![0u8; total as usize];
        for (i, d) in order.iter().enumerate() {
            let d = d.unwrap();
            tiled[i * 8..i * 8 + 8].copy_from_slice(&(d as u64).to_le_bytes());
        }
        let lin = detile(&tiled, p, pat, 8);
        for (k, b) in lin.chunks_exact(8).enumerate() {
            assert_eq!(u64::from_le_bytes(b.try_into().unwrap()), k as u64);
        }
    }

    /// A dictionary of a 32x32 R16G16B16A16_SNORM texture (DXGI 13, which vicerpf does not decode; 8 bytes
    /// an element at +0x0C) and a 32x32 R8G8B8A8 one: both read with the stored sizes, and the second decodes.
    #[test]
    fn a_format_vicerpf_does_not_decode_keeps_its_own_size() {
        const VIRT: usize = 0x200;
        let mut d = vec![0u8; VIRT + 0x3000];
        let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        let (v, p) = (|o: u64| (0x5000_0000 + o).to_le_bytes(), |o: u64| (0x6000_0000 + o).to_le_bytes());
        put(0x20, &v(0x40)); // hashes, count, texture pointers, count
        put(0x28, &2u16.to_le_bytes());
        put(0x30, &v(0x50));
        put(0x38, &2u16.to_le_bytes());
        put(0x50, &v(0x60));
        put(0x58, &v(0x100));
        for (t, side, unit, dxgi, at) in [(0x60, 32u16, 8u16, 13u8, 0u64), (0x100, 32, 4, 28, 0x2000)] {
            put(t + 8, &(side as u32 * side as u32).to_le_bytes());
            put(t + 0xC, &unit.to_le_bytes());
            put(t + 0x18, &p(at));
            put(t + 0x38, &[side.to_le_bytes(), side.to_le_bytes(), 1u16.to_le_bytes()].concat());
            put(t + 0x3F, &[dxgi, 5, 0, 1]);
        }
        let ts = dictionary(&XBOX_SERIES, &d, VIRT).unwrap();
        assert_eq!(ts.iter().map(|t| (t.data.len(), t.at)).collect::<Vec<_>>(), [(8192, VIRT), (4096, VIRT + 0x2000)]);
        assert!(level0(&ts[0]).is_err() && level0(&ts[1]).unwrap().len() == 4096);
    }

    /// How the arrays and volumes of the dictionaries hold their slices: stored bytes over one slice's chain.
    #[test]
    #[ignore]
    fn slices_of_dictionary_arrays() {
        let mut seen = std::collections::BTreeMap::<String, usize>::new();
        crate::tests::virtual_blocks(&[5], |_, _, d, virt| {
            let v = |o: usize| u64_(d, o).ok().filter(|p| (0x5000_0000..0x5000_0000 + virt as u64).contains(p)).map(|p| (p - 0x5000_0000) as usize);
            let Ok(ts) = dictionary(&XBOX_SERIES, d, virt) else { return };
            for (i, tex) in ts.iter().enumerate().filter(|(_, t)| t.depth > 1) {
                let t = v(v(0x30).unwrap() + 8 * i).unwrap();
                let one = tex;
                let total = (|| {
                    let tiling = (one.platform.tiling)(one.tile_mode)?;
                    let elem = one.format.bytes?;
                    let pat = (tiling.pattern)(elem, one.format.block)?;
                    Some((tiling.mips)(pat, elem as u64, if one.format.block { 4 } else { 1 }, one.width, one.height, one.levels)?.1)
                })();
                let ratio = total.map(|t| format!("{:.3}", tex.data.len() as f64 / t as f64)).unwrap_or("-".into());
                let key = format!("depth {} ratio {ratio} dxgi {} mode {} hdr3c..48 {:02x?}", tex.depth, tex.format.dxgi, tex.tile_mode, &d[t + 0x3C..t + 0x48]);
                *seen.entry(key).or_default() += 1;
            }
        });
        for (k, n) in &seen {
            println!("{n:4} {k}");
        }
    }

    /// The order of an array's slices in a dictionary: slice 1's level 0 read slice-major (each slice's whole
    /// chain in turn) and level-major (each level holding every slice), the smoother of the two counted (only
    /// arrays of more than one level outside the tail tell them apart). Then every array, cube map and volume
    /// of the dictionaries through `slices`.
    #[test]
    #[ignore]
    fn slice_order_of_dictionary_arrays() {
        let mut want = std::collections::HashSet::new();
        crate::tests::virtual_blocks(&[5], |name, _, d, virt| {
            if dictionary(&XBOX_SERIES, d, virt).is_ok_and(|ts| ts.iter().any(|t| t.depth > 1)) {
                want.insert(name.to_string());
            }
        });
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (mut slice_major, mut level_major) = (0, 0);
        let mut read = std::collections::BTreeMap::<(u8, bool), usize>::new();
        let rough = |img: &Image| {
            let (ch, size) = img.kind.shape();
            let row = img.width as usize * ch * size;
            img.px.chunks(row).zip(img.px.chunks(row).skip(1)).map(|(a, b)| a.iter().zip(b).map(|(x, y)| (*x as i32 - *y as i32).unsigned_abs() as u64).sum::<u64>()).sum::<u64>()
        };
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| want.contains(&format!("{}/{}", a.label, ctx.name(e)))) {
                let d = a.read(&ctx.exe, e).unwrap();
                for t in dictionary(&XBOX_SERIES, &d, e.virt as usize).unwrap().into_iter().filter(|t| t.depth > 1) {
                    *read.entry((t.kind, slices(&t).is_ok())).or_default() += 1;
                    let n = t.depth as usize;
                    if t.kind == 3 || t.levels < 2 || t.data.len() % n != 0 {
                        continue;
                    }
                    let one = |data: Vec<u8>| Texture { data, name: String::new(), depth: 1, ..t };
                    let Ok((places, _, _)) = chain(&one(t.data[..t.data.len() / n].to_vec())) else { continue };
                    let total = t.data.len() / n;
                    let sm = t.data[total..2 * total].to_vec();
                    let mut lm = vec![0u8; total];
                    for p in &places {
                        let at = (p.off as usize) * n + p.len as usize;
                        lm[p.off as usize..(p.off + p.len) as usize].copy_from_slice(&t.data[at..at + p.len as usize]);
                    }
                    let score = |data: Vec<u8>| {
                        let x = one(data);
                        level0(&x).and_then(|l| pixels(&x, &l)).map(|i| rough(&i)).ok()
                    };
                    match (score(sm), score(lm)) {
                        (Some(a), Some(b)) if a < b => slice_major += 1,
                        (Some(a), Some(b)) if b < a => level_major += 1,
                        _ => {}
                    }
                }
            }
        }
        println!("slice 1 smoother read slice-major: {slice_major}, level-major: {level_major}");
        println!("(kind, read): {read:?}");
        assert!(slice_major > 0 && level_major == 0);
        // every array and cube map reads; of the volumes, the 112 of one level and 8-byte pixels
        assert!(!read.contains_key(&(1, false)) && !read.contains_key(&(2, false)) && read.get(&(3, true)) == Some(&112) && read.get(&(3, false)) == Some(&8));
    }

    /// How a volume's 4 KiB tiles hold its elements: of every way to give the tile's address bits to x, y
    /// and z (as many to each as a cube of tile takes), the one whose volumes are smoothest in all three
    /// directions, the tiles in x, then y, then z. The DXGI 10 volumes (one level each; VOLUME_DXGI= takes
    /// others, which did not agree on one); their half floats compared as values.
    #[test]
    #[ignore]
    fn volume_tile_pattern() {
        let mut want = std::collections::HashSet::new();
        crate::tests::virtual_blocks(&[5], |name, _, d, virt| {
            if dictionary(&XBOX_SERIES, d, virt).is_ok_and(|ts| ts.iter().any(|t| t.kind == 3)) {
                want.insert(name.to_string());
            }
        });
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let mut wins = std::collections::BTreeMap::<(usize, String), usize>::new();
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| want.contains(&format!("{}/{}", a.label, ctx.name(e)))) {
                let d = a.read(&ctx.exe, e).unwrap();
                let only = Some(std::env::var("VOLUME_DXGI").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or(10));
                for t in dictionary(&XBOX_SERIES, &d, e.virt as usize).unwrap().into_iter().filter(|t| t.kind == 3 && t.levels == 1 && !t.format.block && only.is_none_or(|o| o == t.format.dxgi)) {
                    let Some(elem) = t.format.bytes else { continue };
                    let bits = 12 - elem.trailing_zeros() as usize;
                    let (w, h, dp) = (t.width as usize, t.height as usize, t.depth as usize);
                    let mut best: Option<(f64, String)> = None;
                    for m in 0..3usize.pow(bits as u32) {
                        let pat: String = (0..bits).map(|i| ['x', 'y', 'z'][m / 3usize.pow(i as u32) % 3]).collect();
                        let n = |c: char| pat.chars().filter(|&x| x == c).count();
                        if n('x') < n('y') || n('y') < n('z') || n('x') > n('z') + 1 {
                            continue;
                        }
                        let (tx, ty, tz) = (1 << n('x'), 1 << n('y'), 1 << n('z'));
                        let (nx, ny, nz) = (w.div_ceil(tx), h.div_ceil(ty), dp.div_ceil(tz));
                        if nx * ny * nz * 4096 != t.data.len() {
                            continue;
                        }
                        // element (x, y, z) -> its place in the stored bytes
                        let at = |x: usize, y: usize, z: usize| {
                            let tile = ((z / tz) * ny + y / ty) * nx + x / tx;
                            let (mut lx, mut ly, mut lz, mut o) = (x % tx, y % ty, z % tz, 0);
                            for (i, c) in pat.chars().enumerate() {
                                let v = match c { 'x' => &mut lx, 'y' => &mut ly, _ => &mut lz };
                                o |= (*v & 1) << i;
                                *v >>= 1;
                            }
                            tile * 4096 + o * elem
                        };
                        let mut sum = 0f64;
                        for z in 0..dp {
                            for y in 0..h {
                                for x in 0..w {
                                    let a0 = at(x, y, z);
                                    for (dx, dy, dz) in [(1, 0, 0), (0, 1, 0), (0, 0, 1)] {
                                        if x + dx < w && y + dy < h && z + dz < dp {
                                            let b0 = at(x + dx, y + dy, z + dz);
                                            sum += if t.format.dxgi == 10 {
                                                // half floats: the values, not their bytes, whose low halves jump
                                                let f = |o: usize| half::f16::from_le_bytes([t.data[o], t.data[o + 1]]).to_f64();
                                                (0..4).map(|k| (f(a0 + 2 * k) - f(b0 + 2 * k)).abs()).filter(|v| v.is_finite()).sum::<f64>()
                                            } else {
                                                (0..elem).map(|k| (t.data[a0 + k] as f64 - t.data[b0 + k] as f64).abs()).sum::<f64>()
                                            };
                                        }
                                    }
                                }
                            }
                        }
                        if best.as_ref().is_none_or(|b| sum < b.0) {
                            best = Some((sum, pat));
                        }
                    }
                    if let Some((_, pat)) = best {
                        *wins.entry((elem, pat)).or_default() += 1;
                    } else {
                        println!("{}: {}x{}x{} DXGI {}: no pattern fits {} bytes", t.name, w, h, dp, t.format.dxgi, t.data.len());
                    }
                }
            }
        }
        for ((e, p), n) in &wins {
            println!("{e} bytes: {p} the smoothest for {n}");
        }
        if std::env::var("VOLUME_DXGI").is_err() {
            assert_eq!(wins.into_iter().collect::<Vec<_>>(), [((8, VOLUME_8.to_string()), 112)]);
        }
    }

    /// Every texture of every `.ztd` of the package (VICERPF_GAME_DIR; virtual blocks only, the pixels
    /// zeros): `dictionary` reads each, with the level count of the whole byte at +0x42 and the stored
    /// size of the u32 at +0x08 times the low 12 bits of the u16 at +0x0C, as the game's texture
    /// constructor 0x140325090 does. Prints per format the u16, what the platform's format table gives,
    /// and the bits of +0x42 above the low 5, the textures where that table and +0x0C differ, and the
    /// tile modes (+0x40) found.
    #[test]
    #[ignore]
    fn the_games_level_counts_and_element_sizes_agree_with_the_ones_read() {
        let (mut n, mut seen, mut table, mut differ) = (0, std::collections::BTreeMap::<(u8, u16, Option<usize>, u8), usize>::new(), Vec::new(), Vec::new());
        let mut modes = std::collections::BTreeMap::<u8, usize>::new();
        crate::tests::virtual_blocks(&[5], |name, _, d, virt| {
            let v = |o: usize| u64_(d, o).ok().filter(|p| (0x5000_0000..0x5000_0000 + virt as u64).contains(p)).map(|p| (p - 0x5000_0000) as usize);
            let ts = match dictionary(&XBOX_SERIES, d, virt) {
                Ok(ts) => ts,
                Err(e) => {
                    differ.push(format!("{name}: {e:#}"));
                    return;
                }
            };
            for (i, tex) in ts.iter().enumerate() {
                let t = v(v(0x30).unwrap() + 8 * i).unwrap();
                let (dxgi, unit, levels) = (d[t + 0x3F], u16_(d, t + 0xC).unwrap(), d[t + 0x42]);
                n += 1;
                *modes.entry(d[t + 0x40]).or_default() += 1;
                let bytes = (XBOX_SERIES.format)(dxgi).bytes;
                *seen.entry((dxgi, unit, bytes, levels >> 5)).or_default() += 1;
                if bytes != Some(unit as usize & 0xFFF) {
                    table.push(format!("{name}: texture {i}: DXGI {dxgi}, +0x0C 0x{unit:04x}"));
                }
                if tex.levels != levels.max(1) as u32 || tex.data.len() != u32_(d, t + 8).unwrap() as usize * (unit as usize & 0xFFF) {
                    differ.push(format!("{name}: texture {i}: read {} levels, {} bytes", tex.levels, tex.data.len()));
                }
            }
        });
        let dicts: std::collections::BTreeSet<&str> = table.iter().map(|x| x.split(": ").next().unwrap()).collect();
        println!("{n} textures; {} in {} dictionaries where the DXGI table and +0x0C differ; {} read otherwise than the game reads them", table.len(), dicts.len(), differ.len());
        println!("  tile modes (+0x40): {modes:?}");
        for ((dxgi, unit, table, above), k) in &seen {
            println!("  DXGI {dxgi}: +0x0C 0x{unit:04x}, table {table:?}, +0x42 >> 5 = {above}: {k}");
        }
        for x in table.iter().take(20).chain(differ.iter().take(20)) {
            println!("  {x}");
        }
        assert!(n > 0 && differ.is_empty());
    }
}

