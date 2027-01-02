//! Joint limits (`.zjd`): how far each joint of a ped may turn and swing. A file has sets of them by name. The layout is
//! in docs/FORMAT.md (Type 77). Read only: each set ends in a checksum that is not worked out here.

use crate::animdict::text;
use crate::clip::{f32_at, ptr, u32_at};
use crate::framefilter::{objects, take};
use crate::psin::Dict;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use vicerpf_core::hash::joaat;

/// The kinds of limit of a set and where its array of them is. The game's files only have the first.
const KINDS: [(&str, usize); 4] = [("swing and twist", 0x18), ("angle", 0x28), ("translation", 0x38), ("scale", 0x48)];

#[derive(Debug, PartialEq)]
pub struct Limit {
    pub bone: u32,
    /// The quaternion the limit is measured from.
    frame: [f32; 4],
    /// The least and the most twist, in radians.
    twist: [f32; 2],
    /// Up to eight: the least twist, the most twist and the most swing of each.
    points: Vec<[f32; 3]>,
    mode: u8,
    axis: char,
}

#[derive(Debug, PartialEq)]
struct Set {
    name: String,
    limits: Vec<Limit>,
}

fn read(d: &[u8]) -> Result<Vec<Set>> {
    let mut left = d.len();
    objects(d)?.into_iter().map(|(hash, x)| {
        let name = text(d, x + 0x58)?;
        take(&mut left, name.len())?;
        ensure!(joaat(&name) == hash, "the set {name} has another name's hash");
        for (kind, at) in &KINDS[1..] {
            ensure!(u32_at(d, x + at + 4)? == 0, "the set {name} has {kind} limits, which no file of the game has");
        }
        let n = u32_at(d, x + KINDS[0].1 + 4)? as usize;
        take(&mut left, n.checked_mul(0x90).context("too many limits")?)?;
        let at = if n > 0 { ptr(d, x + KINDS[0].1 + 8).context("limits that point nowhere")? } else { 0 };
        let limits = (0..n).map(|i| limit(d, at + 0x90 * i).with_context(|| format!("the set {name}, limit {i}"))).collect::<Result<_>>()?;
        Ok(Set { name, limits })
    }).collect()
}

pub fn limit(d: &[u8], o: usize) -> Result<Limit> {
    let d = d.get(o..o + 0x90).context("it runs past the end")?;
    let f = |o: usize| {
        let x = f32_at(d, o)?;
        ensure!(x.is_finite(), "no number at +{o:X}");
        Ok(x)
    };
    let points = u32_at(d, 0x78)? as usize;
    ensure!(points <= 8, "{points} points, it holds 8");
    Ok(Limit {
        bone: u32_at(d, 0x80)?,
        frame: [f(0)?, f(4)?, f(8)?, f(12)?],
        twist: [f(0x10)?, f(0x14)?],
        points: (0..points).map(|i| Ok([f(0x18 + 12 * i)?, f(0x1C + 12 * i)?, f(0x20 + 12 * i)?])).collect::<Result<_>>()?,
        mode: d[0x7C],
        axis: *['x', 'y', 'z'].get(d[0x7D] as usize).with_context(|| format!("it twists about axis {}", d[0x7D]))?,
    })
}

impl Limit {
    /// Its fields as JSON, without the bone and the braces.
    pub fn json(&self) -> String {
        let list = |l: &[f32]| format!("[{}]", l.iter().map(f32::to_string).collect::<Vec<_>>().join(", "));
        let frame = if self.frame == [0.0, 0.0, 0.0, 1.0] { String::new() } else { format!("\"frame\": {}, ", list(&self.frame)) };
        let points: Vec<String> = self.points.iter().map(|p| list(p)).collect();
        format!("{frame}\"axis\": \"{}\", \"twist\": {}, \"mode\": {}, \"points\": [{}]", self.axis, list(&self.twist), self.mode, points.join(", "))
    }
}

/// How many sets the file has, all of them read.
pub fn count(d: &[u8]) -> Result<usize> {
    Ok(read(d)?.len())
}

/// The sets of a `.zjd` as JSON, a line for each joint. `d` is its virtual block.
pub fn to_json(d: &[u8], names: &Dict) -> Result<String> {
    let q = |s: &str| Value::from(s).to_string();
    let sets: Vec<String> = read(d)?.iter().map(|s| {
        let limits: Vec<String> = s.limits.iter().map(|l| {
            let bone = (names.0)(l.bone).unwrap_or_else(|| format!("0x{:08X}", l.bone));
            format!("      {{\"bone\": {}, {}}}", q(&bone), l.json())
        }).collect();
        let limits = if limits.is_empty() { "[]".into() } else { format!("[\n{}\n    ]", limits.join(",\n")) };
        format!("    {{\"name\": {}, \"limits\": {limits}}}", q(&s.name))
    }).collect();
    let units = json!("angles in radians; a point is [least twist, most twist, most swing]");
    Ok(format!("{{\n  \"units\": {units},\n  \"sets\": [\n{}\n  ]\n}}\n", sets.join(",\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two sets: "elbow" with two limits, its name in place, and "stiff_shoulder_set" with none, its name apart.
    fn made_up() -> Vec<u8> {
        let mut d = vec![0u8; 0x320];
        let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        let to = |o: u64| (0x5000_0000 + o).to_le_bytes();
        let mut sets = [("elbow", 0x100u64), ("stiff_shoulder_set", 0x180)];
        sets.sort_by_key(|s| joaat(s.0));
        put(0x20, &to(0x40));
        put(0x28, &[2, 0, 2, 0]);
        put(0x30, &to(0x50));
        put(0x38, &[2, 0, 2, 0]);
        for (i, (name, at)) in sets.iter().enumerate() {
            put(0x40 + 4 * i, &joaat(name).to_le_bytes());
            put(0x50 + 8 * i, &to(*at));
        }
        put(0x118, &[2, 0, 0, 0, 2, 0, 0, 0]);
        put(0x120, &to(0x200));
        put(0x158, b"elbow");
        put(0x167, &[0x85]);
        put(0x1D8, &to(0x70));
        put(0x1E0, &[18, 0, 19, 0]);
        put(0x70, b"stiff_shoulder_set");
        for (o, bone, points, axis) in [(0x200, 7u32, 1u32, 0u8), (0x290, 9, 0, 2)] {
            for (i, x) in [0.0f32, 0.0, 0.0, 1.0, -0.5, 1.25, 0.0, 0.0, 0.75].iter().enumerate() {
                put(o + 4 * i, &x.to_le_bytes());
            }
            put(o + 0x78, &points.to_le_bytes());
            put(o + 0x7C, &[4, axis]);
            put(o + 0x80, &bone.to_le_bytes());
        }
        d
    }

    #[test]
    fn a_joint_limit_file_reads() {
        let mut d = made_up();
        let sets = read(&d).unwrap();
        assert_eq!(count(&d).unwrap(), 2);
        assert!(sets.iter().find(|s| s.name == "stiff_shoulder_set").unwrap().limits.is_empty());
        let elbow = sets.iter().find(|s| s.name == "elbow").unwrap();
        assert_eq!(elbow.limits.len(), 2);
        let first = Limit { bone: 7, frame: [0.0, 0.0, 0.0, 1.0], twist: [-0.5, 1.25], points: vec![[0.0, 0.0, 0.75]], mode: 4, axis: 'x' };
        assert_eq!(elbow.limits[0], first);
        let names = |h: u32| (h == 7).then(|| "SKEL_L_Forearm".to_string());
        let text = to_json(&d, &Dict(&names)).unwrap();
        assert!(text.contains(r#"{"bone": "SKEL_L_Forearm", "axis": "x", "twist": [-0.5, 1.25], "mode": 4, "points": [[0, 0, 0.75]]}"#), "{text}");
        assert!(text.contains(r#"{"bone": "0x00000009", "axis": "z", "twist": [-0.5, 1.25], "mode": 4, "points": []}"#), "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["sets"].as_array().unwrap().len(), 2);
        // measured from a turned frame, it says so
        d[0x200..0x204].copy_from_slice(&0.5f32.to_le_bytes());
        assert!(to_json(&d, &Dict(&names)).unwrap().contains(r#""frame": [0.5, 0, 0, 1], "#));
    }

    #[test]
    fn a_damaged_joint_limit_file_is_refused_or_read() {
        let d = made_up();
        let says = |o: usize, v: u8, text: &str| {
            let mut b = d.clone();
            b[o] = v;
            let e = format!("{:#}", read(&b).unwrap_err());
            assert!(e.contains(text), "{text}: {e}");
        };
        says(0x12C, 1, "angle limits");
        says(0x278, 9, "9 points");
        says(0x27D, 3, "axis 3");
        says(0x11C, 0xFF, "larger than the file");
        says(0x158, b'E' + 1, "another name's hash");
        for i in 0..d.len() {
            for v in [0, 0xFF, d[i] ^ 0x80] {
                let mut b = d.clone();
                b[i] = v;
                let _ = to_json(&b, &Dict(&|_| None));
            }
            let _ = to_json(&d[..i], &Dict(&|_| None));
        }
    }

    /// Every `.zjd` of the game reads: its limits are numbers, each bone is in a set once, and the JSON is JSON.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn game_joint_limits() {
        crate::tests::every(&["jd"], |_, d, virt| {
            let d = d.get(..virt).context("shorter than its virtual block")?;
            let sets = read(d)?;
            ensure!(!sets.is_empty(), "no sets");
            for s in &sets {
                let bones: std::collections::HashSet<u32> = s.limits.iter().map(|l| l.bone).collect();
                ensure!(bones.len() == s.limits.len(), "{} has a bone twice", s.name);
                ensure!(s.limits.iter().all(|l| l.twist[0] <= l.twist[1] && l.points.iter().all(|p| p[0] <= p[1] && p[2] >= 0.0)), "{} has a limit upside down", s.name);
            }
            let v: Value = serde_json::from_str(&to_json(d, &Dict(&|_| None))?)?;
            ensure!(v["sets"].as_array().is_some_and(|l| l.len() == sets.len()), "other sets");
            Ok(())
        });
    }
}
