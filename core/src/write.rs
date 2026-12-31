//! Rebuilding archives with entries replaced or added.
//!
//! The executable holds only the decrypting direction of the TOC keys, so a rebuilt TOC is written in
//! the clear (header +0x2E = 0) and without chunk 1, which is what makes the game decrypt the rest of a
//! TOC (0x1408EC210). Entries left alone keep their stored bytes and column values; only their
//! location changes, and the arrays of the array columns (`rpf::array_field`) are copied as they are
//! with their offsets rewritten (and a `COL_BLOCKS` element's offset, which is from its value); an archive with a column that may point elsewhere into its TOC is
//! refused (`rpf::array_runs`). New contents are stored, unencrypted, in the form of the entry they
//! replace (`Form`). A replaced entry keeps every column but the cipher, the chunk table (written
//! anew) and the trailer digest (a function of the old contents; its hash is nowhere in the
//! executable, so the game never reads it). The column set stays the archive's own. Header +0x0C is
//! written as 0: it gives the length of a block after the last entry, encrypted under key 0x10000003
//! that the executable does not hold, and that block is not written. Header +0x28 is kept (it stays right while
//! the entry types are the same), and entries go in the order the game searches (`in_table_order`). The old
//! signature (chunk 6) is kept but no longer matches: the game loads the archive only with its
//! signature check off (github.com/0x000NULL/vicerpf-modloader).

use crate::exe::Exe;
use crate::rpf::{align, array_field, array_runs, block_kinds, block_with_list, chunk_word, rd16, rd32, rd64, Archive, Chunk, Header, RawValues, BLOCK_INTERIOR, BLOCK_LEN, BLOCK_MAP, COL_BOX, COL_CHUNKS, COL_CIPHER, COL_DIGEST, COL_EA2E, COL_HASH32, COL_LOC, COL_LOC_ALT, COL_LOC_RSC, COL_NAME, COL_NAMES, COL_BLOCKS, COL_PARENT, COL_TEXTURES};
use anyhow::{bail, ensure, Context, Result};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// Sets the size words of a resource location (`COL_LOC_RSC`, its first 8 bytes) for new contents of
/// `size` bytes, and returns the virtual block's size. u32[0] & 0x7FFFFFF0 = virtual block bytes,
/// u32[1] & ~0xF = physical block bytes. Bit 31 and the low bits take one value per resource type (36
/// types, 1,153,560 resources; u32[1] & 0xF eight values) and stay, as the type does. The contents do
/// not say where the virtual block ends, so a resource with a physical block takes contents of its old
/// length only, unless `virt` says it: then what follows the virtual block is the physical block, of
/// any length, and both sizes are written (a sized resource file, VicePeds' `VRES`). One without a
/// physical block (text tables) takes any length as its virtual block.
pub fn resource_words(rsc: &mut [u8], size: u64, virt: Option<u64>) -> Result<u64> {
    ensure!(rsc.len() >= 8, "a resource location of {} bytes", rsc.len());
    let (w0, w1) = (rd32(rsc, 0), rd32(rsc, 4));
    let phys = (w1 & 0xFFFF_FFF0) as u64;
    let old = (w0 & 0x7FFF_FFF0) as u64 + phys;
    let v = match virt {
        Some(v) => {
            ensure!(v <= size, "a virtual block of {v} bytes in contents of {size}");
            v
        }
        None => {
            ensure!(phys == 0 || size == old, "a resource with a physical block takes contents of its old length ({old} bytes), not {size}: where its virtual block would end is not known");
            size - phys
        }
    };
    let p = size - v;
    ensure!(v % 16 == 0 && v > 0 && v <= 0x7FFF_FFF0, "a resource's virtual block is a multiple of 16 bytes, from 16 to 0x7FFFFFF0, not {v}");
    ensure!(p % 16 == 0 && p <= 0xFFFF_FFF0, "a resource's physical block is a multiple of 16 bytes, up to 0xFFFFFFF0, not {p}");
    rsc[..4].copy_from_slice(&((w0 & 0x8000_000F) | v as u32).to_le_bytes());
    rsc[4..8].copy_from_slice(&((w1 & 0xF) | p as u32).to_le_bytes());
    Ok(v)
}

/// The 16-byte header of a loose streamed resource, from the first 8 bytes of its resource location (see
/// docs/FORMAT.md, "Loose resources"): `RSC8`, a version byte ((u32[0] & 0xF) << 4 | u32[1] & 0xF),
/// 0x1F, two zero bytes, then u32[0] and u32[1]. The game's archives build the same header (0x1428CED60).
pub fn loose_header(rsc: &[u8]) -> [u8; 16] {
    let (w0, w1) = (rd32(rsc, 0), rd32(rsc, 4));
    let mut h = [0u8; 16];
    h[..4].copy_from_slice(b"RSC8");
    h[4] = ((w0 & 0xF) << 4 | (w1 & 0xF)) as u8;
    h[5] = 0x1F;
    h[8..12].copy_from_slice(&w0.to_le_bytes());
    h[12..].copy_from_slice(&w1.to_le_bytes());
    h
}

/// A loose streamed resource: `bytes` (the decoded entry, its virtual block first) under the header of
/// the resource location `rsc` with its size words set for them (`resource_words`).
pub fn loose_resource(rsc: &[u8], bytes: &[u8], virt: Option<u64>) -> Result<Vec<u8>> {
    let mut r = rsc.to_vec();
    resource_words(&mut r, bytes.len() as u64, virt)?;
    Ok([&loose_header(&r)[..], bytes].concat())
}

/// A loose streamed resource read as the game reads it (0x1428C6A60, then 0x142A899F0): the header's
/// magic and a version byte other than 0, then the contents, whose length the size words give. Returns
/// the virtual block's size and the contents.
pub fn read_loose(file: &[u8]) -> Result<(u64, &[u8])> {
    ensure!(file.len() >= 16 && &file[..4] == b"RSC8" && file[4] != 0, "not a loose resource: no RSC8 header");
    let (virt, phys) = ((rd32(file, 8) & 0x7FFF_FFF0) as u64, (rd32(file, 12) & 0xFFFF_FFF0) as u64);
    let body = &file[16..];
    ensure!(body.len() as u64 == virt + phys, "a loose resource whose header says {} bytes, not the {} that follow it", virt + phys, body.len());
    Ok((virt, body))
}

/// New contents for the entry named `name` of type `ty` (replacing it, or added when there is none).
pub struct Change {
    pub name: u64,
    pub hash32: Option<u32>,
    pub ty: Option<u8>,
    pub bytes: Vec<u8>,
    /// store the chunks as they are, uncompressed (nested archives, mod live); a resource still gets
    /// its 16 zero bytes and its chunk table
    pub raw: bool,
    /// a resource's new virtual size, when the one who made `bytes` knows it (a converted form that grew
    /// the virtual block, or a sized resource file that gives both blocks): then a resource with a
    /// physical block takes another length, and the rest of `bytes` is its physical block, which may have
    /// another length too
    pub virt: Option<u64>,
}

const CHUNK: usize = 0x10000;

/// The zero bytes every resource of the game's archives has ahead of its chunks.
const LEAD: usize = 16;

/// How an entry's contents are stored. The game reads an entry by its kind, so new contents take the
/// form of the entry they replace: a resource stored as a file, or a sound given a chunk table, does
/// not load.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Form {
    /// as they are, without a chunk table (sounds, nested archives)
    Plain,
    /// one raw deflate stream, without a chunk table (the 161 entries whose location has the deflate
    /// flag; never given to an added entry)
    Deflate,
    /// 64 KB chunks, zlib or stored (ordinary files), under descriptors of this format: 3, or 4 in the
    /// eight nested archives of levels.rpf whose every table is of format 4, where a file
    /// larger than 64 KB is refused
    Chunks(u8),
    /// 16 zero bytes, then a chunk per piece of each memory block, zlib or stored, under descriptors of
    /// this format: 2, or 4 in those eight archives. 0 is one stored whole after the 16 bytes, with no chunk table: the
    /// PS5's archives without a chunk column have those
    Resource(u8),
}

fn form_of(e: &crate::rpf::Entry, raw: &RawValues) -> Form {
    // The game reads an entry without a chunk table as one deflate stream when the byte after the type
    // byte of its location is 1 (0x1400F62E0); it is 1 on 161 entries and 0 on the other 1,254,878.
    let deflate = raw.iter().any(|(c, v)| *c == COL_LOC && v[6] == 1 || *c == COL_LOC_ALT && v[0xF] == 1);
    if raw.iter().any(|r| r.0 == COL_LOC_RSC) {
        Form::Resource(e.chunk_fmt)
    } else if e.chunk_fmt != 0 {
        Form::Chunks(e.chunk_fmt)
    } else if deflate {
        Form::Deflate
    } else {
        Form::Plain
    }
}

/// The chunks the game's archives store a resource block of `len` bytes in: pieces of `cap` bytes,
/// then the rest's whole 64 KiB part, then what remains ([262144, 4096] for 266,240 bytes). `cap` is
/// 32 MiB under format-2 tables and 8 MiB under format-4 ones; all 1,153,560 resources of 1.0.2.1 are
/// cut so (1,139,128 under format 2, 14,432 under format 4). The game builds a resource's memory from
/// the two size words of its location alone (0x144EFC910, 0x144EFCAA0): at most four blocks, of
/// virtual & 0x7FFF0000, virtual & 0xFFF0, physical & 0xFFFF0000 and physical & 0xFFF0 bytes. It pours
/// the chunks into them in table order and starts the next block when one is full (0x1428C97C0), so
/// the chunks must fill each block exactly, and none may cross the end of a block's 64 KiB part. Pieces
/// of `cap` bytes share one block.
fn block_chunks(mut len: usize, cap: usize, out: &mut Vec<usize>) {
    while len >= cap {
        out.push(cap);
        len -= cap;
    }
    for part in [len & !0xFFFF, len & 0xFFFF] {
        if part != 0 {
            out.push(part);
        }
    }
}

/// Where the memory of a resource block of `len` bytes ends its whole 64 KiB part and the rest begins, when it
/// has both: the two get memory of their own, not one after the other, so nothing may lie across.
fn split(len: usize) -> Option<usize> {
    (len & !0xFFFF != 0 && len & 0xFFFF != 0).then_some(len & !0xFFFF)
}

/// The size to give a virtual block that grew to `len`, `pieces` (start, end) being what was put in after its old
/// end: `len` at a multiple of 16, or padded to a whole 64 KiB, which is one memory block, when it would else take
/// one more than the original (the page map has a slot for each of its blocks) or a piece would lie across two. What
/// was there before never does: its own split stays, or the new one comes after its end. Call it once, at the end
/// of an edit, with all its pieces: only the end is padded, so none of them moves, and what a call for each piece
/// would pad adds up. `orig` is the size before the edit.
pub fn grown(orig: usize, len: usize, pieces: &[(usize, usize)]) -> usize {
    let len = len.next_multiple_of(16);
    let cut = split(len).is_some_and(|s| pieces.iter().any(|p| p.0 < s && s < p.1));
    if cut || split(len).is_some() && split(orig).is_none() {
        return len.next_multiple_of(0x1_0000);
    }
    len
}

/// The first of `parts` (offset in the resource, bytes) that lies across two memory blocks of a resource of
/// `virt` bytes of virtual block and `phys` of physical, and the offset it is cut at. The game reads and writes
/// past the first block's end there: an archetype list cut so stopped it at a write to memory that was not its
/// own (2026-12-21). No part of the game's own PSO resources is.
pub fn cut_part(virt: usize, phys: usize, parts: impl IntoIterator<Item = (usize, usize)>) -> Option<(usize, usize)> {
    let cuts = [split(virt), (virt > 0 && phys > 0).then_some(virt), split(phys).map(|s| virt + s)];
    parts.into_iter().enumerate().find_map(|(i, (at, len))| cuts.iter().flatten().find(|&&c| at < c && c < at + len).map(|&c| (i, c)))
}

/// Refuses packed bytes that do not unpack (`from`) to `piece`, what went in: asked of all that is packed, before any of
/// it is written.
pub fn unpacks_to(mut from: impl std::io::Read, piece: &[u8]) -> Result<()> {
    /// what is still to come
    struct Left<'a>(&'a [u8]);
    impl Write for Left<'_> {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.strip_prefix(b).ok_or_else(|| std::io::Error::other("other bytes"))?;
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut left = Left(piece);
    std::io::copy(&mut from, &mut left).context("packed bytes do not unpack to what went in")?;
    ensure!(left.0.is_empty(), "packed bytes unpack to {} bytes less than went in", left.0.len());
    Ok(())
}

fn zlib(piece: &[u8]) -> Result<Vec<u8>> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(piece)?;
    Ok(z.finish()?)
}

/// The largest chunk zopfli is given in one go. It works on one core, and cuts what it is given into 15 blocks at most,
/// which is few for a large chunk: a texture chunk of 32 MB took 24 minutes and ended over its room, and in parts it fits
/// after 13 seconds. The text tables, up to 5,636,096 bytes a chunk, stay whole: parts make them up to 0.5% larger, and
/// there that can be what keeps an edit from fitting.
const TIGHT_WHOLE: usize = 6_000_000;

/// The size of the parts of a larger one.
const TIGHT_PART: usize = 1_000_000;

/// Zopfli's zlib, of `iterations` passes: slow, and a few percent smaller than zlib's best, which the
/// game's own chunks often are. Its 15 by default did not reach the game's size for the 3.8 MB text table
/// data.rpf/data/lang/american_final.rpf/global.zldbmt (1,347,571 bytes against 1,343,296); 60 did
/// (1,340,185, 25 s).
fn tight_zlib(piece: &[u8], iterations: u64) -> Result<Vec<u8>> {
    let o = zopfli::Options { iteration_count: std::num::NonZeroU64::new(iterations).context("no passes")?, ..Default::default() };
    if piece.len() > TIGHT_WHOLE {
        return tight_parts(piece, o);
    }
    let mut out = Vec::new();
    zopfli::compress(o, zopfli::Format::Zlib, piece, &mut out)?;
    Ok(out)
}

/// Zopfli's zlib of `piece` in parts, side by side. The bytes are the same on any number of cores.
fn tight_parts(piece: &[u8], o: zopfli::Options) -> Result<Vec<u8>> {
    tight_parts_on(part_threads(), piece, o)
}

/// `tight_parts` on `threads`, or on as many as `side_by_side` has.
fn tight_parts_on(threads: Option<&rayon::ThreadPool>, piece: &[u8], o: zopfli::Options) -> Result<Vec<u8>> {
    let parts: Vec<&[u8]> = piece.chunks(TIGHT_PART).collect();
    let one = |k: usize, part: &&[u8]| tight_part(part, o, k + 1 == parts.len());
    let packed = match threads {
        Some(threads) => threads.install(|| all_of(&parts, one))?,
        None => side_by_side(&parts, one)?,
    };
    let sum = adler32(piece).to_be_bytes();
    Ok([&[0x78, 0xDA][..], &packed.concat(), &sum].concat())
}

/// The threads the parts of large chunks are packed on: half of the processor's, up to eight, and the same ones for every
/// chunk, so that several at a time don't take more memory than one. None where that is no more than `side_by_side` has.
fn part_threads() -> Option<&'static rayon::ThreadPool> {
    static THREADS: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    let make = || {
        let n = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).min(8);
        (n > 4).then(|| rayon::ThreadPoolBuilder::new().num_threads(n).build().ok()).flatten()
    };
    THREADS.get_or_init(make).as_ref()
}

/// One part of a deflate stream, packed without a look at the part before it. All but the last end on a whole byte, so that
/// the next can follow: their last byte is a stored block of its own. An empty one would do too, but the game's own chunks
/// have stored blocks and no empty ones.
fn tight_part(part: &[u8], o: zopfli::Options, last: bool) -> Result<Vec<u8>> {
    let mut e = zopfli::DeflateEncoder::new(o, zopfli::BlockType::Dynamic, Vec::new());
    if last {
        e.write_all(part)?;
        return Ok(e.finish()?);
    }
    let (end, part) = part.split_last().context("an empty part")?;
    e.write_all(part)?;
    // nothing more makes an empty final block, the bits 1 1 0 and seven 0. Without its two 1 it is the head of a stored
    // block that is not the final one.
    let _ = e.write(&[])?;
    let mut z = e.finish()?;
    let at = z.iter().rposition(|b| *b != 0).context("nothing packed")? * 8;
    let head = at + 7 - z[at / 8].leading_zeros() as usize - 1;
    for bit in [head, head + 1] {
        z[bit / 8] &= !(1 << (bit % 8));
    }
    z.resize((head + 3).div_ceil(8), 0);
    // its length, 1, and the same with every bit turned over
    z.extend_from_slice(&[1, 0, 0xFE, 0xFF, *end]);
    Ok(z)
}

/// The checksum at the end of a zlib stream.
fn adler32(b: &[u8]) -> u32 {
    let (mut one, mut two) = (1u32, 0u32);
    // so many bytes at most before the sums could pass 32 bits
    for part in b.chunks(5552) {
        for x in part {
            one += *x as u32;
            two += one;
        }
        (one, two) = (one % 65521, two % 65521);
    }
    two << 16 | one
}

/// The passes `tight_zlib` is asked for in turn, until a changed chunk fits where the old one was. One pass saves
/// nearly as much as 15, in less than half the time.
const PASSES: [u64; 3] = [1, 15, 100];

/// How far over its room a chunk may still be after 15 passes for the 100 to be tried: one part in this many (2%).
/// Measured on 204 changed chunks of the game's files that 15 passes did not fit: 100 passes took at most 1.26% more off
/// the text tables, where all 50 then fit. None of the 40 that were further off than this would have fit. The most they
/// took off anything else over 4 KB, in any run, is 0.42%.
const LAST_PASSES_REACH: usize = 50;

/// The same in bytes for a small chunk, where a few bytes are a large share and 100 passes take no time.
const LAST_PASSES_REACH_BYTES: usize = 64;

/// The same for a chunk over `TIGHT_WHOLE` bytes, where 100 passes take minutes: one part in this many (1%).
/// Measured on 25 changed chunks of the game's textures and models, 6.3 to 33.6 MB, that 15 passes in parts did not fit:
/// 100 passes took at most 0.05% more off, and none of the 25 fit with them.
const LAST_PASSES_REACH_LARGE: usize = 100;

/// How many bytes over `room` a chunk of `len` may be after 15 passes for the 100 to be tried. A large one that is stored at
/// 95% of its size or more was not measured, so it goes by the 2%. Ordinary files have chunks of 64 KB, never a large one.
fn last_reach(len: usize, room: usize) -> usize {
    let large = len > TIGHT_WHOLE && room < len / 100 * 95;
    (room / if large { LAST_PASSES_REACH_LARGE } else { LAST_PASSES_REACH }).max(LAST_PASSES_REACH_BYTES)
}

/// `piece` packed with the fewest passes that fit `room` bytes. When none does, the smallest that was tried, which is
/// then larger than `room`. A chunk that was packed in parts and does not fit is not tried in one go: that was
/// larger, by up to 3.6%, for all of the 25 chunks over `TIGHT_WHOLE` that missed in parts (`LAST_PASSES_REACH_LARGE`).
fn zlib_for(piece: &[u8], room: usize) -> Result<Vec<u8>> {
    let reach = last_reach(piece.len(), room);
    let mut z = zlib(piece)?;
    for n in PASSES {
        if z.len() <= room || n == PASSES[2] && z.len() > room + reach {
            break;
        }
        z = tight_zlib(piece, n)?;
    }
    Ok(z)
}

/// A chunk's codec and stored bytes: zlib (3) when `compress` and that is smaller, else the bytes as
/// they are (0), which is how the game's own archives choose for files and resources alike.
fn pack(piece: &[u8], compress: bool) -> Result<(u8, Vec<u8>)> {
    if compress {
        let z = zlib(piece)?;
        if z.len() < piece.len() {
            unpacks_to(flate2::read::ZlibDecoder::new(&z[..]), piece)?;
            return Ok((3, z));
        }
    }
    Ok((0, piece.to_vec()))
}

/// What `f` makes of each of `items`, in their order, up to four at a time. The first in that order that fails gives the
/// error, as one after the other would, and those after it that have not started are left.
fn side_by_side<T: Sync, R: Send>(items: &[T], f: impl Fn(usize, &T) -> Result<R> + Sync) -> Result<Vec<R>> {
    if items.len() < 2 {
        return items.iter().enumerate().map(|(k, t)| f(k, t)).collect();
    }
    // items inside an item stay on the same four
    let four = (rayon::current_num_threads() > 4).then(|| rayon::ThreadPoolBuilder::new().num_threads(4).build());
    match four {
        Some(Ok(four)) => four.install(|| all_of(items, &f)),
        _ => all_of(items, &f),
    }
}

/// `side_by_side` on as many threads as there are where it is called.
fn all_of<T: Sync, R: Send>(items: &[T], f: impl Fn(usize, &T) -> Result<R> + Sync) -> Result<Vec<R>> {
    let failed = AtomicUsize::new(usize::MAX);
    let one = |(k, t)| {
        if k > failed.load(Ordering::Relaxed) {
            return None;
        }
        Some(f(k, t).inspect_err(|_| {
            failed.fetch_min(k, Ordering::Relaxed);
        }))
    };
    // one at a time to each thread: a piece can take seconds and the next one nothing
    let made: Vec<Option<Result<R>>> = items.par_iter().enumerate().with_max_len(1).map(one).collect();
    made.into_iter().map(|r| r.context("left after a piece that failed")?).collect()
}

/// `pack` of each of `pieces`, given to `put` in order. At most 64 MB of them are held packed at a time (always one).
fn pack_all(pieces: &[&[u8]], compress: bool, mut put: impl FnMut(&[u8], u8, &[u8]) -> Result<()>) -> Result<()> {
    let mut rest = pieces;
    while !rest.is_empty() {
        let mut held = 0;
        // (stored as they are there is nothing to do side by side)
        let n = if compress { rest.iter().take_while(|p| { held += p.len(); held <= 64 << 20 }).count().max(1) } else { 1 };
        let (now, later) = rest.split_at(n);
        for (piece, (codec, data)) in now.iter().zip(side_by_side(now, |_, p| pack(p, compress))?) {
            put(piece, codec, &data)?;
        }
        rest = later;
    }
    Ok(())
}

/// Appends a chunk's stored bytes (padded to 16) to `out`, whose first `lead` bytes come before the
/// chunks, and its descriptor to `table`.
fn push_chunk(out: &mut Vec<u8>, lead: usize, table: &mut Vec<u64>, data: &[u8], size: usize, codec: u8, fmt: u8) -> Result<()> {
    let pad = align(data.len(), 16) - data.len();
    table.push(chunk_word(&Chunk { stored: data.len() as u32, pad: pad as u32, size: size as u32, codec }, fmt, (out.len() - lead) as u64)?);
    out.extend_from_slice(data);
    out.resize(out.len() + pad, 0);
    Ok(())
}

/// `bytes` as the game's archives hold an ordinary file: 64 KB chunks (`pack`) under descriptors of
/// format `fmt` (0x14550DB40). Without `compress` the stored bytes are the contents themselves, padded
/// to 16.
fn file_chunks(bytes: &[u8], fmt: u8, compress: bool) -> Result<(Vec<u8>, Vec<u64>)> {
    // shortcut: every file under a format-4 table in 1.0.2.1 (56 of them) is one chunk, so how the game
    // cuts a larger one there is not known; such a file is refused, not guessed at
    ensure!(fmt == 3 || bytes.len() <= CHUNK, "a file of {} bytes under a format-{fmt} chunk table: more than one chunk is not seen in the game's archives", bytes.len());
    let (mut out, mut table) = (Vec::new(), Vec::new());
    let pieces: Vec<&[u8]> = bytes.chunks(CHUNK).collect();
    pack_all(&pieces, compress, |piece, codec, data| push_chunk(&mut out, 0, &mut table, data, piece.len(), codec, fmt))?;
    Ok((out, table))
}

/// `bytes` (a resource whose virtual block is its first `virt` bytes) as the game's archives hold a
/// resource: 16 zero bytes, then one chunk (`pack`) per piece of each block (`block_chunks`), the
/// virtual block first, under descriptors of format `fmt` (2 or 4). Every resource of the game's
/// archives is stored so; the game's DirectStorage requests for a resource start 16 bytes into it, so
/// one stored without those bytes is read 16 bytes late. Without `compress` the contents follow the
/// 16 bytes as they are.
fn resource_chunks(bytes: &[u8], virt: usize, fmt: u8, compress: bool) -> Result<(Vec<u8>, Vec<u64>)> {
    ensure!(virt <= bytes.len(), "virtual block past the resource's end");
    let cap = match fmt {
        2 => 0x200_0000,
        4 => 0x80_0000,
        _ => bail!("a resource under a format-{fmt} chunk table"),
    };
    let mut sizes = Vec::new();
    block_chunks(virt, cap, &mut sizes);
    block_chunks(bytes.len() - virt, cap, &mut sizes);
    let (mut out, mut table, mut at) = (vec![0u8; LEAD], Vec::new(), 0);
    let mut pieces = Vec::new();
    for n in sizes {
        pieces.push(&bytes[at..at + n]);
        at += n;
    }
    pack_all(&pieces, compress, |piece, codec, data| push_chunk(&mut out, LEAD, &mut table, data, piece.len(), codec, fmt))?;
    Ok((out, table))
}

/// The stored bytes `Change::raw` gives contents: the contents as they are, padded to 16, after 16
/// zero bytes for a resource (`virt` > 0: the bytes of its virtual block, which like the physical
/// block is a multiple of 16). `mod live` writes them over the entry when a file changes.
pub fn raw_stored(bytes: &[u8], virt: u64) -> Result<Vec<u8>> {
    let lead = if virt > 0 { LEAD } else { 0 };
    ensure!(virt == 0 || virt as usize <= bytes.len() && virt % 16 == 0 && bytes.len() % 16 == 0, "a resource of {} bytes with a virtual block of {virt}", bytes.len());
    let mut b = vec![0u8; lead];
    b.extend_from_slice(bytes);
    b.resize(align(b.len(), 16), 0);
    Ok(b)
}

struct Item {
    raw: RawValues,
    /// the original entry's stored bytes (offset, length in the archive), or new stored bytes
    src: Result<(u64, u64), Vec<u8>>,
    size: u64,
    ty: Option<u8>,
    align: u64,
}

/// Whether `rebuild` would write `a` with `changes`: everything it does but write the data, so its
/// refusals show without copying the archive.
pub fn check(exe: &Exe, a: &Archive, changes: Vec<Change>) -> Result<()> {
    plan(exe, a, changes).map(|_| ())
}

/// What the table of an archive says of a map (`.zmap`): the game reads it there before it opens the file.
#[derive(Clone, PartialEq, Debug)]
pub struct MapRow {
    /// the block of its boxes (`BLOCK_MAP`) and its list; not read when the archive has no column for it
    pub map: Vec<u8>,
    /// the block of the interior it places (`BLOCK_INTERIOR`) and its list: without it the game gives that interior no collision
    pub interior: Option<Vec<u8>>,
    /// the joaats of the type files it uses (`COL_EA2E`)
    pub types: Vec<u32>,
    /// the joaat of the map it belongs to (`COL_PARENT`)
    pub parent: u32,
}

/// Entries taken out of an archive, and entries given another name, by (name, type): a renamed entry keeps its
/// contents and its other columns, and takes the new 64-bit name and, where the archive has the column, the
/// joaat of the new name.
#[derive(Default, Clone)]
pub struct Edits {
    pub delete: Vec<(u64, Option<u8>)>,
    pub rename: Vec<((u64, Option<u8>), u64, Option<u32>)>,
    /// The texture lists (`COL_TEXTURES`) of entries, by the name and type they are written under: 64-bit hashes,
    /// in any order. Every other entry keeps its list.
    pub textures: Vec<((u64, Option<u8>), Vec<u64>)>,
    /// An added entry and the archive's own entry of the same type whose other columns it takes (a model's texture
    /// list and the four floats of 0xD07A10F04686160D).
    pub like: Vec<((u64, Option<u8>), (u64, Option<u8>))>,
    /// What the table says of added maps. It comes before what `like` gives for those columns.
    pub maps: Vec<((u64, Option<u8>), MapRow)>,
}

impl Edits {
    pub fn is_empty(&self) -> bool {
        self.delete.is_empty() && self.rename.is_empty() && self.textures.is_empty() && self.like.is_empty() && self.maps.is_empty()
    }
}

/// `check` with `edits`.
pub fn check_edits(exe: &Exe, a: &Archive, changes: Vec<Change>, edits: &Edits) -> Result<()> {
    plan_edits(exe, a, changes, edits).map(|_| ())
}

/// The new TOC of `a` with `changes`, its items and where each goes.
fn plan(exe: &Exe, a: &Archive, changes: Vec<Change>) -> Result<(Vec<u8>, Vec<Item>, Vec<u64>)> {
    plan_edits(exe, a, changes, &Edits::default())
}

fn plan_edits(exe: &Exe, a: &Archive, changes: Vec<Change>, edits: &Edits) -> Result<(Vec<u8>, Vec<Item>, Vec<u64>)> {
    // a key without a type is for the entry without one, or, where the name has none, for all of its entries
    let untyped: std::collections::HashSet<u64> = a.entries.iter().filter(|e| e.ty.is_none()).map(|e| e.name).collect();
    let hit = |k: &(u64, Option<u8>), e: &crate::rpf::Entry| k.0 == e.name && (k.1 == e.ty || (k.1.is_none() && !untyped.contains(&k.0)));
    for k in edits.delete.iter().chain(edits.rename.iter().map(|r| &r.0)) {
        ensure!(a.entries.iter().any(|e| hit(k, e)), "{}: entry {:016x} is not in it", a.label, k.0);
    }
    for new in edits.like.iter().map(|l| &l.0).chain(edits.maps.iter().map(|m| &m.0)) {
        ensure!(changes.iter().any(|c| (c.name, c.ty) == *new) && !a.entries.iter().any(|e| hit(new, e)), "{}: entry {:016x} is not an added one, so it has columns of its own", a.label, new.0);
    }
    for r in &edits.rename {
        ensure!(!a.entries.iter().any(|e| e.name == r.1) && !changes.iter().any(|c| c.name == r.1), "{}: entry {:016x} cannot take the name {:016x}: another entry has it", a.label, r.0 .0, r.1);
    }
    let mut taken = std::collections::HashSet::new();
    for e in &a.entries {
        if let Some(r) = edits.rename.iter().find(|r| hit(&r.0, e)) {
            ensure!(taken.insert((r.1, e.ty)), "{}: two entries cannot both take the name {:016x}", a.label, r.1);
        }
    }
    let (mut toc, raws) = a.raw_toc(exe)?;
    let mut runs = array_runs(&a.header, &toc).with_context(|| format!("{}: its table of contents cannot be rewritten", a.label))?;
    let has = |c: u64| a.columns.iter().any(|x| x.0 == c);
    ensure!(has(COL_NAME), "{}: no name column", a.label);
    if let Some(c) = a.columns.iter().find(|c| c.0 == COL_BOX && c.2 != 28) {
        ensure!(changes.iter().all(|c| c.ty != Some(TYPE_BOUNDS)), "{}: its box column has {} bytes an entry, not the game's 28, so no .zbn goes in", a.label, c.2);
    }

    // A change replaces the entry of its name and type: two entries of an archive may share a name hash
    // (6,705 entries share one with an earlier entry, none also its type). A change without a type (a
    // name without one of the executable's extensions) also replaces the entry of its name whose type
    // has no extension (types 64 to 115 when the executable's second table is not found), and that
    // entry keeps its type.
    let extless = |e: &crate::rpf::Entry| e.ty.is_some_and(|t| exe.ext(t).is_none());
    let changed: std::collections::HashSet<(u64, Option<u8>)> = changes.iter().map(|c| (c.name, c.ty)).collect();
    let mut by_name: HashMap<(u64, Option<u8>), Change> = changes.into_iter().map(|c| ((c.name, c.ty), c)).collect();
    let mut picked: Vec<Option<Change>> = a.entries.iter().map(|e| by_name.remove(&(e.name, e.ty))).collect();
    for (i, e) in a.entries.iter().enumerate() {
        if picked[i].is_none() && extless(e) {
            if let Some(mut c) = by_name.remove(&(e.name, None)) {
                let twin = a.entries.iter().enumerate().any(|(k, x)| k != i && x.name == e.name && picked[k].is_none() && extless(x));
                ensure!(!twin, "{}: entry {:016x}: two entries of this name have types without an extension, and which one is meant is not known", a.label, e.name);
                c.ty = e.ty;
                picked[i] = Some(c);
            }
        }
    }
    let starts: Vec<(u64, usize, usize)> = raws.iter().flatten().filter_map(|(c, v)| Some((*c, rd32(v, array_field(*c)?) as usize, array_len(*c, v)))).collect();
    let mut items = Vec::new();
    let mut likes = HashMap::new();
    for (new, old) in &edits.like {
        let i = a.entries.iter().position(|e| hit(old, e)).with_context(|| format!("{}: entry {:016x}, whose columns {:016x} takes, is not in it", a.label, old.0, new.0))?;
        ensure!(a.entries[i].ty == new.1, "{}: entry {:016x} takes the columns of an entry of another type", a.label, new.0);
        likes.insert(*new, (raws[i].clone(), form_of(&a.entries[i], &raws[i])));
    }
    // a resource location per type, from the archive's own entries: an added resource takes its flags,
    // which are one value per resource type
    let rsc_of: HashMap<Option<u8>, Vec<u8>> = a.entries.iter().zip(&raws).filter_map(|(e, r)| Some((e.ty, r.iter().find(|x| x.0 == COL_LOC_RSC)?.1.clone()))).collect();
    // how the archive stores each type (entries taken out count too: a new archive made from this one stores as it does): its first file form, else Resource when all are resources
    let mut typed: HashMap<Option<u8>, Form> = HashMap::new();
    // the first entry of each type stored without a chunk table, not a resource: an added one starts with as many zeros
    let mut whole: HashMap<Option<u8>, (&crate::rpf::Entry, Form)> = HashMap::new();
    let chunk4 = a.entries.iter().any(|e| e.chunk_fmt == 4);
    for ((e, mut raw), c) in a.entries.iter().zip(raws).zip(picked) {
        let align = (1u64 << e.offset.trailing_zeros().min(16)).max(16);
        let form = form_of(e, &raw);
        let f = typed.entry(e.ty).or_insert(form);
        if matches!(f, Form::Resource(_)) {
            *f = form;
        }
        if matches!(form, Form::Plain | Form::Deflate) {
            whole.entry(e.ty).or_insert((e, form));
        }
        if edits.delete.iter().any(|k| hit(k, e)) {
            ensure!(c.is_none(), "{}: entry {:016x} is both replaced and taken out", a.label, e.name);
            continue;
        }
        if let Some(r) = edits.rename.iter().find(|r| hit(&r.0, e)) {
            for v in raw.iter_mut() {
                match v.0 {
                    COL_NAME => v.1 = r.1.to_le_bytes().to_vec(),
                    COL_HASH32 => v.1 = r.2.context("a renamed entry's joaat is not known")?.to_le_bytes().to_vec(),
                    _ => {}
                }
            }
        }
        match c {
            None => items.push(Item { raw, src: Ok((e.offset, e.stored)), size: e.size, ty: e.ty, align }),
            Some(c) => {
                let form = collision_row(&mut raw, &c, form, chunk4, &has).with_context(|| format!("{}: entry {:016x}", a.label, e.name))?;
                ensure!(c.virt.is_none() || matches!(form, Form::Resource(_)), "{}: entry {:016x} is stored as an ordinary file, not as a resource: give the plain file, without an RSC8 or VRES header", a.label, e.name);
                let item = new_item(raw, c, form, &has, align).and_then(|it| behind_zeros(it, form, a, Some((e, form))));
                items.push(item.with_context(|| format!("{}: entry {:016x}", a.label, e.name))?)
            }
        }
    }
    let mut added: Vec<Change> = by_name.into_values().collect();
    added.sort_by_key(|c| (c.hash32.unwrap_or(0), c.name, c.ty));
    let chunked = Form::Chunks(if chunk4 { 4 } else { 3 });
    for c in added {
        let name = c.name;
        let bounds = c.ty == Some(TYPE_BOUNDS); // collision_row gives it its form and location
        let old = match edits.like.iter().find(|l| l.0 == (c.name, c.ty)) {
            Some(l) => a.entries.iter().find(|e| hit(&l.1, e)).zip(likes.get(&l.0).map(|x| x.1)),
            None => whole.get(&c.ty).copied(),
        };
        let like = likes.remove(&(c.name, c.ty));
        let ext = || c.ty.map_or("untyped".into(), |t| exe.ext(t).map_or(format!("type {t}"), |x| format!(".{x}")));
        let form = match typed.get(&c.ty) {
            _ if bounds => Form::Plain,
            // given as a resource and like one: stored as that one is, also where another of the type is a file
            _ if c.virt.is_some() && matches!(like, Some((_, Form::Resource(_)))) => like.as_ref().unwrap().1,
            _ if matches!(like, Some((_, Form::Plain | Form::Chunks(_)))) => like.as_ref().unwrap().1,
            // without a chunk column a file is stored whole, and so is a resource (below), as in a PS5 archive of .pkit files
            f if c.ty == Some(0) || !has(COL_CHUNKS) && !matches!(f, Some(Form::Resource(_))) => Form::Plain,
            // never a deflate stream: the game goes by the flag in the location, which is a new one here and has it 0
            _ if matches!(like, Some((_, Form::Deflate))) => chunked,
            // a resource takes the location of one of its type (its flags are one value per type), with the
            // sizes set from its contents: all of them for one with no physical block (text tables); one with a
            // physical block needs its blocks' split, which a sized or loose resource file gives (`virt`)
            Some(f @ Form::Resource(_)) if c.virt.is_some() || rsc_of.get(&c.ty).is_some_and(|t| rd32(t, 4) & 0xFFFF_FFF0 == 0) => *f,
            Some(Form::Resource(_)) => {
                bail!("{}: entry {name:016x} cannot be added as a whole file: every {} entry in it is a resource with a physical block, so give it as a loose resource (RSC8, as `cat --loose` writes it) or a sized resource file (VRES), which say where its virtual block ends", a.label, ext())
            }
            // never a deflate stream: the archive's own chunk table format instead
            Some(Form::Deflate) | None => chunked,
            Some(f) => *f,
        };
        // only a resource's location keeps where its virtual block ends
        ensure!(bounds || c.virt.is_none() || matches!(form, Form::Resource(_)), "{}: entry {name:016x} is given as a resource (RSC8 or VRES), but {}: add it to an archive that has {} resources, or give the plain file without the header", a.label, if like.is_some() { "the entry it is like is an ordinary file" } else { "the archive stores no entry of its type as one" }, ext());
        let mut raw: RawValues = vec![(COL_NAME, c.name.to_le_bytes().to_vec())];
        if let (true, Some(h32)) = (has(COL_HASH32), c.hash32) {
            raw.push((COL_HASH32, h32.to_le_bytes().to_vec()));
        }
        // a location record of the archive's own kind; its fields are filled in at layout
        let loc = if bounds {
            (COL_LOC_RSC, BOUNDS_LOC.to_vec())
        } else if matches!(form, Form::Resource(_)) {
            (COL_LOC_RSC, rsc_of[&c.ty].clone())
        } else if has(COL_LOC) { (COL_LOC, vec![0; 24]) } else if has(COL_LOC_ALT) { (COL_LOC_ALT, vec![0; 16]) } else { bail!("{}: entry {name:016x} cannot be added: the archive has only resource locations", a.label) };
        raw.push(loc);
        let own_row = edits.maps.iter().any(|m| m.0 == (c.name, c.ty));
        for v in like.into_iter().flat_map(|l| l.0) {
            if own_row && matches!(v.0, COL_BLOCKS | COL_EA2E | COL_PARENT) {
                continue; // `map_rows` gives it its own
            }
            // the 32-bit name hash is the entry's own: one named by its hash alone has none to give; so is a room's list of
            // its collision (`name_lists`)
            if !raw.iter().any(|r| r.0 == v.0) && !matches!(v.0, COL_HASH32 | COL_NAMES | COL_LOC | COL_LOC_ALT | COL_LOC_RSC) {
                raw.push(v);
            }
        }
        let form = collision_row(&mut raw, &c, form, chunk4, &has).with_context(|| format!("{}: entry {name:016x}", a.label))?;
        let item = new_item(raw, c, form, &has, 0x1000).and_then(|it| behind_zeros(it, form, a, old));
        items.push(item.with_context(|| format!("{}: entry {name:016x}", a.label))?);
    }
    in_table_order(exe, &mut items);
    let hashes = set_textures(a, &toc, &mut items, &edits.textures).with_context(|| format!("{}: a model's texture list", a.label))?;
    if hashes.is_some() {
        runs.retain(|r| r.0 != COL_TEXTURES); // written anew
    }
    if !edits.delete.is_empty() {
        let kinds = block_kinds(&a.header, &toc)?;
        drop_arrays(&mut toc, &kinds, &mut items, &mut runs, starts).with_context(|| a.label.clone())?;
    }
    // after `drop_arrays`: a new list is not in the old table yet
    name_lists(&mut items, &changed, &has).with_context(|| a.label.clone())?;
    if !edits.maps.is_empty() {
        map_rows(&block_kinds(&a.header, &toc)?, &mut items, &edits.maps, &has).with_context(|| a.label.clone())?;
    }
    let (toc_bytes, offsets) = lay_out(&toc, &a.header, &items, &runs, hashes.as_deref())?;
    Ok((toc_bytes, items, offsets))
}

/// How many bytes the array of an array column's value `v` has: `count >> 29` bytes an element, or where that is 0 the
/// size measured in the game's archives.
fn array_len(col: u64, v: &[u8]) -> usize {
    if col == crate::rpf::COL_EA2E {
        return rd32(v, 8) as usize * 4;
    }
    let n = rd32(v, 4);
    let size = match (n >> 29, col) { (0, 0x14BB_5EE5_D9F2_9CA6) => 8, (0, _) => 4, (s, _) => s };
    (n & 0x1FFF_FFFF) as usize * size as usize
}

/// Takes the arrays of entries taken out from the runs `lay_out` copies: the ones still used move up in `toc`, to a place
/// of the same alignment. Left in, they would be data no value points at, and the archive written could not be rebuilt
/// (`array_runs`). `starts` is every array of the archive (column, place, length); arrays that share bytes move as one.
/// The arrays of `COL_BLOCKS` have blocks in the run too, so each one still used is taken out of it and written as a new one,
/// each block with its list. `kinds` are the kinds of block of the archive (`block_kinds`).
fn drop_arrays(toc: &mut [u8], kinds: &[u64], items: &mut [Item], runs: &mut Vec<(u64, usize, usize)>, mut starts: Vec<(u64, usize, usize)>) -> Result<()> {
    if runs.iter().any(|r| r.0 == COL_BLOCKS) {
        // what the new ones may come to: a broken table can name the same bytes any number of times, and a good one
        // holds equal ones once
        let mut left = runs.iter().filter(|r| r.0 == COL_BLOCKS).map(|r| r.2 - r.1).sum::<usize>().saturating_mul(16).max(64 << 20);
        for it in items.iter_mut() {
            let Some(i) = it.raw.iter().position(|r| r.0 == COL_BLOCKS) else { continue };
            // the places of the array and of the value (`Archive::raw_toc`): the blocks are at offsets from the value
            let v = &it.raw[i].1;
            let (at, n, value) = (rd32(v, 0) as usize, rd32(v, 4) as usize, rd32(v, 8) as usize);
            let elements = toc.get(at..at + 12 * n).context("an array of blocks runs past the table")?;
            let mut blocks: Vec<(u32, &[u8])> = Vec::with_capacity(n);
            for e in elements.chunks_exact(12) {
                let (b, len) = (value + rd32(e, 4) as usize, rd32(e, 8) as usize);
                let kind = *kinds.get(rd32(e, 0) as usize).context("a block of a kind the table doesn't name")?;
                let b = block_with_list(toc, kind, b, len)?;
                left = left.checked_sub(12 + b.len()).context("the blocks of its entries are far more than its table holds")?;
                blocks.push((rd32(e, 0), b));
            }
            let v = blocks_value(&blocks);
            if n == 0 {
                it.raw.remove(i);
            } else {
                it.raw[i].1 = v;
            }
        }
        runs.retain(|r| r.0 != COL_BLOCKS);
    }
    starts.sort_unstable();
    runs.retain_mut(|(col, start, end)| {
        let k = array_field(*col).unwrap_or(0);
        let used: HashSet<usize> = items.iter().flat_map(|it| &it.raw).filter(|r| r.0 == *col).map(|r| rd32(&r.1, k) as usize).collect();
        // the arrays in groups that share bytes: where each group ends, and its arrays' places
        let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
        for &(_, s, len) in starts.iter().filter(|s| s.0 == *col) {
            match groups.last_mut() {
                Some((e, g)) if s < *e || g.last() == Some(&s) => {
                    *e = (*e).max(s + len);
                    g.push(s);
                }
                _ => groups.push((s + len, vec![s])),
            }
        }
        let old = toc[*start..*end].to_vec();
        let mut at = *start;
        let mut moved = HashMap::new();
        for (i, (_, g)) in groups.iter().enumerate() {
            // from the first one still used, as nothing may lie before a run's first array, up to the next group
            let Some(j) = g.iter().position(|s| used.contains(s)) else { continue };
            let s = g[j];
            let e = groups.get(i + 1).map_or(*end, |n| n.1[0]);
            let to = at + (s - at) % 16;
            toc[at..to].fill(0);
            toc[to..to + e - s].copy_from_slice(&old[s - *start..e - *start]);
            moved.extend(g[j..].iter().map(|x| (*x, to + x - s)));
            at = to + e - s;
        }
        for (_, v) in items.iter_mut().flat_map(|it| &mut it.raw).filter(|r| r.0 == *col) {
            let to = moved[&(rd32(v, k) as usize)] as u32;
            v[k..k + 4].copy_from_slice(&to.to_le_bytes());
        }
        *end = at;
        at > *start
    });
    Ok(())
}

/// Gives `items` the texture lists of `lists`. The lists are indices into chunk 4's sorted hashes, so new hashes move
/// the others' places: then every item's list is written anew, its elements after its value (as a chunk value has its
/// table), and the new chunk 4 comes back. None, and nothing changed, without lists.
fn set_textures(a: &Archive, toc: &[u8], items: &mut [Item], lists: &[((u64, Option<u8>), Vec<u64>)]) -> Result<Option<Vec<u64>>> {
    if lists.is_empty() {
        return Ok(None);
    }
    ensure!(a.columns.iter().any(|c| c.0 == COL_TEXTURES), "the archive has no column for them ({COL_TEXTURES:016x})");
    let old = crate::rpf::texture_hashes(&a.header, toc)?.context("the archive has no texture hashes (chunk 4)")?;
    let mut all: Vec<u64> = old.iter().chain(lists.iter().flat_map(|l| &l.1)).copied().collect();
    all.sort_unstable();
    all.dedup();
    // one byte an element up to 256 hashes, else two, as on every list of 1.0.2.1 (76,674 and 164,535)
    let w = if all.len() <= 256 { 1 } else { 2 };
    ensure!(all.len() <= 0x10000, "more than 65,536 textures");
    let mut left: Vec<_> = lists.iter().collect();
    for it in items {
        let name = it.raw.iter().find(|r| r.0 == COL_NAME).map_or(0, |r| rd64(&r.1, 0));
        let had = it.raw.iter().position(|r| r.0 == COL_TEXTURES).map(|i| it.raw.remove(i).1);
        let mut list = match left.iter().position(|l| l.0 == (name, it.ty)) {
            Some(i) => left.swap_remove(i).1.clone(),
            None => match had {
                Some(v) => crate::rpf::texture_indices(toc, &v)?.into_iter().map(|i| old.get(i).copied().context("an index past chunk 4")).collect::<Result<_>>()?,
                None => continue,
            },
        };
        list.sort_unstable();
        list.dedup();
        if list.is_empty() {
            continue; // no entry of 1.0.2.1 has an empty list
        }
        let mut v = vec![0u8; 4];
        v.extend((list.len() as u32 | (w as u32) << 29).to_le_bytes());
        for h in &list {
            v.extend(&(all.binary_search(h).unwrap() as u16).to_le_bytes()[..w]);
        }
        it.raw.push((COL_TEXTURES, v));
    }
    if let Some(l) = left.first() {
        bail!("entry {:016x} is not written, so it can't take one", l.0 .0);
    }
    Ok(Some(all))
}

/// The extensions, without the platform's letter, of the types whose entries never have a joaat: none of the
/// game's 4,373 archives gives one to an entry of these types, and every other entry has one.
const NO_JOAAT: [&str; 14] = ["ascd", "bdd", "bdr", "bft", "bn", "dd", "dr", "ft", "map", "nv", "sm", "sp", "td", "vert"];

/// Whether an entry of type `ty` is found by its 64-bit name alone and has no joaat (`NO_JOAAT`, and nested archives).
pub fn no_joaat(exe: &Exe, ty: Option<u8>) -> bool {
    ty == Some(0) || ty.and_then(|t| exe.ext(t)).is_some_and(|x| x.is_char_boundary(1) && NO_JOAAT.contains(&&x[1..]))
}

/// The places in `changes` of the new entries the game looks up by joaat, when `a` has no column for it: an entry added
/// there is stored without one, so that search doesn't find it.
pub fn without_joaat(exe: &Exe, a: &Archive, changes: &[Change]) -> Vec<usize> {
    if a.columns.iter().any(|c| c.0 == COL_HASH32) {
        return Vec::new();
    }
    let new = |c: &Change| !a.entries.iter().any(|e| (e.name, e.ty) == (c.name, c.ty));
    changes.iter().enumerate().filter(|(_, c)| !no_joaat(exe, c.ty) && new(c)).map(|(i, _)| i).collect()
}

/// Puts `items` in the order the game searches: by joaat, those without one first and by their 64-bit name. It looks an
/// entry up with a binary search (0x14056EC70, 0x14056F130), so one out of its place isn't found.
fn in_table_order(exe: &Exe, items: &mut [Item]) {
    for i in items.iter_mut().filter(|i| no_joaat(exe, i.ty)) {
        i.raw.retain(|v| v.0 != COL_HASH32);
    }
    items.sort_by_key(|i| {
        let of = |c: u64| i.raw.iter().find(|v| v.0 == c).map(|v| &v.1[..]);
        match of(COL_HASH32).map_or(0, |b| rd32(b, 0)) {
            0 => (0, of(COL_NAME).map_or(0, |b| rd64(b, 0))),
            h => (h, 0),
        }
    });
}

/// Header and TOC for `items`, and where each goes: right after the TOC, each at its alignment.
fn lay_out(toc: &[u8], h: &Header, items: &[Item], runs: &[(u64, usize, usize)], hashes: Option<&[u64]>) -> Result<(Vec<u8>, Vec<u64>)> {
    let (ncol, ntr) = (h.columns() as usize, h.trailer_columns() as usize);
    let desc0 = align(0x40 + align(h.chunk_dir_len() as usize * 8, 16) + h.chunk_data_len() as usize, 16);
    // column descriptors as they are: hash, rows, offset, stride, flag u16, u32
    let cols: Vec<(u64, u16, u16, u32)> = (0..ncol).map(|j| { let o = desc0 + j * 24; (rd64(toc, o), rd16(toc, o + 16), rd16(toc, o + 18), rd32(toc, o + 20)) }).collect();
    // the TOC's size does not depend on the offsets: lay it out once with zeros, then for real
    let probe = serialize(toc, h, &cols, ncol - ntr, items, &vec![0; items.len()], runs, hashes)?;
    let mut at = align(probe.len(), 16) as u64;
    let mut offsets = vec![0u64; items.len()];
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&i| match &items[i].src { Ok((o, _)) => (0, *o), Err(_) => (1, i as u64) });
    for i in order {
        let n = stored_len(&items[i]);
        at = at.div_ceil(items[i].align) * items[i].align;
        // In the game's archives an entry is 4 KiB aligned (1,183,634 of 1,255,039) or lies wholly
        // inside one 4 KiB page (the other 71,405).
        if at % 0x1000 + n > 0x1000 {
            at = at.div_ceil(0x1000) * 0x1000;
        }
        offsets[i] = at;
        at += n;
    }
    Ok((serialize(toc, h, &cols, ncol - ntr, items, &offsets, runs, hashes)?, offsets))
}

/// Writes `a` with `changes` applied to `out`.
pub fn rebuild(exe: &Exe, a: &Archive, changes: Vec<Change>, out: &mut dyn Write) -> Result<()> {
    rebuild_edits(exe, a, changes, &Edits::default(), out)
}

/// `rebuild` with entries taken out or renamed.
pub fn rebuild_edits(exe: &Exe, a: &Archive, changes: Vec<Change>, edits: &Edits, out: &mut dyn Write) -> Result<()> {
    let (toc_bytes, items, offsets) = plan_edits(exe, a, changes, edits)?;
    out.write_all(&toc_bytes)?;
    let mut pos = toc_bytes.len() as u64;
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&i| offsets[i]);
    for i in order {
        ensure!(offsets[i] >= pos, "layout error: entry at 0x{:X} before 0x{pos:X}", offsets[i]);
        out.write_all(&vec![0u8; (offsets[i] - pos) as usize])?;
        match &items[i].src {
            Ok((off, len)) => copy(a, *off, off + len, out)?,
            Err(bytes) => out.write_all(bytes)?,
        }
        pos = offsets[i] + stored_len(&items[i]);
    }
    Ok(())
}

/// The bytes `from` to `to` of `a`, from the file its table was read from.
fn copy(a: &Archive, from: u64, to: u64, out: &mut dyn Write) -> Result<()> {
    let mut at = from;
    while at < to {
        let n = (to - at).min(1 << 22) as usize;
        out.write_all(&a.src.read_at(a.base + at, n)?)?;
        at += n as u64;
    }
    Ok(())
}

/// Where `changes` go when written in place: each replaces an entry of `a` with contents of the entry's own
/// size (and virtual size), stored in the entry's own bytes: the same chunks, each compressed into no more than
/// its stored length and padded with zeros, encrypted again under the entry's own cipher. Nothing in the table
/// of contents changes, so the archive's signature still holds. An error says why a change does not fit: so does
/// a `.zbn` whose box is not the one in the table (`same_box`), and either file of a room's pair whose mesh has no list
/// yet (`name_lists`).
pub fn patch_plan(exe: &Exe, a: &Archive, changes: &[Change]) -> Result<Vec<(u64, Vec<u8>)>> {
    let mut out = Vec::new();
    let mut raws = None;
    for c in changes {
        let mut hits = a.entries.iter().enumerate().filter(|(_, e)| e.name == c.name && (c.ty.is_none() || e.ty == c.ty));
        let (i, e) = hits.next().with_context(|| format!("entry {:016x} is not in {}: an added entry changes the table of contents", c.name, a.label))?;
        ensure!(hits.next().is_none(), "{}: two entries are named {:016x}", a.label, c.name);
        ensure!(c.bytes.len() as u64 == e.size, "{}: entry {:016x} is {} bytes, the new contents {}", a.label, c.name, e.size, c.bytes.len());
        ensure!(c.virt.is_none_or(|v| v == e.virt), "{}: entry {:016x}: its virtual block would change size", a.label, c.name);
        if e.ty == Some(TYPE_BOUNDS) {
            if raws.is_none() {
                raws = Some(a.raw_toc(exe)?.1);
            }
            let same = row_has_box(&raws.as_ref().unwrap()[i], &c.bytes).with_context(|| format!("{}: entry {:016x}", a.label, c.name))?;
            ensure!(same, "{}: entry {:016x} covers another area than its box in the table of contents", a.label, c.name);
        }
        if matches!(e.ty, Some(TYPE_BOUNDS | TYPE_DATA)) && a.columns.iter().any(|x| x.0 == COL_NAMES) {
            let has = |ty| a.entries.iter().position(|x| x.name == e.name && x.ty == Some(ty));
            if let (Some(mesh), Some(_)) = (has(TYPE_DATA), has(TYPE_BOUNDS)) {
                if raws.is_none() {
                    raws = Some(a.raw_toc(exe)?.1);
                }
                ensure!(raws.as_ref().unwrap()[mesh].iter().any(|v| v.0 == COL_NAMES), "{}: entry {:016x} has no list of its collision in the table of contents yet", a.label, c.name);
            }
        }
        out.push((e.offset, in_place(exe, a, e, &c.bytes).with_context(|| format!("{}: entry {:016x}", a.label, c.name))?));
    }
    Ok(out)
}

fn in_place(exe: &Exe, a: &Archive, e: &crate::rpf::Entry, bytes: &[u8]) -> Result<Vec<u8>> {
    // read first: for an encrypted entry that settles which tables encrypt
    let was = a.read(exe, e)?;
    let mut old = a.read_raw(e)?;
    let mut data = vec![0u8; old.len()];
    let lead = crate::rpf::lead(e, &old)?;
    let cipher = match &e.cipher {
        Some(ci) => Some((exe.key(ci.key, crate::exe::MAGIC_ENC)?, ci)),
        None => None,
    };
    if let Some((key, ci)) = cipher {
        // CTR: the same pass decrypts, so unchanged chunks can be kept as they are stored
        crate::crypto::ctr_stripes(exe.enc(), key, &ci.iv, &mut old[lead..], ci.stripes);
    }
    if e.chunks.is_empty() {
        let s = if e.size > e.stored {
            let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
            z.write_all(bytes)?;
            let z = z.finish()?;
            unpacks_to(flate2::read::DeflateDecoder::new(&z[..]), bytes)?;
            z
        } else {
            bytes.to_vec()
        };
        ensure!(s.len() <= data.len() - lead, "it takes {} bytes stored, and the entry has {}", s.len(), data.len() - lead);
        data[lead..lead + s.len()].copy_from_slice(&s);
    } else {
        data[..lead].copy_from_slice(&old[..lead]);
        let (mut pos, mut at) = (lead, 0);
        let mut places = Vec::new();
        for c in &e.chunks {
            places.push((c, pos..pos + (c.stored + c.pad) as usize, at..at + c.size as usize));
            pos += (c.stored + c.pad) as usize;
            at += c.size as usize;
        }
        let packed = side_by_side(&places, |k, (c, _, at)| {
            let piece = &bytes[at.clone()];
            // a chunk whose contents did not change keeps its stored bytes (the game's compressor packs tighter)
            if piece == &was[at.clone()] {
                return Ok(None);
            }
            let s = match c.codec {
                0 => piece.to_vec(),
                // tighter and slower until it fits
                3 => zlib_for(piece, c.stored as usize)?,
                n => bail!("chunk {k} has codec {n}, which is not written yet"),
            };
            ensure!(s.len() <= c.stored as usize, "chunk {k} compresses to {} bytes, and it has {}", s.len(), c.stored);
            if c.codec == 3 {
                unpacks_to(flate2::read::ZlibDecoder::new(&s[..]), piece).with_context(|| format!("chunk {k}"))?;
            }
            Ok(Some(s))
        })?;
        for ((_, span, _), s) in places.into_iter().zip(packed) {
            match s {
                Some(s) => data[span.start..span.start + s.len()].copy_from_slice(&s),
                None => data[span.clone()].copy_from_slice(&old[span]),
            }
        }
    }
    if let Some((key, ci)) = cipher {
        crate::crypto::ctr_stripes(exe.enc(), key, &ci.iv, &mut data[lead..], ci.stripes);
    }
    // zeros the new contents start with must not read as more of the lead
    ensure!(crate::rpf::lead(e, &data)? == lead, "its new contents start with zeros that read as part of the {lead} before them");
    Ok(data)
}

/// `a` as it is but for `plan`'s bytes (patch_plan), each at its entry's place: the same length, the same
/// table of contents.
pub fn patch(a: &Archive, plan: &[(u64, Vec<u8>)], out: &mut dyn Write) -> Result<()> {
    let mut places: Vec<&(u64, Vec<u8>)> = plan.iter().collect();
    places.sort_by_key(|p| p.0);
    let mut pos = 0u64;
    for (off, bytes) in places {
        ensure!(*off >= pos && off + bytes.len() as u64 <= a.len, "{}: overlapping or out-of-range in-place write at 0x{off:X}", a.label);
        copy(a, pos, *off, out)?;
        out.write_all(bytes)?;
        pos = off + bytes.len() as u64;
    }
    copy(a, pos, a.len, out)
}

fn stored_len(it: &Item) -> u64 {
    match &it.src { Ok((_, n)) => *n, Err(b) => b.len() as u64 }
}

/// The resource type of collision (`.zbn`).
const TYPE_BOUNDS: u8 = 6;
/// The resource type of a data file (`.zmt`): among others the mesh that says which room of an interior a point is in.
const TYPE_DATA: u8 = 11;
/// Its resource location without sizes and offset: the flag bits, no physical block and the type, as on all of the
/// game's.
const BOUNDS_LOC: [u8; 20] = [2, 0, 0, 0, 0xF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, TYPE_BOUNDS, 0, 0, 0];

/// The box the table of contents gives a collision resource (`COL_BOX`), from its contents `b`: the root shape's
/// minimum (+0x30) and maximum (+0x20) rounded to 6 decimals, then `kind`, how far away it is streamed in. Without
/// one (a new entry) the children's type flags tell it, as in all 92,199 of the game's: 1 when each is 2 (`hi@`
/// files), 2 when each is 0x800000000000 (low poly area code files), else 0.
pub fn zbn_box(b: &[u8], kind: Option<u8>) -> Result<[u8; 28]> {
    ensure!(!b.starts_with(b"RSC8"), "it still has its 16-byte RSC8 header: take that off first");
    ensure!(b.len() >= 0xA0, "not a collision resource: {} bytes", b.len());
    ensure!(b[0x10] == 6, "not a collision resource: its root shape is of kind {}, not 6 as in all of the game's", b[0x10]);
    let mut out = [0u8; 28];
    // the game's went through text ("%.6f"): so do these, and all 92,199 come out as they are
    for (o, at) in [0x30, 0x34, 0x38, 0x20, 0x24, 0x28].into_iter().enumerate() {
        let v: f32 = format!("{:.6}", f32::from_bits(rd32(b, at))).parse()?;
        out[4 * o..4 * o + 4].copy_from_slice(&v.to_le_bytes());
    }
    let f = |o: usize| f32::from_bits(rd32(&out, o));
    ensure!((0..3).all(|i| f(4 * i).is_finite() && f(12 + 4 * i).is_finite() && f(4 * i) <= f(12 + 4 * i)), "a collision resource whose root shape has no usable box (+0x20, +0x30)");
    let every = |ty: u64| {
        let (p, n) = (rd64(b, 0x88), rd16(b, 0x98) as usize);
        let at = (p & 0x0FFF_FFFF) as usize;
        p >> 28 == 5 && n > 0 && at + 16 * n <= b.len() && (0..n).all(|i| rd64(b, at + 16 * i) == ty)
    };
    out[24] = kind.unwrap_or_else(|| if every(2) { 1 } else if every(0x8000_0000_0000) { 2 } else { 0 });
    Ok(out)
}

/// Whether the box in the row `raw` is the one of the collision resource `b`. A row without a box is not.
fn row_has_box(raw: &RawValues, b: &[u8]) -> Result<bool> {
    let old = raw.iter().find(|v| v.0 == COL_BOX).map(|v| &v.1[..]);
    let new = zbn_box(b, old.and_then(|o| o.get(24).copied()))?;
    Ok(old == Some(&new[..]))
}

/// Whether `a`'s table of contents already gives its entry `e` the box of the contents `b`: true for any type but
/// collision (`.zbn`). Where it doesn't, the game loads the new contents only once the archive is rebuilt.
pub fn same_box(exe: &Exe, a: &Archive, e: &crate::rpf::Entry, b: &[u8]) -> Result<bool> {
    if e.ty != Some(TYPE_BOUNDS) {
        return Ok(true);
    }
    let i = a.entries.iter().position(|x| (x.name, x.ty) == (e.name, e.ty)).with_context(|| format!("entry {:016x} is not in {}", e.name, a.label))?;
    row_has_box(&a.raw_toc(exe)?.1[i], b)
}

/// Puts in the row `raw` of a new or replaced collision resource what the game loads it by, and returns the form to
/// store it in: the box of its new contents (a replaced one keeps its kind), and a resource location also where the
/// archive has no `.zbn` yet or has this one as a file. An archive without the columns for them is refused. Any other
/// type keeps its row and `form`.
fn collision_row(raw: &mut RawValues, c: &Change, form: Form, chunk4: bool, has: &dyn Fn(u64) -> bool) -> Result<Form> {
    if c.ty != Some(TYPE_BOUNDS) {
        return Ok(form);
    }
    for (col, what) in [(COL_BOX, "box"), (COL_LOC_RSC, "resource location"), (COL_CHUNKS, "chunk")] {
        ensure!(has(col), "the archive's table has no {what} column (0x{col:016X}), which the game loads collision by: put the .zbn in an archive that has .zbn files");
    }
    let old = raw.iter().find(|v| v.0 == COL_BOX).and_then(|v| v.1.get(24).copied());
    let new = zbn_box(&c.bytes, old)?;
    raw.retain(|v| v.0 != COL_BOX);
    raw.push((COL_BOX, new.to_vec()));
    if matches!(form, Form::Resource(_)) {
        return Ok(form);
    }
    raw.retain(|v| !matches!(v.0, COL_LOC | COL_LOC_ALT | COL_LOC_RSC));
    raw.push((COL_LOC_RSC, BOUNDS_LOC.to_vec()));
    Ok(Form::Resource(if chunk4 { 4 } else { 2 }))
}

/// Gives the mesh of a room (`.zmt`) the list of the collision files that belong to it, where it has none and either of
/// the two is new or replaced: the `.zbn` of the same name. The game takes an interior's collision from that list, and
/// all 1,358 of its own hold the mesh's own name (1,198 also `hi@` and that name, which can't be told from the hash of a
/// name, so it isn't added). A list that is there stays as it is.
fn name_lists(items: &mut [Item], changed: &std::collections::HashSet<(u64, Option<u8>)>, has: &dyn Fn(u64) -> bool) -> Result<()> {
    let name = |i: &Item| i.raw.iter().find(|v| v.0 == COL_NAME).map(|v| rd64(&v.1, 0));
    let bounds: std::collections::HashSet<u64> = items.iter().filter(|i| i.ty == Some(TYPE_BOUNDS)).filter_map(name).collect();
    for i in items.iter_mut().filter(|i| i.ty == Some(TYPE_DATA) && !i.raw.iter().any(|v| v.0 == COL_NAMES)) {
        let Some(n) = name(i).filter(|n| bounds.contains(n)) else { continue };
        if !changed.contains(&(n, i.ty)) && !changed.contains(&(n, Some(TYPE_BOUNDS))) {
            continue;
        }
        ensure!(has(COL_NAMES), "entry {n:016x}: the archive's table has no column for the collision of a room (0x{COL_NAMES:016X}): put the .zmt and its .zbn in an archive that has rooms");
        // where the list goes (`section`) and how many names, then the names
        i.raw.push((COL_NAMES, [&[0, 0, 0, 0, 1, 0, 0, 0][..], &n.to_le_bytes()].concat()));
    }
    Ok(())
}

/// A `COL_BLOCKS` value that comes with its array: the offset (`section` sets it) and count, then the elements, whose
/// offsets are from the array's start here, and the blocks. A list after a block is not in its element's length.
fn blocks_value(blocks: &[(u32, &[u8])]) -> Vec<u8> {
    let mut v = [[0; 4], (blocks.len() as u32).to_le_bytes()].concat();
    let mut at = align(12 * blocks.len(), 8);
    for (key, b) in blocks {
        v.extend([*key, at as u32, b.len().min(BLOCK_LEN) as u32].map(u32::to_le_bytes).concat());
        at = align(at + b.len(), 8);
    }
    for (_, b) in blocks {
        v.resize(align(v.len(), 8), 0);
        v.extend_from_slice(b);
    }
    v
}

/// Gives the added maps of `maps` what the table says of them, in the columns the archive has. `kinds` are the kinds of
/// block its chunk 11 names. Without a map's boxes in the table the game takes them from the file; without the block of
/// a placed interior it gives the interior no collision, so such a map is refused.
fn map_rows(kinds: &[u64], items: &mut [Item], maps: &[((u64, Option<u8>), MapRow)], has: &dyn Fn(u64) -> bool) -> Result<()> {
    for ((name, ty), m) in maps {
        let is = |i: &Item| i.ty == *ty && i.raw.iter().any(|v| v.0 == COL_NAME && rd64(&v.1, 0) == *name);
        let raw = &mut items.iter_mut().find(|i| is(i)).with_context(|| format!("entry {name:016x} is not written, so the table can't describe it"))?.raw;
        let mut blocks: Vec<(u32, &[u8])> = Vec::new();
        for (kind, b) in [(BLOCK_MAP, Some(&m.map)), (BLOCK_INTERIOR, m.interior.as_ref())] {
            let key = kinds.iter().position(|k| *k == kind).filter(|_| has(COL_BLOCKS));
            match (b, key) {
                (Some(b), Some(k)) => blocks.push((k as u32, b)),
                (Some(_), None) if kind == BLOCK_INTERIOR => bail!("entry {name:016x} places an interior, and the archive's table has no place for one, which the game takes its collision by: put the .zmap in an archive that has maps with interiors"),
                _ => {}
            }
        }
        blocks.sort_by_key(|b| b.0); // the game looks a key up with a binary search
        let mut put = |col: u64, v: Vec<u8>| {
            raw.retain(|r| r.0 != col);
            raw.push((col, v));
        };
        if !blocks.is_empty() {
            put(COL_BLOCKS, blocks_value(&blocks));
        }
        if has(COL_EA2E) && !m.types.is_empty() {
            let head = [m.interior.is_some() as u32, 0, m.types.len() as u32];
            put(COL_EA2E, head.iter().chain(&m.types).flat_map(|v| v.to_le_bytes()).collect());
        }
        if has(COL_PARENT) {
            put(COL_PARENT, m.parent.to_le_bytes().to_vec());
        }
    }
    Ok(())
}

/// Whether the value `r` of the array column `col` comes with its array, after its own `stride` bytes (`name_lists`,
/// `map_rows`, `drop_arrays`). One from the old table doesn't, and a `COL_BLOCKS` one has the place it was at there
/// (`Archive::raw_toc`), 4 bytes.
fn own_array(col: u64, stride: usize, r: &[u8]) -> bool {
    match col {
        COL_NAMES | COL_EA2E => r.len() > stride,
        COL_BLOCKS => r.len() > stride + 4,
        _ => false,
    }
}

/// An entry with new contents, stored in `form` (the form of the entry they replace): its values with
/// the cipher and the trailer digest dropped and the chunk table replaced. `Change::raw` asks for no
/// compression: every chunk stored as it is.
fn new_item(mut raw: RawValues, c: Change, form: Form, has: &dyn Fn(u64) -> bool, alignment: u64) -> Result<Item> {
    let size = c.bytes.len() as u64;
    // the cipher (new contents are not encrypted), the chunk table (written below) and the digest (of
    // the old contents) go; every other column stays, e.g. 0x90456C0FBC4D5746, which the game reads at
    // 0x141DEF294 and files the entry under
    raw.retain(|(col, _)| !matches!(*col, COL_CIPHER | COL_CHUNKS | COL_DIGEST));
    let mut table = None;
    let stored = match form {
        Form::Resource(fmt) => {
            let r = raw.iter_mut().find(|r| r.0 == COL_LOC_RSC).context("a resource without a resource location")?;
            let virt = resource_words(&mut r.1, size, c.virt)?;
            if fmt == 0 {
                raw_stored(&c.bytes, virt)?
            } else {
                ensure!(has(COL_CHUNKS), "a resource in an archive without a chunk column");
                let (data, t) = resource_chunks(&c.bytes, virt as usize, fmt, !c.raw)?;
                table = Some((t, fmt));
                data
            }
        }
        Form::Chunks(fmt) if has(COL_CHUNKS) => {
            let (data, t) = file_chunks(&c.bytes, fmt, !c.raw)?;
            table = Some((t, fmt));
            data
        }
        Form::Deflate => {
            ensure!(!c.raw, "an entry stored as a deflate stream cannot be stored uncompressed");
            let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
            z.write_all(&c.bytes)?;
            let mut z = z.finish()?;
            unpacks_to(flate2::read::DeflateDecoder::new(&z[..]), &c.bytes)?;
            // the game goes by the location's deflate flag, kept from the entry replaced; vicerpf's
            // reader by the size exceeding the stored bytes (rpf.rs)
            ensure!(align(z.len(), 16) < c.bytes.len(), "contents that deflate does not shrink cannot replace a deflate-stored entry");
            z.resize(align(z.len(), 16), 0);
            z
        }
        Form::Plain | Form::Chunks(_) => {
            let mut b = c.bytes;
            b.resize(align(b.len(), 16), 0);
            b
        }
    };
    if let Some((t, fmt)) = table {
        let mut v = vec![0u8; 8];
        v[4..6].copy_from_slice(&(t.len() as u16).to_le_bytes());
        v[6] = 8; // as in every 1.0.2.1 archive
        v[7] = fmt;
        for d in t {
            v.extend_from_slice(&d.to_le_bytes());
        }
        raw.push((COL_CHUNKS, v));
    }
    Ok(Item { raw, src: Err(stored), size, ty: c.ty, align: alignment })
}

/// `it`, stored in `form`, behind as many zero bytes as the entry `old` starts with (the one it replaces, or one the archive
/// has): the PS5's entries without a chunk table start with 16, the Xbox build's with none. A resource has its own.
fn behind_zeros(mut it: Item, form: Form, a: &Archive, old: Option<(&crate::rpf::Entry, Form)>) -> Result<Item> {
    let lead = match old {
        // one stored as it is shows them in its sizes
        Some((e, Form::Plain)) if e.stored < e.size + LEAD as u64 => 0,
        Some((e, Form::Plain | Form::Deflate)) if matches!(form, Form::Plain | Form::Deflate) => crate::rpf::lead(e, &a.read_raw(e)?)?,
        _ => 0,
    };
    if let (Err(stored), true) = (&mut it.src, lead > 0) {
        stored.splice(0..0, vec![0; lead]);
        ensure!(form != Form::Deflate || (stored.len() as u64) < it.size, "contents that deflate does not shrink cannot replace a deflate-stored entry");
    }
    Ok(it)
}

/// The rows of columns `js`, whose values start at `base` in the TOC, then their out-of-line data in
/// column order (as the game's archives have it): each chunk value's table, and each array column's
/// run of arrays copied from the old TOC `toc` (`runs`) to an address of the same alignment mod 16, the
/// rows' offsets rewritten. Element sizes are not needed. A new array comes with its value, after the value's own
/// bytes (`own_array`), and goes behind the run.
fn section(toc: &[u8], cols: &[(u64, u16, u16, u32)], rows: &[Vec<Vec<u8>>], js: std::ops::Range<usize>, base: usize, runs: &[(u64, usize, usize)], offs: &mut [u32]) -> Result<Vec<u8>> {
    let mut vals = Vec::new();
    let mut at = vec![Vec::new(); cols.len()]; // where each row went
    for j in js.clone() {
        vals.resize(align(vals.len(), 8), 0);
        offs[j] = vals.len() as u32;
        for r in &rows[j] {
            at[j].push(vals.len());
            vals.extend_from_slice(&r[..cols[j].1 as usize]);
        }
    }
    for j in js {
        if cols[j].0 == COL_CHUNKS {
            for (r, &a) in rows[j].iter().zip(&at[j]) {
                vals.resize(align(vals.len(), 8), 0);
                let rel = (vals.len() - a) as u32;
                vals[a..a + 4].copy_from_slice(&rel.to_le_bytes());
                vals.extend_from_slice(&r[cols[j].1 as usize..]);
            }
        } else if cols[j].0 == COL_TEXTURES && !runs.iter().any(|r| r.0 == COL_TEXTURES) {
            vals.resize(align(vals.len(), 8), 0);
            for (r, &a) in rows[j].iter().zip(&at[j]) {
                let rel = (vals.len() - a) as u32;
                vals[a..a + 4].copy_from_slice(&rel.to_le_bytes());
                vals.extend_from_slice(&r[cols[j].1 as usize..]);
            }
        } else if let Some(k) = array_field(cols[j].0) {
            let stride = cols[j].1 as usize;
            let own = |r: &[u8]| own_array(cols[j].0, stride, r);
            let run = runs.iter().find(|r| r.0 == cols[j].0);
            if run.is_none() && !rows[j].iter().any(|r| own(r)) {
                continue;
            }
            let (start, end) = run.map_or((0, 0), |r| (r.1, r.2));
            vals.resize(vals.len() + (start + 16 - (base + vals.len()) % 16) % 16, 0);
            let new = vals.len();
            vals.extend_from_slice(&toc[start..end]);
            // a row holds where its array starts in the old TOC (Archive::raw_toc)
            for (r, &a) in rows[j].iter().zip(&at[j]) {
                if own(r) {
                    vals.resize(align(base + vals.len(), 8) - base, 0);
                    let rel = (vals.len() - a) as u32;
                    vals[a + k..a + k + 4].copy_from_slice(&rel.to_le_bytes());
                    let new = vals.len();
                    vals.extend_from_slice(&r[stride..]);
                    if cols[j].0 == COL_BLOCKS {
                        // from the array's start to from the value
                        for e in (new..new + 12 * rd32(r, 4) as usize).step_by(12) {
                            let b = rd32(&vals, e + 4) + rel;
                            vals[e + 4..e + 8].copy_from_slice(&b.to_le_bytes());
                        }
                    }
                    continue;
                }
                let t = (rd32(r, k) as usize).checked_sub(start).filter(|&t| t <= end - start).context("an array outside its run")?;
                let rel = (new + t - a) as u32;
                vals[a + k..a + k + 4].copy_from_slice(&rel.to_le_bytes());
                if cols[j].0 == COL_BLOCKS {
                    // the elements' offsets are from the value's address too: they move as its own did
                    let shift = rel.wrapping_sub(rd32(r, 0).wrapping_sub(rd32(r, 8)));
                    for e in (new + t..new + t + 12 * rd32(r, 4) as usize).step_by(12) {
                        let b = rd32(&vals, e + 4).wrapping_add(shift);
                        vals[e + 4..e + 8].copy_from_slice(&b.to_le_bytes());
                    }
                }
            }
        }
    }
    Ok(vals)
}

/// Header and TOC for `items` at `offsets`, laid out as 0x14087AFF0 reads it.
fn serialize(toc: &[u8], h: &Header, cols: &[(u64, u16, u16, u32)], nmain: usize, items: &[Item], offsets: &[u64], runs: &[(u64, usize, usize)], hashes: Option<&[u64]>) -> Result<Vec<u8>> {
    let ncol = cols.len();
    let count = items.len();
    // chunks of section B, all but 1 (the key of an encrypted TOC)
    let n0 = h.chunk_dir_len() as usize;
    let b0 = 0x40 + align(n0 * 8, 16);
    let dir: Vec<(u16, usize)> = (0..n0).map(|i| (rd16(toc, 0x40 + i * 8), rd32(toc, 0x40 + i * 8 + 4) as usize)).collect();
    let mut kept: Vec<(u16, Vec<u8>)> = Vec::new();
    for &(id, off) in &dir {
        let end = dir.iter().map(|d| d.1).filter(|&o| o > off).min().unwrap_or(h.chunk_data_len() as usize);
        if id != 1 {
            kept.push((id, toc[b0 + off..b0 + end].to_vec()));
        }
    }
    // chunk 4, { u32 count, u32 2, u64[count] }: the texture hashes, with new ones in their place
    if let (Some(h), Some(c4)) = (hashes, kept.iter_mut().find(|c| c.0 == 4)) {
        c4.1.truncate(8);
        c4.1[..4].copy_from_slice(&(h.len() as u32).to_le_bytes());
        c4.1.extend(h.iter().flat_map(|h| h.to_le_bytes()));
    }
    // chunk 9 lists the types of the archive's entries (0xFF: none): { u8 count, u8 types[count] }
    if let Some(c9) = kept.iter_mut().find(|c| c.0 == 9) {
        let mut types: Vec<u8> = items.iter().map(|it| it.ty.unwrap_or(0xFF)).collect();
        types.sort_unstable();
        types.dedup();
        let mut v = vec![types.len() as u8];
        v.extend(&types);
        v.resize(c9.1.len().max(align(v.len(), 8)), 0);
        c9.1 = v;
    }
    let mut b = Vec::new();
    let mut a_dir = Vec::new();
    for (id, data) in &kept {
        a_dir.extend_from_slice(&id.to_le_bytes());
        a_dir.extend_from_slice(&[0, 0]);
        a_dir.extend_from_slice(&(b.len() as u32).to_le_bytes());
        b.extend_from_slice(data);
        b.resize(align(b.len(), 8), 0);
    }
    b.resize(align(b.len(), 16), 0);

    // column values per item, with locations filled in
    let mut values: Vec<Vec<Option<Vec<u8>>>> = vec![vec![None; count]; ncol];
    for (i, it) in items.iter().enumerate() {
        for (col, v) in &it.raw {
            let Some(j) = cols.iter().position(|c| c.0 == *col) else { continue };
            let mut v = v.clone();
            let (off, stored, size, ty) = (offsets[i], stored_len(it), it.size, it.ty.unwrap_or(0xFF));
            // a location holds both in 16-byte units: 40 bits of them, 32 in the two other columns
            let bits = match *col { COL_LOC => 40, COL_LOC_ALT | COL_LOC_RSC => 32, _ => 60 };
            ensure!(off >> 4 < 1 << bits && stored >> 4 < 1 << bits, "an entry of 0x{stored:X} bytes at 0x{off:X} does not fit the archive: its locations reach 0x{:X}", 1u64 << (bits + 4).min(63));
            match *col {
                COL_LOC => {
                    let w0 = (rd64(&v, 0) & !0xFF_FFFF_FFFF & !(0xFF << 40)) | (off >> 4) | (ty as u64) << 40;
                    let w1 = (rd64(&v, 8) & !0xFF_FFFF_FFFF) | (stored >> 4);
                    let w2 = (rd64(&v, 16) & !0xFFF_FFFF_FFFF) | size;
                    v[..8].copy_from_slice(&w0.to_le_bytes());
                    v[8..16].copy_from_slice(&w1.to_le_bytes());
                    v[16..24].copy_from_slice(&w2.to_le_bytes());
                }
                COL_LOC_ALT => {
                    v[..4].copy_from_slice(&((stored >> 4) as u32).to_le_bytes());
                    v[4..8].copy_from_slice(&((off >> 4) as u32).to_le_bytes());
                    let w = (rd64(&v, 8) & !0xFFFF_FFFF_FFFF & !(0xFF << 48)) | size | (ty as u64) << 48;
                    v[8..16].copy_from_slice(&w.to_le_bytes());
                }
                COL_LOC_RSC => {
                    v[8..12].copy_from_slice(&((stored >> 4) as u32).to_le_bytes());
                    v[12..16].copy_from_slice(&((off >> 4) as u32).to_le_bytes());
                }
                _ => {}
            }
            values[j][i] = Some(v);
        }
    }
    // dictionaries: equal values share a row; chunk values (each points at its own table) and locations
    // (so the layout does not depend on the offsets) never do
    let mut rows: Vec<Vec<Vec<u8>>> = vec![Vec::new(); ncol];
    let mut index: Vec<Vec<Option<usize>>> = vec![vec![None; count]; ncol];
    for j in 0..ncol {
        let stride = cols[j].1 as usize;
        let mut seen: HashMap<Vec<u8>, usize> = HashMap::new();
        for i in 0..count {
            if let Some(v) = &values[j][i] {
                // a value with a new array has the elements after it, and its offset is not set yet
                let key = if cols[j].0 == COL_TEXTURES || own_array(cols[j].0, stride, v) { v.clone() } else { v[..stride].to_vec() };
                let unique = matches!(cols[j].0, COL_CHUNKS | COL_LOC | COL_LOC_ALT | COL_LOC_RSC);
                let r = if unique { None } else { seen.get(&key).copied() };
                let r = r.unwrap_or_else(|| { rows[j].push(v.clone()); seen.insert(key, rows[j].len() - 1); rows[j].len() - 1 });
                index[j][i] = Some(r);
            }
        }
    }
    let max_rows = rows.iter().map(Vec::len).max().unwrap_or(0);
    let w: usize = if max_rows < 0xFF { 1 } else if max_rows < 0xFFFF { 2 } else { 4 };
    let null = if w == 4 { u32::MAX as usize } else { (1 << (8 * w)) - 1 };

    let desc = align(0x40 + a_dir.len().div_ceil(16) * 16 + b.len(), 16);
    let idx = align(desc + ncol * 24, w);
    let data = align(idx + nmain * count * w, 8);
    let mut offs = vec![0u32; ncol];
    let vals = section(toc, cols, &rows, 0..nmain, data, runs, &mut offs)?;
    let end = align(data + vals.len(), 16);
    let tidx = align(end, w);
    let tdata = align(tidx + (ncol - nmain) * count * w, 8);
    let tvals = section(toc, cols, &rows, nmain..ncol, tdata, runs, &mut offs)?;
    let size = align(tdata + tvals.len(), 16);

    let mut t = vec![0u8; size];
    t[..0x40].copy_from_slice(&h.raw);
    t[4..8].copy_from_slice(&(size as u32).to_le_bytes());
    t[8..12].copy_from_slice(&(end as u32).to_le_bytes());
    t[0x0C..0x10].fill(0); // the block it gives the length of is not written
    t[0x1A..0x1C].copy_from_slice(&(kept.len() as u16).to_le_bytes());
    t[0x1C..0x20].copy_from_slice(&(b.len() as u32).to_le_bytes());
    t[0x24..0x28].copy_from_slice(&(count as u32).to_le_bytes());
    t[0x2C] = w as u8;
    t[0x2E] = 0; // TOC in the clear
    t[0x40..0x40 + a_dir.len()].copy_from_slice(&a_dir);
    let bstart = 0x40 + a_dir.len().div_ceil(16) * 16;
    t[bstart..bstart + b.len()].copy_from_slice(&b);
    for (j, c) in cols.iter().enumerate() {
        let o = desc + j * 24;
        t[o..o + 8].copy_from_slice(&c.0.to_le_bytes());
        t[o + 8..o + 12].copy_from_slice(&(rows[j].len() as u32).to_le_bytes());
        t[o + 12..o + 16].copy_from_slice(&offs[j].to_le_bytes());
        t[o + 16..o + 18].copy_from_slice(&c.1.to_le_bytes());
        t[o + 18..o + 20].copy_from_slice(&c.2.to_le_bytes());
        t[o + 20..o + 24].copy_from_slice(&c.3.to_le_bytes());
    }
    let put = |t: &mut [u8], at: usize, v: usize| match w {
        1 => t[at] = v as u8,
        2 => t[at..at + 2].copy_from_slice(&(v as u16).to_le_bytes()),
        _ => t[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes()),
    };
    for i in 0..count {
        for j in 0..ncol {
            let (base, nc, jj) = if j < nmain { (idx, nmain, j) } else { (tidx, ncol - nmain, j - nmain) };
            put(&mut t, base + (i * nc + jj) * w, index[j][i].unwrap_or(null));
        }
    }
    t[data..data + vals.len()].copy_from_slice(&vals);
    t[tdata..tdata + tvals.len()].copy_from_slice(&tvals);
    Ok(t)
}

/// What `name` (as shown: with its type's extension, or a full name) is in `a`: its hash, type and joaat.
pub fn naming(exe: &Exe, name: &str) -> (u64, Option<u8>, Option<u32>) {
    let lower = name.to_ascii_lowercase().replace('\\', "/");
    if let Some((stem, ext)) = lower.rsplit_once('.') {
        if let Some(ty) = (0..=255u8).find(|&t| exe.ext(t) == Some(ext)) {
            return (crate::hash::name64(stem), Some(ty), Some(crate::hash::joaat(stem)));
        }
    }
    (crate::hash::name64(&lower), None, Some(crate::hash::joaat(&lower)))
}

/// Opens the archive `out` was written to, to check what was written.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_back(exe: &Exe, path: &std::path::Path) -> Result<Archive> {
    Archive::open(exe, path).context("reading back the archive written")
}

/// A plaintext archive file with columns `cols` (hash, stride; sorted) and no entries: a start for
/// `rebuild` (tests).
#[doc(hidden)]
pub fn empty_archive(path: &std::path::Path, cols: &[(u64, u16)]) {
    let size = align(0x40 + cols.len() * 24, 16);
    let mut b = vec![0u8; size];
    b[..4].copy_from_slice(b"9FPR");
    b[4..8].copy_from_slice(&(size as u32).to_le_bytes());
    b[8..12].copy_from_slice(&(size as u32).to_le_bytes());
    b[0x19] = crate::platform::XBOX_SERIES.letter;
    b[0x20..0x22].copy_from_slice(&(cols.len() as u16).to_le_bytes());
    b[0x2C] = 1;
    b[0x2D] = 0x0F;
    for (j, (h, stride)) in cols.iter().enumerate() {
        b[0x40 + j * 24..0x48 + j * 24].copy_from_slice(&h.to_le_bytes());
        b[0x50 + j * 24..0x52 + j * 24].copy_from_slice(&stride.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

/// An archive with columns `cols`, one texture hash (chunk 4) and one entry, `name` of type `ty`, stored as a
/// resource whose virtual block is the first `virt` of `bytes` (tests).
#[doc(hidden)]
pub fn resource_archive(path: &std::path::Path, cols: &[(u64, u16)], name: u64, ty: u8, virt: u32, bytes: &[u8]) {
    let mut b = vec![0u8; 0x40];
    b[..4].copy_from_slice(b"9FPR");
    b[0x19] = crate::platform::XBOX_SERIES.letter;
    b[0x1A] = 1;
    b[0x1C] = 16;
    b[0x20] = cols.len() as u8;
    (b[0x2C], b[0x2D]) = (1, 0x0F);
    b.extend([4u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    b.extend([1u32.to_le_bytes(), 1u32.to_le_bytes()].concat());
    b.extend(10u64.to_le_bytes());
    b.resize(align(b.len(), 16), 0);
    for (h, stride) in cols {
        b.extend(h.to_le_bytes());
        b.extend([0u8; 8]);
        b.extend(stride.to_le_bytes());
        b.extend([0u8; 6]);
    }
    let size = b.len() as u32;
    b[4..8].copy_from_slice(&size.to_le_bytes());
    b[8..12].copy_from_slice(&size.to_le_bytes());
    let mut l = vec![0u8; 20];
    l[..4].copy_from_slice(&virt.to_le_bytes());
    l[4..8].copy_from_slice(&(bytes.len() as u32 - virt).to_le_bytes());
    l[0x10] = ty;
    let c = Change { virt: None, name, hash32: None, ty: Some(ty), bytes: bytes.to_vec(), raw: false };
    let it = new_item(vec![(COL_NAME, name.to_le_bytes().to_vec()), (COL_LOC_RSC, l)], c, Form::Resource(2), &|c| c == COL_CHUNKS, 16).unwrap();
    let h = Header { raw: b[..0x40].try_into().unwrap() };
    let runs = array_runs(&h, &b).unwrap();
    let (mut f, offs) = lay_out(&b, &h, std::slice::from_ref(&it), &runs, None).unwrap();
    let Err(d) = &it.src else { unreachable!() };
    f.resize(offs[0] as usize, 0);
    f.extend(d);
    std::fs::write(path, f).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use crate::rpf::{chunk_desc, parse_toc, ARRAY_COLUMNS, COL_CHUNKS, COL_EA2E, COL_HASH32, COL_HASHES, COL_LOC, COL_NAME};

    /// Pieces put in one after the other and the block padded after the last: each is in one memory block, there are
    /// never more blocks than at the start, and the padding is less than 64 KiB, however many pieces there are.
    #[test]
    fn pieces_padded_after_the_last_stay_in_one_block() {
        let blocks = |n: usize| (n & 0x7FFF_0000 != 0) as usize + (n & 0xFFFF != 0) as usize;
        // two memory blocks; one of whole 64 KiB; one under 64 KiB
        for (orig, ten, all) in [(0xE_FF10, 0x10_0000, 0x14_0000), (0xF_0000, 0x10_0000, 0x14_0000), (0xFF10, 0x2_0000, 0x6_0000)] {
            let old = [(0, orig & !0xFFFF), (orig & !0xFFFF, orig & 0xFFFF)];
            for n in 1..=200 {
                let pieces: Vec<_> = (0..n).map(|i| (orig + i * 0x5F0, orig + (i + 1) * 0x5F0)).collect();
                let end = orig + n * 0x5F0;
                let virt = grown(orig, end, &pieces);
                let parts = old.into_iter().chain(pieces.iter().map(|p| (p.0, p.1 - p.0)));
                assert_eq!(cut_part(virt, 0x10, parts), None, "0x{orig:x}, {n} pieces, 0x{virt:x} bytes");
                assert!(blocks(virt) <= blocks(orig) && virt >= end && virt - end < 0x1_0000, "0x{orig:x}, {n} pieces, 0x{virt:x} bytes");
                if n == 10 || n == 200 {
                    assert_eq!(virt, if n == 10 { ten } else { all }, "0x{orig:x}, {n} pieces: 0x{virt:x}");
                }
            }
        }
    }

    /// mint_sign_biohazard_01a.zdr's resource location (1.0.2.1, levels.rpf/levels/americas/props/signs/
    /// am_signs_general.rpf): a 5,024-byte virtual block and a 2,816-byte physical one.
    const SIGN_RSC: [u8; 20] = [0xab, 0x13, 0, 0, 0x01, 0x0b, 0, 0, 0x95, 0, 0, 0, 0, 0x13, 0, 0, 2, 0, 0, 0];

    #[test]
    fn a_loose_header_is_the_one_the_game_builds() {
        let want = [0x52, 0x53, 0x43, 0x38, 0xB1, 0x1F, 0, 0, 0xAB, 0x13, 0, 0, 0x01, 0x0B, 0, 0];
        assert_eq!(loose_header(&SIGN_RSC), want);
    }

    #[test]
    fn a_loose_resource_reads_back_as_the_entry() {
        let entry: Vec<u8> = (0..7840u32).map(|i| (i * 7 % 251) as u8).collect();
        let file = loose_resource(&SIGN_RSC, &entry, None).unwrap();
        assert_eq!(&file[..16], &loose_header(&SIGN_RSC));
        let (virt, body) = read_loose(&file).unwrap();
        assert_eq!((virt, body), (5024, &entry[..]));
        // a virtual block grown by 32 bytes (a PSO resource's array): the header says so, and it reads back
        let grown = [&entry[..5024], &[0u8; 32][..], &entry[5024..]].concat();
        let file = loose_resource(&SIGN_RSC, &grown, Some(5056)).unwrap();
        assert_eq!((file[4], rd32(&file, 8), rd32(&file, 12)), (0xB1, 0x13CB, 0x0B01));
        assert_eq!(read_loose(&file).unwrap(), (5056, &grown[..]));
        // other lengths with a physical block, and files that aren't loose resources, are refused
        assert!(loose_resource(&SIGN_RSC, &entry[..7824], None).is_err());
        assert!(read_loose(&file[..file.len() - 16]).is_err());
        assert!(read_loose(&[&b"RSC8\0"[..], &file[5..]].concat()).is_err());
    }

    /// The chunk table of an item: (count, the byte 8, format) and its chunks.
    fn table_of(it: &Item) -> ((usize, u8, u8), Vec<Chunk>) {
        let t = &it.raw.iter().find(|r| r.0 == COL_CHUNKS).expect("a chunk table").1;
        let n = rd16(t, 4) as usize;
        ((n, t[6], t[7]), (0..n).map(|k| chunk_desc(rd64(t, 8 + 8 * k), t[7]).unwrap()).collect())
    }

    /// The contents an item's stored bytes hold, read as the game's archives are read.
    fn unpack(stored: &[u8], lead: usize, chunks: &[Chunk]) -> Vec<u8> {
        let (mut at, mut out) = (lead, Vec::new());
        for c in chunks {
            let piece = &stored[at..at + c.stored as usize];
            match c.codec {
                3 => { flate2::read::ZlibDecoder::new(piece).read_to_end(&mut out).unwrap(); }
                _ => out.extend_from_slice(piece),
            }
            at += (c.stored + c.pad) as usize;
        }
        assert_eq!(at, stored.len(), "the chunks end the stored bytes");
        out
    }

    /// A resource comes out as the game's archives hold one: 16 zero bytes, a chunk per piece of each
    /// block (zlib where smaller, else stored) under format-2 descriptors, and its virtual size in its
    /// location.
    #[test]
    fn resources_are_stored_as_the_game_stores_them() {
        let cut = |n, cap| { let mut v = Vec::new(); block_chunks(n, cap, &mut v); v };
        assert_eq!(cut(266_240, 0x200_0000), [262_144, 4096]);
        assert_eq!(cut(2656, 0x200_0000), [2656]);
        assert_eq!(cut(3_866_624, 0x200_0000), [3_866_624]);
        assert_eq!(cut(35_090_432, 0x200_0000), [33_554_432, 1_507_328, 28_672]);
        assert_eq!(cut(9_895_936, 0x200_0000), [9_895_936]);
        assert_eq!(cut(9_895_936, 0x80_0000), [8_388_608, 1_507_328]); // under a format-4 table
        assert_eq!(cut(0, 0x200_0000), [0usize; 0]);

        let (virt, phys) = (0x1230usize, 0x2_0040usize);
        let bytes: Vec<u8> = (0..(virt + phys) as u32).map(|i| (i * 7 % 251) as u8).collect();
        let mut loc = vec![0u8; 24];
        loc[..4].copy_from_slice(&(0x8000_0003 | virt as u32).to_le_bytes()); // with flag bits
        loc[4..8].copy_from_slice(&(phys as u32 | 3).to_le_bytes());
        for (raw, fmt) in [(false, 2), (true, 2), (false, 4)] {
            let c = Change { virt: None, name: 1, hash32: None, ty: Some(5), bytes: bytes.clone(), raw };
            let it = new_item(vec![(COL_NAME, vec![1; 8]), (COL_LOC_RSC, loc.clone())], c, Form::Resource(fmt), &|c| c == COL_CHUNKS, 16).unwrap();
            let Err(stored) = &it.src else { panic!("new contents") };
            let (head, chunks) = table_of(&it);
            assert_eq!(head, (3, 8, fmt));
            // zlib where it is smaller (the 64 bytes at the end are not), under the game's zlib header
            let codecs = if raw { [0, 0, 0] } else { [3, 3, 0] };
            assert_eq!(chunks.iter().map(|c| (c.size as usize, c.codec)).collect::<Vec<_>>(), [(virt, codecs[0]), (0x2_0000, codecs[1]), (0x40, codecs[2])]);
            assert!(stored[..16].iter().all(|&b| b == 0) && (raw || stored[16..18] == [0x78, 0xDA]));
            assert_eq!(unpack(stored, 16, &chunks), bytes);
            assert_eq!(rd32(&it.raw.iter().find(|r| r.0 == COL_LOC_RSC).unwrap().1, 0), 0x8000_0003 | virt as u32);
            if raw {
                // the contents themselves follow the 16 bytes: what `mod live` writes over
                assert_eq!((&stored[16..], &raw_stored(&bytes, virt as u64).unwrap()), (&bytes[..], stored));
            }
        }
        // with a physical block, contents of another length are refused: where the virtual block would
        // end is not known
        for n in [phys, virt + phys + 16, virt + phys - 16] {
            let c = Change { virt: None, name: 1, hash32: None, ty: Some(5), bytes: vec![0; n], raw: false };
            let err = new_item(vec![(COL_LOC_RSC, loc.clone())], c, Form::Resource(2), &|c| c == COL_CHUNKS, 16).err().unwrap();
            assert!(format!("{err}").contains("old length"), "{err}");
        }
        // unless the change says where its virtual block ends
        let grown = virt + 0x40;
        let c = Change { virt: Some(grown as u64), name: 1, hash32: None, ty: Some(5), bytes: vec![0; grown + phys], raw: false };
        let it = new_item(vec![(COL_LOC_RSC, loc.clone())], c, Form::Resource(2), &|c| c == COL_CHUNKS, 16).unwrap();
        assert_eq!(rd32(&it.raw.iter().find(|r| r.0 == COL_LOC_RSC).unwrap().1, 0), 0x8000_0003 | grown as u32);
        assert_eq!(table_of(&it).1.iter().map(|c| c.size as usize).collect::<Vec<_>>(), [grown, 0x2_0000, 0x40]);
        // then the physical block may take another length too, and its size is written as well (its low
        // bits kept); one that is not a multiple of 16 is refused
        let c = Change { virt: Some(grown as u64), name: 1, hash32: None, ty: Some(5), bytes: vec![0; grown + phys + 16], raw: false };
        let it = new_item(vec![(COL_LOC_RSC, loc.clone())], c, Form::Resource(2), &|c| c == COL_CHUNKS, 16).unwrap();
        let w1 = rd32(&it.raw.iter().find(|r| r.0 == COL_LOC_RSC).unwrap().1, 4);
        assert_eq!((w1 & !0xF, w1 & 0xF), ((phys + 16) as u32, rd32(&loc, 4) & 0xF));
        assert_eq!(table_of(&it).1.iter().map(|c| c.size as usize).sum::<usize>(), grown + phys + 16);
        let c = Change { virt: Some(grown as u64), name: 1, hash32: None, ty: Some(5), bytes: vec![0; grown + phys + 8], raw: false };
        assert!(new_item(vec![(COL_LOC_RSC, loc.clone())], c, Form::Resource(2), &|c| c == COL_CHUNKS, 16).is_err());
        // without one (a text table), any length is its virtual block
        let mut text = vec![0u8; 24];
        text[..4].copy_from_slice(&0x0000_1004u32.to_le_bytes());
        let c = Change { virt: None, name: 1, hash32: None, ty: Some(5), bytes: bytes.clone(), raw: false };
        let it = new_item(vec![(COL_LOC_RSC, text.clone())], c, Form::Resource(2), &|c| c == COL_CHUNKS, 16).unwrap();
        assert_eq!(rd32(&it.raw.iter().find(|r| r.0 == COL_LOC_RSC).unwrap().1, 0), 4 | (virt + phys) as u32);
        // but a multiple of 16
        let c = Change { virt: None, name: 1, hash32: None, ty: Some(5), bytes: vec![0; 0x1238], raw: false };
        let err = new_item(vec![(COL_LOC_RSC, text)], c, Form::Resource(2), &|c| c == COL_CHUNKS, 16).err().unwrap();
        assert!(format!("{err}").contains("multiple of 16"), "{err}");
    }

    /// Whatever its block sizes, a replaced resource comes out as the game can place it
    /// (`verify::placement`), compressed or stored, under format 2 or 4: across the 64 KiB parts and
    /// the 8 and 32 MiB caps.
    #[test]
    fn replaced_resources_can_be_placed() {
        for (virt, phys) in [(16, 0), (0xFFF0, 0), (0x1_0000, 0x1_0010), (0x1_2340, 0x80_0000), (0x80_0010, 0xFFF0), (0x200_0010, 0x10)] {
            for (fmt, raw) in [(2, false), (2, true), (4, false), (4, true)] {
                let mut loc = vec![0u8; 24];
                loc[..4].copy_from_slice(&(0x8000_0003 | virt as u32).to_le_bytes());
                loc[4..8].copy_from_slice(&(phys as u32 | 3).to_le_bytes());
                let bytes: Vec<u8> = (0..virt + phys).map(|i| (i % 251) as u8).collect();
                let c = Change { virt: None, name: 1, hash32: None, ty: Some(5), bytes, raw };
                let it = new_item(vec![(COL_LOC_RSC, loc)], c, Form::Resource(fmt), &|c| c == COL_CHUNKS, 16).unwrap();
                let virt_now = (rd32(&it.raw.iter().find(|r| r.0 == COL_LOC_RSC).unwrap().1, 0) & 0x7FFF_FFF0) as u64;
                let (_, chunks) = table_of(&it);
                let e = crate::rpf::Entry {
                    name: 1, hash32: None, ty: Some(5), offset: 0, size: (virt + phys) as u64, stored: stored_len(&it),
                    cipher: None, chunks, chunk_fmt: fmt, digest: None, virt: virt_now,
                };
                assert_eq!(crate::verify::placement(&e), None, "virtual {virt:#x}, physical {phys:#x}, format {fmt}, stored {raw}");
            }
        }
    }

    /// Format-2 and format-4 descriptors as the game's archives have them (data.rpf and levels.rpf
    /// listings) decode, and are written back, bit for bit.
    #[test]
    fn game_descriptors_of_formats_2_and_4() {
        for (d, fmt, c) in [
            (0xF400_000F_0000_0038, 2, Chunk { stored: 227, pad: 13, size: 896, codec: 3 }),
            (0xCC00_02C4_0000_3000, 2, Chunk { stored: 11_325, pad: 3, size: 196_608, codec: 3 }),
            (0x0370_04AA_7013_0000, 4, Chunk { stored: 305_769, pad: 7, size: 1_245_184, codec: 3 }),
            (0x0000_0001_F000_01F0, 4, Chunk { stored: 496, pad: 0, size: 496, codec: 0 }),
        ] {
            assert_eq!(chunk_desc(d, fmt).unwrap(), c);
            assert_eq!(chunk_word(&c, fmt, 0x5550).unwrap(), d, "{d:016X}");
        }
    }

    /// A replaced entry keeps every column but the cipher, the chunk table (written anew) and the
    /// digest.
    #[test]
    fn replaced_entries_keep_their_other_columns() {
        let raw: RawValues = vec![
            (COL_CIPHER, vec![1; 64]),
            (COL_LOC, vec![0; 24]),
            (COL_NAME, vec![2; 8]),
            (TAG, vec![3; 8]),
            (ARRAY_COLUMNS[3], vec![4; 8]),
            (COL_CHUNKS, vec![5; 16]),
            (COL_DIGEST, vec![6; 8]),
        ];
        let c = Change { virt: None, name: 1, hash32: None, ty: None, bytes: b"new".to_vec(), raw: false };
        let it = new_item(raw.clone(), c, Form::Chunks(3), &|c| c == COL_CHUNKS, 16).unwrap();
        let kept: Vec<_> = it.raw.iter().filter(|r| r.0 != COL_CHUNKS).cloned().collect();
        assert_eq!(kept, raw[1..5].to_vec());
        assert_eq!(table_of(&it).0, (1, 8, 3));
    }

    /// New contents take the form of the entry they replace.
    #[test]
    fn files_keep_their_form() {
        let bytes: Vec<u8> = (0..150_000u32).map(|i| (i / 3 % 251) as u8).collect();
        let item = |form, raw| new_item(vec![(COL_NAME, vec![1; 8]), (COL_LOC, vec![0; 24])], Change { virt: None, name: 1, hash32: None, ty: None, bytes: bytes.clone(), raw }, form, &|c| c == COL_CHUNKS, 16).unwrap();
        // an ordinary file: 64 KB chunks under format 3, zlib where that is smaller
        let it = item(Form::Chunks(3), false);
        let Err(stored) = &it.src else { panic!() };
        let (head, chunks) = table_of(&it);
        assert_eq!((head, chunks.iter().map(|c| c.size).collect::<Vec<_>>()), ((3, 8, 3), vec![0x10000, 0x10000, 150_000 - 0x20000]));
        assert_eq!(unpack(stored, 0, &chunks), bytes);
        // each descriptor says where its chunk starts, in units of 16 from bit 32
        let t = &it.raw.iter().find(|r| r.0 == COL_CHUNKS).unwrap().1;
        let starts: Vec<u64> = chunks.iter().scan(0, |at, c| { let s = *at; *at += (c.stored + c.pad) as u64; Some(s) }).collect();
        assert_eq!((0..3).map(|k| (rd64(t, 8 + 8 * k) >> 32 & 0xFFF_FFFF) << 4).collect::<Vec<_>>(), starts);
        // uncompressed: stored chunks, the contents themselves
        let it = item(Form::Chunks(3), true);
        let Err(stored) = &it.src else { panic!() };
        assert!(table_of(&it).1.iter().all(|c| c.codec == 0));
        assert_eq!((&stored[..150_000], &raw_stored(&bytes, 0).unwrap()), (&bytes[..], stored));
        // under a format-4 table a file is one chunk; a larger one is refused (not seen in the game's archives)
        let small = Change { virt: None, name: 1, hash32: None, ty: None, bytes: bytes[..3000].to_vec(), raw: false };
        let it = new_item(vec![(COL_LOC, vec![0; 24])], small, Form::Chunks(4), &|c| c == COL_CHUNKS, 16).unwrap();
        let Err(stored) = &it.src else { panic!() };
        let (head, chunks) = table_of(&it);
        assert_eq!((head, unpack(stored, 0, &chunks)), ((1, 8, 4), bytes[..3000].to_vec()));
        let big = Change { virt: None, name: 1, hash32: None, ty: None, bytes: bytes.clone(), raw: false };
        assert!(new_item(vec![(COL_LOC, vec![0; 24])], big, Form::Chunks(4), &|c| c == COL_CHUNKS, 16).is_err());
        // a sound or a nested archive: no chunk table, whatever the archive's columns
        let it = item(Form::Plain, false);
        let Err(stored) = &it.src else { panic!() };
        assert!(it.raw.iter().all(|r| r.0 != COL_CHUNKS) && stored[..150_000] == bytes[..]);
        // a deflate-stored entry: one raw deflate stream, smaller than the contents
        let it = item(Form::Deflate, false);
        let Err(stored) = &it.src else { panic!() };
        let mut out = Vec::new();
        flate2::read::DeflateDecoder::new(&stored[..]).read_to_end(&mut out).unwrap();
        assert!(it.raw.iter().all(|r| r.0 != COL_CHUNKS) && stored.len() < bytes.len() && out == bytes);
        // what `mod live` writes is padded to 16 when the length is not a multiple of it
        let odd: Vec<u8> = (0..150_001u32).map(|i| (i % 251) as u8 | 1).collect();
        let s = raw_stored(&odd, 0).unwrap();
        assert_eq!((s.len(), &s[..150_001], s[150_001..].iter().all(|&b| b == 0)), (150_016, &odd[..], true));
    }

    const TAG: u64 = 0x9045_6C0F_BC4D_5746;

    /// An item with new contents `bytes` in `form`, named `name`, with the values `raw` besides its name.
    fn item(name: u64, ty: Option<u8>, mut raw: RawValues, bytes: &[u8], form: Form) -> Item {
        raw.push((COL_NAME, name.to_le_bytes().to_vec()));
        new_item(raw, Change { virt: None, name, hash32: None, ty, bytes: bytes.to_vec(), raw: false }, form, &|c| c == COL_CHUNKS, 16).unwrap()
    }

    /// A location record of `kind` (24 bytes, or 20 for a resource of `virt` and `phys` bytes) of type
    /// `ty`; `deflate` sets the flag byte after the type byte.
    fn loc(kind: u64, ty: u8, virt: u32, phys: u32, deflate: bool) -> (u64, Vec<u8>) {
        let mut v = vec![0u8; if kind == COL_LOC_RSC { 20 } else { 24 }];
        if kind == COL_LOC_RSC {
            v[..4].copy_from_slice(&virt.to_le_bytes());
            v[4..8].copy_from_slice(&phys.to_le_bytes());
            v[0x10] = ty;
        } else {
            v[6] = deflate as u8;
        }
        (kind, v)
    }

    /// An archive file at `path` holding `items` under the columns `cols` (hash, stride; the main ones,
    /// then the last `ntr` trailer ones, each part sorted) and header +0x0C = 0x5870. An array value of
    /// an item gives where its array starts in `arrays`, which holds a run per column (`runs`: start
    /// and end in `arrays`).
    fn synthetic(path: &std::path::Path, cols: &[(u64, u16)], ntr: u8, mut items: Vec<Item>, arrays: &[u8], runs: &[(u64, usize, usize)]) {
        empty_archive(path, cols);
        let mut toc = std::fs::read(path).unwrap();
        toc[0x22] = ntr;
        toc[0x0C] = 0x70;
        toc[0x0D] = 0x58;
        let base = toc.len();
        toc.extend_from_slice(arrays);
        for it in &mut items {
            for (c, v) in &mut it.raw {
                // offsets in `arrays` made places in the TOC (and a COL_BLOCKS value's own place)
                for k in array_field(*c).into_iter().chain((*c == COL_BLOCKS).then_some(8)) {
                    let t = rd32(v, k) + base as u32;
                    v[k..k + 4].copy_from_slice(&t.to_le_bytes());
                }
            }
        }
        let runs: Vec<_> = runs.iter().map(|r| (r.0, base + r.1, base + r.2)).collect();
        let h = Header { raw: toc[..0x40].try_into().unwrap() };
        let (mut f, offs) = lay_out(&toc, &h, &items, &runs, None).unwrap();
        for (it, &o) in items.iter().zip(&offs) {
            let Err(b) = &it.src else { panic!("new contents") };
            f.resize(f.len().max(o as usize + b.len()), 0);
            f[o as usize..o as usize + b.len()].copy_from_slice(b);
        }
        std::fs::write(path, f).unwrap();
    }

    /// Each entry's arrays in a TOC (decrypted) as the game finds them: at the value's address plus its
    /// offset, `count & 0x1FFFFFFF` elements of `count >> 29` bytes, or where that is 0 of the size
    /// measured in the game's archives; for COL_BLOCKS each element's key and its block (at the
    /// value's address plus the element's offset), with its list where TOC chunk 11 names the kind. By (entry index, column).
    fn arrays(toc: &[u8]) -> std::collections::BTreeMap<(usize, u64), Vec<u8>> {
        let h = Header { raw: toc[..0x40].try_into().unwrap() };
        let (_, _, raws) = parse_toc(&h, toc, true).unwrap(); // array values: value address + offset
        let get = |t: usize, n: usize| toc.get(t..t + n).expect("an array inside the TOC").to_vec();
        let kinds = block_kinds(&h, toc).unwrap();
        let block = |key: u32, at: usize, len: usize| match kinds.get(key as usize) {
            Some(k) => block_with_list(toc, *k, at, len).unwrap().to_vec(),
            None => get(at, len),
        };
        let mut out = std::collections::BTreeMap::new();
        for (i, raw) in raws.into_iter().enumerate() {
            for (c, v) in raw.into_iter().filter(|r| array_field(r.0).is_some()) {
                let got = match c {
                    COL_EA2E => get(rd32(&v, 4) as usize, 4 * rd32(&v, 8) as usize),
                    COL_BLOCKS => {
                        let (t, n, at) = (rd32(&v, 0) as usize, rd32(&v, 4) as usize, rd32(&v, 8) as usize);
                        (t..t + 12 * n).step_by(12).flat_map(|e| [get(e, 4), block(rd32(toc, e), at + rd32(toc, e + 4) as usize, rd32(toc, e + 8) as usize)].concat()).collect()
                    }
                    _ => {
                        let size = match (rd32(&v, 4) >> 29, c) { (0, 0x14BB_5EE5_D9F2_9CA6) => 8, (0, _) => 4, (s, _) => s as usize };
                        get(rd32(&v, 0) as usize, (rd32(&v, 4) & 0x1FFF_FFFF) as usize * size)
                    }
                };
                out.insert((i, c), got);
            }
        }
        out
    }

    /// The trailer columns of the map metadata archives come through rebuilds: their arrays, and the
    /// blocks a COL_BLOCKS element finds from its value's address, which moves.
    #[test]
    fn map_metadata_columns_are_carried_through_rebuilds() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-blocks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p0, p1) = (dir.join("0.rpf"), dir.join("1.rpf"));
        let cols = [(COL_LOC, 24), (COL_NAME, 8), (COL_CHUNKS, 8), (COL_HASHES, 8), (COL_BLOCKS, 8), (COL_EA2E, 12)];
        // runs: a u32 at 0; two elements at 16 (keys 3 and 9) whose blocks are at 48 and 56; a u32 at 64
        let mut arr = vec![0u8; 80];
        arr[..4].copy_from_slice(&0xAABB_CCDDu32.to_le_bytes());
        for (e, key, at, len) in [(16, 3u32, 48u32, 8u32), (28, 9, 56, 5)] {
            arr[e..e + 12].copy_from_slice(&[key, at, len].map(u32::to_le_bytes).concat());
        }
        arr[48..61].copy_from_slice(b"blockoneblkt2");
        let runs = [(COL_HASHES, 0, 16), (COL_BLOCKS, 16, 64), (COL_EA2E, 64, 80)];
        let blocks = (COL_BLOCKS, [16u32, 2, 0].map(u32::to_le_bytes).concat()); // the value lay at 0 of `arr`
        let raw = vec![loc(COL_LOC, 0xFF, 0, 0, false), (COL_HASHES, [0u32, 1].map(u32::to_le_bytes).concat()), blocks, (COL_EA2E, [7u32, 64, 1].map(u32::to_le_bytes).concat())];
        let items = vec![item(0x11, None, raw, b"one", Form::Chunks(3)), item(0x22, None, vec![loc(COL_LOC, 0xFF, 0, 0, false)], b"two", Form::Chunks(3))];
        synthetic(&p0, &cols, 3, items, &arr, &runs);
        let a0 = Archive::open(&exe, &p0).unwrap();
        let (toc0, _) = a0.raw_toc(&exe).unwrap();
        let before = arrays(&toc0);
        let want = [((0, COL_HASHES), arr[..4].to_vec()), ((0, COL_BLOCKS), [&arr[16..20], b"blockone", &arr[28..32], b"blkt2"].concat()), ((0, COL_EA2E), vec![0; 4])];
        assert_eq!(before, want.into_iter().collect());
        // the other entry replaced and a third added: the values move, the blocks are found again
        let changes = vec![
            Change { virt: None, name: 0x22, hash32: None, ty: None, bytes: b"TWO!".to_vec(), raw: false },
            Change { virt: None, name: 0x33, hash32: None, ty: None, bytes: b"three".to_vec(), raw: false },
        ];
        rebuild(&exe, &a0, changes, &mut std::fs::File::create(&p1).unwrap()).unwrap();
        let a1 = Archive::open(&exe, &p1).unwrap();
        let (toc1, raws1) = a1.raw_toc(&exe).unwrap();
        assert_eq!(arrays(&toc1), before);
        // a block outside the column's run is refused: a rebuild would not move it with its value
        let h1 = Header { raw: toc1[..0x40].try_into().unwrap() };
        assert!(array_runs(&h1, &toc1).is_ok());
        let t = rd32(&raws1[0].iter().find(|r| r.0 == COL_BLOCKS).unwrap().1, 0) as usize;
        let mut bad = toc1.clone();
        bad[t + 4..t + 8].copy_from_slice(&0x10u32.to_le_bytes());
        let err = format!("{:#}", array_runs(&h1, &bad).err().unwrap());
        assert!(err.contains("a block outside its run"), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The arrays of every entry come through a rebuild that replaces one entry and adds another, in
    /// main and trailer columns, and a replaced entry keeps its other columns.
    #[test]
    fn array_columns_are_carried_through_rebuilds() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-arrays-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p0, p1) = (dir.join("0.rpf"), dir.join("1.rpf"));
        let [a14b, _, _, a97, ad0, _] = ARRAY_COLUMNS;
        let cols = [(COL_LOC, 24), (COL_NAME, 8), (TAG, 8), (a97, 8), (ad0, 8), (COL_CHUNKS, 8), (a14b, 8), (COL_DIGEST, 8)];
        // runs: u16s at 0 (shared by two entries) and bytes at 8, floats at 20 (4 mod 16), 8-byte elements at 32
        let mut arr = vec![0u8; 48];
        arr[..6].copy_from_slice(&[1, 0, 2, 0, 3, 0]);
        arr[8..12].copy_from_slice(&[7, 0, 8, 0]);
        arr[20..28].copy_from_slice(&[0, 0, 0x80, 0x3F, 0, 0, 0, 0x40]);
        arr[32..40].copy_from_slice(&[9; 8]);
        let runs = [(a97, 0, 16), (ad0, 20, 32), (a14b, 32, 48)];
        let ptr = |c: u64, t: u32, n: u32| (c, [t.to_le_bytes(), n.to_le_bytes()].concat());
        let l = || loc(COL_LOC, 0xFF, 0, 0, false);
        let items = vec![
            item(0x11, None, vec![l(), (TAG, vec![0xD4; 8]), ptr(a97, 0, 0x4000_0003), ptr(ad0, 20, 2)], b"one", Form::Chunks(3)),
            item(0x22, None, vec![l(), (TAG, vec![0xF7; 8]), ptr(a97, 0, 0x4000_0003)], b"two", Form::Chunks(3)),
            item(0x33, None, vec![l(), ptr(a97, 8, 0x2000_0004), ptr(a14b, 32, 1)], b"three", Form::Chunks(3)),
            item(0x44, None, vec![l()], b"four", Form::Chunks(3)),
        ];
        synthetic(&p0, &cols, 2, items, &arr, &runs);
        let a0 = Archive::open(&exe, &p0).unwrap();
        let (toc0, raws0) = a0.raw_toc(&exe).unwrap();
        let before = arrays(&toc0);
        let want = [((0, a97), &arr[..6]), ((0, ad0), &arr[20..28]), ((1, a97), &arr[..6]), ((2, a97), &arr[8..12]), ((2, a14b), &arr[32..40])];
        assert_eq!(before, want.iter().map(|(k, v)| (*k, v.to_vec())).collect());
        // the float run kept its alignment mod 16, and header +0x0C is 0
        assert_eq!(rd32(&raws0[0].iter().find(|r| r.0 == ad0).unwrap().1, 0) % 16, 4);
        assert_eq!(rd32(&toc0, 0x0C), 0);
        // refused: a target in another column's run, and bytes among the chunk tables that no table holds
        let h0 = Header { raw: toc0[..0x40].try_into().unwrap() };
        assert!(array_runs(&h0, &toc0).is_ok());
        let find = |pat: &[u8]| toc0.windows(pat.len()).position(|w| w == pat).unwrap();
        let mut bad = toc0.clone();
        let row = find(&0x2000_0004u32.to_le_bytes()) - 4; // entry 2's row of a97
        let float = rd32(&raws0[0].iter().find(|r| r.0 == ad0).unwrap().1, 0) as usize + 4; // inside ad0's run
        bad[row..row + 4].copy_from_slice(&((float - row) as u32).to_le_bytes());
        let err = format!("{:#}", array_runs(&h0, &bad).err().unwrap());
        assert!(err.contains("outside its run"), "{err}");
        let mut bad = toc0.clone();
        let n = find(&[1, 0, 8, 3]); // a chunk row's count, byte 8 and format: its table now holds none
        bad[n] = 0;
        let err = format!("{:#}", array_runs(&h0, &bad).err().unwrap());
        assert!(err.contains("among the chunk tables"), "{err}");

        let changes = || vec![
            Change { virt: None, name: 0x22, hash32: None, ty: None, bytes: b"TWO!".to_vec(), raw: false },
            Change { virt: None, name: 0x55, hash32: None, ty: None, bytes: b"five".to_vec(), raw: false },
        ];
        check(&exe, &a0, changes()).unwrap();
        rebuild(&exe, &a0, changes(), &mut std::fs::File::create(&p1).unwrap()).unwrap();
        let a1 = Archive::open(&exe, &p1).unwrap();
        let (toc1, raws1) = a1.raw_toc(&exe).unwrap();
        assert_eq!(arrays(&toc1), before);
        let get = |n: u64| a1.read(&exe, a1.entries.iter().find(|e| e.name == n).unwrap()).unwrap();
        assert_eq!((get(0x11), get(0x22), get(0x55)), (b"one".to_vec(), b"TWO!".to_vec(), b"five".to_vec()));
        // the replaced entry kept its tag
        let i = a1.entries.iter().position(|e| e.name == 0x22).unwrap();
        assert_eq!(raws1[i].iter().find(|r| r.0 == TAG).unwrap().1, vec![0xF7; 8]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A run of empty arrays has no bytes, and its rows still point into the new TOC and not into the old one.
    #[test]
    fn an_empty_run_gets_its_new_place() {
        let toc = [0u8; 400];
        let col = ARRAY_COLUMNS[3];
        let k = array_field(col).unwrap();
        let row = [320u32.to_le_bytes(), [0; 4]].concat();
        let vals = section(&toc, &[(col, 8, 0, 0)], &[vec![row.clone(), row]], 0..1, 64, &[(col, 320, 320)], &mut [0]).unwrap();
        assert_eq!((k, vals.len()), (0, 16));
        assert_eq!((rd32(&vals, 0), rd32(&vals, 8)), (16, 8));
    }

    /// Out-of-line data that no known column points at is refused, by check and rebuild alike.
    #[test]
    fn unknown_out_of_line_data_is_refused() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-unknown-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p0 = dir.join("0.rpf");
        let a97 = ARRAY_COLUMNS[3];
        // 8 bytes nothing points at, then the array
        let arr = [0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 1, 0, 2, 0, 0, 0, 0, 0];
        let ptr = (a97, [8u32.to_le_bytes(), 2u32.to_le_bytes()].concat());
        let items = vec![item(0x11, None, vec![loc(COL_LOC, 0xFF, 0, 0, false), ptr], b"one", Form::Chunks(3))];
        synthetic(&p0, &[(COL_LOC, 24), (COL_NAME, 8), (a97, 8), (COL_CHUNKS, 8)], 0, items, &arr, &[(a97, 0, 16)]);
        let a0 = Archive::open(&exe, &p0).unwrap();
        let e1 = format!("{:#}", check(&exe, &a0, vec![]).err().unwrap());
        let e2 = format!("{:#}", rebuild(&exe, &a0, vec![], &mut std::io::sink()).err().unwrap());
        assert!(e1.contains("0.rpf") && e1.contains("no known column points at") && e1 == e2, "{e1} / {e2}");
        // a column not known to hold no pointer, here a made-up one { u32, u32 offset, u32 count }
        // whose array is the one zero u32 after the rows
        let ea = 0x0123_4567_89AB_CDEF;
        let p1 = dir.join("1.rpf");
        let items = vec![item(0x11, None, vec![loc(COL_LOC, 0xFF, 0, 0, false), (ea, [1u32, 0x18, 1].iter().flat_map(|x| x.to_le_bytes()).collect())], b"one", Form::Chunks(3))];
        synthetic(&p1, &[(COL_LOC, 24), (COL_NAME, 8), (COL_CHUNKS, 8), (ea, 12)], 1, items, &[], &[]);
        let a1 = Archive::open(&exe, &p1).unwrap();
        let e = format!("{:#}", check(&exe, &a1, vec![]).err().unwrap());
        assert!(e.contains("1.rpf") && e.contains("0123456789ABCDEF"), "{e}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Added entries take the first file form of their type (never a deflate stream; the archive's
    /// chunk form when there is none), Plain as nested archives; adding where every entry of the type
    /// is a resource is refused. A resource with a physical block is replaced only by contents of its
    /// length. Resources read back through rebuild and Archive::read. A change replaces the entry of
    /// its name and type. check says what rebuild does.
    #[test]
    fn entries_are_taken_out_and_renamed() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-edits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p0, p1) = (dir.join("0.rpf"), dir.join("1.rpf"));
        let cols = [(COL_LOC, 24), (COL_NAME, 8), (COL_HASH32, 4), (COL_CHUNKS, 8)];
        let items = vec![
            item(1, Some(7), vec![loc(COL_LOC, 7, 0, 0, false), (COL_HASH32, 11u32.to_le_bytes().to_vec())], b"one", Form::Chunks(3)),
            item(2, Some(7), vec![loc(COL_LOC, 7, 0, 0, false), (COL_HASH32, 22u32.to_le_bytes().to_vec())], b"two", Form::Chunks(3)),
            item(3, Some(7), vec![loc(COL_LOC, 7, 0, 0, false), (COL_HASH32, 33u32.to_le_bytes().to_vec())], b"three", Form::Chunks(3)),
        ];
        synthetic(&p0, &cols, 0, items, &[], &[]);
        let a = Archive::open(&exe, &p0).unwrap();
        let edits = Edits { delete: vec![(2, None)], rename: vec![((3, Some(7)), 9, Some(99))], ..Default::default() };
        let mut out = Vec::new();
        rebuild_edits(&exe, &a, vec![], &edits, &mut out).unwrap();
        std::fs::write(&p1, &out).unwrap();
        let b = Archive::open(&exe, &p1).unwrap();
        let got: Vec<(u64, Option<u32>, Vec<u8>)> = b.entries.iter().map(|e| (e.name, e.hash32, b.read(&exe, e).unwrap())).collect();
        assert_eq!(got, [(1, Some(11), b"one".to_vec()), (9, Some(99), b"three".to_vec())]);
        let err = |e: Edits| format!("{:#}", check_edits(&exe, &a, vec![], &e).unwrap_err());
        assert!(err(Edits { delete: vec![(5, None)], ..Default::default() }).contains("entry 0000000000000005 is not in it"));
        assert!(err(Edits { rename: vec![((3, None), 1, Some(1))], ..Default::default() }).contains("another entry has it"));
        let c = Change { name: 2, hash32: None, ty: Some(7), bytes: b"x".to_vec(), raw: false, virt: None };
        assert!(format!("{:#}", check_edits(&exe, &a, vec![c], &Edits { delete: vec![(2, None)], ..Default::default() }).unwrap_err()).contains("both replaced and taken out"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Another program may put a new file in the place of an archive that is open here: what is copied comes from the
    /// file the table came from, and opening the path again reads the new one.
    #[test]
    fn an_archive_replaced_while_open_is_copied_from_its_own_file() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-replaced-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.rpf");
        let one = |name, bytes: &[u8]| item(name, Some(7), vec![loc(COL_LOC, 7, 0, 0, false)], bytes, Form::Chunks(3));
        let cols = [(COL_LOC, 24), (COL_NAME, 8), (COL_CHUNKS, 8)];
        synthetic(&p, &cols, 0, vec![one(1, &b"first".repeat(100)), one(2, b"second")], &[], &[]);
        let a = Archive::open(&exe, &p).unwrap();
        synthetic(&dir.join("b.rpf"), &cols, 0, vec![one(5, b"5"), one(6, b"another file")], &[], &[]);
        std::fs::rename(dir.join("b.rpf"), &p).unwrap();
        let c = Change { name: 3, hash32: None, ty: Some(7), bytes: b"third".to_vec(), raw: false, virt: None };
        let mut out = Vec::new();
        rebuild(&exe, &a, vec![c], &mut out).unwrap();
        std::fs::write(dir.join("c.rpf"), &out).unwrap();
        let read = |p: &std::path::Path| -> Vec<(u64, Vec<u8>)> {
            let a = Archive::open(&exe, p).unwrap();
            a.entries.iter().map(|e| (e.name, a.read(&exe, e).unwrap_or_else(|e| format!("{e:#}").into()))).collect()
        };
        let mut got = vec![read(&dir.join("c.rpf"))];
        // the old code read this path's table through the handle it kept
        got.extend(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&p))));
        assert_eq!(got, [vec![(1, b"first".repeat(100)), (2, b"second".to_vec()), (3, b"third".to_vec())], vec![(5, b"5".to_vec()), (6, b"another file".to_vec())]]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// New entries that share a name are written in one order, by type: the same changes give the same bytes.
    #[test]
    fn the_same_changes_give_the_same_archive() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-same-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.rpf");
        empty_archive(&p, &[(COL_LOC, 24), (COL_NAME, 8)]);
        let a = Archive::open(&exe, &p).unwrap();
        let build = || {
            let changes = [1, 2, 3].map(|ty| Change { name: 1, hash32: None, ty: Some(ty), bytes: vec![ty; 5], raw: false, virt: None });
            let mut out = Vec::new();
            rebuild(&exe, &a, changes.into(), &mut out).unwrap();
            out
        };
        let first = build();
        assert!((0..40).all(|_| build() == first));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An entry without a type is taken out alone when another of its name has one: `repack --only` with a file for
    /// the typed one asks for that.
    #[test]
    fn an_untyped_entry_is_taken_out_alone() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-untyped-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.rpf");
        empty_archive(&p, &[(COL_LOC, 24), (COL_NAME, 8)]);
        let change = |ty, b: &[u8]| Change { name: 1, hash32: None, ty, bytes: b.to_vec(), raw: false, virt: None };
        let build = |from: &str, to: &str, changes, edits: &Edits| {
            let mut out = Vec::new();
            rebuild_edits(&exe, &Archive::open(&exe, &dir.join(from))?, changes, edits, &mut out)?;
            Ok::<_, anyhow::Error>(std::fs::write(dir.join(to), out)?)
        };
        build("a.rpf", "b.rpf", vec![change(None, b"untyped"), change(Some(2), b"typed")], &Edits::default()).unwrap();
        build("b.rpf", "c.rpf", vec![change(Some(2), b"new")], &Edits { delete: vec![(1, None)], ..Default::default() }).unwrap();
        let c = Archive::open(&exe, &dir.join("c.rpf")).unwrap();
        assert_eq!(c.entries.iter().map(|e| (e.ty, c.read(&exe, e).unwrap())).collect::<Vec<_>>(), [(Some(2), b"new".to_vec())]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two entries cannot take one name: the archive would hold two that nothing tells apart.
    #[test]
    fn two_renames_to_one_name_are_refused() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-rename-twice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("0.rpf");
        let one = |name, bytes| item(name, Some(7), vec![loc(COL_LOC, 7, 0, 0, false)], bytes, Form::Chunks(3));
        synthetic(&p, &[(COL_LOC, 24), (COL_NAME, 8), (COL_CHUNKS, 8)], 0, vec![one(1, b"one"), one(3, b"three")], &[], &[]);
        let a = Archive::open(&exe, &p).unwrap();
        let to = |x, y| check_edits(&exe, &a, vec![], &Edits { rename: vec![((1, None), x, Some(9)), ((3, None), y, Some(9))], ..Default::default() });
        to(9, 10).unwrap();
        assert!(format!("{:#}", to(9, 9).unwrap_err()).contains("cannot both take the name 0000000000000009"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two of the location columns keep an offset and a length as 32 bits of 16-byte units (64 GiB). One
    /// that does not fit is refused, not cut to its low bits.
    #[test]
    fn a_place_past_a_location_columns_range_is_refused() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-far-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (kind, past) in [(COL_LOC, 1u64 << 44), (COL_LOC_ALT, 1 << 36), (COL_LOC_RSC, 1 << 36)] {
            let p = dir.join("0.rpf");
            let stride = if kind == COL_LOC_RSC { 20 } else { 24 };
            let items = || vec![item(1, Some(7), vec![loc(kind, 7, 0x10, 0, false)], b"one", Form::Plain)];
            synthetic(&p, &[(kind, stride), (COL_NAME, 8)], 0, items(), &[], &[]);
            let a = Archive::open(&exe, &p).unwrap();
            let (toc, _) = a.raw_toc(&exe).unwrap();
            let h = &a.header;
            let desc0 = align(0x40 + align(h.chunk_dir_len() as usize * 8, 16) + h.chunk_data_len() as usize, 16);
            let cols: Vec<_> = (0..2).map(|j| { let o = desc0 + j * 24; (rd64(&toc, o), rd16(&toc, o + 16), rd16(&toc, o + 18), rd32(&toc, o + 20)) }).collect();
            let at = |off: u64| serialize(&toc, h, &cols, 2, &items(), &[off], &[], None);
            at(past - 16).unwrap();
            assert!(at(past).is_err(), "an offset of 0x{past:X} in column {kind:016x}");
            let mut long = items();
            long[0].src = Ok((0, past));
            assert!(serialize(&toc, h, &cols, 2, &long, &[0x1000], &[], None).is_err(), "a length of 0x{past:X} in column {kind:016x}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Packed bytes with one byte changed are refused, unless they still unpack to the same (a copy from further back can);
    /// so are those of other or longer contents.
    #[test]
    fn a_packed_piece_with_one_byte_changed_is_refused() {
        let piece: Vec<u8> = (0..3000u32).map(|i| (i / 3 % 251) as u8 ^ (i.wrapping_mul(2654435761) >> 30) as u8).collect();
        let ok = |z: &[u8], p: &[u8]| unpacks_to(flate2::read::ZlibDecoder::new(z), p).is_ok();
        let same = |z: &[u8]| {
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(z), &mut out).is_ok() && out == piece
        };
        for z in [zlib(&piece).unwrap(), tight_zlib(&piece, 1).unwrap(), tight_zlib(&piece, 15).unwrap()] {
            assert!(ok(&z, &piece));
            let mut refused = 0;
            for i in 0..z.len() {
                let mut bad = z.clone();
                bad[i] ^= 0xFF;
                assert_eq!(ok(&bad, &piece), same(&bad), "byte {i} of {}", z.len());
                refused += !ok(&bad, &piece) as usize;
            }
            assert!(refused * 100 > z.len() * 99, "{refused} of {}", z.len());
            assert!(!ok(&z[..z.len() - 5], &piece) && !ok(&z, &piece[..2999]) && !ok(&z, &[&piece[..], &[0]].concat()));
            let mut other = piece.clone();
            other[1500] ^= 1;
            assert!(!ok(&z, &other));
        }
    }

    /// A large chunk is packed in parts, and any zlib reader gets the chunk back: what packs well, badly, not at all and
    /// hardly at the edges of the parts.
    #[test]
    fn a_large_chunk_packed_in_parts_unpacks() {
        let noise = |i: u32| (i.wrapping_mul(2654435761).wrapping_add(i >> 7) >> 13) as u8;
        let kinds: [&dyn Fn(u32) -> u8; 4] = [&|_| 7, &|i| (i / 5 % 97) as u8, &noise, &|i| if i >> 16 & 1 == 0 { (i / 5 % 97) as u8 } else { noise(i) }];
        let o = zopfli::Options { iteration_count: std::num::NonZeroU64::new(1).unwrap(), ..Default::default() };
        for (k, f) in kinds.iter().enumerate() {
            let all: Vec<u8> = (0..3 * TIGHT_PART as u32 + 1).map(f).collect();
            for n in [TIGHT_PART, TIGHT_PART + 1, 2 * TIGHT_PART, 3 * TIGHT_PART + 1] {
                let piece = &all[..n];
                let z = tight_parts(piece, o).unwrap();
                unpacks_to(flate2::read::ZlibDecoder::new(&z[..]), piece).unwrap_or_else(|e| panic!("kind {k}, {n} bytes: {e:#}"));
                // the reader stops at the end of the stream, so nothing may be left behind it
                let mut whole = flate2::Decompress::new(true);
                let mut out = vec![0; n];
                assert_eq!(whole.decompress(&z, &mut out, flate2::FlushDecompress::Finish).unwrap(), flate2::Status::StreamEnd);
                assert_eq!((whole.total_in(), whole.total_out()), (z.len() as u64, n as u64), "kind {k}, {n} bytes");
                let by_zlib = zlib(piece).unwrap();
                assert_eq!(z[z.len() - 4..], by_zlib[by_zlib.len() - 4..], "the checksum");
            }
        }
    }

    /// However many cores there are, and inside another chunk's turn, a chunk packed in parts gets the same bytes.
    #[test]
    fn the_number_of_cores_does_not_change_the_bytes() {
        let piece: Vec<u8> = (0..5 * TIGHT_PART as u32 + 9).map(|i| (i / 5 % 97) as u8 ^ (i >> 15) as u8).collect();
        let o = zopfli::Options { iteration_count: std::num::NonZeroU64::new(1).unwrap(), ..Default::default() };
        let one_by_one: Vec<Vec<u8>> = piece.chunks(TIGHT_PART).enumerate().map(|(k, p)| tight_part(p, o, k == 5).unwrap()).collect();
        for cores in [1, 2, 3, 4, 16] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(cores).build().unwrap();
            // on the cores there are where it is called, and on their own
            for own in [None, Some(&pool)] {
                let z = pool.install(|| tight_parts_on(own, &piece, o)).unwrap();
                assert!(z[2..z.len() - 4] == one_by_one.concat(), "{cores} cores");
                let three = side_by_side(&[0, 1, 2], |_, _| tight_parts_on(own, &piece, o)).unwrap();
                let within = pool.install(|| side_by_side(&[0, 1, 2], |_, _| tight_parts_on(own, &piece, o))).unwrap();
                assert!(three.iter().chain(&within).all(|t| *t == z), "{cores} cores, three at once");
            }
        }
    }

    /// Only a chunk larger than any text table's is packed in parts: one of up to that size is what zopfli makes of it.
    #[test]
    fn a_chunk_is_packed_whole_up_to_the_size_of_the_text_tables() {
        let o = zopfli::Options { iteration_count: std::num::NonZeroU64::new(1).unwrap(), ..Default::default() };
        let all: Vec<u8> = (0..TIGHT_WHOLE as u32 + 1).map(|i| (i / 5 % 97) as u8 ^ (i >> 18) as u8).collect();
        let mut whole = Vec::new();
        zopfli::compress(o, zopfli::Format::Zlib, &all[..TIGHT_WHOLE], &mut whole).unwrap();
        assert!(tight_zlib(&all[..TIGHT_WHOLE], 1).unwrap() == whole);
        assert!(tight_zlib(&all, 1).unwrap() == tight_parts(&all, o).unwrap());
    }

    /// Pieces made side by side come out in order, and the first one in order that fails gives the error.
    #[test]
    fn pieces_side_by_side_keep_their_order() {
        let items: Vec<usize> = (0..200).collect();
        let slow = |k: usize| std::thread::sleep(std::time::Duration::from_micros(200 * (k % 7) as u64));
        assert_eq!(side_by_side(&items, |k, &t| { slow(k); Ok((k, t * 2)) }).unwrap(), items.iter().map(|&t| (t, t * 2)).collect::<Vec<_>>());
        for bad in [vec![0], vec![199], vec![31, 30, 150], vec![60, 61, 62, 63]] {
            let r = side_by_side(&items, |k, _| { slow(k); ensure!(!bad.contains(&k), "piece {k}"); Ok(k) });
            assert_eq!(r.unwrap_err().to_string(), format!("piece {}", bad.iter().min().unwrap()));
        }
        assert!(side_by_side(&[] as &[u8], |_, _| Ok(1)).unwrap().is_empty());
    }

    /// A file and a resource of many chunks are stored as their pieces packed one after the other are.
    #[test]
    fn chunks_packed_side_by_side_are_the_same() {
        // pieces that pack well, badly and not at all
        let bytes: Vec<u8> = (0..0x48_0000u32).map(|i| if i >> 16 & 1 == 0 { (i / 5 % 97) as u8 } else { (i.wrapping_mul(2654435761) >> 13) as u8 }).collect();
        for compress in [true, false] {
            let one_by_one = |lead: usize, sizes: &[usize], fmt: u8| {
                let (mut out, mut table, mut at) = (vec![0u8; lead], Vec::new(), 0);
                for &n in sizes {
                    let (codec, data) = pack(&bytes[at..at + n], compress).unwrap();
                    push_chunk(&mut out, lead, &mut table, &data, n, codec, fmt).unwrap();
                    at += n;
                }
                (out, table)
            };
            assert!(file_chunks(&bytes, 3, compress).unwrap() == one_by_one(0, &[CHUNK; 0x48], 3), "a file, compress {compress}");
            let virt = 0x12_0000;
            let mut sizes = Vec::new();
            block_chunks(virt, 0x200_0000, &mut sizes);
            block_chunks(bytes.len() - virt, 0x200_0000, &mut sizes);
            assert!(sizes.len() > 1, "{sizes:?}");
            assert!(resource_chunks(&bytes, virt, 2, compress).unwrap() == one_by_one(LEAD, &sizes, 2), "a resource, compress {compress}");
        }
    }

    #[test]
    fn in_place_writes_keep_the_table() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-inplace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p0, p1) = (dir.join("0.rpf"), dir.join("1.rpf"));
        let cols = [(COL_LOC, 24), (COL_NAME, 8), (COL_LOC_RSC, 20), (COL_CHUNKS, 8)];
        let file: Vec<u8> = (0..150_000u32).map(|i| (i / 3 % 251) as u8).collect();
        let pixels: Vec<u8> = (0..0x2_0040u32).map(|i| (i % 13) as u8).collect();
        let items = vec![
            item(5, Some(5), vec![loc(COL_LOC_RSC, 5, 0x40, 0x2_0000, false)], &pixels, Form::Resource(2)),
            item(7, Some(7), vec![loc(COL_LOC, 7, 0, 0, false)], &file, Form::Chunks(3)),
            item(9, Some(9), vec![loc(COL_LOC, 9, 0, 0, true)], &[9; 1000], Form::Deflate),
            item(7, Some(11), vec![loc(COL_LOC, 11, 0, 0, false)], b"sound", Form::Plain),
        ];
        synthetic(&p0, &cols, 0, items, &[], &[]);
        let a = Archive::open(&exe, &p0).unwrap();
        // the second 64 KB of the file and the pixels' first block changed, the rest as it was
        let mut file2 = file.clone();
        file2[0x10000..0x20000].fill(0);
        let mut pixels2 = pixels.clone();
        pixels2[0x40..0x1040].fill(1);
        let ch = |name, ty, bytes: Vec<u8>| Change { name, hash32: None, ty: Some(ty), bytes, raw: false, virt: None };
        let changes = vec![ch(5, 5, pixels2.clone()), ch(7, 7, file2.clone()), ch(9, 9, vec![8; 1000]), ch(7, 11, b"SOUND".to_vec())];
        let plan = patch_plan(&exe, &a, &changes).unwrap();
        let mut out = Vec::new();
        patch(&a, &plan, &mut out).unwrap();
        std::fs::write(&p1, &out).unwrap();
        let old = std::fs::read(&p0).unwrap();
        let toc = a.header.toc_size() as usize;
        assert_eq!((out.len(), &out[..toc]), (old.len(), &old[..toc]), "the same length and the same table of contents");
        let b = Archive::open(&exe, &p1).unwrap();
        let got: Vec<Vec<u8>> = b.entries.iter().map(|e| b.read(&exe, e).unwrap()).collect();
        assert_eq!(got, [pixels2, file2, vec![8; 1000], b"SOUND".to_vec()]);
        // a chunk that did not change keeps its stored bytes
        let (e0, e1) = (&a.entries[1], &b.entries[1]);
        assert_eq!(a.read_raw(e0).unwrap()[..e0.chunks[0].stored as usize], b.read_raw(e1).unwrap()[..e1.chunks[0].stored as usize]);
        // what does not fit is refused, with the reason
        let err = |c: Vec<Change>| format!("{:#}", patch_plan(&exe, &a, &c).unwrap_err());
        assert!(err(vec![ch(7, 11, b"sounds".to_vec())]).contains("is 5 bytes, the new contents 6"));
        assert!(err(vec![ch(0x77, 7, b"new".to_vec())]).contains("an added entry changes the table of contents"));
        let noise: Vec<u8> = (0..1000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        assert!(err(vec![ch(9, 9, noise)]).contains("bytes stored, and the entry has"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A changed chunk is stored with the fewest passes that make it fit where the old one was, and reads back.
    #[test]
    fn a_changed_chunk_takes_the_first_passes_that_fit() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-passes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p0, p1) = (dir.join("0.rpf"), dir.join("1.rpf"));
        // blocks of a texture: a few colours that repeat, with noise between
        let mut x = 1u32;
        let new: Vec<u8> = (0..0x8000u32).map(|i| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); if x >> 29 < 3 { (x >> 24) as u8 & 0x3F } else { (i % 16 * (i / 640 % 7)) as u8 } }).collect();
        let sizes = [zlib(&new).unwrap(), tight_zlib(&new, 1).unwrap(), tight_zlib(&new, 15).unwrap()];
        let [z, one, more] = &sizes;
        assert!(z.len() > one.len() && one.len() > more.len(), "{:?}", sizes.each_ref().map(Vec::len));
        let noise: Vec<u8> = (0..0x8000).map(|_| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 24) as u8 }).collect();
        for (k, want) in sizes.iter().enumerate() {
            // an old chunk that has room for this one and not for the one before it: noise, then zeros
            let old = (want.len() - 200..).map(|n| [&noise[..n], &vec![0; 0x8000 - n]].concat()).find(|o| zlib(o).unwrap().len() >= want.len()).unwrap();
            let room = zlib(&old).unwrap().len();
            assert!(k == 0 || room < sizes[k - 1].len(), "room {room}");
            synthetic(&p0, &[(COL_LOC, 24), (COL_NAME, 8), (COL_CHUNKS, 8)], 0, vec![item(7, Some(7), vec![loc(COL_LOC, 7, 0, 0, false)], &old, Form::Chunks(3))], &[], &[]);
            let a = Archive::open(&exe, &p0).unwrap();
            assert_eq!((a.entries[0].chunks[0].codec, a.entries[0].chunks[0].stored as usize), (3, room));
            let plan = patch_plan(&exe, &a, &[Change { name: 7, hash32: None, ty: Some(7), bytes: new.clone(), raw: false, virt: None }]).unwrap();
            let mut out = Vec::new();
            patch(&a, &plan, &mut out).unwrap();
            std::fs::write(&p1, &out).unwrap();
            let b = Archive::open(&exe, &p1).unwrap();
            assert!(b.read_raw(&b.entries[0]).unwrap()[..want.len()] == want[..], "room for {room} bytes, {} asked", want.len());
            assert!(b.read(&exe, &b.entries[0]).unwrap() == new);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The 100 passes are for a chunk that 15 leave a little over its room, and not for one that is far over it.
    #[test]
    fn the_last_passes_are_only_tried_near_the_room() {
        let mut x = 1u32;
        let piece: Vec<u8> = (0..0x8000u32).map(|i| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); if x >> 29 < 3 { (x >> 24) as u8 & 0x3F } else { (i % 16 * (i / 640 % 7)) as u8 } }).collect();
        let (more, most) = (tight_zlib(&piece, 15).unwrap(), tight_zlib(&piece, 100).unwrap());
        assert!(most.len() < more.len(), "{} {}", most.len(), more.len());
        // fits only with 100, and does not fit but is near: both are given the 100
        assert!(zlib_for(&piece, most.len()).unwrap() == most);
        assert!(zlib_for(&piece, most.len() - 1).unwrap() == most);
        // the furthest room that still gets them, and the next one
        let far = (1..more.len()).rev().find(|r| more.len() > r + (r / LAST_PASSES_REACH).max(LAST_PASSES_REACH_BYTES)).unwrap();
        assert!(zlib_for(&piece, far + 1).unwrap() == most);
        assert!(zlib_for(&piece, far).unwrap() == more);
        // a small chunk goes by bytes: this room is more than 2% under what 15 passes give
        let (small, most, room) = (256..3000).step_by(64).find_map(|n| {
            let (more, most) = (tight_zlib(&piece[..n], 15).unwrap(), tight_zlib(&piece[..n], 100).unwrap());
            let room = more.len() - more.len() / 25 - 2;
            (most.len() < more.len()).then_some((&piece[..n], most, room))
        }).unwrap();
        assert!(zlib_for(small, room).unwrap() == most);
    }

    /// A large chunk that the 1% leaves out ends as one that got the 100 passes and missed: it is not written in place,
    /// and the archive that is built again has it.
    #[test]
    fn a_large_chunk_without_the_last_passes_is_built_again_like_one_that_missed() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-large-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p0, p1) = (dir.join("0.rpf"), dir.join("1.rpf"));
        let len = 0x5C_0000; // whole 64 KiB, so the block is one chunk
        assert!(len > TIGHT_WHOLE);
        let mut x = 1u32;
        let mut next = || { x = x.wrapping_mul(1664525).wrapping_add(1013904223); x };
        // blocks of a texture, a few colours that repeat with noise between, in long runs of one colour
        let new: Vec<u8> = (0..len as u32).map(|i| { let x = next(); if i % 40_000 >= 4_000 { 7 } else if x >> 29 < 3 { (x >> 24) as u8 & 0x3F } else { (i % 16 * (i / 640 % 7)) as u8 } }).collect();
        let [more, most] = [15, 100].map(|n| tight_zlib(&new, n).unwrap().len());
        assert!(most < more, "{more} {most}");
        let noise: Vec<u8> = (0..more).map(|_| (next() >> 24) as u8).collect();
        // an old chunk that packs to `room` or a little less: noise, then zeros
        let old = |room: usize| {
            let make = |n: usize| [&noise[..n], &vec![0; len - n]].concat();
            let size = |n| zlib(&make(n)).unwrap().len();
            let mut n = room / 100 * 90;
            for step in (0..15).rev().map(|b| 1 << b) {
                if n + step <= room && size(n + step) <= room {
                    n += step;
                }
            }
            (make(n), size(n))
        };
        for near in [true, false] {
            // 0.9% or 1.1% under what 15 passes make of it
            let (was, room) = old(more - more / 1000 * if near { 9 } else { 11 });
            assert!(most > room && (more <= room + last_reach(len, room)) == near, "{more} {most}, room {room}");
            let items = vec![item(5, Some(5), vec![loc(COL_LOC_RSC, 5, len as u32, 0, false)], &was, Form::Resource(2))];
            synthetic(&p0, &[(COL_LOC, 24), (COL_NAME, 8), (COL_LOC_RSC, 20), (COL_CHUNKS, 8)], 0, items, &[], &[]);
            let a = Archive::open(&exe, &p0).unwrap();
            assert_eq!((a.entries[0].chunks.len(), a.entries[0].chunks[0].stored as usize), (1, room));
            let change = || vec![Change { name: 5, hash32: None, ty: Some(5), bytes: new.clone(), raw: false, virt: None }];
            let e = format!("{:#}", patch_plan(&exe, &a, &change()).unwrap_err());
            let got = if near { most } else { more };
            assert!(e.ends_with(&format!("chunk 0 compresses to {got} bytes, and it has {room}")), "{e}");
            let mut out = Vec::new();
            rebuild(&exe, &a, change(), &mut out).unwrap();
            std::fs::write(&p1, &out).unwrap();
            let b = Archive::open(&exe, &p1).unwrap();
            assert!(b.read(&exe, &b.entries[0]).unwrap() == new);
        }
        // one stored at 95% or more, or not over TIGHT_WHOLE, goes by the 2%
        assert_eq!([(len, 5_727_900), (len, 5_727_800), (TIGHT_WHOLE, 5_000_000), (len, 6_000)].map(|(l, r)| last_reach(l, r)), [114_558, 57_278, 100_000, 64]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Why there are 100 passes at all: a changed chunk of one of the game's text tables that fits its old place with them
    /// and not with 15. Without them the edit has the whole archive built again. `VICERPF_GAME_DIR` is the game's folder.
    #[test]
    #[ignore]
    fn a_text_table_chunk_only_fits_with_the_last_passes() {
        let Ok(dir) = std::env::var("VICERPF_GAME_DIR") else { return };
        let dir = std::path::Path::new(&dir);
        let exe = Exe::load(&dir.join("game_scarlett_master.exe")).unwrap();
        let data = Archive::open(&exe, &dir.join("data.rpf")).unwrap();
        let lang = data.entries.iter().find(|e| e.name == 0x0C8F5AD65275E37D).unwrap();
        let lang = data.nested(&exe, lang, "language").unwrap();
        let e = lang.entries.iter().find(|e| e.name == 0x5A40A3009664D604).unwrap();
        let (size, room) = (e.chunks[0].size as usize, e.chunks[0].stored as usize);
        // 3% of it copied from one place to another
        let mut piece = lang.read(&exe, e).unwrap()[..size].to_vec();
        let (from, to) = (size / 20 * 4, size / 8 * 4);
        piece.copy_within(from..from + size * 3 / 400 * 4, to);
        let more = tight_zlib(&piece, 15).unwrap().len();
        assert!(more > room, "{more} {room}");
        let z = zlib_for(&piece, room).unwrap();
        assert!(z.len() <= room, "{} {room}", z.len());
        unpacks_to(flate2::read::ZlibDecoder::new(&z[..]), &piece).unwrap();
    }

    /// The table of `a` in the order the game searches: the joaats never go down, and the entries without one come
    /// first, by their 64-bit name.
    fn searchable(a: &Archive) -> bool {
        a.entries.windows(2).all(|w| {
            let (x, y) = (w[0].hash32.unwrap_or(0), w[1].hash32.unwrap_or(0));
            x < y || x == y && (x != 0 || w[0].name <= w[1].name)
        })
    }

    /// An add, a rename and a replace leave the table in that order, also when it wasn't before; every value of
    /// an entry moves along with it, and a nested archive or a drawable gets no joaat.
    #[test]
    fn the_table_stays_in_the_order_the_game_searches() {
        let exe = Exe::with_exts(&["rpf", "zmf", "zdr", "zmt"]);
        let dir = std::env::temp_dir().join(format!("vicerpf-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        const TAG: u64 = 0x9045_6C0F_BC4D_5746; // a column with a value of its own per entry here
        let cols = [(COL_LOC, 24), (COL_NAME, 8), (COL_HASH32, 4), (COL_CHUNKS, 8), (TAG, 8)];
        let mut cols: Vec<(u64, u16)> = cols.to_vec();
        cols.sort();
        let file = |name: u64, ty: Option<u8>, h32: Option<u32>| {
            let mut raw = vec![loc(COL_LOC, ty.unwrap_or(0xFF), 0, 0, false), (TAG, vec![name as u8; 8])];
            raw.extend(h32.map(|h| (COL_HASH32, h.to_le_bytes().to_vec())));
            item(name, ty, raw, format!("file {name}").as_bytes(), if ty == Some(0) { Form::Plain } else { Form::Chunks(3) })
        };
        let good = || vec![file(4, Some(2), None), file(8, Some(0), None), file(7, Some(3), Some(20)), file(3, Some(3), Some(40)), file(5, Some(3), Some(60))];
        // as 0.9.8 left it: the added ones last, a nested archive with a joaat among them
        let bad = || {
            let mut v = good();
            v.extend([file(6, Some(3), Some(10)), file(2, Some(0), Some(5))]);
            v
        };
        let add = |name: u64, ty: Option<u8>, h32: u32| Change { name, hash32: Some(h32), ty, bytes: format!("file {name}").into_bytes(), raw: false, virt: None };
        let rename = |from: u64, ty: u8, to: u64, h32: u32| Edits { rename: vec![((from, Some(ty)), to, Some(h32))], ..Default::default() };
        // (name, new name) of what is renamed, then the names in their order
        type Case = (bool, Vec<Change>, Edits, Vec<u64>);
        let cases: Vec<Case> = vec![
            (true, vec![add(1, Some(3), 50)], Edits::default(), vec![4, 8, 7, 3, 1, 5]),
            (true, vec![add(1, Some(3), 1), add(9, None, 99)], Edits::default(), vec![4, 8, 1, 7, 3, 5, 9]),
            (true, vec![add(1, Some(0), 50), add(6, Some(2), 50)], Edits::default(), vec![1, 4, 6, 8, 7, 3, 5]),
            (true, vec![], rename(7, 3, 70, 50), vec![4, 8, 3, 70, 5]),
            (true, vec![], rename(4, 2, 90, 50), vec![8, 90, 7, 3, 5]),
            (true, vec![add(3, Some(3), 40)], Edits::default(), vec![4, 8, 7, 3, 5]),
            // a folder packed again, as `repack` reads it: every file, two of them new
            (true, vec![add(6, Some(3), 30), add(5, Some(3), 60), add(4, Some(2), 0), add(3, Some(3), 40), add(7, Some(3), 20), add(1, None, 70)], Edits::default(), vec![4, 8, 7, 6, 3, 5, 1]),
            (false, vec![], Edits::default(), vec![2, 4, 8, 6, 7, 3, 5]),
            (false, vec![add(3, Some(3), 40)], Edits::default(), vec![2, 4, 8, 6, 7, 3, 5]),
        ];
        for (i, (sorted, changes, edits, want)) in cases.into_iter().enumerate() {
            // names of their own: an archive's size is read once per path
            let (p0, p1) = (dir.join(format!("{i}a.rpf")), dir.join(format!("{i}b.rpf")));
            synthetic(&p0, &cols, 0, if sorted { good() } else { bad() }, &[], &[]);
            let a = Archive::open(&exe, &p0).unwrap();
            assert_eq!(searchable(&a), sorted, "{i}");
            let (new, renamed): (Vec<u64>, Vec<(u64, u64)>) = (changes.iter().map(|c| c.name).collect(), edits.rename.iter().map(|r| (r.1, r.0 .0)).collect());
            let mut out = Vec::new();
            rebuild_edits(&exe, &a, changes, &edits, &mut out).unwrap();
            std::fs::write(&p1, &out).unwrap();
            let b = Archive::open(&exe, &p1).unwrap();
            assert_eq!(b.entries.iter().map(|e| e.name).collect::<Vec<_>>(), want, "{i}");
            assert!(searchable(&b), "{i}");
            let (_, raws) = b.raw_toc(&exe).unwrap();
            for (e, raw) in b.entries.iter().zip(&raws) {
                let was = renamed.iter().find(|r| r.0 == e.name).map_or(e.name, |r| r.1);
                assert_eq!(b.read(&exe, e).unwrap(), format!("file {was}").into_bytes(), "{i}: {}", e.name);
                assert_eq!(e.hash32.is_none(), matches!(e.ty, Some(0 | 2)), "{i}: {}", e.name);
                let own = raw.iter().find(|v| v.0 == TAG).map(|v| v.1.clone());
                assert!(own == Some(vec![was as u8; 8]) || own.is_none() && new.contains(&e.name), "{i}: {}: {own:?}", e.name);
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The PS5's archives of .pkit files have resources and no chunk column: each lies whole behind 16 zero bytes. One
    /// is added, replaced and written in place so, and a file stays a file.
    #[test]
    fn resources_without_a_chunk_column_are_stored_whole() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-whole-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p0, p1) = (dir.join("0.rpf"), dir.join("1.rpf"));
        let cols = [(COL_LOC, 24), (COL_NAME, 8), (COL_LOC_RSC, 20)];
        let mut deflated = item(4, Some(9), vec![loc(COL_LOC, 9, 0, 0, true)], &[9; 1000], Form::Deflate);
        deflated.src = Err([vec![0; 16], deflated.src.err().unwrap()].concat());
        let mut led = item(5, Some(11), vec![loc(COL_LOC, 11, 0, 0, false)], b"behind zeros", Form::Plain);
        led.src = Err([vec![0; 16], led.src.err().unwrap()].concat());
        let items = vec![
            item(1, Some(5), vec![loc(COL_LOC_RSC, 5, 0x40, 0x20, false)], &[1; 0x60], Form::Resource(0)),
            item(2, Some(5), vec![loc(COL_LOC_RSC, 5, 0x20, 0x10, false)], &[2; 0x30], Form::Resource(0)),
            item(3, Some(7), vec![loc(COL_LOC, 7, 0, 0, false)], b"file", Form::Plain),
            deflated,
            led,
        ];
        synthetic(&p0, &cols, 0, items, &[], &[]);
        let a = Archive::open(&exe, &p0).unwrap();
        let change = |name, ty, bytes: Vec<u8>, virt| Change { name, hash32: None, ty: Some(ty), bytes, raw: false, virt };
        let find = |a: &Archive, n: u64| a.entries.iter().find(|e| e.name == n).unwrap().clone();
        let whole = |a: &Archive, n: u64, bytes: &[u8], virt: u64| {
            let e = find(a, n);
            assert_eq!((a.read(&exe, &e).unwrap(), a.read_raw(&e).unwrap(), e.virt, e.chunk_fmt), (bytes.to_vec(), [&[0; 16], bytes].concat(), virt, 0), "{n}");
        };
        whole(&a, 1, &[1; 0x60], 0x40);

        // new contents that start with zeros too
        let new = [vec![0; 0x20], vec![8; 0x60]].concat();
        let mut out = Vec::new();
        let changes = vec![change(2, 5, new.clone(), Some(0x70)), change(10, 5, new.clone(), Some(0x30)), change(11, 7, b"another".to_vec(), None)];
        rebuild(&exe, &a, changes, &mut out).unwrap();
        std::fs::write(&p1, out).unwrap();
        let b = Archive::open(&exe, &p1).unwrap();
        whole(&b, 1, &[1; 0x60], 0x40);
        whole(&b, 2, &new, 0x70);
        whole(&b, 10, &new, 0x30);
        let read = |a: &Archive, n: u64| a.read(&exe, &find(a, n)).unwrap();
        assert_eq!((read(&b, 3), read(&b, 4), read(&b, 11)), (b"file".to_vec(), vec![9; 1000], b"another".to_vec()));
        assert_eq!(b.read_raw(&find(&b, 11)).unwrap().len(), 16);

        // files too start with the zeros the entry they replace has, or for an added one those the archive has of its type
        let mut out = Vec::new();
        let zeros = [vec![0; 0x20], b"a file".to_vec()].concat();
        let changes = vec![change(4, 9, vec![6; 1000], None), change(5, 11, zeros.clone(), None), change(13, 11, zeros.clone(), None), change(14, 9, b"like".to_vec(), None), change(3, 7, zeros.clone(), None)];
        let like = Edits { like: vec![((14, Some(9)), (4, Some(9)))], ..Default::default() };
        rebuild_edits(&exe, &a, changes, &like, &mut out).unwrap();
        std::fs::write(&p1, out).unwrap();
        let b = Archive::open(&exe, &p1).unwrap();
        for (n, bytes, stored) in [(4, vec![6; 1000], None), (5, zeros.clone(), Some(64)), (13, zeros.clone(), Some(64)), (14, b"like".to_vec(), Some(32)), (3, zeros, Some(48))] {
            let e = find(&b, n);
            let raw = b.read_raw(&e).unwrap();
            assert_eq!((b.read(&exe, &e).unwrap(), &raw[..16]), (bytes, &[0; 16][..]), "{n}");
            assert!(stored.is_none_or(|s| s == raw.len()), "{n}: {}", raw.len());
        }
        // 16 zeros are no gain any more: a stream that is only just smaller
        assert!(check(&exe, &a, vec![change(4, 9, vec![6; 20], None)]).is_err());

        // one like an entry there
        let mut out = Vec::new();
        let like = Edits { like: vec![((12, Some(5)), (1, Some(5)))], ..Default::default() };
        rebuild_edits(&exe, &a, vec![change(12, 5, new.clone(), Some(0x30))], &like, &mut out).unwrap();
        std::fs::write(&p1, out).unwrap();
        whole(&Archive::open(&exe, &p1).unwrap(), 12, &new, 0x30);

        // in place, behind the zeros that are there
        let zeros = [vec![0; 0x20], vec![6; 0x40]].concat();
        let plan = patch_plan(&exe, &a, &[change(1, 5, zeros.clone(), Some(0x40)), change(4, 9, vec![6; 1000], None)]).unwrap();
        let mut out = Vec::new();
        patch(&a, &plan, &mut out).unwrap();
        std::fs::write(&p1, out).unwrap();
        let b = Archive::open(&exe, &p1).unwrap();
        whole(&b, 1, &zeros, 0x40);
        assert_eq!((read(&b, 4), &b.read_raw(&find(&b, 4)).unwrap()[..16]), (vec![6; 1000], &[0; 16][..]));

        let err = |c| format!("{:#}", check(&exe, &a, vec![c]).unwrap_err());
        // a type the archive has as a file, or not at all; and one that doesn't say where its virtual block ends
        for (ty, virt, want) in [(7, Some(0x10), "is given as a resource"), (8, Some(0x10), "is given as a resource"), (5, None, "loose resource (RSC8")] {
            let e = err(change(20, ty, new.clone(), virt));
            assert!(e.contains(want), "{ty}: {e}");
        }
        assert!(err(change(20, 5, new.clone(), Some(0x35))).contains("multiple of 16"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn added_entries_and_resources() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-forms-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p0, p1) = (dir.join("0.rpf"), dir.join("1.rpf"));
        let cols = [(COL_LOC, 24), (COL_NAME, 8), (COL_LOC_RSC, 20), (COL_CHUNKS, 8)];
        let pixels: Vec<u8> = (0..0x2_0040u32).map(|i| (i % 13) as u8).collect();
        let items = vec![
            item(5, Some(5), vec![loc(COL_LOC_RSC, 5, 0x40, 0x2_0000, false)], &pixels, Form::Resource(2)),
            item(6, Some(7), vec![loc(COL_LOC_RSC, 7, 0x40, 0, false)], &[7; 0x40], Form::Resource(2)),
            item(7, Some(7), vec![loc(COL_LOC, 7, 0, 0, false)], b"file", Form::Chunks(3)),
            item(9, Some(9), vec![loc(COL_LOC, 9, 0, 0, true)], &[9; 1000], Form::Deflate),
            item(7, Some(11), vec![loc(COL_LOC, 11, 0, 0, false)], b"sound", Form::Plain), // the name of a .7
        ];
        synthetic(&p0, &cols, 0, items, &[], &[]);
        let a = Archive::open(&exe, &p0).unwrap();
        let (_, raws) = a.raw_toc(&exe).unwrap();
        let forms: Vec<Form> = a.entries.iter().zip(&raws).map(|(e, r)| form_of(e, r)).collect();
        assert_eq!(forms, [Form::Resource(2), Form::Resource(2), Form::Chunks(3), Form::Deflate, Form::Plain]);
        // the 16-byte location's deflate flag is its byte 0xF, after the type byte
        let mut alt = vec![0u8; 16];
        alt[0xE] = 1;
        assert_eq!(form_of(&a.entries[3], &vec![(COL_LOC_ALT, alt.clone())]), Form::Plain);
        alt[0xF] = 1;
        assert_eq!(form_of(&a.entries[3], &vec![(COL_LOC_ALT, alt)]), Form::Deflate);
        // the chunk table format an added entry of type `ty` gets (None: no table)
        let added = |a: &Archive, ty: u8, raw: bool| -> Result<Option<u8>> {
            let c = Change { virt: None, name: 0x100 + ty as u64, hash32: None, ty: Some(ty), bytes: vec![b'x'; 100], raw };
            let (_, items, _) = plan(&exe, a, vec![c])?;
            let new = items.iter().find(|i| i.raw.contains(&(COL_NAME, (0x100 + ty as u64).to_le_bytes().to_vec()))).unwrap();
            Ok(new.raw.iter().find(|r| r.0 == COL_CHUNKS).map(|t| t.1[7]))
        };
        let err = format!("{:#}", added(&a, 5, false).err().unwrap());
        assert!(err.contains("0.rpf") && err.contains("0000000000000105") && err.contains("loose resource (RSC8"), "{err}");
        assert_eq!((added(&a, 7, false).unwrap(), added(&a, 9, false).unwrap(), added(&a, 11, false).unwrap()), (Some(3), Some(3), None));
        assert_eq!((added(&a, 0, false).unwrap(), added(&a, 12, false).unwrap(), added(&a, 12, true).unwrap()), (None, Some(3), Some(3)));
        // in an archive whose tables are of format 4, an added entry of a new type gets one too; in one
        // without a chunk column, none
        let p4 = dir.join("4.rpf");
        synthetic(&p4, &cols, 0, vec![item(7, Some(7), vec![loc(COL_LOC, 7, 0, 0, false)], b"file", Form::Chunks(4))], &[], &[]);
        assert_eq!(added(&Archive::open(&exe, &p4).unwrap(), 12, false).unwrap(), Some(4));
        let p5 = dir.join("5.rpf");
        synthetic(&p5, &[(COL_LOC, 24), (COL_NAME, 8)], 0, vec![item(7, Some(7), vec![loc(COL_LOC, 7, 0, 0, false)], b"file", Form::Plain)], &[], &[]);
        assert_eq!(added(&Archive::open(&exe, &p5).unwrap(), 12, false).unwrap(), None);

        // resources replaced: one with a physical block (same length), one without (grown); both read
        // back through rebuild and Archive::read
        let new_pixels: Vec<u8> = pixels.iter().map(|b| b ^ 0x5A).collect();
        let text: Vec<u8> = (0..0x1230u32).map(|i| (i % 7) as u8).collect();
        let changes = || vec![
            Change { virt: None, name: 5, hash32: None, ty: Some(5), bytes: new_pixels.clone(), raw: false },
            // without a type: names the one entry of its name whose type has no extension (none has
            // one under Exe::empty), which keeps its type
            Change { virt: None, name: 6, hash32: None, ty: None, bytes: text.clone(), raw: false },
            Change { virt: None, name: 7, hash32: None, ty: Some(11), bytes: b"noise".to_vec(), raw: false },
        ];
        check(&exe, &a, changes()).unwrap();
        rebuild(&exe, &a, changes(), &mut std::fs::File::create(&p1).unwrap()).unwrap();
        let b = Archive::open(&exe, &p1).unwrap();
        let e5 = b.entries.iter().find(|e| e.name == 5).unwrap();
        assert_eq!(b.entries.iter().filter(|e| e.name == 6).count(), 1);
        let e6 = b.entries.iter().find(|e| e.name == 6).unwrap();
        assert_eq!((b.read(&exe, e5).unwrap(), e5.virt, e5.chunks.len()), (new_pixels.clone(), 0x40, 2));
        assert_eq!((b.read(&exe, e6).unwrap(), e6.virt, e6.ty), (text, 0x1230, Some(7)));
        // two entries of the name have types without an extension: which one is meant is not known
        let both = vec![Change { virt: None, name: 7, hash32: None, ty: None, bytes: b"which".to_vec(), raw: false }];
        let err = format!("{:#}", check(&exe, &a, both).err().unwrap());
        assert!(err.contains("0.rpf: entry 0000000000000007") && err.contains("which one is meant"), "{err}");
        // of two entries with one name, the one of the change's type is replaced
        let named7: Vec<Vec<u8>> = b.entries.iter().filter(|e| e.name == 7).map(|e| b.read(&exe, e).unwrap()).collect();
        assert_eq!(named7, [b"file".to_vec(), b"noise".to_vec()]);
        assert_eq!(e5.stored - e5.chunks.iter().map(|c| (c.stored + c.pad) as u64).sum::<u64>(), 16);
        // another length for the one with a physical block: check and rebuild refuse it alike
        let longer = vec![Change { virt: None, name: 5, hash32: None, ty: Some(5), bytes: vec![0; pixels.len() + 16], raw: false }];
        let e1 = format!("{:#}", check(&exe, &a, longer).err().unwrap());
        let longer = vec![Change { virt: None, name: 5, hash32: None, ty: Some(5), bytes: vec![0; pixels.len() + 16], raw: false }];
        let e2 = format!("{:#}", rebuild(&exe, &a, longer, &mut std::io::sink()).err().unwrap());
        assert!(e1 == e2 && e1.contains("0.rpf: entry 0000000000000005") && e1.contains("old length"), "{e1} / {e2}");
        // with its virtual size given (a sized resource file), both blocks may take another length, and both
        // sizes are written and read back
        let mut sized = vec![0x11u8; 0x60];
        sized.extend((0..pixels.len() + 0x30).map(|i| i as u8));
        let p2 = dir.join("2.rpf");
        let grown = || vec![Change { virt: Some(0x60), name: 5, hash32: None, ty: Some(5), bytes: sized.clone(), raw: false }];
        check(&exe, &a, grown()).unwrap();
        rebuild(&exe, &a, grown(), &mut std::fs::File::create(&p2).unwrap()).unwrap();
        let g = Archive::open(&exe, &p2).unwrap();
        let g5 = g.entries.iter().find(|e| e.name == 5).unwrap();
        assert_eq!((g.read(&exe, g5).unwrap(), g5.virt, g5.size), (sized.clone(), 0x60, sized.len() as u64));
        // a physical block that is not a multiple of 16 is refused
        let odd = vec![Change { virt: Some(0x60), name: 5, hash32: None, ty: Some(5), bytes: vec![0; 0x60 + 0x28], raw: false }];
        assert!(format!("{:#}", check(&exe, &a, odd).err().unwrap()).contains("physical block is a multiple of 16"));
        // an added resource of a type with a physical block, its sizes given: it takes the flags of its type's
        // location and both of its own sizes, and reads back
        let p3 = dir.join("3.rpf");
        let new5 = || vec![Change { virt: Some(0x60), name: 0x205, hash32: None, ty: Some(5), bytes: sized.clone(), raw: false }];
        check(&exe, &a, new5()).unwrap();
        rebuild(&exe, &a, new5(), &mut std::fs::File::create(&p3).unwrap()).unwrap();
        let n = Archive::open(&exe, &p3).unwrap();
        let n5 = n.entries.iter().find(|e| e.name == 0x205).unwrap();
        assert_eq!((n.read(&exe, n5).unwrap(), n5.virt, n5.size, n5.ty), (sized.clone(), 0x60, sized.len() as u64, Some(5)));
        assert_eq!(n.read(&exe, n.entries.iter().find(|e| e.name == 5).unwrap()).unwrap(), pixels, "the type's own entry stays");
        // an entry that is not stored as a resource cannot keep where a virtual block ends, so contents given with it are
        // refused: added where the type is stored as a file (7, 9, 11), where it is new (12), where there are no resources at
        // all, and with the columns of an entry that is a file; and in the place of a file
        let given = |name: u64, ty: u8| vec![Change { virt: Some(0x10), name, hash32: None, ty: Some(ty), bytes: vec![1; 0x40], raw: false }];
        let refused = |a: &Archive, name: u64, ty: u8, edits: &Edits, why: &str| match check_edits(&exe, a, given(name, ty), edits) {
            Ok(()) => panic!("{name:x}.{ty} is taken"),
            Err(e) => assert!(format!("{e:#}").contains(why), "{name:x}.{ty}: {e:#}"),
        };
        for ty in [7, 9, 11, 12] {
            refused(&a, 0x300, ty, &Edits::default(), "is given as a resource");
        }
        refused(&Archive::open(&exe, &p5).unwrap(), 0x300, 7, &Edits::default(), "is given as a resource");
        let like = |old: u64| Edits { like: vec![((0x300, Some(7)), (old, Some(7)))], ..Default::default() };
        refused(&a, 0x300, 7, &like(7), "is given as a resource");
        check_edits(&exe, &a, given(0x300, 7), &like(6)).unwrap(); // 6 is a resource, though 7 of the same type is a file
        refused(&a, 9, 9, &Edits::default(), "not as a resource");
        refused(&a, 7, 11, &Edits::default(), "not as a resource");
        check(&exe, &a, given(6, 7)).unwrap();

        // like an entry stored with Deflate: chunked, or plain where the archive has no chunks, as without `like`.
        // The flag and the stored bytes have to agree: the game goes by the flag, `read` by the size
        let added = |a: &Archive, out: &str| {
            let edits = Edits { like: vec![((0x300, Some(9)), (9, Some(9)))], ..Default::default() };
            let c = Change { virt: None, name: 0x300, hash32: None, ty: Some(9), bytes: vec![b'x'; 1000], raw: false };
            let p = dir.join(out);
            rebuild_edits(&exe, a, vec![c], &edits, &mut std::fs::File::create(&p).unwrap()).unwrap();
            let n = Archive::open(&exe, &p).unwrap();
            let i = n.entries.iter().position(|e| e.name == 0x300).unwrap();
            assert_eq!(n.read(&exe, &n.entries[i]).unwrap(), vec![b'x'; 1000]);
            (form_of(&n.entries[i], &n.raw_toc(&exe).unwrap().1[i]), n.entries[i].stored)
        };
        assert_eq!(added(&a, "like-deflate.rpf").0, Form::Chunks(3));
        let p = dir.join("no-chunks.rpf");
        synthetic(&p, &[(COL_LOC, 24), (COL_NAME, 8)], 0, vec![item(9, Some(9), vec![loc(COL_LOC, 9, 0, 0, true)], &[9; 1000], Form::Deflate)], &[], &[]);
        let (form, stored) = added(&Archive::open(&exe, &p).unwrap(), "like-deflate-plain.rpf");
        assert!(form == Form::Plain && stored >= 1000, "{form:?}, {stored} bytes stored");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Arrays that share bytes stay whole when an entry beside them is taken out: each one left still reads the same.
    #[test]
    fn arrays_that_overlap_stay_whole() {
        let dir = std::env::temp_dir().join(format!("vicerpf-overlap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, p0, p1) = (Exe::empty(), dir.join("0.rpf"), dir.join("1.rpf"));
        let col = ARRAY_COLUMNS[1];
        let value = |at: u32, n: u32| (col, [at.to_le_bytes(), n.to_le_bytes()].concat());
        // 1 holds elements 0 to 4, 2 holds 2 to 6 (so it shares two of 1's), 3 lies inside 2, 4 stands alone
        let spans = [(1u64, 0u32, 4u32), (2, 8, 4), (3, 12, 1), (4, 32, 2)];
        let items = spans.iter().map(|&(n, at, count)| item(n, Some(7), vec![loc(COL_LOC, 7, 0, 0, false), value(at, count)], b"file", Form::Plain)).collect();
        let data: Vec<u8> = (1..=48).collect();
        synthetic(&p0, &[(COL_LOC, 24), (COL_NAME, 8), (col, 8)], 0, items, &data, &[(col, 0, 48)]);
        let a = Archive::open(&exe, &p0).unwrap();
        let by_name = |a: &Archive| -> HashMap<u64, Vec<u8>> {
            let all = arrays(&a.raw_toc(&exe).unwrap().0);
            a.entries.iter().enumerate().map(|(i, e)| (e.name, all[&(i, col)].clone())).collect()
        };
        let before = by_name(&a);
        assert_eq!(before[&2], data[8..24]);
        for gone in [vec![1], vec![2], vec![3], vec![4], vec![1, 3], vec![2, 3], vec![1, 2, 4]] {
            let edits = Edits { delete: gone.iter().map(|&n| (n, Some(7))).collect(), ..Default::default() };
            rebuild_edits(&exe, &a, vec![], &edits, &mut std::fs::File::create(&p1).unwrap()).unwrap();
            let b = Archive::open(&exe, &p1).unwrap();
            check(&exe, &b, vec![]).unwrap(); // and what is written can be rebuilt again
            let mut left = before.clone();
            left.retain(|n, _| !gone.contains(n));
            assert_eq!(by_name(&b), left, "without {gone:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An entry added like another under a name given as its hash has no 32-bit name hash, as one added without
    /// `like` has none: not the other entry's.
    #[test]
    fn an_entry_added_like_another_keeps_its_own_name_hash() {
        let dir = std::env::temp_dir().join(format!("vicerpf-likehash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = Exe::empty();
        empty_archive(&dir.join("0.rpf"), &[(COL_LOC, 24), (COL_NAME, 8), (COL_HASH32, 4)]);
        let add = |n: u64, hash32| Change { virt: None, name: n, hash32, ty: Some(2), bytes: vec![n as u8; 40], raw: true };
        let write = |from: &str, to: &str, c: Change, edits: &Edits| {
            let a = Archive::open(&exe, &dir.join(from)).unwrap();
            rebuild_edits(&exe, &a, vec![c], edits, &mut std::fs::File::create(dir.join(to)).unwrap()).unwrap();
            Archive::open(&exe, &dir.join(to)).unwrap().entries.iter().map(|e| (e.name, e.hash32)).collect::<HashMap<_, _>>()
        };
        let stock = write("0.rpf", "1.rpf", add(1, Some(0x1B9F_2E61)), &Edits::default());
        assert_eq!(stock[&1], Some(0x1B9F_2E61));
        let like = Edits { like: vec![((4, Some(2)), (1, Some(2)))], ..Default::default() };
        let (plain, liked) = (write("1.rpf", "2.rpf", add(4, None), &Edits::default()), write("1.rpf", "3.rpf", add(4, None), &like));
        assert_eq!((liked[&4], liked[&1]), (plain[&4], stock[&1]));
        assert_ne!(liked[&4], stock[&1]);
        // a name known in full gives its own
        assert_eq!(write("1.rpf", "4.rpf", add(5, Some(0x55)), &Edits { like: vec![((5, Some(2)), (1, Some(2)))], ..Default::default() })[&5], Some(0x55));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Texture lists are written anew when one is given: chunk 4 stays sorted with the new hashes in it, every other
    /// entry still lists its own textures, two bytes an element past 256 hashes; an entry added like another
    /// takes its other columns.
    #[test]
    fn texture_lists_are_written() {
        let dir = std::env::temp_dir().join(format!("vicerpf-texlists-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = Exe::empty();
        // no entries, chunk 4 with the hashes 10 and 30
        let (tag, p0) = (0x9045_6C0F_BC4D_5746u64, dir.join("0.rpf"));
        let cols = [(COL_LOC, 24u16), (COL_NAME, 8), (tag, 8), (COL_TEXTURES, 8)];
        let mut b = vec![0u8; 0x40];
        b[..4].copy_from_slice(b"9FPR");
        b[0x19] = crate::platform::XBOX_SERIES.letter;
        b[0x1A] = 1;
        b[0x1C] = 24;
        b[0x20] = cols.len() as u8;
        (b[0x2C], b[0x2D]) = (1, 0x0F);
        b.extend([4u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        b.extend([2u32.to_le_bytes(), 2u32.to_le_bytes()].concat());
        b.extend([10u64.to_le_bytes(), 30u64.to_le_bytes()].concat());
        b.resize(align(b.len(), 16), 0);
        for (h, stride) in cols {
            b.extend(h.to_le_bytes());
            b.extend([0u8; 8]);
            b.extend(stride.to_le_bytes());
            b.extend([0u8; 6]);
        }
        let size = b.len() as u32;
        b[4..8].copy_from_slice(&size.to_le_bytes());
        b[8..12].copy_from_slice(&size.to_le_bytes());
        std::fs::write(&p0, b).unwrap();
        let add = |n: u64| Change { virt: None, name: n, hash32: None, ty: Some(2), bytes: vec![n as u8; 40], raw: true };
        let key = |n: u64| (n, Some(2u8));
        let write = |from: &std::path::Path, to: &str, changes: Vec<Change>, edits: &Edits| {
            let to = dir.join(to);
            let a = Archive::open(&exe, from).unwrap();
            rebuild_edits(&exe, &a, changes, edits, &mut std::fs::File::create(&to).unwrap()).unwrap();
            let n = Archive::open(&exe, &to).unwrap();
            let l: HashMap<u64, Option<Vec<u64>>> = n.entries.iter().map(|e| e.name).zip(n.texture_lists(&exe).unwrap()).collect();
            let (toc, raws) = n.raw_toc(&exe).unwrap();
            let widths: Vec<u32> = raws.iter().flat_map(|r| r.iter().find(|v| v.0 == COL_TEXTURES).map(|v| rd32(&v.1, 4) >> 29)).collect();
            array_runs(&n.header, &toc).unwrap();
            (to, l, crate::rpf::texture_hashes(&n.header, &toc).unwrap().unwrap(), widths, n)
        };
        let (p1, l, c4, w, _) = write(&p0, "1.rpf", vec![add(1), add(2), add(3)], &Edits { textures: vec![(key(1), vec![30, 10]), (key(2), vec![30])], ..Default::default() });
        assert_eq!((&l[&1], &l[&2], &l[&3], c4, w), (&Some(vec![10, 30]), &Some(vec![30]), &None, vec![10, 30], vec![1, 1]));
        // the same archive with a tag on 1
        let a = Archive::open(&exe, &p1).unwrap();
        let (toc, _) = a.raw_toc(&exe).unwrap();
        let (_, mut items, _) = plan(&exe, &a, vec![]).unwrap();
        let one = items.iter_mut().find(|i| i.raw.iter().any(|r| r.0 == COL_NAME && rd64(&r.1, 0) == 1)).unwrap();
        one.raw.push((tag, 0xABCD_1234u64.to_le_bytes().to_vec()));
        let (mut f, offs) = lay_out(&toc, &a.header, &items, &array_runs(&a.header, &toc).unwrap(), None).unwrap();
        let old = std::fs::read(&p1).unwrap();
        for (it, &o) in items.iter().zip(&offs) {
            let (at, n) = *it.src.as_ref().unwrap();
            f.resize(f.len().max(o as usize + n as usize), 0);
            f[o as usize..][..n as usize].copy_from_slice(&old[at as usize..][..n as usize]);
        }
        let p1 = dir.join("1t.rpf");
        std::fs::write(&p1, f).unwrap();
        // 20 goes between them, so 30's place moves; 4 is like 1, whose list and other columns it takes
        let edits = Edits { textures: vec![(key(3), vec![20, 5])], like: vec![(key(4), key(1))], ..Default::default() };
        let (p2, l, c4, _, n) = write(&p1, "2.rpf", vec![add(4), add(3)], &edits);
        assert_eq!((&l[&1], &l[&2], &l[&3], &l[&4], c4), (&Some(vec![10, 30]), &Some(vec![30]), &Some(vec![5, 20]), &Some(vec![10, 30]), vec![5, 10, 20, 30]));
        let tags: Vec<(u64, u64)> = n.entries.iter().zip(n.raw_toc(&exe).unwrap().1).filter_map(|(e, r)| Some((e.name, rd64(&r.iter().find(|v| v.0 == tag)?.1, 0)))).collect();
        assert!(tags.len() == 2 && tags.contains(&(1, 0xABCD_1234)) && tags.contains(&(4, 0xABCD_1234)), "{tags:x?}");
        let (_, l, c4, w, n) = write(&p2, "3.rpf", vec![], &Edits { textures: vec![(key(2), (100..400).collect())], ..Default::default() });
        assert_eq!((&l[&1], l[&2].as_ref().unwrap().len(), c4.len(), w), (&Some(vec![10, 30]), 300, 304, vec![2; 4]));
        assert!(n.entries.iter().all(|e| n.read(&exe, e).unwrap() == vec![e.name as u8; 40]));
        // taking entries out takes their lists too: what is written can be rebuilt again, and the lists left are the same
        let (p4, l, _, _, _) = write(&p2, "4.rpf", vec![], &Edits { delete: vec![key(1), key(3)], ..Default::default() });
        assert_eq!((l.len(), &l[&2], &l[&4]), (2, &Some(vec![30]), &Some(vec![10, 30])));
        let (_, l, _, _, _) = write(&p4, "5.rpf", vec![add(7)], &Edits { delete: vec![key(2)], ..Default::default() });
        assert_eq!((l.len(), &l[&4], &l[&7]), (2, &Some(vec![10, 30]), &None));
        // refused: an entry that isn't there, columns taken by an entry that is, and from one that isn't
        let a = Archive::open(&exe, &p2).unwrap();
        for (changes, edits, why) in [
            (vec![], Edits { textures: vec![(key(9), vec![1])], ..Default::default() }, "is not written"),
            (vec![add(1)], Edits { like: vec![(key(1), key(2))], ..Default::default() }, "not an added one"),
            (vec![add(9)], Edits { like: vec![(key(9), key(8))], ..Default::default() }, "is not in it"),
        ] {
            let e = format!("{:#}", check_edits(&exe, &a, changes, &edits).unwrap_err());
            assert!(e.contains(why), "{e}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An entry that does not fit in what is left of its 4 KiB page starts the next one.
    #[test]
    fn entries_do_not_cross_a_page() {
        let dir = std::env::temp_dir().join(format!("vicerpf-pages-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("0.rpf");
        empty_archive(&p, &[(COL_LOC, 24), (COL_NAME, 8)]);
        let toc = std::fs::read(&p).unwrap();
        let sizes = [0x800usize, 0x900, 0x100, 0x600, 0x2000, 0x10];
        let mut items: Vec<Item> = sizes.iter().enumerate().map(|(i, &n)| item(i as u64, None, vec![loc(COL_LOC, 0xFF, 0, 0, false)], &vec![1; n], Form::Plain)).collect();
        items[5].align = 0x8000; // an entry's own alignment is kept
        let (_, offs) = lay_out(&toc, &Header { raw: toc[..0x40].try_into().unwrap() }, &items, &[], None).unwrap();
        for (&o, &n) in offs.iter().zip(&sizes) {
            assert!(o % 0x1000 == 0 || o % 0x1000 + n as u64 <= 0x1000, "0x{n:X} bytes at 0x{o:X}");
        }
        // the second goes to the next page, the third fits after it, the fourth fills the page exactly
        assert_eq!((offs[1] % 0x1000, offs[2], offs[3], (offs[3] + 0x600) % 0x1000), (0, offs[1] + 0x900, offs[2] + 0x100, 0));
        assert_eq!(offs[5], 0x8000);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Against the game's own archives (VICERPF_GAME_DIR): every chunk descriptor is the one
    /// `chunk_word` writes, and every entry given its own contents back comes out in the form the game
    /// stores it in (table format, chunk sizes, leading bytes, location).
    #[test]
    #[ignore]
    fn the_games_entries_come_out_as_they_went_in() {
        let Ok(dir) = std::env::var("VICERPF_GAME_DIR") else { return };
        let dir = std::path::Path::new(&dir);
        let exe = Exe::load(&dir.join("game_scarlett_master.exe")).unwrap();
        let names = std::env::var("VICERPF_CHECK_ARCHIVES").unwrap_or("textures.rpf;common.rpf;audio.rpf".into());
        fn walk(exe: &Exe, a: &Archive, seen: &mut HashMap<Form, (usize, usize)>) {
            let (_, raws) = a.raw_toc(exe).unwrap();
            for (i, (e, raw)) in a.entries.iter().zip(&raws).enumerate() {
                let form = form_of(e, raw);
                let lead = if e.chunks.is_empty() { 0 } else { e.stored - e.chunks.iter().map(|c| (c.stored + c.pad) as u64).sum::<u64>() };
                if let Some(t) = raw.iter().find(|r| r.0 == COL_CHUNKS).map(|r| &r.1) {
                    assert_eq!(t[6], 8, "{}: chunk table byte 6", a.label);
                    let mut at = 0;
                    for (k, c) in e.chunks.iter().enumerate() {
                        // zlib only where it is smaller, else stored: no other codec
                        assert!(c.codec == 0 && c.stored == c.size || c.codec == 3 && c.stored < c.size, "{} entry {i} chunk {k}: codec {} for {} -> {} bytes", a.label, c.codec, c.size, c.stored);
                        assert_eq!(chunk_word(c, t[7], at).unwrap(), rd64(t, 8 + 8 * k), "{} entry {i} chunk {k} (format {})", a.label, t[7]);
                        at += (c.stored + c.pad) as u64;
                    }
                }
                // what the forms claim of the game's own entries
                match form {
                    Form::Resource(f) => assert!(matches!(f, 2 | 4) && lead == 16, "{} entry {i}: a resource in format {f}, lead {lead}", a.label),
                    Form::Chunks(f) => assert!(matches!(f, 3 | 4) && lead == 0, "{} entry {i}: a file in format {f}, lead {lead}", a.label),
                    _ => {}
                }
                let n = seen.entry(form).or_default();
                n.0 += 1;
                // its own contents back: a sample of each form in each archive (all would take hours)
                if a.is_archive(e) {
                    walk(exe, &a.nested(exe, e, &format!("{:016x}", e.name)).unwrap(), seen);
                } else if n.1 < 300 && e.size <= 8 << 20 && (n.1 < 40 || e.name % 97 == 0) {
                    n.1 += 1;
                    let bytes = a.read(exe, e).unwrap();
                    let it = new_item(raw.clone(), Change { virt: None, name: e.name, hash32: e.hash32, ty: e.ty, bytes: bytes.clone(), raw: false }, form, &|c| c == COL_CHUNKS, 16).unwrap();
                    let Err(stored) = &it.src else { panic!() };
                    match form {
                        Form::Resource(_) | Form::Chunks(_) => {
                            let (head, chunks) = table_of(&it);
                            assert_eq!(head, (e.chunks.len(), 8, e.chunk_fmt), "{} entry {i}", a.label);
                            assert_eq!(chunks.iter().map(|c| c.size).collect::<Vec<_>>(), e.chunks.iter().map(|c| c.size).collect::<Vec<_>>(), "{} entry {i}: chunk sizes", a.label);
                            let new_lead = stored.len() - chunks.iter().map(|c| (c.stored + c.pad) as usize).sum::<usize>();
                            assert_eq!(new_lead as u64, lead, "{} entry {i}: leading bytes", a.label);
                            assert_eq!(unpack(stored, new_lead, &chunks), bytes, "{} entry {i}", a.label);
                        }
                        Form::Plain => assert_eq!((stored.len() as u64, &stored[..bytes.len()]), (e.stored, &bytes[..]), "{} entry {i}", a.label),
                        Form::Deflate => {
                            let mut out = Vec::new();
                            flate2::read::DeflateDecoder::new(&stored[..]).read_to_end(&mut out).unwrap();
                            assert!(stored.len() < bytes.len() && out == bytes, "{} entry {i}: deflate", a.label);
                        }
                    }
                    // the resource location's two size words stay as they were
                    if let (Some(new), Some(old)) = (it.raw.iter().find(|r| r.0 == COL_LOC_RSC), raw.iter().find(|r| r.0 == COL_LOC_RSC)) {
                        assert_eq!(new.1[..8], old.1[..8], "{} entry {i}: resource location", a.label);
                    }
                }
            }
        }
        for name in names.split(';') {
            let mut seen = HashMap::new(); // per form and table format: entries, and those given their contents back
            walk(&exe, &Archive::open(&exe, &dir.join(name)).unwrap(), &mut seen);
            let mut list: Vec<_> = seen.into_iter().collect();
            list.sort_by_key(|x| x.1 .0);
            for (form, (n, done)) in list {
                println!("{name}: {form:?}: {n} entries, {done} given their contents back");
            }
        }
    }

    /// Against every archive of the game (VICERPF_GAME_DIR), from tables of contents and one small
    /// entry each: out-of-line data is accounted for (`array_runs`) in every archive; and in every
    /// archive with an array column (`array_field`), each entry's arrays and COL_BLOCKS blocks, found
    /// as the game finds them, are the same in a TOC written with no change and in one written with an
    /// entry replaced by its own contents.
    #[test]
    #[ignore]
    fn the_games_arrays_come_out_as_they_went_in() {
        let Ok(dir) = std::env::var("VICERPF_GAME_DIR") else { return };
        let dir = std::path::Path::new(&dir);
        let exe = Exe::load(&dir.join("game_scarlett_master.exe")).unwrap();
        // archives, refused, with an array column, their arrays, with an entry replaced
        fn walk(exe: &Exe, a: &Archive, n: &mut [usize; 5]) {
            let (toc, _) = a.raw_toc(exe).unwrap();
            n[0] += 1;
            match array_runs(&a.header, &toc) {
                Err(e) => {
                    eprintln!("{}: {e:#}", a.label);
                    n[1] += 1;
                }
                Ok(_) => {
                    if a.columns.iter().any(|c| array_field(c.0).is_some()) {
                        let before = arrays(&toc);
                        n[2] += 1;
                        n[3] += before.len();
                        assert_eq!(arrays(&plan(exe, a, vec![]).unwrap().0), before, "{}: no change", a.label);
                        if let Some(e) = a.entries.iter().find(|e| !e.chunks.is_empty() && e.stored <= 1 << 20) {
                            let c = Change { virt: None, name: e.name, hash32: e.hash32, ty: e.ty, bytes: a.read(exe, e).unwrap(), raw: false };
                            assert_eq!(arrays(&plan(exe, a, vec![c]).unwrap().0), before, "{}: {:016x} replaced", a.label, e.name);
                            n[4] += 1;
                        }
                    }
                }
            }
            for e in &a.entries {
                if a.is_archive(e) {
                    walk(exe, &a.nested(exe, e, &format!("{:016x}", e.name)).unwrap(), n);
                }
            }
        }
        // the 22 archives: in the folder and under pack/
        let mut tops = Vec::new();
        let mut dirs = vec![dir.to_path_buf()];
        while let Some(d) = dirs.pop() {
            for p in std::fs::read_dir(d).unwrap().map(|x| x.unwrap().path()) {
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rpf") {
                    tops.push(p);
                }
            }
        }
        tops.sort();
        let mut n = [0; 5];
        for p in tops {
            walk(&exe, &Archive::open(&exe, &p).unwrap(), &mut n);
        }
        println!("{} archives, {} refused; {} with an array column: {} arrays the same with no change, and with an entry replaced in {}", n[0], n[1], n[2], n[3], n[4]);
        assert!(n[2] > 0 && n[1] == 0);
    }

    /// Against the game's own archives (VICERPF_GAME_DIR): with the lists taken out, `name_lists` gives one to each entry
    /// that had one and to no other, with a name its own list has, and the table reads back.
    #[test]
    #[ignore]
    fn the_games_rooms_get_a_list_back() {
        let Ok(dir) = std::env::var("VICERPF_GAME_DIR") else { return };
        let dir = std::path::Path::new(&dir);
        let exe = Exe::load(&dir.join("game_scarlett_master.exe")).unwrap();
        fn walk(exe: &Exe, a: &Archive, n: &mut [usize; 2]) {
            for e in a.entries.iter().filter(|e| a.is_archive(e)) {
                walk(exe, &a.nested(exe, e, &format!("{}/{:016x}", a.label, e.name)).unwrap(), n);
            }
            if !a.entries.iter().any(|e| e.ty == Some(TYPE_BOUNDS)) {
                return;
            }
            let toc = a.raw_toc(exe).unwrap().0;
            let (_, mut items, _) = plan(exe, a, vec![]).unwrap();
            items.iter_mut().for_each(|i| i.raw.retain(|v| v.0 != COL_NAMES));
            let all = a.entries.iter().map(|e| (e.name, e.ty)).collect();
            name_lists(&mut items, &all, &|c| a.columns.iter().any(|x| x.0 == c)).unwrap();
            let new = arrays(&lay_out(&toc, &a.header, &items, &array_runs(&a.header, &toc).unwrap(), None).unwrap().0);
            let old = arrays(&toc);
            assert!(old.keys().eq(new.keys()), "{}: another entry has a list", a.label);
            for (k, v) in &old {
                if k.1 == COL_NAMES {
                    let own = a.entries[k.0].name.to_le_bytes();
                    assert!(new[k] == own && v.chunks(8).any(|x| x == own), "{}: {:016x}", a.label, a.entries[k.0].name);
                    n[1] += 1;
                } else {
                    assert!(&new[k] == v, "{}: another column changed", a.label);
                }
            }
            n[0] += 1;
        }
        let mut n = [0; 2];
        walk(&exe, &Archive::open(&exe, &dir.join("levels.rpf")).unwrap(), &mut n);
        println!("{} archives with collision, {} lists", n[0], n[1]);
        assert!(n[1] > 0);
    }

    /// A collision resource with the box `min` to `max` and one child with the type flags `ty`.
    fn zbn(min: [f32; 3], max: [f32; 3], ty: u64) -> Vec<u8> {
        let mut b = vec![0u8; 0xC0];
        b[0x10] = 6;
        for i in 0..3 {
            b[0x20 + 4 * i..0x24 + 4 * i].copy_from_slice(&max[i].to_le_bytes());
            b[0x30 + 4 * i..0x34 + 4 * i].copy_from_slice(&min[i].to_le_bytes());
        }
        b[0x88..0x90].copy_from_slice(&0x5000_00B0u64.to_le_bytes());
        b[0x98] = 1;
        b[0xB0..0xB8].copy_from_slice(&ty.to_le_bytes());
        b
    }

    fn box_row(min: [f32; 3], max: [f32; 3], kind: u8) -> Vec<u8> {
        let mut v: Vec<u8> = min.iter().chain(&max).flat_map(|f| f.to_le_bytes()).collect();
        v.extend([kind, 0, 0, 0]);
        v
    }

    /// The names in the list (`COL_NAMES`) of each entry, by name and type.
    fn lists(exe: &Exe, a: &Archive) -> HashMap<(u64, Option<u8>), Vec<u64>> {
        let (toc, raws) = a.raw_toc(exe).unwrap();
        let list = |r: RawValues| {
            let v = r.into_iter().find(|v| v.0 == COL_NAMES)?.1;
            Some((0..rd32(&v, 4) as usize).map(|i| rd64(&toc, rd32(&v, 0) as usize + i * 8)).collect())
        };
        a.entries.iter().zip(raws).filter_map(|(e, r)| Some(((e.name, e.ty), list(r)?))).collect()
    }

    /// An archive without entries whose table has the columns of maps, and in chunk 11 the kinds of block `kinds`.
    fn map_archive(path: &std::path::Path, kinds: &[u64]) {
        empty_archive(path, &[(COL_LOC, 24), (COL_NAME, 8), (COL_CHUNKS, 8), (COL_BLOCKS, 8), (COL_EA2E, 12), (COL_PARENT, 4)]);
        let mut b = std::fs::read(path).unwrap();
        let mut c = [kinds.len() as u32, 0, 0].map(u32::to_le_bytes).concat();
        for k in kinds {
            c.extend(k.to_le_bytes());
            c.extend([0; 16]);
        }
        (b[0x1A], b[0x1C], b[0x22]) = (1, c.len() as u8, 3);
        c.resize(align(c.len(), 16), 0);
        let part = [&[11u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0][..], &c].concat();
        let size = (b.len() + part.len()) as u32;
        b.splice(0x40..0x40, part);
        b[4..8].copy_from_slice(&size.to_le_bytes());
        b[8..12].copy_from_slice(&size.to_le_bytes());
        std::fs::write(path, b).unwrap();
    }

    /// Blocks that a broken table puts past its end, or names over and over, give an error.
    #[test]
    fn broken_blocks_are_refused_when_an_entry_is_taken_out() {
        // an array at 0 whose elements all name the block of `len` bytes at `at`, the value at 0; `list` is the offset
        // and count the block has of its list
        let run_list = |n: u32, count: u32, at: u32, len: u32, key: u32, list: [u32; 2]| {
            let mut toc: Vec<u8> = (0..n).flat_map(|_| [key, at, len].map(u32::to_le_bytes).concat()).collect();
            toc.resize(if n == 100 { 1 << 20 } else { 0x1000 }, 0);
            if let Some(b) = toc.get_mut(at as usize + 0x1C..at as usize + 0x24) {
                b.copy_from_slice(&list.map(u32::to_le_bytes).concat());
            }
            let raw = vec![(COL_BLOCKS, [0, count, 0].map(u32::to_le_bytes).concat())];
            let mut items = [Item { raw, src: Err(Vec::new()), size: 0, ty: Some(7), align: 16 }];
            drop_arrays(&mut toc, &[1, BLOCK_MAP], &mut items, &mut vec![(COL_BLOCKS, 0, 0x1000)], Vec::new()).map(|_| items[0].raw[0].1.clone())
        };
        let run = |n, count, at, len| run_list(n, count, at, len, 1, [0, 0]).map(|v| v.len());
        // the offset and count, one element, 4 zeros, the block
        assert_eq!(run(1, 1, 0x800, 0x68).unwrap(), 8 + 16 + 0x68);
        // a list of two goes along, and the element's length stays that of the block
        let v = run_list(1, 1, 0x800, 0x68, 1, [0x68, 2]).unwrap();
        assert_eq!((v.len(), rd32(&v, 16)), (8 + 16 + 0x78, 0x68));
        for (key, list, says) in [(1, [0x68, 0x100], "the list of a block"), (1, [u32::MAX; 2], "the list of a block"), (0, [0, 0], "is not known"), (2, [0, 0], "doesn't name")] {
            let e = format!("{:#}", run_list(1, 1, 0x800, 0x68, key, list).unwrap_err());
            assert!(e.contains(says), "{e}");
        }
        assert!(format!("{:#}", run(1, 1, 0x800, 0x20).unwrap_err()).contains("only 32 bytes"));
        for (r, says) in [(run(1, u32::MAX, 0x800, 0x68), "an array of blocks"), (run(1, 1, 0xFF0, 0x68), "a block runs past"), (run(100, 100, 0x800, 0xF_0000), "far more")] {
            assert!(format!("{:#}", r.unwrap_err()).contains(says));
        }
        // a run of no bytes, its one array without elements at the table's end: the value goes, and so does the run
        let raw = vec![(COL_BLOCKS, [0x1000u32, 0, 0].map(u32::to_le_bytes).concat())];
        let (mut items, mut runs) = ([Item { raw, src: Err(Vec::new()), size: 0, ty: Some(7), align: 16 }], vec![(COL_BLOCKS, 0x1000, 0x1000)]);
        drop_arrays(&mut [0; 0x1000], &[], &mut items, &mut runs, vec![(COL_BLOCKS, 0x1000, 0)]).unwrap();
        assert!(items[0].raw.is_empty() && runs.is_empty());
    }

    #[test]
    fn a_new_map_gets_its_row() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-maprows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p: Vec<_> = (0..7).map(|i| dir.join(format!("{i}.rpf"))).collect();
        let change = |n: u64| Change { virt: None, name: n, hash32: None, ty: Some(7), bytes: vec![n as u8; 50], raw: false };
        // a block filled with `b`, and its list of `n` values, whose place is at `field`
        let block = |b: u8, field: usize, n: u32| {
            let mut v = vec![b; 0x68 + 8 * n as usize];
            v[field..field + 8].copy_from_slice(&[if n == 0 { 0 } else { 0x68 }, n].map(u32::to_le_bytes).concat());
            v
        };
        let map = |b: u8| block(b, 0x1C, b as u32 % 3);
        let row = |b: u8, interior: Option<Vec<u8>>, types: &[u32]| MapRow { map: map(b), interior, types: types.to_vec(), parent: 0x100 + b as u32 };
        let key = |n: u64| (n, Some(7));
        let build = |a: &Archive, c, edits: &Edits, to: &std::path::Path| {
            rebuild_edits(&exe, a, c, edits, &mut std::fs::File::create(to).unwrap()).unwrap();
            Archive::open(&exe, to).unwrap()
        };
        // by entry name: the elements of the blocks (key and block), the type files, the first u32 with them, and the parent
        type Row = (Vec<u8>, Vec<u8>, Option<u32>, Option<u32>);
        let rows = |a: &Archive| -> HashMap<u64, Row> {
            let (toc, raws) = a.raw_toc(&exe).unwrap();
            array_runs(&a.header, &toc).unwrap();
            let arr = arrays(&toc);
            let get = |i, c| arr.get(&(i, c)).cloned().unwrap_or_default();
            let int = |r: &RawValues, c| r.iter().find(|v| v.0 == c).map(|v| rd32(&v.1, 0));
            a.entries.iter().zip(&raws).enumerate().map(|(i, (e, r))| (e.name, (get(i, COL_BLOCKS), get(i, COL_EA2E), int(r, COL_EA2E), int(r, COL_PARENT)))).collect()
        };
        let el = |k: u32, b: &[u8]| [&k.to_le_bytes()[..], b].concat();
        let ints = |v: &[u32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        // the interiors' kind first, as in the game's archives that have both
        map_archive(&p[0], &[BLOCK_INTERIOR, BLOCK_MAP]);
        let a0 = Archive::open(&exe, &p[0]).unwrap();
        // maps with lists of none to two names, one with an interior and its list of one ID; two maps with the same row; one with no type files
        let inside = block(0xA5, 0x44, 1);
        let maps = vec![(key(1), row(1, Some(inside.clone()), &[5, 6, 7])), (key(2), row(2, None, &[8])), (key(3), row(2, None, &[8])), (key(4), row(4, None, &[]))];
        let a1 = build(&a0, (1..=5).map(change).collect(), &Edits { maps, ..Default::default() }, &p[1]);
        let two: Row = (el(1, &map(2)), ints(&[8]), Some(0), Some(0x102));
        let want = HashMap::from([
            (1, ([el(0, &inside), el(1, &map(1))].concat(), ints(&[5, 6, 7]), Some(1), Some(0x101))),
            (2, two.clone()),
            (3, two.clone()),
            (4, (el(1, &map(4)), vec![], None, Some(0x104))),
            (5, (vec![], vec![], None, None)),
        ]);
        assert_eq!(rows(&a1), want);
        // the game reads the 64-bit values of a block where they are
        let (toc, raws) = a1.raw_toc(&exe).unwrap();
        for v in raws.iter().flatten().filter(|v| v.0 == COL_BLOCKS).map(|v| &v.1) {
            let (at, n, value) = (rd32(v, 0) as usize, rd32(v, 4) as usize, rd32(v, 8));
            assert!((0..n).all(|k| (value + rd32(&toc, at + 12 * k + 4)) % 8 == 0));
            // as in the game's archives, a list is not in its block's length
            assert!((0..n).all(|k| rd32(&toc, at + 12 * k + 8) == 0x68));
        }
        // the rows go along with another change; one more map comes in beside them
        let a2 = build(&a1, vec![change(6)], &Edits { maps: vec![(key(6), row(6, None, &[9]))], ..Default::default() }, &p[2]);
        let mut all = want.clone();
        all.insert(6, (el(1, &map(6)), ints(&[9]), Some(0), Some(0x106)));
        assert_eq!(rows(&a2), all);
        // a map taken out takes its blocks along, and the archive can be rebuilt again
        let a3 = build(&a2, vec![], &Edits { delete: vec![key(1), key(4)], ..Default::default() }, &p[3]);
        all.retain(|k, _| ![1, 4].contains(k));
        assert_eq!(rows(&a3), all);
        let a4 = build(&a3, vec![change(5)], &Edits::default(), &p[4]);
        assert_eq!(rows(&a4), all);
        assert!(a3.raw_toc(&exe).unwrap().0.len() < a2.raw_toc(&exe).unwrap().0.len());
        // added like another it has its own row, and that one's when it is given none
        let like = vec![(key(7), key(1)), (key(8), key(1))];
        let a5 = build(&a1, vec![change(7), change(8)], &Edits { like, maps: vec![(key(7), row(7, None, &[]))], ..Default::default() }, &p[5]);
        let got = rows(&a5);
        assert_eq!(got[&7], (el(1, &map(7)), vec![], None, Some(0x107)));
        assert_eq!(got[&8], want[&1]);
        // no place for an interior in the table: refused; a map without one goes in, under the key of its kind there
        map_archive(&p[6], &[BLOCK_MAP]);
        let b = Archive::open(&exe, &p[6]).unwrap();
        let edits = |r| Edits { maps: vec![(key(1), r)], ..Default::default() };
        let e = format!("{:#}", check_edits(&exe, &b, vec![change(1)], &edits(row(1, Some(inside), &[]))).unwrap_err());
        assert!(e.contains("no place for one"), "{e}");
        let b1 = build(&b, vec![change(1)], &edits(row(1, None, &[])), &p[0]);
        assert_eq!(rows(&b1)[&1].0, el(0, &map(1)));
        // only an added entry takes a row
        assert!(check_edits(&exe, &a1, vec![change(1)], &edits(row(1, None, &[]))).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_new_room_mesh_gets_the_list_of_its_collision() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-rooms-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p: Vec<_> = (0..8).map(|i| dir.join(format!("{i}.rpf"))).collect();
        let bounds = || zbn([0.0; 3], [1.0; 3], 0x3E);
        let change = |n: u64, ty, bytes: Vec<u8>| Change { virt: None, name: n, hash32: None, ty: Some(ty), bytes, raw: false };
        let build = |a: &Archive, c, to: &std::path::Path| {
            rebuild(&exe, a, c, &mut std::fs::File::create(to).unwrap()).unwrap();
            Archive::open(&exe, to).unwrap()
        };
        let mut cols = vec![(COL_LOC, 24), (COL_LOC_RSC, 20), (COL_NAME, 8), (COL_HASH32, 4), (COL_CHUNKS, 8), (COL_BOX, 28), (COL_NAMES, 8), (ARRAY_COLUMNS[3], 8)];
        cols.sort();
        empty_archive(&p[0], &cols);
        let a0 = Archive::open(&exe, &p[0]).unwrap();
        // two rooms, a mesh and a .zbn without the other
        let a1 = build(&a0, vec![change(1, 11, vec![7; 300]), change(1, 6, bounds()), change(2, 11, vec![8; 90]), change(3, 6, bounds()), change(4, 11, vec![9; 40]), change(4, 6, bounds())], &p[1]);
        let want = HashMap::from([((1, Some(11)), vec![1]), ((4, Some(11)), vec![4])]);
        assert_eq!(lists(&exe, &a1), want);
        // the game wants the names at an address it can read 8 bytes at
        let (_, raws) = a1.raw_toc(&exe).unwrap();
        assert!(raws.iter().flatten().filter(|v| v.0 == COL_NAMES).all(|v| rd32(&v.1, 0) % 8 == 0));
        // the lists that are there go along with another change, and a .zbn that comes later gives its mesh one
        let a2 = build(&a1, vec![change(9, 11, vec![1; 20])], &p[2]);
        assert_eq!(lists(&exe, &a2), want);
        let a3 = build(&a2, vec![change(2, 6, bounds()), change(1, 11, vec![5; 700])], &p[3]);
        let mut all = want.clone();
        all.insert((2, Some(11)), vec![2]);
        assert_eq!(lists(&exe, &a3), all);
        for e in &a3.entries {
            a3.read(&exe, e).unwrap();
        }
        // a pair that came together by renaming has no list, and an in-place write could not give it one: refused, so the
        // archive is rebuilt and has it
        let edits = Edits { rename: vec![((2, Some(11)), 5, Some(5)), ((3, Some(6)), 5, Some(5))], ..Default::default() };
        rebuild_edits(&exe, &a1, vec![], &edits, &mut std::fs::File::create(&p[6]).unwrap()).unwrap();
        let a6 = Archive::open(&exe, &p[6]).unwrap();
        assert_eq!(lists(&exe, &a6), want);
        for c in [(5, 11, vec![8; 90]), (5, 6, bounds())] {
            let e = format!("{:#}", patch_plan(&exe, &a6, &[change(c.0, c.1, c.2.clone())]).unwrap_err());
            assert!(e.contains("has no list of its collision"), "{e}");
            let a7 = build(&a6, vec![change(c.0, c.1, c.2)], &p[7]);
            assert_eq!(lists(&exe, &a7)[&(5, Some(11))], [5]);
        }
        // with a list, and for a mesh without collision, it goes in place as before
        assert_eq!(patch_plan(&exe, &a6, &[change(1, 11, vec![7; 300]), change(1, 6, bounds())]).unwrap().len(), 2);
        assert_eq!(patch_plan(&exe, &a1, &[change(2, 11, vec![8; 90]), change(3, 6, bounds())]).unwrap().len(), 2);
        // a list that is there stays, whatever it holds, when the mesh and the .zbn are both new
        let item = |raw, ty| Item { raw, src: Ok((0, 0)), size: 0, ty: Some(ty), align: 16 };
        let name = |n: u64| (COL_NAME, n.to_le_bytes().to_vec());
        let mut items = vec![item(vec![name(4), (COL_NAMES, vec![9; 8])], 11), item(vec![name(4)], 6)];
        name_lists(&mut items, &[(4, Some(11)), (4, Some(6))].into(), &|_| true).unwrap();
        assert_eq!(items[0].raw, [name(4), (COL_NAMES, vec![9; 8])]);
        // an entry added like a room's mesh gets the list of its own collision, and none without a .zbn
        for (with, own) in [(true, Some(vec![8])), (false, None)] {
            let mut c = vec![change(8, 11, vec![3; 50])];
            c.extend(with.then(|| change(8, 6, bounds())));
            let edits = Edits { like: vec![((8, Some(11)), (1, Some(11)))], ..Default::default() };
            rebuild_edits(&exe, &a1, c, &edits, &mut std::fs::File::create(&p[7]).unwrap()).unwrap();
            assert_eq!(lists(&exe, &Archive::open(&exe, &p[7]).unwrap()).get(&(8, Some(11))), own.as_ref());
        }
        // a new room while another is taken out, and while all of them are
        for gone in [vec![1], vec![1, 4]] {
            let edits = Edits { delete: gone.iter().flat_map(|&n| [(n, Some(11)), (n, Some(6))]).collect(), ..Default::default() };
            rebuild_edits(&exe, &a1, vec![change(8, 11, vec![3; 50]), change(8, 6, bounds())], &edits, &mut std::fs::File::create(&p[7]).unwrap()).unwrap();
            let mut left = want.clone();
            left.retain(|k, _| !gone.contains(&k.0));
            left.insert((8, Some(11)), vec![8]);
            assert_eq!(lists(&exe, &Archive::open(&exe, &p[7]).unwrap()), left);
        }
        // an archive without the column: refused only where a list is needed
        cols.retain(|c| c.0 != COL_NAMES);
        empty_archive(&p[4], &cols);
        let a4 = Archive::open(&exe, &p[4]).unwrap();
        let a5 = build(&a4, vec![change(1, 11, vec![7; 300]), change(3, 6, bounds())], &p[5]);
        let e = format!("{:#}", rebuild(&exe, &a5, vec![change(1, 6, bounds())], &mut std::io::sink()).unwrap_err());
        assert!(e.contains("no column for the collision of a room"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_or_replaced_zbn_gets_its_own_box() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-box-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p: Vec<_> = (0..5).map(|i| dir.join(format!("{i}.rpf"))).collect();
        let change = |n: u64, ty, bytes: Vec<u8>| Change { virt: None, name: n, hash32: Some(n as u32), ty: Some(ty), bytes, raw: false };
        let build = |a: &Archive, c, to: &std::path::Path| {
            rebuild(&exe, a, c, &mut std::fs::File::create(to).unwrap()).unwrap();
            Archive::open(&exe, to).unwrap()
        };
        let boxes = |a: &Archive| {
            let raws = a.raw_toc(&exe).unwrap().1;
            a.entries.iter().zip(raws).map(|(e, r)| (e.name, r.into_iter().find(|v| v.0 == COL_BOX).map(|v| v.1))).collect::<HashMap<_, _>>()
        };
        let mut cols = vec![(COL_LOC, 24), (COL_LOC_RSC, 20), (COL_NAME, 8), (COL_HASH32, 4), (COL_CHUNKS, 8), (COL_BOX, 28)];
        cols.sort();
        // the location without the stored size and the offset
        let loc = |a: &Archive, n: u64| {
            let mut l = a.resource_location(&exe, a.entries.iter().find(|e| e.name == n).unwrap()).unwrap();
            l[8..16].fill(0);
            l
        };
        empty_archive(&p[0], &cols);
        let a0 = Archive::open(&exe, &p[0]).unwrap();
        // added: a normal one, a near one, a far one, and an entry of another type, which gets no box
        let (lo, hi) = ([-1.5, 2.0, -0.25], [4.0, 8.5, 3.0]);
        // the second is given with its sizes, as a loose resource file has them
        let sized = Change { virt: Some(zbn(lo, hi, 2).len() as u64), ..change(2, 6, zbn(lo, hi, 2)) };
        let a1 = build(&a0, vec![change(1, 6, zbn(lo, hi, 0x3E)), sized, change(4, 6, zbn(lo, hi, 1 << 47)), change(3, 11, vec![7; 300])], &p[1]);
        let want = HashMap::from([(1, Some(box_row(lo, hi, 0))), (2, Some(box_row(lo, hi, 1))), (4, Some(box_row(lo, hi, 2))), (3, None)]);
        assert_eq!(boxes(&a1), want);
        // each .zbn is a resource, though the archive had none, with its size in the location; the other one is a file
        for (n, b) in [(1, zbn(lo, hi, 0x3E)), (2, zbn(lo, hi, 2)), (4, zbn(lo, hi, 1 << 47))] {
            let e = a1.entries.iter().find(|e| e.name == n).unwrap();
            let mut l = BOUNDS_LOC;
            l[..4].copy_from_slice(&(2 | b.len() as u32).to_le_bytes());
            assert_eq!((loc(&a1, n), e.ty, e.chunk_fmt), (l.to_vec(), Some(6), 2));
            assert!(a1.read(&exe, e).unwrap() == b);
        }
        assert!(a1.resource_location(&exe, a1.entries.iter().find(|e| e.name == 3).unwrap()).is_err());
        // their own contents back: the same boxes
        let own = a1.entries.iter().map(|e| change(e.name, e.ty.unwrap(), a1.read(&exe, e).unwrap())).collect();
        assert_eq!(boxes(&build(&a1, own, &p[2])), want);
        // a bigger shape in place of the near one: its box changes, its kind and the other rows don't
        let big = [40.0, 85.0, 30.0];
        let a3 = build(&a1, vec![change(2, 6, zbn(lo, big, 0x3E))], &p[3]);
        assert_eq!(boxes(&a3), HashMap::from([(1, want[&1].clone()), (2, Some(box_row(lo, big, 1))), (4, want[&4].clone()), (3, None)]));
        // in place only with the box the table has: a bigger shape, as long as the old one, is refused with the reason
        let plan = |a: &Archive, b: Vec<u8>| patch_plan(&exe, a, &[change(2, 6, b)]);
        assert_eq!(plan(&a1, zbn(lo, hi, 0x3E)).unwrap().len(), 1);
        let why = format!("{:#}", plan(&a1, zbn(lo, big, 2)).unwrap_err());
        assert!(why.contains("covers another area than its box in the table of contents"), "{why}");
        assert_eq!(plan(&a3, zbn(lo, big, 2)).unwrap().len(), 1);
        let same = |n: u64, b: Vec<u8>| same_box(&exe, &a1, a1.entries.iter().find(|e| e.name == n).unwrap(), &b).unwrap();
        assert_eq!([same(2, zbn(lo, hi, 0x3E)), same(2, zbn(lo, big, 2)), same(3, vec![7; 300])], [true, false, true]);
        assert!(!row_has_box(&vec![(COL_NAME, vec![1; 8])], &zbn(lo, hi, 2)).unwrap());
        // three of the game's own: rounded to 6 decimals
        let b = zbn_box(&zbn([-9042.328, -5864.7866, -7.2579217], [-8838.995, -5778.8613, -3.8697066], 1), None).unwrap();
        assert_eq!(b[..], box_row([-9042.328, -5864.7866, -7.257922], [-8838.995, -5778.8613, -3.869707], 0)[..]);
        // contents without a usable box
        let refused = |a: &Archive, b: Vec<u8>| format!("{:#}", rebuild(&exe, a, vec![change(1, 6, b)], &mut std::io::sink()).unwrap_err());
        assert!(refused(&a1, vec![0; 0x40]).contains("not a collision resource"));
        assert!(refused(&a1, vec![0; 0x100]).contains("its root shape is of kind 0, not 6"));
        assert!(refused(&a1, [&b"RSC8"[..], &[0; 12], &zbn(lo, hi, 0x3E)].concat()).contains("RSC8 header"));
        assert!(refused(&a1, zbn(hi, lo, 0x3E)).contains("no usable box"));
        assert!(refused(&a1, zbn([f32::NAN; 3], hi, 0x3E)).contains("no usable box"));
        // one that is a file, as vicerpf stored a new one before: replaced, it is a resource
        let mut raw = vec![(COL_NAME, vec![1; 8]), (COL_LOC, vec![0; 24])];
        let form = collision_row(&mut raw, &change(1, 6, zbn(lo, hi, 0x3E)), Form::Chunks(4), true, &|_| true).unwrap();
        assert!(matches!(form, Form::Resource(4)));
        assert_eq!(raw, [(COL_NAME, vec![1; 8]), (COL_BOX, box_row(lo, hi, 0).to_vec()), (COL_LOC_RSC, BOUNDS_LOC.to_vec())]);
        // an archive without one of the columns
        for (col, what) in [(COL_LOC_RSC, "no resource location column"), (COL_BOX, "no box column")] {
            let cols: Vec<_> = cols.iter().copied().filter(|c| c.0 != col).collect();
            empty_archive(&p[4], &cols);
            let a4 = Archive::open(&exe, &p[4]).unwrap();
            let e = refused(&a4, zbn(lo, hi, 0x3E));
            assert!(e.contains(what), "{e}");
            rebuild(&exe, &a4, vec![change(1, 11, vec![7; 300])], &mut std::io::sink()).unwrap();
        }
        // a box column of another width
        let wide: Vec<_> = cols.iter().map(|&(c, w)| (c, if c == COL_BOX { 32 } else { w })).collect();
        empty_archive(&p[4], &wide);
        let e = refused(&Archive::open(&exe, &p[4]).unwrap(), zbn(lo, hi, 0x3E));
        assert!(e.contains("32 bytes an entry, not the game's 28"), "{e}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Against the game's own archives (VICERPF_GAME_DIR): each one with collision, rebuilt with all its `.zbn` given
    /// their own contents back, has the boxes it had.
    #[test]
    #[ignore]
    fn the_games_boxes_come_out_of_its_collision() {
        let Ok(dir) = std::env::var("VICERPF_GAME_DIR") else { return };
        let dir = std::path::Path::new(&dir);
        let exe = Exe::load(&dir.join("game_scarlett_master.exe")).unwrap();
        let names = std::env::var("VICERPF_CHECK_ARCHIVES").unwrap_or("pack/shared_minigame000/shared_minigame000.rpf".into());
        fn walk(exe: &Exe, a: &Archive, n: &mut [usize; 3]) {
            for e in a.entries.iter().filter(|e| a.is_archive(e)) {
                walk(exe, &a.nested(exe, e, &format!("{}/{:016x}", a.label, e.name)).unwrap(), n);
            }
            let changes: Vec<Change> = a.entries.iter().filter(|e| e.ty == Some(TYPE_BOUNDS))
                .map(|e| Change { virt: Some(e.virt), name: e.name, hash32: e.hash32, ty: e.ty, bytes: a.read(exe, e).unwrap(), raw: true }).collect();
            if changes.is_empty() {
                return;
            }
            // the kind a new entry with these contents would get
            let raws = a.raw_toc(exe).unwrap().1;
            let chunk4 = a.entries.iter().any(|e| e.chunk_fmt == 4);
            for c in &changes {
                let i = a.entries.iter().position(|e| (e.name, e.ty) == (c.name, c.ty)).unwrap();
                // and the location and the chunk table's format
                let mut loc = raws[i].iter().find(|v| v.0 == COL_LOC_RSC).unwrap().1.clone();
                assert_eq!((rd32(&loc, 0) & 0x7FFF_FFF0) as usize, c.bytes.len());
                let flags = rd32(&loc, 0) & 0x8000_000F;
                loc[..4].copy_from_slice(&flags.to_le_bytes());
                loc[8..16].fill(0);
                assert_eq!((&loc[..], a.entries[i].chunk_fmt), (&BOUNDS_LOC[..], if chunk4 { 4 } else { 2 }), "{}: {:016x}", a.label, c.name);
                let old = &raws[i].iter().find(|v| v.0 == COL_BOX).unwrap().1;
                n[1] += 1;
                n[2] += (zbn_box(&c.bytes, None).unwrap()[..] == old[..]) as usize;
            }
            let (_, items, _) = plan_edits(exe, a, changes, &Edits::default()).unwrap();
            let rows = |r: &RawValues| (r.iter().find(|v| v.0 == COL_NAME).unwrap().1.clone(), r.iter().find(|v| v.0 == COL_BOX).map(|v| v.1.clone()));
            let mut old: Vec<_> = raws.iter().map(rows).collect();
            let mut new: Vec<_> = items.iter().map(|i| rows(&i.raw)).collect();
            old.sort();
            new.sort();
            assert!(old == new, "{}: a box changed", a.label);
            n[0] += 1;
        }
        for name in names.split(';') {
            let mut n = [0; 3];
            walk(&exe, &Archive::open(&exe, &dir.join(name)).unwrap(), &mut n);
            println!("{name}: {} archives with collision, {} .zbn", n[0], n[1]);
            assert!(n[0] > 0);
            assert_eq!(n[2], n[1], "{name}: a new .zbn with the same contents would get another box");
        }
    }

    #[test]
    fn archives_round_trip_through_rebuilds() {
        let exe = Exe::empty();
        let dir = std::env::temp_dir().join(format!("vicerpf-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p0, p1, p2) = (dir.join("0.rpf"), dir.join("1.rpf"), dir.join("2.rpf"));
        empty_archive(&p0, &[(COL_LOC, 24), (COL_NAME, 8), (COL_HASH32, 4), (COL_CHUNKS, 8)]);
        let a0 = Archive::open(&exe, &p0).unwrap();
        assert!(a0.entries.is_empty());
        // two entries: one compressible over several chunks, one small
        let big: Vec<u8> = (0..200_000u32).map(|i| (i / 7 % 251) as u8).collect();
        let (n1, n2) = (crate::hash::name64("data/big"), crate::hash::name64("small.txt"));
        let add = vec![
            Change { virt: None, name: n1, hash32: Some(crate::hash::joaat("data/big")), ty: Some(11), bytes: big.clone(), raw: false },
            Change { virt: None, name: n2, hash32: None, ty: None, bytes: b"hi".to_vec(), raw: false },
        ];
        rebuild(&exe, &a0, add, &mut std::fs::File::create(&p1).unwrap()).unwrap();
        let a1 = Archive::open(&exe, &p1).unwrap();
        assert_eq!(a1.entries.len(), 2);
        let get = |a: &Archive, n: u64| a.read(&exe, a.entries.iter().find(|e| e.name == n).unwrap()).unwrap();
        assert_eq!((get(&a1, n1), get(&a1, n2)), (big.clone(), b"hi".to_vec()));
        let e1 = a1.entries.iter().find(|e| e.name == n1).unwrap();
        assert_eq!((e1.ty, e1.chunks.len(), e1.hash32), (Some(11), 4, Some(crate::hash::joaat("data/big"))));
        // replace one: the other keeps its stored bytes
        let rep = vec![Change { virt: None, name: n2, hash32: None, ty: None, bytes: b"changed".to_vec(), raw: true }];
        rebuild(&exe, &a1, rep, &mut std::fs::File::create(&p2).unwrap()).unwrap();
        let a2 = Archive::open(&exe, &p2).unwrap();
        assert_eq!((get(&a2, n1), get(&a2, n2)), (big, b"changed".to_vec()));
        let _ = std::fs::remove_dir_all(dir); // the archives stay mapped (Windows keeps them) until exit
    }
}
