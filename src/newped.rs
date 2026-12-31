//! `ped copy`: a ped of the game copied under a name of its own, so the game has one more ped and no ped of its own
//! changes. A ped is a record in a ped list (`metapeds`), a row of the table of outfits (`kitped_definitions`), a file
//! of kits (`.zkit`) and the skeleton its record names. A ped with a body of its own also has pieces (`.zdd`, three
//! levels of detail), a picture, and a row for each in a list of assets. All but the picture goes in one pack of our
//! own (`pack/q/q.rpf`), which `appdata0.rpf/install.dat` mounts; the picture goes in the game's store.
//!
//! The lists of assets and of peds add up over the files the game reads. The table of outfits does not: the last file
//! read replaces it, so the pack holds the whole table with our peds added, and there is one pack for all of them.
use crate::catalog;
use crate::mods::own::{PLACES, came_with, hash_of, shared};
use crate::mods::{WithPeds, sha256, with_peds};
use crate::psin::Dict;
use crate::{Ctx, modpack, pso};
use anyhow::{Context, Result, bail, ensure};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use vicerpf_core::hash::{joaat, name64};
use vicerpf_core::rpf::{Archive, Entry};
use vicerpf_core::write;

/// The pack's name and mount letter.
const PACK: &str = "q";
/// Where the pack goes below the folder written, and in a mods folder.
const PACK_FILE: &str = "own/rpf/pack/q/q.rpf";
const INSTALL: &str = "package/appdata0.rpf/install.dat.patch.json";
/// Two rows every ped can use, whose pictures are one colour: a flat bump picture, and a mask that is rough all over and
/// takes no light away. A body with no mask at all is drawn black where the sun does not reach it.
const FLAT_NORMAL: u64 = 0x683D_29B6_8D1E_A44C;
const FLAT_MASK: u64 = 0x35F3_47B6_9EB6_AC27;
/// What a mask has two pictures for, by joaat: how rough and how metal a place is, and the small pattern on it. And the
/// second picture of `FLAT_MASK`, which is no pattern.
const MASK_PICTURES: [u32; 2] = [0x179E_B44A, 0x4CF4_1EF4];
const NO_PATTERN: u64 = 0x6BAE_5CB2_7232_2C12;
/// The archive of the peds' skeletons, in packs.rpf.
const SKELETONS: &str = "packs/base/models/metaped_fragments.rpf";
const MANIFEST: &str = "package/vicerpf-mod.json";
/// The texture store of our pictures: one of the four of the peds, by the low 2 bits of the picture's name64. All of
/// ours get a name that goes in the first, so a mod rebuilds one store and not four.
const STORE: &str = "package/data/ttdb/peds/ttdb_peds_0_3.ttpf";
/// The levels of detail of a piece.
const LEVELS: [&str; 3] = ["", "+hi", "+lo"];
/// The bytes of a ped's record, and of a place and a row in the table of outfits.
const RECORD: usize = 0x180;
const PLACE: usize = 24;
const ROW: usize = 0x20;
/// The ped whose clothes a new body goes in when its donor wears more than one piece: the only one of the game's 1,463
/// named peds that wears a single piece for its whole body.
const ONE_PIECE: &str = "cs_ricardo_diaz";

/// What `ped copy` is asked for.
pub struct Copy<'a> {
    pub game: &'a Path,
    pub donor: &'a str,
    pub name: &'a str,
    pub out: &'a Path,
    pub body: Option<Body<'a>>,
    /// A PNG of 1024x1024.
    pub picture: Option<Vec<u8>>,
    /// The bumps of `body`, a DDS of 1024x1024. None is a body with none.
    pub bumps: Option<Vec<u8>>,
    /// How rough `body` is, a DDS of 1024x1024 made as the first picture of a mask. None is rough all over.
    pub shine: Option<Vec<u8>>,
    /// What to say about the ped once it is written. Making its body can add to it.
    pub notes: &'a RefCell<Vec<String>>,
}

/// Makes a ped's pieces out of the donor's: its skeleton and its piece at each of the `LEVELS`, as files that say how
/// long their parts are, and gives the pieces in the same order.
pub type Make<'a> = &'a dyn Fn(&[u8], &[Vec<u8>]) -> Result<Vec<Vec<u8>>>;

/// Where the body of the new ped comes from.
#[derive(Clone, Copy)]
pub enum Body<'a> {
    /// A folder with the donor's pieces, a body of your own in them.
    Folder(&'a Path),
    Made(Make<'a>),
}

fn r32(d: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(d.get(at..at + 4).context("a value past the end of the file")?.try_into()?))
}

fn r64(d: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(d.get(at..at + 8).context("a value past the end of the file")?.try_into()?))
}

fn put(d: &mut [u8], at: usize, b: &[u8]) {
    d[at..at + b.len()].copy_from_slice(b);
}

/// The blocks of a PSIN file: type, offset and length. The table is 16 bytes a block from +8 (type, length, 8 bytes
/// 0xAA), then the blocks, each on 16 bytes.
struct Blocks(Vec<(u32, usize, usize)>);

impl Blocks {
    fn of(d: &[u8]) -> Result<Blocks> {
        ensure!(d.get(..4) == Some(b"PSIN"), "not a PSIN file");
        let end = u32::from_be_bytes(d.get(4..8).context("cut off")?.try_into()?) as usize;
        ensure!(end <= d.len(), "cut off");
        let mut list = Vec::new();
        while let Some(h) = d[..end].get(8 + 16 * list.len()..24 + 16 * list.len()).filter(|h| h[8..] == [0xAA; 8]) {
            list.push((r32(h, 0)?, 0, r32(h, 4)? as usize));
        }
        let mut at = (8 + 16 * list.len()).next_multiple_of(16);
        for b in &mut list {
            b.1 = at;
            at = at.checked_add(b.2).filter(|&e| e <= end).context("a block past the end of the file")?.next_multiple_of(16);
        }
        Ok(Blocks(list))
    }

    /// The offset of the `len` bytes a reference points at: the block's number from 1 in the low 20 bits, then the
    /// offset in it.
    fn at(&self, r: u64, len: usize) -> Result<usize> {
        let b = ((r & 0xF_FFFF) as usize).checked_sub(1).and_then(|n| self.0.get(n)).context("a reference to a block the file does not have")?;
        let o = (r >> 20) as usize;
        ensure!(o.checked_add(len).is_some_and(|e| e <= b.2), "a reference past the end of its block");
        Ok(b.1 + o)
    }

    /// The only block of the type `ty`: its number from 0.
    fn only(&self, ty: u32) -> Result<usize> {
        let mut of = (0..self.0.len()).filter(|&i| self.0[i].0 == ty);
        match (of.next(), of.next()) {
            (Some(i), None) => Ok(i),
            _ => bail!("the file does not have one block of the type 0x{ty:08X}"),
        }
    }
}

/// Puts `bytes` at `at` in the block `n`, the last one, and drops `cut` bytes there. The lengths in the header follow.
fn splice(d: &mut Vec<u8>, blocks: &Blocks, n: usize, at: usize, cut: usize, bytes: &[u8]) -> Result<()> {
    let (_, start, len) = blocks.0[n];
    ensure!(n + 1 == blocks.0.len(), "the block to change is not the last one");
    let end = u32::from_be_bytes(d[4..8].try_into()?) as usize;
    ensure!(start + len == end, "the last block does not end where the file's data ends");
    let len = len - cut + bytes.len();
    ensure!(len.is_multiple_of(16), "a block of {len} bytes");
    d.splice(at..at + cut, bytes.iter().copied());
    put(d, 8 + 16 * n + 4, &u32::try_from(len)?.to_le_bytes());
    put(d, 4, &u32::try_from(start + len)?.to_be_bytes());
    Ok(())
}

/// The records of a ped list (`metapeds.zmt`): where the block starts and how many it has.
fn records(d: &[u8]) -> Result<(Blocks, usize, usize, usize)> {
    let b = Blocks::of(d)?;
    let n = b.only(0xEB66_D086)?;
    let (_, at, len) = b.0[n];
    ensure!(len.is_multiple_of(RECORD), "a ped list of another make");
    Ok((b, n, at, len / RECORD))
}

/// The record of the ped `name` in a ped list.
fn record<'a>(d: &'a [u8], name: &str) -> Result<Option<&'a [u8]>> {
    let (_, _, at, n) = records(d)?;
    Ok(d[at..at + n * RECORD].chunks_exact(RECORD).find(|r| r[..8] == name64(name).to_le_bytes()))
}

/// The donor's record as the ped `name`'s: its name64 and its joaat, twice, then the donor's fields.
fn renamed(record: &[u8], donor: &str, name: &str) -> Result<Vec<u8>> {
    let (old, new) = (joaat(donor).to_le_bytes(), joaat(name).to_le_bytes());
    ensure!(record[8..12] == old && record[12..16] == old, "the record of {donor} does not start with its name");
    let mut r = record.to_vec();
    put(&mut r, 0, &name64(name).to_le_bytes());
    put(&mut r, 8, &new);
    put(&mut r, 12, &new);
    Ok(r)
}

/// The ped list `d` with `record` as its last one; with `alone` as its only one.
fn listed(d: &[u8], record: &[u8], alone: bool) -> Result<Vec<u8>> {
    let (b, n, at, count) = records(d)?;
    let kept = if alone { 0 } else { count };
    let mut out = d.to_vec();
    splice(&mut out, &b, n, at + kept * RECORD, (count - kept) * RECORD, record)?;
    // the array in the root: a reference, then its count and its room
    let root = b.0.first().context("no root")?.1;
    ensure!(b.at(r64(d, root)?, 0)? == at && d.get(root + 8..root + 12) == Some(&[u16::try_from(count)?.to_le_bytes(); 2].concat()[..]), "a ped list of another make");
    put(&mut out, root + 8, &[u16::try_from(kept + 1)?.to_le_bytes(); 2].concat());
    pso::checksum(&mut out);
    Ok(out)
}

/// The table of outfits (`kitped_definitions.zmt`): places of 24 bytes (key, 0, the count twice, a reference to the
/// rows), a power of two of them. A key's place is its low bits, or the next free one.
struct Outfits {
    blocks: Blocks,
    places: usize,
    mask: usize,
    /// The block of the head: how many places, how many used.
    head: usize,
}

impl Outfits {
    fn of(d: &[u8]) -> Result<Outfits> {
        let blocks = Blocks::of(d)?;
        let (table, head) = (blocks.0[blocks.only(0x100)?], blocks.0[blocks.only(0x890A_CA98)?]);
        let n = r32(d, head.1)? as usize;
        ensure!(n.is_power_of_two() && n * PLACE == table.2, "a table of outfits of another make");
        Ok(Outfits { blocks, places: table.1, mask: n - 1, head: head.1 })
    }

    /// The place of `key`, or the free one it would go to.
    fn place(&self, d: &[u8], key: u32) -> Result<(usize, bool)> {
        for i in 0..=self.mask {
            let at = self.places + ((key as usize + i) & self.mask) * PLACE;
            match r32(d, at)? {
                0 => return Ok((at, false)),
                k if k == key => return Ok((at, true)),
                _ => {}
            }
        }
        bail!("the table of outfits is full")
    }

    /// The rows of `key`.
    fn rows<'a>(&self, d: &'a [u8], key: u32) -> Result<Option<&'a [u8]>> {
        let (at, there) = self.place(d, key)?;
        if !there {
            return Ok(None);
        }
        let n = r32(d, at + 8)? as usize * ROW;
        let o = self.blocks.at(r64(d, at + 16)?, n)?;
        Ok(Some(&d[o..o + n]))
    }
}

/// The table of outfits `d` with `rows` as those of the new key `key`.
fn dressed(d: &[u8], key: u32, rows: &[u8]) -> Result<Vec<u8>> {
    let t = Outfits::of(d)?;
    let (at, there) = t.place(d, key)?;
    ensure!(!there, "the table of outfits already has 0x{key:08X}");
    let last = t.blocks.0.len() - 1;
    let (ty, start, len) = t.blocks.0[last];
    ensure!(ty == 0xA5EA_6310, "the last block of the table of outfits is not of its rows");
    ensure!(len + rows.len() <= 0x10_0000, "the last block of the table of outfits is full");
    let used = r32(d, t.head + 4)?;
    // the game's own table is 2/3 full; it looks from place to place, so some have to stay free
    ensure!((used as usize + 1) * 8 <= (t.mask + 1) * 7, "the table of outfits is full");
    let mut out = d.to_vec();
    let n = u32::try_from(rows.len() / ROW)?;
    put(&mut out, at, &[key, 0, n, n].map(u32::to_le_bytes).concat());
    put(&mut out, at + 16, &((len as u64) << 20 | (last as u64 + 1)).to_le_bytes());
    put(&mut out, t.head + 4, &(used + 1).to_le_bytes());
    splice(&mut out, &t.blocks, last, start + len, 0, rows)?;
    pso::checksum(&mut out);
    Ok(out)
}

/// A table of a list of assets (METAPED_ASSETS): groups of 16 tag bytes (0x80 is a free one) and 16 rows. A key's
/// group is by its bits from 7 on, its tag the low 7; when the group is full it goes to another.
struct Rows {
    /// Where the table's groups and count are in the root.
    root: usize,
    at: usize,
    groups: usize,
    size: usize,
}

/// The tables of a list of assets: the pieces, then the colour, normal and mask pictures. A fifth is not known.
fn assets(d: &[u8]) -> Result<Vec<Rows>> {
    let b = Blocks::of(d)?;
    let root = b.0[b.only(0x1EDE_E47E)?].1;
    let mut out = Vec::new();
    for (i, size) in [0x40, 0x60, 0x60, 0x60].into_iter().enumerate() {
        let root = root + 16 * i;
        let groups = r32(d, root)? as usize;
        ensure!(groups == 0 || groups.is_power_of_two(), "a list of assets of another make");
        let at = if groups == 0 { 0 } else { b.at(r64(d, root + 8)?, groups.checked_mul(16 + 16 * size).context("too many groups")?)? };
        out.push(Rows { root, at, groups, size });
    }
    Ok(out)
}

impl Rows {
    /// Every row: where its tag is and where it is.
    fn all(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        (0..self.groups * 16).map(|i| {
            let g = self.at + i / 16 * (16 + 16 * self.size);
            (g + i % 16, g + 16 + i % 16 * self.size)
        })
    }

    fn find(&self, d: &[u8], key: u64) -> Option<usize> {
        self.all().find(|&(t, r)| d[t] < 0x80 && d[r..r + 8] == key.to_le_bytes()).map(|x| x.1)
    }
}

/// The list of assets `d` with one row, in the table `table`: the one of `old`, as `new`. `change` is given the row.
/// The names in the row that are not its key are for `change`.
fn one_asset(d: &[u8], table: usize, old: u64, new: u64, change: impl Fn(&mut [u8]) -> Result<()>) -> Result<Option<Vec<u8>>> {
    let tables = assets(d)?;
    let t = &tables[table];
    let Some(at) = t.find(d, old) else { return Ok(None) };
    let mut row = d[at..at + t.size].to_vec();
    change(&mut row)?;
    ensure!(row[..8] == new.to_le_bytes(), "the row does not have its new name");
    let mut out = d.to_vec();
    for t in &tables {
        for (tag, r) in t.all() {
            out[tag] = 0x80;
            out[r..r + t.size].fill(0);
        }
        put(&mut out, t.root + 4, &0u32.to_le_bytes());
    }
    only_row(&mut out, t, new, &row);
    pso::checksum(&mut out);
    Ok(Some(out))
}

/// Puts `row`, that of the key `new`, in the empty table `t` of `d`.
fn only_row(d: &mut [u8], t: &Rows, new: u64, row: &[u8]) {
    let g = t.at + ((new >> 7) as usize & (t.groups - 1)) * (16 + 16 * t.size);
    d[g] = (new & 0x7F) as u8;
    put(d, g + 16, row);
    put(d, t.root + 4, &1u32.to_le_bytes());
}

/// Gives `d`, which `one_asset` made of the list `stock`, a row for the bump picture `new` too. The game's rows of those
/// are all the same but for their key, so it is the first one of `stock` with its key changed.
fn with_bumps(d: &mut [u8], stock: &[u8], new: u64) -> Result<()> {
    let t = &assets(stock)?[2];
    let at = t.all().find(|&(tag, _)| stock[tag] < 0x80).context("the list of pictures has none of bumps")?.1;
    let old = &stock[at..at + t.size];
    let (row, times) = swapped(old, &[(old[..8].to_vec(), new.to_le_bytes().to_vec())]);
    ensure!(times == [2], "the row of a picture of bumps is of another make");
    only_row(d, t, new, &row);
    pso::checksum(d);
    Ok(())
}

/// Gives `d`, which `one_asset` made of the list `stock`, a row for the mask `new` too, with `picture` as its first
/// picture. The game's rows of masks with two pictures are all the same but for their key and where the names of the two
/// are. It is the first of those with its key changed, and as no other row is left in `d`, the names go over its own.
fn with_mask(d: &mut [u8], stock: &[u8], new: u64, picture: u64) -> Result<()> {
    let t = &assets(stock)?[3];
    let blocks = Blocks::of(stock)?;
    let entry = |i: usize, name: u64| [&(MASK_PICTURES[i] as u64).to_le_bytes()[..], &name.to_le_bytes()].concat();
    let two = t.all().filter(|&(tag, _)| stock[tag] < 0x80).find_map(|(_, r)| {
        // the count of the names, and how many there is room for
        let names = (stock[r + 0x50..r + 0x54] == [2, 0, 2, 0]).then(|| blocks.at(r64(stock, r + 0x48).ok()?, 32).ok())??;
        (0..2).all(|i| stock[names + 16 * i..][..8] == entry(i, 0)[..8]).then_some((r, names))
    });
    let (at, names) = two.context("the list of pictures has no mask of two pictures")?;
    let old = &stock[at..at + t.size];
    let (row, times) = swapped(old, &[(old[..8].to_vec(), new.to_le_bytes().to_vec())]);
    ensure!(times == [2], "the row of a mask is of another make");
    put(d, names, &[entry(0, picture), entry(1, NO_PATTERN)].concat());
    only_row(d, t, new, &row);
    pso::checksum(d);
    Ok(())
}

/// Every `from` in `d` as the `to` beside it, in one pass, so nothing new is changed again. Gives how often each was there.
fn swapped(d: &[u8], pairs: &[(Vec<u8>, Vec<u8>)]) -> (Vec<u8>, Vec<usize>) {
    let (mut out, mut times, mut i) = (d.to_vec(), vec![0; pairs.len()], 0);
    while i < d.len() {
        match pairs.iter().position(|(f, _)| d[i..].starts_with(f)) {
            Some(p) => {
                put(&mut out, i, &pairs[p].1);
                times[p] += 1;
                i += pairs[p].0.len();
            }
            None => i += 1,
        }
    }
    (out, times)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// The names in a ped's kits (`.zkit`, as its XML).
#[derive(Debug, Default, PartialEq)]
struct Kits {
    /// The joaat of each kit, and of each outfit made of them.
    kits: Vec<u32>,
    outfits: Vec<u32>,
    /// The name64 of each piece, and of the pictures on them.
    pieces: Vec<u64>,
    colours: Vec<u64>,
    normals: Vec<u64>,
    masks: Vec<u64>,
}

impl Kits {
    fn of(xml: &str) -> Result<Kits> {
        let doc = roxmltree::Document::parse(xml).context("the kit's XML")?;
        let keys = |ty: &str| {
            let mut out = Vec::new();
            for k in doc.descendants().filter(|n| n.attribute("type") == Some(ty)).filter_map(|n| catalog::kit_hash(n, "_0x65121749")) {
                if k != 0 && !out.contains(&k) {
                    out.push(k);
                }
            }
            out
        };
        let names = |tag: &str| {
            let mut out = Vec::new();
            for t in doc.descendants().filter(|n| n.has_tag_name(tag)).filter_map(|n| n.text()) {
                // the 8 bytes as they are in the file
                if let Some(v) = u64::from_str_radix(t, 16).ok().filter(|_| t.len() == 16).map(u64::swap_bytes).filter(|&v| v != 0 && !out.contains(&v)) {
                    out.push(v);
                }
            }
            out
        };
        Ok(Kits { kits: keys("_0xF795E8BA"), outfits: keys("_0xA9D57751"), pieces: names("_0x41ACF8EB"), colours: names("_0xEAD733FC"), normals: names("_0xD689B17F"), masks: names("_0x9D1000D8") })
    }
}

/// The new names of a ped with a body or a picture of its own.
struct Names {
    piece: String,
    picture: String,
    bumps: String,
    /// The mask, and its picture of how rough the body is.
    mask: String,
    shine: String,
}

impl Names {
    fn of(name: &str) -> Names {
        // the store of these three has the names whose name64 & 3 is 0
        let stored = |kind: &str| (0..).map(|i| format!("{name}_body_{kind}{i}")).find(|p| name64(p) & 3 == 0).expect("one in four");
        Names { piece: format!("{name}_body_full"), picture: stored("ab"), bumps: stored("nm"), mask: format!("{name}_body_mask"), shine: stored("ro") }
    }
}

/// A ped's kits `d` with names of their own. `look`: the pieces are not the donor's, so its bump and mask pictures,
/// which are painted for its own body, make way for this picture of bumps and this mask. Gives the kits and the pairs
/// of keys that changed.
#[allow(clippy::type_complexity)]
fn own_kits(d: &[u8], k: &Kits, name: &str, names: &Names, look: Option<[u64; 2]>) -> Result<(Vec<u8>, Vec<(Vec<u8>, Vec<u8>)>)> {
    let mut keys: Vec<(u32, u32)> = k.kits.iter().enumerate().map(|(i, &o)| (o, joaat(&format!("{name}_kit_{i}")))).collect();
    keys.extend(k.outfits.iter().enumerate().map(|(i, &o)| (o, joaat(&format!("{name}_outfit_{i}")))));
    let distinct: HashSet<u32> = keys.iter().flat_map(|k| [k.0, k.1]).collect();
    ensure!(distinct.len() == 2 * keys.len(), "two of the kits' names have one hash: use another name than {name}");
    let mut long: Vec<(u64, u64)> = vec![(k.pieces[0], name64(&names.piece))];
    long.extend(k.colours.iter().map(|&c| (c, name64(&names.picture))));
    if let Some([bumps, mask]) = look {
        long.extend(k.normals.iter().map(|&p| (p, bumps)).chain(k.masks.iter().map(|&p| (p, mask))));
    }
    let keys: Vec<(Vec<u8>, Vec<u8>)> = keys.iter().map(|k| (k.0.to_le_bytes().to_vec(), k.1.to_le_bytes().to_vec())).collect();
    let all: Vec<_> = long.iter().map(|k| (k.0.to_le_bytes().to_vec(), k.1.to_le_bytes().to_vec())).chain(keys.iter().cloned()).collect();
    let (out, times) = swapped(d, &all);
    ensure!(times.iter().all(|&n| n > 0), "a name of the kits is not in their file as it is");
    Ok((out, keys))
}

/// The XML of kits with the names changed as `own_kits` changes them, to check its result against.
fn kits_xml(xml: &str, old: &[u8], new: &[u8], k: &Kits, name: &str, names: &Names, look: Option<[u64; 2]>) -> Result<bool> {
    let mut want = xml.to_string();
    for (i, o) in k.kits.iter().enumerate() {
        want = want.replace(&format!("0x{o:08X}<"), &format!("0x{:08X}<", joaat(&format!("{name}_kit_{i}"))));
    }
    for (i, o) in k.outfits.iter().enumerate() {
        want = want.replace(&format!("0x{o:08X}<"), &format!("0x{:08X}<", joaat(&format!("{name}_outfit_{i}"))));
    }
    let mut text = |o: u64, n: u64| want = want.replace(&hex(&o.to_le_bytes()), &hex(&n.to_le_bytes()));
    text(k.pieces[0], name64(&names.piece));
    k.colours.iter().for_each(|&c| text(c, name64(&names.picture)));
    if let Some([bumps, mask]) = look {
        k.normals.iter().for_each(|&p| text(p, bumps));
        k.masks.iter().for_each(|&p| text(p, mask));
    }
    ensure!(old.len() == new.len(), "the kits changed their length");
    let got = pso::to_xml(new, new.len() as u64, &Dict(&|_| None))?.context("the kits are not PSO data")?;
    Ok(got == want)
}

/// The piece `d` of `old` as one of `new`: the joaat of its name, its name in text, and the picture it is painted with.
fn own_piece(d: &[u8], old: &str, new: &str, pictures: &[u64], picture: u64) -> Result<(Vec<u8>, u64)> {
    let (was, text) = (format!("{old}.#dr\0"), format!("{new}.#dr"));
    ensure!(text.len() < was.len(), "the name {new} is longer than {old}: use a shorter one");
    let mut to = text.into_bytes();
    to.resize(was.len(), 0);
    // the hash array of a dictionary of drawables, at +0x20
    let at = (r64(d, 0x20)? & 0xFFF_FFFF) as usize;
    ensure!(r32(d, at)? == joaat(old), "the piece is not {old}: a body has to keep the name of the piece it was made with");
    let painted: Vec<u64> = pictures.iter().copied().filter(|p| d.windows(8).any(|w| w == p.to_le_bytes())).collect();
    let [from] = painted[..] else { bail!("{old} names {} of the pictures of its ped, not one", painted.len()) };
    let (mut out, times) = swapped(d, &[(from.to_le_bytes().to_vec(), picture.to_le_bytes().to_vec()), (was.into_bytes(), to)]);
    ensure!(times == [1, 1], "{old} has its picture {} times and its name {} times, not once", times[0], times[1]);
    put(&mut out, at, &joaat(new).to_le_bytes());
    Ok((out, from))
}

const HEAD: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>\n";

/// A file of a pack's `data` folder in a change set.
pub(crate) fn item(file: &str, ty: &str) -> String {
    format!("    <Item>\n      <filename>$(target)/data/{file}</filename>\n      <fileType>{ty}</fileType>\n      <flags>Persistent</flags>\n      <contents>CONTENTS_DEFAULT</contents>\n    </Item>\n")
}

/// The texts of the pack `pack`: its change sets, each a name and its items, in the order the game loads them, and the
/// groups that say when, each with the names of its sets.
pub(crate) fn pack_texts(pack: &str, sets: &[(&str, String)], groups: &[(&str, &[&str])]) -> Vec<(String, String)> {
    let set = |id: &str, items: &str| format!("{HEAD}<CDataFileMgr__ContentChangeSetDef>\n  <id>{pack}_{id}</id>\n  <registrationGroup />\n  <fileList>\n{items}  </fileList>\n  <flags>Default</flags>\n  <changesetIncludeFlags />\n  <mapAddAtPhase value=\"0\" />\n  <mapRemoveAtPhase value=\"0\" />\n  <executionConditions>\n    <activeChangesetConditions />\n    <genericConditions />\n  </executionConditions>\n</CDataFileMgr__ContentChangeSetDef>");
    let loads: String = sets.iter().map(|(id, _)| format!("    <Item>\n      <loadPath>$(root)/changesets/ccs_{pack}_{id}.meta</loadPath>\n      <changesetIncludeFlags>kDefault</changesetIncludeFlags>\n    </Item>\n")).collect();
    let groups: String = groups.iter().map(|(name, ids)| {
        let ids: String = ids.iter().map(|id| format!("        <Item>{pack}_{id}</Item>\n")).collect();
        format!("    <Item>\n      <NameHash>{name}</NameHash>\n      <ContentChangeSets>\n{ids}      </ContentChangeSets>\n    </Item>\n")
    }).collect();
    let mut out = vec![
        ("content.xml".into(), format!("{HEAD}<CDataFileMgr__ContentDef>\n  <contentSets />\n  <includedSets />\n  <includedChangesets>\n{loads}  </includedChangesets>\n</CDataFileMgr__ContentDef>")),
        (
            "setup2.xml".into(),
            format!("{HEAD}<SSetupData>\n  <deviceName>{pack}</deviceName>\n  <datFile>content.xml</datFile>\n  <timeStamp />\n  <nameHash>{pack}</nameHash>\n  <contentChangeSets />\n  <contentChangeSetGroups>\n{groups}  </contentChangeSetGroups>\n  <startupScript />\n  <type>EXTRACONTENT_LEVEL_PACK</type>\n  <order value=\"1\" />\n  <minorOrder value=\"0\" />\n  <dependencyPackHash />\n  <requiredVersion />\n  <subPackCount value=\"0\" />\n  <platformDataUnderRoot value=\"false\" />\n</SSetupData>"),
        ),
    ];
    out.extend(sets.iter().map(|(id, items)| (format!("changesets/ccs_{pack}_{id}.meta"), set(id, items))));
    out
}

/// The files of the pack besides the archives and lists: what it holds and when the game reads it. `own`: the peds
/// with pieces of their own.
fn texts(own: &[String]) -> Vec<(String, String)> {
    // the pieces are mounted before the kits that name them, and the pieces' lists read before the peds
    let mut kits = String::new();
    if !own.is_empty() {
        kits += &item(&format!("{PACK}_models.rpf"), "RPF_FILE");
    }
    kits += &item(&format!("{PACK}_kits.rpf"), "RPF_FILE");
    let mut lists: String = own.iter().flat_map(|n| [format!("{n}_pieces"), format!("{n}_pictures")]).map(|f| item(&f, "METAPED_ASSETS")).collect();
    lists += &item("kitped_definitions", "KITPED_DEFINITIONS");
    lists += &item(&format!("{PACK}_peds"), "PED_METADATA_FILE");
    pack_texts(PACK, &[("kits", kits), ("lists", lists)], &[("INIT_LEVEL_WITH_MAP_UNLOADED_PRE", &["kits"]), ("INIT_LEVEL_WITH_MAP_UNLOADED", &["lists"])])
}

/// The patch that puts our pack in `appdata0.rpf/install.dat`, whose XML is `xml`: the archive's place, its mount and the
/// pack, and the three in the set the game reads when a session starts. If one of them fails there, the game undoes the
/// whole set, its own packs too. As a patch it goes together with other mods that have a pack.
fn installed(xml: &str) -> Result<String> {
    pack_installed(xml, PACK, "peds", "the game's install.dat already has a pack of peds made with vicerpf: uninstall that mod first, and make all your peds in one folder")
}

/// `installed` for the pack `pack`, one letter. `what` is in the names of its three items, and `taken` is the
/// error when they are there already.
pub(crate) fn pack_installed(xml: &str, pack: &str, what: &str, taken: &'static str) -> Result<String> {
    // with two letters the folder's path has 15 characters, and the game's own files never hold more than 14 in place
    ensure!(pack.len() == 1, "{pack}: a pack's name is one letter");
    let zero = "0".repeat(32);
    // a short text in 16 bytes: its length is in the last one
    let short = |s: &str| {
        let mut b = [0u8; 16];
        put(&mut b, 0, s.as_bytes());
        b[15] = 0x80 | s.len() as u8;
        hex(&b)
    };
    let base = ["35977D02", "E2075067", "78DDD8E1", "53D298EC", "36605E7A", "F7727CEA"];
    let bytes = |f: &str, v: &str| format!("        <_0x{f} hex=\"1\">{v}</_0x{f}>\n");
    let value = |f: &str, v: &str| format!("        <_0x{f}>{v}</_0x{f}>\n");
    let empty = |f: &str| format!("        <_0x{f} n=\"0\" />\n");
    let start = base.iter().map(|f| bytes(f, &zero)).collect::<String>() + &value("605091E8", "0");
    let root = format!("{pack}:/");
    let of = |part: &str| joaat(&format!("vicerpf_{what}_{part}"));
    let items = [
        ("gc", "6D94E06E", bytes("DC79CE51", &short(&format!("{pack}_GC:/"))) + &bytes("5B183DDC", &short(&format!("%ROOT%/pack/{pack}/"))) + &bytes("AC2A1CA7", &zero) + &value("B5B0B370", "true") + &value("AA3DCA34", "false")),
        ("data", "80AA47E6", bytes("DC79CE51", &short(&root)) + &bytes("5B183DDC", &short(&format!("{pack}_GC:/{pack}.rpf"))) + &value("3718F2BB", "1") + &value("7A0485CF", "false") + &value("AA3DCA34", "true")),
        (
            "pack",
            "82E51B81",
            value("C3A2F469", &format!("0x{:08X}", joaat(pack))) // the pack the row asks for, `nameHash` in its setup2.xml
                + &value("2E556633", "0x22AD50C6")
                + &empty("48FF35FE")
                + &empty("90D233BA")
                + &bytes("DDE5F5FB", &short(&root))
                + &["15A417F4", "3BF129F2", "D2A36019", "8FDACCDD", "F68D9423", "774E6AA4"].iter().map(|f| bytes(f, &zero)).collect::<String>()
                + &bytes("4B621302", "0700000000000000"),
        ),
    ];
    ensure!(!xml.contains(&format!("0x{:08X}", of("pack"))), taken);
    let made = "install.dat is of another make than the one this was written for";
    let map = xml.find("\n  <_0xB0A4DA95>\n").context(made)?;
    let end = map + xml[map..].find("\n  </_0xB0A4DA95>\n").context(made)?;
    let set = end + xml[end..].find("<Item key=\"0xAEE74B7D\">").context(made)?;
    let list = set + xml[set..].find("<_0xB0A4DA95 n=\"").context(made)? + "<_0xB0A4DA95 n=\"".len();
    let quote = list + xml[list..].find('"').context(made)?;
    let n: usize = xml[list..quote].parse().context(made)?;
    let close = quote + xml[quote..].find("        </_0xB0A4DA95>").context(made)?;
    let rows: Vec<&str> = xml[quote..close].split("<Item>").skip(1).filter_map(|r| r.split_once("</Item>")).map(|r| r.0).collect();
    ensure!(rows.len() == n, made);
    let last = rows.last().context(made)?;
    ensure!(rows.iter().filter(|r| *r == last).count() == 1, made);
    let mut patches: Vec<_> = items.iter().map(|(n, ty, v)| serde_json::json!({ "xpath": "/_0xD457AB07/_0xB0A4DA95", "add": format!("<Item new=\"1\" key=\"0x{:08X}\">\n      <value type=\"_0x{ty}\">\n{start}{v}      </value>\n    </Item>", of(n)) })).collect();
    let lines: String = items.iter().map(|(n, ..)| format!("<Item>0x{:08X}</Item>", of(n))).collect();
    patches.push(serde_json::json!({ "xpath": format!("/_0xD457AB07/_0xC897AF02/Item[@key='0xAEE74B7D']/value/_0xB0A4DA95/Item[text()='{last}']"), "replace": format!("<Item>{last}</Item>{lines}") }));
    Ok(format!("{}\n", serde_json::to_string_pretty(&serde_json::json!({ "patches": patches }))?))
}

pub fn check_name(name: &str) -> Result<()> {
    ensure!((1..=24).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'), "{name:?} is not a name for a ped: use 1 to 24 of a to z, 0 to 9 and _");
    Ok(())
}

/// An entry of an archive as a change that puts it in another one.
fn change(ctx: &Ctx, a: &Archive, e: &Entry) -> Result<write::Change> {
    Ok(write::Change { name: e.name, hash32: e.hash32, ty: e.ty, bytes: a.read(&ctx.exe, e)?, raw: e.ty == Some(0), virt: (e.virt != 0).then_some(e.virt) })
}

/// A file for an archive, under its name.
pub(crate) fn named(ctx: &Ctx, name: &str, bytes: Vec<u8>, virt: Option<u64>) -> write::Change {
    let (hash, ty, hash32) = write::naming(&ctx.exe, name);
    write::Change { name: hash, hash32, ty, bytes, raw: ty == Some(0), virt }
}

/// An archive with `files` and nothing else, made after the archive `a` of the game. A file of `like`'s type gets what
/// the archive's own columns say of that entry. `name` gives it its id: two mounted archives with one id may clash.
pub(crate) fn archive(ctx: &Ctx, a: &Archive, name: &str, files: Vec<write::Change>, like: Option<u64>) -> Result<Vec<u8>> {
    archive_with(ctx, a, name, files, Vec::new(), like)
}

/// `archive`, where a map's row also names the type files in `beside`, which go in another archive.
pub(crate) fn archive_with(ctx: &Ctx, a: &Archive, name: &str, mut files: Vec<write::Change>, beside: Vec<write::Change>, like: Option<u64>) -> Result<Vec<u8>> {
    modpack::cut_changes(ctx, a, &files)?;
    let delete = a.entries.iter().filter(|e| !files.iter().any(|c| (c.name, c.ty) == (e.name, e.ty))).map(|e| (e.name, e.ty)).collect();
    let mut edits = write::Edits { delete, ..Default::default() };
    if let Some(e) = like.and_then(|n| a.entries.iter().find(|e| e.name == n)) {
        edits.like = files.iter().filter(|c| c.ty == e.ty && c.name != e.name).map(|c| ((c.name, c.ty), (e.name, e.ty))).collect();
    }
    modpack::texture_lists(ctx, a, files.iter(), &mut edits, &|i| format!("{name}: entry {i}"))?;
    let own = files.len();
    files.extend(beside);
    let warnings = crate::maprows::map_rows(ctx, a, &files, &mut edits, &|i| format!("{name}: entry {i}"))?;
    ensure!(warnings.is_empty(), "{}", warnings.join(". "));
    files.truncate(own);
    let mut out = Vec::new();
    write::rebuild_edits(&ctx.exe, a, files, &edits, &mut out)?;
    put(&mut out, 0x10, &name64(name).to_le_bytes());
    Ok(out)
}

/// The files of the pack: those in it itself by name, and the entries of its two archives.
#[derive(Default)]
struct Pack {
    files: BTreeMap<String, Vec<u8>>,
    kits: Vec<write::Change>,
    models: Vec<write::Change>,
}

impl Pack {
    /// The pack at `path`, which has `peds`: their names, and whether each has pieces of its own.
    fn open(ctx: &Ctx, path: &Path, peds: &[(String, bool)]) -> Result<Pack> {
        let at = |f: &str| format!("{}/data/{f}", path.display());
        let ext = ctx.exe.platform.ext("mt");
        let mut pack = Pack::default();
        let own: Vec<&String> = peds.iter().filter(|p| p.1).map(|p| &p.0).collect();
        let names = ["kitped_definitions".to_string(), format!("{PACK}_peds")].into_iter().chain(own.iter().flat_map(|n| [format!("{n}_pieces"), format!("{n}_pictures")]));
        for n in names {
            let f = format!("{n}{ext}");
            let (a, e) = ctx.open_unmapped(&at(&f))?;
            pack.files.insert(f.clone(), a.read(&ctx.exe, &e.with_context(|| format!("{f} is not an entry"))?)?);
        }
        let all = |f: &str| -> Result<Vec<write::Change>> {
            let (a, _) = ctx.open_unmapped(&at(f))?;
            a.entries.iter().map(|e| change(ctx, &a, e)).collect()
        };
        pack.kits = all(&format!("{PACK}_kits.rpf"))?;
        if !own.is_empty() {
            pack.models = all(&format!("{PACK}_models.rpf"))?;
        }
        Ok(pack)
    }
}

/// The donor as the game has it.
struct Donor {
    record: Vec<u8>,
    rows: Vec<u8>,
    kits: write::Change,
    names: Kits,
    xml: String,
}

/// The entry `rest` of `top.rpf`: its contents.
fn stock(ctx: &Ctx, game: &Path, top: &str, rest: &str) -> Result<Vec<u8>> {
    let (a, e) = catalog::open_top(ctx, game, top, rest)?;
    a.read(&ctx.exe, &e.with_context(|| format!("{rest} is not an entry"))?)
}

/// What the new ped `record` wears: the outfits and kits of the game's ped `of`.
fn clothes(ctx: &Ctx, kits: &Archive, kitped: &[u8], of: &str, record: Vec<u8>) -> Result<Donor> {
    let rows = Outfits::of(kitped)?.rows(kitped, joaat(of))?.with_context(|| format!("{of} has no outfits, so it is not a ped that can be copied yet: use another one"))?.to_vec();
    let kit = kits.entries.iter().find(|e| e.name == name64(of)).with_context(|| format!("{of} has no kits of its own, so it is not a ped that can be copied yet: use another one"))?;
    let kits = change(ctx, kits, kit)?;
    let xml = pso::to_xml(&kits.bytes, kits.bytes.len() as u64, &Dict(&|_| None))?.context("the donor's kits are not PSO data")?;
    Ok(Donor { record, rows, names: Kits::of(&xml)?, kits, xml })
}

/// Whether a ped wears one piece for its whole body, the only clothes a new body can go in. None: it has no clothes.
fn one_piece(names: Option<&Kits>) -> bool {
    names.is_some_and(|n| n.pieces.len() == 1)
}

/// Refuses the clothes of `dress` for a new body when they name no bump or no mask picture to put a flat one in for.
fn has_pictures(names: &Kits, dress: &str) -> Result<()> {
    ensure!(!names.normals.is_empty() && !names.masks.is_empty(), "{dress}'s clothes name no bump or no mask picture, so a new body in them would be black: use another donor");
    Ok(())
}

/// The outfits `rows` of `dress` with the new keys of its kits.
fn own_rows(rows: &[u8], keys: &[(Vec<u8>, Vec<u8>)], dress: &str) -> Result<Vec<u8>> {
    ensure!(rows.chunks_exact(ROW).all(|r| keys.iter().any(|k| r[4..8] == k.0[..])), "an outfit of {dress} is made of a kit that is not in its kits: use another donor");
    Ok(swapped(rows, keys).0)
}

/// The files below `dir`, by their paths with `/`.
pub(crate) fn files_of(dir: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let (mut out, mut todo) = (BTreeMap::new(), vec![dir.to_path_buf()]);
    while let Some(d) = todo.pop() {
        for f in std::fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))? {
            let f = f?;
            let (p, kind) = (f.path(), f.file_type()?);
            // a link could lead back up
            ensure!(!kind.is_symlink(), "{} is a link: this folder has only the files vicerpf wrote", p.display());
            if kind.is_dir() {
                todo.push(p);
            } else {
                out.insert(p.strip_prefix(dir)?.to_string_lossy().replace('\\', "/"), std::fs::read(&p).with_context(|| format!("reading {}", p.display()))?);
            }
        }
    }
    Ok(out)
}

/// The peds a folder this command wrote says it has: name, donor, and whether it has pieces of its own. None for a
/// folder that is not there or empty; another folder is refused.
fn before(out: &Path, build: &str) -> Result<Option<Vec<Ped>>> {
    let Some((was, peds)) = made_in(out)? else { return Ok(None) };
    ensure!(was == build, "the peds in {} were made from game build {was}, this game is {build}: give -o a new folder and make them again", out.display());
    Ok(Some(peds))
}

/// `before`, for a folder made from any build of the game, which it names.
fn made_in(out: &Path) -> Result<Option<(String, Vec<Ped>)>> {
    if !out.exists() || out.is_dir() && std::fs::read_dir(out)?.next().is_none() {
        return Ok(None);
    }
    let not = || format!("{} is there and not a folder that `ped copy` wrote: give -o a new folder", out.display());
    let text = std::fs::read(out.join(MANIFEST)).with_context(not)?;
    let m: serde_json::Value = serde_json::from_slice(&text).with_context(not)?;
    let peds = m["peds"].as_array().with_context(not)?;
    let was = m["build"].as_str().unwrap_or("another build");
    let peds = peds.iter().map(|p| Some((p["name"].as_str()?.to_string(), p["from"].as_str()?.to_string(), p["own"].as_bool()?))).collect::<Option<Vec<_>>>().with_context(not)?;
    Ok(Some((was.to_string(), peds)))
}

/// The version, the author and the description of the mod with the peds `names`. What someone wrote in `old`, the folder's
/// manifest, stays: only a description that this command made is made again.
fn about(old: Option<&Vec<u8>>, names: &[&str]) -> [String; 3] {
    let adds = |names: &[&str]| format!("Adds {} under {} own name{}", names.join(", "), if names.len() == 1 { "its" } else { "their" }, if names.len() == 1 { "" } else { "s" });
    let old: serde_json::Value = old.and_then(|o| serde_json::from_slice(o).ok()).unwrap_or_default();
    let was: Vec<&str> = old["peds"].as_array().into_iter().flatten().filter_map(|p| p["name"].as_str()).collect();
    let said = |key: &str| old[key].as_str().filter(|s| !s.trim().is_empty()).map(String::from);
    let description = said("description").filter(|d| *d != adds(&was)).unwrap_or_else(|| adds(names));
    [said("version").unwrap_or_else(|| "1.0.0".into()), said("author").unwrap_or_default(), description]
}

/// The folder `out` as it was, when a command was stopped between the two renames of `write_folder`.
fn left_beside(out: &Path) -> Option<PathBuf> {
    let start = format!("{}.old-", out.file_name()?.to_string_lossy());
    let parent = out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let theirs = |n: &str| n.strip_prefix(&start).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    std::fs::read_dir(parent).ok()?.flatten().find(|e| theirs(&e.file_name().to_string_lossy())).map(|e| e.path())
}

/// Stops when `out` is gone and the folder it was is still beside it, so it is not made anew without what it had.
fn none_left(out: &Path) -> Result<()> {
    if let (false, Some(was)) = (out.exists(), left_beside(out)) {
        bail!("a command was stopped while it wrote {}, and {} is that folder as it was before: rename it back, or move it away if you don't need it", out.display(), was.display());
    }
    Ok(())
}

/// Writes `files` as the folder `out`: beside it first, so a folder that is there stays as it was until all is written.
pub(crate) fn write_folder(out: &Path, files: &BTreeMap<String, Vec<u8>>, check: impl Fn(&Path) -> Result<()>) -> Result<()> {
    let beside = |what: &str| -> Result<PathBuf> {
        let name = out.file_name().with_context(|| format!("{} is not a folder to write", out.display()))?.to_string_lossy();
        Ok(out.with_file_name(format!("{name}.{what}-{}", std::process::id())))
    };
    none_left(out)?;
    let (tmp, old) = (beside("partial")?, beside("old")?);
    let write = || -> Result<()> {
        for (f, b) in files {
            let p = tmp.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).with_context(|| format!("creating {}", p.display()))?;
            std::fs::write(&p, b).with_context(|| format!("writing {}", p.display()))?;
        }
        check(&tmp)?;
        let there = out.exists();
        if there {
            crate::mods::patiently(|| std::fs::rename(out, &old)).with_context(|| format!("replacing {}", out.display()))?;
        }
        if let Err(e) = crate::mods::patiently(|| std::fs::rename(&tmp, out)) {
            if there {
                std::fs::rename(&old, out).with_context(|| format!("the folder as it was is now {}", old.display()))?;
            }
            return Err(e).with_context(|| format!("writing {}", out.display()));
        }
        Ok(())
    };
    let done = write();
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    } else if old.exists() {
        let _ = std::fs::remove_dir_all(&old);
    }
    done
}

/// A ped of a folder: its name, its donor, and whether it has pieces of its own.
type Ped = (String, String, bool);

/// What a folder of peds is written from.
struct Folder<'a> {
    /// The files that are not in the pack, by path.
    files: BTreeMap<String, Vec<u8>>,
    pack: Pack,
    peds: Vec<Ped>,
    /// The archive of the game's kits, and the ped in it that the pack's own go by.
    kits: &'a Archive,
    dress: String,
    /// The archive of pieces that the pack's own goes by, and the piece in it.
    like: Option<(Archive, u64)>,
}

impl Folder<'_> {
    /// Writes the pack and the package as the folder `out`. The mod gets the name `shown`.
    fn write(self, ctx: &Ctx, game: &Path, out: &Path, shown: &str) -> Result<()> {
        let (mut files, pack, peds) = (self.files, self.pack, self.peds);
        let mut inside: Vec<write::Change> = pack.files.iter().map(|(n, b)| named(ctx, &format!("data/{n}"), b.clone(), None)).collect();
        let ours: Vec<String> = peds.iter().filter(|p| p.2).map(|p| p.0.clone()).collect();
        inside.extend(texts(&ours).into_iter().map(|(n, t)| named(ctx, &n, t.into_bytes(), None)));
        let sum = (pack.kits.len(), pack.models.len());
        inside.push(named(ctx, &format!("data/{PACK}_kits.rpf"), archive(ctx, self.kits, &format!("{PACK}_kits"), pack.kits, Some(name64(&self.dress)))?, None));
        if !pack.models.is_empty() {
            // a plain copy added to peds with pieces: any archive of pieces does as a pattern
            let (a, piece) = match self.like {
                Some(l) => l,
                None => (catalog::open_top(ctx, game, "packs", "packs/base/models/metapeds_cutscene_m_r.rpf")?.0, 0),
            };
            let piece = if piece != 0 { piece } else { a.entries.iter().find(|e| e.ty == pack.models[0].ty).context("no piece to go by")?.name };
            inside.push(named(ctx, &format!("data/{PACK}_models.rpf"), archive(ctx, &a, &format!("{PACK}_models"), pack.models, Some(piece))?, None));
        }
        let (pattern, _) = ctx.open(&format!("{}/pack/core_licenses/core_licenses_data.rpf", game.display()))?;
        files.insert(PACK_FILE.into(), archive(ctx, &pattern, PACK, inside, None)?);

        // the package
        if !files.contains_key(INSTALL) {
            let (a, e) = ctx.open(&format!("{}/appdata0.rpf/install.dat", game.display()))?;
            let xml = crate::convert::psin_xml(&a.read(&ctx.exe, &e.context("install.dat is not an entry")?)?, &Dict(&|_| None))?;
            files.insert(INSTALL.into(), installed(&xml)?.into_bytes());
        }
        let mut in_package: Vec<&str> = files.keys().filter(|f| *f != MANIFEST).filter_map(|f| f.strip_prefix("package/")).collect();
        in_package.sort_unstable();
        let [version, author, description] = about(files.get(MANIFEST), &peds.iter().map(|p| p.0.as_str()).collect::<Vec<_>>());
        let manifest = serde_json::json!({
            "name": shown,
            "version": version,
            "author": author,
            "description": description,
            "build": crate::mods::game_build(game)?,
            "files": in_package,
            "peds": peds.iter().map(|p| serde_json::json!({ "name": p.0, "from": p.1, "own": p.2 })).collect::<Vec<_>>(),
            // which pack in the mods folder is this mod's
            "pack": sha256(&files[PACK_FILE]),
        });
        files.insert(MANIFEST.into(), format!("{}\n", serde_json::to_string_pretty(&manifest)?).into_bytes());
        let every: Vec<(String, bool)> = peds.iter().map(|p| (p.0.clone(), p.2)).collect();
        write_folder(out, &files, |tmp| {
            let back = Pack::open(ctx, &tmp.join(PACK_FILE), &every).context("reading back the pack")?;
            ensure!((back.kits.len(), back.models.len()) == sum && back.files == pack.files, "the pack does not read back as it was written");
            Ok(())
        })
    }
}

/// Copies a ped of the game under a new name into the folder `c.out`, or adds it to the peds that are in there.
pub fn copy(ctx: &Ctx, c: &Copy) -> Result<()> {
    let (name, donor) = (c.name, c.donor.to_ascii_lowercase());
    check_name(name)?;
    crate::mcp::out_allowed(c.game, c.out)?;
    ensure!(c.body.is_none() || c.picture.is_some(), "--body needs --picture: the donor's picture is painted for its own body");
    let build = crate::mods::game_build(c.game)?;
    none_left(c.out)?;
    let there = before(c.out, &build)?;
    named_after(c.out)?;
    let mut peds = there.clone().unwrap_or_default();
    ensure!(!peds.iter().any(|p| p.0 == name), "{} already has a ped {name}", c.out.display());
    let own = c.picture.is_some();
    if let Some(png) = &c.picture {
        let i = crate::texture::read_png(png).context("the picture")?;
        ensure!((i.width, i.height) == (1024, 1024), "the picture is {}x{}: a ped's picture has to be 1024x1024", i.width, i.height);
        ensure!(matches!(i.kind, crate::texture::Px::Rgba8) && i.px.chunks_exact(4).all(|p| p[3] == 255), "the picture has to be 8-bit and opaque");
    }

    // the donor
    let mt = ctx.exe.platform.ext("mt");
    let metapeds = ped_list(ctx, c.game)?;
    ensure!(record(&metapeds, name)?.is_none(), "the game already has a ped {name}");
    let found = donor_in(&metapeds, &donor)?.to_vec();
    let kitped = stock(ctx, c.game, "packs", &format!("packs/base/data/kitped_definitions{mt}")).context("the table of outfits")?;
    let (kits, _) = catalog::open_top(ctx, c.game, "packs", "packs/base/data/character_kits_streamed.rpf")?;
    let mut d = clothes(ctx, &kits, &kitped, &donor, found.clone());
    let mut dress = donor.clone();
    if matches!(c.body, Some(Body::Made(_))) && !one_piece(d.as_ref().ok().map(|d| &d.names)) {
        // the bones, the walk and the voice are in the record, the clothes are not: a ped of any build can wear these
        dress = ONE_PIECE.into();
        d = clothes(ctx, &kits, &kitped, &dress, found);
    }
    let d = d?;

    // what is there already
    let mut files = if there.is_some() { files_of(c.out)? } else { BTreeMap::new() };
    let mut pack = match &there {
        Some(p) => Pack::open(ctx, &c.out.join(PACK_FILE), &p.iter().map(|p| (p.0.clone(), p.2)).collect::<Vec<_>>()).with_context(|| format!("the pack in {}", c.out.display()))?,
        None => Pack::default(),
    };

    // the ped
    let list = format!("{PACK}_peds{mt}");
    let r = renamed(&d.record, &donor, name)?;
    let peds_list = match pack.files.get(&list) {
        Some(l) => listed(l, &r, false)?,
        None => listed(&metapeds, &r, true)?,
    };
    pack.files.insert(list, peds_list);
    let mut kit = write::Change { name: name64(name), hash32: Some(joaat(name)), ..d.kits };
    let mut rows = d.rows;
    let mut like = None;
    if own {
        let names = Names::of(name);
        let paint = name64(&names.picture);
        let [piece] = d.names.pieces[..] else { bail!("{dress} wears {} pieces: a body or picture of your own needs a donor with one piece for the whole body, like {ONE_PIECE}", d.names.pieces.len()) };
        if c.body.is_some() {
            has_pictures(&d.names, &dress)?;
        }
        let bumps = c.bumps.as_ref().map(|_| name64(&names.bumps));
        let mask = c.shine.as_ref().map(|_| name64(&names.mask));
        let look = c.body.map(|_| [bumps.unwrap_or(FLAT_NORMAL), mask.unwrap_or(FLAT_MASK)]);
        let (new, keys) = own_kits(&kit.bytes, &d.names, name, &names, look)?;
        ensure!(kits_xml(&d.xml, &kit.bytes, &new, &d.names, name, &names, look)?, "the kits of {dress} did not come out as they should: use another donor");
        kit.bytes = new;
        rows = own_rows(&rows, &keys, &dress)?;

        // the piece, from the game or from --body, at each level of detail
        let path = catalog::metaped_paths(ctx, c.game, &[piece])?.pop().context("the donor's piece")?;
        let (folder, file) = path.rsplit_once('/').context("the donor's piece")?;
        let (base, dd) = file.rsplit_once('.').context("the donor's piece")?;
        ensure!(name64(base) == piece, "the name of {dress}'s piece {base} is not known: use another donor");
        let (models, _) = ctx.open(folder)?;
        let mut from = 0;
        let theirs = |l: &str| {
            let e = models.entries.iter().find(|e| e.name == name64(&format!("{base}{l}"))).with_context(|| format!("{base}{l}.{dd} is not in the game"))?;
            change(ctx, &models, e)
        };
        let sized = |e: write::Change| -> Result<Vec<u8>> { Ok(crate::carwrite::to_sized(&e.bytes, e.virt.context("a file of the donor does not say how long its parts are")? as usize)) };
        let made = match c.body {
            Some(Body::Made(make)) => {
                let (bones, _) = catalog::open_top(ctx, c.game, "packs", SKELETONS)?;
                let key = r64(&d.record, 0x10)?;
                let e = bones.entries.iter().find(|e| e.name == key).with_context(|| format!("the skeleton of {donor} is not in {SKELETONS}: use another donor"))?;
                let pieces = LEVELS.iter().map(|l| sized(theirs(l)?)).collect::<Result<Vec<_>>>()?;
                let made = make(&sized(change(ctx, &bones, e)?)?, &pieces)?;
                ensure!(made.len() == LEVELS.len(), "{} pieces were made, not one for each level of detail", made.len());
                made
            }
            _ => Vec::new(),
        };
        for (i, l) in LEVELS.iter().enumerate() {
            let f = format!("{base}{l}.{dd}");
            let (virt, bytes) = match c.body {
                Some(Body::Folder(b)) => modpack::resource_file(std::fs::read(b.join(&f)).with_context(|| format!("{} has no {f}: --body is the folder of the three pieces made with {dress}", b.display()))?),
                Some(Body::Made(_)) => modpack::resource_file(made[i].clone()),
                None => {
                    let e = theirs(l)?;
                    (e.virt, e.bytes)
                }
            };
            ensure!(virt.is_some(), "{f} does not say how long its parts are: write it with a vicerpf command that makes pieces, or with `cat --loose`");
            let (bytes, p) = own_piece(&bytes, base, &names.piece, &d.names.colours, paint).with_context(|| f.clone())?;
            from = p;
            pack.models.push(named(ctx, &format!("{}{l}.{dd}", names.piece), bytes, virt));
        }

        // its rows in the lists of assets: those of the donor, in files made after the donor's own
        let group = folder.rsplit_once("/metapeds_").and_then(|g| g.1.strip_suffix(".rpf")).context("the donor's piece")?;
        let models_dir = "packs/base/models";
        let level = |i: usize, n: &str| name64(&format!("{n}{}", LEVELS[i])).to_le_bytes().to_vec();
        let pieces = one_asset(&stock(ctx, c.game, "packs", &format!("{models_dir}/metapeds_{group}{mt}"))?, 0, piece, name64(&names.piece), |row| {
            let (new, times) = swapped(row, &(0..3).map(|i| (level(i, base), level(i, &names.piece))).collect::<Vec<_>>());
            ensure!(times == [2, 1, 1], "the row of {base} in the list of pieces is of another make");
            put(row, 0, &new);
            Ok(())
        })?;
        pack.files.insert(format!("{name}_pieces{mt}"), pieces.with_context(|| format!("{base} is not in the list of pieces"))?);
        let i = crate::texture::read_png(c.picture.as_ref().unwrap())?;
        let mean = |k: usize| (i.px.chunks_exact(4).map(|p| p[k] as u64).sum::<u64>() / (i.px.len() as u64 / 4)) as u8;
        let average = [mean(0), mean(1), mean(2), 255];
        let mut pictures = None;
        for g in [group, "head"].into_iter().chain(catalog::METAPEDS.iter().copied().filter(|g| *g != group)) {
            let Ok(l) = stock(ctx, c.game, "packs", &format!("{models_dir}/metaped_textures_{g}{mt}")) else { continue };
            pictures = one_asset(&l, 1, from, paint, |row| {
                let (new, times) = swapped(row, &[(from.to_le_bytes().to_vec(), paint.to_le_bytes().to_vec())]);
                ensure!(times == [2], "the row of the donor's picture is of another make");
                put(row, 0, &new);
                put(row, 0x58, &average);
                Ok(())
            })?;
            if let Some(p) = &mut pictures {
                bumps.map_or(Ok(()), |b| with_bumps(p, &l, b))?;
                mask.map_or(Ok(()), |m| with_mask(p, &l, m, name64(&names.shine)))?;
                break;
            }
        }
        pack.files.insert(format!("{name}_pictures{mt}"), pictures.context("the donor's picture is in no list of pictures")?);
        files.insert(format!("{STORE}/{}.png", names.picture), c.picture.clone().unwrap());
        for (picture, name) in [(&c.bumps, &names.bumps), (&c.shine, &names.shine)] {
            if let Some(b) = picture {
                files.insert(format!("{STORE}/{name}.dds"), b.clone());
            }
        }
        like = Some((models, piece));
    }
    let table = format!("kitped_definitions{mt}");
    let outfits = dressed(pack.files.get(&table).unwrap_or(&kitped), joaat(name), &rows)?;
    pack.files.insert(table, outfits);
    pack.kits.push(kit);
    peds.push((name.to_string(), donor.clone(), own));

    let others = peds.len() - 1;
    let shown = c.out.file_name().map_or(name.into(), |n| n.to_string_lossy().to_string());
    Folder { files, pack, peds, kits: &kits, dress, like }.write(ctx, c.game, c.out, &shown)?;
    if crate::quiet() {
    } else if ctx.json {
        crate::emit(&mut std::io::stdout(), serde_json::json!({ "written": crate::shown(c.out), "name": name, "from": donor, "name64": format!("{:016x}", name64(name)), "joaat": format!("0x{:08X}", joaat(name)), "peds": others + 1, "notes": *c.notes.borrow() }))?;
    } else {
        println!("{name} (0x{:08X}, 0x{:016X}), a copy of {donor}, is in {}{}", joaat(name), name64(name), c.out.display(), match others {
            0 => String::new(),
            1 => " with 1 other ped".into(),
            n => format!(" with {n} other peds"),
        });
        c.notes.borrow().iter().for_each(|n| println!("  {n}"));
    }
    Ok(())
}

/// The game's own list of peds.
fn ped_list(ctx: &Ctx, game: &Path) -> Result<Vec<u8>> {
    stock(ctx, game, "packs", &format!("packs/base/data/metapeds{}", ctx.exe.platform.ext("mt"))).context("the ped list")
}

fn donor_in<'a>(metapeds: &'a [u8], donor: &str) -> Result<&'a [u8]> {
    record(metapeds, donor)?.with_context(|| format!("the game has no ped {donor}"))
}

/// Whether the game has a ped `donor` to make others from.
pub fn has_donor(ctx: &Ctx, game: &Path, donor: &str) -> Result<()> {
    donor_in(&ped_list(ctx, game)?, &donor.to_ascii_lowercase()).map(|_| ())
}

/// Whether `out` can take a ped: it is new, or has peds made for this version of the game.
pub fn ready(game: &Path, out: &Path) -> Result<BTreeSet<String>> {
    crate::mcp::out_allowed(game, out)?;
    named_after(out)?;
    let peds = before(out, &crate::mods::game_build(game)?)?;
    Ok(peds.unwrap_or_default().into_iter().map(|p| p.0).collect())
}

/// The mod has the name of its folder, so that has to be one a mod can have.
fn named_after(out: &Path) -> Result<()> {
    out.file_name().map_or(Ok(()), |n| crate::mods::check_name(&n.to_string_lossy())).context("the mod gets the name of the -o folder: give -o another one")
}

/// Whether the pack of the mod `name` with `peds` may go in a mods folder: `there` is what that has of mods with peds, and
/// `other` the pack in its place that is not the new one, with its hash. The game reads one list of outfits, so it takes one
/// such mod. The ped `leaves` may be gone, and no other.
fn may_go_in(name: &str, peds: &[&str], there: &[WithPeds], other: Option<(&Path, String)>, leaves: Option<&str>) -> Result<()> {
    for WithPeds { name: n, peds: old, .. } in there {
        ensure!(n.eq_ignore_ascii_case(name), "the mod {n} in your mods folder adds peds too, and the game takes only one mod that does: make these peds in the folder {n} was made in (-o), or take {n} out with `vicerpf mod uninstall` and delete pack\\q from the mods folder");
        let gone: Vec<&str> = old.iter().map(String::as_str).filter(|o| !peds.contains(o) && leaves != Some(*o)).collect();
        ensure!(gone.is_empty(), "the mod {n} in your mods folder has peds that would be gone: {}. Make these peds in the folder it was made in (-o)", gone.join(", "));
    }
    if let Some((p, hash)) = other {
        let Some(old) = there.first() else {
            bail!("{} is there and is not from an installed mod: move it away if you don't need its peds", p.display());
        };
        ensure!(old.pack.as_ref() == Some(&hash), "{} is not the pack that came with the mod {}: move it away if you don't need its peds", p.display(), old.name);
    }
    Ok(())
}

/// Puts `pack` in the place `to` and runs `install`. When that fails, the place is as it was.
pub(crate) fn with_pack(pack: &Path, to: &Path, install: impl FnOnce() -> Result<()>) -> Result<()> {
    // each run has names of its own for the two; the next `mod` command removes a new one that was left (`State::tidy`)
    let new = to.with_extension(format!("rpf.{}-0.partial", std::process::id()));
    let old = (0..).map(|n| to.with_extension(format!("rpf.before-{}-{n}", std::process::id()))).find(|p| !p.exists()).unwrap();
    let closed = |p: &Path| format!("writing {}: close the game first", p.display());
    let dir = to.parent().with_context(|| format!("{} is not a file to write", to.display()))?;
    let made: Vec<_> = dir.ancestors().take_while(|d| !d.exists()).collect();
    let there = to.exists();
    let mut aside = false;
    let mut put = || -> Result<()> {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        crate::mods::new_file(&new).map(drop).and_then(|()| std::fs::copy(pack, &new)).with_context(|| format!("writing {}", new.display()))?;
        if there {
            crate::mods::patiently(|| std::fs::rename(to, &old)).with_context(|| closed(to))?;
            aside = true;
        }
        crate::mods::patiently(|| std::fs::rename(&new, to)).with_context(|| closed(to))
    };
    let done = put().and_then(|()| install());
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
        if aside {
            crate::mods::patiently(|| std::fs::rename(&old, to)).with_context(|| format!("the pack as it was is now {}", old.display()))?;
        } else if !there {
            let _ = std::fs::remove_file(to);
        }
        // only empty folders go, the deepest first
        for d in made {
            let _ = std::fs::remove_dir(d);
        }
    } else if aside {
        let _ = std::fs::remove_file(&old);
    }
    done
}

/// Puts the peds in `out` in the mods folder `root`: their pack, and their package with `mod install`.
pub fn put_in(ctx: &Ctx, game: &Path, out: &Path, root: &Path) -> Result<()> {
    put_in_without(ctx, game, out, root, None)
}

/// `put_in`, where the ped `leaves` of the installed mod may be gone.
fn put_in_without(ctx: &Ctx, game: &Path, out: &Path, root: &Path, leaves: Option<&str>) -> Result<()> {
    crate::mods::not_ps5(game)?;
    let peds = before(out, &crate::mods::game_build(game)?)?.with_context(|| format!("there are no peds in {}", out.display()))?;
    let m: serde_json::Value = serde_json::from_slice(&std::fs::read(out.join(MANIFEST))?)?;
    let name = m["name"].as_str().with_context(|| format!("{MANIFEST} has no name"))?;
    let (pack, to) = (out.join(PACK_FILE), in_mods(root));
    let hash = |p: &Path| anyhow::Ok(sha256(&std::fs::read(p).with_context(|| format!("reading {}", p.display()))?));
    let (there, new) = (to.exists().then(|| hash(&to)).transpose()?, hash(&pack)?);
    let other = there.filter(|h| *h != new).map(|h| (&to as &Path, h));
    may_go_in(name, &peds.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), &with_peds(root)?, other, leaves)?;
    crate::mods::install_from(ctx, game, root, &out.join("package"), false).map(drop)
}

/// The place of the pack in the mods folder `root`.
fn in_mods(root: &Path) -> PathBuf {
    root.join(PACK_FILE.trim_start_matches("own/"))
}

/// Takes the ped `gone` out of `pack`, which is then as if it had been made with `peds` alone, the others in their order.
/// `metapeds` and `kitped` are the game's own list of peds and table of outfits, and `mt` is how such files end.
fn without(pack: &mut Pack, gone: &Ped, peds: &[Ped], metapeds: &[u8], kitped: &[u8], mt: &str) -> Result<()> {
    let name = &gone.0;
    let missing = |n: &str| format!("the ped {n} is not all in the pack");
    let less = |list: &mut Vec<write::Change>, names: &[u64]| {
        let was = list.len();
        list.retain(|c| !names.contains(&c.name));
        was - list.len() == names.len()
    };
    ensure!(less(&mut pack.kits, &[name64(name)]), missing(name));
    if gone.2 {
        let piece = Names::of(name).piece;
        ensure!(less(&mut pack.models, &LEVELS.map(|l| name64(&format!("{piece}{l}")))), missing(name));
        for f in ["pieces", "pictures"] {
            pack.files.remove(&format!("{name}_{f}{mt}")).with_context(|| missing(name))?;
        }
    }
    let (list, table) = (format!("{PACK}_peds{mt}"), format!("kitped_definitions{mt}"));
    let (old, rows) = (&pack.files[&list], &pack.files[&table]);
    let places = Outfits::of(rows)?;
    let (mut new, mut dress): (Option<Vec<u8>>, _) = (None, kitped.to_vec());
    for (n, ..) in peds {
        let r = record(old, n)?.with_context(|| missing(n))?;
        new = Some(new.as_deref().map_or_else(|| listed(metapeds, r, true), |l| listed(l, r, false))?);
        dress = dressed(&dress, joaat(n), places.rows(rows, joaat(n))?.with_context(|| missing(n))?)?;
    }
    let new = new.context("no ped stays")?;
    pack.files.insert(list, new);
    pack.files.insert(table, dress);
    Ok(())
}

/// Takes `what`, a file or a folder, out of its place while `then` runs. When that fails it is back, otherwise it is gone.
pub(crate) fn away(what: &Path, then: impl FnOnce() -> Result<()>) -> Result<()> {
    let name = what.file_name().with_context(|| format!("{} has no name", what.display()))?.to_string_lossy();
    let old = what.with_file_name(format!("{name}.old-{}", std::process::id()));
    crate::mods::patiently(|| std::fs::rename(what, &old)).with_context(|| format!("moving {}: close the game first", what.display()))?;
    let done = then();
    if done.is_err() {
        crate::mods::patiently(|| std::fs::rename(&old, what)).with_context(|| format!("{} as it was is now {}", what.display(), old.display()))?;
    } else if old.is_dir() {
        let _ = std::fs::remove_dir_all(&old);
    } else {
        let _ = std::fs::remove_file(&old);
    }
    done
}

/// Puts the folder `new` in the place of the folder `out` and runs `then`. When that fails, both are where they were.
pub(crate) fn in_place_of(new: &Path, out: &Path, then: impl FnOnce() -> Result<()>) -> Result<()> {
    away(out, || {
        crate::mods::patiently(|| std::fs::rename(new, out)).with_context(|| format!("writing {}", out.display()))?;
        then().or_else(|e| {
            crate::mods::patiently(|| std::fs::rename(out, new)).with_context(|| format!("moving {} back", out.display()))?;
            Err(e)
        })
    })
}

/// Takes the ped `name` out of the folder `out`, and out of the mods folder `root` when the mod of that folder is in there.
/// The others stay in both. When it fails, both are as they were. With its last ped, the folder and the mod go too.
pub fn take_out(ctx: &Ctx, game: &Path, out: &Path, root: &Path, name: &str) -> Result<()> {
    crate::mcp::out_allowed(game, out)?;
    none_left(out)?;
    let (_, mut peds) = made_in(out)?.with_context(|| format!("there are no peds in {}", out.display()))?;
    let i = peds.iter().position(|p| p.0 == name).with_context(|| format!("there is no ped {name} in {}", out.display()))?;
    let gone = peds.remove(i);
    let mut files = files_of(out)?;
    let m: serde_json::Value = serde_json::from_slice(&files[MANIFEST])?;
    let shown = m["name"].as_str().with_context(|| format!("{MANIFEST} has no name"))?;
    let installed = with_peds(root)?.into_iter().find(|w| w.name.eq_ignore_ascii_case(shown));
    if let Some(w) = &installed {
        let other: Vec<&str> = w.peds.iter().map(String::as_str).filter(|o| *o != name && !peds.iter().any(|p| p.0 == *o)).collect();
        ensure!(other.is_empty(), "the mod {} in your mods folder has peds that would be gone: {}. Use the folder it was made in", w.name, other.join(", "));
    }
    if peds.is_empty() {
        return match installed {
            Some(w) => away(out, || take_out_mod(ctx, game, root, &w)),
            None => away(out, || Ok(())),
        };
    }

    // the folder without the ped, beside the one that is there
    before(out, &crate::mods::game_build(game)?)?;
    let mt = ctx.exe.platform.ext("mt");
    let mut every = peds.clone();
    every.push(gone.clone());
    let mut pack = Pack::open(ctx, &out.join(PACK_FILE), &every.iter().map(|p| (p.0.clone(), p.2)).collect::<Vec<_>>()).with_context(|| format!("the pack in {}", out.display()))?;
    let kitped = stock(ctx, game, "packs", &format!("packs/base/data/kitped_definitions{mt}")).context("the table of outfits")?;
    without(&mut pack, &gone, &peds, &ped_list(ctx, game)?, &kitped, &mt)?;
    let names = Names::of(name);
    for f in [format!("{}.png", names.picture), format!("{}.dds", names.bumps), format!("{}.dds", names.shine)] {
        files.remove(&format!("{STORE}/{f}"));
    }
    let (kits, _) = catalog::open_top(ctx, game, "packs", "packs/base/data/character_kits_streamed.rpf")?;
    let has = |n: &str| kits.entries.iter().any(|e| e.name == name64(n));
    let dress = peds.iter().rev().map(|p| p.1.as_str()).find(|d| has(d)).unwrap_or(ONE_PIECE).to_string();
    let new = out.with_file_name(format!("{}.without-{}", out.file_name().context("the folder has no name")?.to_string_lossy(), std::process::id()));
    let done = Folder { files, pack, peds, kits: &kits, dress, like: None }.write(ctx, game, &new, shown).and_then(|()| {
        in_place_of(&new, out, || match installed {
            Some(_) => put_in_without(ctx, game, out, root, Some(name)),
            None => Ok(()),
        })
    });
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&new);
    }
    done
}

/// Takes the mod `w`, which has peds, out of the mods folder `root` with its pack. When that fails, both stay.
fn take_out_mod(ctx: &Ctx, game: &Path, root: &Path, w: &WithPeds) -> Result<()> {
    crate::mods::uninstall(ctx, game, root, &w.name).map(drop)
}

/// Removes the folders that held `pack` when they are empty, the deepest first.
fn no_empty_folders(pack: &Path) {
    for d in pack.ancestors().skip(1).take(2) {
        let _ = std::fs::remove_dir(d);
    }
}

/// `mods::off::turn_off`, and the pack that came with the mod is kept with it until the mod is on again. It stays in its
/// place too while another installed mod has the same one.
pub(crate) fn turn_off(ctx: &Ctx, game: &Path, root: &Path, name: &str) -> Result<Vec<String>> {
    let pack = came_with(root, name)?;
    let mut notes = crate::mods::off::turn_off(ctx, game, root, name, pack.as_ref().map(|(p, at)| (p.as_path(), *at)))?;
    // last: without its mod the game does not look for it, and the mod without its pack would not work
    // (when that can't be read, the pack stays)
    if let Some((p, _)) = pack.filter(|_| shared(root, name).is_ok_and(|s| !s)) {
        if crate::mods::patiently(|| std::fs::remove_file(&p)).is_err() {
            notes.push(format!("{} was only for {name} and is still there: close the program that has it open, then delete it", p.display()));
        }
        no_empty_folders(&p);
    }
    Ok(notes)
}

/// `mods::off::turn_on`, and the pack that came with the mod goes back in its place. When it fails, both stay off.
pub(crate) fn turn_on(ctx: &Ctx, game: &Path, root: &Path, name: &str) -> Result<Vec<String>> {
    let on = || crate::mods::off::turn_on(ctx, game, root, name);
    let Some((pack, at)) = crate::mods::off::pack_of(root, name)? else { return on() };
    ensure!(PLACES.contains(&at.as_str()), "{name} stays off: its pack has no place at {at}. Install the mod again");
    let to = root.join(at);
    if to.exists() && hash_of(&to)? != hash_of(&pack)? {
        let whose = crate::mods::manifests(root)?.iter().filter_map(|m| m["name"].as_str()).find(|n| came_with(root, n).is_ok_and(|p| p.is_some_and(|p| p.0 == to))).map(str::to_string);
        match whose {
            Some(o) => bail!("{name} stays off: {o} has its pack in the same place, so only one of them can be on. Turn {o} off first"),
            None => bail!("{name} stays off: {} is there and is not from an installed mod. Move it away first", to.display()),
        }
    }
    let mut notes = Vec::new();
    with_pack(&pack, &to, || on().map(|n| notes = n))?;
    Ok(notes)
}

/// Puts the peds in `out` in the mods folder `root`, or says how they get in the game.
pub fn finish(ctx: &Ctx, game: &Path, out: &Path, root: Option<&Path>) -> Result<()> {
    match root {
        Some(root) => put_in(ctx, game, out, root).with_context(|| format!("the peds are in {}, but not in your mods folder", out.display())),
        None => {
            steps(ctx, game, out);
            Ok(())
        }
    }
}

/// Says how the peds in `out` get in the game.
fn steps(ctx: &Ctx, game: &Path, out: &Path) {
    if crate::quiet() || ctx.json || crate::mods::is_ps5(game) {
        return;
    }
    println!("Put it in your mods folder with the game closed: vicerpf ped install \"{}\" \"{}\"", game.display(), out.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PSIN file of these blocks, with a checksum at its end.
    fn psin(blocks: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut d = b"PSIN\0\0\0\0".to_vec();
        for (ty, b) in blocks {
            d.extend(ty.to_le_bytes());
            d.extend((b.len() as u32).to_le_bytes());
            d.extend([0xAA; 8]);
        }
        for (_, b) in blocks {
            d.resize(d.len().next_multiple_of(16), 0);
            d.extend(b);
        }
        let end = d.len() as u32;
        put(&mut d, 4, &end.to_be_bytes());
        d.extend(b"PSCHabcdefghijkl");
        d.extend(b"CHKS\0\0\0\x14\0\0\0\0\0\0\0\0\x79\x70\0\0");
        pso::checksum(&mut d);
        d
    }

    fn sealed(d: &[u8]) -> bool {
        let mut s = d.to_vec();
        pso::checksum(&mut s);
        s == d
    }

    fn peds(names: &[&str]) -> Vec<u8> {
        let n = (names.len() as u16).to_le_bytes();
        let root = [&2u64.to_le_bytes()[..], &n, &n, &[0; 4]].concat();
        let list = names.iter().flat_map(|n| [&name64(n).to_le_bytes()[..], &joaat(n).to_le_bytes(), &joaat(n).to_le_bytes(), &[n.len() as u8; RECORD - 16]].concat()).collect();
        psin(&[(0xDD77_771E, root), (0xEB66_D086, list)])
    }

    #[test]
    fn a_ped_list_gets_the_new_ped() {
        let stock = peds(&["one", "three", "fifteen"]);
        let r = renamed(record(&stock, "three").unwrap().unwrap(), "three", "mine").unwrap();
        let alone = listed(&stock, &r, true).unwrap();
        // the same file as one written with that ped alone, but for its other fields
        let mut want = peds(&["mine"]);
        let at = records(&want).unwrap().2;
        want[at + 16..at + RECORD].fill(5);
        pso::checksum(&mut want);
        assert_eq!(alone, want);
        let r = renamed(record(&stock, "one").unwrap().unwrap(), "one", "two").unwrap();
        let both = listed(&alone, &r, false).unwrap();
        assert!(sealed(&both));
        assert_eq!(records(&both).unwrap().3, 2);
        assert!(record(&both, "mine").unwrap().is_some() && record(&both, "two").unwrap().is_some() && record(&both, "one").unwrap().is_none());
        assert!(renamed(record(&stock, "one").unwrap().unwrap(), "three", "x").is_err());
    }

    /// A table of 8 places with `keys`, each with one row of its number.
    fn outfits(keys: &[u32]) -> Vec<u8> {
        let (mut places, mut rows) = (vec![0u8; 8 * PLACE], Vec::new());
        for (i, k) in keys.iter().enumerate() {
            let at = (0..8).map(|s| ((*k as usize + s) & 7) * PLACE).find(|&a| places[a..a + 4] == [0; 4]).unwrap();
            put(&mut places, at, &[*k, 0, 1, 1].map(u32::to_le_bytes).concat());
            put(&mut places, at + 16, &((rows.len() as u64) << 20 | 3).to_le_bytes());
            rows.extend([i as u8 + 1; ROW]);
        }
        let head = [&8u32.to_le_bytes()[..], &(keys.len() as u32).to_le_bytes(), &1u64.to_le_bytes()].concat();
        psin(&[(0x100, places), (0x890A_CA98, head), (0xA5EA_6310, rows)])
    }

    #[test]
    fn the_table_of_outfits_gets_the_new_peds_rows() {
        // 0x11 and 0x19 share a place with 0x21, so it goes to the third one
        let stock = outfits(&[0x11, 0x19, 0x14]);
        let new = dressed(&stock, 0x21, &[9; 2 * ROW]).unwrap();
        assert!(sealed(&new));
        let t = Outfits::of(&new).unwrap();
        assert_eq!(t.rows(&new, 0x21).unwrap().unwrap(), [9; 2 * ROW]);
        for (i, k) in [0x11, 0x19, 0x14].into_iter().enumerate() {
            assert_eq!(t.rows(&new, k).unwrap().unwrap(), [i as u8 + 1; ROW]);
        }
        assert_eq!(r32(&new, t.head + 4).unwrap(), 4);
        assert!(t.rows(&new, 0x22).unwrap().is_none());
        assert!(dressed(&new, 0x21, &[9; ROW]).is_err());
        let full = [0x31, 0x32, 0x33].iter().fold(new, |d, &k| dressed(&d, k, &[1; ROW]).unwrap());
        assert!(dressed(&full, 0x34, &[1; ROW]).unwrap_err().to_string().contains("full"));
    }

    /// A list of assets whose table `table` has these rows, in two groups; the others are empty.
    fn asset_list(table: usize, size: usize, keys: &[u64]) -> Vec<u8> {
        let group = 16 + 16 * size;
        let mut rows = vec![0u8; 2 * group];
        rows[..16].fill(0x80);
        rows[group..group + 16].fill(0x80);
        for k in keys {
            let g = (k >> 7) as usize % 2 * group;
            let s = (0..16).find(|s| rows[g + s] == 0x80).unwrap();
            rows[g + s] = (k & 0x7F) as u8;
            put(&mut rows, g + 16 + s * size, &k.to_le_bytes());
            put(&mut rows, g + 16 + s * size + 32, &k.to_le_bytes());
        }
        let mut root = vec![0u8; 80];
        put(&mut root, 16 * table, &[2, keys.len() as u32].map(u32::to_le_bytes).concat());
        put(&mut root, 16 * table + 8, &1u64.to_le_bytes());
        psin(&[(0x101, rows), (0x1EDE_E47E, root)])
    }

    #[test]
    fn a_list_of_assets_keeps_the_one_row() {
        for (table, size) in [(0, 0x40), (1, 0x60)] {
            let stock = asset_list(table, size, &[0x1001, 0x1002, 0x1081]);
            let rename = |row: &mut [u8]| {
                let (new, times) = swapped(row, &[(0x1002u64.to_le_bytes().to_vec(), 0x2093u64.to_le_bytes().to_vec())]);
                assert_eq!(times, [2]);
                put(row, 0, &new);
                Ok(())
            };
            assert_eq!(one_asset(&stock, table, 0x1002, 0x2093, rename).unwrap().unwrap(), asset_list(table, size, &[0x2093]));
            assert!(one_asset(&stock, table, 0x1003, 0x2093, rename).unwrap().is_none());
            assert!(one_asset(&stock, table, 0x1002, 0x2094, rename).is_err());
        }
    }

    #[test]
    fn a_picture_of_bumps_gets_a_row_like_the_games() {
        let stock = asset_list(2, 0x60, &[0x1001, 0x1002, 0x1081]);
        let mut d = asset_list(2, 0x60, &[]);
        with_bumps(&mut d, &stock, 0x2093).unwrap();
        assert_eq!(d, asset_list(2, 0x60, &[0x2093]));
        assert!(with_bumps(&mut d, &asset_list(1, 0x60, &[0x1001]), 0x2093).unwrap_err().to_string().contains("none of bumps"));
    }

    /// A list of assets with these masks, and the names of the pictures of each.
    fn masks(rows: &[(u64, &[u64])]) -> Vec<u8> {
        let mut group = vec![0u8; 16 + 16 * 0x60];
        group[..16].fill(0x80);
        let mut names = Vec::new();
        for (i, (key, pictures)) in rows.iter().enumerate() {
            let (at, n) = (16 + i * 0x60, pictures.len() as u16);
            group[i] = (key & 0x7F) as u8;
            put(&mut group, at, &key.to_le_bytes());
            put(&mut group, at + 0x20, &key.to_le_bytes());
            put(&mut group, at + 0x48, &((names.len() as u64) << 20 | 3).to_le_bytes());
            put(&mut group, at + 0x50, &[n, n].map(u16::to_le_bytes).concat());
            names.extend(pictures.iter().zip(MASK_PICTURES).flat_map(|(p, of)| [of as u64, *p]).flat_map(u64::to_le_bytes));
        }
        let mut root = vec![0u8; 80];
        put(&mut root, 48, &[1, rows.len() as u32].map(u32::to_le_bytes).concat());
        put(&mut root, 56, &1u64.to_le_bytes());
        psin(&[(0x101, group), (0x1EDE_E47E, root), (0x102, names)])
    }

    #[test]
    fn a_mask_gets_a_row_with_its_own_picture() {
        // the first has one picture only, so the row is like that of the second
        let stock = masks(&[(0x1001, &[1]), (0x1002, &[2, 3]), (0x1003, &[4, 5])]);
        let mut d = stock.clone();
        with_mask(&mut d, &stock, 0x2093, 0x77).unwrap();
        assert!(sealed(&d));
        let t = &assets(&d).unwrap()[3];
        let at = t.find(&d, 0x2093).unwrap();
        let names = Blocks::of(&d).unwrap().at(r64(&d, at + 0x48).unwrap(), 32).unwrap();
        assert_eq!(d[names..names + 32], [MASK_PICTURES[0] as u64, 0x77, MASK_PICTURES[1] as u64, NO_PATTERN].map(u64::to_le_bytes).concat());
        assert_eq!((r64(&d, at + 0x20).unwrap(), r32(&d, t.root + 4).unwrap()), (0x2093, 1));

        assert!(with_mask(&mut d, &masks(&[(0x1001, &[1])]), 0x2093, 0x77).unwrap_err().to_string().contains("no mask of two"));
        // refused or done, never a panic
        for at in (0..stock.len()).step_by(4) {
            for v in [0u32, 0xFFFF_FFFF, 0x7FFF_FFF0] {
                let mut bad = stock.clone();
                let n = 4.min(bad.len() - at);
                put(&mut bad, at, &v.to_le_bytes()[..n]);
                let _ = with_mask(&mut bad.clone(), &bad, 0x2093, 0x77);
            }
        }
    }

    #[test]
    fn damaged_files_are_refused() {
        for d in [peds(&["one"]), outfits(&[0x11]), asset_list(0, 0x40, &[0x1001])] {
            for at in (0..d.len()).step_by(4) {
                for v in [0u32, 0xFFFF_FFFF, 0x7FFF_FFF0] {
                    let mut d = d.clone();
                    let n = 4.min(d.len() - at);
                    put(&mut d, at, &v.to_le_bytes()[..n]);
                    // refused or done, never a panic
                    let _ = listed(&d, &[1; RECORD], true);
                    let _ = record(&d, "one");
                    let _ = dressed(&d, 0x21, &[9; ROW]);
                    let _ = Outfits::of(&d).and_then(|t| t.rows(&d, 0x11).map(|r| r.map(<[u8]>::len)));
                    let _ = one_asset(&d, 0, 0x1001, 0x1002, |_| Ok(()));
                }
            }
            for n in 0..d.len() {
                let _ = listed(&d[..n], &[1; RECORD], true);
                let _ = dressed(&d[..n], 0x21, &[9; ROW]);
                let _ = one_asset(&d[..n], 0, 0x1001, 0x1002, |_| Ok(()));
            }
        }
    }

    #[test]
    fn kits_get_names_of_their_own() {
        let xml = "<x><Item><value type=\"_0xF795E8BA\"><_0x65121749>0x00000011</_0x65121749><_0x41ACF8EB hex=\"1\">0100000000000000</_0x41ACF8EB><_0xEAD733FC hex=\"1\">0200000000000000</_0xEAD733FC><_0xD689B17F hex=\"1\">0300000000000000</_0xD689B17F><_0x9D1000D8 hex=\"1\">0000000000000000</_0x9D1000D8></value></Item>\
            <Item><value type=\"_0xA9D57751\"><_0x65121749>0x00000022</_0x65121749></value></Item></x>";
        let k = Kits::of(xml).unwrap();
        assert_eq!(k, Kits { kits: vec![0x11], outfits: vec![0x22], pieces: vec![1], colours: vec![2], normals: vec![3], masks: vec![] });
        let names = Names::of("mine");
        assert_eq!([&names.picture, &names.bumps, &names.shine].map(|n| name64(n) & 3), [0; 3]);
        let k = Kits { kits: vec![0x1111_1111], outfits: vec![0x2222_2222], pieces: vec![0x33; 1], colours: vec![0x44], normals: vec![0x55], masks: vec![0x66] };
        let d = [&[0xFF; 4][..], &0x1111_1111u32.to_le_bytes(), &0x2222_2222u32.to_le_bytes(), &0x33u64.to_le_bytes(), &0x44u64.to_le_bytes(), &0x55u64.to_le_bytes(), &0x66u64.to_le_bytes()].concat();
        let want = |normal: u64, mask: u64| [&[0xFF; 4][..], &joaat("mine_kit_0").to_le_bytes(), &joaat("mine_outfit_0").to_le_bytes(), &name64("mine_body_full").to_le_bytes(), &name64(&names.picture).to_le_bytes(), &normal.to_le_bytes(), &mask.to_le_bytes()].concat();
        assert_eq!(own_kits(&d, &k, "mine", &names, Some([FLAT_NORMAL, FLAT_MASK])).unwrap().0, want(FLAT_NORMAL, FLAT_MASK));
        assert_eq!(own_kits(&d, &k, "mine", &names, Some([name64(&names.bumps), 0x77])).unwrap().0, want(name64(&names.bumps), 0x77));
        assert_eq!(own_kits(&d, &k, "mine", &names, None).unwrap().0, want(0x55, 0x66));
        assert!(own_kits(&d[..12], &k, "mine", &names, None).is_err());
    }

    #[test]
    fn a_piece_gets_its_new_name() {
        let old = "cs_someone_fullbody_ws00_full";
        let piece = |name: &str, picture: u64| {
            let mut d = vec![0u8; 0x100];
            put(&mut d, 0x20, &0x5000_0040u64.to_le_bytes());
            put(&mut d, 0x40, &joaat(name).to_le_bytes());
            put(&mut d, 0x50, &picture.to_le_bytes());
            put(&mut d, 0x60, format!("{name}.#dr").as_bytes());
            d
        };
        assert_eq!(own_piece(&piece(old, 0x77), old, "mine_body_full", &[0x66, 0x77], 0x88).unwrap(), (piece("mine_body_full", 0x88), 0x77));
        let err = |d: &[u8], new: &str| own_piece(d, old, new, &[0x66, 0x77], 0x88).unwrap_err().to_string();
        assert!(err(&piece("other", 0x77), "mine_body_full").contains("the piece is not"));
        assert!(err(&piece(old, 0x99), "mine_body_full").contains("names 0 of the pictures"));
        assert!(err(&piece(old, 0x77), "a_name_that_is_longer_than_the_donors_piece").contains("shorter"));
        assert!(err(&[0; 0x24], "mine_body_full").contains("past the end"));
    }

    #[test]
    fn the_pack_is_put_in_the_mount_table() {
        let xml = "<_0xD457AB07>\n  <_0xB0A4DA95>\n    <Item key=\"0x00000001\">\n    </Item>\n  </_0xB0A4DA95>\n  <_0xB0A4DA95>\n    <Item key=\"0xA137CED5\">\n        <_0xB0A4DA95 n=\"1\">\n          <Item>0x00000003</Item>\n        </_0xB0A4DA95>\n    </Item>\n    <Item key=\"0xAEE74B7D\">\n        <_0xB0A4DA95 n=\"1\">\n          <Item>0x00000002</Item>\n        </_0xB0A4DA95>\n    </Item>\n  </_0xB0A4DA95>\n</_0xD457AB07>\n";
        let out: serde_json::Value = serde_json::from_str(&installed(xml).unwrap()).unwrap();
        let p = out["patches"].as_array().unwrap();
        assert_eq!(p.len(), 4);
        let new: Vec<String> = p[..3]
            .iter()
            .map(|p| {
                assert_eq!(p["xpath"], "/_0xD457AB07/_0xB0A4DA95");
                let doc = roxmltree::Document::parse(p["add"].as_str().unwrap()).unwrap();
                assert_eq!(doc.root_element().attribute("new"), Some("1"));
                doc.root_element().attribute("key").unwrap().to_string()
            })
            .collect();
        assert!(p[0]["add"].as_str().unwrap().contains("<_0x5B183DDC hex=\"1\">25524f4f54252f7061636b2f712f008e<"));
        // after the last pack of the game, and the others stay
        assert_eq!(p[3]["xpath"], "/_0xD457AB07/_0xC897AF02/Item[@key='0xAEE74B7D']/value/_0xB0A4DA95/Item[text()='0x00000002']");
        assert_eq!(p[3]["replace"], format!("<Item>0x00000002</Item><Item>{}</Item><Item>{}</Item><Item>{}</Item>", new[0], new[1], new[2]));
        // the row asks for the pack by the name its setup2.xml gives
        for pack in ["q", "v"] {
            let out: serde_json::Value = serde_json::from_str(&pack_installed(xml, pack, "map", "taken").unwrap()).unwrap();
            let asked = format!("<_0xC3A2F469>0x{:08X}</_0xC3A2F469>", joaat(pack));
            assert!(out["patches"][2]["add"].as_str().unwrap().contains(&asked), "{pack}");
            assert!(pack_texts(pack, &[], &[])[1].1.contains(&format!("<nameHash>{pack}</nameHash>")));
        }
        assert!(pack_installed(xml, "sq", "map", "taken").unwrap_err().to_string().contains("one letter"));
        assert!(installed(&xml.replace("0x00000001", &new[2])).unwrap_err().to_string().contains("already"));
        assert!(installed(&xml.replace("0xAEE74B7D", "0x1")).unwrap_err().to_string().contains("another make"));
        assert!(installed(&xml.replace("n=\"1\"", "n=\"2\"")).unwrap_err().to_string().contains("another make"));
    }

    #[test]
    fn the_packs_texts_name_its_files() {
        let t = texts(&["mine".into()]);
        for (n, x) in &t {
            roxmltree::Document::parse(x.trim_start_matches('\u{feff}')).unwrap_or_else(|e| panic!("{n}: {e}"));
        }
        let at = |i: usize, s: &str| t[i].1.find(s).unwrap_or_else(|| panic!("{s} is not in {}", t[i].0));
        assert!(at(2, "q_models.rpf") < at(2, "q_kits.rpf"));
        assert!(at(3, "mine_pieces") < at(3, "mine_pictures") && at(3, "mine_pictures") < at(3, "kitped_definitions") && at(3, "kitped_definitions") < at(3, "q_peds"));
        assert!(!texts(&[]).iter().any(|t| t.1.contains("q_models") || t.1.contains("METAPED_ASSETS")));
    }

    #[test]
    fn a_new_body_gets_clothes_it_can_wear() {
        let mut k = Kits { pieces: vec![1], normals: vec![2], masks: vec![3], ..Kits::default() };
        assert!(one_piece(Some(&k)));
        has_pictures(&k, "one").unwrap();
        k.masks.clear();
        assert!(has_pictures(&k, "one").unwrap_err().to_string().contains("no mask picture"));
        (k.masks, k.normals) = (vec![3], vec![]);
        assert!(has_pictures(&k, "one").is_err());
        // a ped of many pieces, of none, or with no clothes at all wears those of another one
        for n in [vec![], vec![1, 2]] {
            assert!(!one_piece(Some(&Kits { pieces: n, ..Kits::default() })));
        }
        assert!(!one_piece(None));

        let keys = [(vec![1, 1, 1, 1], vec![9, 9, 9, 9]), (vec![2, 2, 2, 2], vec![8, 8, 8, 8])];
        let mut rows = vec![0; 2 * ROW];
        rows[4..8].fill(1);
        rows[ROW + 4..ROW + 8].fill(2);
        let new = own_rows(&rows, &keys, "one").unwrap();
        assert_eq!((&new[4..8], &new[ROW + 4..ROW + 8]), (&[9; 4][..], &[8; 4][..]));
        rows[ROW + 4..ROW + 8].fill(3);
        assert!(own_rows(&rows, &keys, "one").unwrap_err().to_string().contains("a kit that is not in its kits"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_folder_is_refused() {
        let dir = std::env::temp_dir().join(format!("vicerpf-newped-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink("..", dir.join("up")).unwrap();
        assert!(files_of(&dir).unwrap_err().to_string().contains("is a link"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_mods_folder_keeps_the_peds_it_has() {
        let there = |n: &str, p: &[&str]| vec![WithPeds { name: n.into(), peds: p.iter().map(|p| p.to_string()).collect(), pack: Some("1".into()) }];
        let file = |hash: &str| Some((Path::new("q.rpf"), hash.to_string()));
        assert!(may_go_in("peds", &["one"], &[], None, None).is_ok());
        assert!(may_go_in("peds", &["one", "two"], &there("Peds", &["one"]), file("1"), None).is_ok(), "the same mod with one more");
        let error = |there: &[_], other| may_go_in("peds", &["one"], there, other, None).unwrap_err().to_string();
        assert!(error(&there("peds", &["one", "two"]), None).contains("would be gone: two"));
        assert!(error(&there("more", &["one"]), None).contains("the mod more"));
        assert!(error(&[], file("1")).contains("not from an installed mod"));
        assert!(error(&there("peds", &["one"]), file("2")).contains("not the pack that came with the mod peds"));
        let unknown = [WithPeds { pack: None, ..there("peds", &["one"]).remove(0) }];
        assert!(error(&unknown, file("1")).contains("not the pack that came with the mod peds"));
        let leaves = |peds: &[&str], leaves| may_go_in("peds", peds, &there("peds", &["one", "two"]), file("1"), leaves);
        assert!(leaves(&["one"], Some("two")).is_ok());
        assert!(leaves(&["one"], Some("one")).is_err() && leaves(&[], Some("two")).is_err(), "only that one");
    }

    /// The pack that came with a mod goes off and on with it. One that somebody else put there stays, and keeps the mod off.
    #[test]
    fn the_pack_goes_off_and_on_with_its_mod() {
        use crate::mods::tests::{a_mod, game, snapshot};
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-offpack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        for (at, name, file) in [(PLACES[0], "peds", "a.rpf/hello.txt"), (PLACES[1], "house", "a.rpf/w.xml")] {
            let to = root.join(at);
            let made = a_mod(&dir, name, &[(file, b"<x/>")]);
            let mut m: serde_json::Value = serde_json::from_slice(&std::fs::read(made.join("vicerpf-mod.json")).unwrap()).unwrap();
            m["pack"] = sha256(name.as_bytes()).into();
            std::fs::write(made.join("vicerpf-mod.json"), m.to_string()).unwrap();
            let its = made.join("own").join(at);
            std::fs::create_dir_all(its.parent().unwrap()).unwrap();
            std::fs::write(&its, name).unwrap();
            crate::mods::install_from(&ctx, &g, &root, &made, false).unwrap();
            assert_eq!(std::fs::read(&to).unwrap(), name.as_bytes());
            let was = snapshot(&root);
            turn_off(&ctx, &g, &root, name).unwrap();
            assert!(!to.exists() && !to.parent().unwrap().exists(), "{at}");
            turn_on(&ctx, &g, &root, name).unwrap();
            assert!(snapshot(&root) == was, "{at}");
            turn_off(&ctx, &g, &root, name).unwrap();
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(&to, b"by hand").unwrap();
            let e = turn_on(&ctx, &g, &root, name).unwrap_err().to_string();
            assert!(e.contains("stays off") && e.contains("is not from an installed mod"), "{e}");
            assert_eq!(std::fs::read(&to).unwrap(), b"by hand");
            std::fs::remove_file(&to).unwrap();
            turn_on(&ctx, &g, &root, name).unwrap();
            assert!(snapshot(&root) == was, "{at}, again");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The pack that two mods came with stays while one of them is on, and comes back with either.
    #[test]
    fn a_pack_two_mods_have_goes_off_with_the_last() {
        use crate::mods::tests::{game, snapshot, with_its_pack};
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-offshared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root, pack) = (game(&ctx, &dir), dir.join("mods"), dir.join("mods").join(PLACES[0]));
        let one = with_its_pack(&dir.join("made1"), "one", PLACES[0], b"pack", &[("a.rpf/hello.txt", b"new")]);
        let two = with_its_pack(&dir.join("made2"), "two", PLACES[0], b"pack", &[("a.rpf/w.xml", b"<x/>")]);
        crate::mods::install(&ctx, &g, &root, &one, false).unwrap();
        // the pack is there already, so the second goes in without it
        std::fs::remove_dir_all(dir.join("made2/own")).unwrap();
        crate::mods::install(&ctx, &g, &root, &two, false).unwrap();
        let was = snapshot(&root);
        for (first, last) in [("one", "two"), ("two", "one")] {
            turn_off(&ctx, &g, &root, first).unwrap();
            assert_eq!(std::fs::read(&pack).unwrap(), b"pack", "{last} needs it");
            turn_on(&ctx, &g, &root, first).unwrap();
            assert!(snapshot(&root) == was, "{first}");
            turn_off(&ctx, &g, &root, first).unwrap();
            turn_off(&ctx, &g, &root, last).unwrap();
            assert!(!pack.exists(), "both are off");
            turn_on(&ctx, &g, &root, last).unwrap();
            assert_eq!(std::fs::read(&pack).unwrap(), b"pack");
            turn_on(&ctx, &g, &root, first).unwrap();
            assert!(snapshot(&root) == was, "{first}, then {last}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A folder of peds goes in a mods folder and an upgrade takes its place. One that fails leaves all as it was, and so does
    /// one with a pack in its place that somebody put there.
    #[test]
    fn the_peds_of_a_folder_go_in_the_mods_folder() {
        use crate::mods::tests::{a_mod, game, snapshot};
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-putpeds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let made = |folder: &str, pack: &[u8], peds: &[&str], files: &[(&str, &[u8])]| {
            let out = dir.join(folder).join("my_peds");
            std::fs::create_dir_all(out.join(PACK_FILE).parent().unwrap()).unwrap();
            std::fs::write(out.join(PACK_FILE), pack).unwrap();
            std::fs::rename(a_mod(&dir, "my_peds", files), out.join("package")).unwrap();
            let mut m: serde_json::Value = serde_json::from_slice(&std::fs::read(out.join(MANIFEST)).unwrap()).unwrap();
            m["peds"] = peds.iter().map(|p| serde_json::json!({ "name": p, "from": "x", "own": true })).collect();
            m["pack"] = sha256(pack).into();
            std::fs::write(out.join(MANIFEST), m.to_string()).unwrap();
            out
        };
        let root = dir.join("mods");
        let to = root.join("rpf/pack/q/q.rpf");
        let one = made("1", b"one", &["anna"], &[("a.rpf/hello.txt", b"1")]);
        let two = made("2", b"two", &["anna", "carl"], &[("a.rpf/hello.txt", b"2")]);
        // this one fails in the install itself
        let bad = made("3", b"bad", &["anna", "carl", "dora"], &[("a.rpf/hello.txt", b"3"), ("b.rpf/lang.json", b"{ not json")]);

        assert!(finish(&ctx, &g, &bad, Some(&root)).unwrap_err().to_string().contains("but not in your mods folder"));
        assert!(!to.exists());
        finish(&ctx, &g, &one, None).unwrap();
        assert!(!to.exists(), "without a mods folder it only says how");
        finish(&ctx, &g, &one, Some(&root)).unwrap();
        let there = with_peds(&root).unwrap();
        assert_eq!(there.iter().map(|w| (w.name.as_str(), &w.peds[..], w.pack.clone())).collect::<Vec<_>>(), [("my_peds", &["anna".to_string()][..], Some(sha256(b"one")))]);
        let was = snapshot(&root);
        assert_eq!(std::fs::read(&to).unwrap(), b"one");

        // a run that was stopped left these
        std::fs::write(to.with_extension("rpf.vicerpf-1.old"), b"left").unwrap();
        std::fs::write(to.with_extension("rpf.1-0.partial"), b"left").unwrap();
        let e = format!("{:#}", put_in(&ctx, &g, &bad, &root).unwrap_err());
        assert!(e.contains("lang.json"), "{e}");
        assert_eq!(snapshot(&root), was);

        put_in(&ctx, &g, &two, &root).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"two");
        let e = put_in(&ctx, &g, &one, &root).unwrap_err().to_string();
        assert!(e.contains("would be gone: carl"), "{e}");
        std::fs::write(&to, b"by hand").unwrap();
        let was = snapshot(&root);
        let e = put_in(&ctx, &g, &two, &root).unwrap_err().to_string();
        assert!(e.contains("not the pack that came with the mod my_peds"), "{e}");
        assert_eq!(snapshot(&root), was);
        std::fs::remove_file(&to).unwrap();
        put_in(&ctx, &g, &two, &root).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"two");

        // the last ped takes the folder, the mod and its pack with it, and nothing else
        let last = made("4", b"last", &["anna"], &[("a.rpf/hello.txt", b"4")]);
        let e = take_out(&ctx, &g, &last, &root, "carl").unwrap_err().to_string();
        assert!(e.contains("there is no ped carl"), "{e}");
        std::fs::write(root.join("rpf/pack/other.txt"), b"theirs").unwrap();
        let was = (snapshot(&root), snapshot(&last));
        let e = take_out(&ctx, &g, &last, &root, "anna").unwrap_err().to_string();
        assert!(e.contains("would be gone: carl"), "{e}");
        assert_eq!((snapshot(&root), snapshot(&last)), was);
        crate::mods::uninstall(&ctx, &g, &root, "my_peds").unwrap();
        assert!(!to.exists() && !to.parent().unwrap().exists(), "its pack goes with it");
        put_in(&ctx, &g, &last, &root).unwrap();
        // one that fails: another mod needs this one
        let needs_it = a_mod(&dir, "other", &[("b.rpf/new.txt", b"5")]);
        let mut m: serde_json::Value = serde_json::from_slice(&std::fs::read(needs_it.join("vicerpf-mod.json")).unwrap()).unwrap();
        m["requires"] = serde_json::json!(["my_peds"]);
        std::fs::write(needs_it.join("vicerpf-mod.json"), m.to_string()).unwrap();
        crate::mods::install_from(&ctx, &g, &root, &needs_it, false).unwrap();
        let was = (snapshot(&root), snapshot(&last));
        assert!(take_out(&ctx, &g, &last, &root, "anna").is_err());
        assert_eq!((snapshot(&root), snapshot(&last)), was);
        crate::mods::uninstall(&ctx, &g, &root, "other").unwrap();
        take_out(&ctx, &g, &last, &root, "anna").unwrap();
        assert!(!last.exists() && !to.exists() && !to.parent().unwrap().exists());
        assert_eq!(std::fs::read_dir(last.parent().unwrap()).unwrap().count(), 0);
        assert!(with_peds(&root).unwrap().is_empty());
        assert_eq!(std::fs::read(root.join("rpf/pack/other.txt")).unwrap(), b"theirs");
        // a folder whose mod is not in the mods folder, with a pack there that is not its own
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(&to, b"by hand").unwrap();
        let was = snapshot(&root);
        take_out(&ctx, &g, &one, &root, "anna").unwrap();
        assert!(!one.exists());
        assert_eq!(snapshot(&root), was);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_pack_without_a_ped_is_as_if_it_never_had_it() {
        let ped = |n: &str, own| (n.to_string(), "one".to_string(), own);
        let every = [ped("anna", true), ped("carl", true), ped("dora", false)];
        let (metapeds, kitped) = (peds(&["one", "three"]), outfits(&[0x11, 0x14]));
        let made = |which: &[Ped]| {
            let mut pack = Pack::default();
            let (mut list, mut dress): (Option<Vec<u8>>, _) = (None, kitped.clone());
            let file = |name: u64| write::Change { name, hash32: None, ty: None, bytes: vec![1], raw: false, virt: None };
            for (n, donor, own) in which {
                let r = renamed(record(&metapeds, donor).unwrap().unwrap(), donor, n).unwrap();
                list = Some(match list {
                    Some(l) => listed(&l, &r, false).unwrap(),
                    None => listed(&metapeds, &r, true).unwrap(),
                });
                dress = dressed(&dress, joaat(n), &[n.as_bytes()[0]; 2 * ROW]).unwrap();
                pack.kits.push(file(name64(n)));
                if *own {
                    let piece = Names::of(n).piece;
                    pack.models.extend(LEVELS.map(|l| file(name64(&format!("{piece}{l}")))));
                    pack.files.insert(format!("{n}_pieces.mt"), n.as_bytes().to_vec());
                    pack.files.insert(format!("{n}_pictures.mt"), n.as_bytes().to_vec());
                }
            }
            pack.files.insert("q_peds.mt".into(), list.unwrap());
            pack.files.insert("kitped_definitions.mt".into(), dress);
            pack
        };
        let names = |l: &[write::Change]| l.iter().map(|c| c.name).collect::<Vec<_>>();
        for i in 0..every.len() {
            let mut stay = every.to_vec();
            let gone = stay.remove(i);
            let (mut pack, want) = (made(&every), made(&stay));
            without(&mut pack, &gone, &stay, &metapeds, &kitped, ".mt").unwrap();
            assert_eq!(pack.files, want.files, "without {}", gone.0);
            assert_eq!((names(&pack.kits), names(&pack.models)), (names(&want.kits), names(&want.models)));
            assert!(without(&mut pack, &gone, &stay, &metapeds, &kitped, ".mt").unwrap_err().to_string().contains(&gone.0), "it is out already");
        }
    }

    #[test]
    fn a_folder_takes_the_place_of_another_or_neither_moves() {
        let dir = std::env::temp_dir().join(format!("vicerpf-inplace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (new, out) = (dir.join("new"), dir.join("peds"));
        for (d, b) in [(&new, b"new"), (&out, b"old")] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("f"), b).unwrap();
        }
        let was = crate::mods::tests::snapshot(&dir);
        let e = in_place_of(&new, &out, || {
            assert_eq!(std::fs::read(out.join("f")).unwrap(), b"new");
            bail!("no")
        });
        assert_eq!(e.unwrap_err().to_string(), "no");
        assert_eq!(crate::mods::tests::snapshot(&dir), was);
        assert!(in_place_of(&dir.join("none"), &out, || Ok(())).is_err());
        assert_eq!(crate::mods::tests::snapshot(&dir), was);
        in_place_of(&new, &out, || Ok(())).unwrap();
        assert_eq!(std::fs::read(out.join("f")).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_install_leaves_the_pack_as_it_was() {
        let dir = std::env::temp_dir().join(format!("vicerpf-putin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (pack, to) = (dir.join("made.rpf"), dir.join("rpf/pack/q/q.rpf"));
        let read = || std::fs::read(&to).unwrap();
        let alone = || std::fs::read_dir(to.parent().unwrap()).unwrap().count();
        std::fs::write(&pack, b"first").unwrap();
        assert!(with_pack(&pack, &to, || bail!("no")).is_err());
        assert!(!dir.join("rpf").exists(), "the folders it made are gone too");
        with_pack(&pack, &to, || Ok(())).unwrap();
        assert_eq!((read(), alone()), (b"first".to_vec(), 1));
        std::fs::write(&pack, b"second").unwrap();
        assert!(with_pack(&pack, &to, || bail!("no")).is_err());
        assert_eq!((read(), alone()), (b"first".to_vec(), 1));
        with_pack(&pack, &to, || Ok(())).unwrap();
        assert_eq!((read(), alone()), (b"second".to_vec(), 1));
        assert!(with_pack(&dir.join("none.rpf"), &to, || Ok(())).is_err());
        assert_eq!(read(), b"second");
        assert!(with_pack(&pack, &to, || bail!("no")).is_err());
        assert_eq!((read(), alone()), (b"second".to_vec(), 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Adding a ped to a folder keeps what someone wrote about the mod.
    #[test]
    fn the_mods_author_stays() {
        let new = ["1.0.0", "", "Adds one under its own name"];
        assert_eq!(about(None, &["one"]), new);
        let old = |description: &str| serde_json::to_vec(&serde_json::json!({ "version": "2.1", "author": "Sam", "description": description, "peds": [{ "name": "one" }] })).unwrap();
        assert_eq!(about(Some(&old(new[2])), &["one", "two"]), ["2.1", "Sam", "Adds one, two under their own names"]);
        assert_eq!(about(Some(&old("My peds")), &["one", "two"]), ["2.1", "Sam", "My peds"]);
        assert_eq!(about(Some(&b"{".to_vec()), &["one"]), new);
    }

    #[test]
    fn names_and_folders_are_checked() {
        for n in ["", "Mine", "my ped", "a/b", "ä", &"a".repeat(25)] {
            assert!(check_name(n).is_err(), "{n}");
        }
        assert!(check_name("my_ped_2").is_ok());
        let dir = std::env::temp_dir().join(format!("vicerpf-newped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let out = dir.join("out");
        assert!(named_after(&out).is_ok() && named_after(Path::new(".")).is_ok());
        assert!(named_after(&dir.join("my:peds")).unwrap_err().to_string().contains("give -o another one"));
        assert_eq!(before(&out, "1.0").unwrap(), None);
        let mut files = BTreeMap::from([(MANIFEST.to_string(), br#"{"build":"1.0","peds":[{"name":"mine","from":"one","own":true}]}"#.to_vec()), ("package/a/b.png".into(), vec![1])]);
        write_folder(&out, &files, |_| Ok(())).unwrap();
        assert_eq!(before(&out, "1.0").unwrap(), Some(vec![("mine".into(), "one".into(), true)]));
        assert_eq!(files_of(&out).unwrap(), files);
        assert!(before(&out, "1.1").unwrap_err().to_string().contains("made from game build 1.0, this game is 1.1"));
        // one that does not check out leaves the folder as it was
        let was = files.clone();
        files.insert("c".into(), vec![2]);
        assert!(write_folder(&out, &files, |_| bail!("no")).is_err());
        assert_eq!(files_of(&out).unwrap(), was);
        write_folder(&out, &files, |_| Ok(())).unwrap();
        assert_eq!(files_of(&out).unwrap(), files);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // a stop between the two renames: the folder is not made anew without what it had
        let was = dir.join("out.old-12");
        std::fs::rename(&out, &was).unwrap();
        let error = write_folder(&out, &files, |_| Ok(())).unwrap_err().to_string();
        assert!(error.contains("out.old-12") && !out.exists(), "{error}");
        std::fs::rename(&was, &out).unwrap();
        std::fs::create_dir(dir.join("out.old-mine")).unwrap();
        assert_eq!(left_beside(&out), None);
        // a folder of something else is not touched
        std::fs::remove_file(out.join(MANIFEST)).unwrap();
        assert!(before(&out, "1.0").unwrap_err().to_string().contains("give -o a new folder"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
