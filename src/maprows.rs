//! What the table of an archive says of a new map (`.zmap`), worked out from the file: its boxes, the interior it places,
//! the type files (`.ztyp`) it uses and the map it belongs to (`write::MapRow`). The game reads the table before it opens
//! the file.

use crate::Ctx;
use anyhow::{ensure, Context, Result};
use std::collections::{HashMap, HashSet};
use vicerpf_core::hash::joaat;
use vicerpf_core::rpf::{self, rd32, Archive};
use vicerpf_core::write::{self, MapRow};

type Node<'a> = roxmltree::Node<'a, 'a>;

/// A map file, a type file, and an interior in each: placed in the map, described in the type file.
const MAP: u32 = 0xD359_3FA6;
const TYPES: u32 = 0xD98B_B561;
const PLACED: u32 = 0x09CC_28BE;
const DESCRIBED: u32 = 0x1050_6455;
/// The things a map or an interior holds, and the 64-bit hash of the archetype each one shows.
const THINGS: u32 = 0xCCAB_9307;
const SHOWS: u32 = 0xC8A7_B90A;
/// The game takes no more type files than this from a map's row (0xB98874).
const TYPE_FILES: usize = 31;
/// The column with an entry's group tag, and the tag that has the game load a type file on its own and keep it.
const COL_TAG: u64 = 0x9045_6C0F_BC4D_5746;
const DLC_ITYP_REQUEST: u64 = 0x671E_A456_BA67_AFB2;

/// The hash a field's name or a text is written as: hex digits after 0x (a tag has a `_` before it), or the name itself.
fn hash_of(t: &str) -> Option<u32> {
    match t.strip_prefix('_').unwrap_or(t).strip_prefix("0x") {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => Some(joaat(t)),
    }
}

fn field(n: Node<'_>, h: u32) -> Result<Node<'_>> {
    n.children().find(|c| c.is_element() && hash_of(c.tag_name().name()) == Some(h)).with_context(|| format!("it has no field _0x{h:08X}"))
}

fn text(n: Node<'_>, h: u32) -> Result<&str> {
    Ok(field(n, h)?.text().unwrap_or("").trim())
}

fn items<'a>(n: Node<'a>, h: u32) -> Result<Vec<Node<'a>>> {
    Ok(field(n, h)?.children().filter(|c| c.has_tag_name("Item")).collect())
}

fn is(n: Node, kind: u32) -> bool {
    n.attribute("type").and_then(hash_of) == Some(kind)
}

fn hash(n: Node, h: u32) -> Result<u32> {
    hash_of(text(n, h)?).with_context(|| format!("_0x{h:08X} is not a hash"))
}

/// A whole number of 32 bits, signed or not.
fn int(n: Node, h: u32) -> Result<u32> {
    let t = text(n, h)?;
    t.parse::<i64>().ok().filter(|v| (i32::MIN as i64..=u32::MAX as i64).contains(v)).map(|v| v as u32).with_context(|| format!("_0x{h:08X} is not a whole number: {t}"))
}

/// A 64-bit value, written as its 8 bytes.
fn long(n: Node, h: u32) -> Result<u64> {
    let t = text(n, h)?;
    u64::from_str_radix(t, 16).ok().filter(|_| t.len() == 16).map(u64::swap_bytes).with_context(|| format!("_0x{h:08X} is not 8 bytes: {t}"))
}

/// The first `N` numbers of a vector.
fn floats<const N: usize>(n: Node, h: u32) -> Result<[f32; N]> {
    let t = text(n, h)?;
    let v: Vec<f32> = t.split(',').take(N).map(|x| x.trim().parse()).collect::<Result<_, _>>().with_context(|| format!("_0x{h:08X} is not numbers: {t}"))?;
    v.try_into().ok().with_context(|| format!("_0x{h:08X} has fewer than {N} numbers"))
}

/// Writes values one after another, at the places the game reads them.
#[derive(Default)]
struct Block(Vec<u8>);

impl Block {
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn u64(&mut self, v: u64) -> &mut Self {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn f32(&mut self, v: &[f32]) -> &mut Self {
        self.0.extend(v.iter().flat_map(|v| v.to_le_bytes()));
        self
    }
    /// Where a list of `n` that follows a block of `len` bytes is, and `n`; both 0 for none.
    fn list(&mut self, len: u32, n: usize) -> &mut Self {
        self.u32(if n == 0 { 0 } else { len }).u32(n as u32)
    }
}

/// The two corners of the box of everything in a map.
fn contents(map: Node) -> Result<([f32; 3], [f32; 3])> {
    Ok((floats(map, 0x1C75_BCF1)?, floats(map, 0x6D07_4437)?))
}

/// The block of a map's boxes (`rpf::BLOCK_MAP`), 0x68 bytes and the maps it names. `name64` gives the 64-bit hash of a
/// map's name from the joaat the file has.
fn map_block(map: Node, name64: &dyn Fn(u32) -> Option<u64>) -> Result<Vec<u8>> {
    let flags = int(map, joaat("flags"))?;
    let (lo, hi) = contents(map)?;
    let (near, far): ([f32; 3], [f32; 3]) = (floats(map, 0xDD22_821F)?, floats(map, 0xA22E_A335)?);
    let names: Vec<u64> = items(map, 0x75D1_6ADF)?
        .into_iter()
        .map(|i| {
            let h = hash_of(i.text().unwrap_or("").trim()).context("a map it names is not a hash")?;
            name64(h).with_context(|| format!("it names the map 0x{h:08X} (_0x75D16ADF), and the table needs that map's full name: put that .zmap in too, under its name"))
        })
        .collect::<Result<_>>()?;
    let mut b = Block::default();
    b.u32((flags >> 1 & 1) | (!flags & 1) << 8);
    b.f32(&[far[1], lo[0], lo[2], near[1], near[2]]).u32(int(map, 0x6A67_5035)?).list(0x68, names.len());
    b.f32(&[far[2], lo[1], hi[1], hi[0], far[0], hi[2], near[0]]);
    for h in [0x9FA5_986C, 0x2B52_E465, 0x6587_6A4D, 0x2F42_B680, 0xE5CD_B664] {
        b.u64(long(map, h)?);
    }
    names.iter().for_each(|n| _ = b.u64(*n));
    Ok(b.0)
}

/// The block of the interior `inst` that `map` places (`rpf::BLOCK_INTERIOR`), 0x68 bytes and the IDs of the map's
/// other things. In the game's own tables the order is mostly the file's, and a zero of the turn that the file has as -0
/// is mostly 0. An interior alone in its file gets no list, also when its 0x4578D050 has places of things: those aren't
/// in the file, and nothing in it says which map has them.
fn interior_block(map: Node, inst: Node) -> Result<Vec<u8>> {
    let (lo, hi) = contents(map)?;
    let p: [f32; 3] = floats(inst, joaat("position"))?;
    let q: [f32; 4] = floats(inst, joaat("rotation"))?.map(|v: f32| v + 0.0);
    let shows = long(inst, SHOWS)?;
    let ids: Vec<u64> = items(map, THINGS)?.into_iter().filter(|t| *t != inst).map(|t| long(t, joaat("ID"))).collect::<Result<_>>()?;
    let mut b = Block::default();
    b.u32((int(inst, 0xD892_31BD)? == u32::MAX) as u32).f32(&[lo[0], hi[1]]);
    b.u32(int(inst, 0x951B_DD14)?).u32(int(inst, 0x8264_E631)?);
    b.f32(&[q[0], hi[2], hi[0], lo[2], p[2]]).u32(hash(inst, 0xA023_A02C)?).f32(&p[..2]);
    b.u32(int(inst, 0x1F83_7FB7)?).f32(&[q[2], q[3], lo[1]]).list(0x68, ids.len()).f32(&[q[1]]);
    b.u64(shows).u64(long(inst, joaat("ID"))?).u64(shows);
    ids.iter().for_each(|i| _ = b.u64(*i));
    Ok(b.0)
}

/// What a type file describes: each archetype's 64-bit hash, with those of the things inside for an interior.
struct TypeFile {
    /// the joaat of its name, as a map's row lists it
    name: u32,
    archetypes: HashMap<u64, Vec<u64>>,
}

/// The XML of a map or type file, with hashes for names; None for contents that aren't PSO data.
fn xml(bytes: &[u8], virt: u64) -> Result<Option<String>> {
    crate::pso::to_xml(bytes, virt, &crate::psin::Dict(&|_| None))
}

fn type_file(name: u32, bytes: &[u8], virt: u64) -> Result<Option<TypeFile>> {
    let Some(x) = xml(bytes, virt)? else { return Ok(None) };
    let doc = roxmltree::Document::parse(&x)?;
    let root = doc.root_element();
    if !is(root, TYPES) {
        return Ok(None);
    }
    let mut archetypes = HashMap::new();
    for a in items(root, joaat("archetypes"))? {
        let inside = if is(a, DESCRIBED) { shown(a)? } else { Vec::new() };
        archetypes.insert(long(a, 0x8BFB_6095)?, inside);
    }
    Ok(Some(TypeFile { name, archetypes }))
}

/// The archetypes that the things of a map or an interior show. A thing that shows none is passed over.
fn shown(n: Node) -> Result<Vec<u64>> {
    items(n, THINGS)?.into_iter().filter(|t| field(*t, SHOWS).is_ok()).map(|t| long(t, SHOWS)).collect()
}

/// The names of the type files that describe `uses` and what is inside the interiors among them, in the order they are
/// needed, and the archetypes that are in no file it knows. `find` gives the file that describes an archetype.
fn files_for<'t>(uses: Vec<u64>, find: &mut dyn FnMut(u64) -> Result<Option<(u32, &'t [u64])>>) -> Result<(Vec<u32>, Vec<u64>)> {
    let (mut files, mut unknown, mut seen) = (Vec::new(), Vec::new(), HashSet::new());
    let mut left: std::collections::VecDeque<u64> = uses.into();
    while let Some(a) = left.pop_front() {
        if !seen.insert(a) {
            continue;
        }
        if let Some((f, inside)) = find(a)? {
            if !files.contains(&f) {
                files.push(f);
            }
            left.extend(inside);
        } else {
            unknown.push(a);
        }
    }
    Ok((files, unknown))
}

/// The interior a map places, if any. `blocks`: whether the archive's table has a column for it.
fn placed(map: Node<'_>, blocks: bool) -> Result<Option<Node<'_>>> {
    let l: Vec<Node> = items(map, THINGS)?.into_iter().filter(|t| is(*t, PLACED)).collect();
    ensure!(l.len() < 2, "it places {} interiors, and the table has room for one a map: put each in a .zmap of its own", l.len());
    ensure!(l.is_empty() || blocks, "it places an interior, and the archive's table has no place for one, which the game takes its collision by: put the .zmap in an archive that has maps with interiors");
    Ok(l.first().copied())
}

/// The type files a stored entry of `a` lists.
fn listed(ctx: &Ctx, a: &Archive, key: (u64, Option<u8>)) -> Result<Vec<u32>> {
    let (toc, raws) = a.raw_toc(&ctx.exe)?;
    let Some(i) = a.entries.iter().position(|e| (e.name, e.ty) == key) else { return Ok(Vec::new()) };
    let Some((_, v)) = raws[i].iter().find(|r| r.0 == rpf::COL_EA2E) else { return Ok(Vec::new()) };
    let (at, n) = (rd32(v, 4) as usize, rd32(v, 8) as usize);
    let list = toc.get(at..).and_then(|t| t.get(..n.checked_mul(4)?)).context("a list of type files runs past the table")?;
    Ok(list.chunks_exact(4).map(|c| rd32(c, 0)).collect())
}

type Key = (u64, Option<u8>);

/// The joaats of the type files that will have the tag `DLC_ITYP_REQUEST` once `edits` and the added `files` (key and
/// joaat) are in, of `stored`, the archive's own with whether each has it. An added file keeps the columns of the entry
/// it replaces, and a new one takes those of the entry it is made like.
fn tagged(stored: &[(Key, Option<u32>, bool)], files: &[(Key, Option<u32>)], edits: &write::Edits) -> HashSet<u32> {
    let has = |k: Key| stored.iter().any(|s| s.0 == k && s.2);
    let hit = |k: &Key, e: Key| k.0 == e.0 && (k.1.is_none() || k.1 == e.1);
    let own = stored.iter().filter(|s| s.2 && !files.iter().any(|f| f.0 == s.0) && !edits.delete.iter().any(|d| hit(d, s.0)));
    let own = own.filter_map(|s| edits.rename.iter().find(|r| hit(&r.0, s.0)).map_or(s.1, |r| r.2));
    let from = |k: Key| match stored.iter().any(|s| s.0 == k) {
        true => Some(k),
        false => edits.like.iter().find(|l| l.0 == k).map(|l| l.1),
    };
    own.chain(files.iter().filter(|f| from(f.0).is_some_and(has)).filter_map(|f| f.1)).collect()
}

/// The first type file of the archive that the game does not load on its own, to add new ones like it.
pub(crate) fn untagged(ctx: &Ctx, a: &Archive) -> Result<Option<u64>> {
    let (_, raws) = a.raw_toc(&ctx.exe)?;
    let is = |ty: Option<u8>| ty.and_then(|t| ctx.exe.ext(t)).is_some_and(|x| ctx.exe.platform.ext("typ")[1..] == *x);
    Ok(a.entries.iter().zip(&raws).find(|(e, raw)| is(e.ty) && !tag(raw)).map(|(e, _)| e.name))
}

/// Whether an entry has the tag of a type file the game loads on its own.
fn tag(raw: &rpf::RawValues) -> bool {
    raw.iter().any(|r| r.0 == COL_TAG && r.1.len() == 8 && rpf::rd64(&r.1, 0) == DLC_ITYP_REQUEST)
}

/// Puts into `edits` what the table says of each new map in `changes`. A map that replaces one of the archive's keeps
/// its row. The type files are looked for in `changes` first, then in the archive; a map added like another takes that
/// one's after its own, up to the number the game reads. `label` names a change in an error
/// or in one of the warnings it gives back.
pub(crate) fn map_rows(ctx: &Ctx, a: &Archive, changes: &[write::Change], edits: &mut write::Edits, label: &dyn Fn(usize) -> String) -> Result<Vec<String>> {
    let is_ext = |ty: Option<u8>, kind: &str| ty.and_then(|t| ctx.exe.ext(t)).is_some_and(|x| ctx.exe.platform.ext(kind)[1..] == *x);
    let new = |c: &write::Change| is_ext(c.ty, "map") && !a.entries.iter().any(|e| (e.name, e.ty) == (c.name, c.ty));
    if !changes.iter().any(new) {
        return Ok(Vec::new());
    }
    let has = |h: u64| a.columns.iter().any(|c| c.0 == h);
    // some archives have a place for the type files and the parent, and none for the boxes and the interior
    let blocks = has(rpf::COL_BLOCKS);
    let table = blocks || has(rpf::COL_EA2E) || has(rpf::COL_PARENT);
    let virt = |c: &write::Change| c.virt.unwrap_or(c.bytes.len() as u64);
    let mut ours = Vec::new();
    for (n, c) in changes.iter().enumerate().filter(|(_, c)| table && is_ext(c.ty, "typ")) {
        // one named by its hash alone has no joaat to list
        let Some(name) = c.hash32 else { continue };
        ours.extend(type_file(name, &c.bytes, virt(c)).with_context(|| format!("{}: reading what it describes", label(n)))?);
    }
    let theirs = std::cell::OnceCell::new();
    // the archive's own, read when a map needs one of them
    let stored = || -> Result<Vec<TypeFile>> {
        let mut out = Vec::new();
        for e in a.entries.iter().filter(|e| is_ext(e.ty, "typ")) {
            let same = |k: &(u64, Option<u8>)| k.0 == e.name && k.1.is_none_or(|t| Some(t) == e.ty);
            if edits.delete.iter().any(same) || changes.iter().any(|c| (c.name, c.ty) == (e.name, e.ty)) {
                continue;
            }
            let Some(name) = edits.rename.iter().find(|r| same(&r.0)).map_or(e.hash32, |r| r.2) else { continue };
            out.extend(type_file(name, &a.read(&ctx.exe, e)?, e.virt).with_context(|| format!("{}: reading what {} describes", a.label, ctx.name(e)))?);
        }
        Ok(out)
    };
    // a map's 64-bit hash from its joaat: one of the new maps, one of the archive's, or any name known
    let name64 = |h: u32| {
        let named = |n: &str| joaat(n.rsplit_once('.').map_or(n, |x| x.0)) == h;
        let new = changes.iter().find(|c| is_ext(c.ty, "map") && c.hash32 == Some(h)).map(|c| c.name);
        new.or_else(|| a.entries.iter().find(|e| is_ext(e.ty, "map") && named(&ctx.name(e))).map(|e| e.name))
            .or_else(|| ctx.names.all().find(|n| joaat(n) == h).map(vicerpf_core::hash::name64))
    };
    let kept = if table {
        let (_, raws) = a.raw_toc(&ctx.exe)?;
        let stored: Vec<_> = a.entries.iter().zip(&raws).filter(|(e, _)| is_ext(e.ty, "typ")).map(|(e, raw)| ((e.name, e.ty), e.hash32, tag(raw))).collect();
        let files: Vec<_> = changes.iter().filter(|c| is_ext(c.ty, "typ")).map(|c| ((c.name, c.ty), c.hash32)).collect();
        tagged(&stored, &files, edits)
    } else {
        HashSet::new()
    };
    let (mut rows, mut warnings) = (Vec::new(), Vec::new());
    for (n, c) in changes.iter().enumerate().filter(|(_, c)| new(c)) {
        let key = (c.name, c.ty);
        rows.retain(|r: &(Key, MapRow)| r.0 != key); // of two mods with one map the last one is written
        let mut row = || -> Result<Option<MapRow>> {
            let x = match xml(&c.bytes, virt(c)) {
                Err(_) if !table => return Ok(None), // the table says nothing of it either way
                x => x?,
            };
            let Some(x) = x else { return Ok(None) };
            let doc = roxmltree::Document::parse(&x)?;
            let map = doc.root_element();
            if !is(map, MAP) {
                return Ok(None);
            }
            let placed = placed(map, blocks)?;
            if !table {
                return Ok(None);
            }
            let mut find = |h: u64| -> Result<Option<(u32, &[u64])>> {
                let of = |l: &'_ [TypeFile]| l.iter().position(|f| f.archetypes.contains_key(&h));
                if let Some(i) = of(&ours) {
                    return Ok(Some((ours[i].name, &ours[i].archetypes[&h])));
                }
                if theirs.get().is_none() {
                    _ = theirs.set(stored()?);
                }
                let l: &Vec<TypeFile> = theirs.get().unwrap();
                Ok(of(l).map(|i| (l[i].name, &l[i].archetypes[&h][..])))
            };
            let (mut types, unknown) = files_for(shown(map)?, &mut find)?;
            if let Some(first) = unknown.first() {
                let more = if unknown.len() > 1 { format!(" and {} more", unknown.len() - 1) } else { String::new() };
                warnings.push(format!("{}: no type file (.ztyp) here describes {first:016x}{more}, so the map's row names none for it. The game shows it only when something else loads its type file. Put yours in the same archive, under its full name", label(n)));
            }
            if types.len() > TYPE_FILES {
                warnings.push(format!("{}: the map uses {} type files (.ztyp), and the game reads only {TYPE_FILES}", label(n), types.len()));
            }
            if let Some((_, like)) = edits.like.iter().find(|l| l.0 == key) {
                for t in listed(ctx, a, *like)? {
                    if types.len() < TYPE_FILES && !types.contains(&t) {
                        types.push(t);
                    }
                }
            }
            for t in types.iter().filter(|t| kept.contains(t)) {
                let name = changes.iter().position(|c| is_ext(c.ty, "typ") && c.hash32 == Some(*t)).map(label);
                let name = name.or_else(|| a.entries.iter().find(|e| is_ext(e.ty, "typ") && e.hash32 == Some(*t)).map(|e| ctx.name(e)));
                warnings.push(format!("{}: its type file {} has the tag DLC_ITYP_REQUEST, and the game doesn't load a map with such a type file. Add the type file under a new name, without --like or like an entry that has no tag", label(n), name.unwrap_or_else(|| format!("_0x{t:08X}"))));
            }
            Ok(Some(MapRow {
                map: if blocks { map_block(map, &name64)? } else { Vec::new() },
                interior: placed.map(|p| interior_block(map, p)).transpose()?,
                types,
                parent: hash(map, 0x6C0F_9C8C)?,
            }))
        };
        if let Some(r) = row().with_context(|| format!("{}: what the table says of a map", label(n)))? {
            rows.push((key, r));
        }
    }
    edits.maps.extend(rows);
    Ok(warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map of two things and a placed interior, whose own list has only the second one; `named` is the item of its list of maps.
    fn map(named: &str) -> String {
        format!(
            r#"<_0xD3593FA6 type="_0xD3593FA6"><_0x6C0F9C8C>town</_0x6C0F9C8C><flags>3</flags><_0x6A675035>9</_0x6A675035>
            <_0x75D16ADF n="1">{named}</_0x75D16ADF>
            <_0xDD22821F>1, 2, 3, 1</_0xDD22821F><_0xA22EA335>4, 5, 6, 4</_0xA22EA335>
            <_0x1C75BCF1>7, 8, 9, 7</_0x1C75BCF1><_0x6D074437>10, 11, 12, 10</_0x6D074437>
            <_0x9FA5986C hex="1">0100000000000000</_0x9FA5986C><_0x2B52E465 hex="1">0200000000000000</_0x2B52E465>
            <_0x65876A4D hex="1">0300000000000000</_0x65876A4D><_0x2F42B680 hex="1">0400000000000000</_0x2F42B680>
            <_0xE5CDB664 hex="1">0500000000000000</_0xE5CDB664>
            <_0xCCAB9307 n="3">
              <Item type="_0x00000001"><ID hex="1">1100000000000000</ID><_0xC8A7B90A hex="1">2100000000000000</_0xC8A7B90A></Item>
              <Item type="_0x00000001"><ID hex="1">1200000000000000</ID><_0xC8A7B90A hex="1">2200000000000000</_0xC8A7B90A></Item>
              <Item type="_0x09CC28BE"><ID hex="1">1300000000000000</ID><_0xC8A7B90A hex="1">2300000000000000</_0xC8A7B90A>
                <position>13, 14, 15</position><rotation>-0, 0, 0.6, 0.8</rotation><_0xA023A02C>room</_0xA023A02C>
                <_0xD89231BD>-1</_0xD89231BD><_0x951BDD14>4023899537</_0x951BDD14><_0x8264E631>16</_0x8264E631><_0x1F837FB7>2</_0x1F837FB7>
                <_0x4578D050><_0x91501139 n="1"><Item>1</Item></_0x91501139></_0x4578D050></Item>
            </_0xCCAB9307></_0xD3593FA6>"#
        )
    }

    fn u32s(b: &[u8]) -> Vec<u32> {
        b.chunks_exact(4).map(|c| rd32(c, 0)).collect()
    }

    #[test]
    fn a_maps_blocks_hold_its_values() {
        let x = map("<Item>0x000000AB</Item>");
        let doc = roxmltree::Document::parse(&x).unwrap();
        let root = doc.root_element();
        let f = |v: f32| v.to_bits();
        let known = |h: u32| (h == 0xAB).then_some(0x1122_3344_5566_7788);
        let b = map_block(root, &known).unwrap();
        let want = [
            &[1, f(5.0), f(7.0), f(9.0), f(2.0), f(3.0), 9, 0x68, 1][..],
            &[f(6.0), f(8.0), f(11.0), f(10.0), f(4.0), f(12.0), f(1.0)],
            &[1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 0x5566_7788, 0x1122_3344],
        ]
        .concat();
        assert_eq!(u32s(&b), want);
        let inst = items(root, THINGS).unwrap()[2];
        let want = [
            &[1, f(7.0), f(11.0), 4023899537, 16, f(0.0), f(12.0), f(10.0), f(9.0), f(15.0), joaat("room"), f(13.0), f(14.0)][..],
            &[2, f(0.6), f(0.8), f(8.0), 0x68, 2, f(0.0), 0x23, 0, 0x13, 0, 0x23, 0, 0x11, 0, 0x12, 0],
        ]
        .concat();
        assert_eq!(u32s(&interior_block(root, inst).unwrap()), want);
        // the interior alone in its file, with places of things that aren't in it: the same block without a list
        {
            let things = x.find("<_0xCCAB9307").unwrap()..x.find(r#"<Item type="_0x09CC28BE">"#).unwrap();
            let alone = [&x[..things.start], r#"<_0xCCAB9307 n="1">"#, &x[things.end..]].concat();
            let alone = alone.replace("<Item>1</Item>", "<Item>41</Item><Item>42</Item>");
            let doc = roxmltree::Document::parse(&alone).unwrap();
            let map = doc.root_element();
            let inst = placed(map, true).unwrap().unwrap();
            assert_eq!(items(map, THINGS).unwrap().len(), 1);
            let mut want = want[..want.len() - 4].to_vec();
            want[0x11..0x13].fill(0);
            assert_eq!(u32s(&interior_block(map, inst).unwrap()), want);
        }
        // a map named that nothing knows
        let e = format!("{:#}", map_block(root, &|_| None).unwrap_err());
        assert!(e.contains("0x000000AB") && e.contains("full name"), "{e}");
        // no maps named: no list; flags without bit 0
        let x = map("").replace("<flags>3<", "<flags>0<");
        let doc = roxmltree::Document::parse(&x).unwrap();
        let b = map_block(doc.root_element(), &known).unwrap();
        assert_eq!((b.len(), rd32(&b, 0), rd32(&b, 0x1C), rd32(&b, 0x20)), (0x68, 0x100, 0, 0));
        // a table without columns for maps: no interior goes in, a map without one does
        assert_eq!(placed(root, true).unwrap(), Some(inst));
        let e = format!("{:#}", placed(root, false).unwrap_err());
        assert!(e.contains("no place for one"), "{e}");
        let y = map("").replace("_0x09CC28BE", "_0x00000001");
        let doc = roxmltree::Document::parse(&y).unwrap();
        assert_eq!(placed(doc.root_element(), false).unwrap(), None);
    }

    #[test]
    fn type_files_are_listed_once_with_those_of_what_is_inside() {
        // 1 and 2 in file 10, 3 in file 20 with 1, 4 and itself inside, 4 in file 30; 5 in none
        let all: HashMap<u64, (u32, Vec<u64>)> = HashMap::from([(1, (10, vec![])), (2, (10, vec![])), (3, (20, vec![1, 4, 3])), (4, (30, vec![]))]);
        let mut asked = Vec::new();
        let mut find = |h: u64| {
            asked.push(h);
            Ok(all.get(&h).map(|(f, i)| (*f, &i[..])))
        };
        assert_eq!(files_for(vec![3, 5, 2, 3, 2], &mut find).unwrap(), (vec![20, 10, 30], vec![5]));
        assert_eq!(asked, [3, 5, 2, 1, 4]);
    }

    #[test]
    fn a_type_file_has_the_tag_of_the_entry_its_columns_come_from() {
        let (map, typ) = (Some(1), Some(2));
        let stored = [((10, typ), Some(110), true), ((11, typ), Some(111), false), ((12, typ), Some(112), true), ((13, typ), Some(113), true), ((13, map), Some(113), false)];
        // 10 replaced, 20 like the one without it, 21 like the one with it, 22 like none, 23 known by its hash alone
        let files = [((10, typ), Some(110)), ((20, typ), Some(120)), ((21, typ), Some(121)), ((22, typ), Some(122)), ((23, typ), None)];
        let edits = write::Edits {
            delete: vec![(12, None)],
            rename: vec![((13, typ), 14, Some(114))],
            like: vec![((20, typ), (11, typ)), ((21, typ), (12, typ)), ((23, typ), (12, typ))],
            ..Default::default()
        };
        assert_eq!(tagged(&stored, &files, &edits), HashSet::from([110, 114, 121]));
        assert_eq!(tagged(&stored, &[], &write::Edits::default()), HashSet::from([110, 112, 113]));
    }

    /// With VICERPF_GAME_DIR: the blocks made from each map file of the game's map metadata archives are the ones in
    /// their tables, and the table names the same parent.
    #[test]
    #[ignore]
    fn the_games_maps_have_the_rows_we_would_write() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        fn walk(ctx: &Ctx, a: &Archive, path: &str, out: &mut Vec<String>) {
            if a.columns.iter().any(|c| c.0 == rpf::COL_BLOCKS) {
                out.push(path.to_string());
            }
            for e in a.entries.iter().filter(|e| a.is_archive(e)) {
                let name = ctx.name(e);
                walk(ctx, &a.nested(&ctx.exe, e, &name).unwrap(), &format!("{path}/{name}"), out);
            }
        }
        let top = format!("{}/levels.rpf", dir.to_string_lossy().replace('\\', "/"));
        let mut paths = Vec::new();
        walk(&ctx, &ctx.open(&top).unwrap().0, &top, &mut paths);
        assert!(!paths.is_empty());
        // the same but for the sign of a zero in the turn, and the order of the list, which the game doesn't keep to either
        let alike = |b: &[u8]| {
            let mut head = b[..0x68].to_vec();
            for o in [0x14, 0x38, 0x3C, 0x4C] {
                if rd32(&head, o) == 1 << 31 {
                    head[o + 3] = 0;
                }
            }
            let mut ids: Vec<u64> = b[0x68..].chunks_exact(8).map(|i| rpf::rd64(i, 0)).collect();
            ids.sort_unstable();
            (head, ids)
        };
        // maps, their blocks that differ, interiors, theirs that differ, parents that differ, interiors whose list isn't in their file
        let one = |path: &str, ctx: &Ctx, n: &mut [usize; 6]| {
            let (a, _) = ctx.open(path).unwrap();
            let (toc, raws) = a.raw_toc(&ctx.exe).unwrap();
            let kinds = rpf::block_kinds(&a.header, &toc).unwrap();
            for (e, raw) in a.entries.iter().zip(&raws).filter(|(e, _)| e.ty.and_then(|t| ctx.exe.ext(t)) == Some("zmap")) {
                let Some((_, v)) = raw.iter().find(|r| r.0 == rpf::COL_BLOCKS) else { continue };
                let (at, count, value) = (rd32(v, 0) as usize, rd32(v, 4) as usize, rd32(v, 8) as usize);
                let block = |kind: u64| {
                    let k = kinds.iter().position(|x| *x == kind)? as u32;
                    let el = (0..count).map(|i| at + 12 * i).find(|el| rd32(&toc, *el) == k)?;
                    assert_eq!(rd32(&toc, el + 8) as usize, rpf::BLOCK_LEN);
                    Some(rpf::block_with_list(&toc, kind, value + rd32(&toc, el + 4) as usize, rpf::BLOCK_LEN).unwrap().to_vec())
                };
                let x = xml(&a.read(&ctx.exe, e).unwrap(), e.virt).unwrap().unwrap();
                let doc = roxmltree::Document::parse(&x).unwrap();
                let map = doc.root_element();
                let stock = block(rpf::BLOCK_MAP).unwrap();
                // the file has the maps it names as joaats: the table's own hashes, in turn
                let turn = std::cell::Cell::new(0);
                let name64 = |_: u32| {
                    let k = turn.replace(turn.get() + 1);
                    stock.get(0x68 + 8 * k..0x70 + 8 * k).map(|b| rpf::rd64(b, 0))
                };
                n[0] += 1;
                if map_block(map, &name64).map_or(true, |b| b != stock) {
                    n[1] += 1;
                    if n[1] < 4 {
                        eprintln!("{path}/{}: another block\n{:02x?}\n{:02x?}", ctx.name(e), map_block(map, &name64), stock);
                    }
                }
                let parent = raw.iter().find(|r| r.0 == rpf::COL_PARENT).map(|r| rd32(&r.1, 0));
                n[4] += parent.is_some_and(|p| p != hash(map, 0x6C0F_9C8C).unwrap()) as usize;
                let placed: Vec<Node> = items(map, THINGS).unwrap().into_iter().filter(|t| is(*t, PLACED)).collect();
                assert!(placed.len() < 2, "{path}/{}", ctx.name(e));
                let stock = block(rpf::BLOCK_INTERIOR);
                assert_eq!(placed.len(), stock.is_some() as usize, "{path}/{}", ctx.name(e));
                let Some(stock) = stock else { continue };
                n[2] += 1;
                let mut ours = interior_block(map, placed[0]).unwrap();
                // alone in its file, and the table has an ID for each place it lists: those things aren't in the file
                let listed = field(placed[0], 0x4578_D050).and_then(|l| items(l, 0x9150_1139)).map_or(0, |l| l.len());
                if items(map, THINGS).unwrap().len() == 1 && listed > 0 && stock.len() == 0x68 + 8 * listed && ours[0x44..0x4C] == [0; 8] {
                    n[5] += 1;
                    ours[0x44..0x48].copy_from_slice(&0x68u32.to_le_bytes());
                    ours[0x48..0x4C].copy_from_slice(&(listed as u32).to_le_bytes());
                    ours.extend_from_slice(&stock[0x68..]);
                }
                if alike(&ours) != alike(&stock) {
                    n[3] += 1;
                    if n[3] < 4 {
                        eprintln!("{path}/{}: another interior block\n{ours:02x?}\n{stock:02x?}", ctx.name(e));
                    }
                }
            }
        };
        let next = std::sync::atomic::AtomicUsize::new(0);
        let total = std::thread::scope(|s| {
            let workers: Vec<_> = (0..4)
                .map(|_| {
                    s.spawn(|| {
                        let (_, ctx) = crate::tests::game().unwrap();
                        let mut n = [0; 6];
                        while let Some(p) = paths.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                            one(p, &ctx, &mut n);
                        }
                        n
                    })
                })
                .collect();
            workers.into_iter().map(|w| w.join().unwrap()).fold([0; 6], |a, b| std::array::from_fn(|i| a[i] + b[i]))
        });
        println!("{} archives: {} maps, {} with another block; {} interiors, {} with another block, {} whose list isn't in their file; {} with another parent", paths.len(), total[0], total[1], total[2], total[3], total[5], total[4]);
        assert_eq!((total[1], total[3], total[4]), (0, 0, 0));
        assert!(total[5] <= 7, "1.0.2.1 has 7 interiors whose list isn't in their file, not {}", total[5]);
    }
}
