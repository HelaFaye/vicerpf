//! World data on a terrain tile: what the native app's World tab draws (collision, navmesh, lights, water and the
//! height map), and the reading helpers the five decoders share.
//!
//! A terrain tile is a 512 m square named by its row and column counted from the world's origin: `n05_w12` is
//! y 2,048 to 2,560 (row 5 north, from 1) and x -6,144 to -5,632 (column 12 west). Its map files (the
//! entities of `n05_w12_hd_*.zmap`) lie inside that box, and the five kinds are found from it
//! (docs/FORMAT.md, "World data on a tile").

use anyhow::{ensure, Context, Result};

/// A decoded resource's bytes and where its virtual block ends, for following its pointers.
pub struct R<'a> {
    pub d: &'a [u8],
    pub virt: usize,
}

impl R<'_> {
    pub fn u8(&self, o: usize) -> Result<u8> {
        self.d.get(o).copied().with_context(|| format!("the data ends before 0x{o:X}"))
    }
    pub fn bytes(&self, o: usize, n: usize) -> Result<&[u8]> {
        self.d.get(o..o + n).with_context(|| format!("the data ends before 0x{:X}", o + n))
    }
    pub fn u16(&self, o: usize) -> Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(o, 2)?.try_into()?))
    }
    pub fn i16(&self, o: usize) -> Result<i16> {
        Ok(i16::from_le_bytes(self.bytes(o, 2)?.try_into()?))
    }
    pub fn u32(&self, o: usize) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(o, 4)?.try_into()?))
    }
    pub fn f32(&self, o: usize) -> Result<f32> {
        Ok(f32::from_le_bytes(self.bytes(o, 4)?.try_into()?))
    }
    pub fn f3(&self, o: usize) -> Result<[f32; 3]> {
        Ok([self.f32(o)?, self.f32(o + 4)?, self.f32(o + 8)?])
    }
    /// The pointer at `o` as an offset into the data: 0x5... the virtual block, 0x6... the physical one after it;
    /// None when it is null.
    pub fn ptr(&self, o: usize) -> Result<Option<usize>> {
        let p = u64::from_le_bytes(self.bytes(o, 8)?.try_into()?);
        if p == 0 {
            return Ok(None);
        }
        let at = match p >> 28 {
            5 => (p - 0x5000_0000) as usize,
            6 => (p - 0x6000_0000) as usize + self.virt,
            _ => anyhow::bail!("0x{p:X} at 0x{o:X} is not a resource pointer"),
        };
        ensure!(at < self.d.len(), "0x{p:X} at 0x{o:X} points past the data");
        Ok(Some(at))
    }
}

/// A terrain tile's box (x0, y0, x1, y1) by its name, `n05_w12` or `s03_e07`; None for any other name.
pub fn tile_box(name: &str) -> Option<[f32; 4]> {
    let (a, b) = name.split_once('_')?;
    let num = |s: &str| (s.len() == 3).then(|| s[1..].parse::<i32>().ok()).flatten().filter(|&n| n > 0);
    let (row, col) = (num(a)?, num(b)?);
    let y0 = match &a[..1] { "n" => row - 1, "s" => -row, _ => return None } * 512;
    let x0 = match &b[..1] { "e" => col - 1, "w" => -col, _ => return None } * 512;
    Some([x0 as f32, y0 as f32, (x0 + 512) as f32, (y0 + 512) as f32])
}

/// Something to draw: triangles of one colour (RGBA).
pub struct Part {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub colour: [u8; 4],
}

/// One of a few colours that tell neighbouring parts apart.
pub fn palette(i: usize) -> [u8; 4] {
    const P: [[u8; 4]; 8] = [[214, 160, 92, 255], [120, 170, 110, 255], [110, 150, 200, 255], [200, 120, 140, 255], [170, 140, 200, 255], [210, 200, 110, 255], [110, 190, 180, 255], [180, 180, 180, 255]];
    P[i % P.len()]
}

/// The parts as glTF binary (model::glb: Z up becomes Y up), each part's colour as a 1x1 base-colour texture, which the
/// app's model view and other glTF viewers show.
pub fn glb(name: &str, parts: Vec<Part>) -> Result<Vec<u8>> {
    use crate::model::{Drawable, Geometry};
    let ds: Vec<Drawable> = parts
        .into_iter()
        .filter(|p| !p.indices.is_empty())
        .map(|p| Drawable {
            geometries: vec![Geometry { positions: p.positions, uvs: None, more_uvs: Vec::new(), normals: Vec::new(), indices: p.indices, shader: 0, joints: Vec::new(), weights: Vec::new() }],
            // the colour stands where a texture's hash would: `tex` below makes it into a pixel
            diffuse: vec![Some(u32::from_le_bytes(p.colour) as u64)],
            bump: Vec::new(),
            bones: Vec::new(),
            name: p.name,
        })
        .collect();
    ensure!(!ds.is_empty(), "nothing to draw");
    crate::model::glb(name, &ds, &mut |c| {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, 1, 1);
        e.set_color(png::ColorType::Rgba);
        e.write_header().ok()?.write_image_data(&(c as u32).to_le_bytes()).ok()?;
        Some(out)
    })
}

/// A collision file's meshes, a part each, coloured from `first` on in the palette.
pub fn collision(name: &str, meshes: Vec<crate::bound::Mesh>, first: usize) -> Vec<Part> {
    meshes.into_iter().enumerate().map(|(i, m)| Part { name: format!("{name}_{i}"), positions: m.positions, indices: m.triangles.into_iter().flatten().collect(), colour: palette(first + i) }).collect()
}

/// The polygons as triangles, each a fan from its first vertex.
fn fans<'a>(polygons: impl Iterator<Item = &'a crate::navmesh::Polygon>) -> Vec<u32> {
    polygons.flat_map(|p| (2..p.edges.len()).flat_map(move |k| [0, k - 1, k].map(|k| p.edges[k].vertex))).collect()
}

/// A navmesh's polygons in one colour.
pub fn navmesh(name: String, n: crate::navmesh::Navmesh, colour: [u8; 4]) -> Part {
    Part { name, indices: fans(n.polygons.iter()), positions: n.positions, colour }
}

/// A navmesh's polygons as a part for each kind of ground, `<name>_road` and so on.
pub fn navmesh_kinds(name: &str, n: &crate::navmesh::Navmesh) -> Vec<Part> {
    // a polygon goes to the first of its kinds here
    const GROUND: [(&str, [u8; 4]); 6] = [
        ("water", [40, 110, 200, 255]), ("interior", [225, 140, 50, 255]), ("road", [70, 70, 75, 255]), ("pavement", [185, 185, 180, 255]),
        ("foliage", [60, 140, 60, 255]), ("ground", [200, 180, 140, 255]),
    ];
    // the strips on the edge of the cell stand upright, so they are no ground
    let of = |p: &crate::navmesh::Polygon| GROUND.iter().position(|g| p.is(g.0)).unwrap_or(GROUND.len() - 1);
    let mut parts = vec![];
    for (i, (kind, colour)) in GROUND.into_iter().enumerate() {
        let mut indices = fans(n.polygons.iter().filter(|p| !p.is("cell_edge") && of(p) == i));
        let mut place = std::collections::HashMap::new();
        let mut positions = vec![];
        for v in &mut indices {
            *v = *place.entry(*v).or_insert_with(|| {
                positions.push(n.positions[*v as usize]);
                positions.len() as u32 - 1
            });
        }
        if !indices.is_empty() {
            parts.push(Part { name: format!("{name}_{kind}"), positions, indices, colour });
        }
    }
    parts
}

/// A box of `half` around `c` turned 45 degrees (an octahedron): a light's mark.
pub fn mark(c: [f32; 3], half: f32, part: &mut Part) {
    let b = part.positions.len() as u32;
    part.positions.extend([[half, 0.0, 0.0], [-half, 0.0, 0.0], [0.0, half, 0.0], [0.0, -half, 0.0], [0.0, 0.0, half], [0.0, 0.0, -half]].map(|o| [c[0] + o[0], c[1] + o[1], c[2] + o[2]]));
    for [x, y] in [[0, 2], [2, 1], [1, 3], [3, 0]] {
        part.indices.extend([b + x, b + y, b + 4, b + y, b + x, b + 5]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names give the boxes the tiles' own map files lie in (n05_w12_hd_0_171_195.zmap: x -6,112 to -5,664,
    /// y 2,080 to 2,528; n06_w11's: x -5,600 to -5,152, y 2,592 to 3,040).
    #[test]
    fn a_tile_name_gives_its_box() {
        assert_eq!(tile_box("n05_w12"), Some([-6144.0, 2048.0, -5632.0, 2560.0]));
        assert_eq!(tile_box("n06_w11"), Some([-5632.0, 2560.0, -5120.0, 3072.0]));
        assert_eq!(tile_box("s01_e01"), Some([0.0, -512.0, 512.0, 0.0]));
        for bad in ["n05", "x05_w12", "n00_w12", "n05_w1", "n05_w12_lod"] {
            assert_eq!(tile_box(bad), None, "{bad}");
        }
    }

    #[test]
    fn parts_make_a_glb_and_pointers_resolve() {
        let mut p = Part { name: "light".into(), positions: Vec::new(), indices: Vec::new(), colour: [255, 0, 0, 255] };
        mark([1.0, 2.0, 3.0], 0.5, &mut p);
        assert_eq!((p.positions.len(), p.indices.len()), (6, 24));
        let g = glb("t", vec![p]).unwrap();
        assert!(g.starts_with(b"glTF"));
        assert!(glb("t", Vec::new()).is_err());
        let mut d = vec![0u8; 0x20];
        d[0..8].copy_from_slice(&0x5000_0010u64.to_le_bytes());
        d[8..16].copy_from_slice(&0x6000_0004u64.to_le_bytes());
        d[16..24].copy_from_slice(&0x7000_0000u64.to_le_bytes());
        let r = R { d: &d, virt: 0x18 };
        assert_eq!((r.ptr(0).unwrap(), r.ptr(8).unwrap(), r.ptr(24).unwrap()), (Some(0x10), Some(0x1C), None));
        assert!(r.ptr(16).is_err());
    }
}
