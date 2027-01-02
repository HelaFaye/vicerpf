//! One picture for a ped whose parts have a picture each. A part of a GTA VI ped takes one of 1024 x 1024 pixels, so
//! the pictures of a GTA V ped go next to each other in it, and the texture coordinates go with them.
//!
//! Each picture gets a tile, and in it only the piece its geometries use. A coordinate can lie outside 0 to 1, where the
//! picture repeats, so each connected piece of a mesh is first moved back by whole pictures.
//!
//! shortcut: the see-through places of a picture come out in the colour that is stored there, but for what lies on the
//! clothes or the skin (`lay`), and hair, which is cut (`pedhair`).

use crate::model::Geometry;
use crate::texture::{Image, Px};
use anyhow::{ensure, Result};

/// The sides of the picture. A stock ped's is as large.
pub(crate) const SIDE: usize = 1024;
/// The pixels around a tile's piece that go on with the picture, for when it is seen from far away.
const EDGE: f64 = 4.0;
/// The most pictures that fit.
pub(crate) const MOST: usize = 16;
/// The smallest piece of a picture, in pictures, so that a mesh on one spot of it has a size.
const LEAST: f64 = 1.0 / 256.0;
/// What a geometry without a picture gets.
pub(crate) const GREY: [u8; 4] = [128, 128, 128, 255];
/// A picture of bumps where there are none.
pub(crate) const FLAT: [u8; 4] = [128, 128, 255, 255];

/// The picture of a mask that is rough all over: red is metal, green is how rough a place is, alpha is how much light gets there.
pub(crate) const ROUGH: [u8; 4] = [0, 235, 0, 255];

/// Makes the picture of a mod's shine a mask of GTA VI. The red of the first is how strong the shine is: about 30 on cloth,
/// 140 on skin and 240 on metal. The game's own peds have a roughness of about 240, 150 and 70 there. Skin has a blue far
/// over its green, and its red is anything from 45 to 246, so there the red counts for less.
/// Dark blue cloth has that blue too, so this only ever makes a place duller.
pub(crate) fn roughness(image: &mut Image) {
    for p in image.px.chunks_exact_mut(4) {
        let [red, green, blue] = [p[0], p[1], p[2]].map(f32::from);
        let (rough, skin) = (242.0 - 0.84 * (red - 27.0), 152.0 - 0.15 * (red - 140.0));
        let rough = rough + (skin - rough).max(0.0) * ((blue - green - 100.0) / 50.0).clamp(0.0, 1.0);
        p.copy_from_slice(&[0, rough.clamp(60.0, 245.0).round() as u8, 0, 255]);
    }
}

/// Makes the picture of a mod's bumps one of directions only. A pixel that is none, like the black of a place nothing
/// uses, becomes flat. A picture saved as if it were colours has flat at 188 and not 128, and gets its values back. One
/// whose red says nothing, all 255 or all 0, has that part of the direction in its alpha.
pub(crate) fn directions(image: &mut Image) {
    let part = |c: u8| c as f32 / 127.5 - 1.0;
    if [0, 255].iter().any(|c| image.px.chunks_exact(4).all(|p| p[0] == *c)) {
        image.px.chunks_exact_mut(4).for_each(|p| (p[0], p[3]) = (p[3], 255));
    }
    let (mut red, mut green) = ([0usize; 256], [0usize; 256]);
    for p in image.px.chunks_exact_mut(4) {
        if part(p[0]).powi(2) + part(p[1]).powi(2) > 1.5 {
            p.copy_from_slice(&FLAT);
        } else {
            red[p[0] as usize] += 1;
            green[p[1] as usize] += 1;
        }
    }
    let middle = |count: &[usize; 256]| {
        let half = count.iter().sum::<usize>() / 2;
        let mut sum = 0usize;
        count.iter().position(|n| {
            sum += n;
            sum > half
        })
    };
    if ![middle(&red), middle(&green)].iter().all(|m| m.is_some_and(|m| (183..=193).contains(&m))) {
        return;
    }
    let back: [u8; 256] = std::array::from_fn(|c| {
        let c = c as f32 / 255.0;
        let l = if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        (l * 255.0).round() as u8
    });
    for p in image.px.chunks_exact_mut(4).filter(|p| **p != FLAT) {
        (p[0], p[1]) = (back[p[0] as usize], back[p[1] as usize]);
    }
}

/// Where a picture goes, in pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Tile {
    at: [usize; 2],
    size: [usize; 2],
}

/// The tiles for `n` pictures, the large ones first: as many quarters as leave room for the rest in quarters of a quarter.
fn tiles(n: usize) -> Result<Vec<Tile>> {
    ensure!(n <= MOST, "the ped has {n} pictures, and up to {MOST} fit in one");
    let half = SIDE / 2;
    if n <= 2 {
        return Ok((0..n).map(|i| Tile { at: [i * half, 0], size: [if n == 1 { SIDE } else { half }, SIDE] }).collect());
    }
    let large = (0..=4).rev().find(|k| k + 4 * (4 - k) >= n).unwrap_or(0);
    let quarter = |q: usize| [q % 2 * half, q / 2 * half];
    let small = (large..4).flat_map(|q| (0..4).map(move |s| (q, s))).map(|(q, s)| Tile { at: [quarter(q)[0] + s % 2 * half / 2, quarter(q)[1] + s / 2 * half / 2], size: [half / 2; 2] });
    Ok((0..large).map(|q| Tile { at: quarter(q), size: [half; 2] }).chain(small).take(n).collect())
}

pub(crate) fn is_bad(uv: &[f32; 2]) -> bool {
    uv.iter().any(|c| !c.is_finite() || c.abs() >= 1e6)
}

/// How many texture coordinates of `g` are not a number, or far too large. Some mods have a few.
pub(crate) fn bad(g: &Geometry) -> usize {
    g.uvs.iter().flatten().filter(|uv| is_bad(uv)).count()
}

/// The texture coordinates of `g`, a bad one in the place of a corner next to it that has a good one.
fn mended(g: &Geometry) -> Result<Option<Vec<[f32; 2]>>> {
    let (n, all) = (bad(g), g.uvs.as_ref().map_or(0, Vec::len));
    ensure!(n * 10 <= all, "{n} of {all} texture coordinates are not a number, or far too large");
    let mut uvs = g.uvs.clone();
    if let Some(uvs) = uvs.as_mut().filter(|_| n > 0) {
        // from corner to corner, so a triangle with three bad ones gets them from the one beside it
        for _ in 0..n {
            let mut changed = false;
            for t in g.indices.chunks_exact(3) {
                if let Some(good) = t.iter().map(|&v| uvs[v as usize]).find(|uv| !is_bad(uv)) {
                    t.iter().filter(|&&v| is_bad(&uvs[v as usize])).copied().collect::<Vec<_>>().into_iter().for_each(|v| {
                        uvs[v as usize] = good;
                        changed = true;
                    });
                }
            }
            if !changed {
                break;
            }
        }
        uvs.iter_mut().filter(|uv| is_bad(uv)).for_each(|uv| *uv = [0.0; 2]);
    }
    Ok(uvs)
}

/// The texture coordinates of `g` with each connected piece moved by whole pictures, so that its middle
/// is between 0 and 1. By where it begins, one that begins just below 0 would move a whole picture away from the rest.
fn unrolled(g: &Geometry) -> Result<Vec<[f64; 2]>> {
    let Some(uvs) = mended(g)? else { return Ok(vec![[0.0; 2]; g.positions.len()]) };
    let mut of: Vec<usize> = (0..uvs.len()).collect();
    fn first(of: &mut [usize], mut v: usize) -> usize {
        while of[v] != v {
            of[v] = of[of[v]];
            v = of[v];
        }
        v
    }
    for t in g.indices.chunks_exact(3) {
        for v in &t[1..] {
            let (a, b) = (first(&mut of, t[0] as usize), first(&mut of, *v as usize));
            of[a] = b;
        }
    }
    let (mut low, mut high) = (vec![[f64::MAX; 2]; uvs.len()], vec![[f64::MIN; 2]; uvs.len()]);
    let pieces: Vec<usize> = (0..uvs.len()).map(|v| first(&mut of, v)).collect();
    for (uv, &p) in uvs.iter().zip(&pieces) {
        (0..2).for_each(|k| (low[p][k], high[p][k]) = (low[p][k].min(uv[k] as f64), high[p][k].max(uv[k] as f64)));
    }
    Ok(uvs.iter().zip(&pieces).map(|(uv, &p)| std::array::from_fn(|k| uv[k] as f64 - ((low[p][k] + high[p][k]) / 2.0).floor())).collect())
}

/// The colour of `image` at `uv`, between its pixels, with the picture repeated.
fn sample(image: &Image, uv: [f64; 2]) -> [f64; 3] {
    let size = [image.width as usize, image.height as usize];
    let at: [f64; 2] = std::array::from_fn(|k| uv[k].rem_euclid(1.0) * size[k] as f64 - 0.5);
    let (low, part) = (at.map(f64::floor), at.map(|c| c - c.floor()));
    let mut out = [0.0; 3];
    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let [x, y]: [usize; 2] = std::array::from_fn(|k| (low[k] as i64 + [dx, dy][k]).rem_euclid(size[k] as i64) as usize);
        let share = [1.0 - part[0], part[0]][dx as usize] * [1.0 - part[1], part[1]][dy as usize];
        let p = 4 * (y * size[0] + x);
        (0..3).for_each(|c| out[c] += share * image.px[p + c] as f64);
    }
    out
}

/// How many corners of a badge are asked what is under them.
const ASKED: usize = 256;

/// Whether `image` is solid where `g` uses it. One corner in a hundred may be off.
fn is_solid(image: &Image, g: &Geometry, corners: &[usize]) -> bool {
    let size = [image.width as usize, image.height as usize];
    let clear = |uv: &[f32; 2]| {
        let [x, y]: [usize; 2] = std::array::from_fn(|k| ((uv[k].rem_euclid(1.0) * size[k] as f32) as usize).min(size[k] - 1));
        image.px[4 * (y * size[0] + x) + 3] < 128
    };
    let uvs = g.uvs.iter().flat_map(|uvs| corners.iter().filter_map(move |&v| uvs.get(v))).filter(|uv| !is_bad(uv));
    uvs.filter(|uv| clear(uv)).count() * 100 <= corners.len()
}

/// Fills in the see-through places of what lies on the clothes or the skin, such as badges, tattoos and the sign on a cap:
/// `over` says of each of the `geometries` how far up it lies, and 0 is what lies on nothing. The one picture of a ped is
/// solid, so what is see-through gets the colour under it: the middle one of the colours that the geometries further down
/// have next to its corners. A picture that something further down also uses, as a cap does with its sign, is only filled
/// in when it is solid there, so that nothing but the sign changes.
pub(crate) fn lay(pictures: &mut [Option<Image>], geometries: &[(&Geometry, usize)], over: &[u8]) {
    let corners = |g: &Geometry| -> Vec<usize> {
        let used: std::collections::BTreeSet<u32> = g.indices.iter().copied().collect();
        used.into_iter().map(|v| v as usize).filter(|&v| v < g.positions.len()).collect()
    };
    let all: Vec<(&Geometry, usize, u8, Vec<usize>)> = geometries.iter().zip(over).map(|(&(g, i), &o)| (g, i, o, corners(g))).collect();
    // the lowest first, so that a badge on something see-through gets what that has become
    let mut order: Vec<(u8, usize)> = (0..pictures.len()).filter_map(|i| all.iter().filter(|a| a.1 == i && a.2 > 0).map(|a| a.2).min().map(|o| (o, i))).collect();
    order.sort_unstable();
    for (o, i) in order {
        let Some(picture) = pictures[i].as_ref().filter(|p| p.px.chunks_exact(4).any(|p| p[3] < 255)) else { continue };
        if !all.iter().filter(|a| a.1 == i && a.2 < o).all(|(g, _, _, corners)| is_solid(picture, g, corners)) {
            continue;
        }
        let mut under: Vec<([f32; 3], [f32; 2], usize)> = Vec::new();
        for (g, j, _, corners) in all.iter().filter(|a| a.2 < o && pictures[a.1].is_some()) {
            let Some(uvs) = &g.uvs else { continue };
            under.extend(corners.iter().filter_map(|&v| uvs.get(v).filter(|uv| !is_bad(uv)).map(|uv| (g.positions[v], *uv, *j))));
        }
        let on: Vec<[f32; 3]> = all.iter().filter(|a| a.1 == i && a.2 >= o).flat_map(|(g, _, _, corners)| corners.iter().map(|&v| g.positions[v])).collect();
        let far = |a: &[f32; 3], b: &[f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>();
        let near = on.iter().step_by(on.len().div_ceil(ASKED).max(1)).filter_map(|p| under.iter().min_by(|a, b| far(p, &a.0).total_cmp(&far(p, &b.0))));
        let colours: Vec<[f64; 3]> = near.filter_map(|(_, uv, i)| pictures[*i].as_ref().map(|p| sample(p, uv.map(f64::from)))).collect();
        let ground: [f64; 3] = std::array::from_fn(|c| {
            let mut all: Vec<f64> = colours.iter().map(|p| p[c]).collect();
            all.sort_by(f64::total_cmp);
            all.get(all.len() / 2).copied().unwrap_or(GREY[c] as f64)
        });
        for p in pictures[i].iter_mut().flat_map(|p| p.px.chunks_exact_mut(4)) {
            let solid = p[3] as f64 / 255.0;
            (0..3).for_each(|c| p[c] = (p[c] as f64 * solid + ground[c] * (1.0 - solid)).round() as u8);
            p[3] = 255;
        }
    }
}

/// Where the pictures of a ped go in one, and the piece of each that is used.
pub(crate) struct Plan {
    tiles: Vec<Tile>,
    /// Of each picture, where its piece begins and ends, and how many pictures a pixel is.
    pieces: Vec<([f64; 2], [f64; 2], [f64; 2])>,
}

/// The plan for `n` pictures, and the texture coordinates of each of the `geometries` in the one they make. Each of those
/// has the number of its picture. The first pictures get the most room.
pub(crate) fn plan(n: usize, geometries: &[(&Geometry, usize)]) -> Result<(Plan, Vec<Vec<[f32; 2]>>)> {
    let tiles = tiles(n)?;
    let mut uvs = Vec::with_capacity(geometries.len());
    for (g, _) in geometries {
        uvs.push(unrolled(g)?);
    }
    let mut pieces = Vec::with_capacity(n);
    for (i, tile) in tiles.iter().enumerate() {
        let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
        // a vertex that no triangle uses takes no room
        for uv in uvs.iter().zip(geometries).filter(|(_, g)| g.1 == i).flat_map(|(u, (g, _))| g.indices.iter().map(|&v| &u[v as usize])) {
            (0..2).for_each(|k| (low[k], high[k]) = (low[k].min(uv[k]), high[k].max(uv[k])));
        }
        if low[0] > high[0] {
            (low, high) = ([0.0; 2], [1.0; 2]);
        }
        pieces.push((low, high, std::array::from_fn(|k| (high[k] - low[k]).max(LEAST) / (tile.size[k] as f64 - 2.0 * EDGE))));
    }
    let placed = uvs.iter().zip(geometries).map(|(uv, (_, i))| {
        let (tile, (low, high, step)): (_, &([f64; 2], [f64; 2], [f64; 2])) = (&tiles[*i], &pieces[*i]);
        uv.iter().map(|uv| std::array::from_fn(|k| ((tile.at[k] as f64 + EDGE + (uv[k].clamp(low[k], high[k]) - low[k]) / step[k]) / SIDE as f64) as f32)).collect()
    });
    let placed = placed.collect();
    Ok((Plan { tiles, pieces }, placed))
}

impl Plan {
    /// The `pictures` in one. `None` is a picture that is not there, and its place is of the colour `ground`.
    pub(crate) fn draw(&self, pictures: &[Option<Image>], ground: [u8; 4]) -> Result<Image> {
        for i in pictures.iter().flatten() {
            ensure!(i.kind == Px::Rgba8 && i.width > 0 && i.height > 0 && i.px.len() == 4 * i.width as usize * i.height as usize, "a picture is not one of 8 bits a colour");
        }
        let mut px = ground.repeat(SIDE * SIDE);
        for ((picture, tile), (low, _, step)) in pictures.iter().zip(&self.tiles).zip(&self.pieces) {
            let Some(image) = picture else { continue };
            // as many samples a side as pixels of the picture go into one of the tile
            let n: [usize; 2] = std::array::from_fn(|k| ((step[k] * [image.width, image.height][k] as f64).ceil() as usize).clamp(1, 16));
            for y in 0..tile.size[1] {
                for x in 0..tile.size[0] {
                    let mut sum = [0.0; 3];
                    for s in 0..n[0] * n[1] {
                        let inside = [(s % n[0]) as f64 + 0.5, (s / n[0]) as f64 + 0.5];
                        let one = sample(image, std::array::from_fn(|k| low[k] + ([x, y][k] as f64 + inside[k] / n[k] as f64 - EDGE) * step[k]));
                        (0..3).for_each(|c| sum[c] += one[c]);
                    }
                    let to = 4 * ((tile.at[1] + y) * SIDE + tile.at[0] + x);
                    (0..3).for_each(|c| px[to + c] = (sum[c] / (n[0] * n[1]) as f64).round() as u8);
                }
            }
        }
        Ok(Image { width: SIDE as u32, height: SIDE as u32, kind: Px::Rgba8, px })
    }
}

/// `image`, one of 8 bits a colour, as a PNG.
pub(crate) fn png(image: &Image) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, image.width, image.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&image.px)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texture::read_png;

    fn join(pictures: &[Option<Image>], geometries: &[(&Geometry, usize)]) -> Result<(Image, Vec<Vec<[f32; 2]>>)> {
        let (plan, uvs) = plan(pictures.len(), geometries)?;
        Ok((plan.draw(pictures, GREY)?, uvs))
    }

    #[test]
    fn a_picture_of_bumps_holds_directions_only() {
        let done = |px: &[[u8; 4]]| {
            let mut i = Image { width: px.len() as u32, height: 1, kind: Px::Rgba8, px: px.concat() };
            directions(&mut i);
            i.px.chunks_exact(4).map(|p| [p[0], p[1]]).collect::<Vec<_>>()
        };
        // black is flat, and what is a direction stays
        let black = [0, 0, 0, 0];
        assert_eq!(done(&[[128, 128, 255, 255], [200, 60, 250, 255], black, [10, 128, 130, 255]]), [[128, 128], [200, 60], [128, 128], [10, 128]]);
        assert_eq!(done(&[black, black]), [[128, 128]; 2]);
        // flat at 188: the values were saved as colours. One of the two at 188 is a slope
        let flat = [188, 188, 255, 255];
        assert_eq!(done(&[flat, flat, flat, [225, 137, 250, 255], black]), [[128, 128], [128, 128], [128, 128], [192, 64], [128, 128]]);
        assert_eq!(done(&[[188, 128, 240, 255]; 2]), [[188, 128]; 2]);
        // the red says nothing, so it is in the alpha. One pixel with a red of its own, and the alpha is not looked at
        for red in [0, 255] {
            assert_eq!(done(&[[red, 128, 255, 128], [red, 60, 0, 200], [red, 128, 0, 0]]), [[128, 128], [200, 60], [0, 128]]);
        }
        assert_eq!(done(&[[255, 128, 255, 200], [128, 128, 255, 200]]), [[255, 128], [128, 128]]);
    }

    #[test]
    fn strong_shine_is_less_rough() {
        let px = [[27, 32, 56, 255], [140, 52, 230, 0], [240, 208, 32, 255], [0, 0, 0, 0], [255, 255, 255, 255]];
        let mut i = Image { width: 5, height: 1, kind: Px::Rgba8, px: px.concat() };
        roughness(&mut i);
        assert_eq!(i.px, [242, 152, 63, 245, 60].map(|g| [0, g, 0, 255]).concat());
    }

    /// Skin is never shinier than the game's own, however strong its shine is. Halfway to the blue of skin is halfway there.
    /// What is dull without that stays as it is, like dark blue cloth.
    #[test]
    fn skin_is_never_wet() {
        let px = [[45, 30, 230, 255], [240, 30, 230, 255], [240, 30, 155, 255], [240, 30, 130, 255], [14, 15, 165, 255]];
        let mut i = Image { width: 5, height: 1, kind: Px::Rgba8, px: px.concat() };
        roughness(&mut i);
        assert_eq!(i.px, [227, 137, 100, 63, 245].map(|g| [0, g, 0, 255]).concat());
    }

    fn geometry(uvs: &[[f32; 2]]) -> Geometry {
        let n = uvs.len();
        Geometry { positions: vec![[0.0; 3]; n], uvs: Some(uvs.to_vec()), more_uvs: Vec::new(), normals: Vec::new(), indices: (0..n as u32).collect(), shader: 0, joints: Vec::new(), weights: Vec::new() }
    }

    /// Four squares, each of one colour: red, green, blue and white.
    fn squares(side: usize) -> Image {
        let colour = |x: usize, y: usize| [[255, 0, 0, 0], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 255, 255]][x * 2 / side + 2 * (y * 2 / side)];
        Image { width: side as u32, height: side as u32, kind: Px::Rgba8, px: (0..side * side).flat_map(|i| colour(i % side, i / side)).collect() }
    }

    fn at(image: &Image, uv: [f32; 2]) -> [u8; 4] {
        let [x, y] = uv.map(|c| (c * SIDE as f32) as usize);
        image.px[4 * (y * SIDE + x)..][..4].try_into().unwrap()
    }

    #[test]
    fn the_tiles_fill_the_picture_and_do_not_overlap() {
        for n in 1..=MOST {
            let tiles = tiles(n).unwrap();
            assert_eq!(tiles.len(), n);
            assert!(tiles.windows(2).all(|t| t[0].size >= t[1].size), "{n}");
            let mut taken = vec![false; 64];
            for t in &tiles {
                for (x, y) in (0..t.size[0] / 128).flat_map(|x| (0..t.size[1] / 128).map(move |y| (x, y))) {
                    let p = &mut taken[(t.at[1] / 128 + y) * 8 + t.at[0] / 128 + x];
                    assert!(!std::mem::replace(p, true), "{n}: {t:?}");
                }
            }
        }
        assert_eq!([4, 5, 7, 8, 13, 16].map(|n| tiles(n).unwrap().iter().filter(|t| t.size[0] == 512).count()), [4, 3, 3, 2, 1, 0]);
        assert!(format!("{:#}", tiles(17).unwrap_err()).contains("up to 16 fit"));
    }

    #[test]
    fn a_vertex_keeps_its_colour() {
        // the same three places, one of them in a picture four to the right and two up
        let places = [[0.2, 0.2], [0.8, 0.3], [0.3, 0.7]];
        let (a, b) = (geometry(&places), geometry(&places.map(|[u, v]| [u + 4.0, v - 2.0])));
        for n in [1, 2, 3, 9, 16] {
            let pictures: Vec<Option<Image>> = (0..n).map(|i| Some(squares(if i % 2 == 0 { 64 } else { 2048 }))).collect();
            let (image, uvs) = join(&pictures, &[(&a, 0), (&b, n - 1)]).unwrap();
            for uvs in &uvs {
                assert_eq!(uvs.iter().map(|&uv| at(&image, uv)).collect::<Vec<_>>(), [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]], "{n}");
            }
            let same = uvs[0].iter().flatten().zip(uvs[1].iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-4);
            assert_eq!(same, n == 1);
            assert!(uvs.iter().flatten().flatten().all(|c| (0.0..1.0).contains(c)));
        }
    }

    #[test]
    fn a_piece_across_the_edge_stays_whole() {
        let (image, uvs) = join(&[Some(squares(64))], &[(&geometry(&[[0.9, 0.1], [1.1, 0.1], [0.9, 0.4]]), 0)]).unwrap();
        assert_eq!((at(&image, uvs[0][0]), at(&image, uvs[0][1])), ([0, 255, 0, 255], [255, 0, 0, 255]));
    }

    /// The room a piece gets does not get smaller by one next to it that begins just below 0, or by a vertex of no triangle.
    #[test]
    fn a_piece_gets_all_of_its_tile() {
        let wide = |g: &Geometry| {
            let (_, uvs) = join(&[Some(squares(64))], &[(g, 0)]).unwrap();
            assert!(uvs[0].iter().flatten().all(|c| (0.0..1.0).contains(c)));
            (uvs[0][1][0] - uvs[0][0][0]) * SIDE as f32
        };
        let piece = [[0.0, 0.0], [0.99, 0.0], [0.0, 0.99]];
        assert!(wide(&geometry(&piece)) > 1015.0);
        assert!(wide(&geometry(&[piece, [[-0.001, 0.0], [0.99, 0.0], [0.0, 0.99]]].concat())) > 1014.0);
        let mut loose = geometry(&[[0.0, 0.0], [0.5, 0.0], [0.0, 0.5], [0.99, 3.0]]);
        loose.indices.truncate(3);
        assert!(wide(&loose) > 1015.0);
    }

    /// A badge on a red sleeve, with one corner next to something green. What is see-through gets the red.
    #[test]
    fn a_badge_gets_the_colour_under_it() {
        let solid = |p: [u8; 4]| Some(Image { width: 1, height: 1, kind: Px::Rgba8, px: p.to_vec() });
        let badge = Some(Image { width: 3, height: 1, kind: Px::Rgba8, px: [[255, 255, 255, 0], [10, 20, 30, 255], [0, 0, 250, 51]].concat() });
        let at = |x: [f32; 3]| Geometry { positions: x.map(|x| [x, 0.0, 0.0]).to_vec(), ..geometry(&[[0.5; 2]; 3]) };
        let (sleeve, glove, on) = (at([0.0, 1.0, 2.0]), at([9.0, 9.0, 9.0]), at([0.1, 1.1, 8.0]));
        let all = [(&sleeve, 0), (&glove, 1), (&on, 2)];
        let mut pictures = [solid([200, 0, 0, 7]), solid([0, 90, 0, 255]), badge.clone()];
        lay(&mut pictures, &all, &[0, 0, 2]);
        assert_eq!(pictures[2].as_ref().unwrap().px, [[200, 0, 0, 255], [10, 20, 30, 255], [160, 0, 50, 255]].concat());
        assert_eq!(pictures[0].as_ref().unwrap().px, [200, 0, 0, 7]);
        // with nothing under it the ground is grey, and a solid picture stays as it is
        let mut alone = [None, None, badge];
        lay(&mut alone, &all, &[0, 0, 2]);
        assert_eq!(alone[2].as_ref().unwrap().px[..4], GREY);
        let mut whole = [None, None, solid([1, 2, 3, 255])];
        lay(&mut whole, &all, &[0, 0, 2]);
        assert_eq!(whole[2].as_ref().unwrap().px, [1, 2, 3, 255]);
    }

    /// A cap and the sign on it have one picture: the cap's half is solid, the sign's is not. What is see-through in the sign
    /// gets the colour of the cap, and a badge on the sign the colour the sign has then. A cap that is see-through itself
    /// keeps its picture.
    #[test]
    fn a_sign_gets_the_colour_of_its_cap() {
        let one = |px: Vec<[u8; 4]>| Some(Image { width: px.len() as u32, height: 1, kind: Px::Rgba8, px: px.concat() });
        let at = |x: f32, u: f32| Geometry { positions: vec![[x, 0.0, 0.0]; 3], ..geometry(&[[u, 0.5]; 3]) };
        let (cap, sign, badge, head) = (at(1.0, 0.125), at(2.0, 0.875), at(3.0, 0.5), at(-9.0, 0.5));
        let all = [(&cap, 0), (&sign, 0), (&badge, 1), (&head, 2)];
        let own = |cap: u8| vec![[200, 0, 0, cap], [200, 0, 0, cap], [9, 9, 9, 255], [255, 255, 255, 0]];
        let mut pictures = [one(own(255)), one(vec![[255, 255, 255, 0]]), one(vec![[0, 90, 0, 255]])];
        lay(&mut pictures, &all, &[0, 1, 2, 0]);
        assert_eq!(pictures[0].as_ref().unwrap().px, [[200, 0, 0, 255], [200, 0, 0, 255], [9, 9, 9, 255], [200, 0, 0, 255]].concat());
        assert_eq!(pictures[1].as_ref().unwrap().px, [200, 0, 0, 255]);
        let mut open = [one(own(3)), None, None];
        lay(&mut open, &all, &[0, 1, 2, 0]);
        assert!(open[0] == one(own(3)));
    }

    #[test]
    fn what_is_missing_is_grey_and_what_is_wrong_is_refused() {
        let g = geometry(&[[0.5, 0.5]; 3]);
        let (image, uvs) = join(&[Some(squares(8)), None, None], &[(&g, 1)]).unwrap();
        assert_eq!(at(&image, uvs[0][0]), GREY);
        let back = read_png(&png(&image).unwrap()).unwrap();
        assert!(back == image);
        assert!(join(&[None], &[(&geometry(&[[f32::NAN, 0.0]; 3]), 0)]).is_err());
        // a few bad ones get the place of a corner next to them, also over a triangle with no good corner
        let mut uvs = vec![[0.25, 0.75]; 60];
        (uvs[0], uvs[1], uvs[2], uvs[3], uvs[59]) = ([f32::NAN, 0.0], [0.0, 1e9], [f32::INFINITY, 0.0], [0.5, 0.5], [f32::NAN; 2]);
        let mut g = geometry(&uvs);
        g.indices = vec![0, 1, 2, 2, 3, 4];
        assert_eq!(bad(&g), 4);
        let uvs = mended(&g).unwrap().unwrap();
        assert_eq!((&uvs[..5], uvs[59]), (&[[0.5, 0.5], [0.5, 0.5], [0.5, 0.5], [0.5, 0.5], [0.25, 0.75]][..], [0.0; 2]));
        assert!(join(&[Some(Image { px: Vec::new(), ..squares(8) })], &[]).is_err());
    }
}
