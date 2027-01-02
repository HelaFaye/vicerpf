//! `.zsp` (resource type 100): where there is free space over one 128 m square of the navmesh, as an octree of which
//! only the nodes that hold something are stored. The file has a hash map from a node's key to its place in an array,
//! and the array of the nodes' values. docs/FORMAT.md, "Free space (type 100)".

use std::collections::HashMap;
use std::fmt::Write;

use anyhow::{Context, Result, ensure};

use crate::clip::{f32_at, ptr, u32_at};

/// The value of a node that is split in eight.
const INNER: u32 = 0xFF00;
/// The bits a leaf's value uses.
const LEAF: u32 = 0x67F03;
/// The side of the square a file covers, and of the finest node, in metres.
const SQUARE: u32 = 128;
const FINEST: u32 = 4;

pub struct Tree {
    /// The navmesh it belongs to: row * 512 + column.
    pub navmesh: u32,
    /// The corner of the cube the tree splits, and the cube's side.
    pub min: [f32; 3],
    pub size: u32,
    /// The parts of the tree that hold something, in the order of the tree.
    pub leaves: Vec<Leaf>,
}

#[derive(Debug, PartialEq)]
pub struct Leaf {
    pub key: u64,
    pub min: [f32; 3],
    pub size: u32,
    pub ground: bool,
    pub water: bool,
    /// The height of the ground, or of the water's top in a leaf that holds it.
    pub z: Option<f32>,
    /// How far solid things are at least, in metres: 0, 4, 8 or 16. None in a leaf of ground.
    pub clearance: Option<u32>,
    pub depth_class: u32,
}

/// The hash the game's map uses: the 64-bit finalizer of MurmurHash3.
fn mixed(mut k: u64) -> u64 {
    k = (k ^ (k >> 33)).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    k = (k ^ (k >> 33)).wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    k ^ (k >> 33)
}

/// The nodes of the map: each key with its value.
fn nodes(d: &[u8]) -> Result<HashMap<u64, u32>> {
    let (groups, n) = (u32_at(d, 0x10)? as usize, u32_at(d, 0x14)? as usize);
    ensure!(groups.is_power_of_two(), "{groups} groups in the map");
    let map = ptr(d, 0x18).context("no map")?;
    let map = groups.checked_mul(272).and_then(|len| d.get(map..map.checked_add(len)?)).context("the map runs past the end")?;
    let values = ptr(d, 0x20).context("no values")?;
    let values = n.checked_mul(4).and_then(|len| d.get(values..values.checked_add(len)?)).context("the values run past the end")?;
    let mut out = HashMap::with_capacity(n);
    let mut taken = vec![false; n];
    for group in map.chunks_exact(272) {
        for (slot, &control) in group[..16].iter().enumerate() {
            if control & 0x80 != 0 {
                continue;
            }
            let at = 16 + 16 * slot;
            let u64_ = |o: usize| u64::from_le_bytes(group[o..o + 8].try_into().expect("8 bytes"));
            let (key, i) = (u64_(at), u64_(at + 8) as usize);
            ensure!(control as u64 == mixed(key) & 127, "node {key:#x} has another key's hash");
            ensure!(i < n && !std::mem::replace(&mut taken[i], true), "node {key:#x} has the value of place {i} of {n}");
            let value = u32::from_le_bytes(values[4 * i..4 * i + 4].try_into()?);
            ensure!(out.insert(key, value).is_none(), "node {key:#x} is there twice");
        }
    }
    ensure!(out.len() == n, "{} nodes in the map, {n} in the header", out.len());
    Ok(out)
}

pub fn read(d: &[u8]) -> Result<Tree> {
    let (size, navmesh) = (u32_at(d, 0x28)?, u32_at(d, 0x34)?);
    ensure!(size.is_power_of_two() && (SQUARE..=1 << 16).contains(&size) && u32_at(d, 0x2C)? == size && u32_at(d, 0x30)? == size, "a cube of {size} m");
    let min = [f32_at(d, 0x40)?, f32_at(d, 0x44)?, f32_at(d, 0x48)?];
    ensure!(min[0] == (navmesh % 512) as f32 * 128.0 - 32768.0 && min[1] == (navmesh / 512) as f32 * 128.0 - 32768.0, "navmesh {navmesh} is not at {} {}", min[0], min[1]);
    let nodes = nodes(d)?;
    ensure!(nodes.contains_key(&1), "the tree has no root");
    let mut leaves = vec![];
    for (&key, &v) in &nodes {
        let bits = 63 - key.leading_zeros().min(63);
        ensure!(bits % 3 == 0 && size >> (bits / 3) >= FINEST, "node {key:#x} is not in a cube of {size} m");
        ensure!(key == 1 || nodes.get(&(key >> 3)) == Some(&INNER), "node {key:#x} has no parent");
        if v == INNER {
            continue;
        }
        // a set bit is the lower half: y, x, z from the lowest bit
        let (mut at, mut side) = ([0; 3], size);
        for level in (0..bits / 3).rev() {
            side /= 2;
            let child = key >> (3 * level);
            for (axis, bit) in [(0, 2), (1, 1), (2, 4)] {
                at[axis] += if child & bit == 0 { side } else { 0 };
            }
        }
        ensure!(at[0] < SQUARE && at[1] < SQUARE, "node {key:#x} is outside its square");
        ensure!(v & 1 != 0 && v & !LEAF == 0, "node {key:#x} has the value {v:#x}");
        let (ground, water, height) = (v & 2 != 0, v & 0x100 != 0, v >> 11 & 15);
        ensure!(ground || water || v & 0x7E00 == 0, "node {key:#x} of air has the value {v:#x}");
        ensure!(!ground || v & 0x60600 == 0, "node {key:#x} of ground has the value {v:#x}");
        let min = std::array::from_fn(|i| min[i] + at[i] as f32);
        leaves.push(Leaf {
            key, min, size: side, ground, water,
            z: (ground || height > 0).then(|| min[2] + (height * side) as f32 / 16.0),
            clearance: (!ground).then(|| [0, 4, 8, 16][(v >> 17 & 3) as usize]),
            depth_class: v >> 9 & 3,
        });
    }
    leaves.sort_by_key(|l| l.key << l.key.leading_zeros());
    Ok(Tree { navmesh, min, size, leaves })
}

/// One line a leaf: a file holds up to thousands of them.
pub fn to_json(t: &Tree) -> String {
    let [x, y, z] = t.min;
    let mut s = format!("{{\n  \"navmesh\": {},\n  \"min\": [{x}, {y}, {z}],\n  \"size\": {},\n  \"leaves\": [", t.navmesh, t.size);
    for (i, l) in t.leaves.iter().enumerate() {
        let kind = match (l.ground, l.water) {
            (false, false) => "air",
            (true, false) => "ground",
            (false, true) => "water",
            (true, true) => "ground_under_water",
        };
        let [x, y, z] = l.min;
        let _ = write!(s, "{}\n    {{\"min\": [{x}, {y}, {z}], \"size\": {}, \"kind\": \"{kind}\"", if i > 0 { "," } else { "" }, l.size);
        if let Some(z) = l.z {
            let _ = write!(s, ", \"{}\": {z}", if l.ground { "ground_z" } else { "water_z" });
        }
        if let Some(c) = l.clearance {
            let _ = write!(s, ", \"clearance\": {c}");
        }
        if l.water && !l.ground {
            let _ = write!(s, ", \"depth_class\": {}", l.depth_class);
        }
        s.push('}');
    }
    s.push_str(if t.leaves.is_empty() { "]\n}\n" } else { "\n  ]\n}\n" });
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of navmesh 200 * 512 + 300 with these nodes in a map of one or more groups.
    fn made_up(size: u32, nodes: &[(u64, u32)]) -> Vec<u8> {
        let groups = nodes.len().div_ceil(16).next_power_of_two().max(8);
        let mut d = vec![0; 0x60 + 272 * groups + 4 * nodes.len()];
        let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        put(0x10, &[groups as u32, nodes.len() as u32].map(u32::to_le_bytes).concat());
        put(0x18, &[0x5000_0060u64, 0x5000_0060 + 272 * groups as u64].map(u64::to_le_bytes).concat());
        put(0x28, &[size, size, size, 200 * 512 + 300].map(u32::to_le_bytes).concat());
        put(0x40, &[300.0f32 * 128.0 - 32768.0, 200.0 * 128.0 - 32768.0, -128.0].map(f32::to_le_bytes).concat());
        let mut used = vec![0; groups];
        for g in 0..groups {
            put(0x60 + 272 * g, &[0x80; 16]);
        }
        for (i, &(key, value)) in nodes.iter().enumerate() {
            let h = mixed(key);
            let mut g = (h >> 7) as usize & (groups - 1);
            while used[g] == 16 {
                g = (g + 1) & (groups - 1);
            }
            put(0x60 + 272 * g + used[g], &[(h & 127) as u8]);
            put(0x60 + 272 * g + 16 + 16 * used[g], &[key, i as u64].map(u64::to_le_bytes).concat());
            put(0x60 + 272 * groups + 4 * i, &value.to_le_bytes());
            used[g] += 1;
        }
        d
    }

    #[test]
    fn a_tree_gives_the_place_of_its_leaves() {
        // the root of 128 m, its lowest child (all three bits set) of 64 m split again, its highest of air
        let d = made_up(128, &[(1, INNER), (0o17, INNER), (0o10, 0x60001), (0o177, 3 | 8 << 11), (0o176, 0x101 | 3 << 9 | 4 << 11), (0o175, 0x103)]);
        let t = read(&d).unwrap();
        assert_eq!((t.navmesh, t.min, t.size), (102_700, [5632.0, -7168.0, -128.0], 128));
        let l = |key, min, size, ground, water, z, clearance, depth_class| Leaf { key, min, size, ground, water, z, clearance, depth_class };
        assert_eq!(t.leaves, [
            l(0o10, [5696.0, -7104.0, -64.0], 64, false, false, None, Some(16), 0),
            l(0o175, [5664.0, -7168.0, -128.0], 32, true, true, Some(-128.0), None, 0),
            l(0o176, [5632.0, -7136.0, -128.0], 32, false, true, Some(-120.0), Some(0), 3),
            l(0o177, [5632.0, -7168.0, -128.0], 32, true, false, Some(-112.0), None, 0),
        ]);
        let v: serde_json::Value = serde_json::from_str(&to_json(&t)).unwrap();
        assert_eq!(v["leaves"][0], serde_json::json!({"min": [5696, -7104, -64], "size": 64, "kind": "air", "clearance": 16}));
        assert_eq!(v["leaves"][2], serde_json::json!({"min": [5632, -7136, -128], "size": 32, "kind": "water", "water_z": -120, "clearance": 0, "depth_class": 3}));
        assert_eq!(v["leaves"][3]["ground_z"], -112);
        // an empty square is a root alone
        let v: serde_json::Value = serde_json::from_str(&to_json(&read(&made_up(256, &[(1, INNER)])).unwrap())).unwrap();
        assert_eq!((&v["size"], &v["leaves"]), (&serde_json::json!(256), &serde_json::json!([])));
    }

    #[test]
    fn a_broken_tree_is_an_error() {
        let bad = |size, nodes: &[(u64, u32)]| read(&made_up(size, nodes)).is_err();
        assert!(bad(128, &[(0o10, 1)]), "no root");
        assert!(bad(128, &[(1, INNER), (0o100, 1)]), "no parent");
        assert!(bad(128, &[(1, 1), (0o10, 1)]), "a leaf with a child");
        assert!(bad(128, &[(1, INNER), (0b100, 1)]), "a key between two levels");
        assert!(bad(128, &[(1, 0x81)]), "an unknown bit");
        assert!(bad(256, &[(1, INNER), (0o10, 1)]), "a node outside the square");
        assert!(bad(100, &[(1, INNER)]));
        assert!(bad(128, &[(1, INNER), (0, 1)]));
        let good = made_up(128, &[(1, INNER), (0o17, 3), (0o10, 1)]);
        for n in 0..good.len() {
            assert!(read(&good[..n]).is_err(), "cut at {n}");
        }
        for o in (0..0x60).step_by(4) {
            for v in [0u32, 1, 0x5000_0010, 0x8000_0000, u32::MAX] {
                let mut d = good.clone();
                d[o..o + 4].copy_from_slice(&v.to_le_bytes());
                let _ = read(&d);
            }
        }
    }

    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_free_space_file() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        let n: [AtomicU64; 6] = Default::default();
        crate::tests::every(&["sp"], |name, d, virt| {
            ensure!(d.len() == virt, "a physical block");
            let t = read(d)?;
            // no name list here, so an entry shows its name's hash. It is that of the name the navmesh number gives, but
            // for the squares of a changed place (`<place>_navmesh[x][y]`)
            let named = vicerpf_core::hash::name64(&format!("navmesh[{}][{}]", t.navmesh % 512, t.navmesh / 512));
            n[5].fetch_add((name == format!("{named:016x}.zsp")) as u64, Relaxed);
            for l in &t.leaves {
                let kind = l.ground as usize + 2 * l.water as usize;
                n[if kind == 2 && l.z.is_some() { 4 } else { kind }].fetch_add(1, Relaxed);
            }
            serde_json::from_str::<serde_json::Value>(&to_json(&t))?;
            Ok(())
        });
        println!("PASS leaves of air, ground, water, ground under water, water with a top; files named after their navmesh: {n:?}");
    }
}
