//! Puts the body of a GTA V Legacy ped (`.ydd`) into a part of a GTA VI ped (`.zdd`), fitted on that ped's bones by
//! src/pedfit.rs and written by src/pedwrite.rs. A `.ydd` is a list of drawables laid out as in a `.ydr`, each known
//! only by the joaat of its name (docs/FORMAT.md, "GTA V models").

use crate::carwrite::{self, Place};
use crate::gta5::u32_at;
use crate::model::{self, Bone, Geometry};
use crate::modpack;
use crate::pedfit::Fit;
use crate::pedhair;
use crate::pedmod;
use crate::pedpicture;
use crate::pedwrite::{self, Mesh};
use crate::thin::thin;
use crate::texture::{self, Image, Px};
use crate::world::R;
use crate::ydr::{self, Shader};
use crate::ymap::Clothes;
use crate::yft;
use crate::ytd;
use anyhow::{bail, ensure, Context, Result};
use serde_json::json;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use vicerpf_core::hash::joaat;

/// The version of a `.ydd`, the same as a `.ydr`'s.
const YDD: u32 = ydr::YDR;
/// The most drawables of a file. The fullest ped of the game has some hundreds.
const MOST_DRAWABLES: usize = 4096;
/// The most bones of all its skeletons together.
const MOST_BONES: usize = 64 << 10;
/// The bucket of the shaders that leave out what is see-through. Hair has it, and a few of the `accs` parts.
const CUT_OUT: u8 = 3;
/// The most peds `--all` takes.
const MOST_PEDS: usize = 1000;
/// The parts a ped is made of, by the names GTA V has for them.
const COMPONENTS: [&str; 12] = ["head", "berd", "hair", "uppr", "lowr", "hand", "feet", "teef", "accs", "task", "decl", "jbib"];
/// The end of the name of a texture that fits every skin, where others have `whi` or `lat`.
const ANY_SKIN: &str = "uni";

/// One drawable of a ped.
pub(crate) struct Part {
    pub name: String,
    /// Which of `COMPONENTS` it is and its number, None when the name is not one of theirs.
    pub component: Option<(usize, usize)>,
    pub shaders: Vec<Shader>,
    pub geometries: Vec<Geometry>,
    /// Which of the ped's skeletons it follows.
    pub skeleton: usize,
    pub inside: Inside,
}

/// The textures a model of a `.ydd` has inside it.
#[derive(Default)]
pub(crate) struct Inside {
    /// Which of the ped's `.ydd` files it is in, and where their dictionary is there.
    file: usize,
    root: usize,
    /// The names of the ones its shaders use.
    names: Vec<String>,
}

impl Inside {
    fn has(&self, name: &str) -> bool {
        self.names.iter().any(|n| n.eq_ignore_ascii_case(name))
    }
}

pub(crate) struct Ped {
    pub parts: Vec<Part>,
    pub skeletons: Vec<Vec<Bone>>,
}

/// Which of `COMPONENTS` the name of a part is, and its number.
pub(crate) fn component(name: &str) -> Option<(usize, usize)> {
    names().get(&joaat(name)).filter(|n| n.0 == name).map(|n| (n.1, n.2))
}

/// The names a drawable can have, by their joaat.
fn names() -> &'static HashMap<u32, (String, usize, usize)> {
    static NAMES: std::sync::OnceLock<HashMap<u32, (String, usize, usize)>> = std::sync::OnceLock::new();
    NAMES.get_or_init(all_names)
}

fn all_names() -> HashMap<u32, (String, usize, usize)> {
    let mut out = HashMap::new();
    for (c, component) in COMPONENTS.iter().enumerate() {
        for n in 0..1000 {
            for end in ["_u", "_r", "_m", ""] {
                let name = format!("{component}_{n:03}{end}");
                out.entry(joaat(&name)).or_insert((name, c, n));
            }
        }
    }
    out
}

/// The bones of a ped's `.yft`.
fn bones_of(d: &[u8]) -> Result<yft::Skeleton> {
    let (mut data, p) = ytd::blocks(d)?;
    ensure!(u32_at(d, 4)? == yft::YFT, "not a .yft of GTA V Legacy (resource version {})", yft::YFT);
    let virt = data.len();
    data.extend(p);
    let r = R { d: &data, virt };
    yft::skeleton(&r, r.ptr(0x30)?.context("it has no model")?)
}

/// Reads a `.ydd`. The bones are the ones of the ped's `.yft`, as the vertices count in those. A drawable can have a skeleton of
/// its own in another order, which is only used when there is no `.yft`.
pub(crate) fn read(d: &[u8], yft: Option<&[u8]>) -> Result<Ped> {
    read_counted(d, yft, &mut yft::Read::default())
}

/// The same, with what was read of it in `counts`.
fn read_counted(d: &[u8], yft: Option<&[u8]>, counts: &mut yft::Read) -> Result<Ped> {
    let (mut data, p) = ytd::blocks(d)?;
    ensure!(u32_at(d, 4)? == YDD, "not a .ydd of GTA V Legacy (resource version {YDD})");
    let virt = data.len();
    data.extend(p);
    let r = R { d: &data, virt };
    let count = r.u16(0x38)? as usize;
    ensure!(r.ptr(0x30)?.is_some() && r.u32(0x18)? == 1 && count == r.u16(0x28)? as usize, "it is not a list of models: a .ydd was expected");
    ensure!(count <= MOST_DRAWABLES, "it has {count} models, more than {MOST_DRAWABLES}");
    let (hashes, list) = (r.ptr(0x20)?.context("its names are missing")?, r.ptr(0x30)?.context("its models are missing")?);
    let known = names();
    let (mut out, mut bones) = (Ped { parts: Vec::new(), skeletons: Vec::new() }, 0);
    let mut skeletons: Vec<(usize, yft::Skeleton)> = Vec::new();
    let mut outside = yft.map(bones_of).transpose().context("the .yft")?;
    for i in 0..count {
        let hash = r.u32(hashes + 4 * i)?;
        let (name, component) = known.get(&hash).map_or_else(|| (format!("{hash:08x}"), None), |(n, c, k)| (n.clone(), Some((*c, *k))));
        let mut one = || -> Result<Part> {
            let drawable = r.ptr(list + 8 * i)?.context("it is missing")?;
            // 0 is the .ydd itself, so it can stand for the .yft's
            let own = if yft.is_some() { 0 } else { r.ptr(drawable + 0x18)?.unwrap_or(0) };
            let skeleton = match skeletons.iter().position(|s| s.0 == own) {
                Some(s) => s,
                None => {
                    let s = if own == 0 { outside.take().context("it has no bones, and no .yft was given: a ped's bones are in the .yft next to it. A mod that changes a ped of GTA V often leaves it out: get that ped's own .yft out of GTA V and give it with --yft")? } else { yft::skeleton(&r, drawable)? };
                    bones += s.bones.len();
                    ensure!(bones <= MOST_BONES, "its models have more than {MOST_BONES} bones");
                    skeletons.push((own, s));
                    skeletons.len() - 1
                }
            };
            let shaders = yft::group(&r, drawable, &mut counts.names)?.unwrap_or_default();
            let [geometries, ..] = yft::levels(&r, drawable, Some(&skeletons[skeleton].1), shaders.len(), counts)?;
            // one that can't be read is a picture that isn't there, which is said later
            let root = ydr::dictionary_of(&r, drawable).ok().flatten().unwrap_or(0);
            let names = match root {
                0 => Vec::new(),
                _ => ytd::has(&data[..virt], root, shaders.iter().flat_map(|s| [colours(s), bumps(s), shine(s)]).flatten()),
            };
            Ok(Part { name: name.clone(), component, shaders, geometries, skeleton, inside: Inside { file: 0, root, names } })
        };
        let part = one().with_context(|| format!("model {i} ({name})"))?;
        out.parts.push(part);
    }
    out.skeletons = skeletons.into_iter().map(|s| s.1.bones).collect();
    Ok(out)
}

const EMPTY: &str = "it has nothing in its most detailed level";
const HATS: &str = "hats and glasses are not converted";

/// The parts that make up one ped: of each component the one in `wear`, else the one in `instead`, else the lowest
/// number, and what else was in the file. A ped that wears nothing of a component has a square inside its body there, which is left out too.
fn pick<'a>(ped: &'a Ped, wear: &[String], instead: &[&'a Part]) -> Result<(Vec<&'a Part>, Vec<(String, String)>)> {
    let mut left = Vec::new();
    let mut best: [Option<&Part>; COMPONENTS.len()] = Default::default();
    let mut others = Vec::new();
    let mut asked = [false; COMPONENTS.len()];
    for w in wear {
        let part = ped.parts.iter().find(|p| p.component.is_some() && p.name.eq_ignore_ascii_case(w)).with_context(|| {
            let names: Vec<&str> = ped.parts.iter().filter(|p| p.component.is_some()).map(|p| p.name.as_str()).collect();
            format!("the ped has no part {w} to wear: it has {}", if names.is_empty() { "none with the name of a ped's part".to_string() } else { names.join(", ") })
        })?;
        let (c, _) = part.component.unwrap();
        ensure!(!asked[c] || best[c].is_some_and(|b| b.name == part.name), "{} and {} are parts of the same kind: the ped wears one of them", best[c].map_or("", |b| &b.name), part.name);
        asked[c] = true;
        best[c] = Some(part);
    }
    let mut better = [false; COMPONENTS.len()];
    for &part in instead {
        if let Some((c, _)) = part.component.filter(|k| !asked[k.0]) {
            better[c] = true;
            best[c] = Some(part);
        }
    }
    for part in &ped.parts {
        match part.component {
            Some((c, _)) if asked[c] || better[c] => {}
            Some((c, n)) => {
                if best[c].and_then(|b| b.component).is_none_or(|b| n < b.1) {
                    best[c] = Some(part);
                }
            }
            None if triangles(part) == 0 => left.push((part.name.clone(), EMPTY.to_string())),
            None => others.push(part),
        }
    }
    let worn = |p: &Part| p.component.and_then(|c| best[c.0]);
    // the most triangles of a part that is there for nothing to be worn
    let nothing = if best.iter().flatten().any(|p| triangles(p) > 2) { 2 } else { 0 };
    if let Some(p) = (0..COMPONENTS.len()).filter(|&c| asked[c]).filter_map(|c| best[c]).find(|p| triangles(p) <= nothing) {
        bail!("{} has nothing to wear in it, it is empty or a placeholder: leave it out of --wear, or name another one", p.name);
    }
    left.extend(ped.parts.iter().filter_map(|p| {
        let b = worn(p)?;
        Some((p.name.clone(), match triangles(b) {
            n if b.name != p.name => format!("{} is {}", b.name, match b.component {
                _ if n > nothing => "used",
                Some((c, _)) if better[c] => "what goes with the other parts, and is empty",
                _ => "the first of its kind, and is empty",
            }),
            0 => EMPTY.to_string(),
            n if n <= nothing => format!("it is a placeholder of {n} triangle{}", if n == 1 { "" } else { "s" }),
            _ => return None,
        }))
    }));
    for b in best.iter_mut() {
        b.take_if(|p| triangles(p) <= nothing);
    }
    let mut out: Vec<&Part> = best.into_iter().flatten().collect();
    if out.is_empty() {
        // no name says what is what, so all of it is the ped
        out = others;
    } else {
        left.extend(others.into_iter().map(|p| (p.name.clone(), "its name is not one of a ped's parts".to_string())));
    }
    Ok((out, left))
}

/// What a part of the ped is made of, one or two for a placeholder: nothing is worn there.
fn triangles(p: &Part) -> usize {
    p.geometries.iter().map(|g| g.indices.len() / 3).sum()
}

/// The components in the order the clothes are put together in: the chest and the legs first.
const CHEST_FIRST: [usize; COMPONENTS.len()] = [3, 4, 0, 1, 2, 5, 6, 7, 8, 9, 10, 11];

/// The parts to give `pick` in the place of the lowest numbers: of each kind the lowest one that goes with the parts before
/// it by the `rules` of the ped's `.ymt`, and that has all of its pictures among `there` when that is known. A mod often
/// leaves `hair_000`, no hair, without one. A part of `wear` stays. When a kind has nothing that goes with the rest, it is
/// tried again with the next shirt, then with the next trousers. If that does not help either, the first try is worn, with
/// a note that says so.
fn instead<'a>(ped: &'a Ped, wear: &[String], there: Option<&[String]>, rules: &HashMap<(usize, usize), Clothes>) -> (Vec<&'a Part>, Option<String>) {
    let used = |p: &Part| p.geometries.iter().filter(|g| !g.indices.is_empty()).map(|g| g.shader).collect::<BTreeSet<usize>>();
    let has = |p: &Part| there.is_none_or(|there| used(p).into_iter().all(|s| colours(&p.shaders[s]).is_some_and(|t| p.inside.has(t) || texture_like(there.iter().map(String::as_str), t, None).is_some())));
    let asked: Vec<&Part> = ped.parts.iter().filter(|p| p.component.is_some() && wear.iter().any(|w| w.eq_ignore_ascii_case(&p.name))).collect();
    // of each kind that is not asked for: its parts, if there is something in them, and if their pictures are there
    let kinds: Vec<Vec<(&Part, bool, bool)>> = CHEST_FIRST
        .iter()
        .filter(|&&c| !asked.iter().any(|w| w.component.is_some_and(|k| k.0 == c)))
        .map(|&c| {
            let mut kind: Vec<_> = ped.parts.iter().filter(|p| p.component.is_some_and(|k| k.0 == c)).map(|p| (p, triangles(p) > 2, has(p))).collect();
            kind.sort_by_key(|p| p.0.component);
            kind
        })
        .filter(|kind| !kind.is_empty())
        .collect();
    let rule = |p: &Part| p.component.and_then(|k| rules.get(&k));
    // what is worn, `with` in the place of the lowest of its kind, and the first two that do not go together
    let dress = |with: Option<&'a Part>| {
        let (mut worn, mut out, mut clash) = (asked.clone(), Vec::new(), None);
        for kind in &kinds {
            let first = kind[0];
            let against = |p: &Part| worn.iter().copied().find(|w| rule(p).zip(rule(w)).is_some_and(|(p, w)| !p.goes_with(w)));
            let fits = |p: &Part| against(p).is_none();
            let find = |ok: &dyn Fn(&(&'a Part, bool, bool)) -> bool| kind.iter().find(|p| ok(p)).map(|p| p.0);
            let best = if let Some(with) = find(&|p| with.is_some_and(|w| std::ptr::eq(w, p.0))) {
                with
            } else if fits(first.0) && (!first.1 || first.2) {
                first.0
            } else {
                find(&|p| p.1 && fits(p.0) && p.2)
                    // nothing worn there
                    .or_else(|| find(&|p| !fits(first.0) && !p.1 && fits(p.0)))
                    .or_else(|| find(&|p| first.1 && p.1 && p.2))
                    .unwrap_or(first.0)
            };
            clash = clash.or_else(|| against(best).map(|w| (w, best)));
            if !std::ptr::eq(best, first.0) {
                out.push(best);
            }
            worn.push(best);
        }
        (out, clash)
    };
    let (out, clash) = dress(None);
    let Some((a, b)) = clash else { return (out, None) };
    let others = kinds.iter().filter(|kind| kind[0].0.component.is_some_and(|k| CHEST_FIRST[..2].contains(&k.0))).flatten().filter(|p| p.1 && p.2);
    match others.map(|p| dress(Some(p.0))).find(|d| d.1.is_none()) {
        Some((out, _)) => (out, None),
        None => (out, Some(format!("maybe its clothes: {} and {} are not made to be worn together, and nothing else was found that is: --wear names others", a.name, b.name))),
    }
}

/// What the ped's `.ymt` says of its clothes, or why it can't be used.
fn rules_of(ymt: Option<(&str, Result<Vec<u8>>)>) -> (HashMap<(usize, usize), Clothes>, Option<String>) {
    match ymt.map(|(path, d)| d.and_then(|d| crate::ymap::clothes(&d)).with_context(|| path.to_string())).transpose() {
        Ok(rules) => (rules.unwrap_or_default(), None),
        Err(e) => (HashMap::new(), Some(format!("maybe its clothes: what says which of them go together can't be read. {e:#}"))),
    }
}

/// The texture of a shader that has its colours.
fn colours(s: &Shader) -> Option<&str> {
    texture_for(s, "DiffuseSampler")
}

/// The texture of a shader that has its bumps, such as the folds of cloth.
fn bumps(s: &Shader) -> Option<&str> {
    texture_for(s, "BumpSampler")
}

/// The texture of a shader that says where it shines.
fn shine(s: &Shader) -> Option<&str> {
    texture_for(s, "SpecSampler")
}

fn texture_for<'a>(s: &'a Shader, sampler: &str) -> Option<&'a str> {
    s.textures.iter().rev().find(|t| t.0 == joaat(sampler)).map(|t| t.1.as_str())
}

fn join(to: &mut Mesh, mesh: Mesh) {
    let first = to.shape.vertices.len() as u32;
    to.shape.triangles.extend(mesh.shape.triangles.into_iter().map(|t| t.map(|v| first + v)));
    to.shape.vertices.extend(mesh.shape.vertices);
    to.bones.extend(mesh.bones);
}

/// A finished part.
struct Done {
    file: Vec<u8>,
    /// Where the body is.
    places: Vec<Place>,
    blank: usize,
    vertices: usize,
    triangles: usize,
    bones: usize,
    low: [f64; 3],
    high: [f64; 3],
}

/// A GTA VI file that says how long its first block is, and its two blocks.
fn blocks_of(file: &[u8]) -> Result<(usize, Vec<u8>)> {
    let (virt, d) = modpack::resource_file(file.to_vec());
    Ok((virt.context("it does not say how long its blocks are: write it with `vicerpf cat --loose`, not with `extract`")? as usize, d))
}

/// The most triangles of a body that is made to fit. With more it stays an error.
const MANY: usize = 1_000_000;

/// The body with as many triangles as a geometry can hold, and what to say when it had more.
fn fitted(mesh: Mesh) -> (Mesh, Option<String>) {
    let had = mesh.shape.triangles.len();
    if had > MANY || pedwrite::fits(&mesh.shape) {
        return (mesh, None);
    }
    let mut less = thin(&mesh, had.min(65_000), 65_000);
    while !pedwrite::fits(&less.shape) {
        // from what it has now: too many vertices can leave it with far fewer triangles than were asked for
        let most = (less.shape.triangles.len() * 9 / 10).min(65_000);
        let next = thin(&less, most, 65_000);
        if next.shape.triangles.len() == less.shape.triangles.len() {
            // it doesn't get smaller: writing it says what is too much
            return (mesh, None);
        }
        less = next;
    }
    let has = less.shape.triangles.len();
    (less, (has < had).then(|| format!("a little rougher than it was: it is more than a ped's part can hold, so it is made with {has} triangles and not its {had}")))
}

/// The most triangles of the body in each level of a ped's middle file, and in its file for far away. The heads, hands and
/// shoes of the game's own peds get lighter in these steps too. The file for close by has the whole body.
const MIDDLE: [usize; 2] = [20_000, 8_000];
const FAR: usize = 4_000;

/// The body for each of a ped's three files, in the order of `newped`'s levels: the middle one, close by and far away. Each
/// has a mesh for each of its levels. A body that no part can hold stays as it is, and writing it says what is too much.
fn by_distance(mesh: Mesh) -> [Vec<Mesh>; 3] {
    if !pedwrite::fits(&mesh.shape) {
        return [vec![mesh.clone()], vec![mesh.clone()], vec![mesh]];
    }
    let less = |mesh: &Mesh, most: usize| if mesh.shape.triangles.len() > most { thin(mesh, most, 65_000) } else { mesh.clone() };
    let one = less(&mesh, MIDDLE[0]);
    let two = less(&one, MIDDLE[1]);
    let far = less(&two, FAR);
    [vec![one, two], vec![mesh], vec![far]]
}

/// The donor's part with a mesh in one geometry of each level, and nothing in the others. The first of `meshes` goes in the
/// first level, and the last one in all the levels that are left.
fn fill(donor: &[u8], meshes: &[Mesh]) -> Result<Done> {
    let (virt, d) = blocks_of(donor)?;
    let mesh = meshes.first().context("no mesh to write")?;
    let d = &d[..];
    let places = pedwrite::places(d, virt)?;
    ensure!(meshes.iter().all(|m| !m.shape.triangles.is_empty()), "nothing of the ped is left to write");
    let middle = mesh.shape.vertices[0].position;
    let bone = mesh.bones[0].first().context("a vertex follows no bone")?.0;
    let (mut parts, mut to, mut levels) = (Vec::new(), Vec::new(), BTreeSet::new());
    for p in places {
        if levels.insert(p.level) {
            to.push(p);
            parts.push((p, meshes[(levels.len() - 1).min(meshes.len() - 1)].clone()));
        } else {
            parts.push((p, pedwrite::blank(bone, middle)));
        }
    }
    let (blocks, virt) = pedwrite::write(d, virt, &parts)?;
    // what the game would read has to be what was meant
    let read = model::drawables(&blocks, virt).context("it does not read back")?;
    let first = read.first().and_then(|d| d.geometries.first()).context("it does not read back: no geometry")?;
    ensure!(first.positions.len() == mesh.shape.vertices.len() && first.indices.len() == 3 * mesh.shape.triangles.len(), "it reads back with {} vertices and {} triangles, and {} and {} were written", first.positions.len(), first.indices.len() / 3, mesh.shape.vertices.len(), mesh.shape.triangles.len());
    let (low, high) = carwrite::bounds(mesh.shape.vertices.iter().map(|v| v.position));
    let far = first.positions.iter().zip(&mesh.shape.vertices).map(|(a, b)| (0..3).map(|i| (a[i] as f64 - b.position[i]).abs()).fold(0.0, f64::max)).fold(0.0, f64::max);
    ensure!(far < 0.001, "it reads back with a vertex {far:.4} m from where it was put");
    let bones: BTreeSet<u32> = mesh.bones.iter().flatten().map(|b| b.0).collect();
    Ok(Done { file: carwrite::to_sized(&blocks, virt), places: to, blank: parts.len() - levels.len(), vertices: mesh.shape.vertices.len(), triangles: mesh.shape.triangles.len(), bones: bones.len(), low, high })
}

/// A part with nothing in it, for what the donor ped wears besides the part the body went to. It follows `bone`, one that the
/// ped has.
fn empty(part: &[u8], bone: u32) -> Result<Vec<u8>> {
    let (virt, d) = blocks_of(part)?;
    let d = &d[..];
    let blanks: Vec<(Place, Mesh)> = pedwrite::places(d, virt)?.into_iter().map(|p| (p, pedwrite::blank(bone, [0.0; 3]))).collect();
    let (blocks, virt) = pedwrite::write(d, virt, &blanks)?;
    Ok(carwrite::to_sized(&blocks, virt))
}

/// The bones of a GTA VI skeleton file (`.zft`).
fn theirs(file: &[u8]) -> Result<Vec<Bone>> {
    // the bones are all in the first block, so a file that does not say where that ends will do
    let (virt, d) = modpack::resource_file(file.to_vec());
    let bones = model::drawables(&d, virt.map_or(d.len(), |v| v as usize))?.into_iter().map(|d| d.bones).find(|b| !b.is_empty());
    bones.context("it has no bones")
}

/// The parts of a ped by how much of a picture they are worth, as in `COMPONENTS`: the head, the clothes, the rest.
const ROOM: [usize; 12] = [0, 3, 4, 11, 2, 6, 1, 5, 8, 9, 10, 7];

/// The number of DXT3's format, which has 8 bytes of alpha before the colours of each block.
const BC2: u32 = 74;

/// The colours of blocks of DXT3, as blocks of DXT1. DXT1 has only 3 colours in a block that has its larger end second, so
/// the ends change places there.
fn bc2_colours(blocks: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(blocks.len() / 2);
    for b in blocks.chunks_exact(16) {
        let (one, two, which) = (&b[8..10], &b[10..12], u32::from_le_bytes([b[12], b[13], b[14], b[15]]));
        let (one, two, which) = match [one, two].map(|c| u16::from_le_bytes([c[0], c[1]])) {
            [a, b] if a > b => (one, two, which),
            [a, b] if a < b => (two, one, which ^ 0x5555_5555),
            _ => (one, two, 0),
        };
        out.extend([one, two, &which.to_le_bytes()].concat());
    }
    out
}

/// The picture of a texture of DXT3: its colours, and for each pixel how solid it is, from the first half of each block.
fn bc2(blocks: &[u8], w: u32, h: u32) -> Result<Image> {
    let mut image = texture::decode(71, w, h, &bc2_colours(blocks))?;
    let wide = w.div_ceil(4) as usize;
    for (i, p) in image.px.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % w as usize, i / w as usize);
        let at = 16 * (y / 4 * wide + x / 4) + y % 4 * 2 + x % 4 / 2;
        p[3] = blocks.get(at).map_or(255, |b| (b >> (x % 2 * 4) & 15) * 17);
    }
    Ok(image)
}

/// What GTA V's name of a ped's texture says: `hand_diff_000_a_lat` is for `hand_000`, and for the skin `lat`.
fn kind(name: &str) -> Option<(String, String)> {
    let n = name.to_ascii_lowercase();
    let parts: Vec<&str> = n.split('_').collect();
    let [c, "diff", number, letter, skin] = parts[..] else { return None };
    (COMPONENTS.contains(&c) && number.len() == 3 && letter.len() == 1).then(|| (format!("{c}_{number}"), skin.to_string()))
}

/// Which of the textures `names` is the one a model calls `wanted`. The game puts a ped's own choice in the place of the
/// last two parts of `hair_diff_000_a_uni`, its letter and who it is for, so a mod may have only `hair_diff_000_a_whi`.
/// `skin` is that of the ped's head: a texture for another skin, or one that isn't there, gives way to the one for this
/// skin, if there is one.
fn texture_like<'a>(names: impl Iterator<Item = &'a str> + Clone, wanted: &str, skin: Option<&str>) -> Option<usize> {
    let (of, own) = kind(wanted).unzip();
    let first = |skin: Option<&str>| {
        let like = names.clone().enumerate().filter(|(_, n)| kind(n).is_some_and(|k| Some(&k.0) == of.as_ref() && skin.is_none_or(|s| k.1 == s)));
        like.min_by_key(|(_, n)| n.to_ascii_lowercase()).map(|l| l.0)
    };
    let other = skin.filter(|s| own.as_deref().is_some_and(|o| o != ANY_SKIN && o != *s));
    other.and_then(|s| first(Some(s))).or_else(|| names.clone().position(|n| n.eq_ignore_ascii_case(wanted))).or_else(|| skin.and_then(|s| first(Some(s)))).or_else(|| first(None))
}

/// The skin of the head of the `parts`, by the name of its texture in `names`. None when that is for any skin.
fn skin_of<'a>(parts: &[&Part], names: impl Iterator<Item = &'a str> + Clone) -> Option<String> {
    let used = parts.iter().flat_map(|p| p.geometries.iter().filter(|g| !g.indices.is_empty()).filter_map(|g| colours(&p.shaders[g.shader])));
    let head = used.into_iter().find(|n| kind(n).is_some_and(|k| k.0.starts_with("head_")))?;
    let there = names.clone().nth(texture_like(names, head, None)?)?;
    kind(there).map(|k| k.1).filter(|s| s != ANY_SKIN)
}

/// The `parts` of a ped with one picture for all of them.
struct Joined {
    geometries: Vec<Vec<Geometry>>,
    picture: Image,
    /// What will look wrong in the picture, with why.
    wrong: Vec<String>,
    /// The bumps of the parts, in the same places. None when there are none.
    bumps: Option<Image>,
    /// Why some of the parts have no bumps.
    flat: Vec<String>,
    /// How rough the parts are, as a mask of the game, and why some have no shine.
    shine: Option<Image>,
    dull: Vec<String>,
}

/// `joined` without the bumps and the shine.
fn one_picture(parts: &[&Part], ytds: &[Vec<u8>], ydds: &[(String, Vec<u8>)]) -> Result<(Vec<Vec<Geometry>>, Image, Vec<String>)> {
    joined(parts, ytds, ydds, false).map(|j| (j.geometries, j.picture, j.wrong))
}

/// The textures inside the models of the `parts`, which are in the files `ydds`, that are `missing` elsewhere: names in lower
/// case. `room`: the most bytes they take together. A file is let go before the next one is opened.
fn own(parts: &[&Part], ydds: &[(String, Vec<u8>)], missing: &HashSet<String>, room: usize) -> Result<ytd::Kept> {
    let wanted = |n: &str| missing.contains(&n.to_ascii_lowercase());
    let mut roots: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for i in parts.iter().map(|p| &p.inside).filter(|i| i.names.iter().any(|n| wanted(n))) {
        roots.entry(i.file).or_default().insert(i.root);
    }
    let mut kept = ytd::Kept::new(room);
    for (file, roots) in roots {
        let Some((path, bytes)) = ydds.get(file) else { continue };
        let (v, p) = ytd::blocks(bytes)?;
        let roots: Vec<(usize, Option<String>)> = roots.into_iter().map(|r| (r, Some(path.clone()))).collect();
        let before = kept.bad.len();
        kept.add(&v, &p, &roots, wanted)?;
        // why a whole dictionary was left out is why each of its textures is not there
        let whole: Vec<String> = kept.bad[before..].iter().filter(|b| b.0 == *path).map(|b| b.1.clone()).collect();
        if let Some(why) = whole.first() {
            let names: BTreeSet<&String> = parts.iter().filter(|p| p.inside.file == file).flat_map(|p| &p.inside.names).filter(|n| wanted(n)).collect();
            for n in names {
                if !kept.has(n) {
                    kept.leave(n.clone(), why.clone());
                }
            }
        }
    }
    Ok(kept)
}

/// The geometries of the `parts` with their textures in one picture, those of the files `ytds`, and for one that isn't
/// there the one in its model, in `ydds`. `all`: their bumps and their shine too.
fn joined(parts: &[&Part], ytds: &[Vec<u8>], ydds: &[(String, Vec<u8>)], all: bool) -> Result<Joined> {
    let mut order: Vec<&&Part> = parts.iter().collect();
    order.sort_by_key(|p| p.component.map_or(ROOM.len(), |c| ROOM.iter().position(|&r| r == c.0).unwrap_or(ROOM.len())));
    let name = |part: &Part, g: &Geometry| colours(&part.shaders[g.shader]).map(str::to_ascii_lowercase);
    let mut names: Vec<Option<String>> = Vec::new();
    for part in order {
        for g in part.geometries.iter().filter(|g| !g.indices.is_empty()) {
            let n = name(part, g);
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    ensure!(names.len() <= pedpicture::MOST, "the ped has {} pictures, and up to {} fit in one", names.len(), pedpicture::MOST);
    let (mut there, mut bad) = (Vec::new(), Vec::new());
    for ytd in ytds {
        let (t, b) = textures(ytd)?;
        there.extend(t);
        bad.extend(b);
    }
    let skin = skin_of(parts, there.iter().map(|t| t.name.as_str()));
    let colour = |there: &[texture::Texture], n: &str| texture_like(there.iter().map(|t| t.name.as_str()), n, skin.as_deref());
    let same = |there: &[texture::Texture], n: &str| there.iter().position(|t| t.name.eq_ignore_ascii_case(n));
    let own = {
        let used = |which: fn(&Shader) -> Option<&str>| -> HashSet<String> { parts.iter().flat_map(|p| p.geometries.iter().filter(|g| !g.indices.is_empty()).filter_map(move |g| which(&p.shaders[g.shader]))).map(str::to_ascii_lowercase).collect() };
        let mut missing: HashSet<String> = used(colours).into_iter().filter(|n| colour(&there, n).is_none()).collect();
        if all {
            missing.extend(used(bumps).into_iter().chain(used(shine)).filter(|n| same(&there, n).is_none()));
        }
        own(parts, ydds, &missing, ytd::MOST_KEPT)?
    };
    // one that can't be read, and another model has one of its name that can
    let instead: Vec<String> = own.bad.iter().filter(|b| own.has(&b.0)).map(|(n, why)| format!("a texture inside the models is left out, and all parts that use its name got another one: {n}: {why}")).collect();
    // the ones in the .ytd files come first: those are what the game puts on a ped
    let in_ytds = there.len();
    there.extend(own.there);
    bad.extend(own.bad);
    let nor = if parts.iter().any(|p| p.inside.root != 0) { ", and the .ydd has none of that name that can be read" } else { "" };
    // the picture of the texture `n`, which is the one with the number `at`
    let image = |n: &str, at: Option<usize>| -> std::result::Result<Image, String> {
        let Some(t) = at.map(|i| &there[i]) else {
            return Err(bad.iter().find(|b| joaat(&b.0) == joaat(n)).map_or_else(|| format!("{n} is not in the .ytd{nor}"), |b| format!("{n}: {}", b.1)));
        };
        if t.width.saturating_mul(t.height) > ytd::MOST_PIXELS {
            return Err(format!("{n} is {} x {}, which is too large", t.width, t.height));
        }
        texture::level0(t).and_then(|l| if t.format.dxgi == BC2 { bc2(&l, t.width, t.height) } else { texture::pixels(t, &l) }).ok().filter(|i| i.kind == Px::Rgba8).ok_or(format!("{n} has a format (DXGI {}) that is not read as colours", t.format.dxgi))
    };
    let (mut pictures, mut grey) = (Vec::new(), Vec::new());
    for n in &names {
        let found = n.as_ref().ok_or("a geometry names no texture".to_string()).and_then(|n| image(n, colour(&there[..in_ytds], n).or_else(|| same(&there, n))));
        pictures.push(found.map_err(|why| grey.push(why)).ok());
    }
    ensure!(pictures.iter().any(Option::is_some), "none of the ped's textures is there: {}", grey.join(", "));
    // hair has a shader that leaves out what is see-through
    let mut mine: Vec<Vec<Geometry>> = parts.iter().map(|part| part.geometries.iter().filter(|g| !g.indices.is_empty()).cloned().collect()).collect();
    for (part, g) in parts.iter().zip(&mut mine).flat_map(|(part, all)| all.iter_mut().map(move |g| (part, g))).filter(|(part, g)| part.shaders[g.shader].bucket == CUT_OUT) {
        let image = names.iter().position(|n| *n == name(part, g)).and_then(|i| pictures[i].as_ref());
        if let Some(cut) = image.and_then(|i| pedhair::cut(g, i)) {
            *g = cut;
        }
    }
    let of: Vec<(&Geometry, usize)> = parts.iter().zip(&mine).flat_map(|(part, all)| all.iter().map(|g| (g, names.iter().position(|n| *n == name(part, g)).unwrap_or(0)))).collect();
    // what lies on the rest has a shader that is drawn after it: the sign on a cap in bucket 1, a badge or a tattoo in 2
    let over: Vec<u8> = parts.iter().zip(&mine).flat_map(|(part, all)| all.iter().map(|g| part.shaders[g.shader].bucket)).map(|b| if b <= 2 { b } else { 0 }).collect();
    pedpicture::lay(&mut pictures, &of, &over);
    let (plan, uvs) = pedpicture::plan(names.len(), &of)?;
    let picture = plan.draw(&pictures, pedpicture::GREY)?;
    // the other textures of the shaders, `which`, in one picture too. They have no letter and no skin, so each is there by
    // its name or not at all
    let others = |which: fn(&Shader) -> Option<&str>, change: fn(&mut Image), ground: [u8; 4]| -> Result<(Option<Image>, Vec<String>)> {
        let (mut found, mut gone) = (Vec::new(), Vec::new());
        for n in names.iter().filter(|_| all) {
            let whose = parts.iter().flat_map(|part| part.geometries.iter().filter(|g| !g.indices.is_empty() && name(part, g) == *n).map(|g| &part.shaders[g.shader]));
            let one = whose.into_iter().find_map(which).map(|t| image(t, same(&there, t)));
            let mut one = one.and_then(|i| i.map_err(|why| if !gone.contains(&why) { gone.push(why) }).ok());
            one.iter_mut().for_each(change);
            found.push(one);
        }
        let drawn = found.iter().any(Option::is_some).then(|| plan.draw(&found, ground)).transpose()?;
        Ok((drawn, gone))
    };
    let (bumps, flat) = others(bumps, pedpicture::directions, pedpicture::FLAT)?;
    let (shine, dull) = others(shine, pedpicture::roughness, pedpicture::ROUGH)?;
    let mut wrong: Vec<String> = grey.into_iter().map(|why| format!("grey in the picture: {why}")).collect();
    wrong.extend(parts.iter().map(|part| (part, part.geometries.iter().map(pedpicture::bad).sum::<usize>())).filter(|b| b.1 > 0).map(|(part, n)| format!("{n} corners of {} have no place in the picture, and got the one of a corner next to them", part.name)));
    wrong.extend(own.others.iter().map(|n| format!("different textures inside the models have the name {n}, and all parts that use it got the first one")));
    wrong.extend(instead);
    let mut uvs = uvs.into_iter();
    mine.iter_mut().flatten().for_each(|g| g.uvs = uvs.next());
    Ok(Joined { geometries: mine, picture, wrong, bumps, flat, shine, dull })
}

/// The body of the `parts` on the bones `to`, and the texture of each part. `geometries`: those of the parts with their
/// textures in one picture.
#[allow(clippy::type_complexity)]
fn worn(ped: &Ped, parts: &[&Part], geometries: Option<&[Vec<Geometry>]>, to: &[Bone]) -> Result<(Mesh, Vec<(String, String)>)> {
    let mut mesh = Mesh::default();
    let mut textures = Vec::new();
    let mut fits: HashMap<usize, Fit> = HashMap::new();
    for (i, part) in parts.iter().enumerate() {
        if let std::collections::hash_map::Entry::Vacant(e) = fits.entry(part.skeleton) {
            e.insert(Fit::new(&ped.skeletons[part.skeleton], to).with_context(|| part.name.clone())?);
        }
        let geometries: Vec<&Geometry> = geometries.map_or(&part.geometries, |g| &g[i]).iter().collect();
        join(&mut mesh, fits[&part.skeleton].mesh(&geometries).with_context(|| part.name.clone())?);
        let used: BTreeSet<usize> = geometries.iter().map(|g| g.shader).collect();
        textures.extend(used.into_iter().filter_map(|s| colours(&part.shaders[s])).map(|t| (part.name.clone(), t.to_string())));
    }
    Ok((mesh, textures))
}

/// What `gta5 addon-ped` is asked for.
pub struct Addon<'a> {
    /// The mods folder the peds go in when they are made.
    pub install: Option<&'a Path>,
    pub ped: &'a Path,
    pub pick: Option<&'a str>,
    /// Every ped of the mod.
    pub all: bool,
    /// The ped of the game it is built on. Without it the ped's name in the mod says which.
    pub to: Option<&'a str>,
    pub name: Option<&'a str>,
    pub wear: &'a [String],
    pub yft: Option<&'a Path>,
    pub ytd: Option<&'a Path>,
    pub game: &'a Path,
    pub out: &'a Path,
}

/// What the files of one ped have together, or the most they may have.
#[derive(Clone, Copy, Default)]
struct InAll {
    vertices: usize,
    corners: usize,
    bones: usize,
    /// What the names of the textures take.
    names: usize,
}

/// The most of a whole ped: the vertices and corners of 4 of the largest files, and 1024 bones for each of its files.
const MOST_IN_ALL: InAll = InAll { vertices: 12 << 20, corners: 40 << 20, bones: 512 << 10, names: 64 << 20 };

/// Reads the `.ydd` files of a ped, one or a file for each piece: a piece whose model has no name we know has its file's.
fn pieces(files: &[(String, Vec<u8>)], yft: Option<&[u8]>) -> Result<Ped> {
    pieces_up_to(files, yft, &MOST_IN_ALL)
}

fn pieces_up_to(files: &[(String, Vec<u8>)], yft: Option<&[u8]>, most: &InAll) -> Result<Ped> {
    let mut ped = Ped { parts: Vec::new(), skeletons: Vec::new() };
    let mut all = InAll::default();
    for (file, (path, bytes)) in files.iter().enumerate() {
        let mut counts = yft::Read::default();
        let mut one = read_counted(bytes, yft, &mut counts).with_context(|| path.clone())?;
        all.vertices += counts.vertices;
        all.corners += counts.corners;
        all.bones += one.skeletons.iter().map(Vec::len).sum::<usize>();
        all.names += counts.names;
        ensure!(all.vertices <= most.vertices && all.corners <= most.corners, "{path}: with it the pieces of the ped have more than {} vertices or {} triangles", most.vertices, most.corners / 3);
        ensure!(all.bones <= most.bones, "{path}: with it the pieces of the ped have more than {} bones", most.bones);
        ensure!(all.names <= most.names, "{path}: with it the texture names of the ped are longer than {} MB", most.names >> 20);
        if let ([part], Some(stem)) = (&mut one.parts[..], pedmod::stem(path, ".ydd")) {
            if let (None, Some(c)) = (part.component, component(&stem)) {
                (part.name, part.component) = (stem, Some(c));
            }
        }
        let first = ped.skeletons.len();
        ped.parts.extend(one.parts.into_iter().map(|p| Part { skeleton: first + p.skeleton, inside: Inside { file, ..p.inside }, ..p }));
        ped.skeletons.extend(one.skeletons);
    }
    Ok(ped)
}

/// The textures of a `.ytd`, and the name of each one that can't be read with why.
#[allow(clippy::type_complexity)]
fn textures(ytd: &[u8]) -> Result<(Vec<texture::Texture>, Vec<(String, String)>)> {
    let (v, p) = ytd::blocks(ytd)?;
    ensure!(u32_at(ytd, 4)? == ytd::YTD, "not a .ytd of GTA V Legacy (resource version {})", ytd::YTD);
    ytd::dictionary(&v, &p, 0)
}

/// The names of the textures in a `.ytd`, those that can't be read too.
fn textures_in(ytd: &[u8]) -> Result<Vec<String>> {
    let (there, bad) = textures(ytd)?;
    Ok(there.into_iter().map(|t| t.name).chain(bad.into_iter().map(|b| b.0)).collect())
}

/// Which of the texture files `ytds` the `parts` use. A ped of many pieces has a file for each texture, with its name.
fn textures_of(parts: &[&Part], ytds: &[String]) -> Vec<String> {
    let used: BTreeSet<String> = parts.iter().flat_map(|p| p.geometries.iter().filter_map(|g| colours(&p.shaders[g.shader]))).map(str::to_ascii_lowercase).collect();
    let stems: Vec<String> = ytds.iter().map(|t| pedmod::stem(t, ".ytd").unwrap_or_default()).collect();
    let skin = skin_of(parts, stems.iter().map(String::as_str));
    let others = parts.iter().flat_map(|p| p.geometries.iter().flat_map(|g| [bumps(&p.shaders[g.shader]), shine(&p.shaders[g.shader])])).flatten().filter_map(|t| stems.iter().position(|s| s.eq_ignore_ascii_case(t)));
    let there: BTreeSet<usize> = used.iter().filter_map(|u| texture_like(stems.iter().map(String::as_str), u, skin.as_deref())).chain(others).collect();
    there.into_iter().map(|i| ytds[i].clone()).collect()
}

/// `vicerpf gta5 addon-ped`: the ped of a mod as one more ped of the game, or with `all` each one that can be made.
pub fn addon(ctx: &crate::Ctx, a: &Addon) -> Result<()> {
    if !a.all || pedmod::is_ydd(a.ped) {
        add_one(ctx, a, &pedmod::Source::new(a.ped, a.pick)?)?;
        return crate::newped::finish(ctx, a.game, a.out, a.install);
    }
    // a wrong --to is wrong for every ped
    a.to.map_or(Ok(()), |to| crate::newped::has_donor(ctx, a.game, to))?;
    let All { n, kept, failed } = add_all(a, |s| add_one(ctx, a, s))?;
    if ctx.json {
        let failed: Vec<_> = failed.iter().map(|(n, why)| json!({ "name": n, "why": why })).collect();
        crate::emit(&mut std::io::stdout(), json!({ "made": n - failed.len() - kept.len(), "kept": kept, "failed": failed }))?;
    } else {
        failed.iter().for_each(|(n, why)| eprintln!("{n} was not made: {why}"));
        if !kept.is_empty() {
            eprintln!("already in {} and left as they are: {}. To make them again, make all your peds in a new folder. If one of these names is a ped of another mod, take this one with --pick and give it a --name", a.out.display(), kept.join(", "));
        }
    }
    if failed.len() < n {
        crate::newped::finish(ctx, a.game, a.out, a.install)?;
    }
    ensure!(failed.is_empty(), "{} of the {n} peds of {} could not be made", failed.len(), a.ped.display());
    Ok(())
}

/// What `--all` did with the `n` peds of a mod.
#[derive(Debug)]
struct All {
    n: usize,
    /// The ones the folder had already.
    kept: Vec<String>,
    /// The ones that were not made, and why.
    failed: Vec<(String, String)>,
}

/// Makes every ped of the mod with `make`, but the ones that are in the folder already.
fn add_all(a: &Addon, mut make: impl FnMut(&pedmod::Source) -> Result<()>) -> Result<All> {
    let found = pedmod::every(a.ped)?;
    let n = found.len();
    // the mod can be read again for each of them
    ensure!(n <= MOST_PEDS, "{} has {n} peds, and --all takes {MOST_PEDS} at most: take the ones you want with --pick", a.ped.display());
    // what is wrong with the folder is wrong for every ped
    let there = crate::newped::ready(a.game, a.out)?;
    let (mut names, mut kept, mut failed) = (BTreeSet::new(), Vec::new(), Vec::new());
    let (mut read, mut ahead) = (0, pedmod::Ahead::default());
    for (i, ped) in found.iter().enumerate() {
        let (name, at) = (ped.name.clone(), pedmod::at(ped));
        let made = if names.contains(&name) {
            Err(anyhow::anyhow!("the mod has another ped of this name: take this one with --pick \"{at}\" and give it a --name"))
        } else if there.contains(&name) {
            kept.push(name.clone());
            Ok(())
        } else if let Err(e) = crate::newped::check_name(&name) {
            Err(e.context(format!("take this one with --pick \"{at}\" and give it a --name")))
        } else {
            if i >= read {
                // the last ones are let go first
                drop(std::mem::take(&mut ahead));
                let (n, files) = pedmod::ahead(a.ped, &found[i..], |f| !there.contains(&f.name));
                (read, ahead) = (i + n, files);
            }
            pedmod::Source::of(a.ped, ped.clone(), ahead.clone()).and_then(|s| make(&s))
        };
        match made {
            Ok(()) => { names.insert(name); }
            Err(e) => failed.push((name, format!("{e:#}"))),
        }
    }
    Ok(All { n, kept, failed })
}

/// The ped of the game a ped of this name in the mod is built on. GTA V says man or woman in the second part of the names of
/// its street peds, gangs, staff and online peds: `a_f_y_beach_01` is a woman. Any other name doesn't tell.
fn base(name: &str) -> &'static str {
    let mut parts = name.split('_');
    match (parts.next(), parts.next()) {
        (Some("a" | "g" | "s" | "u" | "mp"), Some("f")) => "a_f_y_aa_genpop_casual_mixed_mid_00",
        _ => "cs_ricardo_diaz",
    }
}

/// A GTA V ped as one more ped of the game: its body on the bones and in the pieces of the ped `to`, under its own name.
fn add_one(ctx: &crate::Ctx, a: &Addon, source: &pedmod::Source) -> Result<()> {
    let load = |p: &Path| std::fs::read(p).with_context(|| p.display().to_string());
    let of = &source.ped;
    let name = a.name.unwrap_or(&of.name);
    crate::newped::check_name(name).context("give one with --name")?;
    let mut files = source.load(&of.ydds.iter().chain(&of.yft).cloned().collect::<Vec<_>>())?;
    let mut near = files.split_off(of.ydds.len()).into_iter();
    let bones = of.yft.as_ref().and_then(|_| near.next());
    let yft = a.yft.map(load).transpose()?.or(bones);
    // on its own: the ped can do without it
    let ymt = of.ymt.as_ref().map(|name| (name.as_str(), source.load(std::slice::from_ref(name)).map(|files| files.concat())));
    let (rules, no_rules) = rules_of(ymt);
    let ydds: Vec<(String, Vec<u8>)> = of.ydds.iter().cloned().zip(files).collect();
    let ped = pieces(&ydds, yft.as_deref())?;
    // what is asked for has to be there, whatever else is wrong
    pick(&ped, a.wear, &[])?;
    // a ped of many pieces has a file for each texture, any other ped has one with all of them
    let one = match a.ytd {
        Some(p) => Some((p.display().to_string(), vec![load(p)?])),
        None if of.pieces || of.ytds.is_empty() => None,
        None => Some((of.ytds.join(", "), source.load(&of.ytds)?)),
    };
    let there = match &one {
        Some((whose, ytds)) => ytds.iter().map(|t| textures_in(t)).collect::<Result<Vec<_>>>().with_context(|| whose.clone())?.concat(),
        None => of.ytds.iter().filter_map(|t| pedmod::stem(t, ".ytd")).collect(),
    };
    let (others, clash) = instead(&ped, a.wear, Some(&there), &rules);
    let (parts, mut left) = pick(&ped, a.wear, &others)?;
    left.extend(of.hats.iter().map(|h| (h.clone(), HATS.to_string())));
    let (whose, ytds) = match one {
        Some(o) => o,
        None => {
            let names = if of.pieces { textures_of(&parts, &of.ytds) } else { of.ytds.clone() };
            ensure!(!names.is_empty() || parts.iter().any(|p| !p.inside.names.is_empty()), "{} has no .ytd with its textures{}: give one with --ytd", of.name, if of.pieces { ", which has the texture's name for a ped of many pieces" } else { " next to its .ydd" });
            (if names.is_empty() { of.ydds.join(", ") } else { names.join(", ") }, source.load(&names)?)
        }
    };
    let Joined { geometries, picture, mut wrong, bumps, flat, shine, dull } = joined(&parts, &ytds, &ydds, true).context(whose)?;
    drop(ydds);
    if !flat.is_empty() {
        wrong.push(format!("smooth, with no bumps: {}", flat.join(", ")));
    }
    if !dull.is_empty() {
        wrong.push(format!("dull, with no shine: {}", dull.join(", ")));
    }
    let to = a.to.unwrap_or_else(|| base(&of.name));
    let wrong = wrong.into_iter().chain(no_yft(yft.as_deref())).chain(no_rules).chain(clash);
    let mut notes = vec![format!("made from {}, with the bones, walk and voice of {to}{}", of.ydds[0], if a.to.is_none() { ": --to takes another ped" } else { "" })];
    notes.extend(wrong.map(|why| format!("will look wrong: {why}")));
    notes.extend(left_out(&left));
    let notes = RefCell::new(notes);
    let make = |skeleton: &[u8], pieces: &[Vec<u8>]| -> Result<Vec<Vec<u8>>> {
        let (mesh, rougher) = fitted(worn(&ped, &parts, Some(&geometries), &theirs(skeleton)?)?.0);
        notes.borrow_mut().extend(rougher);
        pieces.iter().zip(by_distance(mesh)).map(|(p, meshes)| Ok(fill(p, &meshes)?.file)).collect()
    };
    let made = crate::newped::Body::Made(&make);
    let picture = Some(pedpicture::png(&picture)?);
    let bumps = bumps.map(|b| texture::one_level(&b, texture::BC5)).transpose()?;
    let shine = shine.map(|s| texture::one_level(&s, texture::BC1)).transpose()?;
    crate::newped::copy(ctx, &crate::newped::Copy { game: a.game, donor: to, name, out: a.out, body: Some(made), picture, bumps, shine, notes: &notes })
}

/// What to say of a ped without a `.yft`: its vertices count in the bones of that, and the `.ydd` can have them in another order.
fn no_yft(yft: Option<&[u8]>) -> Option<String> {
    yft.is_none().then(|| "maybe all of it: no .yft was found, so it is on the bones in its .ydd, and those can be in another order. Give the ped's .yft with --yft".into())
}

/// The parts of a ped that are left out, a line for each reason.
fn left_out(left: &[(String, String)]) -> Vec<String> {
    let whys: BTreeSet<&str> = left.iter().map(|l| l.1.as_str()).collect();
    whys.into_iter().map(|w| format!("left out, {w}: {}", left.iter().filter(|l| l.1 == w).map(|l| l.0.as_str()).collect::<Vec<_>>().join(", "))).collect()
}

/// `vicerpf gta5 ped`: writes the part, and says which textures it needs and what was left out. `picture` is the PNG to
/// write its textures to, and the `.ytd` they come from when it is not the one next to the `.ydd`.
#[allow(clippy::too_many_arguments)]
pub fn print(ydd: &Path, yft: Option<&Path>, donor: &Path, skeleton: &Path, emptied: &[PathBuf], picture: Option<(&Path, Option<&Path>)>, out: &Path, json: bool) -> Result<()> {
    let load = |p: &Path| std::fs::read(p).with_context(|| p.display().to_string());
    ensure!(!out.exists(), "{} is there already: give another file", out.display());
    let near = ydd.with_extension("yft");
    let yft = yft.map(Path::to_path_buf).or_else(|| near.exists().then_some(near)).map(|p| load(&p)).transpose()?;
    let ydds = [(ydd.display().to_string(), load(ydd)?)];
    let ped = read(&ydds[0].1, yft.as_deref()).with_context(|| ydds[0].0.clone())?;
    let to = theirs(&load(skeleton)?).with_context(|| skeleton.display().to_string())?;
    let near = ydd.with_extension("ymt");
    let named = near.display().to_string();
    let (rules, no_rules) = rules_of(near.exists().then(|| (named.as_str(), std::fs::read(&near).map_err(Into::into))));
    let (others, clash) = instead(&ped, &[], None, &rules);
    let (parts, left) = pick(&ped, &[], &others)?;
    let joined = picture.map(|(to, ytd)| {
        let beside = ydd.with_extension("ytd");
        // a model with its textures inside may have no .ytd
        let (whose, ytds) = match ytd {
            None if !beside.exists() && parts.iter().any(|p| !p.inside.names.is_empty()) => (ydd, Vec::new()),
            _ => (ytd.unwrap_or(&beside), vec![load(ytd.unwrap_or(&beside))?]),
        };
        let (geometries, image, wrong) = one_picture(&parts, &ytds, &ydds).with_context(|| whose.display().to_string())?;
        anyhow::Ok((to, geometries, pedpicture::png(&image)?, wrong))
    });
    let joined = joined.transpose()?;
    let (mesh, textures) = worn(&ped, &parts, joined.as_ref().map(|j| &j.1[..]), &to)?;
    let (mesh, rougher) = fitted(mesh);
    let done = fill(&load(donor)?, std::slice::from_ref(&mesh)).with_context(|| donor.display().to_string())?;
    let pictures: BTreeSet<&str> = textures.iter().map(|t| t.1.as_str()).collect();
    let mut wrong: Vec<String> = match &joined {
        Some(j) => j.3.clone(),
        None => (pictures.len() > 1).then(|| format!("its parts have {} different textures, and all of it goes in one place that takes one: --picture puts them in one", pictures.len())).into_iter().collect(),
    };
    wrong.extend(no_yft(yft.as_deref()).into_iter().chain(no_rules).chain(clash));
    let bone = mesh.bones[0][0].0;
    let others: Vec<(PathBuf, Vec<u8>)> = emptied
        .iter()
        .map(|p| Ok((out.with_file_name(p.file_name().context("a part to empty needs a file name")?), empty(&load(p)?, bone).with_context(|| p.display().to_string())?)))
        .collect::<Result<_>>()?;
    let mut files = vec![(out, done.file.clone())];
    files.extend(others.iter().map(|(p, d)| (p.as_path(), d.clone())));
    files.extend(joined.iter().map(|j| (j.0, j.2.clone())));
    ydr::write_new(&files)?;
    if json {
        let value = json!({
            "path": out.display().to_string(),
            "bytes": done.file.len(),
            "parts": parts.iter().map(|p| &p.name).collect::<Vec<_>>(),
            "geometries": done.places.iter().map(|p| format!("{}-{}-{}", p.level, p.model, p.geometry)).collect::<Vec<_>>(),
            "blank": done.blank,
            "emptied": others.iter().map(|(p, _)| p.display().to_string()).collect::<Vec<_>>(),
            "vertices": done.vertices,
            "triangles": done.triangles,
            "bones": done.bones,
            "low": done.low,
            "high": done.high,
            "textures": textures.iter().map(|(p, t)| json!({"part": p, "texture": t})).collect::<Vec<_>>(),
            "picture": joined.as_ref().map(|j| j.0.display().to_string()),
            "will_look_wrong": wrong,
            "rougher": rougher,
            "left_out": left.iter().map(|(n, w)| json!({"name": n, "why": w})).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    println!("{}  {} bytes", out.display(), done.file.len());
    println!("  {}: {} vertices, {} triangles, {} bones, {:.2} m tall", parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", "), done.vertices, done.triangles, done.bones, done.high[2] - done.low[2]);
    textures.iter().for_each(|(p, t)| println!("  texture of {p}: {t}"));
    others.iter().for_each(|(p, _)| println!("  emptied: {}", p.display()));
    joined.iter().for_each(|j| println!("  picture: {}", j.0.display()));
    wrong.iter().for_each(|l| println!("will look wrong: {l}"));
    rougher.iter().for_each(|l| println!("{l}"));
    left_out(&left).iter().for_each(|l| println!("{l}"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pedfit::tests::{bones, person};
    use crate::pedwrite::tests::{part, VIRT};
    use crate::thin::tests::sheet;
    use crate::ydr::tests::{add, floats, ptr, put};
    use crate::yft::tests::{level_of, shaders, triangle};

    /// Gives `drawable` the bones of the person of `pedfit`, each straight at its place.
    fn skeleton(v: &mut Vec<u8>, drawable: usize) {
        skeleton_of(v, drawable, &person(false, 1.0, 0.3, 0.0));
    }

    fn skeleton_of(v: &mut Vec<u8>, drawable: usize, person: &[(String, [f64; 3])]) {
        let mut all = Vec::new();
        for (i, (name, at)) in person.iter().enumerate() {
            let name = add(v, format!("{name}\0").as_bytes());
            let mut b = [0; 0x50];
            put(&mut b, 0, &floats(&[0.0, 0.0, 0.0, 1.0]));
            put(&mut b, 0x10, &floats(&at.map(|c| c as f32)));
            put(&mut b, 0x20, &floats(&[1.0; 3]));
            put(&mut b, 0x32, &(-1i16).to_le_bytes());
            put(&mut b, 0x38, &ptr(name));
            put(&mut b, 0x44, &(i as u16).to_le_bytes());
            all.extend(b);
        }
        let all = add(v, &all);
        let s = add(v, &[0; 0x60]);
        put(v, s + 0x20, &ptr(all));
        put(v, s + 0x5E, &(person.len() as u16).to_le_bytes());
        put(v, drawable + 0x18, &ptr(s));
    }

    /// A `.ydd` made here: a model of one triangle for each name, a quarter of it on the root and the rest on the head.
    /// The names with a `*` have the bones too.
    fn made(names: &[&str]) -> Vec<u8> {
        let mut v = vec![0u8; 0x60];
        let head = person(false, 1.0, 0.3, 0.0).iter().position(|b| b.0 == "SKEL_Head").unwrap() as u16;
        let drawables: Vec<usize> = names.iter().map(|name| {
            let d = add(&mut v, &[0; 0xB0]);
            put(&mut v, d + 0x70, &floats(&[60.0, 120.0, 250.0, 9998.0]));
            shaders(&mut v, d, &[&format!("{}_skin", name.trim_end_matches('*'))]);
            if name.ends_with('*') {
                skeleton(&mut v, d);
            }
            let g = triangle(&mut v, Some(([[192, 63, 0, 0], [1, 0, 0, 0]], &[0, head])));
            level_of(&mut v, d, 0, &[(g, 0, 0x100)]);
            d
        }).collect();
        let list = add(&mut v, &drawables.iter().flat_map(|&d| ptr(d)).collect::<Vec<u8>>());
        let hashes = add(&mut v, &names.iter().flat_map(|n| joaat(n.trim_end_matches('*')).to_le_bytes()).collect::<Vec<u8>>());
        put(&mut v, 0x18, &1u32.to_le_bytes());
        put(&mut v, 0x20, &ptr(hashes));
        put(&mut v, 0x30, &ptr(list));
        for o in [0x28, 0x38] {
            put(&mut v, o, &(names.len() as u16).to_le_bytes());
        }
        v
    }

    fn file(names: &[&str]) -> Vec<u8> {
        ytd::resource(YDD, made(names), Vec::new())
    }

    /// The head gets the first and largest place, a texture that isn't in the `.ytd` is grey and said, each geometry keeps its
    /// triangles, and a ped with none of its textures is refused.
    #[test]
    fn the_textures_of_the_parts_become_one_picture() {
        let ped = read(&file(&["uppr_000_r*", "head_000_r*", "feet_000_u*"]), None).unwrap();
        let parts: Vec<&Part> = ped.parts.iter().collect();
        let argb = |n: &'static str, bgra: [u8; 4]| -> ytd::tests::Made<'static> { (n, 4, 4, &[21, 0, 0, 0], 1, bgra.repeat(16)) };
        let image = ytd::tests::ytd(&[argb("UPPR_000_R_skin", [0, 0, 200, 255]), argb("head_000_r_skin", [0, 180, 0, 255])]);
        let (geometries, picture, wrong) = one_picture(&parts, &[image], &[]).unwrap();
        assert_eq!(wrong, ["grey in the picture: feet_000_u_skin is not in the .ytd"]);
        let color = |i: usize| {
            let part = parts.iter().position(|p| p.name.starts_with(["uppr", "head", "feet"][i])).unwrap();
            let g = &geometries[part][0];
            assert_eq!(g.indices, parts[part].geometries[0].indices);
            let [u, v] = g.uvs.as_ref().unwrap()[0];
            let at = (v * picture.height as f32) as usize * picture.width as usize + (u * picture.width as f32) as usize;
            picture.px[4 * at..4 * at + 3].to_vec()
        };
        assert_eq!((color(0), color(1)), (vec![200, 0, 0], vec![0, 180, 0]));
        let c = color(2);
        assert!(c[0] == c[1] && c[1] == c[2], "{c:?}");
        assert_eq!(&picture.px[..4], [0, 180, 0, 255]);

        let other = ytd::tests::ytd(&[argb("other", [1, 2, 3, 255])]);
        assert!(one_picture(&parts, &[other], &[]).err().unwrap().to_string().contains("none of the ped's textures is there"));

        // one picture holds as many as fit, and one more is an error, not a ped with a part missing
        let names: Vec<String> = (0..=pedpicture::MOST).map(|i| format!("uppr_{i:03}_u*")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let first = ytd::tests::ytd(&[argb("uppr_000_u_skin", [0, 0, 200, 255])]);
        for (n, fits) in [(pedpicture::MOST, true), (pedpicture::MOST + 1, false)] {
            let ped = read(&file(&names[..n]), None).unwrap();
            let done = one_picture(&ped.parts.iter().collect::<Vec<_>>(), std::slice::from_ref(&first), &[]);
            assert_eq!(done.as_ref().err().map(|e| e.to_string()), (!fits).then(|| format!("the ped has {n} pictures, and up to {} fit in one", pedpicture::MOST)));
        }
    }

    /// A `.ydd` made here like `file`, with the `textures` in a dictionary inside its models of these numbers.
    fn with_textures(names: &[&str], inside: &[(usize, Vec<ytd::tests::Made>)]) -> Vec<u8> {
        let (mut v, mut p) = (made(names), Vec::new());
        for (model, textures) in inside {
            let (d, pixels) = ytd::blocks(&ytd::tests::ytd(textures)).unwrap();
            let root = add(&mut v, &d);
            let mut moved = |at: usize, by: usize| {
                let to = u64::from_le_bytes(v[root + at..root + at + 8].try_into().unwrap()) + by as u64;
                put(&mut v, root + at, &to.to_le_bytes());
            };
            moved(0x30, root);
            for i in 0..textures.len() {
                let t = 0x40 + 8 * textures.len() + 0x90 * i;
                moved(0x40 + 8 * i, root);
                moved(t + 0x28, root);
                moved(t + 0x70, p.len());
            }
            p.extend(pixels);
            let r = R { d: &v, virt: v.len() };
            let drawable = r.ptr(r.ptr(0x30).unwrap().unwrap() + 8 * model).unwrap().unwrap();
            let group = r.ptr(drawable + 0x10).unwrap().unwrap();
            put(&mut v, group + 8, &ptr(root));
        }
        ytd::resource(YDD, v, p)
    }

    /// A texture inside a model is used when the `.ytd` files don't have it, and one they have stays as it was.
    #[test]
    fn the_textures_inside_the_models_are_used() {
        let argb = |n: &'static str, bgra: [u8; 4]| -> ytd::tests::Made<'static> { (n, 4, 4, &[21, 0, 0, 0], 1, bgra.repeat(16)) };
        let names = ["uppr_000_u*", "head_000_u*"];
        let (red, green, blue) = ([0, 0, 200, 255], [0, 180, 0, 255], [160, 0, 0, 255]);
        let open = |inside: &[(usize, Vec<ytd::tests::Made>)]| {
            let ydds = vec![("man.ydd".to_string(), with_textures(&names, inside))];
            let mut ped = pieces(&ydds, None).unwrap();
            ped.parts[0].shaders[0].textures.push((joaat("BumpSampler"), "uppr_normal_000".into()));
            (ydds, ped)
        };
        let has = |i: &Image, rgb: [u8; 3]| i.px.as_chunks::<4>().0.iter().any(|p| p[..3] == rgb);
        let head = || ytd::tests::ytd(&[argb("head_000_u_skin", green)]);

        // each model has its own, and one no shader uses is left alone
        let (ydds, ped) = open(&[(0, vec![argb("UPPR_000_u_skin", red), argb("other", [9, 9, 9, 255])]), (1, vec![argb("head_000_u_skin", blue)])]);
        assert_eq!(ped.parts.iter().map(|p| p.inside.names.clone()).collect::<Vec<_>>(), [["uppr_000_u_skin"], ["head_000_u_skin"]]);
        let parts: Vec<&Part> = ped.parts.iter().collect();
        let j = joined(&parts, &[], &ydds, true).unwrap();
        assert_eq!((j.wrong, j.flat), (vec![], vec!["uppr_normal_000 is not in the .ytd, and the .ydd has none of that name that can be read".to_string()]));
        assert!(has(&j.picture, [200, 0, 0]) && has(&j.picture, [0, 0, 160]));
        // the .ytd comes first
        let j = joined(&parts, &[head()], &ydds, true).unwrap();
        assert!(j.wrong.is_empty() && has(&j.picture, [200, 0, 0]) && has(&j.picture, [0, 180, 0]) && !has(&j.picture, [0, 0, 160]));
        // a part with its own picture doesn't give way to another
        let clothes = pieces(&[("man.ydd".into(), with_textures(&["hair_000_u*", "hair_001_u*"], &[(0, vec![argb("hair_000_u_skin", red)])]))], None).unwrap();
        assert!(instead(&clothes, &[], Some(&["hair_001_u_skin".to_string()]), &rules_of(None).0).0.is_empty());

        // the second of two files
        let second = vec![("head_000_u.ydd".to_string(), file(&["head_000_u*"])), ("uppr_000_u.ydd".to_string(), with_textures(&["uppr_000_u*"], &[(0, vec![argb("uppr_000_u_skin", red)])]))];
        let two = pieces(&second, None).unwrap();
        let j = joined(&two.parts.iter().collect::<Vec<_>>(), &[head()], &second, true).unwrap();
        assert!(j.wrong.is_empty() && has(&j.picture, [200, 0, 0]) && has(&j.picture, [0, 180, 0]));

        // the bumps too, also when only they are inside
        let (ydds, mut ped) = open(&[(0, vec![argb("uppr_normal_000", [250, 60, 200, 255])])]);
        ped.parts[0].inside.names.push("uppr_normal_000".into());
        let all = ytd::tests::ytd(&[argb("uppr_000_u_skin", red), argb("head_000_u_skin", green)]);
        let j = joined(&ped.parts.iter().collect::<Vec<_>>(), &[all], &ydds, true).unwrap();
        assert!(j.wrong.is_empty() && j.flat.is_empty() && has(&j.bumps.unwrap(), [200, 60, 250]));

        // two models with a texture of one name: the same picture is fine, another one is said, in one file and in two
        let one = |bgra: [u8; 4]| vec![argb("shared", bgra)];
        for (other, said) in [(red, false), (blue, true)] {
            let together = vec![("man.ydd".to_string(), with_textures(&names, &[(0, one(red)), (1, one(other))]))];
            let apart = vec![("head_000_u.ydd".to_string(), with_textures(&["head_000_u*"], &[(0, one(red))])), ("uppr_000_u.ydd".to_string(), with_textures(&["uppr_000_u*"], &[(0, one(other))]))];
            for ydds in [together, apart] {
                let mut ped = pieces(&ydds, None).unwrap();
                for part in &mut ped.parts {
                    part.shaders[0].textures.push((joaat("BumpSampler"), "Shared".into()));
                    part.inside.names.push("Shared".into());
                }
                let all = ytd::tests::ytd(&[argb("uppr_000_u_skin", red), argb("head_000_u_skin", green)]);
                let j = joined(&ped.parts.iter().collect::<Vec<_>>(), &[all], &ydds, true).unwrap();
                let line = "different textures inside the models have the name shared, and all parts that use it got the first one".to_string();
                assert_eq!((j.wrong, j.flat), (if said { vec![line] } else { vec![] }, vec![]));
            }
        }

        // the first of a name can't be read, or the second: the other one is used, and that is said once
        let odd = |n: &'static str| -> ytd::tests::Made<'static> { (n, 4, 4, b"ATI2", 1, vec![0; 64]) };
        let line = "a texture inside the models is left out, and all parts that use its name got another one: head_000_u_skin: format ATI2 is not converted yet";
        for first in [true, false] {
            let ydds: Vec<(String, Vec<u8>)> = (0..4).map(|i| (format!("{i}.ydd"), with_textures(&["head_000_u*"], &[(0, vec![if (i == 0) == first { odd("head_000_u_skin") } else { argb("head_000_u_skin", blue) }])]))).collect();
            let ped = pieces(&ydds, None).unwrap();
            let j = joined(&ped.parts.iter().collect::<Vec<_>>(), &[], &ydds, true).unwrap();
            assert!(j.wrong == [line] && has(&j.picture, [0, 0, 160]), "{:?}", j.wrong);
        }
        // one reason for each name, however many there are
        let ydds: Vec<(String, Vec<u8>)> = (0..3).map(|i| (format!("{i}.ydd"), with_textures(&["head_000_u*"], &[(0, vec![odd("head_000_u_skin"), odd("HEAD_000_u_skin")])]))).collect();
        let ped = pieces(&ydds, None).unwrap();
        let kept = own(&ped.parts.iter().collect::<Vec<_>>(), &ydds, &HashSet::from(["head_000_u_skin".to_string()]), ytd::MOST_KEPT).unwrap();
        assert_eq!((kept.there.len(), kept.bad), (0, vec![("head_000_u_skin".to_string(), "format ATI2 is not converted yet".to_string())]));

        // the same missing name in many files is kept once, one nobody misses isn't, and there is one limit for all files
        let many: Vec<(String, Vec<u8>)> = (0..20).map(|i| (format!("{i}.ydd"), with_textures(&["head_000_u*"], &[(0, vec![argb("head_000_u_skin", blue), argb("other", red)])]))).collect();
        let ped = pieces(&many, None).unwrap();
        let parts: Vec<&Part> = ped.parts.iter().collect();
        let missing = HashSet::from(["head_000_u_skin".to_string()]);
        let kept = own(&parts, &many, &missing, ytd::MOST_KEPT).unwrap();
        assert_eq!((kept.there.len(), kept.bad.len(), kept.others.len()), (1, 0, 0));
        let size = kept.there[0].data.len();
        assert_eq!(own(&parts, &many, &missing, size).unwrap().there.len(), 1);
        let none = own(&parts, &many[..1], &missing, size - 1).unwrap();
        assert_eq!((none.there.len(), none.bad), (0, vec![("head_000_u_skin".to_string(), "the textures inside the models of the ped are too large together".to_string())]));
        assert!(own(&parts, &many, &HashSet::new(), ytd::MOST_KEPT).unwrap().there.is_empty());

        // a dictionary that is broken, or not where it should be, leaves the part grey
        let good = with_textures(&names, &[(0, vec![argb("uppr_000_u_skin", red)])]);
        let (v, p) = ytd::blocks(&good).unwrap();
        let r = R { d: &v, virt: v.len() };
        let group = r.ptr(r.ptr(r.ptr(0x30).unwrap().unwrap()).unwrap().unwrap() + 0x10).unwrap().unwrap();
        let root = r.ptr(group + 8).unwrap().unwrap();
        for (at, to) in [(group + 8, 0x5FFF_0000u64), (group + 8, 0x1234), (root + 0x30, 0x5FFF_0000)] {
            let mut v = v.clone();
            put(&mut v, at, &to.to_le_bytes());
            let ydds = vec![("man.ydd".to_string(), ytd::resource(YDD, v, p.clone()))];
            let ped = pieces(&ydds, None).unwrap();
            let j = joined(&ped.parts.iter().collect::<Vec<_>>(), &[head()], &ydds, true).unwrap();
            assert!(j.wrong.len() == 1 && j.wrong[0].starts_with("grey in the picture: uppr_000_u_skin is not in the .ytd"), "{:?}", j.wrong);
        }
    }

    /// The bumps go to the places of the colours, a part without them is smooth, and a ped with none has no such picture.
    #[test]
    fn the_bumps_go_where_the_colours_are() {
        let mut ped = read(&file(&["uppr_000_u*", "head_000_u*", "feet_000_u*"]), None).unwrap();
        for part in &mut ped.parts {
            let n = &part.name[..4];
            if n != "feet" {
                part.shaders[0].textures.push((joaat("BumpSampler"), format!("{n}_normal_000")));
            }
        }
        let parts: Vec<&Part> = ped.parts.iter().collect();
        let argb = |n: &'static str, bgra: [u8; 4]| -> ytd::tests::Made<'static> { (n, 4, 4, &[21, 0, 0, 0], 1, bgra.repeat(16)) };
        let colours = || vec![argb("uppr_000_u_skin", [0, 0, 200, 255]), argb("head_000_u_skin", [0, 180, 0, 255]), argb("feet_000_u_skin", [90, 0, 0, 255])];
        let with = [colours(), vec![argb("UPPR_normal_000", [250, 60, 200, 255])]].concat();
        let j = joined(&parts, &[ytd::tests::ytd(&with)], &[], true).unwrap();
        assert_eq!((j.wrong, j.flat), (vec![], vec!["head_normal_000 is not in the .ytd".to_string()]));
        let bumps = j.bumps.unwrap();
        assert_eq!((bumps.width, bumps.height), (j.picture.width, j.picture.height));
        let mut seen = BTreeSet::new();
        for (a, b) in j.picture.px.chunks_exact(4).zip(bumps.px.chunks_exact(4)) {
            seen.insert((a.to_vec(), b.to_vec()));
        }
        let flat = pedpicture::FLAT.to_vec();
        let want = [(vec![200, 0, 0, 255], vec![200, 60, 250, 255]), (vec![0, 180, 0, 255], flat.clone()), (vec![0, 0, 90, 255], flat.clone()), (pedpicture::GREY.to_vec(), flat)];
        assert_eq!(seen, BTreeSet::from(want));

        assert!(joined(&parts, &[ytd::tests::ytd(&colours())], &[], true).unwrap().bumps.is_none());
        let not_asked = joined(&parts, &[ytd::tests::ytd(&with)], &[], false).unwrap();
        assert!(not_asked.bumps.is_none() && not_asked.flat.is_empty());
        // a ped with a file for each texture
        let ytds: Vec<String> = ["feet_000_u_skin", "uppr_000_u_skin", "uppr_normal_000", "uppr_normal_001"].iter().map(|n| format!("ped/{n}.ytd")).collect();
        assert_eq!(textures_of(&parts, &ytds), ytds[..3]);
    }

    /// The same for the shine, which comes out as how rough a part is.
    #[test]
    fn the_shine_goes_where_the_colours_are() {
        let mut ped = read(&file(&["uppr_000_u*", "head_000_u*"]), None).unwrap();
        for part in &mut ped.parts {
            let n = part.name[..4].to_string();
            part.shaders[0].textures.push((joaat("SpecSampler"), format!("{n}_spec_000")));
        }
        let parts: Vec<&Part> = ped.parts.iter().collect();
        let argb = |n: &'static str, bgra: [u8; 4]| -> ytd::tests::Made<'static> { (n, 4, 4, &[21, 0, 0, 0], 1, bgra.repeat(16)) };
        let made = ytd::tests::ytd(&[argb("uppr_000_u_skin", [0, 0, 200, 255]), argb("head_000_u_skin", [0, 180, 0, 255]), argb("uppr_spec_000", [230, 52, 140, 255])]);
        let j = joined(&parts, std::slice::from_ref(&made), &[], true).unwrap();
        assert_eq!((j.wrong, j.flat, j.dull), (vec![], vec![], vec!["head_spec_000 is not in the .ytd".to_string()]));
        assert!(j.bumps.is_none());
        let shine = j.shine.unwrap();
        for (a, b) in j.picture.px.chunks_exact(4).zip(shine.px.chunks_exact(4)) {
            assert_eq!(b, if a == [200, 0, 0, 255] { [0, 152, 0, 255] } else { pedpicture::ROUGH });
        }
        let not_asked = joined(&parts, &[made], &[], false).unwrap();
        assert!(not_asked.shine.is_none() && not_asked.dull.is_empty());
        let ytds: Vec<String> = ["head_000_u_skin", "uppr_000_u_skin", "uppr_spec_000", "uppr_spec_001"].iter().map(|n| format!("ped/{n}.ytd")).collect();
        assert_eq!(textures_of(&parts, &ytds), ytds[..3]);
    }

    /// The see-through picture of a badge gets the colour of the clothes it lies on, in any part. Hair keeps the colours it
    /// has.
    #[test]
    fn a_badge_has_the_clothes_around_it() {
        let mut ped = read(&file(&["uppr_000_u*", "decl_000_u*", "jbib_000_u*", "hair_000_u*"]), None).unwrap();
        for part in ped.parts.iter_mut().filter(|p| p.name.starts_with("decl") || p.name.starts_with("jbib")) {
            part.shaders[0].bucket = 2;
        }
        let parts: Vec<&Part> = ped.parts.iter().collect();
        let argb = |n: &'static str, bgra: [u8; 4]| -> ytd::tests::Made<'static> { (n, 4, 4, &[21, 0, 0, 0], 1, bgra.repeat(16)) };
        let image = ytd::tests::ytd(&[argb("uppr_000_u_skin", [0, 0, 200, 255]), argb("decl_000_u_skin", [255, 255, 255, 0]), argb("jbib_000_u_skin", [255, 255, 255, 0]), argb("hair_000_u_skin", [0, 0, 200, 0])]);
        let (geometries, picture, wrong) = one_picture(&parts, &[image], &[]).unwrap();
        assert!(wrong.is_empty(), "{wrong:?}");
        for (part, g) in parts.iter().zip(&geometries) {
            let [u, v] = g[0].uvs.as_ref().unwrap()[0];
            let at = (v * picture.height as f32) as usize * picture.width as usize + (u * picture.width as f32) as usize;
            assert_eq!(picture.px[4 * at..4 * at + 4], [200, 0, 0, 255], "{}", part.name);
        }
    }

    /// Hair with the shader for it ends where its texture is see-through. With another shader it stays whole.
    #[test]
    fn hair_is_cut_where_its_texture_ends() {
        let mut ped = read(&file(&["head_000_r*", "hair_000_u*"]), None).unwrap();
        let hair = ped.parts.iter().position(|p| p.name.starts_with("hair")).unwrap();
        ped.parts[hair].geometries[0].uvs = Some(vec![[0.2, 0.2], [0.8, 0.2], [0.2, 0.8]]);
        // the left half is solid
        let half: Vec<u8> = (0..16).flat_map(|i| [0, 0, 200, if i % 4 < 2 { 255 } else { 0 }]).collect();
        let image = ytd::tests::ytd(&[("head_000_r_skin", 4, 4, &[21, 0, 0, 0], 1, [0, 180, 0, 255].repeat(16)), ("hair_000_u_skin", 4, 4, &[21, 0, 0, 0], 1, half)]);
        for bucket in [0, 3] {
            ped.parts[hair].shaders[0].bucket = bucket;
            let parts: Vec<&Part> = ped.parts.iter().collect();
            let (geometries, _, wrong) = one_picture(&parts, std::slice::from_ref(&image), &[]).unwrap();
            assert_eq!(wrong, [""; 0]);
            let (before, after) = (&parts[hair].geometries[0], &geometries[hair][0]);
            let has = |corner: usize| after.positions.contains(&before.positions[corner]);
            assert_eq!([has(0), has(1), has(2)], [true, bucket == 0, true], "bucket {bucket}");
            assert_eq!(after.indices.len() > 3, bucket == 3);
            assert_eq!(geometries[1 - hair][0].indices, parts[1 - hair].geometries[0].indices);
        }
    }

    #[test]
    fn a_texture_has_its_peds_own_ending() {
        let names = ["uppr_diff_000_b_uni", "Hair_Diff_000_b_uni", "hair_diff_000_a_whi", "hair_diff_001_a_uni", "hair_normal_000", "teeth"];
        let like = |n| texture_like(names.iter().copied(), n, None).map(|i| names[i]);
        assert_eq!(like("hair_diff_000_a_uni"), Some("hair_diff_000_a_whi"));
        assert_eq!(like("hair_diff_000_b_UNI"), Some("Hair_Diff_000_b_uni"));
        let hands = ["hand_diff_000_a_bla", "hand_diff_000_a_whi"];
        assert_eq!(["whi", "bla", "lat"].map(|s| texture_like(hands.into_iter(), "hand_diff_000_a_uni", Some(s))), [Some(1), Some(0), Some(0)]);
        assert_eq!((like("TEETH"), like("teeth_diff"), like("head_diff_000_a_uni"), like("hair_diff_002_a_uni"), like("hair_normal_001")), (Some("teeth"), None, None, None, None));
    }

    /// Red and blue ends: 0 is the first, 1 the second, and 2 and 3 are between them. DXT3 has 4 colours in any order.
    #[test]
    fn dxt3_has_four_colours_in_each_block() {
        let (red, blue, which) = ([0x00, 0xF8], [0x1F, 0x00], [0b1110_0100u8; 4]);
        let colours = |one: [u8; 2], two: [u8; 2]| {
            let block = [&[0u8; 8][..], &one, &two, &which].concat();
            texture::decode(71, 4, 4, &bc2_colours(&block)).unwrap().px[..16].to_vec()
        };
        let rows = |px: Vec<u8>| px.chunks(4).map(|p| (p[0], p[2])).collect::<Vec<_>>();
        assert_eq!(rows(colours(red, blue)), [(255, 0), (0, 255), (170, 85), (85, 170)]);
        assert_eq!(rows(colours(blue, red)), [(0, 255), (255, 0), (85, 170), (170, 85)]);
        assert_eq!(rows(colours(red, red)), [(255, 0); 4]);

        // two blocks side by side, 7 pixels wide: the first pixel of a row has the low half of its byte
        let mut two = vec![0xFFu8; 32];
        (two[2], two[16]) = (0x30, 0x0F);
        let solid: Vec<u8> = bc2(&two, 7, 4).unwrap().px.chunks(4).map(|p| p[3]).collect();
        assert_eq!((&solid[..7], &solid[7..14]), (&[255, 255, 255, 255, 255, 0, 255][..], &[0, 51, 255, 255, 255, 255, 255][..]));
        assert!(solid[14..].iter().all(|&s| s == 255));
    }

    #[test]
    fn a_womans_name_gets_a_womans_bones() {
        let woman = "a_f_y_aa_genpop_casual_mixed_mid_00";
        assert_eq!(["a_f_y_beach_01", "g_f_y_vagos_01", "s_f_y_cop_01", "u_f_y_mistress", "mp_f_freemode_01"].map(base), [woman; 5]);
        assert_eq!(["a_m_m_farmer_01", "ig_f_x", "a_c_husky", "f", "visitor", ""].map(base), ["cs_ricardo_diaz"; 6]);
    }

    /// A ped of many pieces: each has a file, its own bones or the .yft's, and the texture with the name it asks for.
    #[test]
    fn a_ped_of_many_pieces_is_put_together() {
        let files = [("guy/head_000_r.ydd".to_string(), file(&["head_000_r*"])), ("guy/uppr_001_u.ydd".to_string(), file(&["something else*"]))];
        let ped = pieces(&files, None).unwrap();
        assert_eq!(ped.parts.iter().map(|p| (p.name.as_str(), p.component, p.skeleton)).collect::<Vec<_>>(), [("head_000_r", Some((0, 0)), 0), ("uppr_001_u", Some((3, 1)), 1)]);
        assert_eq!(ped.skeletons.len(), 2);
        let parts: Vec<&Part> = ped.parts.iter().collect();
        let ytds = ["guy/head_000_r_SKIN.ytd", "guy/head_000_r.ytd", "guy/other.ytd"].map(str::to_string);
        assert_eq!(textures_of(&parts, &ytds), ytds[..1]);
        assert!(no_yft(None).unwrap().contains("--yft") && no_yft(Some(&[])).is_none());
        let error = pieces(&[("guy/head_000_r.ydd".into(), file(&["head_000_r"]))], None).err().unwrap();
        assert!(format!("{error:#}").starts_with("guy/head_000_r.ydd: model 0 (head_000_r): it has no bones"));
    }

    /// A model names one texture for its hands, and a ped can have hands for each skin: they get the one of the head it wears.
    #[test]
    fn the_hands_have_the_skin_of_the_head() {
        let mut ped = read(&file(&["head_000_r*", "head_001_r*", "hand_000_r*", "uppr_000_u*"]), None).unwrap();
        for part in &mut ped.parts {
            let (c, _) = part.name.split_once('_').unwrap();
            let named = match part.name.as_str() {
                "head_000_r" => "head_diff_000_a_bla".to_string(),
                "head_001_r" => "head_diff_001_a_uni".to_string(),
                _ => format!("{c}_diff_000_a_{}", if c == "hand" { "lat" } else { "uni" }),
            };
            part.shaders[0].textures = vec![(joaat("DiffuseSampler"), named)];
        }
        let worn = |head: &str| -> Vec<&Part> { ped.parts.iter().filter(|p| !p.name.starts_with("head") || p.name == head).collect() };
        let ytds = ["head_diff_000_a_bla", "head_diff_001_a_whi", "hand_diff_000_a_lat", "hand_diff_000_b_whi", "hand_diff_000_c_BLA", "uppr_diff_000_a_uni", "uppr_diff_000_b_bla"].map(|n| format!("{n}.ytd"));
        let used = |head: &str, ytds: &[String]| textures_of(&worn(head), ytds).join(" ");
        assert_eq!(used("head_000_r", &ytds), "head_diff_000_a_bla.ytd hand_diff_000_c_BLA.ytd uppr_diff_000_a_uni.ytd");
        assert_eq!(used("head_001_r", &ytds), "head_diff_001_a_whi.ytd hand_diff_000_b_whi.ytd uppr_diff_000_a_uni.ytd", "the head's own texture says the skin, not the name in the model");
        assert_eq!(used("head_000_r", &ytds[..4]), "head_diff_000_a_bla.ytd hand_diff_000_a_lat.ytd", "no hands of that skin: the ones the model names");

        let argb = |n: &'static str, bgra: [u8; 4]| -> ytd::tests::Made<'static> { (n, 4, 4, &[21, 0, 0, 0], 1, bgra.repeat(16)) };
        let image = ytd::tests::ytd(&[argb("head_diff_000_a_bla", [0, 0, 60, 255]), argb("hand_diff_000_a_lat", [0, 0, 200, 255]), argb("hand_diff_000_c_bla", [0, 0, 70, 255]), argb("uppr_diff_000_a_uni", [0, 180, 0, 255])]);
        let (_, picture, wrong) = one_picture(&worn("head_000_r"), &[image], &[]).unwrap();
        assert_eq!(wrong, [""; 0]);
        let has = |px: [u8; 3]| picture.px.chunks_exact(4).any(|p| p[..3] == px);
        assert!(has([60, 0, 0]) && has([70, 0, 0]) && !has([200, 0, 0]));
    }

    /// The files of a ped are counted together. Each here has a triangle, the bones of a person and a texture name.
    #[test]
    fn the_pieces_of_a_ped_have_one_limit() {
        let files = [("head_000_r.ydd".to_string(), file(&["head_000_r*"])), ("uppr_000_u.ydd".to_string(), file(&["uppr_000_u*"]))];
        let bones = 2 * person(false, 1.0, 0.3, 0.0).len();
        let mut counts = [yft::Read::default(), yft::Read::default()];
        for (f, c) in files.iter().zip(&mut counts) {
            read_counted(&f.1, None, c).unwrap();
        }
        let names = counts[0].names + counts[1].names;
        assert!(counts.iter().all(|c| (c.vertices, c.corners) == (3, 3) && c.names > 0));
        let most = InAll { vertices: 6, corners: 6, bones, names };
        assert_eq!(pieces_up_to(&files, None, &most).unwrap().parts.len(), 2);
        let error = |most: InAll| pieces_up_to(&files, None, &most).err().unwrap().to_string();
        for (most, why) in [
            (InAll { vertices: 5, ..most }, "5 vertices or 2 triangles"),
            (InAll { corners: 5, ..most }, "6 vertices or 1 triangles"),
            (InAll { bones: bones - 1, ..most }, "bones"),
            (InAll { names: names - 1, ..most }, "texture names"),
        ] {
            let e = error(most);
            assert!(e.starts_with("uppr_000_u.ydd: with it") && e.contains(why), "{e}");
        }
    }

    /// `--all` on a small mod: each ped is tried, one that fails doesn't stop the others, and the end is an error.
    #[test]
    fn all_peds_of_a_mod_are_tried() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ydd-all-{}", std::process::id()));
        let (game, out) = (dir.join("game"), dir.join("out"));
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("appxmanifest.xml"), r#"<Package><Identity Name="a" Version="1.0.0.0"/></Package>"#).unwrap();
        let zip = |name: &str, files: &[(String, Vec<u8>)]| {
            let mut z = zip::ZipWriter::new(std::fs::File::create(dir.join(name)).unwrap());
            for (n, b) in files {
                z.start_file(n.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
                std::io::Write::write_all(&mut z, b).unwrap();
            }
            z.finish().unwrap();
            dir.join(name)
        };
        let body = file(&["head_000_r*"]);
        let peds = zip("peds.zip", &["anna.ydd", "bad-name.ydd", "carl.ydd", "more/anna.ydd", "carl_p.ydd"].map(|n| (n.to_string(), body.clone())));
        fn ask<'a>(ped: &'a Path, game: &'a Path, out: &'a Path) -> Addon<'a> {
            Addon { install: None, ped, pick: None, all: true, to: None, name: None, wear: &[], yft: None, ytd: None, game, out }
        }

        let mut tried = Vec::new();
        let All { n, kept, failed } = add_all(&ask(&peds, &game, &out), |s| {
            tried.push(s.ped.name.clone());
            assert_eq!(s.load(&s.ped.ydds)?, [body.clone()]);
            Ok(())
        }).unwrap();
        tried.sort();
        assert_eq!((n, kept.len(), tried), (4, 0, ["anna", "carl"].map(str::to_string).to_vec()), "without the hats");
        let why = |name: &str| failed.iter().filter(|f| f.0 == name).map(|f| f.1.as_str()).collect::<Vec<_>>();
        assert_eq!((failed.len(), why("bad-name").len(), why("carl").len()), (2, 1, 0));
        assert!(matches!(why("anna")[..], [w] if w.contains("another ped of this name") && w.contains("--pick ")), "{failed:?}");
        assert!(why("bad-name")[0].contains("--pick \"") && why("bad-name")[0].contains("is not a name for a ped"), "{failed:?}");
        // what it says after --pick names one ped, also when another has the same name
        for f in pedmod::every(&peds).unwrap() {
            assert_eq!(pedmod::find(&peds, Some(&pedmod::at(&f))).unwrap().ydds, f.ydds);
        }
        assert!(pedmod::find(&peds, Some("anna")).is_err());

        // the command itself: this game folder has no ped to build on and the mod no textures, so none is made
        let ctx = crate::Ctx { exe: vicerpf_core::exe::Exe::empty(), names: Default::default(), failed: Default::default(), json: false, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() };
        let error = |ped| format!("{:#}", addon(&ctx, &ask(ped, &game, &out)).unwrap_err());
        assert!(error(&peds).starts_with("4 of the 4 peds of "), "{}", error(&peds));
        assert!(!out.exists(), "nothing is written for a ped that fails");

        // the most peds, and one more: that is refused before any of them is tried
        let mut many: Vec<_> = (0..MOST_PEDS).map(|i| (format!("a{i}.ydd"), Vec::new())).collect();
        let mut tried = 0;
        let mut count = |ped: &Path| {
            tried = 0;
            let r = add_all(&ask(ped, &game, &out), |_| {
                tried += 1;
                Ok(())
            });
            (r.map(|r| (r.n, r.failed.len())).map_err(|e| e.to_string()), tried)
        };
        assert_eq!(count(&zip("most.zip", &many)), (Ok((MOST_PEDS, 0)), MOST_PEDS));
        many.push(("b.ydd".into(), Vec::new()));
        let (error, tried) = count(&zip("more.zip", &many));
        assert!(error.unwrap_err().contains("has 1001 peds, and --all takes 1000 at most") && tried == 0);

        // a ped that is in the folder already is left as it is, and the other one of its name still fails
        std::fs::create_dir_all(out.join("package")).unwrap();
        let build = crate::mods::game_build(&game).unwrap();
        let list = json!({ "build": build, "peds": [{ "name": "anna", "from": "a", "own": true }] });
        std::fs::write(out.join("package/vicerpf-mod.json"), list.to_string()).unwrap();
        let mut tried = Vec::new();
        let all = add_all(&ask(&peds, &game, &out), |s| {
            tried.push(s.ped.name.clone());
            Ok(())
        }).unwrap();
        assert_eq!((all.n, all.kept, tried), (4, vec!["anna".to_string()], vec!["carl".to_string()]));
        assert_eq!(all.failed.iter().filter(|f| f.0 == "anna").count(), 1);
        std::fs::remove_dir_all(&out).unwrap();

        // a folder of something else is refused before the first ped
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("notes.txt"), b"mine").unwrap();
        assert!(add_all(&ask(&peds, &game, &out), |_| panic!("no ped is tried")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_ped_can_be_a_file_a_folder_or_an_archive() {
        let dir = std::env::temp_dir().join(format!("vicerpf-ydd-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub.ydd")).unwrap();
        let of = |p: &Path, pick| pedmod::Source::new(p, pick);
        let error = |p: &Path, pick| format!("{:#}", of(p, pick).err().unwrap());
        assert!(error(&dir, None).ends_with("has no .ydd, so there is no ped in it"));
        std::fs::write(dir.join("ped.rar"), b"Rar!").unwrap();
        assert!(error(&dir, None).contains("has no .ydd, but it has ped.rar, a file vicerpf can't open: unpack it with 7-Zip first"));
        assert!(error(&dir.join("ped.rar"), None).contains("ped.rar is a file vicerpf can't open: unpack it with 7-Zip first"));
        let body = file(&["head_000_r*"]);
        std::fs::write(dir.join("man_p.ydd"), &body).unwrap();
        assert!(error(&dir, None).contains("has only hair, hats or glasses of a ped (man_p) and not its body"));
        std::fs::write(dir.join("Man.YDD"), &body).unwrap();
        std::fs::write(dir.join("man.ytd"), b"a").unwrap();
        let s = of(&dir, None).unwrap();
        assert_eq!((s.ped.name.as_str(), &s.ped.ydds[..], &s.ped.ytds[..]), ("man", &["Man.YDD".to_string()][..], &["man.ytd".to_string()][..]), "its hats and glasses are not a second ped");
        assert_eq!((s.ped.hats.clone(), of(&dir.join("Man.YDD"), None).unwrap().ped.hats), (vec!["man_p".to_string()], vec!["man_p".to_string()]), "but they are named");
        assert_eq!(s.load(&["man.ytd".into(), "Man.YDD".into()]).unwrap(), [b"a".to_vec(), body.clone()]);
        std::fs::write(dir.join("other.ydd"), &body).unwrap();
        assert!(error(&dir, None).ends_with("has 2 peds, name one of them with --pick, or take all of them with --all: man, other"));
        let every = |p: &Path| pedmod::every(p).unwrap().iter().map(|f| (f.name.clone(), pedmod::at(f))).collect::<Vec<_>>();
        assert_eq!(every(&dir), [("man", "man.ydd"), ("other", "other.ydd")].map(|(n, at)| (n.to_string(), at.to_string())), "without the hats");
        assert!(pedmod::is_ydd(&dir.join("Man.YDD")) && !pedmod::is_ydd(&dir.join("sub.ydd")) && !pedmod::is_ydd(&dir));
        assert_eq!(of(&dir, Some("Other")).unwrap().ped.ydds, ["other.ydd"]);
        assert!(error(&dir, Some("third")).contains("has no ped third: it has man, other"));
        let one = of(&dir.join("other.ydd"), None).unwrap();
        assert_eq!((one.ped.name.as_str(), one.load(&one.ped.ydds).unwrap()), ("other", vec![body.clone()]));
        // the folder of the pieces of a ped, its bones next to it
        std::fs::create_dir_all(dir.join("in/guy")).unwrap();
        std::fs::write(dir.join("in/guy/uppr_000_u.ydd"), &body).unwrap();
        std::fs::write(dir.join("in/guy.yft"), b"bones").unwrap();
        let s = of(&dir.join("in/guy"), None).unwrap();
        // --all names the second ped of the same name by where it is
        std::fs::write(dir.join("in/man.ydd"), &body).unwrap();
        assert_eq!(every(&dir).iter().filter(|f| f.0 == "man").map(|f| f.1.as_str()).collect::<Vec<_>>(), ["man.ydd", "in/man.ydd"]);
        assert_eq!((s.ped.name.as_str(), s.load(&[s.ped.yft.clone().unwrap(), s.ped.ydds[0].clone()]).unwrap()), ("guy", vec![b"bones".to_vec(), body.clone()]));
        // a zip, with what a Mac adds to one
        let zip = |name: &str, files: &[(&str, &[u8])]| {
            let mut z = zip::ZipWriter::new(std::fs::File::create(dir.join(name)).unwrap());
            for (n, b) in files {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                std::io::Write::write_all(&mut z, b).unwrap();
            }
            z.finish().unwrap();
            dir.join(name)
        };
        let s = of(&zip("Mods.zip", &[("mod/man.ydd", &body[..]), ("__MACOSX/mod/._man.ydd", &b"a Mac's own file"[..])]), None).unwrap();
        assert_eq!((s.ped.name.as_str(), s.load(&s.ped.ydds).unwrap()), ("man", vec![body.clone()]));
        assert_eq!(of(&zip("Guy.zip", &[("uppr_000_u.ydd", &body[..])]), None).unwrap().ped.name, "guy");
        assert!(error(&zip("Hats.zip", &[("man_p/p_head_000.ydd", &body[..])]), None).contains("has only hats or glasses of a ped and not its body"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_first_of_each_part_is_taken() {
        let ped = read(&file(&["uppr_001_u*", "head_000_r*", "uppr_000_u*", "a hat*"]), None).unwrap();
        assert_eq!((ped.parts.len(), ped.skeletons.len()), (4, 4));
        let (parts, left) = pick(&ped, &[], &[]).unwrap();
        assert_eq!(parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["head_000_r", "uppr_000_u"]);
        assert_eq!(left.iter().map(|l| l.1.as_str()).collect::<Vec<_>>(), ["uppr_000_u is used", "its name is not one of a ped's parts"]);
        assert_eq!(colours(&parts[1].shaders[0]), Some("uppr_000_u_skin"));
        // the others can be asked for
        let wear = |names: &[&str]| pick(&ped, &names.iter().map(|n| n.to_string()).collect::<Vec<_>>(), &[]).map(|(p, l)| (p.iter().map(|p| p.name.clone()).collect::<Vec<_>>(), l[0].1.clone())).map_err(|e| e.to_string());
        assert_eq!(wear(&["UPPR_001_u", "uppr_001_u"]).unwrap(), (vec!["head_000_r".to_string(), "uppr_001_u".to_string()], "uppr_001_u is used".to_string()));
        assert_eq!(wear(&["uppr_001_u", "uppr_000_u"]).unwrap_err(), "uppr_001_u and uppr_000_u are parts of the same kind: the ped wears one of them");
        assert_eq!(wear(&["a hat"]).unwrap_err(), "the ped has no part a hat to wear: it has uppr_001_u, head_000_r, uppr_000_u");
        // what is worn next to a square inside the body is all that is left of it
        let mut ped = read(&file(&["uppr_000_u*", "head_000_r*", "uppr_001_u*"]), None).unwrap();
        ped.parts[1].geometries[0].indices = [0, 1, 2].repeat(3);
        let (parts, left) = pick(&ped, &[], &[]).unwrap();
        assert_eq!(parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["head_000_r"]);
        assert_eq!(left.iter().map(|l| (l.0.as_str(), l.1.as_str())).collect::<Vec<_>>(), [("uppr_000_u", "it is a placeholder of 1 triangle"), ("uppr_001_u", "uppr_000_u is the first of its kind, and is empty")]);
        // asking for it by name is an error, not a ped with nothing there
        assert_eq!(pick(&ped, &["uppr_000_u".into()], &[]).err().unwrap().to_string(), "uppr_000_u has nothing to wear in it, it is empty or a placeholder: leave it out of --wear, or name another one");
        // and so is one with no triangles
        ped.parts[0].geometries[0].indices.clear();
        let (parts, left) = pick(&ped, &[], &[]).unwrap();
        assert_eq!((parts.len(), left.iter().map(|l| l.1.as_str()).collect::<Vec<_>>()), (1, vec![EMPTY, "uppr_000_u is the first of its kind, and is empty"]));
        // with no name that says what is what, all of it is the ped
        let ped = read(&file(&["body*", "a hat*"]), None).unwrap();
        assert_eq!((pick(&ped, &[], &[]).unwrap().0.len(), pick(&ped, &[], &[]).unwrap().1.len()), (2, 0));
    }

    /// What a ped of these parts wears, by the names of its parts. Each has 3 triangles, and the `placeholders` 1.
    fn dressed(names: &[&str], placeholders: &[&str], asked: &[&str], there: Option<&[&str]>, rules: &[[u32; 4]]) -> (String, Vec<(String, String)>, Option<String>) {
        let mut ped = read(&file(&names.iter().map(|n| format!("{n}*")).collect::<Vec<_>>().iter().map(String::as_str).collect::<Vec<_>>()), None).unwrap();
        ped.parts.iter_mut().filter(|p| !placeholders.contains(&p.name.as_str())).for_each(|p| p.geometries[0].indices = [0, 1, 2].repeat(3));
        let of = |v: &[&str]| v.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let (asked, there) = (of(asked), there.map(of));
        let ymt = crate::ymap::tests::a_wardrobe(rules);
        let (rules, wrong) = rules_of(Some(("man.ymt", Ok(ymt))));
        assert_eq!(wrong, None);
        let (others, clash) = instead(&ped, &asked, there.as_deref(), &rules);
        let (parts, left) = pick(&ped, &asked, &others).unwrap();
        (parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(" "), left, clash)
    }

    #[test]
    fn a_part_without_a_picture_gives_way_to_one_with() {
        let names = ["hair_000_u", "hair_002_u", "hair_001_u", "feet_000_u", "feet_001_u"];
        let wear = |asked: &[&str], there: &[&str]| dressed(&names, &[], asked, Some(there), &[]).0;
        assert_eq!(wear(&[], &["hair_001_u_skin", "HAIR_002_U_skin", "feet_000_u_skin"]), "hair_001_u feet_000_u");
        assert_eq!(wear(&[], &["hair_000_u_skin", "hair_001_u_skin", "feet_000_u_skin"]), "hair_000_u feet_000_u", "it has its own");
        assert_eq!(wear(&[], &["feet_000_u_skin"]), "hair_000_u feet_000_u", "none is better");
        assert_eq!(wear(&["hair_000_u"], &["hair_001_u_skin", "feet_000_u_skin"]), "hair_000_u feet_000_u", "it was asked for");
        // the placeholders stay out
        let there = ["hair_001_u_skin", "hair_002_u_skin", "feet_000_u_skin"];
        assert_eq!(dressed(&names, &["hair_001_u"], &[], Some(&there), &[]).0, "hair_002_u feet_000_u");
    }

    #[test]
    fn clothes_that_do_not_go_together_are_not_worn_together() {
        // two jackets that no shirt goes under, and a third that is empty
        let names = ["uppr_000_u", "uppr_001_u", "jbib_000_u", "jbib_001_u", "jbib_002_u"];
        let jackets = [[3, 0, 0, 7], [3, 1, 7, 0], [11, 0, 2, 2], [11, 1, 4, 4], [11, 2, 0, 0]];
        let empty = ["jbib_002_u"];
        let (worn, left, clash) = dressed(&names, &empty, &[], None, &jackets);
        assert_eq!((worn.as_str(), clash), ("uppr_000_u", None));
        let why = |name: &str| left.iter().find(|l| l.0 == name).unwrap().1.as_str();
        assert_eq!((why("jbib_000_u"), why("jbib_002_u")), ("jbib_002_u is what goes with the other parts, and is empty", "it is a placeholder of 1 triangle"));
        // one that is asked for stays, and the rest goes by it
        assert_eq!(dressed(&names, &empty, &["jbib_001_u"], None, &jackets).0, "uppr_001_u jbib_001_u");
        assert_eq!(dressed(&names, &empty, &["jbib_001_u", "uppr_000_u"], None, &jackets).0, "uppr_000_u jbib_001_u");
        // with nothing said of them the lowest numbers are worn
        assert_eq!(dressed(&names, &empty, &[], None, &[]).0, "uppr_000_u jbib_000_u");
        // with no jacket for the first shirt, the next shirt is worn
        let (worn, _, clash) = dressed(&names[..4], &[], &[], None, &jackets);
        assert_eq!((worn.as_str(), clash), ("uppr_001_u jbib_000_u", None));
        // it needs a picture for that, and it isn't taken when another shirt was asked for
        let without = ["uppr_000_u_skin", "jbib_000_u_skin", "jbib_001_u_skin"];
        for (asked, there) in [(&[][..], Some(&without[..])), (&["uppr_000_u"][..], None)] {
            let (worn, _, clash) = dressed(&names[..4], &[], asked, there, &jackets);
            assert_eq!(worn, "uppr_000_u jbib_000_u");
            assert_eq!(clash.unwrap(), "maybe its clothes: uppr_000_u and jbib_000_u are not made to be worn together, and nothing else was found that is: --wear names others");
        }
        // what was asked for is not the command's to doubt
        assert_eq!(dressed(&names[..4], &[], &["uppr_000_u", "jbib_000_u"], None, &jackets).2, None);

        // shoes for other trousers
        let names = ["lowr_000_u", "feet_000_u", "feet_001_u", "feet_002_u"];
        let shoes = [[4, 0, 3, 0], [6, 0, 4, 0], [6, 1, 1, 0], [6, 2, 2, 0]];
        assert_eq!(dressed(&names, &[], &[], None, &shoes).0, "lowr_000_u feet_001_u");
        // the ones that go with them have to have a picture too, and a picture counts for more than what goes together
        let there = |feet: &'static str| ["lowr_000_u_skin", feet];
        assert_eq!(dressed(&names, &[], &[], Some(&there("feet_002_u_skin")), &shoes).0, "lowr_000_u feet_002_u");
        let (worn, _, clash) = dressed(&names, &[], &[], Some(&there("feet_000_u_skin")), &shoes);
        assert_eq!((worn.as_str(), clash.is_some()), ("lowr_000_u feet_000_u", true));
        // other trousers for the only shoes
        let (worn, _, clash) = dressed(&["lowr_000_u", "lowr_001_u", "feet_000_u"], &[], &[], None, &[[4, 0, 0, 1], [4, 1, 0, 0], [6, 0, 0, 1]]);
        assert_eq!((worn.as_str(), clash), ("lowr_001_u feet_000_u", None));
    }

    #[test]
    fn a_ymt_that_cannot_be_read_does_not_stop_the_ped() {
        let (rules, wrong) = rules_of(Some(("man.ymt", Ok(b"no resource".to_vec()))));
        assert!(rules.is_empty() && wrong.as_ref().is_some_and(|w| w.starts_with("maybe its clothes: ") && w.contains("man.ymt: ")), "{wrong:?}");
        // nor one that can't be loaded
        let (rules, wrong) = rules_of(Some(("man.ymt", Err(anyhow::anyhow!("it is too large")))));
        assert_eq!((rules.len(), wrong.unwrap().as_str()), (0, "maybe its clothes: what says which of them go together can't be read. man.ymt: it is too large"));
        assert_eq!(rules_of(None), (HashMap::new(), None));
    }

    #[test]
    fn the_bones_come_from_the_yft_when_there_is_one() {
        let yft_of = |extra: bool| {
            let mut v = vec![0u8; 0x130];
            let d = add(&mut v, &[0; 0xB0]);
            put(&mut v, 0x30, &ptr(d));
            let mut person = person(false, 1.0, 0.3, 0.0);
            if extra {
                person.insert(0, ("SKEL_Extra".to_string(), [0.0; 3]));
            }
            skeleton_of(&mut v, d, &person);
            ytd::resource(yft::YFT, v, Vec::new())
        };
        let yft = yft_of(false);
        let ped = read(&file(&["head_000_r", "uppr_000_u"]), Some(&yft)).unwrap();
        assert_eq!((ped.skeletons.len(), ped.parts[0].skeleton, ped.parts[1].skeleton), (1, 0, 0));
        // a skeleton in the .ydd is not what its vertices count in
        let own = file(&["head_000_r*", "uppr_000_u"]);
        let ped = read(&own, Some(&yft_of(true))).unwrap();
        assert_eq!((ped.skeletons.len(), ped.parts[0].skeleton, ped.parts[1].skeleton), (1, 0, 0));
        assert_eq!(ped.skeletons[0][0].name, "SKEL_Extra");
        let error = |r: Result<Ped>| format!("{:#}", r.err().unwrap());
        assert!(error(read(&file(&["head_000_r"]), None)).starts_with("model 0 (head_000_r): it has no bones, and no .yft was given"));
        assert!(error(read(&yft, None)).starts_with("not a .ydd of GTA V Legacy"));
        assert!(error(read(&file(&["head_000_r"]), Some(&file(&["head_000_r*"])))).starts_with("the .yft: not a .yft of GTA V Legacy"));
        let mut v = made(&["head_000_r*"]);
        put(&mut v, 0x28, &2u16.to_le_bytes());
        assert!(error(read(&ytd::resource(YDD, v, Vec::new()), None)).contains("it is not a list of models"));
        let mut v = made(&["head_000_r*"]);
        put(&mut v, 0x30, &ptr(0x7FFF_0000));
        assert!(read(&ytd::resource(YDD, v, Vec::new()), None).is_err());
    }

    #[test]
    fn the_body_is_in_every_level_and_nothing_else_is() {
        let ped = read(&file(&["head_000_r*", "uppr_000_u*"]), None).unwrap();
        let fit = Fit::new(&ped.skeletons[0], &bones(&person(true, 1.1, 0.25, 0.9))).unwrap();
        let mut mesh = Mesh::default();
        for p in &ped.parts {
            join(&mut mesh, fit.mesh(&p.geometries.iter().collect::<Vec<_>>()).unwrap());
        }
        assert_eq!(mesh.shape.triangles, [[0, 1, 2], [3, 4, 5]]);
        assert!(mesh.bones.iter().all(|b| b[0].0 == joaat("SKEL_Head") && b[1].0 == joaat("SKEL_ROOT") && (b[0].1 / b[1].1 - 192.0 / 63.0).abs() < 1e-6));
        let donor = carwrite::to_sized(&part(), VIRT);
        let done = fill(&donor, std::slice::from_ref(&mesh)).unwrap();
        assert_eq!((done.vertices, done.triangles, done.bones, done.blank, done.places.len()), (6, 2, 2, 1, 2));
        let (virt, d) = blocks_of(&done.file).unwrap();
        let counts = |d: &[u8], virt| model::drawables(d, virt).unwrap().iter().flat_map(|d| &d.geometries).map(|g| g.indices.len() / 3).collect::<Vec<_>>();
        assert_eq!(counts(&d, virt)[0], 2);
        let (virt, d) = blocks_of(&empty(&donor, 42).unwrap()).unwrap();
        let read = model::drawables(&d, virt).unwrap();
        assert!(read.iter().all(|d| d.bones.iter().all(|b| b.hash == 42)));
        assert!(read.iter().flat_map(|d| &d.geometries).all(|g| g.positions.iter().all(|p| *p == g.positions[0])));
        assert!(format!("{:#}", fill(&part(), &[mesh]).err().unwrap()).contains("vicerpf cat --loose"));
        assert!(format!("{:#}", fill(&donor, &[Mesh::default()]).err().unwrap()).contains("nothing of the ped is left"));
    }

    /// A body with more triangles than a geometry holds is made with fewer, and the command says so.
    #[test]
    fn a_body_that_is_too_large_is_made_to_fit() {
        let donor = carwrite::to_sized(&part(), VIRT);
        let large = sheet(190);
        assert_eq!(large.shape.triangles.len(), 72_200);
        assert!(format!("{:#}", fill(&donor, std::slice::from_ref(&large)).err().unwrap()).contains("72200 triangles are more than the 65,535"));
        let (mesh, said) = fitted(large);
        assert!(said.unwrap().contains("triangles and not its 72200"));
        let done = fill(&donor, &[mesh]).unwrap();
        assert!((60_000..=65_000).contains(&done.triangles), "{}", done.triangles);
        assert!((done.high[0] - 1.0).abs() < 1e-9 && done.low[0].abs() < 1e-9);
        // one that fits stays as it is
        let small = sheet(50);
        let (mesh, said) = fitted(small.clone());
        assert!(said.is_none() && mesh.shape.triangles == small.shape.triangles && mesh.bones == small.bones);
    }

    /// The files for further away get a body with fewer triangles, and each level of a file its own.
    #[test]
    fn the_body_gets_lighter_with_the_distance() {
        let counts = |files: &[Vec<Mesh>; 3]| files.iter().map(|f| f.iter().map(|m| m.shape.triangles.len()).collect::<Vec<_>>()).collect::<Vec<_>>();
        let files = by_distance(sheet(120));
        let all = counts(&files);
        let (middle, close, far) = (&all[0], &all[1], &all[2]);
        assert_eq!((close[0], close.len(), middle.len(), far.len()), (28_800, 1, 2, 1));
        assert!((19_000..=20_000).contains(&middle[0]) && (7_500..=8_000).contains(&middle[1]) && (3_500..=4_000).contains(&far[0]), "{middle:?} {far:?}");
        // a light body stays as it is everywhere
        assert_eq!(counts(&by_distance(sheet(40))), [vec![3200, 3200], vec![3200], vec![3200]]);

        // and so does one that is too large to write
        assert_eq!(counts(&by_distance(sheet(190))), [[72_200]; 3]);

        // the levels of the written part: the first has two geometries, and the second of those is left empty
        let donor = carwrite::to_sized(&part(), VIRT);
        let done = fill(&donor, &files[0]).unwrap();
        assert_eq!(done.triangles, middle[0]);
        let (virt, d) = blocks_of(&done.file).unwrap();
        assert_eq!(pedwrite::tests::triangles(&d, virt), [middle[0], 1, middle[1]]);
        // one mesh goes in all of them
        let (virt, d) = blocks_of(&fill(&donor, &files[2]).unwrap().file).unwrap();
        assert_eq!(pedwrite::tests::triangles(&d, virt), [far[0], 1, far[0]]);
        assert!(fill(&donor, &[]).is_err());
    }
}
