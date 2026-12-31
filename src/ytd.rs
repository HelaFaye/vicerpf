//! GTA V's texture dictionary (`.ytd`) turned into GTA VI's (`.ztd`): `vicerpf gta5 textures`. Code of our own.
//!
//! A `.ytd` is an `RSC7` resource of version 13: the 16-byte header (src/gta5.rs), then deflated data, which is the
//! virtual block and then the physical block. Pointers are 0x50000000 + an offset into the first, or 0x60000000 +
//! one into the second. The root has a pointer to the texture pointers at +0x30 and their count (u16) at +0x38. A
//! texture: +0x28 pointer to its name (text ending in 0), +0x50 width u16, +0x52 height u16, +0x54 depth u16, +0x56
//! bytes a row of level 0's pixels u16 (4 x the width for A8R8G8B8, the width for DXT5, half of it for DXT1), +0x58
//! format (D3DFORMAT: four letters or a number), +0x5D levels u8, +0x70 pointer to the pixels: every level row by
//! row, one after another, level 0 first. Each level of a DXT texture has a quarter of the bytes of the one before,
//! also below 4 pixels, where that is less than a whole block: a 256 x 256 DXT5 of 9 levels takes 87,381 bytes.
//!
//! A model (`.ydr`, src/ydr.rs) can have the same dictionary inside it, and a car (`.yft`, src/yft.rs) one for its body
//! and one for each wheel. `gta5 textures` takes those files too.
//!
//! The `.ztd` is laid out as the game's own are (docs/FORMAT.md, Texture dictionaries).
//!
//! A car's body textures are in GTA VI's texture stores and not in a dictionary. With a list of names (`--map`) each
//! texture is written as a PNG at its store's place in a mod folder, and `mod pack` puts it in (src/ttpf.rs).

use crate::gta5::{flags_size, u32_at, RSC7};
use crate::model::Stores;
use crate::texture::{self, Texture};
use crate::ydr::{write_new, YDR};
use crate::yft::YFT;
use crate::ymap::MAP;
use crate::zbn::YBN;
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use vicerpf_core::hash::joaat;
use vicerpf_core::platform::XBOX_SERIES;
use vicerpf_core::write::grown;

/// The version of a GTA V `.ytd`. The 2025 Enhanced edition's has another and another layout.
pub(crate) const YTD: u32 = 13;

/// GTA V's formats GTA VI has too: D3DFORMAT, the name it goes by, the DXGI number.
const FORMATS: &[(u32, &str, u8)] = &[
    (u32::from_le_bytes(*b"DXT1"), "DXT1", 71),
    (u32::from_le_bytes(*b"DXT3"), "DXT3", 74),
    (u32::from_le_bytes(*b"DXT5"), "DXT5", 77),
    (u32::from_le_bytes(*b"BC7 "), "BC7", 98),
    (21, "A8R8G8B8", 87),
];

/// The most bytes of a `.ytd` once inflated, and of pixels in the `.ztd`. GTA V runs on a graphics card with 1 GB, so no
/// dictionary of a real car or map comes near half of that. The `.ztd` has its own check because a texture takes at
/// least 4 KiB there, and thin ones grow up to 16 times.
const MOST: usize = 512 << 20;

/// The same for a `.ybn`, a `.ymap` and a `.ytyp`: they have no pixels.
const MOST_SMALL: usize = 64 << 20;

/// How many bytes of pixels the textures of a `.ytd` may use more than once, all together.
const MOST_SHARED: usize = 64 << 20;

/// The most pixels of a texture that is written as a PNG: 8192 x 8192. As RGBA that is 256 MB, and the format allows 16
/// GB.
pub(crate) const MOST_PIXELS: u32 = 1 << 26;

/// Why a texture is left out when the first of its name isn't the same picture.
const OTHER_PIXELS: &str = "another texture inside has its name and other pixels, and a .ztd has one of each name";

/// The longest texture name that is read. No name of the game's comes near it.
const LONGEST_NAME: usize = 255;

/// A texture of a `.ytd` in a format GTA VI has, its levels as they are stored: linear, row by row. They are parts
/// of the `.ytd`'s physical block and not copies: a bad file can have every texture point at the same large run.
struct Source<'a> {
    name: String,
    width: u16,
    height: u16,
    format: &'static str,
    dxgi: u8,
    /// the levels the file says it has
    said: usize,
    levels: Vec<&'a [u8]>,
}

impl Source<'_> {
    /// Whether `other` has the same size and format, and as many levels.
    fn alike(&self, other: &Source) -> bool {
        let shape = |s: &Source| (s.width, s.height, s.format, s.dxgi, s.said, s.levels.len());
        shape(self) == shape(other)
    }
}

/// One texture that was converted.
#[derive(Debug, PartialEq)]
pub struct Done {
    pub name: String,
    pub width: u16,
    pub height: u16,
    pub format: &'static str,
    /// levels written, and levels the `.ytd` has
    pub levels: usize,
    pub had: usize,
}

/// What `convert` made: a sized resource file (`VRES`) of the `.ztd`, and the textures left out with why.
pub struct Converted {
    pub file: Vec<u8>,
    pub done: Vec<Done>,
    pub left: Vec<(String, String)>,
}

fn u16_at(d: &[u8], o: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(d.get(o..o + 2).context("cut short")?.try_into().unwrap()))
}

fn u64_at(d: &[u8], o: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(d.get(o..o + 8).context("cut short")?.try_into().unwrap()))
}

/// The virtual and the physical block of a `.ytd`, a `.ydr`, a `.yft`, a `.ybn`, a `.ymap` or a `.ytyp`.
pub fn blocks(d: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    ensure!(d.len() >= 16 && u32_at(d, 0)? == RSC7, "not a GTA V resource (no RSC7 header)");
    let version = u32_at(d, 4)?;
    ensure!([YTD, YDR, YFT, YBN, MAP].contains(&version), "a resource of version {version}: vicerpf reads .ytd files of version {YTD}, .ydr files of version {YDR}, .yft files of version {YFT}, .ybn files of version {YBN}, and .ymap and .ytyp files of version {MAP}, not those of GTA V Enhanced or other kinds of file");
    let (virt, phys) = (flags_size(u32_at(d, 8)?), flags_size(u32_at(d, 12)?));
    let small = [YBN, MAP].contains(&version);
    ensure!(!small || virt + phys <= MOST_SMALL as u64, "its header says it holds {} MB, and vicerpf reads a file of this kind of up to {} MB: the file is damaged", (virt + phys) >> 20, MOST_SMALL >> 20);
    ensure!(virt + phys <= MOST as u64, "its header says it holds {} MB, and vicerpf reads .ytd files of up to {} MB: the file is damaged, or its textures are too large for one dictionary and have to be split over several", (virt + phys) >> 20, MOST >> 20);
    let mut inflated = flate2::read::DeflateDecoder::new(&d[16..]);
    let mut take = |size: u64| -> Result<Vec<u8>> {
        // deflate makes at most 1,032 bytes of one
        let mut b = Vec::with_capacity(size.min(d.len() as u64 * 1032) as usize);
        inflated.by_ref().take(size).read_to_end(&mut b).context("it does not inflate: cut short or damaged")?;
        Ok(b)
    };
    let (v, p) = (take(virt)?, take(phys)?);
    let got = (v.len() + p.len()) as u64;
    ensure!(got == virt + phys, "it inflates to {got} bytes, and its header says {}: cut short", virt + phys);
    Ok((v, p))
}

/// Where the headers of the textures of the dictionary at `root` of `v` are, each with where its name is.
fn headers(v: &[u8], root: usize) -> Result<Vec<(usize, usize)>> {
    let at = |ptr: u64| -> Result<usize> {
        ensure!((0x5000_0000..0x5000_0000 + v.len() as u64).contains(&ptr), "pointer 0x{ptr:x} is not in the virtual block");
        Ok((ptr - 0x5000_0000) as usize)
    };
    let count = u16_at(v, root + 0x38)? as usize;
    ensure!(count > 0, "a dictionary of no textures");
    let list = at(u64_at(v, root + 0x30)?)?;
    (0..count).map(|i| {
        let t = at(u64_at(v, list + 8 * i)?).with_context(|| format!("texture {i}"))?;
        Ok((t, at(u64_at(v, t + 0x28)?).with_context(|| format!("texture {i}'s name"))?))
    }).collect()
}

/// The textures of the dictionaries at `roots` of the virtual block `v`, their pixels in the physical block `p`, and the ones
/// not read with why. A picture that is in more than one of them is read once. A dictionary with a name is listed when it is
/// broken or goes over a limit, and the others are read; for one without a name that is an error. A texture whose name `want`
/// doesn't take is not looked at.
#[allow(clippy::type_complexity)]
fn read<'a>(v: &[u8], p: &'a [u8], roots: &[(usize, Option<String>)], want: impl Fn(&str) -> bool) -> Result<(Vec<Source<'a>>, Vec<(String, String)>)> {
    let (mut out, mut left) = (Vec::<Source>::new(), Vec::new());
    // by name: the dictionary it was in, and its place in `out`
    let mut taken = HashMap::new();
    let mut used = 0;
    let mut textures = Vec::new();
    for (root, part) in roots {
        let found = headers(v, *root).and_then(|found| {
            // the most one dictionary can have
            ensure!(textures.len() + found.len() <= u16::MAX as usize, "its dictionaries have more than {} textures", u16::MAX);
            Ok(found)
        });
        match (found, part) {
            (Ok(found), _) => textures.extend(found.into_iter().enumerate().map(|(i, (t, name))| (*root, part, i, t, name))),
            (Err(e), Some(part)) => left.push((part.clone(), format!("{e:#}"))),
            (Err(e), None) => return Err(e),
        }
    }
    let mut full = None;
    for (root, part, i, t, name) in textures {
        if full == Some(root) {
            continue;
        }
        let n = &v[name..];
        let n = &n[..n.len().min(LONGEST_NAME + 1)];
        let end = n.iter().position(|&b| b == 0);
        let raw = &n[..end.unwrap_or(LONGEST_NAME.min(n.len()))];
        let name = String::from_utf8_lossy(raw).into_owned();
        if !want(&name) {
            continue;
        }
        let read = if name.is_empty() {
            Err(anyhow::anyhow!("it has no name"))
        } else if end.is_none() {
            Err(anyhow::anyhow!("its name does not end within {LONGEST_NAME} bytes"))
        } else if std::str::from_utf8(raw).is_err() {
            // the game looks a texture up by the hash of its name's bytes, and changed ones have another hash
            Err(anyhow::anyhow!("its name is not UTF-8 text"))
        } else if name.contains(char::is_control) {
            Err(anyhow::anyhow!("its name has a control character"))
        } else if taken.get(&joaat(&name)).is_some_and(|&(other, _)| other == root) {
            Err(anyhow::anyhow!("another texture has its name"))
        } else {
            source(v, p, t, &name)
        };
        // the same name in another dictionary
        let other = taken.get(&joaat(&name)).map(|&(_, o): &(usize, usize)| &out[o]);
        let shares = |s: &Source, o: &Source| s.levels.len() == o.levels.len() && s.levels.iter().zip(&o.levels).all(|(a, b)| std::ptr::eq(*a, *b));
        match read {
            Ok(s) if other.is_some_and(|o| s.alike(o) && shares(&s, o)) => {}
            Ok(s) => {
                let need = used + s.levels.iter().map(|l| l.len()).sum::<usize>();
                if need > p.len() + MOST_SHARED {
                    let why = format!("its textures use the same pixels over and over: with its texture {} the file needs {} MB, and it holds {} MB. Save the file again so that each texture has its own pixels", i + 1, need >> 20, p.len() >> 20);
                    let Some(part) = part else { bail!(why) };
                    left.push((part.clone(), format!("{why}. The ones before that are used")));
                    full = Some(root);
                    continue;
                }
                used = need;
                match other {
                    Some(o) if s.alike(o) && s.levels == o.levels => {}
                    Some(_) => left.push((name, OTHER_PIXELS.to_string())),
                    None => {
                        taken.insert(joaat(&s.name), (root, out.len()));
                        out.push(s);
                    }
                }
            }
            Err(e) => left.push((if name.is_empty() { format!("texture {i}") } else { name.replace(char::is_control, "?") }, format!("{e:#}"))),
        }
    }
    Ok((out, left))
}

/// The texture whose header is at `t` of the virtual block `v`, its pixels from the physical block `p`.
fn source<'a>(v: &[u8], p: &'a [u8], t: usize, name: &str) -> Result<Source<'a>> {
    let (width, height, depth, row) = (u16_at(v, t + 0x50)?, u16_at(v, t + 0x52)?, u16_at(v, t + 0x54)?, u16_at(v, t + 0x56)?);
    let code = u32_at(v, t + 0x58)?;
    let said = *v.get(t + 0x5D).context("cut short")? as usize;
    let Some(&(_, format, dxgi)) = FORMATS.iter().find(|f| f.0 == code) else {
        let letters = code.to_le_bytes();
        let shown = if letters.iter().all(|b| b.is_ascii_graphic() || *b == b' ') { String::from_utf8_lossy(&letters).trim().to_string() } else { code.to_string() };
        bail!("format {shown} is not converted yet");
    };
    ensure!(width > 0 && height > 0, "its size is {width} x {height}");
    ensure!(depth <= 1, "it has {depth} slices, and only flat textures are converted");
    let f = (XBOX_SERIES.format)(dxgi);
    let elem = f.bytes.unwrap();
    let wide = |px: u16, l: usize| (px as usize >> l).max(1).div_ceil(if f.block { 4 } else { 1 });
    // a row with padding would shift every line after it
    ensure!(f.block || row as usize == width as usize * elem, "its rows are {row} bytes, not {}", width as usize * elem);
    let ptr = u64_at(v, t + 0x70)?;
    ensure!((0x6000_0000..0x6000_0000 + p.len() as u64).contains(&ptr), "its pixels are not in the physical block");
    let mut from = (ptr - 0x6000_0000) as usize;
    let mut levels = Vec::new();
    // no level comes after the 1 x 1 one
    for l in 0..said.clamp(1, 16 - width.max(height).leading_zeros() as usize) {
        // block formats: a level under 4 pixels is stored as less than a whole block, which GTA VI's layout has no
        // place for
        if l > 0 && f.block && (width.min(height) as usize) >> l < 4 {
            break;
        }
        let len = wide(width, l) * wide(height, l) * elem;
        let Some(b) = p.get(from..from + len) else { break };
        levels.push(b);
        from += len;
    }
    ensure!(!levels.is_empty(), "its pixels are cut short");
    Ok(Source { name: name.to_string(), width, height, format, dxgi, said: said.max(1), levels })
}

/// How many memory blocks the game makes of a resource block of `size` bytes: one of the whole 64 KiB part, one
/// of the rest (docs/FORMAT.md, Memory map of a resource).
pub(crate) fn map_blocks(size: usize) -> usize {
    (size >= 0x1_0000) as usize + (size & 0xFFF0 != 0) as usize
}

/// A `.ztd` with `textures` in it, its virtual block and then its physical one, and the first one's size. It is laid out
/// as the game's own. Each block is padded to a whole 64 KiB when a part of it would else lie across two memory blocks.
fn write(mut textures: Vec<Source>) -> Result<(Vec<u8>, usize, Vec<Done>)> {
    textures.sort_by_key(|t| joaat(&t.name));
    let mut done = Vec::new();
    // each texture's levels kept, elements stored and place in the physical block
    let (mut laid, mut pixels) = (Vec::new(), Vec::new());
    let mut phys = 0usize;
    for t in &textures {
        let f = (XBOX_SERIES.format)(t.dxgi);
        let elem = f.bytes.unwrap();
        let tiling = (XBOX_SERIES.tiling)(5).unwrap();
        let pat = (tiling.pattern)(elem, f.block).unwrap();
        let fits = |n: usize| (tiling.mips)(pat, elem as u64, if f.block { 4 } else { 1 }, t.width as u32, t.height as u32, n as u32).map(|m| (n, m.1 as usize));
        let (levels, bytes) = (1..=t.levels.len()).rev().find_map(fits).with_context(|| format!("{}: {} x {} has no layout in GTA VI", t.name, t.width, t.height))?;
        laid.push((levels, bytes / elem, phys));
        done.push(Done { name: t.name.clone(), width: t.width, height: t.height, format: t.format, levels, had: t.said });
        pixels.push((phys, phys + bytes));
        phys = (phys + bytes).next_multiple_of(0x1000);
        ensure!(phys <= MOST, "its textures take more than {} MB of pixels in a .ztd: split them over several dictionaries", MOST >> 20);
    }
    phys = grown(phys, phys, &pixels);
    let n = textures.len();
    ensure!(n <= u16::MAX as usize, "{n} textures in one dictionary");
    // root, page map, hashes, pointers, headers, names. The page map has room for the most blocks there are, four
    let hashes = 0x40 + 0x10 + 4 * 8;
    let pointers = (hashes + 4 * n).next_multiple_of(16);
    let headers = (pointers + 8 * n).next_multiple_of(16);
    let mut names = headers + 0x70 * n;
    let mut v = vec![0u8; names];
    // what may not lie across two memory blocks: start and end
    let mut parts = vec![(0, 0x40), (0x40, hashes), (hashes, pointers), (pointers, headers)];
    let put = |v: &mut Vec<u8>, o: usize, b: &[u8]| v[o..o + b.len()].copy_from_slice(b);
    let ptr = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
    let counts = [(n as u16).to_le_bytes(), (n as u16).to_le_bytes()].concat();
    put(&mut v, 0x08, &ptr(0x40));
    put(&mut v, 0x18, &1u64.to_le_bytes());
    put(&mut v, 0x20, &ptr(hashes));
    put(&mut v, 0x28, &counts);
    put(&mut v, 0x30, &ptr(pointers));
    put(&mut v, 0x38, &counts);
    for (i, (t, &(levels, elements, at))) in textures.iter().zip(&laid).enumerate() {
        let h = headers + 0x70 * i;
        put(&mut v, hashes + 4 * i, &joaat(&t.name).to_le_bytes());
        put(&mut v, pointers + 8 * i, &ptr(h));
        put(&mut v, h + 0x08, &(elements as u32).to_le_bytes());
        put(&mut v, h + 0x0C, &((XBOX_SERIES.format)(t.dxgi).bytes.unwrap() as u16).to_le_bytes());
        // the fields without a known meaning have the value nearly every texture of the game has
        put(&mut v, h + 0x0E, &8u16.to_le_bytes());
        put(&mut v, h + 0x10, &0x980u64.to_le_bytes());
        put(&mut v, h + 0x18, &(0x6000_0000 + at as u64).to_le_bytes());
        put(&mut v, h + 0x28, &ptr(h + 0x50));
        put(&mut v, h + 0x30, &ptr(names));
        put(&mut v, h + 0x38, &t.width.to_le_bytes());
        put(&mut v, h + 0x3A, &t.height.to_le_bytes());
        put(&mut v, h + 0x3C, &[1, 0, 1, t.dxgi, 5, 0, levels as u8]);
        put(&mut v, h + 0x46, &[1]);
        put(&mut v, h + 0x4C, &[2]);
        put(&mut v, h + 0x60, &[0x41, 0x02, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        parts.push((h, h + 0x70));
        parts.push((names, names + 8 + t.name.len() + 1));
        names = (names + 8 + t.name.len() + 1).next_multiple_of(8);
        v.extend([0; 8]);
        v.extend(t.name.as_bytes());
        v.resize(names, 0);
    }
    v.resize(v.len().next_multiple_of(16), 0);
    v.resize(grown(v.len(), v.len(), &parts), 0);
    let maps = [map_blocks(v.len()) as u8, map_blocks(phys) as u8];
    put(&mut v, 0x48, &maps);
    // the pixels go in through the same code that writes a DDS into a game's texture
    let virt = v.len();
    // room for the 16 bytes `convert` puts in front, so that the whole is not copied for them
    v.reserve_exact(phys + 16);
    v.resize(virt + phys, 0);
    let made: Vec<Texture> = texture::dictionary(&XBOX_SERIES, &v, virt)?;
    for ((t, m), &(levels, _, _)) in textures.iter().zip(&made).zip(&laid) {
        let linear: Vec<Vec<u8>> = t.levels[..levels].iter().map(|l| l.to_vec()).collect();
        texture::replace_dds(&mut v, m, &linear).with_context(|| t.name.clone())?;
    }
    Ok((v, virt, done))
}

/// GTA V's `.ytd` `d`, or the textures inside a `.ydr` or a `.yft`, as a GTA VI `.ztd`.
pub fn convert(d: &[u8]) -> Result<Converted> {
    convert_some(d, |_| true)
}

/// `convert` with only the textures whose name `want` takes.
fn convert_some(d: &[u8], want: impl Fn(&str) -> bool) -> Result<Converted> {
    let (v, p) = blocks(d)?;
    ensure!([YTD, YDR, YFT].contains(&u32_at(d, 4)?), "it holds no textures: give a .ytd, a .ydr or a .yft");
    // the dictionaries of the wheels that are not read, with why
    let mut broken = Vec::new();
    let roots = match u32_at(d, 4)? {
        YDR => vec![(crate::ydr::dictionary(&v)?.context("the .ydr has no textures inside: a .ytd has them")?, None)],
        YFT => {
            let inside = crate::yft::dictionaries(&v)?;
            let some = |root: usize| u16_at(&v, root + 0x38).map_or(true, |n| n > 0);
            let mut roots: Vec<_> = inside.body.into_iter().filter(|&root| some(root)).map(|root| (root, None)).collect();
            broken = inside.left;
            // a car with a broken wheel still has the textures of its body
            roots.extend(inside.parts.into_iter().filter(|p| some(p.1)).map(|(name, root)| (root, Some(name))));
            ensure!(!roots.is_empty() || !broken.is_empty(), "the .yft has no textures inside: a .ytd has them");
            roots
        }
        _ => vec![(0, None)],
    };
    let (all, unread) = read(&v, &p, &roots, |_| true)?;
    let mut left = broken;
    left.extend(unread);
    let (textures, others): (Vec<_>, Vec<_>) = all.into_iter().partition(|t| want(&t.name));
    left.extend(others.into_iter().map(|t| (t.name, "the list does not name it".to_string())));
    if textures.is_empty() {
        let mut whys: Vec<_> = left.iter().take(5).map(|(n, why)| format!("{n}: {why}")).collect();
        if left.len() > whys.len() {
            whys.push(format!("and {} more", left.len() - whys.len()));
        }
        bail!("no texture in it can be converted: {}", whys.join("; "));
    }
    let (mut file, virt, done) = write(textures)?;
    drop((v, p));
    let head = [1, virt as u32, (file.len() - virt) as u32].map(u32::to_le_bytes).concat();
    file.splice(0..0, [&b"VRES"[..], &head].concat());
    Ok(Converted { file, done, left })
}

/// The textures inside a `.ydr` of the blocks `v` and `p`, and the ones not read with why.
#[allow(clippy::type_complexity)]
pub fn inside(v: &[u8], p: &[u8]) -> Result<(Vec<Texture>, Vec<(String, String)>)> {
    crate::ydr::dictionary(v)?.map_or(Ok(Default::default()), |root| dictionary(v, p, root))
}

/// The most textures a dictionary inside a model of a ped can have, for `names`.
const MOST_INSIDE: usize = 1024;

/// Which of the textures `wanted` the dictionary at `root` of `v` has, by their names. None of them when it can't be read.
pub fn has<'a>(v: &[u8], root: usize, wanted: impl Iterator<Item = &'a str>) -> Vec<String> {
    let there = headers(v, root).ok().filter(|h| h.len() <= MOST_INSIDE).unwrap_or_default();
    let same = |name: usize, w: &str| v.get(name..name + w.len() + 1).is_some_and(|n| n[w.len()] == 0 && n[..w.len()].eq_ignore_ascii_case(w.as_bytes()));
    wanted.filter(|w| !w.is_empty() && there.iter().any(|t| same(t.1, w))).map(str::to_string).collect()
}

/// What the textures from inside the models of one ped may take together: 48 of 4096 x 4096 in BC7, for 16 pictures with
/// their bumps and their shine, are about that.
pub const MOST_KEPT: usize = 1 << 30;

/// Textures from inside the models of a ped, one of each name.
pub struct Kept {
    pub there: Vec<Texture>,
    /// The ones not read, with why: one of each name.
    pub bad: Vec<(String, String)>,
    /// The hashes of the names in `bad`.
    told: HashSet<u32>,
    /// The names that textures with other pixels have too. The first one of the name is in `there`.
    pub others: BTreeSet<String>,
    /// What the pixels of each one in `there` add up to, by the hash of its name.
    sums: HashMap<u32, [u8; 32]>,
    room: usize,
}

impl Kept {
    /// Room for `room` bytes of textures.
    pub fn new(room: usize) -> Kept {
        Kept { there: Vec::new(), bad: Vec::new(), told: HashSet::new(), others: BTreeSet::new(), sums: HashMap::new(), room }
    }

    /// Whether the texture `name` is there.
    pub fn has(&self, name: &str) -> bool {
        self.sums.contains_key(&joaat(name))
    }

    /// Says why a texture `name` is not used. The first reason stays.
    pub fn leave(&mut self, name: String, why: String) {
        if self.told.insert(joaat(&name)) {
            self.bad.push((name, why));
        }
    }

    /// Adds the textures that `want` takes from the dictionaries at `roots` of one file, `v` and `p`. One whose name is there
    /// already is compared and not kept.
    pub fn add(&mut self, v: &[u8], p: &[u8], roots: &[(usize, Option<String>)], want: impl Fn(&str) -> bool) -> Result<()> {
        let (found, left) = read(v, p, roots, want)?;
        for (name, why) in left {
            if why == OTHER_PIXELS {
                self.others.insert(name.to_ascii_lowercase());
            } else {
                self.leave(name, why);
            }
        }
        for t in found {
            let (name, hash) = (t.name.clone(), joaat(&t.name));
            let mut sum = Sha256::new();
            sum.update([t.width.to_le_bytes(), t.height.to_le_bytes(), [t.dxgi, t.levels.len() as u8]].concat());
            t.levels.iter().for_each(|l| sum.update(l));
            let sum: [u8; 32] = sum.finalize().into();
            if let Some(first) = self.sums.get(&hash) {
                if *first != sum {
                    self.others.insert(name.to_ascii_lowercase());
                }
                continue;
            }
            match self.one(t) {
                Ok(t) => {
                    self.room -= t.data.len();
                    self.sums.insert(hash, sum);
                    self.there.push(t);
                }
                Err(e) => self.leave(name, format!("{e:#}")),
            }
        }
        Ok(())
    }

    /// `t` as a texture of GTA VI, if there is room for it.
    fn one(&self, t: Source) -> Result<Texture> {
        const FULL: &str = "the textures inside the models of the ped are too large together";
        ensure!(t.levels.iter().map(|l| l.len()).sum::<usize>() <= self.room, FULL);
        let (file, virt, _) = write(vec![t])?;
        let t = texture::dictionary(&XBOX_SERIES, &file, virt)?.pop().context("it is not there once written")?;
        ensure!(t.data.len() <= self.room, FULL);
        Ok(t)
    }
}

/// `inside` of the dictionary at `root` of `v`.
#[allow(clippy::type_complexity)]
pub fn dictionary(v: &[u8], p: &[u8], root: usize) -> Result<(Vec<Texture>, Vec<(String, String)>)> {
    if u16_at(v, root + 0x38)? == 0 {
        return Ok(Default::default());
    }
    let (found, left) = read(v, p, &[(root, None)], |_| true)?;
    if found.is_empty() {
        return Ok((Vec::new(), left));
    }
    let (file, virt, _) = write(found)?;
    Ok((texture::dictionary(&XBOX_SERIES, &file, virt)?, left))
}

/// The most detailed level of `t` as a PNG, or why it is not one.
pub fn as_png(t: &Texture) -> std::result::Result<Vec<u8>, String> {
    if t.width.saturating_mul(t.height) > MOST_PIXELS {
        return Err(format!("it is {} x {}, and vicerpf writes PNGs of up to 8192 x 8192 pixels", t.width, t.height));
    }
    texture::level0(t).and_then(|l| texture::png(t, &l)).map_err(|_| format!("its format (DXGI {}) has no PNG form", t.format.dxgi))
}

/// `vicerpf gta5 textures`: writes the `.ztd` to `out`, and says what was left out.
pub fn print(ytd: &Path, out: &Path, json: bool) -> Result<()> {
    let bytes = std::fs::read(ytd).with_context(|| ytd.display().to_string())?;
    let c = convert(&bytes).with_context(|| ytd.display().to_string())?;
    ensure!(out.extension().is_some_and(|e| e.eq_ignore_ascii_case("ztd")), "{}: give the .ztd file to write", out.display());
    ensure!(!out.exists(), "{} is there already: give another name", out.display());
    write_new(&[(out, c.file)])?;
    if json {
        println!("{}", serde_json::json!({ "file": crate::shown(out), "textures": c.done.iter().map(|t| serde_json::json!({ "name": t.name, "width": t.width, "height": t.height, "format": t.format, "levels": t.levels, "levels_in_ytd": t.had })).collect::<Vec<_>>(), "left_out": c.left.iter().map(|(n, why)| serde_json::json!({ "name": n, "why": why })).collect::<Vec<_>>() }));
        return Ok(());
    }
    println!("{}, textures: {}", out.display(), c.done.len());
    for t in &c.done {
        let of = if t.had > t.levels { format!(" of {}", t.had) } else { String::new() };
        println!("  {}  {} x {}  {}  {}{of} levels", t.name, t.width, t.height, t.format, t.levels);
    }
    if !c.left.is_empty() {
        println!("left out: {}", c.left.len());
        for (n, why) in &c.left {
            println!("  {n}: {why}");
        }
    }
    Ok(())
}

/// A texture for a GTA VI texture store.
struct ForStore {
    /// its names in GTA V and in GTA VI, as the list gives them
    from: String,
    to: String,
    /// the PNG's place in the mod folder
    path: PathBuf,
    /// the size and DXGI format of the game's own texture there, none when no store has one of that name
    was: Option<(u32, u32, u32)>,
    /// the size of this one
    size: (u32, u32),
    png: Vec<u8>,
}

impl ForStore {
    /// What to know about it before it is packed.
    fn note(&self) -> String {
        match self.was {
            None => "  (no texture store has that name, so it is a new one)".into(),
            Some((w, h, _)) if (w, h) != self.size => format!("  ({} x {}, the game's is {w} x {h}: its format may change, see docs/REFERENCE.md)", self.size.0, self.size.1),
            _ => String::new(),
        }
    }
}

/// The lines of a `--map` list: line number, GTA V name, GTA VI name or 16 hex digits.
fn listed(map: &str) -> Result<Vec<(usize, &str, &str)>> {
    let lines = map.trim_start_matches('\u{feff}').lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with('#'));
    lines
        .map(|(i, line)| {
            let (from, to) = line.split_once(',').map(|(a, b)| (a.trim(), b.trim())).filter(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains(',')).with_context(|| format!("line {}: \"{line}\" is not a GTA V name, a comma and a GTA VI name", i + 1))?;
            Ok((i + 1, from, to))
        })
        .collect()
}

/// The textures of the `.ytd` `d` that `map` names, each for every store of the game folder `game` that has it (which of
/// two the game reads is not known), and the ones left out with why.
fn for_stores(d: &[u8], map: &str, game: &Path, stores: &Stores) -> Result<(Vec<ForStore>, Vec<(String, String)>)> {
    let lines = listed(map)?;
    let named: HashSet<u32> = lines.iter().map(|l| joaat(l.1)).collect();
    let c = convert_some(d, |name| named.contains(&joaat(name))).with_context(|| {
        let names: Vec<_> = lines.iter().take(5).map(|l| l.1).collect();
        format!("the list names {}{}", names.join(", "), if lines.len() > 5 { format!(" and {} more", lines.len() - 5) } else { String::new() })
    })?;
    let (virt, z) = crate::modpack::sized(&c.file).context("the .ztd does not read back")?;
    let textures = texture::dictionary(&XBOX_SERIES, z, virt as usize)?;
    let (mut out, mut left) = (Vec::<ForStore>::new(), c.left);
    for (line, from, to) in lines {
        let Some(t) = textures.iter().find(|t| joaat(&t.name) == joaat(from)) else {
            if !left.iter().any(|l| joaat(&l.0) == joaat(from)) {
                left.push((from.to_string(), "the .ytd has no texture of that name".into()));
            }
            continue;
        };
        let hash = stores.stored(crate::ttpf::key(to));
        let mut places = Vec::new();
        for (p, w) in stores.all(hash) {
            places.push((p.strip_prefix(game).with_context(|| p.display().to_string())?.to_path_buf(), Some((w.width, w.height, w.dxgi))));
        }
        if places.is_empty() {
            // the store a new name belongs in goes by its hash's last bit (docs/FORMAT.md, the index reader)
            places.push((Path::new("data/ttdb/vehicles").join(format!("ttdb_vehicles_loose_{}_1.ttpf", hash & 1)), None));
        }
        let png = match as_png(t) {
            Ok(png) => png,
            Err(why) => {
                left.push((t.name.clone(), why));
                continue;
            }
        };
        for (file, was) in places {
            let path = file.join(format!("{hash:016x}.png"));
            if let Some(o) = out.iter().find(|o| o.path == path) {
                bail!("line {line}: {to} is the same GTA VI texture as {}, which gets {}", o.to, o.from);
            }
            out.push(ForStore { from: t.name.clone(), to: to.to_string(), path, was, size: (t.width, t.height), png: png.clone() });
        }
    }
    Ok((out, left))
}

/// `vicerpf gta5 textures --map`: writes the PNGs into the mod folder `out`, and says what was left out.
pub fn print_stores(ytd: &Path, map: &Path, game: &Path, stores: &Stores, out: &Path, json: bool) -> Result<()> {
    ensure!(stores.hashes().next().is_some(), "{}: no texture store in it, give the game folder", game.display());
    let d = std::fs::read(ytd).with_context(|| ytd.display().to_string())?;
    let list = std::fs::read_to_string(map).with_context(|| map.display().to_string())?;
    let (mut files, left) = for_stores(&d, &list, game, stores).with_context(|| format!("{} with {}", ytd.display(), map.display()))?;
    let paths: Vec<PathBuf> = files.iter().map(|f| out.join(&f.path)).collect();
    if let Some(p) = paths.iter().find(|p| p.exists()) {
        bail!("{} is there already: give another folder", p.display());
    }
    let pngs: Vec<_> = paths.iter().zip(&mut files).map(|(p, f)| (p.as_path(), std::mem::take(&mut f.png))).collect();
    write_new(&pngs)?;
    if json {
        println!("{}", serde_json::json!({ "folder": crate::shown(out), "textures": files.iter().map(|f| serde_json::json!({ "name": f.from, "to": f.to, "file": crate::shown(out.join(&f.path)), "new": f.was.is_none(), "width": f.size.0, "height": f.size.1, "game": f.was.map(|(w, h, dxgi)| serde_json::json!({ "width": w, "height": h, "dxgi": dxgi })) })).collect::<Vec<_>>(), "left_out": left.iter().map(|(n, why)| serde_json::json!({ "name": n, "why": why })).collect::<Vec<_>>() }));
    } else {
        println!("{}, textures: {}", out.display(), files.len());
        for f in &files {
            println!("  {} -> {}  {}{}", f.from, f.to, f.path.display(), f.note());
        }
        if !left.is_empty() {
            println!("left out: {}", left.len());
            for (n, why) in &left {
                println!("  {n}: {why}");
            }
        }
    }
    ensure!(!files.is_empty(), "no texture was written");
    Ok(())
}

/// A GTA V resource file of the two blocks, for tests: one page each.
#[cfg(test)]
pub fn resource(version: u32, mut v: Vec<u8>, mut p: Vec<u8>) -> Vec<u8> {
    use std::io::Write;
    // shift n: the base page is 0x200 << n, and bit 27 counts one
    let mut flags = Vec::new();
    for b in [&mut v, &mut p] {
        let n = (0..16).find(|n| 0x200usize << n >= b.len()).unwrap();
        b.resize(0x200 << n, 0);
        flags.extend((n as u32 | 1 << 27).to_le_bytes());
    }
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&v).unwrap();
    z.write_all(&p).unwrap();
    [&RSC7.to_le_bytes()[..], &version.to_le_bytes(), &flags, &z.finish().unwrap()].concat()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    use vicerpf_core::write::cut_part;

    /// A texture for `ytd`: name, width, height, D3DFORMAT, the levels it says it has, its pixel bytes. With no
    /// bytes it points at the first texture's.
    pub(crate) type Made<'a> = (&'a str, u16, u16, &'a [u8; 4], u8, Vec<u8>);

    /// The bytes of `levels` levels, no two elements of a level alike.
    fn chain(w: usize, h: usize, elem: usize, block: bool, levels: usize) -> Vec<Vec<u8>> {
        let side = |n: usize, l: usize| (n >> l).max(1).div_ceil(if block { 4 } else { 1 });
        (0..levels).map(|l| (0..side(w, l) * side(h, l)).flat_map(|i| ((i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ l as u64).to_le_bytes().repeat(2)[..elem].to_vec()).collect()).collect()
    }

    /// A `.ytd` made here, as GTA V lays one out: one page of 0x2000 << n bytes for each block.
    pub(crate) fn ytd(textures: &[Made]) -> Vec<u8> {
        let (mut v, mut p) = (vec![0u8; 0x40 + 8 * textures.len() + 0x90 * textures.len()], Vec::new());
        let ptr = |o: usize| (0x5000_0000 + o as u64).to_le_bytes();
        v[0x30..0x38].copy_from_slice(&ptr(0x40));
        v[0x38..0x3A].copy_from_slice(&(textures.len() as u16).to_le_bytes());
        for (i, (name, w, h, format, levels, pixels)) in textures.iter().enumerate() {
            let t = 0x40 + 8 * textures.len() + 0x90 * i;
            let name_at = v.len();
            v.extend(name.as_bytes());
            v.push(0);
            v[0x40 + 8 * i..0x48 + 8 * i].copy_from_slice(&ptr(t));
            v[t + 0x28..t + 0x30].copy_from_slice(&ptr(name_at));
            let row = if format[3] == 0 { w * 4 } else if *format == b"DXT1" { w / 2 } else { *w };
            for (k, x) in [*w, *h, 1, row].iter().enumerate() {
                v[t + 0x50 + 2 * k..t + 0x52 + 2 * k].copy_from_slice(&x.to_le_bytes());
            }
            v[t + 0x58..t + 0x5C].copy_from_slice(*format);
            v[t + 0x5D] = *levels;
            v[t + 0x70..t + 0x78].copy_from_slice(&(0x6000_0000 + if pixels.is_empty() { 0 } else { p.len() as u64 }).to_le_bytes());
            p.extend(pixels);
        }
        resource(YTD, v, p)
    }

    /// The textures of a converted file, read back as `mod pack` and `convert` read one.
    fn back(file: &[u8]) -> Vec<Texture> {
        let (virt, d) = crate::modpack::sized(file).expect("a sized resource file");
        texture::dictionary(&XBOX_SERIES, d, virt as usize).unwrap()
    }

    /// One texture of each format, with every level that can be kept: the `.ztd` gives back the same names, sizes, formats and
    /// level bytes, in the order of their hashes.
    #[test]
    fn a_ytd_of_every_format_becomes_a_ztd() {
        let cases: [(&str, u16, u16, &[u8; 4], usize, bool, usize, u32); 5] = [
            ("body_d1", 256, 128, b"DXT1", 8, true, 6, 71),
            ("Body_D3", 64, 64, b"DXT3", 16, true, 5, 74),
            ("body_d5", 512, 512, b"DXT5", 16, true, 8, 77),
            ("body_bc7", 128, 256, b"BC7 ", 16, true, 6, 98),
            ("sign_argb", 64, 32, &21u32.to_le_bytes(), 4, false, 6, 87),
        ];
        let made: Vec<Made> = cases.iter().map(|&(n, w, h, f, elem, block, levels, _)| (n, w, h, f, levels as u8, chain(w as usize, h as usize, elem, block, levels).concat())).collect();
        let c = convert(&ytd(&made)).unwrap();
        assert!(c.left.is_empty(), "{:?}", c.left);
        let got = back(&c.file);
        assert_eq!(got.len(), 5);
        assert!(got.windows(2).all(|p| joaat(&p[0].name) < joaat(&p[1].name)));
        for (name, w, h, _, elem, block, levels, dxgi) in cases {
            let t = got.iter().find(|t| t.name == name).unwrap();
            assert_eq!((t.width, t.height, t.format.dxgi, t.levels, t.depth, t.kind, t.tile_mode), (w as u32, h as u32, dxgi, levels as u32, 1, 1, 5), "{name}");
            assert!(texture::levels(t).unwrap() == chain(w as usize, h as usize, elem, block, levels), "{name}: its levels");
        }
    }

    /// The bytes no reader of ours looks at, read straight from the file: the stored hashes, the page map and the
    /// fixed fields of the root and of each header.
    #[test]
    fn the_fixed_fields_and_hashes_are_as_the_games_own() {
        let px = |b| chain(64, 64, b, true, 1).concat();
        let c = convert(&ytd(&[("Wheel_D", 64, 64, b"DXT5", 1, px(16)), ("body", 64, 64, b"DXT1", 1, px(8)), ("glass", 64, 64, b"BC7 ", 1, px(16))])).unwrap();
        let (virt, d) = crate::modpack::sized(&c.file).unwrap();
        let u64s = |o: usize| u64_at(d, o).unwrap();
        let at = |o: usize| (u64s(o) - 0x5000_0000) as usize;
        assert_eq!((u64s(0x00), u64s(0x08), u64s(0x10), u64s(0x18)), (0, 0x5000_0040, 0, 1));
        for count in [0x28, 0x2A, 0x38, 0x3A] {
            assert_eq!(u16_at(d, count).unwrap(), 3, "the count at 0x{count:x}");
        }
        assert_eq!(d[0x48..0x4A], [map_blocks(virt as usize) as u8, map_blocks(d.len() - virt as usize) as u8]);
        // joaat of the lowercase names, going up, and each header in its hash's place
        let mut want = ["wheel_d", "body", "glass"].map(|n| (joaat(n), n));
        want.sort();
        for (i, (hash, name)) in want.into_iter().enumerate() {
            assert_eq!(u32_at(d, at(0x20) + 4 * i).unwrap(), hash, "the hash of {name}");
            let h = at(at(0x30) + 8 * i);
            let n = at(h + 0x30);
            assert_eq!(u64s(n), 0, "{name}: 8 zeros before the name");
            assert_eq!(d[n + 8..n + 9 + name.len()].to_ascii_lowercase(), [name.as_bytes(), &[0]].concat());
            assert_eq!((u16_at(d, h + 0x0E).unwrap(), u64s(h + 0x10)), (8, 0x980), "{name}");
            assert_eq!((at(h + 0x28), d[h + 0x50..h + 0x60].to_vec()), (h + 0x50, vec![0; 16]), "{name}");
            assert_eq!(d[h + 0x43..h + 0x50], [0, 0, 0, 1, 0, 0, 0, 0, 0, 2, 0, 0, 0], "{name}");
            assert_eq!(d[h + 0x60..h + 0x68], [0x41, 2, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], "{name}");
        }
        assert_eq!([0x41000, 0x40000, 0xC000, 0x14000].map(map_blocks), [2, 1, 1, 2]);
    }

    /// What `write` puts in a `.ztd` without knowing what it means, found from the root as the game does: every byte of
    /// the root, the page map's first 16, each header and the 8 before each name, but not the pointers' and the sizes'.
    fn fixed(d: &[u8], mut f: impl FnMut(&'static str, usize, u8)) {
        let at = |o: usize| (u64_at(d, o).unwrap() - 0x5000_0000) as usize;
        let mut part = |what, from: usize, len: usize, not: &[std::ops::Range<usize>]| {
            for o in (0..len).filter(|o| !not.iter().any(|r| r.contains(o))) {
                f(what, o, d[from + o]);
            }
        };
        part("root", 0, 0x40, &[0x08..0x10, 0x20..0x2C, 0x30..0x3C]);
        part("page map", at(0x08), 0x10, &[8..10]);
        for i in 0..u16_at(d, 0x38).unwrap() as usize {
            let h = at(at(0x30) + 8 * i);
            // elements, bytes of one, pixels, the pointer to +0x50, name, width and height, format, levels
            part("header", h, 0x70, &[0x08..0x0E, 0x18..0x20, 0x28..0x3C, 0x3F..0x40, 0x42..0x43]);
            part("name", at(h + 0x30), 8, &[]);
        }
    }

    /// The game's own `vit_montagne.ztd` written again from its textures: the root, the page map and each header are the
    /// game's byte for byte, only the pointers aside. Skips without VICERPF_GAME_DIR.
    #[test]
    fn a_written_header_is_the_games_own() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let (a, e) = ctx.open(dir.join("data.rpf/data/ui/scaleform/scaleform_vehicle_instruments.rpf/vit_montagne.ztd").to_str().unwrap()).unwrap();
        let e = e.unwrap();
        let (stock, virt) = (a.read(&ctx.exe, &e).unwrap(), e.virt as usize);
        let textures = texture::dictionary(&XBOX_SERIES, &stock, virt).unwrap();
        let levels: Vec<Vec<Vec<u8>>> = textures.iter().map(|t| texture::levels(t).unwrap()).collect();
        let sources = textures.iter().zip(&levels).map(|(t, l)| Source { name: t.name.clone(), width: t.width as u16, height: t.height as u16, format: "", dxgi: t.format.dxgi as u8, said: l.len(), levels: l.iter().map(|l| &l[..]).collect() }).collect();
        let (ours, _, done) = write(sources).unwrap();
        assert_eq!((done.len(), textures.len()), (21, 21));
        let at = |d: &[u8], o: usize| (u64_at(d, o).unwrap() - 0x5000_0000) as usize;
        let cut = |d: &[u8], from: usize, len: usize, pointers: &[usize]| {
            let mut b = d[from..from + len].to_vec();
            pointers.iter().for_each(|&p| b[p..p + 8].fill(0));
            b
        };
        assert_eq!(cut(&ours, 0, 0x40, &[0x08, 0x20, 0x30]), cut(&stock, 0, 0x40, &[0x08, 0x20, 0x30]), "the root");
        assert_eq!(cut(&ours, at(&ours, 0x08), 8, &[]), cut(&stock, at(&stock, 0x08), 8, &[]), "the page map");
        assert_eq!(cut(&ours, at(&ours, 0x20), 4 * 21, &[]), cut(&stock, at(&stock, 0x20), 4 * 21, &[]), "the hashes");
        for (i, t) in done.iter().enumerate() {
            let (o, s) = (at(&ours, at(&ours, 0x30) + 8 * i), at(&stock, at(&stock, 0x30) + 8 * i));
            assert_eq!(cut(&ours, o, 0x70, &[0x18, 0x28, 0x30]), cut(&stock, s, 0x70, &[0x18, 0x28, 0x30]), "{}", t.name);
            assert_eq!(at(&stock, s + 0x28), s + 0x50, "{}", t.name);
            assert_eq!(cut(&stock, at(&stock, s + 0x30), 8, &[]), [0; 8], "{}", t.name);
        }
    }

    /// Every dictionary of the package: each fixed byte `write` puts in is the one most of the game's own have there.
    /// Prints the bytes that are not the same in all of them.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn the_fixed_bytes_are_those_most_of_the_game_has() {
        let mut seen = std::collections::BTreeMap::<_, std::collections::BTreeMap<u8, usize>>::new();
        let (mut files, mut textures) = (0, 0);
        crate::tests::virtual_blocks(&[5], |_, _, d, _| {
            files += 1;
            textures += u16_at(d, 0x38).unwrap() as usize;
            fixed(d, |what, o, b| *seen.entry((what, o)).or_default().entry(b).or_default() += 1);
        });
        println!("{files} dictionaries, {textures} textures");
        for (at, values) in seen.iter().filter(|s| s.1.len() > 1) {
            println!("{} +0x{:02X}: {values:02X?}", at.0, at.1);
        }
        let c = convert(&ytd(&[("a", 64, 64, b"DXT5", 1, vec![0; 0x1000])])).unwrap();
        let mut off = Vec::new();
        fixed(crate::modpack::sized(&c.file).unwrap().1, |what, o, b| {
            if let Some(most) = seen.get(&(what, o)).and_then(|v| v.iter().max_by_key(|v| v.1)).filter(|m| *m.0 != b) {
                off.push(format!("{what} +0x{o:02X}: {b:02X}, the game has {:02X}", most.0));
            }
        });
        assert!(off.is_empty(), "{off:#?}");
    }

    /// Every part of a written `.ztd`, found from its root as the game does, (offset, bytes): none may lie across two
    /// memory blocks, and the page map counts the blocks there are. Gives the two blocks' sizes.
    fn in_one_block_each(file: &[u8]) -> (usize, usize) {
        let (virt, d) = crate::modpack::sized(file).unwrap();
        let (virt, phys) = (virt as usize, d.len() - virt as usize);
        let at = |o: usize| (u64_at(d, o).unwrap() - 0x5000_0000) as usize;
        let n = u16_at(d, 0x38).unwrap() as usize;
        let mut parts = vec![(0, 0x40), (at(0x08), 0x10 + 4 * 8), (at(0x20), 4 * n), (at(0x30), 8 * n)];
        for i in 0..n {
            let h = at(at(0x30) + 8 * i);
            let name = at(h + 0x30);
            let bytes = u32_at(d, h + 0x08).unwrap() as usize * (u16_at(d, h + 0x0C).unwrap() as usize & 0xFFF);
            parts.push((h, 0x70));
            parts.push((name, 8 + d[name + 8..].iter().position(|&b| b == 0).unwrap() + 1));
            parts.push((virt + (u64_at(d, h + 0x18).unwrap() - 0x6000_0000) as usize, bytes));
        }
        assert_eq!(cut_part(virt, phys, parts.iter().copied()).map(|(i, cut)| (parts[i], cut)), None, "0x{virt:x} + 0x{phys:x}");
        assert_eq!(d[0x48..0x4A], [map_blocks(virt) as u8, map_blocks(phys) as u8]);
        // no two parts share a byte, and none is past the end
        parts.sort();
        assert!(parts.windows(2).all(|p| p[0].0 + p[0].1 <= p[1].0) && parts.last().is_some_and(|p| p.0 + p.1 <= d.len()));
        (virt, phys)
    }

    /// Sizes on both sides of a 64 KiB edge, for the pixels and for the headers, names and arrays: a block is padded
    /// when a part would lie across the edge, and left alone when none does.
    #[test]
    fn nothing_lies_across_two_memory_blocks() {
        // 4 KiB a texture, and one of 12 KiB whose place among them goes by its name's hash
        let (mut whole, mut two) = (0, 0);
        for n in 10..=20 {
            for wide in ["wide_a", "wide_b", "wide_c", "wide_d", "wide_e", "wide_f"] {
                let names: Vec<String> = (0..n).map(|i| format!("t{i}")).collect();
                let mut made: Vec<Made> = names.iter().map(|n| (n.as_str(), 64, 64, b"DXT5", 1, vec![1; 0x1000])).collect();
                made.push((wide, 192, 64, b"DXT5", 1, vec![2; 0x3000]));
                let (_, phys) = in_one_block_each(&convert(&ytd(&made)).unwrap().file);
                let used = n * 0x1000 + 0x3000;
                assert!(phys == used || phys == used.next_multiple_of(0x1_0000), "0x{phys:x} for 0x{used:x}");
                whole += (phys != used) as usize;
                two += (phys == used && map_blocks(phys) == 2) as usize;
            }
        }
        assert!(whole > 0 && two > 0, "{whole} padded, {two} of two blocks");
        // one texture of 0x14000 bytes is longer than the whole 64 KiB part
        let (_, phys) = in_one_block_each(&convert(&ytd(&[("a", 320, 256, b"DXT5", 1, vec![3; 0x14000])])).unwrap().file);
        assert_eq!(phys, 0x2_0000);
        // the edge in the names (about 440 textures) and in the headers (about 540)
        let (mut under, mut whole, mut two) = (0, 0, 0);
        for n in (425..=455).chain(530..=560) {
            let names: Vec<String> = (0..n).map(|i| format!("{}{i}", "n".repeat(i % 19))).collect();
            let made: Vec<Made> = names.iter().enumerate().map(|(i, n)| (n.as_str(), 4, 4, b"DXT1", 1, if i == 0 { vec![4; 8] } else { Vec::new() })).collect();
            let (virt, _) = in_one_block_each(&convert(&ytd(&made)).unwrap().file);
            under += (virt < 0x1_0000) as usize;
            whole += (virt == 0x2_0000) as usize;
            two += (virt > 0x1_0000 && virt < 0x2_0000) as usize;
        }
        assert!(under > 0 && whole > 0 && two > 0, "{under} under the edge, {whole} padded, {two} of two blocks");
    }

    /// A header that says the file holds 1 GiB is refused before anything is inflated, so the data can be nonsense.
    #[test]
    fn a_header_that_claims_too_much_is_refused() {
        let claims = |phys: u32| {
            let head = [RSC7, YTD, 6 | 1 << 27, phys].map(u32::to_le_bytes).concat();
            format!("{:#}", convert(&[&head[..], &[0xFF; 64]].concat()).err().unwrap())
        };
        let e = claims(15 | 1 << 7);
        assert!(e.contains("says it holds 1024 MB") && e.contains("up to 512 MB"), "{e}");
        // a file with no pixels has a lower one
        let head = [RSC7, YBN, 14 | 1 << 17, 0].map(u32::to_le_bytes).concat();
        let e = blocks(&[&head[..], &[0xFF; 64]].concat()).unwrap_err().to_string();
        assert!(e.contains("of up to 64 MB"), "{e}");
        let e = convert(&resource(YBN, vec![0; 0x200], Vec::new())).err().unwrap().to_string();
        assert!(e.contains("it holds no textures"), "{e}");
        // under the limit it gets as far as the data
        let e = claims(15 | 1 << 27);
        assert!(e.contains("does not inflate"), "{e}");
    }

    /// Many textures that point at one large run stop with a plain error before the run is copied for each.
    #[test]
    fn textures_that_share_one_run_do_not_fill_the_memory() {
        let names: Vec<String> = (0..32).map(|i| format!("t{i}")).collect();
        let made: Vec<Made> = names.iter().enumerate().map(|(i, n)| (n.as_str(), 4096, 4096, b"DXT5", 1, if i == 0 { vec![0; 16 << 20] } else { Vec::new() })).collect();
        let e = convert(&ytd(&made)).err().unwrap().to_string();
        assert!(e.contains("with its texture 6 the file needs 96 MB, and it holds 16 MB"), "{e}");
        // two of them are fine
        assert_eq!(convert(&ytd(&made[..2])).unwrap().done.len(), 2);
    }

    /// Thin textures take 16 times the room in a `.ztd`: too many stop with an error before the room is made.
    #[test]
    fn textures_that_grow_too_much_are_refused() {
        let names: Vec<String> = (0..1100).map(|i| format!("t{i}")).collect();
        let made: Vec<Made> = names.iter().enumerate().map(|(i, n)| (n.as_str(), 16384, 4, b"DXT5", 1, if i == 0 { vec![0; 16 << 20] } else { Vec::new() })).collect();
        let e = convert(&ytd(&made)).err().unwrap().to_string();
        assert!(e.contains("more than 512 MB of pixels"), "{e}");
    }

    /// Colours, not only bytes: a red A8R8G8B8 and a red DXT1 and DXT5 are red as vicerpf decodes them.
    #[test]
    fn a_converted_texture_keeps_its_colours() {
        let red1 = [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0];
        let red5 = [&[255, 255, 0, 0, 0, 0, 0, 0][..], &red1].concat();
        let c = convert(&ytd(&[("a", 8, 8, &21u32.to_le_bytes(), 1, [0, 0, 255, 255].repeat(64)), ("b", 8, 8, b"DXT1", 1, red1.repeat(4)), ("c", 8, 8, b"DXT5", 1, red5.repeat(4))])).unwrap();
        for t in back(&c.file) {
            let img = texture::pixels(&t, &texture::level0(&t).unwrap()).unwrap();
            assert!(img.px.chunks_exact(4).all(|p| p == [255, 0, 0, 255]), "{}: {:?}", t.name, &img.px[..4]);
        }
    }

    /// A block format's levels go down to the last with both sides at least 4 pixels, the others are dropped and
    /// counted. So are levels past the file's end. A8R8G8B8 goes down to 1 x 1.
    #[test]
    fn levels_under_a_block_are_dropped_and_counted() {
        // GTA V stores the levels under 4 pixels as a quarter each of the one before: 4 bytes, then 1
        let kept = chain(256, 256, 16, true, 7);
        let stored = [kept.concat(), vec![0xEE; 5]].concat();
        assert_eq!(stored.len(), 87_381);
        // a texture after it, so that a level read too long would be there to read
        let c = convert(&ytd(&[("deep", 256, 256, b"DXT5", 9, stored), ("next", 64, 64, b"DXT5", 1, vec![0xDD; 0x1000])])).unwrap();
        let of = |c: &Converted, name: &str| c.done.iter().find(|t| t.name == name).map(|t| (t.levels, t.had)).unwrap();
        assert_eq!(of(&c, "deep"), (7, 9));
        assert!(texture::levels(back(&c.file).iter().find(|t| t.name == "deep").unwrap()).unwrap() == kept);
        // 512 x 64: the 32 x 4 level is the last whole one, and the next, 16 x 2, has 32 bytes and not 64
        let kept = chain(512, 64, 16, true, 5);
        let c = convert(&ytd(&[("long", 512, 64, b"DXT5", 10, [kept.concat(), vec![0xEE; 32 + 8 + 2 + 1]].concat())])).unwrap();
        assert_eq!(of(&c, "long"), (5, 10));
        assert!(texture::levels(&back(&c.file)[0]).unwrap() == kept);
        let all = chain(64, 16, 4, false, 7);
        let c = convert(&ytd(&[("argb", 64, 16, &21u32.to_le_bytes(), 7, all.concat())])).unwrap();
        assert_eq!(of(&c, "argb"), (7, 7));
        assert!(texture::levels(&back(&c.file)[0]).unwrap() == all);
        // a texture smaller than a block still has its level 0
        let c = convert(&ytd(&[("tiny", 2, 2, b"DXT1", 2, vec![7; 10])])).unwrap();
        assert_eq!(of(&c, "tiny"), (1, 2));
        // 256 x 256 DXT1 is 0x8000 bytes: with a page of just that, the second level is past the end
        let c = convert(&ytd(&[("short", 256, 256, b"DXT1", 5, chain(256, 256, 8, true, 1).concat())])).unwrap();
        assert_eq!(of(&c, "short"), (1, 5));
    }

    /// A size that is no power of two and no multiple of 4: level 0 carries over whole, and so do the levels as the
    /// test lays them out. No file of GTA V's shows how it stores the smaller ones.
    #[test]
    fn an_odd_size_carries_over() {
        let (dxt, argb) = (chain(50, 30, 16, true, 3), chain(50, 30, 4, false, 6));
        let c = convert(&ytd(&[("dxt", 50, 30, b"DXT5", 3, dxt.concat()), ("argb", 50, 30, &21u32.to_le_bytes(), 6, argb.concat())])).unwrap();
        assert!(c.left.is_empty(), "{:?}", c.left);
        for t in back(&c.file) {
            assert_eq!((t.width, t.height), (50, 30));
            assert!(texture::levels(&t).unwrap() == if t.name == "dxt" { dxt.clone() } else { argb.clone() }, "{}", t.name);
        }
    }

    /// What can't be converted is named with why, and the rest still is.
    #[test]
    fn a_texture_that_cannot_be_converted_is_named() {
        let px = || chain(16, 16, 16, true, 1).concat();
        let c = convert(&ytd(&[("good", 16, 16, b"DXT5", 1, px()), ("GOOD", 16, 16, b"DXT5", 1, px()), ("odd", 16, 16, b"ATI2", 1, px()), ("grey", 16, 16, &50u32.to_le_bytes(), 1, px())])).unwrap();
        assert_eq!(c.done.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["good"]);
        assert_eq!(c.left, [("GOOD", "another texture has its name"), ("odd", "format ATI2 is not converted yet"), ("grey", "format 50 is not converted yet")].map(|(a, b)| (a.to_string(), b.to_string())));
        // a name that is no text, in place of the last one, and one that never ends
        let mut d = ytd(&[("good", 16, 16, b"DXT5", 1, px()), ("bad", 16, 16, b"DXT5", 1, px())]);
        let (mut v, p) = blocks(&d).unwrap();
        // room for the long name: a virtual block of 0x200 << 1 bytes
        v.resize(0x400, 0);
        d[8..12].copy_from_slice(&(1u32 | 1 << 27).to_le_bytes());
        let name = v.windows(4).position(|w| w == b"bad\0").unwrap();
        for (bytes, why) in [(b"b\xFFd\0".to_vec(), "its name is not UTF-8 text"), (vec![b'x'; 300], "its name does not end within 255 bytes")] {
            let end = name + bytes.len();
            v[name..end].copy_from_slice(&bytes);
            let mut z = flate2::write::DeflateEncoder::new(d[..16].to_vec(), flate2::Compression::fast());
            z.write_all(&[&v[..], &p].concat()).unwrap();
            d = z.finish().unwrap();
            let c = convert(&d).unwrap();
            assert_eq!((c.done.len(), c.left.len(), c.left[0].1.as_str()), (1, 1, why));
        }
        let none = convert(&ytd(&[("odd", 16, 16, b"ATI2", 1, px())])).err().unwrap().to_string();
        assert!(none.contains("odd: format ATI2"), "{none}");
        // the error names a few, not all of them, and a name can't send codes to the terminal
        let names: Vec<_> = (0..9).map(|i| format!("odd\x1b{i}")).collect();
        let none = convert(&ytd(&names.iter().map(|n| (n.as_str(), 16, 16, b"DXT5", 1, px())).collect::<Vec<_>>())).err().unwrap().to_string();
        assert!(none.contains("odd?4: its name has a control character; and 4 more") && !none.contains('\x1b'), "{none}");
    }

    /// Bad files stop with a plain error and never a panic.
    #[test]
    fn a_bad_ytd_is_refused() {
        let good = ytd(&[("a", 16, 16, b"DXT5", 1, chain(16, 16, 16, true, 1).concat())]);
        let says = |d: &[u8], what: &str| {
            let e = format!("{:#}", convert(d).err().unwrap());
            assert!(e.contains(what), "{e}");
        };
        says(b"hello", "no RSC7 header");
        says(&good[..good.len() / 2], "cut short");
        let mut other = good.clone();
        other[4] = 5;
        says(&other, "version 5");
        // each byte of the inflated blocks' first part changed, one at a time
        let (v, p) = blocks(&good).unwrap();
        for i in 0..0x110 {
            let mut v = v.clone();
            v[i] ^= 0xFF;
            let mut z = flate2::write::DeflateEncoder::new(good[..16].to_vec(), flate2::Compression::fast());
            z.write_all(&[&v[..], &p].concat()).unwrap();
            let _ = convert(&z.finish().unwrap());
        }
    }

    /// A PNG is not made of more pixels than the memory has room for.
    #[test]
    fn a_texture_too_large_for_a_png_is_left_out() {
        let mut t = back(&convert(&ytd(&[("a", 16, 16, b"DXT5", 1, chain(16, 16, 16, true, 1).concat())])).unwrap().file).remove(0);
        assert!(as_png(&t).is_ok());
        for (w, h) in [(8193, 8192), (65535, 65535)] {
            (t.width, t.height) = (w, h);
            assert!(as_png(&t).unwrap_err().contains("up to 8192 x 8192"));
        }
    }

    /// A texture the list names goes to each store that has it, a new name to the vehicle store of its hash, and the store
    /// takes what was written, with its colours and alpha. The rest are listed with why.
    #[test]
    fn a_listed_texture_goes_to_its_store() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ytd-stores-{}", std::process::id()));
        let (game, out) = (dir.join("game"), dir.join("mod"));
        let store = game.join("data/ttdb/vehicles/ttdb_vehicles.ttpf");
        for f in [&store, &game.join("data/ttdb/maps/ttdb_maps_1.ttpf")] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            crate::ttpf::tests::store(f);
        }
        // blue, green, red, alpha
        let px = |n: usize| [30, 90, 200, 128].repeat(n * n);
        let argb = &21u32.to_le_bytes();
        let car = ytd(&[("Body", 64, 64, argb, 1, px(64)), ("small", 64, 64, argb, 1, px(64)), ("sign", 64, 64, argb, 1, px(64)), ("other", 64, 64, argb, 1, px(64)), ("d3", 64, 64, b"DXT3", 1, vec![0; 64 * 64])]);
        std::fs::write(dir.join("car.ytd"), &car).unwrap();
        let list = |text: &str| std::fs::write(dir.join("names.txt"), text).unwrap();
        let run = |game: &Path| print_stores(&dir.join("car.ytd"), &dir.join("names.txt"), game, &Stores::open(game), &out, false);
        let text = "# mine\n\nbody, 0000000000000001\nsmall, 0000000000000002\nsign,my_new_sign\ngone, my_gone\nd3, my_d3\n";
        list(text);
        let mut stores = Stores::open(&game);
        let (files, left) = for_stores(&car, text, &game, &stores).unwrap();
        let new = vicerpf_core::hash::name64("my_new_sign");
        assert_eq!(files.iter().map(|f| (f.path.to_string_lossy().replace('\\', "/"), f.was)).collect::<Vec<_>>(), [
            ("data/ttdb/maps/ttdb_maps_1.ttpf/0000000000000001.png".into(), Some((64, 64, 71))),
            ("data/ttdb/vehicles/ttdb_vehicles.ttpf/0000000000000001.png".into(), Some((64, 64, 71))),
            ("data/ttdb/maps/ttdb_maps_1.ttpf/0000000000000002.png".into(), Some((256, 256, 71))),
            ("data/ttdb/vehicles/ttdb_vehicles.ttpf/0000000000000002.png".into(), Some((256, 256, 71))),
            (format!("data/ttdb/vehicles/ttdb_vehicles_loose_{}_1.ttpf/{new:016x}.png", new & 1), None),
        ]);
        assert_eq!(files.iter().map(|f| f.note().split(['(', ',']).nth(1).unwrap_or("").to_string()).collect::<Vec<_>>(), ["", "", "64 x 64", "64 x 64", "no texture store has that name"]);
        assert_eq!(left.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["other", "gone", "d3"], "{left:?}");
        assert_eq!(left[2].1, "its format (DXGI 74) has no PNG form");
        // a name of the duplicates table is the texture it stands for
        let twin = vicerpf_core::hash::name64("my_twin");
        stores.duplicates(&[&b"EDUP"[..], &1u32.to_le_bytes(), &twin.to_le_bytes(), &1u64.to_le_bytes()].concat()).unwrap();
        assert!(for_stores(&car, "body, my_twin", &game, &stores).unwrap().0[0].path.ends_with("0000000000000001.png"));
        // a mistyped name is in the error
        let e = format!("{:#}", for_stores(&car, "bdoy, my_twin", &game, &stores).err().unwrap());
        assert!(e.starts_with("the list names bdoy: no texture"), "{e}");
        assert!(run(&dir.join("nowhere")).unwrap_err().to_string().contains("no texture store"));
        // when one can't be written, the ones before it are taken away
        let block = out.join("data/ttdb/vehicles");
        std::fs::create_dir_all(block.parent().unwrap()).unwrap();
        std::fs::write(&block, "").unwrap();
        assert!(run(&game).is_err() && !out.join(&files[0].path).exists());
        std::fs::remove_file(&block).unwrap();
        run(&game).unwrap();
        assert!(run(&game).unwrap_err().to_string().contains("there already"));
        let img = texture::read_png(&std::fs::read(out.join(&files[0].path)).unwrap()).unwrap();
        assert!((img.width, img.height) == (64, 64) && img.px == [200, 90, 30, 128].repeat(64 * 64));
        let st = crate::ttpf::Store::open(&store).unwrap();
        let (edits, errors) = crate::ttpf::edits(&st, &[("0000000000000001.png".into(), out.join(&files[1].path))], false);
        assert!(edits.len() == 1 && errors.is_empty(), "{errors:?}");
        for bad in ["body", "body,", "body, a, b", "body, 0000000000000001\nsign, 0000000000000001"] {
            list(bad);
            assert!(format!("{:#}", run(&game).unwrap_err()).contains("line "), "{bad}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The command writes the file once, and doesn't write over one.
    #[test]
    fn the_command_does_not_write_over_a_file() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ytd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("car.ytd"), dir.join("mod").join("car.ztd"));
        std::fs::write(&from, ytd(&[("a", 16, 16, b"DXT5", 1, chain(16, 16, 16, true, 1).concat())])).unwrap();
        assert!(print(&from, &dir.join("car.dds"), false).is_err());
        print(&from, &to, true).unwrap();
        assert_eq!(back(&std::fs::read(&to).unwrap())[0].name, "a");
        assert!(print(&from, &to, false).unwrap_err().to_string().contains("there already"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
