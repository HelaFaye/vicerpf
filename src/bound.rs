//! Collision (type 6, `.zbn`): a tree of shapes whose meshes hold triangles, boxes, spheres, capsules and
//! cylinders over one vertex list (docs/FORMAT.md, "Type 6 (zbn): shapes").
//!
//! A shape's kind is its byte +0x10. Kind 6 holds child shapes (pointers at +0x70, count u16 +0x98) and a
//! 64-byte matrix a child (+0x78); kind 5 is a mesh: u32 +0xD0 vertices, three i16 each at +0xB0, placed by
//! `v * scale + offset` (three floats each at +0x90 and +0xA0), and u32 +0xD4 primitives of 16 bytes at +0x88.
//! A primitive's byte +3 is its type: 0 a triangle (u16 vertex numbers at +4, +6 and +8, neighbours at +10, +12 and
//! +14), 1 a sphere (centre u16 +0, radius f32 +4), 2 a capsule and 4 a cylinder (ends u16 +0 and +8, radius f32
//! +4), 3 a box (four corners u16 from +4, no two on one edge). Its material is the u64 at +0xF0 that its byte at
//! +0x118 counts to.
//!
//! shortcut: only triangles are drawn, the other primitives only read; draw them when a view needs them.

use crate::world::R;
use anyhow::{ensure, Result};

/// How far what the shapes read may go past the file's size. Shapes can point at the same children and vertices, so a
/// small file could ask for any amount.
const MOST_SHARED: usize = 64 << 20;

/// A primitive of a mesh. Of `at`, a triangle uses three, a sphere one, a capsule and a cylinder two, a box four.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prim {
    pub kind: u8,
    pub at: [u32; 4],
    pub radius: f32,
    pub material: u64,
}

impl Prim {
    /// How many of `at` it uses.
    pub fn corners(&self) -> usize {
        [3, 1, 2, 4, 2][self.kind as usize]
    }
}

/// A mesh shape: its vertices in the world (the parents' matrices applied), its triangles, and all its primitives.
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    pub prims: Vec<Prim>,
}

/// The mesh shapes of a `.zbn` resource, children of kind 6 followed down; shapes of other kinds are left out.
pub fn meshes(d: &[u8], virt: usize) -> Result<Vec<Mesh>> {
    meshes_at(d, virt, 0)
}

/// The same of the shape at `o`: a model has its own inside (`.zdr` root +0xC8).
pub fn meshes_at(d: &[u8], virt: usize, o: usize) -> Result<Vec<Mesh>> {
    let r = R { d, virt };
    let mut out = Vec::new();
    shape(&r, o, &IDENTITY, 0, &mut 0, &mut out)?;
    Ok(out)
}

pub const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// `p` through `m`: rows 0 to 2 the axes, row 3 the translation.
pub fn place(m: &[f32; 16], p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| p[0] * m[i] + p[1] * m[4 + i] + p[2] * m[8 + i] + m[12 + i])
}

/// `a` then `b` (rows as in `place`; the fourth column is taken as 0, 0, 0, 1).
pub fn then(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let col = |m: &[f32; 16], i: usize, k: usize| if k == 3 { [0.0, 0.0, 0.0, 1.0][i] } else { m[i * 4 + k] };
    std::array::from_fn(|n| (0..4).map(|k| col(a, n / 4, k) * col(b, k, n % 4)).sum())
}

fn shape(r: &R, o: usize, m: &[f32; 16], depth: usize, used: &mut usize, out: &mut Vec<Mesh>) -> Result<()> {
    ensure!(depth < 16, "shapes nested deeper than 16");
    let mut spend = |n: usize| {
        *used += n;
        ensure!(*used <= r.d.len() + MOST_SHARED, "its shapes use the same data over and over: it is damaged");
        Ok(())
    };
    spend(0x70)?;
    match r.u8(o + 0x10)? {
        6 => {
            let n = r.u16(o + 0x98)? as usize;
            let Some(children) = r.ptr(o + 0x70)? else { return Ok(()) };
            let mats = r.ptr(o + 0x78)?;
            for i in 0..n {
                *used += 8;
                let Some(c) = r.ptr(children + 8 * i)? else { continue };
                let own: [f32; 16] = match mats {
                    Some(at) => std::array::from_fn(|k| r.f32(at + 64 * i + 4 * k).unwrap_or(0.0)),
                    None => IDENTITY,
                };
                shape(r, c, &then(&own, m), depth + 1, used, out)?;
            }
        }
        5 => {
            let (nv, np) = (r.u32(o + 0xD0)? as usize, r.u32(o + 0xD4)? as usize);
            let (scale, offset) = (r.f3(o + 0x90)?, r.f3(o + 0xA0)?);
            let (Some(vb), Some(pb)) = (r.ptr(o + 0xB0)?, r.ptr(o + 0x88)?) else { return Ok(()) };
            // the counts are the file's: what they ask for has to be there before room is made for it
            (r.bytes(vb, 6 * nv)?, r.bytes(pb, 16 * np)?);
            spend(6 * nv + 16 * np)?;
            let mut positions = Vec::with_capacity(nv);
            for i in 0..nv {
                let q: [f32; 3] = [r.i16(vb + 6 * i)?, r.i16(vb + 6 * i + 2)?, r.i16(vb + 6 * i + 4)?].map(f32::from);
                positions.push(place(m, std::array::from_fn(|k| q[k] * scale[k] + offset[k])));
            }
            let (materials, index) = (r.ptr(o + 0xF0)?, r.ptr(o + 0x118)?);
            let (mut triangles, mut prims) = (Vec::new(), Vec::new());
            for p in 0..np {
                let row = r.bytes(pb + 16 * p, 16)?;
                let u = |k: usize| u16::from_le_bytes([row[k], row[k + 1]]) as u32;
                let (kind, radius) = (row[3], f32::from_le_bytes(row[4..8].try_into()?));
                let (at, radius) = match kind {
                    0 => ([u(4), u(6), u(8), u(8)], 0.0),
                    1 => ([u(0); 4], radius),
                    2 | 4 => ([u(0), u(8), u(8), u(8)], radius),
                    3 => ([u(4), u(6), u(8), u(10)], 0.0),
                    k => anyhow::bail!("primitive {p} is of type {k}, not 0 to 4"),
                };
                ensure!(at.iter().all(|&v| (v as usize) < nv), "primitive {p} names a vertex past the {nv}");
                let material = match (materials, index) {
                    (Some(list), Some(index)) => {
                        let e = list + 8 * r.u8(index + p)? as usize;
                        r.u32(e)? as u64 | (r.u32(e + 4)? as u64) << 32
                    }
                    _ => 0,
                };
                if kind == 0 {
                    triangles.push([at[0], at[1], at[2]]);
                }
                prims.push(Prim { kind, at, radius, material });
            }
            out.push(Mesh { positions, triangles, prims });
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kind 6 root with one kind 5 child moved by its matrix: two vertices, a triangle and a sphere.
    fn sample() -> Vec<u8> {
        let mut d = vec![0u8; 0x400];
        let put = |d: &mut Vec<u8>, o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        let p = |o: usize| (0x5000_0000u64 + o as u64).to_le_bytes();
        let c = 0x200;
        d[0x10] = 6;
        put(&mut d, 0x70, &p(0x100));
        put(&mut d, 0x78, &p(0x108));
        put(&mut d, 0x98, &1u16.to_le_bytes());
        put(&mut d, 0x100, &p(c));
        // the child's matrix: a quarter turn about z (x to y), then moved by (100, 200, 300)
        let m: [f32; 16] = [0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 100.0, 200.0, 300.0, 1.0];
        put(&mut d, 0x108, &m.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
        d[c + 0x10] = 5;
        put(&mut d, c + 0xD0, &3u32.to_le_bytes());
        put(&mut d, c + 0xD4, &2u32.to_le_bytes());
        put(&mut d, c + 0x90, &[0.5f32, 0.5, 0.5].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
        put(&mut d, c + 0xA0, &[1f32, 0.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
        put(&mut d, c + 0xB0, &p(0x300));
        put(&mut d, c + 0x88, &p(0x320));
        put(&mut d, 0x300, &[2i16, 4, 6, -2, 0, 0, 0, 2, 0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
        // a triangle 0, 1, 2; a sphere on vertex 1
        put(&mut d, 0x320, &[0, 0, 0, 0, 0, 0, 1, 0, 2, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        put(&mut d, 0x330, &[1, 0, 0, 1, 0, 0, 0x80, 0x3F, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        d
    }

    #[test]
    fn a_mesh_under_a_composite_gives_its_triangles_in_place() {
        let ms = meshes(&sample(), 0x400).unwrap();
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].positions, [[98.0, 202.0, 303.0], [100.0, 200.0, 300.0], [99.0, 201.0, 300.0]]);
        assert_eq!(ms[0].triangles, [[0, 1, 2]]);
        assert_eq!(ms[0].prims[1], Prim { kind: 1, at: [1; 4], radius: 1.0, material: 0 });
    }

    #[test]
    fn a_vertex_count_past_the_file_is_refused() {
        let mut d = sample();
        d[0x200 + 0xD0..][..4].copy_from_slice(&0x00FF_FFFFu32.to_le_bytes());
        assert!(meshes(&d, 0x400).is_err());
    }

    #[test]
    fn shapes_that_share_their_children_do_not_run_on() {
        // four groups in a row, each with the next one 200 times: 1.6 billion shapes in 8 KB
        let mut d = vec![0u8; 0x2000];
        for i in 0..4 {
            let o = i * 0x800;
            d[o + 0x10] = 6;
            d[o + 0x70..o + 0x78].copy_from_slice(&(0x5000_0000u64 + o as u64 + 0x100).to_le_bytes());
            d[o + 0x98..o + 0x9A].copy_from_slice(&200u16.to_le_bytes());
            let next = if i < 3 { 0x5000_0000u64 + o as u64 + 0x800 } else { 0 };
            (0..200).for_each(|k| d[o + 0x100 + 8 * k..][..8].copy_from_slice(&next.to_le_bytes()));
        }
        let e = format!("{:#}", meshes(&d, 0x2000).err().unwrap());
        assert!(e.contains("over and over"), "{e}");
    }

    /// Every collision shape of a terrain tile (VICERPF_GAME_DIR): the vertices inside their shape's box, every
    /// triangle's numbers below the vertex count.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn a_tiles_collision_reads() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let a = ctx.open(&format!("{}/levels.rpf/levels/americas/map/terrain/n05_w09_n08_w12/n05_w12.rpf", dir.display())).unwrap().0;
        let (mut files, mut meshes_, mut tris, mut other) = (0, 0, 0, [0; 4]);
        for e in a.entries.iter().filter(|e| e.ty == Some(6)) {
            let d = a.read(&ctx.exe, e).unwrap();
            let r = R { d: &d, virt: e.virt as usize };
            let (hi, lo) = (r.f3(0x20).unwrap(), r.f3(0x30).unwrap());
            for m in meshes(&d, e.virt as usize).unwrap() {
                for p in &m.positions {
                    assert!((0..3).all(|k| p[k] >= lo[k] - 0.01 && p[k] <= hi[k] + 0.01), "{p:?} outside {lo:?} {hi:?}");
                }
                meshes_ += 1;
                tris += m.triangles.len();
                m.prims.iter().filter(|p| p.kind > 0).for_each(|p| other[p.kind as usize - 1] += 1);
            }
            files += 1;
        }
        println!("n05_w12: {files} collision files, {meshes_} meshes, {tris} triangles, other primitives {other:?}");
        assert_eq!((files, meshes_, tris), (83, 131, 627_441));
    }
}
