//! `vicerpf search`: a full-text index (tantivy) of the entries' decoded text, and the entries whose
//! text or path holds words or a phrase, each with the line that matched.
//!
//! `search <game> build` reads every entry once (up to a size limit, as `refs build` does; the types
//! that hold no text, models, collision and vertex buffers, are not read) and indexes each entry's path
//! and its text:
//!
//! - PSIN and RBF0 files: the XML `convert` writes;
//! - text tables: label and text, one a line (the lines of `convert`'s JSON);
//! - other PSO resources, with `--resources`: the XML `convert` writes;
//! - texture dictionaries: the names of their textures, each with its name64 in hex (the hash a
//!   model names a texture by), one a line;
//! - entries that are text already: UTF-8 without control bytes other than tab and line ends.
//!
//! The index is a folder beside the refs index (`index/<key>.text` in the name list's folder).
//! Queries go through tantivy's query parser: all words must be there, "quoted words" are a phrase;
//! a word matches whole words of the text, which are split at every character that is not a letter or
//! a digit and compared without case. Han, kana and hangul are written without spaces, so each of
//! those characters is a word of its own, and a run of them in a query is a phrase. A `0x` before hex
//! digits is left out, so a hash is found written either way.
//!
//! The index records the version of what it holds and the archives it was built from: an index of
//! another version is refused, and a search warns when an archive changed since.

use crate::psin::Dict;
use crate::{convert, refs, texttable, texture, Ctx};
use anyhow::{Context, Result};
use rayon::prelude::*;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use vicerpf_core::hash;
use vicerpf_core::platform::Platform;
use tantivy::collector::DocSetCollector;
use tantivy::query::QueryParser;
use tantivy::indexer::NoMergePolicy;
use tantivy::schema::{IndexRecordOption, Schema, TextFieldIndexing, TextOptions, Value};
use tantivy::tokenizer::{Token, TokenStream, Tokenizer};
use tantivy::directory::error::{DeleteError, OpenReadError, OpenWriteError};
use tantivy::directory::{Directory, DirectoryLock, FileHandle, Lock, MmapDirectory, WatchCallback, WatchHandle, WritePtr};
use tantivy::{Index, IndexSettings, IndexWriter, ReloadPolicy, TantivyDocument};

/// What the index holds and how its words are split. A change to either, a decoder's output included,
/// bumps it, and an index of another version is then refused.
const VERSION: u32 = 4;
/// The file in the index folder that records the version and the archives it was built from.
const STAMP: &str = "vicerpf.stamp";

fn index_path(names: Option<&Path>, dir: &Path) -> Result<PathBuf> {
    Ok(refs::index_path(names, dir)?.with_extension("text"))
}

/// What an index of `dir` built now records: the version, then `package::stamps`.
fn stamp(names: Option<&Path>, dir: &Path) -> Result<String> {
    Ok(format!("#vicerpf search {VERSION}\n{}", crate::package::stamps(names, dir)?.join("\n")))
}

/// The index of `dir`, and whether the archives are still those it was built from; an error when
/// there is none, or it is of another version.
fn open(names: Option<&Path>, dir: &Path) -> Result<(PathBuf, bool)> {
    let path = index_path(names, dir)?;
    anyhow::ensure!(path.is_dir(), "no full-text index for {}: run `vicerpf search {} build`", dir.display(), dir.display());
    let then = std::fs::read_to_string(path.join(STAMP)).unwrap_or_default();
    let now = stamp(names, dir)?;
    anyhow::ensure!(then.lines().next() == now.lines().next(), "the full-text index {} is of another version of vicerpf (or was not finished): run `vicerpf search {} build`", path.display(), dir.display());
    Ok((path, then == now))
}

/// Whether `c` belongs to a script written without spaces between words (Han, kana, hangul, Yi).
fn cjk(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11FF}' | '\u{2E80}'..='\u{A4CF}' | '\u{AC00}'..='\u{D7AF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF66}'..='\u{FFDC}' | '\u{20000}'..='\u{3FFFF}')
}

/// The byte ranges of the words of `text` (see the module comment).
fn spans(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut chars = text.char_indices().peekable();
    std::iter::from_fn(move || {
        let (from, c) = chars.find(|&(_, c)| c.is_alphanumeric())?;
        let mut to = from + c.len_utf8();
        while let Some(&(i, d)) = chars.peek().filter(|&&(_, d)| !cjk(c) && d.is_alphanumeric() && !cjk(d)) {
            to = i + d.len_utf8();
            chars.next();
        }
        Some((from, to))
    })
}

/// A word without a `0x` before hex digits.
fn unprefixed(w: &str) -> &str {
    match w.get(..2).filter(|p| p.eq_ignore_ascii_case("0x")) {
        Some(_) if w.len() > 2 && w.bytes().skip(2).all(|b| b.is_ascii_hexdigit()) => &w[2..],
        _ => w,
    }
}

/// A word as the index has it: without a `0x` before hex digits, in lower case.
fn norm(w: &str) -> String {
    unprefixed(w).to_lowercase()
}

/// Whether the word `w` of a text is the word `q` of `norm`, without allocating for ASCII.
fn same(w: &str, q: &str) -> bool {
    let w = unprefixed(w);
    if w.is_ascii() { w.eq_ignore_ascii_case(q) } else { w.to_lowercase() == q }
}

/// `spans` and `norm` as a tantivy tokenizer (registered as "words"): no length limit, unlike
/// tantivy's default, which leaves out words of 40 bytes or more from the index and from queries alike.
#[derive(Clone)]
struct Words;
struct WordStream(std::vec::IntoIter<Token>, Token);

impl Tokenizer for Words {
    type TokenStream<'a> = WordStream;
    fn token_stream<'a>(&'a mut self, text: &'a str) -> WordStream {
        let tokens: Vec<Token> = spans(text).enumerate().map(|(position, (offset_from, offset_to))| Token { offset_from, offset_to, position, text: norm(&text[offset_from..offset_to]), position_length: 1 }).collect();
        WordStream(tokens.into_iter(), Token::default())
    }
}

impl TokenStream for WordStream {
    fn advance(&mut self) -> bool {
        self.0.next().map(|t| self.1 = t).is_some()
    }
    fn token(&self) -> &Token {
        &self.1
    }
    fn token_mut(&mut self) -> &mut Token {
        &mut self.1
    }
}

/// The output of the plugin that takes entry `name` holding `data`, when there is one and it is text (UTF-8 without
/// control characters but tab and line ends): what search and refs read of it.
pub(crate) fn plugin_text(ctx: &crate::Ctx, name: &str, data: &[u8]) -> Option<String> {
    use vicerpf_core::plugin::Converter;
    let out = ctx.plugins.iter().find(|p| p.handles(name, data))?.convert(name, data).ok()?;
    let s = String::from_utf8(out).ok()?;
    (!s.is_empty() && !s.bytes().any(|b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r'))).then_some(s)
}

/// The text of an entry, when it has one (see the module comment); a PSO resource's only with `resources`.
fn text_of(pf: &'static Platform, data: &[u8], name: &str, virt: u64, dict: &Dict, resources: bool) -> Option<String> {
    if data.starts_with(b"PSIN") {
        return convert::psin_xml(data, dict).ok();
    }
    if data.starts_with(crate::rbf::MAGIC) {
        return crate::rbf::to_xml(data).ok();
    }
    if texttable::is_table(data) {
        let Ok(Some(list)) = texttable::entries(data) else {
            return if resources { crate::pso::to_xml(data, virt, dict).ok().flatten() } else { None };
        };
        let lines: Vec<String> = list.into_iter().map(|(k, v)| format!("{}: {}", (dict.0)(k).unwrap_or_else(|| format!("0x{k:08X}")), serde_json::Value::from(v))).collect();
        return Some(lines.join("\n"));
    }
    if name.ends_with(&pf.ext("td")) && virt > 0 {
        let names: Vec<String> = texture::dictionary(pf, data, virt as usize).ok()?.into_iter().map(|t| format!("{} {:016x}", t.name, hash::name64(&t.name))).collect();
        return (!names.is_empty()).then(|| names.join("\n"));
    }
    let s = std::str::from_utf8(data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data)).ok()?;
    (!s.is_empty() && !s.bytes().any(|b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r'))).then(|| s.to_string())
}

/// tantivy's folder on disk with its `atomic_write` tried again when it is refused. tantivy writes
/// `.managed.json` by renaming a new file over it each time it opens a file of the index, and Windows
/// refuses the rename ("Access is denied", named after the new file) while a scanner has the last one open:
/// about 1 in 100 renames on a machine here (a loop of renames without vicerpf shows it), hundreds a build.
#[derive(Clone, Debug)]
struct Patient(MmapDirectory);

impl Directory for Patient {
    fn get_file_handle(&self, path: &Path) -> Result<std::sync::Arc<dyn FileHandle>, OpenReadError> {
        self.0.get_file_handle(path)
    }
    fn delete(&self, path: &Path) -> Result<(), DeleteError> {
        self.0.delete(path)
    }
    fn exists(&self, path: &Path) -> Result<bool, OpenReadError> {
        self.0.exists(path)
    }
    fn open_write(&self, path: &Path) -> Result<WritePtr, OpenWriteError> {
        self.0.open_write(path)
    }
    fn atomic_read(&self, path: &Path) -> Result<Vec<u8>, OpenReadError> {
        self.0.atomic_read(path)
    }
    fn atomic_write(&self, path: &Path, data: &[u8]) -> std::io::Result<()> {
        crate::mods::patiently(|| self.0.atomic_write(path, data))
    }
    fn sync_directory(&self) -> std::io::Result<()> {
        self.0.sync_directory()
    }
    fn acquire_lock(&self, lock: &Lock) -> Result<DirectoryLock, tantivy::directory::error::LockError> {
        self.0.acquire_lock(lock)
    }
    fn watch(&self, callback: WatchCallback) -> tantivy::Result<WatchHandle> {
        self.0.watch(callback)
    }
}

fn schema() -> Schema {
    let mut b = Schema::builder();
    let text = TextOptions::default().set_stored().set_indexing_options(TextFieldIndexing::default().set_tokenizer("words").set_index_option(IndexRecordOption::WithFreqsAndPositions));
    b.add_text_field("path", text.clone());
    b.add_text_field("text", text);
    b.build()
}

/// Indexes `docs` (path, text) into a new index at `path`, which records `stamp` when it is done.
fn write_index(path: &Path, stamp: &str, docs: impl ParallelIterator<Item = (String, Option<String>)>) -> Result<()> {
    let schema = schema();
    let (pf, tf) = (schema.get_field("path")?, schema.get_field("text")?);
    std::fs::create_dir_all(path)?;
    let index = Index::create(Patient(MmapDirectory::open(path)?), schema, IndexSettings::default())?;
    index.tokenizers().register("words", Words);
    let mut w: IndexWriter = index.writer(512 << 20)?;
    w.set_merge_policy(Box::new(NoMergePolicy));
    let added = docs.try_for_each(|(p, t)| -> Result<()> {
        let mut d = TantivyDocument::default();
        d.add_text(pf, &p);
        if let Some(t) = t {
            d.add_text(tf, &t);
        }
        w.add_document(d)?;
        Ok(())
    });
    // a worker that died says only "killed" to the adder; its own error comes out of the commit
    if let Err(killed) = added {
        return Err(w.commit().err().map_or(killed, |cause| anyhow::Error::new(cause).context("the index writer's worker failed")));
    }
    w.commit()?;
    // one segment: opening the 13 the package's index is written as took 0.6 s from a cold cache
    w.merge(&index.searchable_segment_ids()?).wait()?;
    w.wait_merging_threads()?;
    std::fs::write(path.join(STAMP), stamp)?;
    Ok(())
}

pub fn build(ctx: &Ctx, exe: &Path, dir: &Path, max_mb: u64, resources: bool) -> Result<()> {
    let t0 = std::time::Instant::now();
    let stamp = stamp(ctx.names.path.as_deref(), dir)?;
    let archives = ctx.archives(dir)?;
    let jobs: Vec<_> = archives.iter().flat_map(|a| a.entries.iter().filter(|e| !a.is_archive(e)).map(move |e| (a, e))).collect();
    let names = convert::joaat_names(exe)?;
    let lookup = |h: u32| names.get(&h).cloned();
    eprintln!("{} entries; reading ...", jobs.len());
    // what each entry was indexed as: name only, PSIN, text table, texture dictionary, text, RBF0, other
    // PSO resource, or a PSO resource by name only (without `resources`)
    let kinds: [AtomicUsize; 8] = Default::default();
    let docs = || jobs.par_iter().map(|(a, e)| {
        let name = ctx.name(e);
        // zdr, zft, zdd, zbn, zbdr, zbdd, zbft, zvert: models, collision and vertex buffers hold no text
        let data = if e.size > max_mb << 20 || matches!(e.ty, Some(2 | 3 | 4 | 6 | 15 | 16 | 17 | 18)) { None } else { a.read(&ctx.exe, e).ok() };
        // a plugin that takes the entry and makes text: its text, before vicerpf's own reading
        let text = data.as_ref().and_then(|d| plugin_text(ctx, &name, d).or_else(|| text_of(ctx.exe.platform, d, &name, e.virt, &Dict(&lookup), resources)));
        let kind = match (&data, &text) {
            (Some(d), Some(_)) => if d.starts_with(b"PSIN") { 1 } else if d.starts_with(crate::rbf::MAGIC) { 5 } else if convert::pso_resource(d) { 6 } else if texttable::is_table(d) { 2 } else if e.virt > 0 { 3 } else { 4 },
            (Some(d), None) if convert::pso_resource(d) => 7,
            _ => 0,
        };
        kinds[kind].fetch_add(1, Ordering::Relaxed);
        (format!("{}/{name}", a.label), text)
    });
    let path = index_path(ctx.names.path.as_deref(), dir)?;
    // one folder per process: builds started together (same names list, same folder) must not clear each other's files
    let tmp = path.with_extension(format!("text.partial{}", std::process::id()));
    // the renames Windows refuses now and then are tried again in place (`Patient`); an index whose writer
    // still fails ("Access is denied" on a file it opens) is written again, up to twice
    for attempt in 1..=3 {
        kinds.iter().for_each(|k| k.store(0, Ordering::Relaxed));
        let _ = std::fs::remove_dir_all(&tmp);
        match write_index(&tmp, &stamp, docs()) {
            Err(err) if attempt < 3 => eprintln!("{err:#}; writing the index again"),
            done => {
                if done.is_err() {
                    let _ = std::fs::remove_dir_all(&tmp);
                }
                done?;
                break;
            }
        }
    }
    let _ = std::fs::remove_dir_all(&path);
    crate::mods::patiently(|| std::fs::rename(&tmp, &path))?;
    let [none, psin, table, ztd, text, rbf, pso, left] = kinds.map(AtomicUsize::into_inner);
    let why = if left > 0 { format!(" ({left} of them PSO resources: --resources indexes their XML too)") } else { String::new() };
    println!("{} entries in {:.0?}: {psin} PSIN, {table} text tables, {pso} other PSO resources, {ztd} texture dictionaries, {text} text files, {rbf} RBF0 layouts, {} by path only{why}: {}", jobs.len(), t0.elapsed(), none + left, path.display());
    Ok(())
}

/// The words of a query for `best_line`: a run of CJK characters is one, which a line must hold as a run.
fn query_words(query: &str) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut last = usize::MAX;
    for (from, to) in spans(query) {
        let w = norm(&query[from..to]);
        let run = from == last && w.chars().all(cjk) && out.last().is_some_and(|g| g[0].chars().all(cjk));
        match out.last_mut() {
            Some(g) if run => g.push(w),
            _ => out.push(vec![w]),
        }
        last = to;
    }
    out
}

/// The line of `text` holding the most of the words `query` (the first such), at most 200 characters;
/// empty when none holds one.
fn best_line(text: &str, query: &[Vec<String>]) -> String {
    let (mut n, mut line) = (0, "");
    let mut ws = Vec::new();
    // a line that holds an ASCII word holds it as bytes in any case: a quick test before splitting it
    let maybe = |l: &str| query.iter().flatten().any(|q| !q.is_ascii() || l.as_bytes().windows(q.len()).any(|b| b.eq_ignore_ascii_case(q.as_bytes())));
    for l in text.lines().filter(|l| maybe(l)) {
        ws.clear();
        ws.extend(spans(l).map(|(a, b)| &l[a..b]));
        let score = query.iter().filter(|q| ws.windows(q.len()).any(|run| run.iter().zip(q.iter()).all(|(w, q)| same(w, q)))).count();
        if score > n {
            (n, line) = (score, l);
        }
    }
    let line = if n == 0 { "" } else { line.trim() };
    line.char_indices().nth(200).map_or(line, |(i, _)| &line[..i]).to_string()
}

/// An index opened for queries.
struct Open {
    index: Index,
    searcher: tantivy::Searcher,
    path: tantivy::schema::Field,
    text: tantivy::schema::Field,
}

fn reader(path: &Path) -> Result<Open> {
    let index = Index::open_in_dir(path)?;
    index.tokenizers().register("words", Words);
    let schema = index.schema();
    let (path, text) = (schema.get_field("path")?, schema.get_field("text")?);
    let searcher = index.reader_builder().reload_policy(ReloadPolicy::Manual).try_into()?.searcher();
    Ok(Open { index, searcher, path, text })
}

/// The entries whose path or text match `query`, sorted by path, each with its best line.
fn find(path: &Path, query: &str) -> Result<Vec<(String, String)>> {
    find_in(&reader(path)?, query)
}

fn find_in(o: &Open, query: &str) -> Result<Vec<(String, String)>> {
    let mut parser = QueryParser::for_index(&o.index, vec![o.path, o.text]);
    parser.set_conjunction_by_default();
    let words = query_words(query);
    let mut rows = Vec::new();
    for at in o.searcher.search(&parser.parse_query_lenient(query).0, &DocSetCollector)? {
        let d: TantivyDocument = o.searcher.doc(at)?;
        let p = d.get_first(o.path).and_then(|v| v.as_str()).unwrap_or_default().to_string();
        rows.push((p, best_line(d.get_first(o.text).and_then(|v| v.as_str()).unwrap_or_default(), &words)));
    }
    rows.sort();
    Ok(rows)
}

/// For each texture name64 in `hashes`, the texture dictionaries that hold a texture of it, from one opening
/// of the index; an error when there is no index.
pub fn dictionaries(pf: &Platform, names: Option<&Path>, dir: &Path, hashes: &[u64]) -> Result<Vec<Vec<String>>> {
    let o = reader(&open(names, dir)?.0)?;
    hashes.iter().map(|h| Ok(find_in(&o, &format!("{h:016x}"))?.into_iter().map(|r| r.0).filter(|p| p.ends_with(&pf.ext("td"))).collect())).collect()
}

/// The entries (path, best line) whose text holds the hash `v`, written as 8 hex digits (16 past 32 bits), in
/// the full-text indexes of the folder of the name list `names`; none when there is no index.
pub fn mentions(names: Option<&Path>, v: u64) -> Vec<(String, String)> {
    let Some(dir) = names.and_then(Path::parent).map(|d| d.join("index")) else { return Vec::new() };
    let version = format!("#vicerpf search {VERSION}");
    let indexes = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    indexes.filter(|p| p.extension().is_some_and(|x| x == "text") && std::fs::read_to_string(p.join(STAMP)).is_ok_and(|s| s.lines().next() == Some(&version))).flat_map(|p| hash_in(&p, v)).collect()
}

/// `mentions` in the index of the game folder `dir` alone.
pub fn mentions_of(names: Option<&Path>, dir: &Path, v: u64) -> Vec<(String, String)> {
    open(names, dir).map(|(p, _)| hash_in(&p, v)).unwrap_or_default()
}

fn hash_in(index: &Path, v: u64) -> Vec<(String, String)> {
    find(index, &if v <= u32::MAX as u64 { format!("{v:08x}") } else { format!("{v:016x}") }).unwrap_or_default()
}

/// `vicerpf search <dir> <query>`: prints the entries that match, and returns how many.
pub fn search(names: Option<&Path>, dir: &Path, query: &str, json: bool, out: &mut dyn Write) -> Result<usize> {
    let (path, same) = open(names, dir)?;
    if !same {
        eprintln!("an archive or the name list changed since the full-text index was built: `vicerpf search {} build` brings it up to date", dir.display());
    }
    let rows = find(&path, query).with_context(|| format!("the full-text index {} cannot be read: run `vicerpf search {} build`", path.display(), dir.display()))?;
    for (p, line) in &rows {
        if json {
            writeln!(out, "{}", serde_json::json!({ "path": p, "line": line }))?;
        } else if line.is_empty() {
            writeln!(out, "{p}")?;
        } else {
            writeln!(out, "{p}: {line}")?;
        }
    }
    Ok(rows.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small index in a temp folder: words, a phrase, a path, and the line each match shows.
    #[test]
    fn an_index_answers_words_phrases_and_paths() {
        let game = std::env::temp_dir().join(format!("vicerpf-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&game);
        std::fs::create_dir_all(&game).unwrap();
        let names = game.join("names.txt");
        let mut out = Vec::new();
        assert!(search(Some(&names), &game, "x", false, &mut out).unwrap_err().to_string().contains("search"));
        let dir = index_path(Some(&names), &game).unwrap();
        let docs = vec![
            ("a.rpf/cars.xml".to_string(), Some("<cars>\n  <car name=\"picador\" colour=\"red\" />\n  <car name=\"other\" />\n</cars>".to_string())),
            ("a.rpf/lang/table".to_string(), Some("0x00000001: \"The red picador\"\n0x00000002: \"Blue sky\"".to_string())),
            ("b.rpf/picador_hi.zft".to_string(), None),
            ("c.rpf/t.ztd".to_string(), Some("blank_black 3fb347dace547ef9".to_string())),
            ("d.rpf/ru".to_string(), Some("0x0000000A: \"Picador «Глюконавт»\"".to_string())),
            ("d.rpf/zh".to_string(), Some(format!("0x0000000C: \"士牛斗\"\n0x0000000B: \"'72斗牛士\"\n{}", "a".repeat(60)))),
        ];
        write_index(&dir, &stamp(Some(&names), &game).unwrap(), docs.into_par_iter()).unwrap();
        let q = |s: &str| find(&dir, s).unwrap();
        assert_eq!(q("picador"), [
            ("a.rpf/cars.xml".to_string(), "<car name=\"picador\" colour=\"red\" />".to_string()),
            ("a.rpf/lang/table".to_string(), "0x00000001: \"The red picador\"".to_string()),
            ("b.rpf/picador_hi.zft".to_string(), String::new()),
            ("d.rpf/ru".to_string(), "0x0000000A: \"Picador «Глюконавт»\"".to_string()),
        ]);
        // any case beyond ASCII, with its line
        assert_eq!(q("ГЛЮКОНАВТ"), [("d.rpf/ru".to_string(), "0x0000000A: \"Picador «Глюконавт»\"".to_string())]);
        // Han inside a run: each character a word, the query's run a phrase, its line the one with the run
        assert_eq!(q("斗牛士"), [("d.rpf/zh".to_string(), "0x0000000B: \"'72斗牛士\"".to_string())]);
        assert!(q("牛斗士").is_empty());
        // a word of 60 letters is indexed, and kept in a query
        assert_eq!(q(&"a".repeat(60)).len(), 1);
        assert!(q(&format!("picador {}", "a".repeat(60))).is_empty());
        // a hash with or without 0x
        assert_eq!(q("0x3FB347DACE547EF9")[0].0, "c.rpf/t.ztd");
        assert_eq!(q("0000000b")[0].0, "d.rpf/zh");
        assert_eq!(q("picador red").len(), 2); // all words
        assert_eq!(q("\"red picador\"")[0].0, "a.rpf/lang/table"); // a phrase
        assert_eq!(q("\"red picador\"").len(), 1);
        assert_eq!(q("SKY")[0].1, "0x00000002: \"Blue sky\"");
        assert!(q("nothing").is_empty());
        assert_eq!(dictionaries(&vicerpf_core::platform::XBOX_SERIES, Some(&names), &game, &[0x3FB3_47DA_CE54_7EF9, 7]).unwrap(), [vec!["c.rpf/t.ztd".to_string()], Vec::new()]);
        // a hash written in a text, as 8 hex digits, found in this folder's index
        assert_eq!(mentions_of(Some(&names), &game, 0xB).iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["d.rpf/zh"]);
        assert_eq!(mentions(Some(&names), 0x3FB3_47DA_CE54_7EF9).len(), 1);
        assert!(mentions(Some(&names), 0x1234).is_empty());
        assert_eq!(search(Some(&names), &game, "blue", false, &mut out).unwrap(), 1);
        assert_eq!(search(Some(&names), &game, "zft", true, &mut out).unwrap(), 1);
        assert_eq!(String::from_utf8(out).unwrap(), "a.rpf/lang/table: 0x00000002: \"Blue sky\"\n{\"line\":\"\",\"path\":\"b.rpf/picador_hi.zft\"}\n");
        // an index of another version, or whose build did not finish, is refused
        std::fs::write(dir.join(STAMP), "#vicerpf search 1\n").unwrap();
        assert!(search(Some(&names), &game, "blue", false, &mut Vec::new()).unwrap_err().to_string().contains("another version"));
        std::fs::remove_dir_all(&game).unwrap();
    }

    /// Which entries have text, and what it is.
    #[test]
    fn a_plugins_text_is_read_and_its_bytes_are_not() {
        struct Fake(&'static [u8]);
        impl vicerpf_core::plugin::Converter for Fake {
            fn name(&self) -> &str { "fake" }
            fn ext(&self) -> &str { "txt" }
            fn handles(&self, name: &str, _: &[u8]) -> bool { name.ends_with(".bin") }
            fn convert(&self, _: &str, _: &[u8]) -> anyhow::Result<Vec<u8>> { Ok(self.0.to_vec()) }
        }
        let ctx = |out: &'static [u8]| crate::Ctx { exe: vicerpf_core::exe::Exe::empty(), names: Default::default(), failed: Default::default(), json: false, plugins: vec![Box::new(Fake(out))], overwrite: Default::default(), models: Default::default() };
        assert_eq!(plugin_text(&ctx(b"picador wheels"), "a.bin", b"\0").as_deref(), Some("picador wheels"));
        assert_eq!(plugin_text(&ctx(b"\x89PNG\0"), "a.bin", b"\0"), None);
        assert_eq!(plugin_text(&ctx(b"text"), "a.dat", b"\0"), None);
    }

    #[test]
    fn text_of_entries() {
        use vicerpf_core::platform::XBOX_SERIES;
        let none = |_| None;
        let dict = Dict(&none);
        assert_eq!(text_of(&XBOX_SERIES, b"\xEF\xBB\xBFkey = value\r\n", "a.ini", 0, &dict, false).as_deref(), Some("key = value\r\n"));
        assert_eq!(text_of(&XBOX_SERIES, b"abc\0def", "a.bin", 0, &dict, false), None);
        assert_eq!(text_of(&XBOX_SERIES, &[0xFF, 0xFE, b'a', 0], "a.txt", 0, &dict, false), None);
        let table = crate::texttable::tests::table();
        assert_eq!(text_of(&XBOX_SERIES, &table, "t", table.len() as u64, &dict, false).as_deref(), Some("0x7C407083: \"Cash\""));
        // a PSO resource that is not a text table: its XML with `resources`, else by path only
        let (res, virt) = crate::pso::resource::tests::resource(&[(0xB2, 4, &[(0x61, 0, 21, 0, 0)])], (0xE1, &[]), &[(0xB2, 7u32.to_le_bytes().to_vec())], 1);
        assert_eq!(text_of(&XBOX_SERIES, &res, "r.zmap", virt, &dict, false), None);
        assert_eq!(text_of(&XBOX_SERIES, &res, "r.zmap", virt, &dict, true), crate::pso::to_xml(&res, virt, &dict).unwrap());
        assert_eq!(text_of(&XBOX_SERIES, &table, "t", table.len() as u64, &dict, true).as_deref(), Some("0x7C407083: \"Cash\""));
        // an RBF0 layout as the XML `convert` writes
        let rbf = crate::rbf::tests::sample(None);
        let xml = text_of(&XBOX_SERIES, &rbf, "l.zmt", 0, &dict, false).unwrap();
        assert_eq!(xml, crate::rbf::to_xml(&rbf).unwrap());
        assert!(xml.contains("Alpha"), "{xml}");
        assert_eq!(text_of(&XBOX_SERIES, b"RBF0 not a layout", "l.zmt", 0, &dict, false), None);
        assert_eq!(text_of(&XBOX_SERIES, &[0u8; 0x40], "t.ztd", 0x40, &dict, false), None); // a dictionary of no textures: path only
        // a dictionary of one texture (no pixels) named blank_black: its name and name64
        let mut d = vec![0u8; 0x100];
        let put = |d: &mut Vec<u8>, o: usize, b: &[u8]| d[o..o + b.len()].copy_from_slice(b);
        let v = |o: u64| (0x5000_0000 + o).to_le_bytes();
        put(&mut d, 0x28, &1u16.to_le_bytes());
        put(&mut d, 0x38, &1u16.to_le_bytes());
        put(&mut d, 0x30, &v(0x40));
        put(&mut d, 0x40, &v(0x60));
        put(&mut d, 0x60 + 0x18, &0x6000_0000u64.to_le_bytes());
        put(&mut d, 0x60 + 0x30, &v(0xB0));
        put(&mut d, 0xB8, b"blank_black\0");
        assert_eq!(text_of(&XBOX_SERIES, &d, "t.ztd", 0x100, &dict, false).as_deref(), Some("blank_black 3fb347dace547ef9"));
    }
}
