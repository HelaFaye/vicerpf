//! `vicerpf mcp <game folder>`: a Model Context Protocol server on stdin/stdout, so AI agents can browse
//! the package: list, info, read, find, extract, convert, refs and hash. JSON-RPC 2.0, one message per line.
//! Writing is off unless `--out <folder>` is given: then `extract`, `convert`'s `out`, `pack` and `patch` name paths
//! below that folder (and `check` reads a mod there), and nothing else is written. `--out` may not be in the game folder.

use crate::Ctx;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// The tools offered; `writes`: whether there is a folder they may write below.
fn tools(writes: bool) -> Value {
    let path = json!({ "type": "string", "description": "archive or entry, relative to the game folder: common.rpf/data/version.txt" });
    let mut list = json!([
        { "name": "list", "description": "Entries of an archive (nested archives are entries too, ending in .rpf).",
          "inputSchema": { "type": "object", "required": ["path"], "properties": { "path": path,
            "recursive": { "type": "boolean", "description": "also inside nested archives" },
            "limit": { "type": "integer", "description": "at most this many (default 500)" } } } },
        { "name": "info", "description": "An archive's summary, or an entry's details (size, type, storage, hashes).",
          "inputSchema": { "type": "object", "required": ["path"], "properties": { "path": path } } },
        { "name": "read", "description": "An entry's decoded contents: text as is, binary as a hex dump of the start.",
          "inputSchema": { "type": "object", "required": ["path"], "properties": { "path": path,
            "max_bytes": { "type": "integer", "description": "at most this many bytes (default 65536)" } } } },
        { "name": "find", "description": "Entries anywhere in the package whose name matches a pattern with * and ?.",
          "inputSchema": { "type": "object", "required": ["pattern"], "properties": {
            "pattern": { "type": "string" }, "limit": { "type": "integer", "description": "default 500" } } } },
        { "name": "convert", "description": "An entry in a form other tools read: PSIN data and other PSO resources as XML, text tables as JSON and script programs as C-like text are returned; with out, every form (textures as PNG, sounds as Ogg Opus, WAV or XMA) is written under that folder. A file that is there with other contents stays as it is and is an error, unless overwrite.",
          "inputSchema": { "type": "object", "required": ["path"], "properties": { "path": path,
            "out": { "type": "string", "description": "a folder to write the converted files to, below the folder the server was given with --out" },
            "overwrite": { "type": "boolean", "description": "write over files that are there with other contents (default false)" },
            "max_bytes": { "type": "integer", "description": "at most this many bytes returned (default 65536)" } } } },
        { "name": "refs", "description": "Entries that mention a name (as text, joaat or name64), and for an entry path the entries it mentions. Needs `vicerpf refs <game> build` once.",
          "inputSchema": { "type": "object", "required": ["what"], "properties": {
            "what": { "type": "string", "description": "a name (picador), an entry path, or a name64 (0x...)" } } } },
        { "name": "hash", "description": "The game's hashes of a text: joaat (32-bit) and name64 (64-bit, entry names).",
          "inputSchema": { "type": "object", "required": ["text"], "properties": { "text": { "type": "string" } } } },
        { "name": "extract", "description": "Write an entry's decoded contents to a file. A file that is there with other contents stays as it is and is an error, unless overwrite.",
          "inputSchema": { "type": "object", "required": ["path", "out"], "properties": { "path": path,
            "out": { "type": "string", "description": "the file to write, below the folder the server was given with --out" },
            "overwrite": { "type": "boolean", "description": "write over a file that is there with other contents (default false)" } } } },
        { "name": "check", "description": "Check a mod folder (or a mod's zip) as `vicerpf mod check` does, writing nothing: its files, errors and warnings.",
          "inputSchema": { "type": "object", "required": ["mod"], "properties": {
            "mod": { "type": "string", "description": "the mod folder or zip, below the folder the server was given with --out" } } } },
        { "name": "pack", "description": "Pack a mod folder into rebuilt archives, as `vicerpf mod pack` does, written below dest.",
          "inputSchema": { "type": "object", "required": ["mod", "dest"], "properties": {
            "mod": { "type": "string", "description": "the mod folder, below the folder the server was given with --out" },
            "dest": { "type": "string", "description": "the folder to write the archives to, below the folder the server was given with --out" } } } },
        { "name": "patch", "description": "A copy of an archive with one entry replaced by a file, or added (add), written to dest. A new model or other resource needs an RSC8 file (as `vicerpf cat --loose` writes it) or a VRES file. An archive that is there at dest stays as it is and is an error, unless overwrite. The game folder is not changed.",
          "inputSchema": { "type": "object", "required": ["archive", "entry", "file", "dest"], "properties": {
            "archive": { "type": "string", "description": "the archive, relative to the game folder: common.rpf, or a nested one" },
            "entry": { "type": "string", "description": "the entry's name in that archive: data/version.txt" },
            "file": { "type": "string", "description": "the new contents, below the folder the server was given with --out" },
            "dest": { "type": "string", "description": "the archive file to write, below the folder the server was given with --out" },
            "add": { "type": "boolean", "description": "add the entry instead of replacing one (default false)" },
            "overwrite": { "type": "boolean", "description": "write over an archive that is there at dest (default false)" } } } },
    ]);
    let tools = list.as_array_mut().unwrap();
    if !writes {
        tools.retain(|t| !["extract", "check", "pack", "patch"].contains(&t["name"].as_str().unwrap_or("")));
        let convert = tools.iter_mut().find(|t| t["name"] == "convert").unwrap()["inputSchema"]["properties"].as_object_mut().unwrap();
        convert.remove("out");
        convert.remove("overwrite");
    }
    for t in tools {
        let writing = writes && ["extract", "convert", "pack", "patch"].contains(&t["name"].as_str().unwrap_or(""));
        t["annotations"] = json!({ "readOnlyHint": !writing, "destructiveHint": writing });
    }
    list
}

/// `rel`, a path an agent gave, below the game folder: no `..`, root or drive in it.
fn inside(rel: &str) -> Result<&str> {
    let rel = rel.trim_start_matches(['/', '\\']);
    if rel.split(['/', '\\']).any(|c| c == ".." || c.contains(':')) {
        bail!("{rel}: a path below the game folder is needed (no .., drive or :)");
    }
    Ok(rel)
}

/// Where the agent may write `rel`: below the `--out` folder, or nowhere.
fn writable(out: Option<&Path>, rel: &str) -> Result<PathBuf> {
    let base = out.context("this server was started without --out: it writes nothing (start `vicerpf mcp <game> --out <folder>`)")?;
    crate::gui::under(base, rel)
}

/// Where `p` is on the disk, whatever its case and the links on the way: the nearest folder (or file) that is there, and
/// `p` itself, with what is not there yet below it.
fn on_disk(p: &Path) -> Result<(PathBuf, PathBuf)> {
    use std::path::Component;
    let mut path = std::path::absolute(p)?;
    loop {
        let mut near = path.as_path();
        let real = loop {
            match (near.canonicalize(), near.parent()) {
                (Err(e), Some(up)) if e.kind() == std::io::ErrorKind::NotFound => near = up,
                (r, _) => break r.with_context(|| format!("reading {}", near.display()))?,
            }
        };
        let rest = path.strip_prefix(near)?;
        if !rest.components().any(|c| c == Component::ParentDir) {
            // joining nothing would add a slash
            let at = if rest.as_os_str().is_empty() { real.clone() } else { real.join(rest) };
            return Ok((real, at));
        }
        // a '..' after a folder that is not there yet: where the path leads once that folder is made
        path = rest.components().fold(real, |mut p, c| {
            if c == Component::ParentDir {
                p.pop();
            } else {
                p.push(c);
            }
            p
        });
    }
}

/// Where a tool writes `rel`, checked against the game folder `dir` too: `--out` may be a folder above it.
fn target(dir: &Path, out: Option<&Path>, rel: &str) -> Result<PathBuf> {
    let to = writable(out, rel)?;
    apart(dir, &to)?;
    Ok(to)
}

/// `at` is below a folder with a game in it, the executable beside common.rpf. This finds the game when `mcp` was
/// started on a folder inside it, and when `at` is a network name of the same disk.
fn in_a_game(at: &Path) -> bool {
    at.ancestors().any(|a| a.join("common.rpf").is_file() && vicerpf_core::exe::Exe::find(a).is_ok_and(|e| e.parent() == Some(a)))
}

/// `to` is neither in the game folder nor a folder that holds it, and not a game's executable: the keys may come from one
/// that is somewhere else (`--exe`).
fn apart(dir: &Path, to: &Path) -> Result<()> {
    let (there, at) = on_disk(to)?;
    let holds = there == at && crate::mods::under(dir, &at)?;
    ensure!(!holds && !crate::mods::under(&there, dir)? && !in_a_game(&at), "{} is in the game folder or holds it: write to another folder", to.display());
    let exe = vicerpf_core::platform::PLATFORMS.iter().any(|p| at.file_name().is_some_and(|n| n.eq_ignore_ascii_case(p.exe)));
    ensure!(!exe || !at.is_file(), "{} is the game's executable: write to another name", to.display());
    Ok(())
}

/// `--out` may not be the game folder or in it. The folders are compared, not how their paths are spelled; of one that is
/// not there yet, the nearest folder that is.
pub(crate) fn out_allowed(dir: &Path, out: &Path) -> Result<()> {
    let (there, at) = on_disk(out)?;
    ensure!(!crate::mods::under(&there, dir)? && !in_a_game(&at), "{} is in the game folder: give --out a folder outside it", out.display());
    Ok(())
}

fn hexdump(d: &[u8]) -> String {
    d.chunks(16)
        .enumerate()
        .map(|(i, c)| {
            let hex: Vec<String> = c.iter().map(|b| format!("{b:02x}")).collect();
            let txt: String = c.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
            format!("{:08x}  {:<47}  {txt}", i * 16, hex.join(" "))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The executable the keys came from: beside or above the game folder.
fn exe_path(dir: &Path) -> Result<std::path::PathBuf> {
    vicerpf_core::exe::Exe::find(dir)
}

fn call(ctx: &Ctx, dir: &Path, out_dir: Option<&Path>, name: &str, args: &Value) -> Result<String> {
    let arg = |k: &str| args.get(k).and_then(Value::as_str).with_context(|| format!("{k} is required"));
    let full = |p: &str| inside(p).map(|p| format!("{}/{p}", dir.display()));
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(500) as usize;
    let overwrite = args.get("overwrite").and_then(Value::as_bool).unwrap_or(false);
    match name {
        "list" => {
            let (a, e) = ctx.open(&full(arg("path")?)?)?;
            if e.is_some() {
                bail!("that is an entry: use info or read");
            }
            let mut out = Vec::new();
            let mut stack = vec![a];
            let recursive = args.get("recursive").and_then(Value::as_bool).unwrap_or(false);
            let mut more = 0;
            while let Some(a) = stack.pop() {
                for e in &a.entries {
                    if out.len() < limit { out.push(format!("{}/{}  ({} bytes)", a.label, ctx.name(e), e.size)) } else { more += 1 }
                    if recursive && a.is_archive(e) {
                        stack.push(a.nested(&ctx.exe, e, &ctx.name(e))?);
                    }
                }
            }
            if more > 0 {
                out.push(format!("... and {more} more"));
            }
            Ok(out.join("\n"))
        }
        "info" => {
            let (a, e) = ctx.open(&full(arg("path")?)?)?;
            Ok(match e {
                Some(e) => ctx.entry_json(&format!("{}/{}", a.label, ctx.name(&e)), &e).to_string(),
                None => json!({
                    "archive": a.label, "entries": a.entries.len(),
                    "named": a.entries.iter().filter(|e| ctx.names.get(e.name).is_some()).count(),
                    "encrypted": a.entries.iter().filter(|e| e.cipher.is_some()).count(),
                    "decoded_bytes": a.entries.iter().map(|e| e.size).sum::<u64>(),
                })
                .to_string(),
            })
        }
        "read" => {
            let (a, e) = ctx.open(&full(arg("path")?)?)?;
            let e = e.context("that is an archive: use list")?;
            let d = a.read(&ctx.exe, &e)?;
            let max = args.get("max_bytes").and_then(Value::as_u64).unwrap_or(65536) as usize;
            let part = &d[..d.len().min(max)];
            let text = std::str::from_utf8(part).ok().filter(|t| !t.contains('\0'));
            let more = if d.len() > max { format!("\n[{} of {} bytes]", max, d.len()) } else { String::new() };
            Ok(match text {
                Some(t) => format!("{t}{more}"),
                None => format!("{}{more}", hexdump(&part[..part.len().min(4096)])),
            })
        }
        "find" => {
            let pattern = arg("pattern")?;
            let mut out = Vec::new();
            if let Some(text) = crate::package::indexed(ctx, dir)? {
                for p in text.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split('\t').next()) {
                    let name = p.rsplit_once(".rpf/").map_or(p, |(_, n)| n);
                    if crate::glob(pattern, name) || crate::glob(pattern, p) {
                        out.push(p.to_string());
                    }
                }
            } else {
                ctx.walk(dir, &mut |a, _, name| {
                    let p = format!("{}/{name}", a.label);
                    if crate::glob(pattern, name) || crate::glob(pattern, &p) {
                        out.push(p);
                    }
                    Ok(())
                })?;
            }
            let n = out.len();
            out.truncate(limit);
            if n > limit {
                out.push(format!("... {n} in all"));
            }
            Ok(if out.is_empty() { "no entries match".into() } else { out.join("\n") })
        }
        "extract" => {
            let (a, e) = ctx.open(&full(arg("path")?)?)?;
            let e = e.context("that is an archive")?;
            let d = a.read(&ctx.exe, &e)?;
            let to = target(dir, out_dir, arg("out")?)?;
            crate::put_new(&to, &d, overwrite)?;
            Ok(format!("{} bytes written to {}", d.len(), to.display()))
        }
        "convert" => {
            let (a, e) = ctx.open(&full(arg("path")?)?)?;
            let e = e.context("that is an archive: convert one entry")?;
            let d = a.read(&ctx.exe, &e)?;
            let name = ctx.name(&e);
            let to = args.get("out").and_then(Value::as_str).map(|out| writable(out_dir, out).map(|p| p.join(crate::safe(&name)))).transpose()?;
            if let Some(to) = &to {
                apart(dir, to)?;
            }
            let names = crate::convert::dictionary(ctx, &exe_path(dir)?);
            let lookup = |h: u32| names.get(&h).cloned();
            let dict = crate::psin::Dict(&lookup);
            if let Some(to) = to {
                ctx.overwrite.store(overwrite, std::sync::atomic::Ordering::Relaxed);
                return crate::convert::entry_to(ctx, &d, &name, e.virt, &to, &dict);
            }
            let text = if d.starts_with(b"PSIN") {
                crate::convert::psin_xml(&d, &dict)?
            } else if crate::convert::pso_resource(&d) {
                crate::pso::to_xml(&d, e.virt, &dict)?.context("its data does not decode")?
            } else if crate::texttable::is_table(&d) {
                let list = crate::texttable::entries(&d)?.unwrap_or_default();
                let map: serde_json::Map<String, Value> = list.into_iter().map(|(k, v)| (lookup(k).unwrap_or_else(|| format!("0x{k:08X}")), v.into())).collect();
                serde_json::to_string_pretty(&map)?
            } else if crate::script::is_program(&d) {
                let progs = crate::convert::programs(ctx, &a)?;
                let consts = crate::convert::script_consts(ctx, &exe_path(dir)?);
                crate::decompile::Package::new(&progs, crate::script::named())?.with_consts(&consts).program(&name, None)?
            } else {
                bail!("{name}: give out (a folder) for this kind of entry");
            };
            let max = args.get("max_bytes").and_then(Value::as_u64).unwrap_or(65536) as usize;
            Ok(if text.len() > max { format!("{}\n[{} of {} bytes]", &text[..text.floor_char_boundary(max)], max, text.len()) } else { text })
        }
        "check" => {
            let src = writable(out_dir, arg("mod")?)?;
            let (n, r) = crate::modpack::check_report(ctx, dir, &src, None)?;
            Ok(json!({ "files": n, "errors": r.errors, "warnings": r.warnings }).to_string())
        }
        "pack" => {
            let (src, dest) = (writable(out_dir, arg("mod")?)?, target(dir, out_dir, arg("dest")?)?);
            let (warnings, written) = crate::modpack::pack_report(ctx, dir, &src, &dest, false)?;
            Ok(json!({ "written": written, "to": crate::shown(&dest), "warnings": warnings }).to_string())
        }
        "patch" => {
            let file = writable(out_dir, arg("file")?)?;
            let dest = target(dir, out_dir, arg("dest")?)?;
            let (virt, bytes) = crate::modpack::resource_file(std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?);
            let entry = arg("entry")?;
            let change = if args.get("add").and_then(Value::as_bool).unwrap_or(false) {
                let (chain, a, e) = ctx.chain(&full(arg("archive")?)?)?;
                ensure!(e.is_none(), "{}: an archive is needed", arg("archive")?);
                let (name, ty, hash32) = vicerpf_core::write::naming(&ctx.exe, entry);
                ensure!(!a.entries.iter().any(|e| e.name == name), "{entry} is already in {}: patch it without add", a.label);
                (chain, a, vicerpf_core::write::Change { virt, name, hash32, ty, bytes, raw: ty == Some(0) })
            } else {
                let (chain, a, e) = ctx.chain(&full(&format!("{}/{}", arg("archive")?.trim_end_matches(['/', '\\']), entry))?)?;
                let e = e.with_context(|| format!("{entry} is an archive: name an entry"))?;
                (chain, a, vicerpf_core::write::Change { virt, name: e.name, hash32: e.hash32, ty: e.ty, bytes, raw: e.ty == Some(0) })
            };
            let (chain, a, c) = change;
            let label = a.label.clone();
            crate::not_an_input(&dest, &[&file])?;
            crate::new_archive(&chain, &a, &dest, overwrite)?;
            ctx.write(chain, a, vec![c], &dest, overwrite)?;
            Ok(format!("{} written: {entry} {} in {label}, read back the same", dest.display(), if args.get("add").and_then(Value::as_bool).unwrap_or(false) { "added" } else { "replaced" }))
        }
        "refs" => {
            let mut out = Vec::new();
            crate::refs::query(ctx, dir, arg("what")?, false, &mut out)?;
            Ok(String::from_utf8_lossy(&out).into_owned())
        }
        "hash" => {
            let t = arg("text")?;
            Ok(json!({ "joaat": format!("0x{:08X}", vicerpf_core::hash::joaat(t)), "name64": format!("0x{:016X}", vicerpf_core::hash::name64(t)) }).to_string())
        }
        _ => bail!("no tool {name}"),
    }
}

pub fn serve(ctx: &Ctx, dir: &Path, out_dir: Option<&Path>) -> Result<()> {
    if let Some(o) = out_dir {
        out_allowed(dir, o)?;
    }
    // stdout carries the protocol from here on: what writes reports nothing on it
    crate::QUIET.store(true, std::sync::atomic::Ordering::Relaxed);
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                writeln!(out, "{}", json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } }))?;
                continue;
            }
        };
        let Some(id) = msg.get("id").cloned() else { continue }; // notifications need no answer
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "vicerpf", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "GTA VI RPF9 archives of one game folder. Paths are relative to it: common.rpf/data/version.txt.",
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools(out_dir.is_some()) })),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                Ok(match call(ctx, dir, out_dir, name, &args) {
                    Ok(text) => json!({ "content": [{ "type": "text", "text": text }] }),
                    Err(e) => json!({ "content": [{ "type": "text", "text": crate::no_temp(format!("{e:#}")) }], "isError": true }),
                })
            }
            _ => Err(json!({ "code": -32601, "message": format!("no method {method}") })),
        };
        let reply = match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
        };
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hexdump_shows_offsets_bytes_and_text() {
        assert_eq!(super::hexdump(b"9FPR\x00ab"), format!("00000000  {:<47}  9FPR.ab", "39 46 50 52 00 61 62"));
    }

    /// Without `--out` nothing is offered that writes; with it, what writes says so.
    #[test]
    fn writing_tools_exist_only_with_a_folder_to_write_below() {
        let names = |t: &Value| t.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let none = tools(false);
        assert!(!names(&none).contains(&"extract".to_string()));
        let convert = none.as_array().unwrap().iter().find(|t| t["name"] == "convert").unwrap();
        assert!(convert["inputSchema"]["properties"].get("out").is_none());
        assert!(convert["inputSchema"]["properties"].get("overwrite").is_none());
        assert!(none.as_array().unwrap().iter().all(|t| t["annotations"]["readOnlyHint"] == true && t["annotations"]["destructiveHint"] == false));
        for t in ["check", "pack", "patch"] {
            assert!(!names(&none).contains(&t.to_string()), "{t}");
        }
        let some = tools(true);
        for t in ["check", "pack", "patch"] {
            assert!(names(&some).contains(&t.to_string()), "{t}");
        }
        for t in some.as_array().unwrap() {
            let writes = ["extract", "convert", "pack", "patch"].contains(&t["name"].as_str().unwrap());
            assert_eq!((t["annotations"]["destructiveHint"].as_bool(), t["annotations"]["readOnlyHint"].as_bool()), (Some(writes), Some(!writes)), "{}", t["name"]);
        }
        assert!(names(&some).contains(&"extract".to_string()));
    }

    /// What an agent may write is below `--out` (the names the review sent), and nothing without it.
    #[test]
    fn an_agent_writes_below_its_folder_only() {
        let out = std::env::temp_dir().join(format!("vicerpf-mcp-out-{}", std::process::id()));
        assert!(writable(None, "x.bin").unwrap_err().to_string().contains("without --out"));
        for hostile in ["C:\\Users\\x\\from_mcp.bin", "/tmp/from_mcp.bin", "../from_mcp.bin", "a/../../b", "..\\b", "\\\\server\\share\\b", "x:y"] {
            assert!(writable(Some(&out), hostile).is_err(), "{hostile}");
        }
        assert_eq!(writable(Some(&out), "a/b.bin").unwrap(), out.join("a").join("b.bin"));
        let _ = std::fs::remove_dir_all(&out);
    }

    #[test]
    fn the_pack_tool_refuses_output_through_links() {
        crate::modpack::tests::refuses_output_through_links("mcp", |c, g, s, base, o| {
            let name = |p: &Path| p.strip_prefix(base).unwrap().to_str().unwrap().replace('\\', "/");
            call(c, g, Some(base), "pack", &json!({ "mod": name(s), "dest": name(o) })).map(|_| ())
        });
    }

    #[cfg(unix)]
    fn pack_tool(manifest: bool) {
        crate::modpack::tests::refuses_a_name_that_is_not_plain("mcp", manifest, |c, g, _, o| call(c, g, Some(o), "pack", &json!({ "mod": "mod", "dest": "packed" })).map(|_| ()));
    }

    #[cfg(unix)]
    #[test]
    fn the_pack_tool_takes_plain_names_only() {
        pack_tool(false);
    }

    #[cfg(unix)]
    #[test]
    fn the_pack_tool_takes_plain_names_only_with_a_manifest() {
        pack_tool(true);
    }

    /// `--out` in the game folder, or the game folder itself, is refused however its path is spelled; beside it is fine.
    #[test]
    fn out_may_not_be_in_the_game_folder() {
        let base = std::env::temp_dir().join(format!("vicerpf-mcp-allowed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (game, other) = (base.join("The game folder"), base.join("Other"));
        std::fs::create_dir_all(game.join("mods")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        crate::mods::tests::link(&game, &base.join("link"));
        let real = game.canonicalize().unwrap();
        let mut bad: Vec<PathBuf> = vec![
            game.clone(),
            game.join("mods"),
            game.join("./x"),
            game.join("not/there/yet"),
            other.join("../The game folder"),
            other.join("../The game folder/new"),
            base.join("not there/../The game folder/mods"),
            // (`\\?\` on Windows)
            real.join("mods"),
            real.join("new"),
            base.join("link"),
            base.join("link/mods"),
            base.join("link/new/x"),
        ];
        if cfg!(windows) {
            bad.extend(["the GAME folder", "THE GAME FOLDER/new", "The game folder./mods"].map(|n| base.join(n)));
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let line = format!("/d /c for %I in (\"{}\") do @echo %~sI", game.display());
            let said = std::process::Command::new("cmd").raw_arg(line).output().unwrap().stdout;
            let short = PathBuf::from(String::from_utf8_lossy(&said).trim());
            if short.is_dir() && short.file_name() != game.file_name() {
                bad.extend([short.join("mods"), short.join("new"), short]);
            } else {
                println!("skipped the short name: this volume has none");
            }
        }
        for b in &bad {
            assert!(out_allowed(&game, b).is_err_and(|e| e.to_string().contains("is in the game folder")), "{}", b.display());
            // and with the game folder given by its other names
            for g in [&real, &base.join("link")] {
                assert!(out_allowed(g, b).is_err(), "{} in {}", b.display(), g.display());
            }
        }
        for ok in [other.clone(), other.join("new/x"), base.join("The game folder-out"), game.join("../Other"), game.join("new/../../Other/x"), base.clone()] {
            assert!(out_allowed(&game, &ok).is_ok(), "{}", ok.display());
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// With `--out` a folder the game's is in, `patch` and `extract` still write nothing in the game folder.
    #[test]
    fn an_agent_writes_nothing_in_the_game_folder() {
        let ctx = crate::modpack::tests::ctx();
        let base = std::env::temp_dir().join(format!("vicerpf-mcp-above-{}", std::process::id()));
        crate::modpack::tests::linked_field(&ctx, &base);
        let was = std::fs::read(base.join("g/common.rpf")).unwrap();
        std::fs::write(base.join("new.txt"), "new").unwrap();
        for dest in ["g/common.rpf", "g/new.rpf"] {
            let e = call(&ctx, &base.join("g"), Some(&base), "patch", &json!({ "archive": "common.rpf", "entry": "b.txt", "file": "new.txt", "dest": dest })).unwrap_err();
            assert!(e.to_string().contains("is in the game folder"), "{e:#}");
            let e = call(&ctx, &base.join("g"), Some(&base), "extract", &json!({ "path": "common.rpf/b.txt", "out": dest })).unwrap_err();
            assert!(e.to_string().contains("is in the game folder"), "{e:#}");
        }
        assert!(std::fs::read(base.join("g/common.rpf")).unwrap() == was && !base.join("g/new.rpf").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// With `--out` above the game folder a tool writes beside the game and not in it, over it or over its executable, also
    /// when the server was started on a folder inside the game.
    #[test]
    fn an_agents_files_stay_beside_the_game() {
        let t = std::env::temp_dir().join(format!("vicerpf-mcp-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let real = t.join("Game");
        std::fs::create_dir_all(real.join("x64")).unwrap();
        // with --out above the game folder, a tool writes beside the game and not in it or over it
        for bad in ["Game", "Game/x.txt", "Game/x64/new/y.rpf", "."] {
            assert!(target(&real, Some(&t), bad).is_err(), "{bad}");
        }
        assert!(target(&t.join("Game/x64"), Some(&t), "Game").is_err());
        assert_eq!(target(&real, Some(&t), "Game2/x.txt").unwrap(), t.join("Game2").join("x.txt"));

        // started on a folder inside the game: the folder with the executable and common.rpf is the game's
        let exe = vicerpf_core::platform::PLATFORMS[0].exe;
        std::fs::write(real.join(exe), b"x").unwrap();
        let sub = real.join("x64");
        assert!(target(&sub, Some(&t), &format!("Game/{exe}")).unwrap_err().to_string().contains("executable"));
        std::fs::write(t.join(exe.to_uppercase()), b"x").unwrap();
        assert!(target(&sub, Some(&t), &exe.to_uppercase()).unwrap_err().to_string().contains("executable"));
        assert!(target(&sub, Some(&t), "Game/out/x.txt").is_ok(), "an executable alone, above the folder that has the archives");
        std::fs::write(real.join("common.rpf"), b"x").unwrap();
        for bad in ["Game/common.rpf", "Game/out/x.txt", "Game"] {
            assert!(target(&sub, Some(&t), bad).is_err(), "{bad}");
        }
        assert!(out_allowed(&sub, &real.join("out")).is_err() && out_allowed(&sub, &t).is_ok());
        std::fs::remove_dir_all(&t).unwrap();
    }

    /// `extract` and `convert` leave a file that is there with other contents as it is, `patch` any archive that is
    /// there; `overwrite` writes over it, for
    /// that call only.
    #[test]
    fn an_agent_leaves_other_files() {
        let mut ctx = crate::modpack::tests::ctx();
        ctx.names.add("lang");
        let base = std::env::temp_dir().join(format!("vicerpf-mcp-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for d in ["g", "o"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        std::fs::write(base.join("g/game_scarlett_master.exe"), "").unwrap();
        let cols = [(vicerpf_core::rpf::COL_LOC, 24), (vicerpf_core::rpf::COL_NAME, 8)];
        crate::modpack::tests::archive(&ctx, &base.join("g/x.rpf"), &cols, vec![("lang", None, crate::texttable::tests::table())]);
        let (g, o) = (base.join("g"), base.join("o"));
        for (tool, out, file) in [("extract", "t.bin", "t.bin"), ("convert", "c", "c/lang.json")] {
            let run = |over: bool| call(&ctx, &g, Some(&o), tool, &json!({ "path": "x.rpf/lang", "out": out, "overwrite": over }));
            run(false).unwrap();
            let was = std::fs::read(o.join(file)).unwrap();
            run(false).unwrap();
            std::fs::write(o.join(file), "my work").unwrap();
            let e = run(false).unwrap_err().to_string();
            assert!(e.contains("other contents"), "{tool}: {e}");
            assert_eq!(std::fs::read(o.join(file)).unwrap(), b"my work", "{tool}");
            run(true).unwrap();
            assert!(std::fs::read(o.join(file)).unwrap() == was, "{tool}");
            std::fs::write(o.join(file), "my work").unwrap();
            run(false).unwrap_err();
        }
        std::fs::write(o.join("new.txt"), "new").unwrap();
        let patch = |over: bool| call(&ctx, &g, Some(&o), "patch", &json!({ "archive": "x.rpf", "entry": "new.txt", "file": "new.txt", "dest": "p.rpf", "add": true, "overwrite": over }));
        std::fs::write(o.join("p.rpf"), "my archive").unwrap();
        let e = patch(false).unwrap_err().to_string();
        assert!(e.contains("p.rpf is there"), "{e}");
        assert_eq!(std::fs::read(o.join("p.rpf")).unwrap(), b"my archive");
        patch(true).unwrap();
        assert!(std::fs::read(o.join("p.rpf")).unwrap().starts_with(b"9FPR"));
        // the file being put in is no dest, whatever the flag
        let e = call(&ctx, &g, Some(&o), "patch", &json!({ "archive": "x.rpf", "entry": "new.txt", "file": "new.txt", "dest": "new.txt", "add": true, "overwrite": true })).unwrap_err().to_string();
        assert!(e.contains("is a file being read"), "{e}");
        assert_eq!(std::fs::read(o.join("new.txt")).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// F4's flow on the real package (VICERPF_GAME_DIR): a mod adding a line to common.rpf's version.txt is checked,
    /// packed and patched into a copy below --out, the copy reads back with the line, an entry is added, and a dest
    /// leading out of --out is refused.
    #[test]
    #[ignore = "reads common.rpf: VICERPF_GAME_DIR=... cargo test --release -- --ignored"]
    fn check_pack_and_patch_write_below_out() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        let out = std::env::temp_dir().join(format!("vicerpf-mcp-f4-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let (a, e) = ctx.open(&format!("{}/common.rpf/data/version.txt", dir.display())).unwrap();
        let mut text = a.read(&ctx.exe, &e.unwrap()).unwrap();
        text.extend_from_slice(b"\r\nF4 line\r\n");
        let file = out.join("mod/common.rpf/data/version.txt");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &text).unwrap();
        let o = Some(out.as_path());
        let checked: Value = serde_json::from_str(&call(&ctx, &dir, o, "check", &json!({ "mod": "mod" })).unwrap()).unwrap();
        assert_eq!((checked["files"].as_u64(), checked["errors"].as_array().map(Vec::len)), (Some(1), Some(0)), "{checked}");
        let packed: Value = serde_json::from_str(&call(&ctx, &dir, o, "pack", &json!({ "mod": "mod", "dest": "packed" })).unwrap()).unwrap();
        assert_eq!(packed["written"], json!(["common.rpf"]), "{packed}");
        assert!(out.join("packed/common.rpf").is_file());
        // the packed folder as the game folder: every tool that writes refuses a path in it
        let copy = out.join("packed");
        let (path, file) = ("common.rpf/data/version.txt", "mod/common.rpf/data/version.txt");
        for (tool, args) in [
            ("extract", json!({ "path": path, "out": "packed/common.rpf" })),
            ("convert", json!({ "path": path, "out": "packed" })),
            ("pack", json!({ "mod": "mod", "dest": "packed" })),
            ("patch", json!({ "archive": "common.rpf", "entry": "data/version.txt", "file": file, "dest": "packed/common.rpf" })),
        ] {
            let e = call(&ctx, &copy, o, tool, &args).unwrap_err().to_string();
            assert!(e.contains("is in the game folder or holds it"), "{tool}: {e}");
        }
        call(&ctx, &dir, o, "patch", &json!({ "archive": "common.rpf", "entry": "data/version.txt", "file": "mod/common.rpf/data/version.txt", "dest": "patched/common.rpf" })).unwrap();
        let (b, e) = ctx.open(&format!("{}/data/version.txt", out.join("patched/common.rpf").display())).unwrap();
        assert_eq!(b.read(&ctx.exe, &e.unwrap()).unwrap(), text);
        call(&ctx, &dir, o, "patch", &json!({ "archive": "common.rpf", "entry": "data/f4_added.txt", "file": "mod/common.rpf/data/version.txt", "dest": "added/common.rpf", "add": true })).unwrap();
        let (b, e) = ctx.open(&format!("{}/data/f4_added.txt", out.join("added/common.rpf").display())).unwrap();
        assert_eq!(b.read(&ctx.exe, &e.unwrap()).unwrap(), text);
        assert!(call(&ctx, &dir, o, "patch", &json!({ "archive": "common.rpf", "entry": "data/version.txt", "file": "mod/common.rpf/data/version.txt", "dest": "../escaped.rpf" })).is_err());
        assert!(call(&ctx, &dir, None, "pack", &json!({ "mod": "mod", "dest": "packed" })).unwrap_err().to_string().contains("without --out"));
        let _ = std::fs::remove_dir_all(&out);
    }

    /// With VICERPF_GAME_DIR: patch adds a model from an RSC8 file and replaces one from it, as `vicerpf add` and
    /// `replace` do: the entry holds the resource without the header, its virtual size from it.
    #[test]
    #[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored"]
    fn patch_takes_a_resource_file() {
        let Some((tmp, ctx)) = crate::tests::billboards("mcp-model") else { return };
        let (game, out) = (tmp.join("game"), tmp.join("out"));
        std::fs::create_dir_all(&out).unwrap();
        let a = vicerpf_core::rpf::Archive::open(&ctx.exe, &game.join("common.rpf")).unwrap();
        let m = a.entries.iter().find(|e| e.virt > 0 && !ctx.names_entry("prefab_am_billboard_l_10a.zdr", e)).unwrap();
        let body = a.read(&ctx.exe, m).unwrap();
        std::fs::write(out.join("m.zdr"), vicerpf_core::write::loose_resource(&a.resource_location(&ctx.exe, m).unwrap(), &body, Some(m.virt)).unwrap()).unwrap();
        for (entry, add) in [("vh_test_billboard.zdr", true), ("prefab_am_billboard_l_10a.zdr", false)] {
            let dest = format!("{add}.rpf");
            call(&ctx, &game, Some(&out), "patch", &json!({ "archive": "common.rpf", "entry": entry, "file": "m.zdr", "dest": dest, "add": add })).unwrap();
            let n = vicerpf_core::rpf::Archive::open(&ctx.exe, &out.join(&dest)).unwrap();
            let e = n.entries.iter().find(|e| ctx.names_entry(entry, e)).unwrap();
            assert_eq!((n.entries.len(), e.virt), (a.entries.len() + add as usize, m.virt), "{entry}");
            assert!(n.read(&ctx.exe, e).unwrap() == body, "{entry}");
        }
        let _ = std::fs::remove_dir_all(tmp);
    }

    /// A path to read stays below the game folder.
    #[test]
    fn a_path_to_read_stays_below_the_game_folder() {
        assert_eq!(inside("/common.rpf/data/version.txt").unwrap(), "common.rpf/data/version.txt");
        for hostile in ["../../x", "common.rpf/../../x", "..\\x", "C:/Windows/win.ini", "common.rpf/x:stream"] {
            assert!(inside(hostile).is_err(), "{hostile}");
        }
    }
}
