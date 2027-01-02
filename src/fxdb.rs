//! Effect databases (`.fxdb`, magic `SGD5`: shaders.rpf/shaders/v2/fxdb/sga_xbsx_final.fxdb and
//! sga_xbsx_final_init.fxdb) to their reflection tables, for `convert` (`<entry>.json`).
//!
//! The reader is 0x142499630 (RVA 0x2499630, image base 0x140000000). All numbers are little endian.
//! Marked [guess] is what the file and the reader do not settle.
//!
//! - File: `SGD5` (the reader also takes `SGD4`, which has no stamp), u64 stamp (not checked), u32 n
//!   shared descriptor groups (u32 size, bytes), the shared parameter table (u32 size, bytes), six shader
//!   arrays (u32 count, shaders), u32 n effects, then 5 bytes the game does not read (`01 00 00 00 00`).
//! - The six shader arrays are VS (final also keeps "MS" names there), PS, GS (by its names only),
//!   two empty ones (hull and domain [guess]) and CS, in the order of the six reader calls.
//! - Shader (ctor 0x14247F590): u8 name length (with the NUL), name, u8 version (50 to 66; shader model
//!   times 10 [guess]), u32 size and the payload, u64 hash (the key of the game's dedup table), 0x90
//!   bytes of reflection (not decoded), u32 n and n bytes (not decoded). The payload is u32 0xDDCE7,
//!   u32 its size, u32 the inflated size, then raw deflate: a DXBC container. Its PSV0 chunk lists the
//!   bindings (type, space, lower and upper register, DXIL resource kind); the names are stripped.
//! - Effect (ctor 0x14247B6C0, read from 0x14247B760): u8 name length, name, u32 memory size, six
//!   stage lists (u32 n, n u32 indexes into the shader array of that stage), 0x48 and 8 bytes (not
//!   decoded), four state tables of 16, 24, 68 and 36-byte records (u32 n each; rasterizer,
//!   depth-stencil, blend [guess]; not decoded), u32 n techniques, u32 n and n passes of 24 bytes, a u32
//!   list of pass bindings (not decoded), u32 X (0 or 0x80000000 in both files; else X bytes follow),
//!   the parameter table (u32 size, bytes), a block (u32 size, bytes; not decoded), u32 W: W & 0xFFFFFF
//!   descriptor groups (u32 size and a group, or 0x80000000 and the u32 key of a shared group), and the
//!   names block (u32 size, NUL-separated technique and pass names).
//! - Technique u32: bits 0-14 the name's offset in the names block, bit 15 a flag (a model variant
//!   [guess]), bits 16-23 the first pass, bits 24-31 the pass count.
//! - Pass: bytes 0-5 the 1-based place in the effect's stage list for each stage (0 none), 6-8 indexes
//!   into state tables 1-3 (used when byte 10 has bit 0, 1, 2), 14-15 the name's offset, 18-21 up to
//!   four descriptor groups (0xFF none). Bytes 9, 11 and 16-17 are not known.
//! - Parameter table: u16 resources, u16 variables, u16 0, u16 the table's size & 0xFFFF, then 24-byte
//!   records (u8 type, u8 sub, u16 index, u16 count, u16 var offset, u32 name offset, u32 size, u32 joaat
//!   of the lower-case name, u32 a second hash, equal to the first in 118,568 of 121,285), then a pool of
//!   sampler names. Type 0x23 is a sampler (name offset counted from the record), 0x30 a constant buffer
//!   (index the register, size in bytes, count & 0x3FFF its variables, which start var offset bytes
//!   after it); others textures and buffers (index the register), their kind by type and sub as in
//!   `kind` below, found by joining to the PSV0 bindings. Bit 7 of the type is a flag ("space 0" [guess]).
//!   A variable record: u8 type (9 float, 10 float2, 11 float3, 12 float4, 14 float4x4; the others from
//!   the gaps to the next variable [guess]), u16 array count at +2, u32 offset at +4, hash at +16.
//!
//! Not known: the shader's 0x90 bytes and its extra bytes, the effect's 0x48 and 8-byte blocks, the
//! state tables' fields, the pass binding lists, the second hash where it differs, the group header
//! flags, the stamp. The names of textures, buffers and constant buffer variables are not in the file.

use crate::psin::Dict;
use anyhow::{ensure, Context, Result};
use rayon::prelude::*;
use serde_json::{json, Map, Value};
use std::io::Read;

const STAGES: [&str; 6] = ["VS", "PS", "GS", "S3", "S4", "CS"];

pub struct Fxdb {
    pub shared: Params,
    /// the six arrays, by stage
    pub shaders: Vec<Vec<Shader>>,
    pub effects: Vec<Effect>,
}

pub struct Shader {
    pub name: String,
    /// of the inflated DXBC container
    pub size: usize,
    /// PSV0: type, space, lower, upper, kind, flags
    pub bindings: Vec<[u32; 6]>,
}

pub struct Effect {
    pub name: String,
    pub techniques: Vec<Technique>,
    pub passes: Vec<Pass>,
    pub params: Params,
}

pub struct Technique {
    pub name: String,
    pub first: u16,
    pub count: u8,
}

pub struct Pass {
    pub name: String,
    /// (stage, shader name)
    pub shaders: Vec<(usize, String)>,
}

pub struct Params {
    pub res: Vec<Res>,
}

pub struct Res {
    pub ty: u8,
    pub sub: u8,
    pub reg: u16,
    pub hash: u32,
    /// a sampler's, from the pool
    pub name: Option<String>,
    /// a constant buffer's, in bytes
    pub size: u32,
    pub vars: Vec<Var>,
}

pub struct Var {
    pub ty: u8,
    pub array: u16,
    pub offset: u32,
    pub hash: u32,
}

impl Params {
    /// resources and variables
    #[cfg(test)]
    pub fn records(&self) -> usize {
        self.res.len() + self.res.iter().map(|r| r.vars.len()).sum::<usize>()
    }
}

pub fn is_fxdb(d: &[u8]) -> bool {
    d.starts_with(b"SGD5") || d.starts_with(b"SGD4")
}

fn u16_at(b: &[u8], o: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(b.get(o..o + 2).context("effect database: read past the end")?.try_into().unwrap()))
}
fn u32_at(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(b.get(o..o + 4).context("effect database: read past the end")?.try_into().unwrap()))
}

/// The NUL-ended string at `o` of `b` ("" past the end).
fn cstr(b: &[u8], o: usize) -> String {
    let s = b.get(o..).unwrap_or_default();
    String::from_utf8_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]).into_owned()
}

struct Rd<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let b = self.d.get(self.p..self.p.saturating_add(n)).with_context(|| format!("effect database: offset 0x{:x}: the file ends inside a {n}-byte field", self.p))?;
        self.p += n;
        Ok(b)
    }
    fn u32(&mut self) -> Result<u32> {
        u32_at(self.take(4)?, 0)
    }
    fn block(&mut self) -> Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn list(&mut self) -> Result<Vec<u32>> {
        (0..self.u32()?).map(|_| self.u32()).collect()
    }
    /// u8 length (with the NUL), then the name
    fn name(&mut self) -> Result<String> {
        let n = self.take(1)?[0] as usize;
        Ok(cstr(self.take(n)?, 0))
    }
}

pub fn parse(d: &[u8]) -> Result<Fxdb> {
    ensure!(is_fxdb(d), "not an effect database (SGD5)");
    let mut r = Rd { d, p: 4 };
    if d.starts_with(b"SGD5") {
        r.take(8)?; // stamp
    }
    for _ in 0..r.u32()? {
        r.block()?; // shared descriptor groups
    }
    let shared = params(r.block()?).context("the shared parameter table")?;
    let mut packed = Vec::new();
    for stage in 0..6 {
        for _ in 0..r.u32()? {
            let name = r.name()?;
            r.take(1)?; // version
            let code = r.block()?;
            r.take(8 + 0x90)?; // hash, reflection
            r.block()?;
            packed.push((stage, name, code));
        }
    }
    let flat: Vec<(usize, Shader)> = packed
        .into_par_iter()
        .map(|(stage, name, code)| {
            let x = inflate(code).with_context(|| format!("shader {name}"))?;
            Ok((stage, Shader { size: x.len(), bindings: psv0(&x).with_context(|| format!("shader {name}"))?, name }))
        })
        .collect::<Result<_>>()?;
    let mut shaders: Vec<Vec<Shader>> = (0..6).map(|_| Vec::new()).collect();
    for (s, sh) in flat {
        shaders[s].push(sh);
    }
    let effects = (0..r.u32()?).map(|_| effect(&mut r, &shaders)).collect::<Result<_>>()?;
    Ok(Fxdb { shared, shaders, effects })
}

fn effect(r: &mut Rd, shaders: &[Vec<Shader>]) -> Result<Effect> {
    let name = r.name()?;
    let at = r.p;
    (|| -> Result<Effect> {
        r.u32()?; // memory size
        let lists: Vec<Vec<u32>> = (0..6).map(|_| r.list()).collect::<Result<_>>()?;
        r.take(0x48 + 8)?;
        for size in [16, 24, 0x44, 0x24] {
            let n = r.u32()? as usize;
            r.take(n * size)?; // state tables
        }
        let tech = r.list()?;
        let n = r.u32()? as usize;
        let passes = r.take(n * 24)?;
        r.list()?; // pass bindings
        let x = r.u32()?;
        if x != 0 && x != 0x8000_0000 {
            r.take(x as usize)?;
        }
        let params = params(r.block()?)?;
        r.block()?;
        for _ in 0..r.u32()? & 0xFF_FFFF {
            match r.u32()? {
                0x8000_0000 => r.take(4)?, // a shared group's key
                s => r.take(s as usize)?,
            };
        }
        let names = r.block()?;
        let techniques = tech.iter().map(|&v| Technique { name: cstr(names, (v & 0x7FFF) as usize), first: (v >> 15 & 0x1FF) as u16, count: (v >> 24) as u8 }).collect();
        let passes = passes
            .chunks(24)
            .map(|p| {
                let shaders = (0..6)
                    .filter(|&s| p[s] != 0)
                    .map(|s| {
                        let i = *lists[s].get(p[s] as usize - 1).with_context(|| format!("a pass's {} {} is past the stage list", STAGES[s], p[s]))?;
                        Ok((s, shaders[s].get(i as usize).with_context(|| format!("{} shader {i} is past the array", STAGES[s]))?.name.clone()))
                    })
                    .collect::<Result<_>>()?;
                Ok(Pass { name: cstr(names, u16_at(p, 14)? as usize), shaders })
            })
            .collect::<Result<_>>()?;
        Ok(Effect { name: name.clone(), techniques, passes, params })
    })()
    .with_context(|| format!("effect {name} at 0x{at:x}"))
}

fn params(b: &[u8]) -> Result<Params> {
    let (nres, nvar) = (u16_at(b, 0)? as usize, u16_at(b, 2)? as usize);
    let n = nres + nvar;
    ensure!(b.len() >= 8 + 24 * n, "parameter table: {n} records do not fit in {} bytes", b.len());
    let var = |i: usize| -> Result<Var> {
        let o = 8 + 24 * i;
        Ok(Var { ty: b[o], array: u16_at(b, o + 2)?, offset: u32_at(b, o + 4)?, hash: u32_at(b, o + 16)? })
    };
    let (mut res, mut claimed) = (Vec::with_capacity(nres), 0);
    for i in 0..nres {
        let o = 8 + 24 * i;
        let (ty, off) = (b[o], u32_at(b, o + 8)? as usize);
        let vars = if ty == 0x30 {
            let first = (o + u16_at(b, o + 6)? as usize - 8) / 24;
            let k = (u16_at(b, o + 4)? & 0x3FFF) as usize;
            ensure!(first < nres || first + k <= n, "parameter table: constant buffer {i}'s variables run past the table");
            if first >= nres { (first..first + k).map(var).collect::<Result<_>>()? } else { Vec::new() }
        } else {
            Vec::new()
        };
        claimed += vars.len();
        res.push(Res {
            ty,
            sub: b[o + 1],
            reg: u16_at(b, o + 2)?,
            hash: u32_at(b, o + 16)?,
            name: (ty == 0x23 && off != 0 && o + off < b.len()).then(|| cstr(b, o + off)),
            size: u32_at(b, o + 12)?,
            vars,
        });
    }
    ensure!(claimed == nvar, "parameter table: {claimed} of {nvar} variables belong to a constant buffer");
    Ok(Params { res })
}

/// The DXBC container of a shader's payload.
fn inflate(c: &[u8]) -> Result<Vec<u8>> {
    ensure!(u32_at(c, 0)? == 0xDDCE7 && u32_at(c, 4)? as usize == c.len(), "not a packed shader");
    let want = u32_at(c, 8)? as usize;
    let mut x = Vec::new();
    flate2::read::DeflateDecoder::new(&c[12..]).take(want as u64 + 1).read_to_end(&mut x)?;
    ensure!(x.len() == want && x.starts_with(b"DXBC"), "inflates to {} bytes, not a DXBC container of {want}", x.len());
    Ok(x)
}

/// The bindings of the container's PSV0 chunk, none without one.
fn psv0(x: &[u8]) -> Result<Vec<[u32; 6]>> {
    for i in 0..u32_at(x, 28)? as usize {
        let o = u32_at(x, 32 + 4 * i)? as usize;
        if x.get(o..o + 4) != Some(b"PSV0") {
            continue;
        }
        let p = x.get(o + 8..o + 8 + u32_at(x, o + 4)? as usize).context("PSV0 runs past the container")?;
        let info = u32_at(p, 0)? as usize; // runtime info
        let n = u32_at(p, 4 + info)?;
        if n == 0 {
            return Ok(Vec::new());
        }
        let size = u32_at(p, 8 + info)? as usize;
        return (0..n as usize)
            .map(|i| {
                let at = |k: usize| u32_at(p, 12 + info + size * i + 4 * k);
                Ok(if size >= 24 { [at(0)?, at(1)?, at(2)?, at(3)?, at(4)?, at(5)?] } else { [at(0)?, at(1)?, at(2)?, at(3)?, 0, 0] })
            })
            .collect();
    }
    Ok(Vec::new())
}

/// A resource record's kind, from its type (bit 7 a flag: "(hi)") and sub; joined to PSV0 bindings.
fn kind(ty: u8, sub: u8) -> String {
    let k = match (ty & 0x7F, sub) {
        (0x01, 4) => "TypedBuffer",
        (0x02, 0) => "Texture1D",
        (0x02, 1) => "Texture2D",
        (0x02, 2) => "Texture2DMS?",
        (0x02, 3) => "Texture3D",
        (0x05, 4) => "StructuredBuffer",
        (0x07, 4) => "ByteAddressBuffer",
        (0x14, 4) => "RWTypedBuffer",
        (0x16, 4) => "RWStructuredBuffer",
        (0x18, 4) => "RWByteAddressBuffer",
        (0x1C, 1) => "RWTexture2D",
        (0x1C, 3) => "RWTexture3D",
        (0x42, 1) => "Texture2DArray",
        (0x5C, 1) => "RWTexture2DArray",
        _ => return format!("0x{ty:02X}/{sub}"),
    };
    if ty & 0x80 != 0 { format!("{k}(hi)") } else { k.to_string() }
}

/// A variable's type; "?" marks the guesses.
fn var_type(t: u8) -> String {
    match t {
        9 => "float",
        10 => "float2",
        11 => "float3",
        12 => "float4",
        14 => "float4x4",
        1 => "uint?",
        5 => "int?",
        6 => "int2?",
        _ => return format!("?{t}"),
    }
    .to_string()
}

/// The reflection tables as JSON: hashes named by `dict` where it can, else 0x and the hash.
pub fn to_json(f: &Fxdb, dict: &Dict) -> Value {
    let name = |h: u32| (dict.0)(h).unwrap_or_else(|| format!("0x{h:08X}"));
    let params = |p: &Params| -> Vec<Value> {
        p.res
            .iter()
            .map(|r| match r.ty {
                0x23 => json!({ "sampler": r.name.clone().unwrap_or_else(|| name(r.hash)), "slot": r.reg }),
                0x30 => json!({ "cbuffer": name(r.hash), "register": r.reg, "size": r.size, "vars": r.vars.iter().map(|v| json!({
                    "name": name(v.hash), "type": var_type(v.ty), "offset": v.offset, "array": v.array })).collect::<Vec<_>>() }),
                _ => json!({ "name": name(r.hash), "kind": kind(r.ty, r.sub), "register": r.reg }),
            })
            .collect()
    };
    const PSV_TYPE: [&str; 10] = ["?0", "Sampler", "CBV", "SRV", "SRVRaw", "SRVStructured", "UAV", "UAVRaw", "UAVStructured", "UAVStructuredCounter"];
    const PSV_KIND: [&str; 15] =
        ["?0", "Texture1D", "Texture2D", "Texture2DMS", "Texture3D", "TextureCube", "Texture1DArray", "Texture2DArray", "Texture2DMSArray", "TextureCubeArray", "TypedBuffer", "RawBuffer", "StructuredBuffer", "CBuffer", "Sampler"];
    let label = |t: &[&str], v: u32| t.get(v as usize).map_or_else(|| v.to_string(), |s| s.to_string());
    json!({
        "shared_parameters": params(&f.shared),
        "effects": f.effects.iter().map(|e| json!({
            "name": e.name,
            "techniques": e.techniques.iter().map(|t| json!({ "name": t.name, "first_pass": t.first, "passes": t.count })).collect::<Vec<_>>(),
            "passes": e.passes.iter().map(|p| {
                let mut m = Map::new();
                m.insert("name".into(), p.name.clone().into());
                for (s, sh) in &p.shaders {
                    m.insert(STAGES[*s].into(), sh.clone().into());
                }
                Value::Object(m)
            }).collect::<Vec<_>>(),
            "parameters": params(&e.params),
        })).collect::<Vec<_>>(),
        "shaders": f.shaders.iter().enumerate().flat_map(|(s, l)| l.iter().map(move |sh| (s, sh))).map(|(s, sh)| json!({
            "name": sh.name, "stage": STAGES[s], "size": sh.size,
            "bindings": sh.bindings.iter().map(|b| json!({ "type": label(&PSV_TYPE, b[0]), "kind": label(&PSV_KIND, b[4]), "space": b[1], "lower": b[2], "upper": b[3] })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn le(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// A 24-byte parameter record; `w4` is the u32 at +4 (count and var offset, or a variable's offset).
    fn rec(ty: u8, sub: u8, idx: u16, w4: u32, off: u32, size: u32, hash: u32) -> Vec<u8> {
        [&[ty, sub][..], &idx.to_le_bytes(), &le(&[w4, off, size, hash, hash])].concat()
    }

    #[test]
    fn reads_a_made_up_database() {
        // a DXBC container with one PSV0 chunk: 4 bytes of runtime info, one 24-byte binding (CBV, space 1, b2, kind 13)
        let psv = [le(&[4, 0, 1, 24]), le(&[2, 1, 2, 2, 13, 0])].concat();
        let x = [&b"DXBC"[..], &[0; 24], &le(&[1, 36]), b"PSV0", &le(&[psv.len() as u32]), &psv].concat();
        let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&x).unwrap();
        let z = z.finish().unwrap();
        let code = [le(&[0xDDCE7, z.len() as u32 + 12, x.len() as u32]), z].concat();
        // parameters: a sampler, a constant buffer of two variables, a texture; then the name pool
        let recs = [
            rec(0x23, 4, 0, 0, 121, 0, 1),
            rec(0x30, 4, 2, 2 | 48 << 16, 0, 32, 2),
            rec(0x02, 1, 5, 0, 0, 0, 0xC8E8_C282),
            rec(12, 0, 0, 0, 0, 0, 3),
            rec(9, 0, 4, 16, 0, 0, 4),
        ]
        .concat();
        let pool = b"\0DiffuseSampler\0";
        let table = [&[3, 0, 2, 0, 0, 0][..], &((8 + recs.len() + pool.len()) as u16).to_le_bytes(), &recs, pool].concat();
        let names = b"Tech\0Pass\0";
        let mut pass = [0u8; 24];
        pass[0] = 1;
        pass[14] = 5;
        let fx = [
            &[3][..], b"Fx\0", &le(&[0x1000, 1, 0, 0, 0, 0, 0, 0]), &[0; 0x50], &le(&[0, 0, 0, 0, 1, 1 << 24, 1]), &pass,
            &le(&[0, 0, table.len() as u32]), &table, &le(&[0, 0, names.len() as u32]), names,
        ]
        .concat();
        let shared = [0, 0, 0, 0, 0, 0, 8, 0];
        let d = [
            &b"SGD5"[..], &[0; 8], &le(&[0, 8]), &shared, &le(&[1]), &[5], b"VS_A\0", &[60], &le(&[code.len() as u32]), &code, &[0; 8 + 0x90],
            &le(&[0, 0, 0, 0, 0, 0, 1]), &fx, &[1, 0, 0, 0, 0],
        ]
        .concat();

        let f = parse(&d).unwrap();
        assert_eq!((f.shaders[0][0].name.as_str(), f.shaders[0][0].size), ("VS_A", x.len()));
        assert_eq!(f.shaders[0][0].bindings, vec![[2, 1, 2, 2, 13, 0]]);
        let e = &f.effects[0];
        assert_eq!((e.name.as_str(), e.techniques[0].name.as_str(), e.techniques[0].count, e.passes[0].name.as_str()), ("Fx", "Tech", 1, "Pass"));
        assert_eq!(e.passes[0].shaders, vec![(0, "VS_A".to_string())]);
        assert_eq!(e.params.records(), 5);
        let known = |h: u32| (h == 0xC8E8_C282).then(|| "DiffuseTex".to_string());
        let j = to_json(&f, &Dict(&known));
        let p = &j["effects"][0]["parameters"];
        assert_eq!(p[0], json!({ "sampler": "DiffuseSampler", "slot": 0 }));
        assert_eq!(p[1]["vars"][1], json!({ "name": "0x00000004", "type": "float", "offset": 16, "array": 4 }));
        assert_eq!(p[2], json!({ "name": "DiffuseTex", "kind": "Texture2D", "register": 5 }));
        assert_eq!(j["effects"][0]["passes"][0], json!({ "name": "Pass", "VS": "VS_A" }));
        assert_eq!(j["shaders"][0]["bindings"][0], json!({ "type": "CBV", "kind": "CBuffer", "space": 1, "lower": 2, "upper": 2 }));
        // a cut file is refused, not read past
        assert!(parse(&d[..d.len() - 20]).is_err());
    }

    /// With VICERPF_GAME_DIR: both effect databases of the package read, with the counts of fxdb.py.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn both_fxdb_entries_read() {
        let Some((dir, mut ctx)) = crate::tests::game() else { return };
        for f in ["sga_xbsx_final", "sga_xbsx_final_init"] {
            for x in ["", ".fxdb"] {
                ctx.names.add(&format!("shaders/v2/fxdb/{f}{x}"));
            }
        }
        let mut seen = 0;
        for a in ctx.archives(&dir).unwrap() {
            for e in a.entries.iter().filter(|e| ctx.name(e).contains("sga_xbsx_final")) {
                let name = ctx.name(e);
                let f = parse(&a.read(&ctx.exe, e).unwrap()).unwrap_or_else(|err| panic!("{name}: {err:#}"));
                let got = (
                    f.effects.len(),
                    f.shaders.iter().map(Vec::len).sum::<usize>(),
                    f.effects.iter().map(|e| e.techniques.len()).sum::<usize>(),
                    f.effects.iter().map(|e| e.passes.len()).sum::<usize>(),
                    f.effects.iter().map(|e| e.params.records()).sum::<usize>(),
                );
                println!("{}/{name}: {got:?} (effects, shaders, techniques, passes, parameter records)", a.label);
                let want = if name.contains("_init") { (22, 1_699, 1_099, 1_262, 947) } else { (910, 24_804, 23_938, 27_536, 120_786) };
                assert_eq!(got, want, "{name}");
                // each technique's passes follow those of the one before it, from the first pass to the last
                for e in &f.effects {
                    let end = e.techniques.iter().fold(0, |at, t| {
                        assert_eq!(t.first as usize, at, "{name}: {} {}", e.name, t.name);
                        at + t.count as usize
                    });
                    assert_eq!(end, e.passes.len(), "{name}: {}", e.name);
                }
                seen += 1;
            }
        }
        assert_eq!(seen, 2);
    }
}
