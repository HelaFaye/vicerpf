//! A whole language as one PO file, for translators (Poedit, Weblate and the like): `lang export` writes
//! every text table of `data.rpf/data/lang/<language>_final.rpf`, `lang import` makes a mod folder of
//! the texts a PO file changes, which `mod pack` and `mod install` take as they take any table's JSON.

use crate::{texttable, Ctx};
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

/// The language archive of `game` (`american`, or `american_final.rpf`), as an archive path.
fn archive(game: &Path, language: &str) -> String {
    let name = language.strip_suffix(".rpf").unwrap_or(language);
    let name = if name.ends_with("_final") { name.to_string() } else { format!("{name}_final") };
    format!("{}/data.rpf/data/lang/{name}.rpf", game.display())
}

/// Every text table of a language: table name -> (label hash, text), in name order.
pub fn tables(ctx: &Ctx, game: &Path, language: &str) -> Result<BTreeMap<String, Vec<(u32, String)>>> {
    let (a, _) = ctx.open(&archive(game, language))?;
    let mut out = BTreeMap::new();
    for e in &a.entries {
        let d = a.read(&ctx.exe, e)?;
        if !texttable::is_table(&d) {
            continue;
        }
        if let Some(texts) = texttable::entries(&d).with_context(|| ctx.name(e))? {
            out.insert(ctx.name(e), texts);
        }
    }
    ensure!(!out.is_empty(), "{} holds no text tables", archive(game, language));
    Ok(out)
}

/// A PO string: quoted, with `\`, `"`, newlines, tabs and carriage returns escaped.
fn quote(s: &str) -> String {
    let mut q = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => q.push_str("\\\\"),
            '"' => q.push_str("\\\""),
            '\n' => q.push_str("\\n"),
            '\t' => q.push_str("\\t"),
            '\r' => q.push_str("\\r"),
            c => q.push(c),
        }
    }
    q.push('"');
    q
}

/// The PO text of `tables` (target) with the texts of `source` as msgid where it has the label.
pub fn po(language: &str, tables: &BTreeMap<String, Vec<(u32, String)>>, source: Option<&BTreeMap<String, Vec<(u32, String)>>>) -> String {
    let mut s = String::new();
    s += "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n";
    let _ = writeln!(s, "\"X-Vicerpf-Language: {language}\\n\"\n");
    for (table, texts) in tables {
        let src: BTreeMap<u32, &str> = source.and_then(|s| s.get(table)).map(|t| t.iter().map(|(k, v)| (*k, v.as_str())).collect()).unwrap_or_default();
        for (key, text) in texts {
            let _ = writeln!(s, "msgctxt {}", quote(&format!("{table}/0x{key:08X}")));
            let _ = writeln!(s, "msgid {}", quote(src.get(key).copied().unwrap_or(text)));
            let _ = writeln!(s, "msgstr {}\n", quote(text));
        }
    }
    s
}

/// One PO string's text: the quoted parts that follow a keyword, joined.
fn unquote(parts: &[&str]) -> Result<String> {
    let mut out = String::new();
    for p in parts {
        let p = p.trim();
        let inner = p.strip_prefix('"').and_then(|p| p.strip_suffix('"')).with_context(|| format!("{p}: not a quoted string"))?;
        let mut cs = inner.chars();
        while let Some(c) = cs.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            out.push(match cs.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some('"') => '"',
                Some('\\') => '\\',
                o => bail!("{p}: an unknown escape \\{}", o.map(String::from).unwrap_or_default()),
            });
        }
    }
    Ok(out)
}

/// The language a PO file names, and its entries: table -> (label hash, msgstr). Entries with an empty
/// msgstr (not translated yet) are left out.
pub fn parse(po: &str) -> Result<(String, BTreeMap<String, Vec<(u32, String)>>)> {
    let mut language = None;
    let mut out: BTreeMap<String, Vec<(u32, String)>> = BTreeMap::new();
    // each entry: keyword -> its string lines
    let mut cur: Vec<(String, Vec<&str>)> = Vec::new();
    let mut flush = |cur: &mut Vec<(String, Vec<&str>)>| -> Result<()> {
        let get = |k: &str| cur.iter().find(|x| x.0 == k).map(|x| unquote(&x.1)).transpose();
        let (ctxt, id, text) = (get("msgctxt")?, get("msgid")?, get("msgstr")?);
        cur.clear();
        match (ctxt, id, text) {
            (None, Some(id), Some(header)) if id.is_empty() => {
                language = header.lines().find_map(|l| l.strip_prefix("X-Vicerpf-Language: ").map(str::to_string));
            }
            (Some(c), _, Some(t)) => {
                let (table, key) = c.rsplit_once("/0x").with_context(|| format!("msgctxt {c:?}: not <table>/0x<label hash>"))?;
                let key = u32::from_str_radix(key, 16).with_context(|| format!("msgctxt {c:?}: not <table>/0x<label hash>"))?;
                if !t.is_empty() {
                    out.entry(table.to_string()).or_default().push((key, t));
                }
            }
            _ => {}
        }
        Ok(())
    };
    for (n, line) in po.lines().enumerate() {
        let l = line.trim_end_matches('\r');
        if l.trim().is_empty() {
            flush(&mut cur)?;
        } else if l.starts_with('#') {
        } else if l.starts_with('"') {
            cur.last_mut().with_context(|| format!("line {}: a string with no keyword before it", n + 1))?.1.push(l);
        } else {
            let (k, v) = l.split_once(' ').with_context(|| format!("line {}: {l:?}", n + 1))?;
            if k == "msgid" && cur.iter().any(|x| x.0 == "msgid") {
                flush(&mut cur)?;
            }
            cur.push((k.to_string(), vec![v]));
        }
    }
    flush(&mut cur)?;
    Ok((language.context("the PO file has no X-Vicerpf-Language header: give one made by `vicerpf lang export`")?, out))
}

/// `lang export`.
pub fn export(ctx: &Ctx, game: &Path, language: &str, source: Option<&str>, out: &Path, overwrite: bool) -> Result<()> {
    crate::free_name(out, overwrite)?;
    let target = tables(ctx, game, language)?;
    let src = source.map(|s| tables(ctx, game, s)).transpose()?;
    let text = po(language, &target, src.as_ref());
    crate::write_whole(out, |f| Ok(std::io::Write::write_all(f, text.as_bytes())?), |_| crate::free_name(out, overwrite))?;
    println!("{}: {} tables, {} texts", out.display(), target.len(), target.values().map(Vec::len).sum::<usize>());
    Ok(())
}

/// Writes each table's file. One that is there with other contents is an error, unless `overwrite`, and then none is written:
/// half of an import next to the files of an older one would be neither of the two.
fn write_tables(files: &[(std::path::PathBuf, String)], overwrite: bool) -> Result<()> {
    let other = |p: &Path, text: &str| p.is_file() && !std::fs::read(p).is_ok_and(|b| b == text.as_bytes());
    let there: Vec<String> = files.iter().filter(|(p, text)| !overwrite && other(p, text)).map(|(p, _)| p.display().to_string()).collect();
    ensure!(there.is_empty(), "nothing is written, because these files are there with other contents (--overwrite writes over them):\n{}", there.join("\n"));
    files.iter().try_for_each(|(p, text)| crate::put_new(p, text.as_bytes(), overwrite))
}

/// `lang import`: the texts of `po` that differ from the game's, as a mod folder `out`
/// (`data.rpf/data/lang/<language>_final.rpf/<table>.json`, then `mod init`).
pub fn import(ctx: &Ctx, game: &Path, po_path: &Path, out: &Path, overwrite: bool) -> Result<()> {
    let (language, given) = parse(&std::fs::read_to_string(po_path).with_context(|| format!("reading {}", po_path.display()))?)?;
    let game_tables = tables(ctx, game, &language)?;
    let dir = out.join(archive(Path::new(""), &language).trim_start_matches('/'));
    let (mut files, mut texts_n) = (Vec::new(), 0);
    for (table, texts) in &given {
        let have: BTreeMap<u32, &str> = game_tables.get(table).with_context(|| format!("{table}: {language} has no such table"))?.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let changed: BTreeMap<String, &str> = texts.iter().filter(|(k, t)| have.get(k) != Some(&t.as_str())).map(|(k, t)| (format!("0x{k:08X}"), t.as_str())).collect();
        if changed.is_empty() {
            continue;
        }
        files.push((dir.join(format!("{table}.json")), serde_json::to_string_pretty(&changed)?));
        texts_n += changed.len();
    }
    write_tables(&files, overwrite)?;
    let tables_n = files.len();
    println!("{}: {texts_n} changed texts in {tables_n} tables", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every kind of text comes back from the PO file as it went in; an empty msgstr is left out.
    #[test]
    fn a_po_file_gives_back_every_text() {
        let mut t = BTreeMap::new();
        let texts = vec![(1, "plain".to_string()), (2, "quote \" back \\ slash".to_string()), (3, "line\nnext\ttab\rcr".to_string()), (0xFFFF_FFFF, "中文 ünï ~INPUT_A~".to_string()), (5, String::new())];
        t.insert("global.zldbmt".to_string(), texts.clone());
        let mut src = BTreeMap::new();
        src.insert("global.zldbmt".to_string(), vec![(1, "source".to_string())]);
        let text = po("german", &t, Some(&src));
        assert!(text.contains("msgctxt \"global.zldbmt/0x00000001\"\nmsgid \"source\"\nmsgstr \"plain\""));
        let (lang, back) = parse(&text).unwrap();
        assert_eq!(lang, "german");
        assert_eq!(back["global.zldbmt"], texts[..4]);
        assert!(parse("msgid \"\"\nmsgstr \"\"\n").is_err(), "no language header");
        assert!(parse("msgctxt \"x/0xZZ\"\nmsgid \"a\"\nmsgstr \"b\"\n").is_err());
    }

    /// An import leaves every file as it was when one of them is there with other contents; `overwrite` writes them all.
    #[test]
    fn an_import_keeps_a_table_that_was_edited() {
        let dir = std::env::temp_dir().join(format!("vicerpf-lang-over-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = |text: &str| [("new", "n"), ("same", "s"), ("mine", text)].map(|(n, t)| (dir.join(format!("{n}.json")), t.to_string()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("same.json"), "s").unwrap();
        std::fs::write(dir.join("mine.json"), "edited").unwrap();
        let e = write_tables(&files("m"), false).unwrap_err().to_string();
        assert!(e.contains("mine.json") && !e.contains("same.json") && !e.contains("new.json"), "{e}");
        assert!(!dir.join("new.json").exists());
        assert_eq!(std::fs::read(dir.join("mine.json")).unwrap(), b"edited");
        write_tables(&files("m"), true).unwrap();
        for (p, text) in files("m") {
            assert_eq!(std::fs::read_to_string(p).unwrap(), text);
        }
        // the same import again is no error
        write_tables(&files("m"), false).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// With VICERPF_GAME_DIR: every language of the package, out to PO and back. Every text comes back
    /// as it was, and each table rebuilt from the PO file's texts is the game's own bytes.
    #[test]
    #[ignore = "reads every language: VICERPF_GAME_DIR=... cargo test --release -- --ignored --nocapture"]
    fn every_language_comes_back_byte_for_byte() {
        let Some((dir, ctx)) = crate::tests::game() else { return };
        for lang in ["american", "brazilian", "chinesesimp", "chinesetrad", "french", "german", "italian", "japanese", "korean", "mexican", "polish", "russian", "spanish"] {
            let t = tables(&ctx, &dir, lang).unwrap();
            let (l, back) = parse(&po(lang, &t, None)).unwrap();
            assert_eq!(l, lang);
            for (name, texts) in &t {
                let want: Vec<(u32, String)> = texts.iter().filter(|x| !x.1.is_empty()).cloned().collect();
                assert_eq!(back.get(name).cloned().unwrap_or_default(), want, "{lang} {name}");
            }
            let (a, _) = ctx.open(&archive(&dir, lang)).unwrap();
            let mut n = 0;
            for e in &a.entries {
                let d = a.read(&ctx.exe, e).unwrap();
                if let Some(texts) = back.get(&ctx.name(e)) {
                    assert!(texttable::apply(&d, texts).unwrap() == d, "{lang} {}", ctx.name(e));
                    n += 1;
                }
            }
            println!("{lang}: {} tables, {} texts, {n} rebuilt byte for byte", t.len(), t.values().map(Vec::len).sum::<usize>());
        }
    }
}
