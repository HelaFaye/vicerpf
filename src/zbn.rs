//! GTA V's collision (a `.ybn`, or the one inside a `.ydr`) to a GTA VI `.zbn`: `vicerpf gta5 collision`. Code of
//! our own.
//!
//! A `.ybn` is an `RSC7` resource of version 43 (src/ytd.rs has the two blocks) with its shape at 0. A shape's kind is
//! u8 +0x10. Every shape: radius +0x14, box +0x20 (highest) and +0x30 (lowest), margin +0x2C, centre +0x40, and for one
//! that isn't a mesh its material (+0x4C, and +0x5C the high half).
//! - 10 holds children: pointers +0x70, a 64-byte matrix each +0x78, two u32 of flags each +0x90 (what it is, what it
//!   meets), count u16 +0xA0.
//! - 4 and 8 are meshes with their fields where a GTA VI mesh has them (src/bound.rs). A primitive's type is the low 3
//!   bits of its first byte: 0 a triangle (corners at +4, 15 bits each), 1 a sphere (centre u16 +2, radius +4), 2 a
//!   capsule and 4 a cylinder (ends u16 +2 and +8, radius +4), 3 a box (four corners u16 +4).
//! - 0 a sphere, 1 a capsule and 13 a cylinder along y, 3 a box, 12 a disc: a flat cylinder along x.
//! - A material is a u64: the low byte its number, bits 16 to 20 the room of an interior.
//!
//! What is written is what every `.zbn` of the game has (docs/FORMAT.md, "Type 6 (zbn): shapes"): one kind 6 root, its
//! children kind 5 meshes. A GTA V mesh becomes a mesh, and shapes that aren't meshes and are near each other go
//! together into one for each set of flags.

use crate::bound::{self, place, then, Prim, IDENTITY};
use crate::groundcut::{self, Near};
use crate::place::Spot;
use crate::world::R;
use crate::{yft, ydr, ytd};
use anyhow::{bail, ensure, Context, Result};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use vicerpf_core::write::{self, grown};

/// The version of a GTA V `.ybn`.
pub const YBN: u32 = 43;

/// How many bytes of shapes a file may use more than once, all together.
const MOST_SHARED: usize = 64 << 20;

/// The most primitives put in one mesh: the largest of the game has 19,596. Four corners each still fit a u16.
const MOST: usize = 16_000;

/// The most meshes of a file.
const MOST_MESHES: usize = 0x8000;

/// How far a shape reaches past its surface, and how far the game's boxes and spheres do past the vertices.
const MARGIN: f32 = 0.005;
const PAST: f32 = 0.001;

/// GTA V's material numbers, by the last one of a run, and the GTA VI material that stands in for them. The choice is
/// ours. Numbers after the last (people, animals and what we don't know) get `DEFAULT`, and are listed.
#[rustfmt::skip]
const MATERIALS: &[(u8, &str)] = &[
    (0, "DEFAULT"), (3, "ROAD_CONCRETE"), (4, "ROAD_TARMAC"), (5, "ROAD_TARMAC_MARKING"), (6, "ROAD_POTHOLE"),
    (7, "ROAD_CONCRETE_RUMBLE_STRIP"), (8, "STRUCT_BREEZE_BLOCK"), (9, "TERRAIN_ROCK_HARD"), (10, "TERRAIN_ROCK_MOSS"),
    (11, "STRUCT_STONE"), (12, "ROAD_COBBLESTONE"), (13, "STRUCT_BRICK"), (14, "STRUCT_MARBLE"), (15, "PATH_PAVING_STONE"),
    (16, "STRUCT_SANDSTONE"), (17, "TERRAIN_ROCK_BRITTLE"), (18, "TERRAIN_SAND_LOOSE"), (19, "TERRAIN_SAND_COMPACT"),
    (20, "TERRAIN_SAND_WET"), (21, "ROAD_SAND_TRACK"), (22, "SUBMERGED_SAND"), (23, "TERRAIN_SAND_LOOSE"), (24, "TERRAIN_SAND_WET"),
    (26, "TERRAIN_ICE"), (27, "TERRAIN_SNOW_LOOSE"), (28, "TERRAIN_SNOW_COMPACT"), (29, "TERRAIN_SNOW_LOOSE"), (30, "TERRAIN_SNOW_COMPACT"),
    (31, "TERRAIN_GRAVEL_SMALL"), (33, "TERRAIN_GRAVEL_LARGE"), (34, "RAILROAD_GRAVEL"), (35, "ROAD_DIRT_TRACK"),
    (37, "TERRAIN_MUD_HARD"), (38, "TERRAIN_MUD_SOFT"), (39, "SUBMERGED_MUD"), (40, "TERRAIN_MUD_SOFT"), (42, "TERRAIN_MARSH"),
    (43, "TERRAIN_SOIL"), (44, "TERRAIN_CLAY_HARD"), (45, "TERRAIN_CLAY_SOFT"), (46, "TERRAIN_GRASS_LONG"), (47, "TERRAIN_GRASS_LUSH"),
    (48, "TERRAIN_GRASS_SHORT"), (49, "VEG_HAY"), (50, "VEG_BUSHES_DENSE"), (51, "TERRAIN_TWIGS"), (52, "TERRAIN_LEAVES"),
    (53, "TERRAIN_WOODCHIPS"), (54, "VEG_TREE_TRUNK_BARK"), (57, "METAL_SOLID_GENERIC"), (60, "METAL_HOLLOW_GENERIC"),
    (62, "METAL_CHAINLINK"), (63, "METAL_CORRUGATED_IRON"), (64, "METAL_GRATING"), (65, "METAL_RAILING"), (66, "METAL_DUCTING"),
    (67, "METAL_GARAGE_DOOR"), (68, "METAL_MANHOLE_COVER"), (72, "WOOD_SOLID_GENERIC"), (73, "WOOD_FLOORBOARD"), (76, "WOOD_HOLLOW_GENERIC"),
    (77, "WOOD_CHIPBOARD"), (78, "WOOD_FLOORBOARD_DILAPIDATED"), (79, "WOOD_SOLID_GENERIC"), (80, "WOOD_LATTICE"), (81, "STRUCT_CERAMIC"),
    (82, "STRUCT_ROOFING_TILE"), (83, "STRUCT_ROOFING_FELT"), (84, "STRUCT_FIBREGLASS"), (85, "OBJ_TARPAULIN"), (86, "OBJ_PLASTIC"),
    (87, "OBJ_PLASTIC_HOLLOW"), (88, "OBJ_PLASTIC"), (91, "OBJ_PLASTIC_TRANSPARENT"), (92, "STRUCT_FIBREGLASS"), (93, "OBJ_RUBBER"),
    (94, "OBJ_RUBBER_HARD"), (95, "INT_LINOLEUM"), (96, "INT_LAMINATE"), (99, "INT_CARPET_FLOORBOARD"), (100, "INT_CLOTH"),
    (102, "STRUCT_PLASTER_BOARD"), (104, "OBJ_CARDBOARD"), (105, "OBJ_PAPER"), (106, "INT_FOAM"), (107, "INT_BEDDING"),
    (108, "OBJ_POLYSTYRENE"), (109, "INT_LEATHER"), (110, "OBJ_TV_SCREEN"), (111, "INT_SLATTED_BLINDS"), (112, "GLASS_CLEAR"),
    (113, "GLASS_BULLETPROOF_CLEAR"), (114, "GLASS_OPAQUE"), (115, "OBJ_PERSPEX"), (116, "METAL_HOLLOW_GENERIC"), (117, "OBJ_PLASTIC"),
    (119, "INT_CLOTH"), (124, "GLASS_CLEAR"), (125, "LIQ_WATER"), (126, "LIQ_BLOOD"), (127, "LIQ_OIL"), (128, "LIQ_PETROL"),
    (130, "OBJ_FOOD"), (131, "EMISSIVE_GLASS"), (132, "EMISSIVE_PLASTIC"), (136, "METAL_SOLID_GENERIC"), (137, "PHYS_NO_FRICTION"),
    (138, "PHYS_GOLF_BALL"), (139, "PHYS_TENNIS_BALL"), (141, "PHYS_CASTER"), (142, "PHYS_CAR_VOID"), (143, "PHYS_PED_CAPSULE"),
    (145, "PHYS_ELECTRIC_FENCE"), (146, "PHYS_BARBED_WIRE"),
];

/// What a child is and what it meets: the pairs the game's own files have. GTA V's bits for what a piece of the map is
/// (0x02 bullets, 0x04 objects, 0x08 animals, 0x10 cover, 0x20 vehicles, 0x80000 leaves, 0x8000000 rivers, 0x40000000 the
/// slope over stairs, 0x80000000 ground that gives way) are the same here. The first is a solid piece.
const FLAGS: &[(u64, u64)] = &[
    (0x3E, 0x20_07F3_3E40), (0x3C, 0x20_07D3_3E40), (0x1C, 0x20_07D3_3E40), (0x02, 0x61_0000), (0x10, 0x80_0000),
    (0x20, 0x200_0040), (0x28, 0x20_0200_1840), (0x8_0000, 0x20_05FB_3FC4), (0x800_0000, 0x3E0_0000),
    (0x4000_0000, 0x3E0_0A00), (0x8000_0002, 0x61_0000), (0x8000_003C, 0x20_07D3_3E40),
];

/// What a piece of GTA V's meets as a rule, by what it is. A file that says something else is told that it's lost: what
/// a piece meets in GTA VI comes from `FLAGS`.
const MEETS: &[(u32, u32)] = &[
    (0x3E, 0x07F3_BEC0), (0x3C, 0x07F3_BEC0), (0x1C, 0x07F3_BEC0), (0x02, 0x61_0000), (0x8_0000, 0x05F3_3EC4),
    (0x4000_0000, 0x03E0_0200),
];

/// GTA V's flags of a child: what it is and what it meets.
type Flags = (u32, u32);

/// The pair for GTA V's flags, and whether it is theirs: else the one for their first bits, else a solid piece. One that
/// meets everything is as good as the rule.
fn pair((is, meets): Flags) -> ((u64, u64), bool) {
    let find = |f: u32| FLAGS.iter().find(|p| p.0 == f as u64);
    let rule = meets == u32::MAX || MEETS.contains(&(is, meets));
    find(is).map_or((*find(is & 0x3E).unwrap_or(&FLAGS[0]), false), |p| (*p, rule))
}

/// The GTA VI material for a GTA V number, and whether we know the number.
fn material(number: u8) -> (&'static str, bool) {
    MATERIALS.iter().find(|m| number <= m.0).map_or(("DEFAULT", false), |m| (m.1, true))
}

/// A material's number in GTA VI, from its name.
fn material_id(name: &str) -> u16 {
    let h = name.bytes().fold(0u32, |h, c| {
        let h = (h << 4).wrapping_add(c as u32);
        h & 0x0FFF_FFFF ^ h >> 24 & 0xF0
    });
    (h % 0x7FED + 0x12) as u16
}

/// GTA V's bits of a material that are kept: its number and the room of an interior.
const KEPT: u64 = 0x1F_00FF;

/// Those that say something else about it, and have no place in GTA VI that we know. From bit 40 on is a colour for the
/// editor.
const LOST: u64 = 0xFF_FFFF_FFFF & !KEPT;

/// Shapes that aren't meshes share one when their middles are in the same cube of this many metres, or less for thin
/// ones: a step of a mesh is its size over 65,534.
const NEAR: f32 = 256.0;

/// Which cubes a shape goes by: how often `NEAR` is halved so that a step is at most a quarter of its thinnest side
/// `thin`, and how often that is doubled to hold it along each axis of the file, `long`. Shapes that differ in any of it
/// don't share a mesh: a mesh has a step for each axis, and a wall along x would make it too coarse for one along y.
fn size_class(thin: f32, long: [f32; 3]) -> [i32; 4] {
    let halved = (NEAR / (thin * 8192.0)).log2().ceil().clamp(0.0, 16.0);
    let [x, y, z] = long.map(|c| (c / NEAR * halved.exp2()).log2().ceil().clamp(0.0, 32.0) as i32);
    [halved as i32, x, y, z]
}

/// The GTA VI material for GTA V's.
fn made(gta5: u64) -> u64 {
    material_id(material(gta5 as u8).0) as u64 | gta5 & 0x1F_0000
}

const NAMES: [&str; 5] = ["triangle", "sphere", "capsule", "box", "cylinder"];

/// Primitives over one vertex list, with the same flags.
#[derive(Default)]
struct Mesh {
    flags: Flags,
    positions: Vec<[f32; 3]>,
    prims: Vec<Prim>,
    /// how many of them have `LOST` bits, and which bits
    lost: (usize, u64),
}

impl Mesh {
    /// `KEPT` of a material, and the rest counted.
    fn keep(&mut self, material: u64) -> u64 {
        self.lost.0 += (material & LOST != 0) as usize;
        self.lost.1 |= material & LOST;
        material & KEPT
    }
}

struct Walk<'a> {
    r: R<'a>,
    /// bytes read so far, a shape read twice counted twice
    used: usize,
    out: Vec<Mesh>,
    /// what isn't a mesh, by flags, `size_class` and cube
    simple: BTreeMap<(Flags, [i32; 4], [i32; 3]), Mesh>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

impl Walk<'_> {
    fn spend(&mut self, bytes: usize) -> Result<()> {
        self.used += bytes;
        ensure!(self.used <= self.r.d.len() + MOST_SHARED, "its shapes use the same data over and over");
        Ok(())
    }

    fn shape(&mut self, o: usize, m: &[f32; 16], flags: Flags, depth: usize) -> Result<()> {
        ensure!(depth < 16, "shapes nested deeper than 16");
        self.spend(0x70)?;
        match self.r.u8(o + 0x10)? {
            10 => {
                let n = self.r.u16(o + 0xA0)? as usize;
                if n == 0 {
                    return Ok(());
                }
                let children = self.r.ptr(o + 0x70)?.with_context(|| format!("a shape has {n} children and no list of them"))?;
                let (matrices, each) = (self.r.ptr(o + 0x78)?, self.r.ptr(o + 0x90)?);
                for i in 0..n {
                    self.spend(8)?;
                    // an empty place in the list holds no shape
                    let Some(c) = self.r.ptr(children + 8 * i)? else { continue };
                    let mut own = IDENTITY;
                    if let Some(at) = matrices {
                        for (k, f) in own.iter_mut().enumerate() {
                            *f = self.r.f32(at + 64 * i + 4 * k)?;
                        }
                    }
                    let flags = each.map_or(anyhow::Ok(flags), |at| Ok((self.r.u32(at + 8 * i)?, self.r.u32(at + 8 * i + 4)?)))?;
                    self.shape(c, &then(&own, m), flags, depth + 1)?;
                }
            }
            4 | 8 => self.mesh(o, m, flags)?,
            kind => self.simple(o, kind, m, flags)?,
        }
        Ok(())
    }

    fn mesh(&mut self, o: usize, m: &[f32; 16], flags: Flags) -> Result<()> {
        let (nv, np) = (self.r.u32(o + 0xD0)? as usize, self.r.u32(o + 0xD4)? as usize);
        let (scale, offset) = (self.r.f3(o + 0x90)?, self.r.f3(o + 0xA0)?);
        if np == 0 {
            return Ok(());
        }
        let list = |at: usize, n: usize, what: &str| self.r.ptr(o + at)?.with_context(|| format!("a mesh has {n} {what} and no list of them"));
        let (vertices, prims) = (list(0xB0, nv, "vertices")?, list(0x88, np, "primitives")?);
        (self.r.bytes(vertices, 6 * nv)?, self.r.bytes(prims, 16 * np)?);
        self.spend(6 * nv + 16 * np)?;
        let r = &self.r;
        let (materials, index, count) = (r.ptr(o + 0xF0)?, r.ptr(o + 0x118)?, r.u8(o + 0x120)?);
        let (vertices, prims) = (r.bytes(vertices, 6 * nv)?, r.bytes(prims, 16 * np)?);
        let u16_at = |b: &[u8], k: usize| u16::from_le_bytes([b[k], b[k + 1]]);
        let positions: Vec<[f32; 3]> = vertices.chunks_exact(6).map(|v| place(m, std::array::from_fn(|k| u16_at(v, 2 * k) as i16 as f32 * scale[k] + offset[k]))).collect();
        ensure!(positions.iter().flatten().all(|c| c.is_finite()), "a collision position is not a number");
        let mut out = Mesh { flags, positions, prims: Vec::with_capacity(np), lost: (0, 0) };
        for (i, p) in prims.chunks_exact(16).enumerate() {
            let kind = p[0] & 7;
            let at = match kind {
                0 => [4, 6, 8, 8].map(|k| u16_at(p, k) & 0x7FFF),
                1 => [u16_at(p, 2); 4],
                2 | 4 => [2, 8, 8, 8].map(|k| u16_at(p, k)),
                3 => [4, 6, 8, 10].map(|k| u16_at(p, k)),
                k => bail!("primitive {i} is of type {k}, not 0 to 4"),
            };
            ensure!(at.iter().all(|&v| (v as usize) < nv), "primitive {i} names a vertex past the {nv}");
            let radius = if matches!(kind, 1 | 2 | 4) { f32::from_le_bytes(p[4..8].try_into()?) } else { 0.0 };
            let material = match (materials, index) {
                (Some(list), Some(index)) => {
                    let n = r.u8(index + i)?;
                    ensure!(n < count, "primitive {i} names material {n} of {count}");
                    r.u32(list + 8 * n as usize)? as u64 | (r.u32(list + 8 * n as usize + 4)? as u64) << 32
                }
                _ => 0,
            };
            let material = out.keep(material);
            out.prims.push(solid(m, Prim { kind, at: at.map(u32::from), radius, material }, &out.positions)?);
        }
        self.out.push(out);
        Ok(())
    }

    /// A shape that isn't a mesh, as a primitive.
    fn simple(&mut self, o: usize, kind: u8, m: &[f32; 16], flags: Flags) -> Result<()> {
        let r = &self.r;
        let (radius, margin, centre) = (r.f32(o + 0x14)?, r.f32(o + 0x2C)?, r.f3(o + 0x40)?);
        let (high, low) = (r.f3(o + 0x20)?, r.f3(o + 0x30)?);
        let half: [f32; 3] = std::array::from_fn(|k| (high[k] - low[k]) / 2.0);
        // the two ends, `by` along an axis on each side of the centre
        let ends = |axis: usize, by: f32| [-by, by].map(|by| std::array::from_fn(|k| centre[k] + if k == axis { by } else { 0.0 })).to_vec();
        let (kind, corners, radius): (u8, Vec<[f32; 3]>, f32) = match kind {
            0 => (1, vec![centre], radius),
            1 => (2, ends(1, (radius - margin).max(0.0)), margin),
            3 => (3, vec![low, [high[0], high[1], low[2]], [high[0], low[1], high[2]], [low[0], high[1], high[2]]], 0.0),
            12 => (4, ends(0, margin), radius),
            13 => (4, ends(1, half[1]), half[0]),
            k => bail!("a shape of kind {k}, which vicerpf does not convert"),
        };
        let material = r.u32(o + 0x4C)? as u64 | (r.u32(o + 0x5C)? as u64) << 32;
        let placed: Vec<_> = corners.iter().map(|&c| place(m, c)).collect();
        ensure!(placed.iter().flatten().all(|c| c.is_finite()), "a collision position is not a number");
        let sides: [f32; 3] = std::array::from_fn(|k| {
            let row = [m[4 * k], m[4 * k + 1], m[4 * k + 2]];
            2.0 * half[k] * dot(row, row).sqrt()
        });
        let long = std::array::from_fn(|k| placed.iter().map(|c| c[k]).fold(f32::MIN, f32::max) - placed.iter().map(|c| c[k]).fold(f32::MAX, f32::min));
        let class = size_class(sides.into_iter().fold(f32::MAX, f32::min), long);
        let near = NEAR / (1 << class[0]) as f32;
        let cube = place(m, centre).map(|c| (c / near).round() as i32);
        let to = self.simple.entry((flags, class, cube)).or_insert_with(|| Mesh { flags, ..Default::default() });
        let first = to.positions.len() as u32;
        to.positions.extend(placed);
        let material = to.keep(material);
        let at = std::array::from_fn(|k| first + k.min(corners.len() - 1) as u32);
        to.prims.push(solid(m, Prim { kind, at, radius, material }, &to.positions)?);
        Ok(())
    }
}

/// `p` with its radius as `m` leaves it, and wound as the game's own are, also when `m` mirrors.
fn solid(m: &[f32; 16], mut p: Prim, positions: &[[f32; 3]]) -> Result<Prim> {
    let row = |i: usize| [m[4 * i], m[4 * i + 1], m[4 * i + 2]];
    let size = dot(row(0), cross(row(1), row(2)));
    if p.kind == 0 && size < 0.0 {
        p.at.swap(1, 2);
        p.at[3] = p.at[2];
    }
    if p.kind == 3 {
        let [a, b, c, d] = p.at.map(|v| positions[v as usize]);
        if dot(sub(b, a), cross(sub(c, a), sub(d, a))) > 0.0 {
            p.at.swap(2, 3);
        }
    }
    p.radius *= size.abs().cbrt();
    ensure!(p.radius.is_finite() && p.radius >= 0.0, "a {} of radius {}", NAMES[p.kind as usize], p.radius);
    Ok(p)
}

/// The meshes of the collision in a `.ybn`, a `.ydr` or a `.yft`, every matrix applied and `to` last.
fn read(d: &[u8], to: &[f32; 16]) -> Result<Vec<Mesh>> {
    let (v, p) = ytd::blocks(d)?;
    let virt = v.len();
    let all = [v, p].concat();
    let r = R { d: &all, virt };
    let root = match u32::from_le_bytes(d[4..8].try_into()?) {
        YBN => 0,
        ydr::YDR => r.ptr(0xC8)?.context("this .ydr has no collision inside: look for a .ybn")?,
        yft::YFT => yft::solid(&r)?.context("this .yft has no collision inside")?,
        v => bail!("a resource of version {v}: give a .ybn, a .ydr or a .yft"),
    };
    let mut w = Walk { r, used: 0, out: Vec::new(), simple: BTreeMap::new() };
    w.shape(root, to, MEETS[0], 0)?;
    w.out.extend(w.simple.into_values());
    Ok(w.out)
}

/// The points that bound a primitive, before its radius.
pub(crate) fn reach(p: &Prim, positions: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let mut c: Vec<[f32; 3]> = p.at[..p.corners()].iter().map(|&v| positions[v as usize]).collect();
    if p.kind == 3 {
        // the four corners it doesn't name, each across the middle from one it does
        let half: [f32; 3] = std::array::from_fn(|k| c.iter().map(|c| c[k]).sum::<f32>() / 2.0);
        c.extend(c.clone().iter().map(|&c| sub(half, c)));
    }
    c
}

/// A box: lowest, highest.
type Box3 = ([f32; 3], [f32; 3]);
const NOTHING: Box3 = ([f32::MAX; 3], [f32::MIN; 3]);

fn join(a: Box3, b: Box3) -> Box3 {
    (std::array::from_fn(|k| a.0[k].min(b.0[k])), std::array::from_fn(|k| a.1[k].max(b.1[k])))
}

/// The box around some primitives.
fn around<'a>(prims: impl IntoIterator<Item = &'a Prim>, positions: &[[f32; 3]]) -> Box3 {
    let each = |p: &Prim| reach(p, positions).into_iter().map(|c| (c.map(|c| c - p.radius), c.map(|c| c + p.radius))).fold(NOTHING, join);
    prims.into_iter().map(each).fold(NOTHING, join)
}

fn middle(b: &Box3) -> [f32; 3] {
    std::array::from_fn(|k| (b.0[k] + b.1[k]) / 2.0)
}

/// A tree over boxes: puts `order` in the order of the leaves and gives the nodes (box, a, b) as the file has them:
/// b 0 an inner node and a the nodes from it on, else a leaf of b from a on. A leaf holds up to `most`.
struct Tree<'a> {
    boxes: &'a [Box3],
    most: usize,
    nodes: Vec<(Box3, usize, usize)>,
}

impl Tree<'_> {
    fn build(&mut self, order: &mut [usize], first: usize) {
        let b = order.iter().map(|&i| self.boxes[i]).fold(NOTHING, join);
        let c = order.iter().map(|&i| middle(&self.boxes[i])).map(|m| (m, m)).fold(NOTHING, join);
        let at = self.nodes.len();
        self.nodes.push((b, first, order.len()));
        if order.len() <= self.most {
            return;
        }
        // in two on the axis their middles are spread most over, both halves of whole leaves
        let axis = (0..3).max_by(|&x, &y| (c.1[x] - c.0[x]).total_cmp(&(c.1[y] - c.0[y]))).unwrap();
        let half = order.len().div_ceil(self.most).div_ceil(2) * self.most;
        let boxes = self.boxes;
        order.select_nth_unstable_by(half, |&x, &y| middle(&boxes[x])[axis].total_cmp(&middle(&boxes[y])[axis]).then(x.cmp(&y)));
        let (l, r) = order.split_at_mut(half);
        self.build(l, first);
        self.build(r, first + half);
        self.nodes[at].1 = self.nodes.len() - at;
        self.nodes[at].2 = 0;
    }
}

/// The resource being written.
#[derive(Default)]
struct Out {
    d: Vec<u8>,
    /// start and end of each piece: none may lie across two memory blocks
    parts: Vec<(usize, usize)>,
}

impl Out {
    fn add(&mut self, b: &[u8]) -> usize {
        let at = self.d.len().next_multiple_of(16);
        self.d.resize(at, 0);
        self.d.extend(b);
        self.parts.push((at, at + b.len()));
        at
    }
    fn put(&mut self, o: usize, b: &[u8]) {
        self.d[o..o + b.len()].copy_from_slice(b);
    }
    fn floats(&mut self, o: usize, f: &[f32]) {
        self.put(o, &f.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
    }
    fn ptr(&mut self, o: usize, to: usize) {
        self.put(o, &(0x5000_0000 + to as u64).to_le_bytes());
    }

    /// What every shape starts with.
    fn head(&mut self, o: usize, kind: [u8; 2], b: &Box3, centre: [f32; 3], radius: f32) {
        self.put(o + 0x10, &kind);
        self.floats(o + 0x14, &[radius]);
        self.floats(o + 0x20, &[b.1[0], b.1[1], b.1[2], MARGIN, b.0[0], b.0[1], b.0[2]]);
        self.put(o + 0x3C, &1u32.to_le_bytes());
        self.floats(o + 0x40, &centre);
        self.floats(o + 0x50, &centre);
        self.floats(o + 0x60, &[1.0; 4]);
    }

    /// A tree over the box `b`, as numbers of 16 bits on both sides of its middle.
    fn tree(&mut self, b: &Box3, nodes: &[(Box3, usize, usize)]) -> usize {
        let (mid, back) = (middle(b), scale(b));
        let mut rows = Vec::with_capacity(16 * nodes.len());
        for (n, a, c) in nodes {
            for k in 0..3 {
                rows.extend((((n.0[k] - MARGIN / 2.0 - mid[k]) / back[k]).floor().clamp(-32767.0, 32767.0) as i16).to_le_bytes());
            }
            for k in 0..3 {
                rows.extend((((n.1[k] + MARGIN / 2.0 - mid[k]) / back[k]).ceil().clamp(-32767.0, 32767.0) as i16).to_le_bytes());
            }
            rows.extend((*a as u16).to_le_bytes());
            rows.extend((*c as u16).to_le_bytes());
        }
        let o = self.add(&[0; 0x70]);
        let rows = self.add(&rows);
        self.floats(o, &b.0);
        self.put(o + 0x0C, &1u32.to_le_bytes());
        self.floats(o + 0x10, &[b.1[0], b.1[1], b.1[2], MARGIN, mid[0], mid[1], mid[2], MARGIN / 2.0]);
        self.floats(o + 0x30, &[1.0 / back[0], 1.0 / back[1], 1.0 / back[2], 1.0 / MARGIN_STEP]);
        self.floats(o + 0x40, &[back[0], back[1], back[2], MARGIN_STEP]);
        self.ptr(o + 0x50, rows);
        self.put(o + 0x58, &[(nodes.len() as u32).to_le_bytes(), (nodes.len() as u32).to_le_bytes()].concat());
        o
    }
}

/// The fourth number of a step: what one is over half the margin, as the game's own files have it.
const MARGIN_STEP: f32 = MARGIN / 2.0 / 32767.0;

/// What one step of a 16-bit position is over the box `b`.
fn scale(b: &Box3) -> [f32; 3] {
    std::array::from_fn(|k| (b.1[k] - b.0[k]) / 2.0 / 32767.0)
}

/// What `convert` left out or changed.
#[derive(Default, Debug)]
pub struct Notes {
    /// meshes written
    pub meshes: usize,
    /// primitives written, by type
    pub kinds: [usize; 5],
    /// GTA V's material numbers: how many primitives have each
    pub materials: BTreeMap<u8, usize>,
    /// triangles too thin to have a side: left out
    pub thin: usize,
    /// boxes and cylinders too thin for a step of their mesh, by how long they are and how they slope: left out
    pub flat: usize,
    /// GTA V's flags `pair` has no match for: how many meshes have them
    pub flags: BTreeMap<Flags, usize>,
    /// primitives read whose material says more than a GTA VI one, and in which bits
    pub lost: (usize, u64),
}

/// Triangles' neighbours over each side and how the two meet there, as the file has them: a byte a side (0 flat or
/// hollow, else the angle, 255 the half turn; 0xFF a side of its own) and the neighbour (0xFFFF none).
fn sides(prims: &[Prim], at: &[[u16; 4]], pos: &[[f32; 3]]) -> Vec<([u8; 3], [u16; 3])> {
    let mut out = vec![([0xFF; 3], [0xFFFF; 3]); prims.len()];
    // by side, the triangles that go along it one way and the other
    let mut by: BTreeMap<(u16, u16), [Vec<(usize, usize)>; 2]> = BTreeMap::new();
    for (i, _) in prims.iter().enumerate().filter(|p| p.1.kind == 0) {
        for e in 0..3 {
            let (a, b) = (at[i][e], at[i][(e + 1) % 3]);
            by.entry((a.min(b), a.max(b))).or_default()[(a > b) as usize].push((i, e));
        }
    }
    let corner = |i: usize, e: usize| pos[at[i][e % 3] as usize];
    let normal = |i: usize| {
        let n = cross(sub(corner(i, 1), corner(i, 0)), sub(corner(i, 2), corner(i, 0)));
        let l = dot(n, n).sqrt();
        n.map(|c| c / l)
    };
    for [ways, back] in by.values() {
        for (&(i, e), &(j, f)) in ways.iter().zip(back) {
            let (n, m) = (normal(i), normal(j));
            let turn = dot(n, m).clamp(-1.0, 1.0).acos() * 255.0 / std::f32::consts::PI;
            let hill = dot(n, sub(corner(j, f + 2), corner(i, e))) < 0.0;
            let byte = if hill && turn >= 0.1 { turn.clamp(1.0, 254.0) as u8 } else { 0 };
            (out[i].0[e], out[i].1[e]) = (byte, j as u16);
            (out[j].0[f], out[j].1[f]) = (byte, i as u16);
        }
    }
    out
}

/// Up to `MOST` primitives of `m`, in the order of `which`, as a kind 5 shape. Gives its place, its box and its
/// sphere's centre, and pushes what it wrote to `wrote`.
fn write_mesh(out: &mut Out, m: &Mesh, which: &[usize], notes: &mut Notes, wrote: &mut Vec<(Vec<Prim>, [f32; 3])>) -> Result<Option<(usize, Box3, [f32; 3])>> {
    // whole again after the thin ones are gone, as their corners may have made the box
    let mut prims: Vec<Prim> = which.iter().map(|&i| m.prims[i]).collect();
    let (b, step, mid, corners, vertices) = loop {
        if prims.is_empty() {
            return Ok(None);
        }
        let (low, high) = around(&prims, &m.positions);
        let b = (low.map(|c| c - PAST), high.map(|c| c + PAST));
        let (step, mid) = (scale(&b), middle(&b));
        // each position once, by what it is stored as
        let (mut slot, mut vertices): (HashMap<[i16; 3], u16>, Vec<[i16; 3]>) = Default::default();
        let mut corners = Vec::with_capacity(prims.len());
        for p in &prims {
            let mut at = [0xFFFFu16; 4];
            for (to, &v) in at.iter_mut().zip(&p.at[..p.corners()]) {
                let c = m.positions[v as usize];
                let q: [i16; 3] = std::array::from_fn(|k| ((c[k] - mid[k]) / step[k]).round().clamp(-32767.0, 32767.0) as i16);
                *to = *slot.entry(q).or_insert_with(|| {
                    vertices.push(q);
                    (vertices.len() - 1) as u16
                });
            }
            corners.push(at);
        }
        let line = |at: &[u16; 4]| {
            let [a, b, c] = [0, 1, 2].map(|k| vertices[at[k] as usize].map(i64::from));
            let (x, y): ([i64; 3], [i64; 3]) = (std::array::from_fn(|k| b[k] - a[k]), std::array::from_fn(|k| c[k] - a[k]));
            x[1] * y[2] == x[2] * y[1] && x[2] * y[0] == x[0] * y[2] && x[0] * y[1] == x[1] * y[0]
        };
        // the corners of a box in one plane, or the ends of a cylinder in one place
        let flat = |p: &Prim, at: &[u16; 4]| {
            let [a, b, c, d] = at.map(|v| vertices.get(v as usize).map_or([0; 3], |v| v.map(i64::from)));
            let [b, c, d] = [b, c, d].map(|x| -> [i64; 3] { std::array::from_fn(|k| x[k] - a[k]) });
            match p.kind {
                3 => b[0] * (c[1] * d[2] - c[2] * d[1]) + b[1] * (c[2] * d[0] - c[0] * d[2]) + b[2] * (c[0] * d[1] - c[1] * d[0]) == 0,
                4 => b == [0; 3],
                _ => false,
            }
        };
        let gone: Vec<bool> = prims.iter().zip(&corners).map(|(p, at)| if p.kind == 0 { line(at) } else { flat(p, at) }).collect();
        if !gone.contains(&true) {
            break (b, step, mid, corners, vertices);
        }
        for (p, _) in prims.iter().zip(&gone).filter(|g| *g.1) {
            *(if p.kind == 0 { &mut notes.thin } else { &mut notes.flat }) += 1;
        }
        let mut gone = gone.into_iter();
        prims.retain(|_| !gone.next().unwrap());
    };
    let pos: Vec<[f32; 3]> = vertices.iter().map(|q| std::array::from_fn(|k| q[k] as f32 * step[k] + mid[k])).collect();
    // the leaves' order is the primitives'
    let boxes: Vec<_> = prims.iter().map(|p| around([p], &m.positions)).collect();
    let mut tree = Tree { boxes: &boxes, most: 4, nodes: Vec::new() };
    let mut order: Vec<usize> = (0..prims.len()).collect();
    tree.build(&mut order, 0);
    let nodes = tree.nodes;
    let (prims, corners): (Vec<Prim>, Vec<[u16; 4]>) = order.iter().map(|&i| (prims[i], corners[i])).unzip();
    let sides = sides(&prims, &corners, &pos);
    let (mut rows, mut list, mut index) = (Vec::with_capacity(16 * prims.len()), Vec::new(), Vec::with_capacity(prims.len()));
    for ((p, at), (bytes, next)) in prims.iter().zip(&corners).zip(&sides) {
        let mut row = [0xFFu8; 16];
        let mut put = |o: usize, b: &[u8]| row[o..o + b.len()].copy_from_slice(b);
        put(3, &[p.kind]);
        match p.kind {
            0 => {
                put(0, bytes);
                put(4, &[at[0], at[1], at[2], next[0], next[1], next[2]].map(u16::to_le_bytes).concat());
            }
            3 => {
                put(0, &[0; 3]);
                put(4, &at.map(u16::to_le_bytes).concat());
            }
            k => {
                put(0, &at[0].to_le_bytes());
                put(2, &[0]);
                put(4, &p.radius.to_le_bytes());
                put(8, &(if k == 1 { 0 } else { at[1] }).to_le_bytes());
            }
        }
        rows.extend(row);
        let id = made(p.material);
        let n = list.iter().position(|&l| l == id).unwrap_or_else(|| {
            list.push(id);
            list.len() - 1
        });
        ensure!(n < 255, "more than 255 materials in one mesh");
        index.push(n as u8);
        notes.kinds[p.kind as usize] += 1;
        *notes.materials.entry(p.material as u8).or_default() += 1;
    }
    let far = prims.iter().flat_map(|p| reach(p, &m.positions).into_iter().map(|c| dot(sub(c, mid), sub(c, mid)).sqrt() + p.radius)).fold(0.0, f32::max);
    let o = out.add(&[0; 0x150]);
    out.head(o, [5, 0x41], &b, mid, far + MARGIN);
    out.put(o + 0x84, &(vertices.len() as u32).to_le_bytes());
    out.floats(o + 0x90, &[step[0], step[1], step[2], MARGIN_STEP]);
    out.floats(o + 0xA0, &[mid[0], mid[1], mid[2], MARGIN / 2.0]);
    out.put(o + 0xD0, &[(vertices.len() as u32).to_le_bytes(), (prims.len() as u32).to_le_bytes()].concat());
    out.put(o + 0xDA, &[1]);
    out.put(o + 0x120, &[list.len() as u8]);
    let vertices: Vec<u8> = vertices.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    for (at, bytes) in [(0xB0, vertices), (0x88, rows), (0xF0, list.iter().flat_map(|m| m.to_le_bytes()).collect()), (0x118, index)] {
        let to = out.add(&bytes);
        out.ptr(o + at, to);
    }
    let to = out.tree(&b, &nodes);
    out.ptr(o + 0x130, to);
    wrote.push((prims, step));
    Ok(Some((o, b, mid)))
}

/// What a mesh was made from: its flags, positions, and per mesh written its primitives in order and its step.
type Wrote<'a> = (&'a Mesh, Vec<(Vec<Prim>, [f32; 3])>);

/// The meshes as a `.zbn` resource, all of it virtual block.
fn write(meshes: &[Mesh]) -> Result<(Vec<u8>, Notes, Vec<Wrote<'_>>)> {
    let mut out = Out::default();
    let (root, page) = (out.add(&[0; 0xB0]), out.add(&[0; 0x20]));
    let (notes, all) = group(&mut out, root, meshes)?;
    out.ptr(root + 0x08, page);
    let len = grown(out.d.len(), out.d.len(), &out.parts);
    out.d.resize(len, 0);
    // one memory block, or two when it is whole 64 KiB and a rest
    out.put(page + 8, &[if len > 0x1_0000 && len % 0x1_0000 != 0 { 2 } else { 1 }]);
    Ok((out.d, notes, all))
}

/// The meshes as the kind 6 shape at `root`, whose 0xB0 bytes are there.
fn group<'a>(out: &mut Out, root: usize, meshes: &'a [Mesh]) -> Result<(Notes, Vec<Wrote<'a>>)> {
    let (mut notes, mut all) = (Notes::default(), Vec::new());
    // place, box, sphere's centre and flags of each
    let mut children = Vec::new();
    for m in meshes.iter().filter(|m| !m.prims.is_empty()) {
        // the pieces are the leaves of a tree too
        let boxes: Vec<_> = m.prims.iter().map(|p| around([p], &m.positions)).collect();
        let mut tree = Tree { boxes: &boxes, most: MOST, nodes: Vec::new() };
        let mut order: Vec<usize> = (0..m.prims.len()).collect();
        tree.build(&mut order, 0);
        let mut wrote = Vec::new();
        for (_, first, n) in tree.nodes.iter().filter(|n| n.2 > 0) {
            if let Some(c) = write_mesh(out, m, &order[*first..first + n], &mut notes, &mut wrote)? {
                let (flags, known) = pair(m.flags);
                if !known {
                    *notes.flags.entry(m.flags).or_default() += 1;
                }
                children.push((c, flags));
            }
        }
        notes.lost = (notes.lost.0 + m.lost.0, notes.lost.1 | m.lost.1);
        all.push((m, wrote));
    }
    ensure!(!children.is_empty(), "no collision in it");
    // a tree over them has a node less than twice as many, and a node's number is a u16
    ensure!(children.len() <= MOST_MESHES, "{} meshes in one file, and the most is {MOST_MESHES}: split it", children.len());
    notes.meshes = children.len();
    let n = children.len();
    let boxes: Vec<_> = children.iter().map(|c| c.0 .1).collect();
    let b = boxes.iter().copied().fold(NOTHING, join);
    let (mid, size) = (middle(&b), sub(b.1, b.0));
    out.head(root, [6, 0x01], &b, mid, dot(size, size).sqrt() / 2.0);
    // the middle of its children's middles, each of weight 1, and how hard that is to turn
    let heavy: [f32; 3] = std::array::from_fn(|k| (children.iter().map(|c| c.0 .2[k] as f64).sum::<f64>() / n as f64) as f32);
    let off: [f32; 3] = std::array::from_fn(|k| (children.iter().map(|c| ((c.0 .2[k] - heavy[k]) as f64).powi(2)).sum::<f64>() / n as f64) as f32);
    out.floats(root + 0x50, &heavy);
    out.floats(root + 0x60, &[1.0 + off[1] + off[2], 1.0 + off[0] + off[2], 1.0 + off[0] + off[1], n as f32]);
    let list = out.add(&children.iter().flat_map(|c| (0x5000_0000 + c.0 .0 as u64).to_le_bytes()).collect::<Vec<u8>>());
    let mut own = IDENTITY;
    own[15] = 0.0;
    let own: Vec<u8> = own.iter().flat_map(|f| f.to_le_bytes()).collect();
    let matrices = out.add(&own.repeat(n));
    let flags = out.add(&children.iter().flat_map(|c| [c.1 .0.to_le_bytes(), c.1 .1.to_le_bytes()].concat()).collect::<Vec<u8>>());
    for (at, to) in [(0x70, list), (0x78, matrices), (0x80, matrices), (0x88, flags)] {
        out.ptr(root + at, to);
    }
    out.put(root + 0x98, &[n as u16, n as u16, 5].map(u16::to_le_bytes).concat());
    if n > 5 {
        let mut tree = Tree { boxes: &boxes, most: 1, nodes: Vec::new() };
        let mut order: Vec<usize> = (0..n).collect();
        tree.build(&mut order, 0);
        for node in tree.nodes.iter_mut().filter(|n| n.2 > 0) {
            node.1 = order[node.1];
        }
        let to = out.tree(&b, &tree.nodes);
        out.ptr(root + 0xA0, to);
    }
    Ok((notes, all))
}

/// Compares each primitive read back with the one it was made from.
fn check(back: Vec<bound::Mesh>, all: &[Wrote]) -> Result<()> {
    let from: Vec<_> = all.iter().flat_map(|(m, w)| w.iter().map(move |w| (m, w))).collect();
    ensure!(back.len() == from.len(), "{} meshes read back, of {}", back.len(), from.len());
    for (i, (b, (m, (prims, step)))) in back.iter().zip(from).enumerate() {
        ensure!(b.prims.len() == prims.len(), "mesh {i}: {} primitives read back, of {}", b.prims.len(), prims.len());
        // half a step, and what a float of that size can't tell apart
        let near = |x: [f32; 3], y: [f32; 3]| (0..3).all(|k| (x[k] - y[k]).abs() <= step[k] * 0.51 + y[k].abs() * 3e-7 + 1e-6);
        for (j, (b_, p)) in b.prims.iter().zip(prims).enumerate() {
            let same = b_.kind == p.kind
                && b_.radius == p.radius
                && b_.material == made(p.material)
                && (0..p.corners()).all(|k| near(b.positions[b_.at[k] as usize], m.positions[p.at[k] as usize]));
            ensure!(same, "mesh {i}, primitive {j}: read back it is not the one of the source");
        }
    }
    Ok(())
}

/// GTA V's `.ybn` `d`, or the collision inside a `.ydr`, as a sized resource file (`VRES`) of a GTA VI `.zbn`, moved by `to`.
pub fn convert(d: &[u8], to: &[f32; 16]) -> Result<(Vec<u8>, Notes)> {
    resource(&read(d, to)?)
}

fn resource(meshes: &[Mesh]) -> Result<(Vec<u8>, Notes)> {
    let (z, notes, all) = write(meshes)?;
    bound::meshes(&z, z.len()).and_then(|b| check(b, &all)).context("the .zbn made is wrong, so nothing was written")?;
    Ok(([&b"VRES"[..], &[1, z.len() as u32, 0].map(u32::to_le_bytes).concat(), &z].concat(), notes))
}

/// The box around the collision in GTA V's `d`, moved by `to`.
pub fn reaches(d: &[u8], to: &[f32; 16]) -> Result<Box3> {
    Ok(read(d, to)?.iter().map(|m| around(&m.prims, &m.positions)).fold(NOTHING, join))
}

/// What you can stand on of a collision file, moved by `to`.
pub fn tops(d: &[u8], to: &[f32; 16]) -> Result<Vec<groundcut::Face>> {
    Ok(groundcut::tops_of(read(d, to)?.iter().map(|m| (&m.prims[..], &m.positions[..]))))
}

/// How much of a collision file `convert_near` kept.
#[derive(Default, Debug)]
pub struct Cut {
    /// square metres of triangles and boxes in the file, and of those left
    pub all: f32,
    pub kept: f32,
    /// primitives that are gone, all of them or in part
    pub gone: usize,
}

/// The area of a box, from the corners `reach` gives.
fn box_area(c: &[[f32; 3]]) -> f32 {
    // the corners next to the first are the ones across from the other three
    let [a, b, d] = [5, 6, 7].map(|k| dot(sub(c[k], c[0]), sub(c[k], c[0])).sqrt());
    2.0 * (a * b + b * d + d * a)
}

/// As `convert`, with only what is near what the mod shows. None when nothing is.
pub fn convert_near(d: &[u8], to: &[f32; 16], near: &Near) -> Result<(Option<Vec<u8>>, Cut)> {
    let mut meshes = read(d, to)?;
    let mut cut = Cut::default();
    for m in &mut meshes {
        let size = |positions: &[[f32; 3]], t: [u32; 3]| groundcut::area(&t.map(|v| positions[v as usize])).0;
        for p in std::mem::take(&mut m.prims) {
            if p.kind != 0 {
                let size = if p.kind == 3 { box_area(&reach(&p, &m.positions)) } else { 0.0 };
                cut.all += size;
                if near.touches(&around([&p], &m.positions)) {
                    cut.kept += size;
                    m.prims.push(p);
                } else {
                    cut.gone += 1;
                }
                continue;
            }
            let (t, mut left) = ([p.at[0], p.at[1], p.at[2]], Vec::new());
            cut.all += size(&m.positions, t);
            cut.gone += usize::from(!near.cut(&mut m.positions, t, &mut left));
            for t in left {
                cut.kept += size(&m.positions, t);
                m.prims.push(Prim { at: [t[0], t[1], t[2], t[2]], ..p });
            }
        }
    }
    meshes.retain(|m| !m.prims.is_empty());
    Ok(if meshes.is_empty() { (None, cut) } else { (Some(resource(&meshes)?.0), cut) })
}

/// Where a model's root points to its collision.
const INSIDE: usize = 0xC8;

/// The collision of GTA V's `d` (a `.ybn` or a `.ydr`), moved by `to`, inside a GTA VI model: `zdr` is a decoded `.zdr`
/// whose virtual block is `virt` bytes. Gives the two blocks, the new size of the virtual one, and the notes. The
/// collision goes after what is there, so nothing of the model moves. What collision it had stays in the file, unused.
pub fn inside(zdr: &[u8], virt: usize, d: &[u8], to: &[f32; 16]) -> Result<(Vec<u8>, usize, Notes)> {
    ensure!(virt % 16 == 0 && virt >= 0x100 && virt <= zdr.len(), "a virtual block of {virt} bytes in a .zdr of {}: it is damaged", zdr.len());
    let r = R { d: zdr, virt };
    ensure!(r.ptr(0x50)?.is_some() && r.ptr(0x08)?.is_some(), "no model at its start: give a .zdr");
    r.ptr(INSIDE).context("no model at its start: give a .zdr")?;
    let meshes = read(d, to)?;
    let mut out = Out { d: zdr[..virt].to_vec(), parts: Vec::new() };
    let root = out.add(&[0; 0xB0]);
    let (notes, all) = group(&mut out, root, &meshes)?;
    out.ptr(INSIDE, root);
    // the model's page map has a slot for each memory block it had, so it keeps as many: whole 64 KiB are one, and with
    // a rest two
    let two = |len: usize| len > 0x1_0000 && len % 0x1_0000 != 0;
    let mut len = grown(virt, out.d.len(), &out.parts);
    if two(virt) && !two(len) {
        len += 16;
    }
    ensure!(len < 0x1000_0000, "the model would be {} MB with this collision, too large for its pointers", len >> 20);
    out.d.resize(len, 0);
    out.d.extend(&zdr[virt..]);
    bound::meshes_at(&out.d, len, root).and_then(|b| check(b, &all)).context("the collision made is wrong, so nothing was written")?;
    Ok((out.d, len, notes))
}

/// `inside` for a file: a loose resource (`RSC8`) or a sized one (`VRES`), and the same kind comes out.
fn into_file(zdr: &[u8], d: &[u8], to: &[f32; 16]) -> Result<(Vec<u8>, Notes)> {
    if let Some((virt, blocks)) = crate::modpack::sized(zdr) {
        let (blocks, virt, notes) = inside(blocks, virt as usize, d, to)?;
        return Ok(([&b"VRES"[..], &[1, virt as u32, (blocks.len() - virt) as u32].map(u32::to_le_bytes).concat(), &blocks].concat(), notes));
    }
    let (virt, blocks) = write::read_loose(zdr).context("give a .zdr from `vicerpf cat --loose`, or a sized resource file")?;
    let (blocks, virt, notes) = inside(blocks, virt as usize, d, to)?;
    Ok((write::loose_resource(&zdr[8..16], &blocks, Some(virt as u64))?, notes))
}

/// The spot of a whole map is no use for the collision in a `.ydr` or a `.yft`, which is around the model's own zero point.
fn fits(d: &[u8], into: bool, spot: Option<Spot>) -> Result<()> {
    let kind = [(ydr::YDR, ".ydr"), (yft::YFT, ".yft")].into_iter().find(|k| d.get(4..8) == Some(&k.0.to_le_bytes()[..]));
    let Some((_, kind)) = kind else { return Ok(()) };
    ensure!(!(into && spot.is_some()), "the collision in a {kind} already fits its model: leave out --from, --at and --turn with --into");
    ensure!(spot.is_none_or(|s| s.from == [0.0; 3]), "the collision in a {kind} is around the model's own zero point, not the map's: use --into with the model's .zdr, or --from=0,0,0 with --at and --turn where the model stands");
    Ok(())
}

/// `vicerpf gta5 collision`: writes the `.zbn` to `out`, or the model `into` with the collision inside, moved to `spot`,
/// and says what was left out or changed.
pub fn print(from: &Path, into: Option<&Path>, out: &Path, spot: Option<Spot>, json: bool) -> Result<()> {
    let shown = || from.display().to_string();
    let want = if into.is_some() { "zdr" } else { "zbn" };
    ensure!(out.extension().is_some_and(|e| e.eq_ignore_ascii_case(want)), "{}: give the .{want} file to write", out.display());
    ensure!(!out.exists(), "{} is there already: give another name", out.display());
    let (d, to) = (std::fs::read(from).with_context(shown)?, spot.map_or(IDENTITY, |s| s.matrix()));
    fits(&d, into.is_some(), spot).with_context(shown)?;
    let (file, n) = match into {
        Some(zdr) => into_file(&std::fs::read(zdr).with_context(|| zdr.display().to_string())?, &d, &to).with_context(|| format!("{} into {}", from.display(), zdr.display()))?,
        None => convert(&d, &to).with_context(shown)?,
    };
    let bytes = file.len();
    ydr::write_new(&[(out, file)])?;
    let kinds: Vec<(&str, usize)> = NAMES.into_iter().zip(n.kinds).filter(|k| k.1 > 0).collect();
    if json {
        println!("{}", serde_json::json!({ "file": crate::shown(out), "bytes": bytes, "meshes": n.meshes, "shapes": kinds.iter().copied().collect::<BTreeMap<_, _>>(),
            "materials": n.materials.iter().map(|(&k, c)| serde_json::json!({ "gta5": k, "gta6": material(k).0, "known": material(k).1, "shapes": c })).collect::<Vec<_>>(),
            "left_out": { "thin_triangles": n.thin, "flat_shapes": n.flat }, "flags_not_known": n.flags.iter().map(|(&f, c)| serde_json::json!({ "gta5": f.0, "gta5_meets": f.1, "gta6": pair(f).0 .0, "gta6_meets": pair(f).0 .1, "meshes": c })).collect::<Vec<_>>(),
            "material_bits_lost": { "shapes": n.lost.0, "bits": n.lost.1 } }));
        return Ok(());
    }
    let plural = |k: &str, c: usize| match (c, k) { (1, _) => format!("1 {k}"), (_, "box") => format!("{c} boxes"), _ => format!("{c} {k}s") };
    println!("{}: {} ({})", out.display(), kinds.iter().map(|&(k, c)| plural(k, c)).collect::<Vec<_>>().join(", "), if n.meshes == 1 { "1 mesh".to_string() } else { format!("{} meshes", n.meshes) });
    for (&k, c) in &n.materials {
        let (name, known) = material(k);
        println!("  material {k}: {name}, {c}{}", if known { "" } else { " (a number vicerpf does not know)" });
    }
    if n.thin > 0 {
        println!("  left out: {} too thin to have a side", plural("triangle", n.thin));
    }
    if n.flat > 0 {
        println!("  left out: {} too thin for how long and sloping it is", if n.flat == 1 { "1 box or cylinder".to_string() } else { format!("{} boxes or cylinders", n.flat) });
    }
    for (&f, c) in &n.flags {
        let ((is, meets), _) = pair(f);
        println!("  flags 0x{:X} that meet 0x{:X} have no match: {} written with 0x{is:X} that meet 0x{meets:X}", f.0, f.1, if *c == 1 { "1 mesh".to_string() } else { format!("{c} meshes") });
    }
    if n.lost.0 > 0 {
        println!("  {} with more on the material than its number and room (bits 0x{:X}): not carried over", plural("shape", n.lost.0), n.lost.1);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A quarter turn about z (x to y), then moved by (10, 20, 30).
    const TURNED: [f32; 16] = [0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 20.0, 30.0, 1.0];

    /// A GTA V primitive: its type, the u16s it has, and its radius.
    fn row(kind: u8, u16s: &[(usize, u16)], radius: Option<f32>) -> [u8; 16] {
        let mut r = [0; 16];
        if let Some(f) = radius {
            r[4..8].copy_from_slice(&f.to_le_bytes());
        }
        u16s.iter().for_each(|&(o, v)| r[o..o + 2].copy_from_slice(&v.to_le_bytes()));
        r[0] = kind;
        r
    }
    fn tri(a: u16, b: u16, c: u16) -> [u8; 16] {
        // no neighbours
        row(0, &[(4, a), (6, b), (8, c), (10, 0xFFFF), (12, 0xFFFF), (14, 0xFFFF)], None)
    }
    fn cube(at: [u16; 4]) -> [u8; 16] {
        row(3, &[(4, at[0]), (6, at[1]), (8, at[2]), (10, at[3])], None)
    }

    /// A GTA V mesh shape (kind 8) of positions in centimetres. `index` counts to `materials` for each row.
    fn mesh(o: &mut Out, positions: &[[i16; 3]], rows: &[[u8; 16]], materials: &[u32], index: &[u8]) -> usize {
        let at = o.add(&[0; 0x150]);
        o.put(at + 0x10, &[8]);
        o.floats(at + 0x90, &[0.01; 3]);
        o.put(at + 0xD0, &[(positions.len() as u32).to_le_bytes(), (rows.len() as u32).to_le_bytes()].concat());
        o.put(at + 0x120, &[materials.len() as u8]);
        let positions: Vec<u8> = positions.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let materials: Vec<u8> = materials.iter().flat_map(|&m| (m as u64).to_le_bytes()).collect();
        for (to, b) in [(0xB0, positions), (0x88, rows.concat()), (0xF0, materials), (0x118, index.to_vec())] {
            let b = o.add(&b);
            o.ptr(at + to, b);
        }
        at
    }

    /// A GTA V shape that is no mesh: lowest, highest, radius, margin and material.
    fn simple(o: &mut Out, kind: u8, low: [f32; 3], high: [f32; 3], [radius, margin]: [f32; 2], material: u32) -> usize {
        let at = o.add(&[0; 0x80]);
        o.put(at + 0x10, &[kind]);
        o.floats(at + 0x14, &[radius]);
        o.floats(at + 0x20, &[high[0], high[1], high[2], margin, low[0], low[1], low[2]]);
        o.floats(at + 0x40, &middle(&(low, high)));
        o.put(at + 0x4C, &material.to_le_bytes());
        at
    }

    fn composite(o: &mut Out, at: usize, children: &[(usize, [f32; 16], u32)]) {
        o.put(at + 0x10, &[10]);
        o.put(at + 0xA0, &(children.len() as u16).to_le_bytes());
        let list = o.add(&children.iter().flat_map(|c| (0x5000_0000 + c.0 as u64).to_le_bytes()).collect::<Vec<u8>>());
        let matrices = o.add(&children.iter().flat_map(|c| c.1).flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
        let flags = o.add(&children.iter().flat_map(|c| [c.2, u32::MAX]).flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
        [(0x70, list), (0x78, matrices), (0x90, flags)].into_iter().for_each(|(to, b)| o.ptr(at + to, b));
    }

    /// A `.ybn` of a composite over the shapes `f` makes.
    fn ybn(f: impl FnOnce(&mut Out) -> Vec<(usize, [f32; 16], u32)>) -> Vec<u8> {
        let mut o = Out::default();
        o.add(&[0; 0xB0]);
        let children = f(&mut o);
        composite(&mut o, 0, &children);
        ytd::resource(YBN, o.d, Vec::new())
    }

    /// A `.ybn` of one box around `at`, `half` its size.
    pub(crate) fn box_at(at: [f32; 3], half: [f32; 3]) -> Vec<u8> {
        let mut m = IDENTITY;
        m[12..15].copy_from_slice(&at);
        ybn(|o| vec![(simple(o, 3, half.map(|c| -c), half, [half.into_iter().fold(0.0, f32::hypot), 0.0], 1), m, 0x3E)])
    }

    /// The `.zbn` made of `d` without the 16 bytes before it, its meshes, and the notes.
    fn made_of(d: &[u8]) -> (Vec<u8>, Vec<bound::Mesh>, Notes) {
        let (f, notes) = convert(d, &IDENTITY).unwrap();
        assert_eq!(f[..8], *b"VRES\x01\0\0\0");
        assert_eq!(f[8..16], [(f.len() as u32 - 16).to_le_bytes(), [0; 4]].concat());
        let z = f[16..].to_vec();
        let meshes = bound::meshes(&z, z.len()).unwrap();
        (z, meshes, notes)
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 0.001)
    }
    fn corners(m: &bound::Mesh, p: &Prim) -> Vec<[f32; 3]> {
        p.at[..p.corners()].iter().map(|&v| m.positions[v as usize]).collect()
    }
    /// The children of the root: where each is.
    fn children(r: &R) -> Vec<usize> {
        let list = r.ptr(0x70).unwrap().unwrap();
        (0..r.u16(0x98).unwrap() as usize).map(|i| r.ptr(list + 8 * i).unwrap().unwrap()).collect()
    }

    /// Goes down the tree at `t` and asserts that the leaves hold each of `boxes` once, in every box on the way.
    fn holds(r: &R, t: usize, boxes: &[Box3]) {
        let (mid, step) = (r.f3(t + 0x20).unwrap(), r.f3(t + 0x40).unwrap());
        let (nodes, n) = (r.ptr(t + 0x50).unwrap().unwrap(), r.u32(t + 0x58).unwrap() as usize);
        let mut seen = vec![0; boxes.len()];
        let mut over: Vec<(usize, Box3)> = Vec::new();
        for i in 0..n {
            over.retain(|o| o.0 > i);
            let o = nodes + 16 * i;
            let at = |k: usize| r.i16(o + 2 * k).unwrap() as f32 * step[k % 3] + mid[k % 3];
            let own = ([0, 1, 2].map(at), [3, 4, 5].map(at));
            let (a, b) = (r.u16(o + 12).unwrap() as usize, r.u16(o + 14).unwrap() as usize);
            if b == 0 {
                assert!(over.iter().all(|o| i + a <= o.0), "node {i} ends after the one it is in");
                over.push((i + a, own));
                continue;
            }
            for p in a..a + b {
                seen[p] += 1;
                for b in over.iter().map(|o| &o.1).chain([&own]) {
                    assert!((0..3).all(|k| b.0[k] <= boxes[p].0[k] && b.1[k] >= boxes[p].1[k]), "{p} is outside node {i} or one over it");
                }
            }
        }
        assert!(seen.iter().all(|&s| s == 1), "not each once: {seen:?}");
    }

    #[test]
    fn only_what_is_near_the_mod_goes_along() {
        // a floor of 200 m by 200 m, a box on it and one 90 m away
        let cube_at = |x: i16| [[x, 0, 0], [x + 100, 100, 0], [x + 100, 0, 100], [x, 100, 100]];
        let at = [[[-10000, -10000, 0], [10000, -10000, 0], [10000, 10000, 0], [-10000, 10000, 0]], cube_at(100), cube_at(9000)].concat();
        let d = ybn(|o| vec![(mesh(o, &at, &[tri(0, 1, 2), tri(0, 2, 3), cube([4, 5, 6, 7]), cube([8, 9, 10, 11])], &[1], &[0; 4]), IDENTITY, 0x3C)]);
        // the mod shows 4 m by 4 m
        let near = |z: f32| {
            let mut n = Near::new(vec![reaches(&d, &IDENTITY).unwrap()]);
            for f in [[[0.0, 0.0, z], [4.0, 0.0, z], [4.0, 4.0, z]], [[0.0, 0.0, z], [4.0, 4.0, z], [0.0, 4.0, z]]] {
                n.add(&f).unwrap();
            }
            n
        };
        let (made, cut) = convert_near(&d, &IDENTITY, &near(0.2)).unwrap();
        assert!((cut.all - 40012.0).abs() < 1.0 && (42.0..106.0).contains(&cut.kept) && cut.gone == 3, "{cut:?}");
        let z = &made.unwrap()[16..];
        let m = bound::meshes(z, z.len()).unwrap();
        let count = |kind: u8| m.iter().flat_map(|m| &m.prims).filter(|p| p.kind == kind).count();
        assert_eq!(count(3), 1);
        assert!(count(0) > 2);
        assert!(m.iter().flat_map(|m| m.prims.iter().flat_map(|p| corners(m, p))).all(|p| p[0].abs() < 9.0 && p[1].abs() < 9.0));
        // all of it is 50 m under the mod
        let (made, cut) = convert_near(&d, &IDENTITY, &near(50.0)).unwrap();
        assert!(made.is_none() && cut.kept == 0.0 && cut.gone == 4, "{cut:?}");
    }

    #[test]
    fn triangles_keep_their_place_side_material_and_room() {
        // a ridge: two sides that meet at a right angle over 0-1, and a floor that meets the second from below
        let at = [[0, 0, 0], [0, 100, 0], [100, 0, -100], [-100, 0, -100], [-300, 0, -100]];
        let d = ybn(|o| vec![(mesh(o, &at, &[tri(1, 0, 2), tri(0, 1, 3), tri(3, 1, 4)], &[0xAB03_0104, 1], &[0, 1, 0]), TURNED, 0x3C)]);
        let (z, m, notes) = made_of(&d);
        assert_eq!((m.len(), notes.meshes, notes.kinds, notes.thin), (1, 1, [3, 0, 0, 0, 0], 0));
        assert_eq!(notes.materials, BTreeMap::from([(1, 1), (4, 2)]));
        assert_eq!(notes.lost, (2, 0xAB00_0100), "of 0xAB030104, which two triangles have");
        let find = |t: [usize; 3]| {
            let t = t.map(|v| place(&TURNED, at[v].map(|c: i16| c as f32 / 100.0)));
            m[0].prims.iter().position(|p| corners(&m[0], p).iter().zip(t).all(|(&a, b)| close(a, b))).unwrap()
        };
        let [a, b, c] = [[1, 0, 2], [0, 1, 3], [3, 1, 4]].map(find);
        // the room stays, GTA V's other bits go
        assert_eq!([a, b, c].map(|i| m[0].prims[i].material), [0x3_0000 | material_id("ROAD_TARMAC") as u64, material_id("ROAD_CONCRETE") as u64, 0x3_0000 | material_id("ROAD_TARMAC") as u64]);
        let r = R { d: &z, virt: z.len() };
        let (o, flags) = (children(&r)[0], r.ptr(0x88).unwrap().unwrap());
        assert_eq!((r.u32(flags).unwrap(), r.u32(flags + 8).unwrap(), r.u32(flags + 12).unwrap()), (0x3C, 0x07D3_3E40, 0x20));
        let rows = r.ptr(o + 0x88).unwrap().unwrap();
        let sides = |i: usize| (r.bytes(rows + 16 * i, 3).unwrap().to_vec(), [10, 12, 14].map(|k| r.u16(rows + 16 * i + k).unwrap()));
        // a quarter turn is 127 of 255; b's side 1-3 meets c in a hollow or a hill, whichever: the same byte on both
        assert_eq!(sides(a), (vec![127, 0xFF, 0xFF], [b as u16, 0xFFFF, 0xFFFF]));
        let (of_b, of_c) = (sides(b), sides(c));
        assert_eq!((of_b.0[0], of_b.1), (127, [a as u16, c as u16, 0xFFFF]));
        assert_eq!((of_c.0[0], of_c.1), (of_b.0[1], [b as u16, 0xFFFF, 0xFFFF]));
    }

    #[test]
    fn a_moved_file_stands_at_its_spot() {
        let at = [[0, 0, 0], [0, 100, 0], [100, 0, -100]];
        let d = ybn(|o| vec![(mesh(o, &at, &[tri(1, 0, 2)], &[1], &[0]), IDENTITY, 0x3E)]);
        let spot = Spot { from: [1.0, 0.0, -1.0], at: [1000.0, -200.0, 5.0], turn: 90.0 };
        let z = convert(&d, &spot.matrix()).unwrap().0.split_off(16);
        let m = bound::meshes(&z, z.len()).unwrap();
        // the corner at `from` lands on `at`; what was west of it is now south
        for (c, want) in corners(&m[0], &m[0].prims[0]).into_iter().zip([[999.0, -201.0, 6.0], [1000.0, -201.0, 6.0], [1000.0, -200.0, 5.0]]) {
            assert!(close(c, want), "{c:?}, not {want:?}");
        }
    }

    #[test]
    fn collision_in_a_model_does_not_take_the_spot_of_a_map() {
        let file = |v: u32| [&b"RSC7"[..], &v.to_le_bytes()].concat();
        let spot = |x| Some(Spot { from: [x, 0.0, 0.0], at: [1.0, 2.0, 3.0], turn: 90.0 });
        assert!(fits(&file(ydr::YDR), false, spot(5.0)).unwrap_err().to_string().contains("--into"));
        // in the model any spot would move it away from what you see, also one from 0,0,0
        for x in [0.0, 5.0] {
            assert!(fits(&file(ydr::YDR), true, spot(x)).unwrap_err().to_string().contains("leave out"));
        }
        assert!(fits(&file(yft::YFT), false, spot(5.0)).unwrap_err().to_string().contains("in a .yft is around"));
        fits(&file(ydr::YDR), true, None).unwrap();
        fits(&file(43), true, spot(5.0)).unwrap();
        for (v, s) in [(ydr::YDR, spot(0.0)), (ydr::YDR, None), (43, spot(5.0))] {
            fits(&file(v), false, s).unwrap();
        }
        fits(b"RSC", false, spot(5.0)).unwrap();
    }

    #[test]
    fn a_hollow_side_is_0_and_a_flat_one_too() {
        let v = [[0, 0, 0], [0, 100, 0], [100, 0, 100], [-100, 0, 100], [100, 100, 100]];
        let pos = v.map(|p: [i16; 3]| p.map(f32::from));
        let p = Prim { kind: 0, at: [0; 4], radius: 0.0, material: 0 };
        // a valley over 0-1, and 1-2 flat with the next
        let s = sides(&[p; 3], &[[1, 0, 2, 0xFFFF], [0, 1, 3, 0xFFFF], [1, 2, 4, 0xFFFF]], &pos);
        assert_eq!(s[0], ([0, 0xFF, 0], [1, 0xFFFF, 2]));
        assert_eq!(s[1].0[0], 0);
        assert_eq!(s[2], ([0, 0xFF, 0xFF], [0, 0xFFFF, 0xFFFF]));
    }

    /// One of each type in a mesh and one of each shape that is no mesh, all under a turn.
    #[test]
    fn every_type_of_shape_is_converted() {
        let at = [[0, 0, 0], [0, 0, 200], [100, 100, 0], [100, 0, 100], [0, 100, 100]];
        let d = ybn(|o| {
            let rows = [row(1, &[(2, 1)], Some(0.5)), row(2, &[(2, 0), (8, 1)], Some(0.25)), row(4, &[(2, 1), (8, 0)], Some(0.75)), cube([0, 2, 3, 4])];
            let mut c = vec![(mesh(o, &at, &rows, &[55], &[0; 4]), TURNED, 0x3E)];
            let one = [1.0; 3];
            c.push((simple(o, 0, [-1.0; 3], one, [1.0, 1.0], 1), TURNED, 0x3E));
            c.push((simple(o, 1, [-0.5, -2.0, -0.5], [0.5, 2.0, 0.5], [2.0, 0.5], 2), TURNED, 0x3E));
            c.push((simple(o, 3, [-1.0, -2.0, -3.0], [1.0, 2.0, 3.0], [3.7, 0.04], 69), TURNED, 0x3E));
            c.push((simple(o, 12, [-0.2, -1.0, -1.0], [0.2, 1.0, 1.0], [1.0, 0.2], 4), TURNED, 0x3E));
            c.push((simple(o, 13, [-0.5, -2.0, -0.5], [0.5, 2.0, 0.5], [2.1, 0.04], 4), TURNED, 0x02));
            c
        });
        let (z, m, notes) = made_of(&d);
        // the mesh, the shapes of flags 0x3E in one more, the one of 0x02
        assert_eq!((m.len(), notes.kinds), (3, [0, 2, 2, 2, 3]));
        let all: Vec<(u8, f32, Vec<[f32; 3]>, u64)> = m.iter().flat_map(|m| m.prims.iter().map(|p| (p.kind, p.radius, corners(m, p), p.material))).collect();
        let has = |kind: u8, radius: f32, at: &[[f32; 3]], material: u64| {
            let at: Vec<_> = at.iter().map(|&p| place(&TURNED, p)).collect();
            all.iter().any(|a| a.0 == kind && (a.1 - radius).abs() < 1e-6 && at.iter().all(|&p| a.2.iter().any(|&q| close(p, q))) && a.3 == made(material))
        };
        assert!(has(1, 0.5, &[[0.0, 0.0, 2.0]], 55));
        assert!(has(2, 0.25, &[[0.0; 3], [0.0, 0.0, 2.0]], 55));
        assert!(has(4, 0.75, &[[0.0; 3], [0.0, 0.0, 2.0]], 55));
        assert!(has(3, 0.0, &[[0.0; 3], [1.0, 1.0, 0.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]], 55));
        assert!(has(1, 1.0, &[[0.0; 3]], 1));
        assert!(has(2, 0.5, &[[0.0, -1.5, 0.0], [0.0, 1.5, 0.0]], 2));
        assert!(has(3, 0.0, &[[-1.0, -2.0, -3.0], [1.0, 2.0, -3.0], [1.0, -2.0, 3.0], [-1.0, 2.0, 3.0]], 69));
        assert!(has(4, 1.0, &[[-0.2, 0.0, 0.0], [0.2, 0.0, 0.0]], 4));
        assert!(has(4, 0.5, &[[0.0, -2.0, 0.0], [0.0, 2.0, 0.0]], 4));
        // the boxes around them hold them
        let r = R { d: &z, virt: z.len() };
        for (o, m) in children(&r).into_iter().zip(&m) {
            let boxes: Vec<Box3> = m.prims.iter().map(|p| around([p], &m.positions)).collect();
            holds(&r, r.ptr(o + 0x130).unwrap().unwrap(), &boxes);
            let (high, low, all) = (r.f3(o + 0x20).unwrap(), r.f3(o + 0x30).unwrap(), boxes.into_iter().fold(NOTHING, join));
            assert!((0..3).all(|k| low[k] < all.0[k] && all.0[k] - low[k] < 0.002 && high[k] > all.1[k] && high[k] - all.1[k] < 0.002));
        }
    }

    #[test]
    fn a_mirrored_shape_is_still_the_right_way_out() {
        let mut mirrored = IDENTITY;
        (mirrored[0], mirrored[5], mirrored[10]) = (-2.0, 2.0, 2.0);
        let at = [[0, 0, 0], [100, 0, 0], [0, 100, 0], [100, 100, 0], [100, 0, 100], [0, 100, 100]];
        let d = ybn(|o| vec![(mesh(o, &at, &[tri(0, 1, 2), cube([0, 3, 4, 5]), row(1, &[(2, 0)], Some(0.5))], &[1], &[0; 3]), mirrored, 0x3E)]);
        let (_, m, _) = made_of(&d);
        for p in &m[0].prims {
            let c = corners(&m[0], p);
            match p.kind {
                0 => assert!(cross(sub(c[1], c[0]), sub(c[2], c[0]))[2] > 0.0, "it faced up"),
                1 => assert_eq!(p.radius, 1.0),
                _ => assert!(dot(sub(c[1], c[0]), cross(sub(c[2], c[0]), sub(c[3], c[0]))) < 0.0),
            }
        }
    }

    #[test]
    fn thin_triangles_are_left_out_and_counted() {
        let at = [[0, 0, 0], [100, 0, 0], [0, 100, 0], [200, 0, 0]];
        // one names a corner twice, one has all three on a line
        let of = |rows: &[[u8; 16]]| ybn(|o| vec![(mesh(o, &at, rows, &[1], &vec![0; rows.len()]), IDENTITY, 0x3E)]);
        let (_, m, notes) = made_of(&of(&[tri(0, 1, 1), tri(0, 1, 2), tri(0, 1, 3)]));
        assert_eq!((m[0].prims.len(), notes.kinds[0], notes.thin), (1, 1, 2));
        assert_eq!(convert(&of(&[tri(0, 1, 1)]), &IDENTITY).unwrap_err().to_string(), "no collision in it");
    }

    /// 20,000 triangles: over what one mesh may have, and over 64 KiB.
    #[test]
    fn a_large_mesh_is_split_and_no_piece_lies_across_two_memory_blocks() {
        let at: Vec<[i16; 3]> = (0..101 * 101).map(|i| [i % 101 * 100, i / 101 * 100, (i * 7 % 13) * 20]).collect();
        let rows: Vec<[u8; 16]> = (0..100u16).flat_map(|y| (0..100u16).map(move |x| y * 101 + x)).flat_map(|a| [tri(a, a + 1, a + 101), tri(a + 1, a + 102, a + 101)]).collect();
        let (z, m, notes) = made_of(&ybn(|o| vec![(mesh(o, &at, &rows, &[1], &vec![0; rows.len()]), IDENTITY, 0x3E)]));
        assert_eq!((m.len(), notes.kinds[0]), (2, 20_000));
        assert!(m.iter().all(|m| m.prims.len() <= MOST));
        // each square's two triangles once
        let mut squares = vec![0; 10_000];
        for (m, p) in m.iter().flat_map(|m| m.prims.iter().map(move |p| (m, p))) {
            let c = corners(m, p);
            let low = |k: usize| c.iter().map(|c| c[k]).fold(f32::MAX, f32::min).round() as usize;
            squares[low(1) * 100 + low(0)] += 1;
        }
        assert!(squares.iter().all(|&n| n == 2));
        let (r, cut) = (R { d: &z, virt: z.len() }, z.len() & !0xFFFF);
        assert!(cut > 0);
        assert_eq!(r.u8(r.ptr(8).unwrap().unwrap() + 8).unwrap(), if cut < z.len() { 2 } else { 1 });
        for (o, m) in children(&r).into_iter().zip(&m) {
            let (nv, np) = (r.u32(o + 0xD0).unwrap() as usize, r.u32(o + 0xD4).unwrap() as usize);
            let tree = r.ptr(o + 0x130).unwrap().unwrap();
            for (p, n) in [(o + 0xB0, 6 * nv), (o + 0x88, 16 * np), (o + 0x118, np), (tree + 0x50, 16 * r.u32(tree + 0x58).unwrap() as usize)] {
                let at = r.ptr(p).unwrap().unwrap();
                assert!(cut == z.len() || at >= cut || at + n <= cut, "0x{at:X} of 0x{n:X} bytes is cut at 0x{cut:X}");
            }
            holds(&r, tree, &m.prims.iter().map(|p| around([p], &m.positions)).collect::<Vec<_>>());
        }
    }

    #[test]
    fn more_than_five_meshes_get_a_tree() {
        let of = |n: usize| {
            made_of(&ybn(|o| {
                let m = mesh(o, &[[0, 0, 0], [100, 0, 0], [0, 100, 0]], &[tri(0, 1, 2)], &[1], &[0]);
                // the same shape n times, each in its own place
                (0..n).map(|i| (m, std::array::from_fn(|k| if k == 12 { (i * 7 % n) as f32 * 5.0 } else { IDENTITY[k] }), 0x3E)).collect()
            }))
        };
        let (z, m, _) = of(5);
        assert_eq!((m.len(), R { d: &z, virt: z.len() }.ptr(0xA0).unwrap()), (5, None));
        let (z, m, _) = of(6);
        let r = R { d: &z, virt: z.len() };
        holds(&r, r.ptr(0xA0).unwrap().unwrap(), &m.iter().map(|m| around(&m.prims, &m.positions)).collect::<Vec<_>>());
    }

    #[test]
    fn shapes_far_apart_are_not_in_one_mesh() {
        let d = ybn(|o| {
            let b = simple(o, 3, [-1.0; 3], [1.0; 3], [1.7, 0.04], 1);
            [0.0, -20.0, 8000.0].map(|x| (b, std::array::from_fn(|k| if k == 12 { x } else { IDENTITY[k] }), 0x3E)).to_vec()
        });
        let (_, m, _) = made_of(&d);
        assert_eq!(m.iter().map(|m| m.prims.len()).collect::<Vec<_>>(), [2, 1]);
    }

    #[test]
    fn a_thin_box_beside_a_very_large_one_keeps_its_sides() {
        let boxes = |halves: &[[f32; 3]], m: [f32; 16]| {
            made_of(&ybn(|o| halves.iter().map(|&h| (simple(o, 3, h.map(|c| -c), h, [h[0] * 2.0, 0.0], 1), m, 0x3E)).collect::<Vec<_>>()))
        };
        // 4 km and 200 m across, then 2 cm and 2 mm thick: each kept, and as thick as it was
        let (_, m, n) = boxes(&[[2000.0, 2000.0, 5.0], [100.0, 100.0, 1.0], [1.0, 1.0, 0.01], [1.0, 1.0, 0.001]], IDENTITY);
        assert_eq!((n.kinds[3], n.flat), (4, 0));
        let mut thick: Vec<f32> = m.iter().flat_map(|m| m.prims.iter().map(|p| around([p], &m.positions))).map(|b| b.1[2] - b.0[2]).collect();
        thick.sort_by(f32::total_cmp);
        assert!(thick.iter().zip([0.002, 0.02, 2.0, 10.0]).all(|(a, b)| (a - b).abs() < b * 0.3), "{thick:?}");
        // each axis has its own step, so 1 cm over 4 km is there while it lies flat, and less than a step when it slopes
        let of = |m| boxes(&[[2000.0, 2000.0, 0.005], [1.0; 3]], m).2;
        let c = 0.5f32.sqrt();
        let slope = std::array::from_fn(|k| match k { 0 | 10 => c, 2 => -c, 8 => c, _ => IDENTITY[k] });
        assert_eq!([of(IDENTITY), of(slope)].map(|n| (n.kinds[3], n.flat)), [(2, 0), (1, 1)]);
    }

    #[test]
    fn long_thin_walls_that_cross_are_both_kept() {
        let (_, m, n) = made_of(&ybn(|o| [[100.0, 0.001, 2.0], [0.001, 100.0, 2.0]].map(|h: [f32; 3]| (simple(o, 3, h.map(|c| -c), h, [200.0, 0.0], 1), IDENTITY, 0x3E)).to_vec()));
        assert_eq!((m.len(), n.kinds[3], n.flat), (2, 2, 0));
        for m in &m {
            let b = around(&m.prims, &m.positions);
            let thin = (0..3).map(|k| b.1[k] - b.0[k]).fold(f32::MAX, f32::min);
            assert!((thin - 0.002).abs() < 0.0006, "{thin}");
        }
    }

    #[test]
    fn more_meshes_than_a_tree_can_number_are_refused() {
        let prim = Prim { kind: 1, at: [0; 4], radius: 1.0, material: 0 };
        let of = |n: usize| write(&(0..n).map(|i| Mesh { flags: MEETS[0], positions: vec![[i as f32, 0.0, 0.0]], prims: vec![prim], lost: (0, 0) }).collect::<Vec<_>>()).map(|w| w.1.meshes);
        assert_eq!(of(MOST_MESHES).unwrap(), MOST_MESHES);
        assert!(of(MOST_MESHES + 1).unwrap_err().to_string().contains("32769 meshes in one file"));
    }

    #[test]
    fn flags_and_materials_without_a_match_are_told() {
        let of = |f: u32| made_of(&ybn(|o| vec![(mesh(o, &[[0, 0, 0], [100, 0, 0], [0, 100, 0]], &[tri(0, 1, 2)], &[250], &[0]), IDENTITY, f)])).2;
        assert_eq!(of(0x4000_0000).flags, BTreeMap::new());
        let n = of(0x4000_003C);
        assert_eq!((n.flags, n.materials, n.lost), (BTreeMap::from([((0x4000_003C, u32::MAX), 1)]), BTreeMap::from([(250, 1)]), (0, 0)));
        assert_eq!([(0x4000_003C, 0), (0x100, 0), (0x3E, 0)].map(|f| (pair(f).0 .0, pair(f).1)), [(0x3C, false), (0x3E, false), (0x3E, false)]);
        assert!(MEETS.iter().all(|&f| pair(f).1 && pair((f.0, u32::MAX)).1), "each rule has its pair");
        assert_eq!((material(250), material(4)), (("DEFAULT", false), ("ROAD_TARMAC", true)));
        assert!(MATERIALS.windows(2).all(|m| m[0].0 < m[1].0));
    }

    #[test]
    fn the_collision_inside_a_model_is_read() {
        let mut o = Out::default();
        o.add(&[0; 0xD0]);
        let b = simple(&mut o, 3, [-1.0; 3], [1.0; 3], [1.7, 0.04], 1);
        let none = ytd::resource(ydr::YDR, o.d.clone(), Vec::new());
        o.ptr(0xC8, b);
        assert_eq!(made_of(&ytd::resource(ydr::YDR, o.d, Vec::new())).2.kinds, [0, 0, 0, 1, 0]);
        assert!(convert(&none, &IDENTITY).unwrap_err().to_string().contains("no collision inside"));
    }

    /// A model's virtual block of `virt` bytes, with nothing in it but what `inside` looks at, and 32 bytes of physical.
    fn model(virt: usize) -> Vec<u8> {
        let mut d: Vec<u8> = (0..virt + 32).map(|i| i as u8).collect();
        d[INSIDE..INSIDE + 8].fill(0);
        d[0x08..0x10].copy_from_slice(&0x5000_0080u64.to_le_bytes());
        d[0x50..0x58].copy_from_slice(&0x5000_0090u64.to_le_bytes());
        d
    }

    #[test]
    fn collision_goes_inside_a_model() {
        let at = [[0, 0, 0], [0, 100, 0], [100, 0, -100]];
        let d = ybn(|o| (0..7).map(|_| (mesh(o, &at, &[tri(1, 0, 2)], &[1], &[0]), IDENTITY, 0x3E)).collect());
        let own = made_of(&d).1;
        // one memory block, one it no longer fits, whole ones, two, and two that would fill the second
        let more = inside(&model(0x1000), 0x1000, &d, &IDENTITY).unwrap().1 - 0x1000;
        for (virt, want) in [(0x1000, 0x1000 + more), (0xFFF0, 0x2_0000), (0x2_0000, 0x3_0000), (0x2_1000, 0x2_1000 + more), (0x3_0000 - more, 0x3_0010), (0x2_FFF0, 0x4_0010)] {
            let m = model(virt);
            let (z, len, notes) = inside(&m, virt, &d, &IDENTITY).unwrap();
            assert_eq!((len, notes.meshes), (want, 7), "{virt:#x}");
            // the model is as it was but for the pointer, and the physical block follows
            let r = R { d: &z, virt: len };
            let root = r.ptr(INSIDE).unwrap().unwrap();
            assert_eq!((&z[..INSIDE], &z[INSIDE + 8..virt], &z[len..]), (&m[..INSIDE], &m[INSIDE + 8..virt], &m[virt..]));
            assert_eq!((root, r.ptr(root + 8).unwrap(), r.u8(root + 0x10).unwrap()), (virt, None, 6));
            let back = bound::meshes_at(&z, len, root).unwrap();
            assert_eq!(back.len(), own.len());
            assert!(back.iter().zip(&own).all(|(a, b)| a.positions == b.positions));
        }
        // a second time: the new one counts, not the one before
        let (z, len, _) = inside(&model(0x1000), 0x1000, &d, &IDENTITY).unwrap();
        let one = ybn(|o| vec![(mesh(o, &at, &[tri(1, 0, 2)], &[1], &[0]), IDENTITY, 0x3E)]);
        let (z, len, _) = inside(&z, len, &one, &IDENTITY).unwrap();
        let root = R { d: &z, virt: len }.ptr(INSIDE).unwrap().unwrap();
        assert_eq!(bound::meshes_at(&z, len, root).unwrap().len(), 1);
    }

    #[test]
    fn a_model_file_stays_the_kind_it_was() {
        let at = [[0, 0, 0], [0, 100, 0], [100, 0, -100]];
        let d = ybn(|o| vec![(mesh(o, &at, &[tri(1, 0, 2)], &[1], &[0]), IDENTITY, 0x3E)]);
        let m = model(0x1000);
        let (blocks, virt, _) = inside(&m, 0x1000, &d, &IDENTITY).unwrap();
        let sized = [&b"VRES"[..], &[1u32, 0x1000, 32].map(u32::to_le_bytes).concat(), &m].concat();
        let (z, _) = into_file(&sized, &d, &IDENTITY).unwrap();
        assert_eq!(crate::modpack::sized(&z).unwrap(), (virt as u64, &blocks[..]));
        // the low bits of a loose file's size words are the resource's version
        let loose = write::loose_resource(&[&0x100Bu32.to_le_bytes()[..], &0x21u32.to_le_bytes()].concat(), &m, Some(0x1000)).unwrap();
        let (z, _) = into_file(&loose, &d, &IDENTITY).unwrap();
        assert_eq!(write::read_loose(&z).unwrap(), (virt as u64, &blocks[..]));
        assert_eq!((z[..8].to_vec(), z[8] & 15, z[12] & 15), (loose[..8].to_vec(), 11, 1));
        let why = |z: &[u8]| format!("{:#}", into_file(z, &d, &IDENTITY).unwrap_err());
        assert!(why(&m).contains("vicerpf cat --loose"));
        assert!(why(&[&b"VRES"[..], &[1u32, 0x1000, 32].map(u32::to_le_bytes).concat(), &vec![0; 0x1020]].concat()).contains("no model at its start"));
        assert!(why(&[&b"VRES"[..], &[1u32, 0x20, 0].map(u32::to_le_bytes).concat(), &[0; 0x20]].concat()).contains("it is damaged"));
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let at = [[0, 0, 0], [100, 0, 0], [0, 100, 0]];
        let why = |d: Vec<u8>| format!("{:#}", convert(&d, &IDENTITY).unwrap_err());
        let one = |r: [u8; 16], m: [f32; 16]| ybn(move |o| vec![(mesh(o, &at, &[r], &[1], &[0]), m, 0x3E)]);
        assert!(why(one(tri(0, 1, 3), IDENTITY)).contains("names a vertex past the 3"));
        assert!(why(one(row(5, &[], None), IDENTITY)).contains("is of type 5"));
        assert!(why(ybn(|o| vec![(mesh(o, &at, &[tri(0, 1, 2)], &[1, 2], &[2]), IDENTITY, 0x3E)])).contains("names material 2 of 2"));
        assert!(why(one(tri(0, 1, 2), [f32::NAN; 16])).contains("not a number"));
        assert!(why(one(row(1, &[], Some(f32::INFINITY)), IDENTITY)).contains("a sphere of radius inf"));
        assert!(why(one(row(1, &[], Some(-1.0)), IDENTITY)).contains("a sphere of radius -1"));
        assert!(why(ybn(|o| vec![(simple(o, 7, [0.0; 3], [1.0; 3], [1.0, 0.0], 0), IDENTITY, 0)])).contains("a shape of kind 7"));
        assert!(why(ybn(|o| vec![(simple(o, 3, [f32::NAN; 3], [1.0; 3], [1.0, 0.0], 0), IDENTITY, 0)])).contains("not a number"));
        // a shape that is its own child
        assert!(why(ybn(|_| vec![(0, IDENTITY, 0)])).contains("nested deeper than 16"));
        // twelve composites, each with the next ten times: 10^12 shapes
        let d = ybn(|o| {
            let mut next = simple(o, 3, [0.0; 3], [1.0; 3], [1.0, 0.0], 0);
            for _ in 0..12 {
                let c = o.add(&[0; 0xB0]);
                composite(o, c, &[(next, IDENTITY, 0); 10]);
                next = c;
            }
            vec![(next, IDENTITY, 0)]
        });
        assert!(why(d).contains("over and over"));
        // counts and pointers that lead out of the file
        let (short, past) = ("the data ends before", "points past the data");
        for (o, v, what) in [(0xD0, u32::MAX, short), (0xD4, u32::MAX, short), (0xB0, 0x5FFF_FFF0, past), (0x118, 0x5FFF_FFF0, past)] {
            let d = ybn(|b| {
                let m = mesh(b, &at, &[tri(0, 1, 2)], &[1], &[0]);
                b.put(m + o, &v.to_le_bytes());
                vec![(m, IDENTITY, 0x3E)]
            });
            let why = why(d);
            assert!(why.contains(what), "{o:X}: {why}");
        }
        // a count without its list
        for (o, what) in [(0xB0, "a mesh has 3 vertices and no list"), (0x88, "a mesh has 1 primitives and no list"), (0x70, "a shape has 1 children and no list")] {
            let d = ybn(|b| {
                let m = mesh(b, &at, &[tri(0, 1, 2)], &[1], &[0]);
                let c = b.add(&[0; 0xB0]);
                composite(b, c, &[(m, IDENTITY, 0x3E)]);
                b.put(if o == 0x70 { c } else { m } + o, &[0; 8]);
                vec![(c, IDENTITY, 0x3E)]
            });
            let why = why(d);
            assert!(why.contains(what), "{o:X}: {why}");
        }
        assert!(why(ytd::resource(13, vec![0; 0x200], Vec::new())).contains("give a .ybn, a .ydr or a .yft"));
        assert!(why(b"RSC7".to_vec()).contains("not a GTA V resource"));
    }

    #[test]
    fn the_command_writes_a_new_file_only() {
        let dir = std::env::temp_dir().join(format!("vicerpf-zbn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, out) = (dir.join("a.ybn"), dir.join("new").join("a.zbn"));
        std::fs::write(&from, ybn(|o| vec![(simple(o, 3, [-1.0; 3], [1.0; 3], [1.7, 0.04], 1), IDENTITY, 0x3E)])).unwrap();
        assert!(print(&from, None, &dir.join("a.ydr"), None, false).unwrap_err().to_string().contains("give the .zbn file to write"));
        print(&from, None, &out, None, false).unwrap();
        let first = std::fs::read(&out).unwrap();
        assert!(print(&from, None, &out, None, true).unwrap_err().to_string().contains("is there already"));
        assert_eq!(std::fs::read(&out).unwrap(), first);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
