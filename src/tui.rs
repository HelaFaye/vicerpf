//! `vicerpf tui`: browse a package or an archive in the terminal, OpenIV style. Folders and archives on
//! the left, the selected entry on the right (text, or a hex dump), a filter, and marked entries
//! extracted with one key.

use crate::dav::{Node, Tree};
use crate::Ctx;
use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, List, ListItem, ListState, Paragraph, Wrap};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

struct App<'a> {
    ctx: &'a Ctx,
    tree: Tree,
    path: Vec<(String, usize)>, // folders opened from the root: (name, node)
    list: ListState,
    filter: String,
    typing: bool,
    marked: HashSet<usize>,
    out: PathBuf,
    status: String,
    preview: (usize, Vec<Line<'static>>),
}

impl App<'_> {
    fn here(&self) -> usize {
        self.path.last().map_or(0, |p| p.1)
    }

    /// The current folder's children, filtered: (name, node), folders first.
    fn rows(&self) -> Vec<(String, usize)> {
        let Node::Dir(c) = &self.tree.nodes[self.here()] else { return Vec::new() };
        let f = self.filter.to_ascii_lowercase();
        let mut v: Vec<(String, usize)> = c.iter().filter(|(k, _)| k.to_ascii_lowercase().contains(&f)).map(|(k, &n)| (k.clone(), n)).collect();
        v.sort_by_key(|(k, n)| (!matches!(self.tree.nodes[*n], Node::Dir(_)), k.clone()));
        v
    }

    fn selected(&self) -> Option<(String, usize)> {
        self.rows().get(self.list.selected()?).cloned()
    }

    fn preview(&mut self) {
        let Some((_, n)) = self.selected() else { return };
        if self.preview.0 == n {
            return;
        }
        let lines = match self.tree.nodes[n] {
            Node::Dir(ref c) => vec![Line::from(format!("{} items", c.len()))],
            Node::File { archive, entry, .. } => {
                let (a, e) = self.tree.entry(archive, entry);
                let mut head = vec![
                    Line::from(format!("{} bytes ({} stored{}{})", e.size, e.stored, if e.cipher.is_some() { ", encrypted" } else { "" },
                        if e.chunks.is_empty() { String::new() } else { format!(", {} chunks", e.chunks.len()) })).bold(),
                    Line::from(format!("hash {:016x}{}", e.name, e.hash32.map_or(String::new(), |h| format!("  joaat {h:08x}")))),
                    Line::from(""),
                ];
                match a.read(&self.ctx.exe, e) {
                    Err(err) => head.push(Line::from(format!("{err:#}")).red()),
                    Ok(d) => {
                        let part = &d[..d.len().min(64 << 10)];
                        match std::str::from_utf8(part).ok().filter(|t| !t.contains('\0')) {
                            Some(t) => head.extend(t.lines().map(|l| Line::from(l.to_string()))),
                            None => head.extend(part[..part.len().min(4096)].chunks(16).enumerate().map(|(i, c)| {
                                let hex: Vec<String> = c.iter().map(|b| format!("{b:02x}")).collect();
                                let txt: String = c.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
                                Line::from(format!("{:08x}  {:<47}  {txt}", i * 16, hex.join(" ")))
                            })),
                        }
                    }
                }
                head
            }
        };
        self.preview = (n, lines);
    }

    /// Extracts the marked entries (or the selected one) under `out`, at their paths in the tree.
    fn extract(&mut self) {
        let targets: Vec<usize> = if self.marked.is_empty() { self.selected().map(|s| s.1).into_iter().collect() } else { self.marked.iter().copied().collect() };
        let overwrite = self.ctx.overwrite.load(std::sync::atomic::Ordering::Relaxed);
        let (mut ok, mut failed, mut first) = (0, 0, None);
        for n in targets {
            let Node::File { archive, entry, .. } = self.tree.nodes[n] else { continue };
            let (a, e) = self.tree.entry(archive, entry);
            let mut p = self.out.clone();
            for part in a.label.split('/').chain(self.ctx.name(e).split('/')) {
                p.push(crate::safe(part));
            }
            match a.read(&self.ctx.exe, e).and_then(|d| crate::put_new(&p, &d, overwrite)) {
                Ok(()) => ok += 1,
                Err(err) => {
                    failed += 1;
                    first.get_or_insert_with(|| format!(": {err:#}"));
                }
            }
        }
        self.marked.clear();
        self.status = format!("{ok} extracted to {}, {failed} failed{}", self.out.display(), first.unwrap_or_default());
    }

    fn draw(&mut self, f: &mut ratatui::Frame) {
        self.preview();
        let [main, bar] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(f.area());
        let [left, right] = Layout::horizontal([Constraint::Percentage(45), Constraint::Percentage(55)]).areas(main);
        let title = format!("/{}", self.path.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join("/"));
        let items: Vec<ListItem> = self
            .rows()
            .iter()
            .map(|(k, n)| {
                let mark = if self.marked.contains(n) { "* " } else { "  " };
                match self.tree.nodes[*n] {
                    Node::Dir(_) => ListItem::new(format!("{mark}{k}/")).blue(),
                    Node::File { size, .. } => ListItem::new(format!("{mark}{k}  {size}")),
                }
            })
            .collect();
        let list = List::new(items)
            .block(Block::bordered().title(title))
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        f.render_stateful_widget(list, left, &mut self.list);
        let name = self.selected().map(|s| s.0).unwrap_or_default();
        f.render_widget(Paragraph::new(self.preview.1.clone()).block(Block::bordered().title(name)).wrap(Wrap { trim: false }), right);
        let help = if self.typing {
            format!("filter: {}_   (Enter: done, Esc: clear)", self.filter)
        } else if !self.status.is_empty() {
            self.status.clone()
        } else {
            "Enter/→ open  ←/Backspace up  / filter  Space mark  x extract  q quit".into()
        };
        f.render_widget(Paragraph::new(help).reversed(), bar);
    }

    /// Handles a key; false to quit.
    fn key(&mut self, k: KeyCode) -> bool {
        self.status.clear();
        if self.typing {
            match k {
                KeyCode::Enter => self.typing = false,
                KeyCode::Esc => { self.typing = false; self.filter.clear() }
                KeyCode::Backspace => { self.filter.pop(); }
                KeyCode::Char(c) => self.filter.push(c),
                _ => {}
            }
            self.list.select(Some(0));
            return true;
        }
        let n = self.rows().len();
        match k {
            KeyCode::Char('q') | KeyCode::Esc => return false,
            KeyCode::Down | KeyCode::Char('j') => self.list.select(Some(self.list.selected().map_or(0, |i| (i + 1).min(n.saturating_sub(1))))),
            KeyCode::Up | KeyCode::Char('k') => self.list.select(Some(self.list.selected().map_or(0, |i| i.saturating_sub(1)))),
            KeyCode::PageDown => self.list.select(Some(self.list.selected().map_or(0, |i| (i + 20).min(n.saturating_sub(1))))),
            KeyCode::PageUp => self.list.select(Some(self.list.selected().map_or(0, |i| i.saturating_sub(20)))),
            KeyCode::Home => self.list.select(Some(0)),
            KeyCode::End => self.list.select(Some(n.saturating_sub(1))),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                if let Some((name, node)) = self.selected().filter(|s| matches!(self.tree.nodes[s.1], Node::Dir(_))) {
                    self.path.push((name, node));
                    self.filter.clear();
                    self.list.select(Some(0));
                }
            }
            KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h') => {
                if let Some((name, _)) = self.path.pop() {
                    self.filter.clear();
                    let i = self.rows().iter().position(|r| r.0 == name).unwrap_or(0);
                    self.list.select(Some(i));
                }
            }
            KeyCode::Char('/') => { self.typing = true; self.filter.clear() }
            KeyCode::Char(' ') => {
                if let Some((_, node)) = self.selected().filter(|s| matches!(self.tree.nodes[s.1], Node::File { .. })) {
                    if !self.marked.remove(&node) { self.marked.insert(node); }
                    self.list.select(Some(self.list.selected().map_or(0, |i| (i + 1).min(n.saturating_sub(1)))));
                }
            }
            KeyCode::Char('x') => self.extract(),
            _ => {}
        }
        true
    }
}

/// Where `x` writes when `root` was opened: the paths in the tree start at `root`, so what it writes needs the folder
/// `root` has in the game folder in front (`placed`).
fn out_for(exe: &Path, root: &Path, out: &Path) -> PathBuf {
    // `placed` takes a file in the folder
    crate::placed(exe, &if root.is_dir() { root.join("_") } else { root.to_path_buf() }, out)
}

/// `exe` is the game's executable, which tells where the game folder is.
pub fn run(ctx: &Ctx, exe: &Path, root: &Path, out: &Path) -> Result<()> {
    let out = out_for(exe, root, out);
    eprintln!("reading {} ...", root.display());
    let archives = if root.is_dir() {
        ctx.archives(root)?
    } else {
        let mut a = vicerpf_core::rpf::Archive::open(&ctx.exe, root)?;
        a.label = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut all = Vec::new();
        ctx.nested_all(a, &mut all);
        all
    };
    let tree = Tree::from_archives(ctx, archives);
    let mut app = App { ctx, tree, path: Vec::new(), list: ListState::default().with_selected(Some(0)), filter: String::new(), typing: false,
        marked: HashSet::new(), out, status: String::new(), preview: (usize::MAX, Vec::new()) };
    let mut terminal = ratatui::init();
    let r = (|| -> Result<()> {
        loop {
            terminal.draw(|f| app.draw(f))?;
            if let Event::Key(k) = event::read()? {
                if k.kind == KeyEventKind::Press && !app.key(k.code) {
                    return Ok(());
                }
            }
        }
    })();
    ratatui::restore();
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use std::sync::atomic::AtomicUsize;
    use vicerpf_core::{exe::Exe, hash, names::Names, rpf::{Archive, COL_LOC, COL_NAME}, write};

    /// An archive or a folder below the game folder is written with its folder in front, as `mod pack` takes it; the
    /// game folder itself and one outside it have none.
    #[test]
    fn what_is_opened_keeps_its_folder() {
        let dir = std::env::temp_dir().join(format!("vicerpf-tuiout-{}", std::process::id()));
        let game = dir.join("game");
        std::fs::create_dir_all(game.join("pack/story000")).unwrap();
        for f in ["g.exe", "top.rpf", "pack/story000/t.rpf"] {
            std::fs::write(game.join(f), b"").unwrap();
        }
        let (exe, out) = (game.join("g.exe"), dir.join("out"));
        for (root, want) in [("game/pack/story000/t.rpf", "out/pack/story000"), ("game/pack/story000", "out/pack/story000"), ("game/pack", "out/pack"),
            ("game", "out"), ("game/top.rpf", "out"), ("", "out")] {
            assert_eq!(out_for(&exe, &dir.join(root), &out), dir.join(want), "{root}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn browses_previews_filters_and_extracts() {
        let dir = std::env::temp_dir().join(format!("vicerpf-tui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p0, p1) = (dir.join("empty.rpf"), dir.join("t.rpf"));
        write::empty_archive(&p0, &[(COL_LOC, 24), (COL_NAME, 8)]);
        let mut ctx = Ctx { exe: Exe::empty(), names: Names::default(), failed: AtomicUsize::new(0), json: false, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() };
        let change = |n: &str, b: &[u8]| write::Change { virt: None, name: hash::name64(n), hash32: None, ty: None, bytes: b.to_vec(), raw: false };
        let a0 = Archive::open(&ctx.exe, &p0).unwrap();
        write::rebuild(&ctx.exe, &a0, vec![change("data/hello.txt", b"hi there"), change("readme", b"\x00\x01binary")], &mut std::fs::File::create(&p1).unwrap()).unwrap();
        ctx.names.add("data/hello.txt");
        ctx.names.add("readme");
        let tree = Tree::from_archives(&ctx, vec![Archive::open(&ctx.exe, &p1).unwrap()]);
        let mut app = App { ctx: &ctx, tree, path: Vec::new(), list: ListState::default().with_selected(Some(0)), filter: String::new(), typing: false,
            marked: HashSet::new(), out: dir.join("out"), status: String::new(), preview: (usize::MAX, Vec::new()) };
        let mut term = ratatui::Terminal::new(TestBackend::new(100, 12)).unwrap();
        let screen = |term: &mut ratatui::Terminal<TestBackend>, app: &mut App| {
            term.draw(|f| app.draw(f)).unwrap();
            term.backend().buffer().content().iter().map(|c| c.symbol()).collect::<String>()
        };
        assert!(screen(&mut term, &mut app).contains("t.rpf/"));
        app.key(KeyCode::Enter); // into the archive: data/ first, then readme
        let s = screen(&mut term, &mut app);
        assert!(s.contains("data/") && s.contains("readme"), "{s}");
        app.key(KeyCode::Down); // readme: binary, shown as hex
        assert!(screen(&mut term, &mut app).contains("00 01 62 69 6e"));
        app.key(KeyCode::Up);
        app.key(KeyCode::Enter); // data/hello.txt, shown as text
        assert!(screen(&mut term, &mut app).contains("hi there"));
        app.key(KeyCode::Char('x'));
        assert_eq!(std::fs::read(dir.join("out/t.rpf/data/hello.txt")).unwrap(), b"hi there");
        // a file with other contents stays, and the status says so
        std::fs::write(dir.join("out/t.rpf/data/hello.txt"), "my work").unwrap();
        app.key(KeyCode::Char('x'));
        assert_eq!(std::fs::read(dir.join("out/t.rpf/data/hello.txt")).unwrap(), b"my work");
        assert!(app.status.contains("0 extracted") && app.status.contains("other contents"), "{}", app.status);
        app.key(KeyCode::Left);
        app.key(KeyCode::Char('/'));
        app.key(KeyCode::Char('z'));
        app.key(KeyCode::Enter);
        assert!(app.rows().is_empty());
        assert!(!app.key(KeyCode::Char('q')));
        let _ = std::fs::remove_dir_all(dir);
    }
}
