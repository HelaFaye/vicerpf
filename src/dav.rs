//! `vicerpf mount`: the package as a read-only WebDAV share. Archives (nested ones too) are folders,
//! entries are files decoded when read. WebDAV needs no driver: Windows maps it to a drive letter
//! (`net use`), macOS Finder and Linux file managers (gvfs, davfs2) connect to it directly.
//!
//! The server is plain HTTP/1.1 on 127.0.0.1: OPTIONS, PROPFIND (depth 0 or 1), GET and HEAD (with
//! ranges); everything else is refused, the share being read-only.

use vicerpf_core::rpf::{Archive, Entry};
use crate::Ctx;
use anyhow::{Context, Result};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub enum Node {
    Dir(BTreeMap<String, usize>),
    File { archive: usize, entry: usize, size: u64 },
}

pub struct Tree {
    pub nodes: Vec<Node>,
    pub archives: Vec<Archive>,
}

impl Tree {
    pub fn build(ctx: &Ctx, dir: &Path) -> Result<Tree> {
        Ok(Tree::from_archives(ctx, ctx.archives(dir)?))
    }

    /// The tree of `archives` (each labelled with its path from the root, nested ones included).
    pub fn from_archives(ctx: &Ctx, archives: Vec<Archive>) -> Tree {
        let mut t = Tree { nodes: vec![Node::Dir(BTreeMap::new())], archives: Vec::new() };
        let labels: HashSet<String> = archives.iter().map(|a| a.label.to_ascii_lowercase()).collect();
        for (ai, a) in archives.iter().enumerate() {
            t.dir(&a.label);
            // none for a nested archive: a folder of its own
            let paths: Vec<Option<String>> = a.entries.par_iter().with_min_len(256).map(|e| Some(format!("{}/{}", a.label, ctx.name(e))).filter(|p| !labels.contains(&p.to_ascii_lowercase()))).collect();
            // the folder of the entry before, which most often is this one's too: a file put into a folder never takes the folder's place
            let mut last: Option<(&str, usize)> = None;
            for ((ei, e), path) in a.entries.iter().enumerate().zip(&paths) {
                let Some(path) = path else { continue };
                let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
                let p = match last {
                    Some((l, p)) if l == parent => p,
                    _ => t.dir(parent),
                };
                last = Some((parent, p));
                t.put(p, name, Node::File { archive: ai, entry: ei, size: e.size });
            }
        }
        t.archives = archives;
        t
    }

    /// A file at `path` (its folders made if missing) standing for `entry` of `archive`.
    pub fn add(&mut self, path: &str, archive: usize, entry: usize, size: u64) {
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        let p = self.dir(parent);
        self.put(p, name, Node::File { archive, entry, size });
    }

    /// `node` as `name` in the folder `parent`.
    fn put(&mut self, parent: usize, name: &str, node: Node) {
        let id = self.nodes.len();
        self.nodes.push(node);
        if let Node::Dir(c) = &mut self.nodes[parent] {
            c.insert(name.to_string(), id);
        }
    }

    /// The folder at `path`, made (with its parents) if missing.
    fn dir(&mut self, path: &str) -> usize {
        let mut at = 0;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let next = match &self.nodes[at] { Node::Dir(c) => c.get(part).copied(), Node::File { .. } => None };
            at = match next {
                Some(n) if matches!(self.nodes[n], Node::Dir(_)) => n,
                _ => {
                    let id = self.nodes.len();
                    self.nodes.push(Node::Dir(BTreeMap::new()));
                    if let Node::Dir(c) = &mut self.nodes[at] {
                        c.insert(part.to_string(), id);
                    }
                    id
                }
            };
        }
        at
    }

    pub fn find(&self, path: &str) -> Option<usize> {
        let mut at = 0;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let Node::Dir(c) = &self.nodes[at] else { return None };
            // names are case-insensitive, as on the console
            at = c.get(part).copied().or_else(|| c.iter().find(|(k, _)| k.eq_ignore_ascii_case(part)).map(|(_, &v)| v))?;
        }
        Some(at)
    }

    pub fn entry(&self, archive: usize, entry: usize) -> (&Archive, &Entry) {
        let a = &self.archives[archive];
        (a, &a.entries[entry])
    }
}

pub fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if let Some(v) = b.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit)).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn pct_encode(s: &str) -> String {
    s.bytes()
        .map(|c| if c.is_ascii_alphanumeric() || b"-._~/".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") })
        .collect()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const DATE: &str = "Mon, 01 Jan 2024 00:00:00 GMT";

struct Server<'a> {
    ctx: &'a Ctx,
    tree: Tree,
    cache: Mutex<Vec<((usize, usize), Arc<Vec<u8>>)>>, // the last entries decoded: clients read in ranges
}

impl Server<'_> {
    fn bytes(&self, archive: usize, entry: usize) -> Result<Arc<Vec<u8>>> {
        if let Some((_, d)) = self.cache.lock().unwrap().iter().find(|(k, _)| *k == (archive, entry)) {
            return Ok(d.clone());
        }
        let (a, e) = self.tree.entry(archive, entry);
        let d = Arc::new(a.read(&self.ctx.exe, e)?);
        let mut c = self.cache.lock().unwrap();
        c.push(((archive, entry), d.clone()));
        if c.len() > 8 {
            c.remove(0);
        }
        Ok(d)
    }

    fn prop(&self, href: &str, name: &str, node: usize) -> String {
        let (kind, len) = match &self.tree.nodes[node] {
            Node::Dir(_) => ("<D:resourcetype><D:collection/></D:resourcetype>".to_string(), String::new()),
            Node::File { size, .. } => ("<D:resourcetype/>".to_string(), format!("<D:getcontentlength>{size}</D:getcontentlength><D:getcontenttype>application/octet-stream</D:getcontenttype>")),
        };
        format!(
            "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:displayname>{}</D:displayname>{kind}{len}\
             <D:getlastmodified>{DATE}</D:getlastmodified><D:creationdate>2024-01-01T00:00:00Z</D:creationdate>\
             </D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
            xml_escape(&pct_encode(href)),
            xml_escape(name)
        )
    }

    fn handle(&self, mut s: TcpStream) -> Result<()> {
        let mut r = BufReader::new(s.try_clone()?);
        loop {
            let mut line = String::new();
            if r.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let mut parts = line.split_whitespace();
            let (method, target) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("/").to_string());
            let mut headers = HashMap::new();
            loop {
                let mut h = String::new();
                if r.read_line(&mut h)? == 0 || h.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = h.split_once(':') {
                    headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                }
            }
            let body_len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
            std::io::copy(&mut (&mut r).take(body_len as u64), &mut std::io::sink())?;
            let path = pct_decode(target.split('?').next().unwrap_or("/"));
            let close = headers.get("connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
            self.respond(&mut s, &method, &path, &headers)?;
            if close {
                return Ok(());
            }
        }
    }

    fn send(s: &mut TcpStream, status: &str, headers: &[(&str, String)], body: &[u8], head: bool) -> Result<()> {
        let mut h = format!("HTTP/1.1 {status}\r\nServer: vicerpf\r\nDAV: 1\r\nMS-Author-Via: DAV\r\nContent-Length: {}\r\n", body.len());
        for (k, v) in headers {
            h.push_str(&format!("{k}: {v}\r\n"));
        }
        h.push_str("\r\n");
        s.write_all(h.as_bytes())?;
        if !head {
            s.write_all(body)?;
        }
        Ok(())
    }

    fn respond(&self, s: &mut TcpStream, method: &str, path: &str, headers: &HashMap<String, String>) -> Result<()> {
        let allow = ("Allow", "OPTIONS, GET, HEAD, PROPFIND".to_string());
        let Some(node) = self.tree.find(path) else {
            return Self::send(s, "404 Not Found", &[], b"", method == "HEAD");
        };
        match method {
            "OPTIONS" => Self::send(s, "200 OK", &[allow], b"", false),
            "PROPFIND" => {
                let base = if path.ends_with('/') || path.is_empty() { path.to_string() } else { format!("{path}/") };
                let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">");
                let own = if matches!(self.tree.nodes[node], Node::Dir(_)) { base.clone() } else { path.to_string() };
                xml.push_str(&self.prop(&own, name, node));
                if headers.get("depth").map(|d| d.as_str()) != Some("0") {
                    if let Node::Dir(c) = &self.tree.nodes[node] {
                        for (k, &v) in c {
                            let href = if matches!(self.tree.nodes[v], Node::Dir(_)) { format!("{base}{k}/") } else { format!("{base}{k}") };
                            xml.push_str(&self.prop(&href, k, v));
                        }
                    }
                }
                xml.push_str("</D:multistatus>");
                Self::send(s, "207 Multi-Status", &[("Content-Type", "application/xml; charset=\"utf-8\"".into())], xml.as_bytes(), false)
            }
            "GET" | "HEAD" => match self.tree.nodes[node] {
                Node::Dir(ref c) => {
                    // a plain listing for browsers
                    let base = if path.ends_with('/') { path.to_string() } else { format!("{path}/") };
                    let mut html = format!("<html><body><h3>{}</h3><ul>", xml_escape(&base));
                    for k in c.keys() {
                        html.push_str(&format!("<li><a href=\"{}\">{}</a></li>", xml_escape(&pct_encode(&format!("{base}{k}"))), xml_escape(k)));
                    }
                    html.push_str("</ul></body></html>");
                    Self::send(s, "200 OK", &[("Content-Type", "text/html; charset=utf-8".into())], html.as_bytes(), method == "HEAD")
                }
                Node::File { archive, entry, size } => {
                    if method == "HEAD" {
                        // the size is known without decoding
                        let h = format!("HTTP/1.1 200 OK\r\nServer: vicerpf\r\nContent-Length: {size}\r\nAccept-Ranges: bytes\r\nLast-Modified: {DATE}\r\n\r\n");
                        return Ok(s.write_all(h.as_bytes())?);
                    }
                    let d = match self.bytes(archive, entry) {
                        Ok(d) => d,
                        Err(e) => return Self::send(s, "500 Internal Server Error", &[], format!("{e:#}").as_bytes(), false),
                    };
                    let range = headers.get("range").and_then(|r| r.strip_prefix("bytes=")).and_then(|r| r.split_once('-'));
                    let len = d.len() as u64;
                    let common = [("Accept-Ranges", "bytes".to_string()), ("Last-Modified", DATE.to_string()), ("Content-Type", "application/octet-stream".to_string())];
                    match range {
                        Some((a, b)) if len > 0 => {
                            let (start, end) = match (a.parse::<u64>().ok(), b.parse::<u64>().ok()) {
                                (Some(a), Some(b)) => (a, b.min(len - 1)),
                                (Some(a), None) => (a, len - 1),
                                (None, Some(n)) => (len.saturating_sub(n), len - 1),
                                _ => (0, len - 1),
                            };
                            if start > end || start >= len {
                                return Self::send(s, "416 Range Not Satisfiable", &[("Content-Range", format!("bytes */{len}"))], b"", false);
                            }
                            let mut h = common.to_vec();
                            h.push(("Content-Range", format!("bytes {start}-{end}/{len}")));
                            Self::send(s, "206 Partial Content", &h, &d[start as usize..=end as usize], false)
                        }
                        _ => Self::send(s, "200 OK", &common, &d, false),
                    }
                }
            },
            _ => Self::send(s, "403 Forbidden", &[allow], b"read-only", false),
        }
    }
}

pub fn serve(ctx: &Ctx, dir: &Path, port: u16) -> Result<()> {
    eprintln!("reading the archives of {} ...", dir.display());
    let tree = Tree::build(ctx, dir)?;
    let files = tree.nodes.iter().filter(|n| matches!(n, Node::File { .. })).count();
    let listener = TcpListener::bind(("127.0.0.1", port)).with_context(|| format!("listening on port {port}"))?;
    let server = Server { ctx, tree, cache: Mutex::new(Vec::new()) };
    println!("{files} files served read-only at http://127.0.0.1:{port}/ (Ctrl+C stops)");
    println!("  Windows: net use V: http://127.0.0.1:{port}/   (files over 50 MB need the WebClient");
    println!("           FileSizeLimitInBytes registry value raised)");
    println!("  macOS:   Finder > Go > Connect to Server > http://127.0.0.1:{port}/");
    println!("  Linux:   gio mount dav://127.0.0.1:{port}/");
    std::thread::scope(|scope| {
        for s in listener.incoming().flatten() {
            let server = &server;
            scope.spawn(move || {
                if let Err(e) = server.handle(s) {
                    if !e.chain().any(|c| c.downcast_ref::<std::io::Error>().is_some()) {
                        eprintln!("{e:#}");
                    }
                }
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_encode_and_decode() {
        let p = "/levels.rpf/cin@int_air [p1].zmt";
        assert_eq!(pct_encode(p), "/levels.rpf/cin%40int_air%20%5Bp1%5D.zmt");
        assert_eq!(pct_decode(&pct_encode(p)), p);
        assert_eq!(pct_decode("/a%2"), "/a%2");
        assert_eq!(pct_decode("/a%41"), "/aA");
        assert_eq!(pct_decode("?x=%a\u{e9}&y=%+1"), "?x=%a\u{e9}&y=%+1");
    }

    /// The tree is the one that putting in every entry by its whole path makes, node by node: with an archive in an archive, entries
    /// that share a folder, a name that is a file's and a folder's, and entries without a name.
    #[test]
    fn a_tree_is_the_one_its_paths_make() {
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let mut ctx = Ctx { exe: vicerpf_core::exe::Exe::with_exts(&["rpf"]), ..crate::modpack::tests::ctx() };
        let named = ["a/b/one", "a/b/two", "a/three", "a/b", "a/b/four", "Inner/x", "inner", "a//five", "six"];
        for n in named {
            ctx.names.add(n);
        }
        let dir = vicerpf_core::temp::folder("tree-paths").unwrap();
        let cols = [(COL_LOC, 24), (COL_NAME, 8)];
        let files = |more: &[&'static str]| named.iter().chain(more).filter(|n| **n != "inner").map(|n| (*n, None, n.as_bytes().to_vec())).collect::<Vec<_>>();
        crate::modpack::tests::archive(&ctx, &dir.join("in.rpf"), &cols, files(&["no-name-1"]));
        let mut outer = files(&["no-name-2", "no-name-3"]);
        outer.push(("inner", Some(0), std::fs::read(dir.join("in.rpf")).unwrap()));
        std::fs::create_dir_all(dir.join("game/sub")).unwrap();
        crate::modpack::tests::archive(&ctx, &dir.join("game/sub/t.rpf"), &cols, outer);
        crate::modpack::tests::archive(&ctx, &dir.join("game/u.rpf"), &cols, files(&[]));
        let game = dir.join("game");
        let tree = Tree::build(&ctx, &game).unwrap();
        assert_eq!(tree.archives.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), ["sub/t.rpf", "sub/t.rpf/inner.rpf", "u.rpf"]);

        let mut want = Tree { nodes: vec![Node::Dir(BTreeMap::new())], archives: Vec::new() };
        for (ai, a) in tree.archives.iter().enumerate() {
            want.dir(&a.label);
            for (ei, e) in a.entries.iter().enumerate() {
                let path = format!("{}/{}", a.label, ctx.name(e));
                if !tree.archives.iter().any(|a| a.label.eq_ignore_ascii_case(&path)) {
                    want.add(&path, ai, ei, e.size);
                }
            }
        }
        let shown = |t: &Tree| {
            let node = |n: &Node| match n {
                Node::Dir(c) => format!("{c:?}"),
                Node::File { archive, entry, size } => format!("{archive} {entry} {size}"),
            };
            t.nodes.iter().map(node).collect::<Vec<_>>()
        };
        assert_eq!(shown(&tree), shown(&want));
        assert!(tree.find("/sub/t.rpf/inner.rpf/a/three").is_some() && tree.nodes.len() > 30);
    }
}
