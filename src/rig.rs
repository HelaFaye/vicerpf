//! Animation rigs (`.zrd`): small programs that work out the turns and moves of a ped's or a vehicle's helper joints from
//! those of its other joints and controls. The layout is in docs/FORMAT.md (Type 109). Read only.

use crate::animdict::text;
use crate::clip::{f32_at, ptr, u16_at, u32_at};
use crate::framefilter::take;
use crate::psin::Dict;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use vicerpf_core::hash::joaat;

/// The chunks every rig has: what its values are, and the values.
const FIELDS: u32 = 0x74D0_0508;
const VALUES: u32 = 0x6257_C371;
/// The values themselves.
const NAME: u32 = 0x868F_EE9A;
const PATH: u32 = 0xC9E2_BFA4;
const CATEGORY: u32 = 0xA0C3_7548;
const LOWEST: u32 = 0xACBB_B725;
const HIGHEST: u32 = 0xC686_F467;
/// The chunks of the program: instructions, inputs, outputs and operands. A rig has one set or the other.
const PROGRAMS: [[u32; 4]; 2] = [[0x9961_3BEB, 0xB688_B77E, 0x2D5F_B8D6, 0x10E0_742F], [0xE636_C3E9, 0x2316_833F, 0x7224_F987, 0xB00F_0959]];
const LINKS: [u32; 3] = [0x8923_9217, 0xB42E_477D, 0x7E82_B3FE];

#[derive(Debug, PartialEq)]
struct Signal {
    kind: u16,
    register: u16,
    name: u32,
}

#[derive(Debug, PartialEq)]
struct Step {
    op: u8,
    registers: Vec<u16>,
    numbers: Vec<f32>,
}

#[derive(Debug, PartialEq)]
struct Rig {
    path: String,
    category: u32,
    lod: [u32; 2],
    registers: u32,
    inputs: Vec<Signal>,
    outputs: Vec<Signal>,
    /// Kind and name of each end.
    links: Vec<[u32; 4]>,
    steps: Vec<Step>,
}

/// The operand of `op` at the start of `d`: how many 16-bit words it has and how many floats after them.
fn operand(op: u8, d: &[u8]) -> Result<(usize, usize)> {
    let n = |o: usize| u16_at(d, o).map(usize::from);
    Ok(match op {
        0x20 => (1, 1),
        0x21 => (1, 3),
        0x22 => (1, 4),
        0x23..=0x25 | 0x4C => (2, 0),
        0x40 | 0x41 | 0x44..=0x48 | 0x4B | 0x50 | 0x51 | 0x53 | 0x54 | 0x57 | 0x60 | 0x61 | 0x63 => (3, 0),
        0x42 | 0x43 | 0x52 | 0x55 | 0x56 | 0x62 => (4, 0),
        0x68 => (9, 0),
        0x70 | 0x71 => (11 + 9 * n(18)?, 0),
        // How long this one is was not worked out: all up to the next operand.
        0x80 => (d.len() / 2, 0),
        0x81..=0x83 => (6 + 3 * n(8)?, 0),
        0x84 => (2 + 154 * n(0)?, 0),
        0x85 => (2 + 2 * n(2)?, 0),
        0x86 => (4 + 9 * (n(0)? + n(2)?) + 11 * n(4)? + 5 * n(6)?, 0),
        _ => bail!("an instruction {op:02X}, which is not known"),
    })
}

fn signals(d: &[u8]) -> Result<Vec<Signal>> {
    let n = u32_at(d, 0)? as usize;
    ensure!(n.checked_mul(8).and_then(|n| n.checked_add(4)) == Some(d.len()), "{n} signals in {} bytes", d.len());
    d[4..].chunks_exact(8).map(|s| Ok(Signal { kind: u16_at(s, 0)?, register: u16_at(s, 2)?, name: u32_at(s, 4)? })).collect()
}

fn steps(code: &[u8], operands: &[u8]) -> Result<(u32, Vec<Step>)> {
    let n = u32_at(code, 0)? as usize;
    ensure!(n > 1 && n.checked_mul(4).and_then(|n| n.checked_add(4)) == Some(code.len()), "{n} instructions in {} bytes", code.len());
    let words: Vec<u32> = code[8..].chunks_exact(4).map(|w| u32_at(w, 0)).collect::<Result<_>>()?;
    let (last, words) = words.split_last().context("no instructions")?;
    ensure!(*last == 0xFF00_0000, "the program ends with {last:08X}");
    let mut end = operands.len();
    let mut steps = Vec::with_capacity(words.len());
    // From the last to the first, as an operand ends where the next one starts.
    for (i, w) in words.iter().enumerate().rev() {
        let (op, at) = ((w >> 24) as u8, (w & 0xFF_FFFF) as usize);
        let d = operands.get(at..end).with_context(|| format!("the operand of instruction {i} is out of place"))?;
        end = at;
        let step = || {
            let (a, b) = operand(op, d)?;
            let size = 2 * a + 4 * b;
            ensure!(size <= d.len() && d.len() - size < 16 && d[size..].iter().all(|b| *b == 0), "{size} bytes of {}", d.len());
            Ok(Step { op, registers: (0..a).map(|k| u16_at(d, 2 * k)).collect::<Result<_>>()?, numbers: (0..b).map(|k| f32_at(d, 2 * a + 4 * k)).collect::<Result<_>>()? })
        };
        steps.push(step().with_context(|| format!("instruction {i} ({op:02X})"))?);
    }
    ensure!(end == 0 || words.is_empty(), "{end} bytes before the first operand");
    steps.reverse();
    Ok((u32_at(code, 4)?, steps))
}

/// The rig at `at` of the virtual block, whose path hashes to `key`.
fn rig(d: &[u8], at: usize, key: u32, left: &mut usize) -> Result<Rig> {
    let size = u32_at(d, at + 4)? as usize;
    take(left, size)?;
    let d = at.checked_add(size).and_then(|end| d.get(at..end)).context("it runs past the end")?;
    ensure!(d.len() > 0x114 && d.starts_with(b"RIG\x02") && d[0x100..].starts_with(b"RIG0\0\x0C\x01\x4C"), "it does not start as a rig");
    let d = &d[0x100..];
    let count = u32_at(d, 0x10)? as usize;
    ensure!(count <= d.len() / 12, "{count} chunks");
    let mut next = 0x14 + 4 * count;
    let mut chunks = HashMap::new();
    for i in 0..count {
        let o = u32_at(d, 0x14 + 4 * i)? as usize;
        ensure!(o == next, "chunk {i} is out of place");
        let (hash, size) = (u32_at(d, o)?, u32_at(d, o + 4)? as usize);
        next = o.checked_add(size).filter(|e| size >= 8 && *e <= d.len()).with_context(|| format!("chunk {i} runs past the end"))?;
        ensure!(chunks.insert(hash, &d[o + 8..next]).is_none(), "two chunks {hash:08X}");
    }
    ensure!(next == d.len(), "{} bytes after its chunks", d.len() - next);
    let chunk = |hash: u32| chunks.get(&hash).copied().with_context(|| format!("no chunk {hash:08X}"));

    let (fields, values) = (chunk(FIELDS)?, chunk(VALUES)?);
    ensure!(4 + 8 * u32_at(fields, 0)? as usize == fields.len(), "its list of values has another size");
    let value = |hash: u32| {
        let f = fields[4..].chunks_exact(8).find(|f| u32_at(f, 0).ok() == Some(hash)).with_context(|| format!("no value {hash:08X}"))?;
        let at = u16_at(f, 4)? as usize;
        values.get(at..at + u16_at(f, 6)? as usize).with_context(|| format!("the value {hash:08X} runs past the end"))
    };
    let path = value(PATH)?.strip_suffix(b"\0").context("its path does not end in a 0")?;
    let path = std::str::from_utf8(path).context("its path is not text")?.to_string();
    ensure!(joaat(&path) == key && u32_at(value(NAME)?, 0)? == key, "the rig {path} has another name's hash");

    let program = PROGRAMS.iter().find(|p| chunks.contains_key(&p[0])).context("no program")?;
    let (registers, steps) = steps(chunk(program[0])?, chunks.get(&program[3]).copied().unwrap_or_default()).with_context(|| path.clone())?;
    let list = |hash| chunks.get(&hash).map_or(Ok(vec![]), |c| signals(c));
    let mut links = vec![];
    for c in LINKS.iter().filter_map(|h| chunks.get(h)) {
        ensure!(c.len() % 16 == 4 && u32_at(c, 0)? as usize == c.len() / 16, "its links have another size");
        for l in c[4..].chunks_exact(16) {
            links.push([u32_at(l, 0)?, u32_at(l, 4)?, u32_at(l, 8)?, u32_at(l, 12)?]);
        }
    }
    let lod = [u32_at(value(LOWEST)?, 0)?, u32_at(value(HIGHEST)?, 0)?];
    let category = u32_at(value(CATEGORY)?, 0)?;
    Ok(Rig { path, category, lod, registers, inputs: list(program[1])?, outputs: list(program[2])?, links, steps })
}

/// The name of a `.zrd` and its rigs, in the order of their paths. `d` is its virtual block.
fn read(d: &[u8]) -> Result<(String, Vec<Rig>)> {
    let name = text(d, 0x38)?;
    ensure!(u32_at(d, 0x68)? == joaat(&name), "{name} has another name's hash");
    let (buckets, count) = (u32_at(d, 0x50)? as usize, u32_at(d, 0x58)? as usize);
    ensure!(buckets <= d.len() / 8 && count <= d.len() / 0x18, "{buckets} buckets and {count} rigs");
    let table = ptr(d, 0x48).context("its rigs point nowhere")?;
    let mut left = d.len();
    let mut rigs = Vec::with_capacity(count);
    for b in 0..buckets {
        let mut node = ptr(d, table + 8 * b);
        while let Some(o) = node {
            ensure!(rigs.len() < count, "more than its {count} rigs");
            let key = u32_at(d, o)?;
            ensure!(key as usize % buckets == b, "the rig {key:08X} is in the wrong bucket");
            let object = ptr(d, o + 8).context("a rig points nowhere")?;
            let at = ptr(d, object + 0x20).context("a rig points nowhere")?;
            rigs.push(rig(d, at, key, &mut left).with_context(|| format!("the rig {key:08X}"))?);
            node = ptr(d, o + 0x10);
        }
    }
    ensure!(rigs.len() == count, "{} rigs and not {count}", rigs.len());
    rigs.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((name, rigs))
}

/// How many rigs the file has, all of them read.
pub fn count(d: &[u8]) -> Result<usize> {
    Ok(read(d)?.1.len())
}

/// The rigs of a `.zrd` as JSON, a line for each signal, link and instruction.
pub fn to_json(d: &[u8], names: &Dict) -> Result<String> {
    let q = |s: &str| Value::from(s).to_string();
    let named = |h: u32| q(&(names.0)(h).unwrap_or_else(|| format!("0x{h:08X}")));
    let block = |key: &str, l: Vec<String>| match l.len() {
        0 => format!("     \"{key}\": []"),
        _ => format!("     \"{key}\": [\n      {}\n     ]", l.join(",\n      ")),
    };
    let signals = |l: &[Signal]| l.iter().map(|s| format!("{{\"name\": {}, \"type\": \"0x{:03X}\", \"register\": {}}}", named(s.name), s.kind, s.register)).collect::<Vec<_>>();
    let (name, rigs) = read(d)?;
    let rigs: Vec<String> = rigs
        .iter()
        .map(|r| {
            let links = r.links.iter().map(|l| format!("[{}, {}, {}, {}]", named(l[0]), named(l[1]), named(l[2]), named(l[3]))).collect();
            let steps = r.steps.iter().map(|s| {
                let words = s.registers.iter().map(u16::to_string);
                let numbers = s.numbers.iter().map(|n| Value::from(*n).to_string());
                format!("[\"{:02X}\"{}]", s.op, words.chain(numbers).map(|w| format!(", {w}")).collect::<String>())
            });
            let parts = [block("inputs", signals(&r.inputs)), block("outputs", signals(&r.outputs)), block("links", links), block("program", steps.collect())];
            format!("    {{\"path\": {}, \"category\": {}, \"lod\": [{}, {}], \"registers\": {},\n{}}}", q(&r.path), named(r.category), r.lod[0], r.lod[1], r.registers, parts.join(",\n"))
        })
        .collect();
    Ok(format!("{{\n  \"name\": {},\n  \"rigs\": [\n{}\n  ]\n}}\n", q(&name), rigs.join(",\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RIG_PATH: &str = "anim/rig/made_up";

    fn chunk(hash: u32, data: Vec<u8>) -> Vec<u8> {
        let size = data.len() as u32 + 8;
        [hash.to_le_bytes().to_vec(), size.to_le_bytes().to_vec(), data].concat()
    }

    fn words(w: &[u32]) -> Vec<u8> {
        w.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// A file with one rig: a number, then a sum of it and the one input.
    fn made_up() -> Vec<u8> {
        let path = [RIG_PATH.as_bytes(), b"\0\0\0\0"].concat();
        let field = |hash: u32, at: u32, size: u32| [hash, at | size << 16];
        let fields = [vec![5], field(CATEGORY, 0, 4).to_vec(), field(PATH, 4, 17).to_vec(), field(NAME, 24, 4).to_vec(), field(LOWEST, 28, 4).to_vec(), field(HIGHEST, 32, 4).to_vec()].concat();
        let values = [words(&[joaat("ped")]), path, words(&[joaat(RIG_PATH), 0, 2])].concat();
        let mut operands = vec![3, 0];
        operands.extend(1.5f32.to_le_bytes());
        operands.extend([0, 0, 4, 0, 3, 0, 1, 0, 0, 0]);
        let chunks = [
            chunk(FIELDS, words(&fields)),
            chunk(VALUES, values),
            chunk(PROGRAMS[0][0], words(&[4, 5, 0x2000_0000, 0x4000_0008, 0xFF00_0000])),
            chunk(PROGRAMS[0][1], words(&[1, 0x0001_0301, joaat("elbow")])),
            chunk(PROGRAMS[0][2], words(&[1, 0x0004_0301, joaat("sleeve")])),
            chunk(PROGRAMS[0][3], operands),
            chunk(LINKS[0], words(&[1, joaat("float"), joaat("elbow"), joaat("float"), joaat("sleeve")])),
        ];
        let mut body = [b"RIG0\0\x0C\x01\x4C".to_vec(), words(&[0, 0, chunks.len() as u32])].concat();
        let mut next = 0x14 + 4 * chunks.len();
        for c in &chunks {
            body.extend((next as u32).to_le_bytes());
            next += c.len();
        }
        chunks.iter().for_each(|c| body.extend(c));
        let size = (body.len() + 0x100) as u32;
        body[8..12].copy_from_slice(&size.to_le_bytes());

        let mut d = vec![0u8; 0x200];
        let mut put = |o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        let to = |o: u64| (0x5000_0000 + o).to_le_bytes();
        put(0x38, b"rigs");
        put(0x47, &[0x84]);
        put(0x48, &to(0x80));
        put(0x50, &1u32.to_le_bytes());
        put(0x58, &1u32.to_le_bytes());
        put(0x68, &joaat("rigs").to_le_bytes());
        put(0x80, &to(0x90));
        put(0x90, &joaat(RIG_PATH).to_le_bytes());
        put(0x98, &to(0xB0));
        put(0xD0, &to(0x100));
        put(0x100, b"RIG\x02");
        put(0x104, &size.to_le_bytes());
        d.extend(body);
        d
    }

    #[test]
    fn a_rig_file_reads() {
        let d = made_up();
        let (name, rigs) = read(&d).unwrap();
        assert_eq!((name.as_str(), count(&d).unwrap()), ("rigs", 1));
        let r = &rigs[0];
        assert_eq!((r.path.as_str(), r.lod, r.registers), (RIG_PATH, [0, 2], 5));
        assert_eq!(r.steps, [Step { op: 0x20, registers: vec![3], numbers: vec![1.5] }, Step { op: 0x40, registers: vec![4, 3, 1], numbers: vec![] }]);
        let known = ["elbow", "sleeve", "ped", "float"];
        let find = |h: u32| known.iter().find(|n| joaat(n) == h).map(|n| n.to_string());
        let text = to_json(&d, &Dict(&find)).unwrap();
        assert!(text.contains(r#"{"name": "elbow", "type": "0x301", "register": 1}"#), "{text}");
        assert!(text.contains(r#"["20", 3, 1.5]"#) && text.contains(r#"["40", 4, 3, 1]"#), "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!((&v["rigs"][0]["category"], &v["rigs"][0]["links"][0][3]), (&Value::from("ped"), &Value::from("sleeve")));
    }

    #[test]
    fn a_rig_file_cut_short() {
        let d = made_up();
        for n in 0..d.len() {
            assert!(read(&d[..n]).is_err(), "cut at {n}");
        }
        for at in 0..d.len() {
            for v in [0, 1, 0x7F, 0xFF, d[at] ^ 0x80] {
                let mut b = d.clone();
                b[at] = v;
                let _ = to_json(&b, &Dict(&|_| None));
            }
        }
    }

    /// Every `.zrd` of the game reads, and its JSON is JSON with as many rigs, signals and instructions.
    #[test]
    #[ignore = "needs the game (VICERPF_GAME_DIR)"]
    fn game_rigs() {
        crate::tests::every(&["rd"], |_, d, virt| {
            let d = d.get(..virt).context("shorter than its virtual block")?;
            let (_, rigs) = read(d)?;
            ensure!(!rigs.is_empty(), "no rigs");
            let v: Value = serde_json::from_str(&to_json(d, &Dict(&|_| None))?)?;
            for (r, j) in rigs.iter().zip(v["rigs"].as_array().context("no rigs in the JSON")?) {
                let n = |key: &str| j[key].as_array().map_or(0, Vec::len);
                ensure!((n("inputs"), n("outputs"), n("links"), n("program")) == (r.inputs.len(), r.outputs.len(), r.links.len(), r.steps.len()), "{} lost something", r.path);
            }
            Ok(())
        });
    }
}
