//! What an install would write, for `mod check --json`.

use super::*;

/// A file in the mods folder that an install changes (`writes`).
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Written {
    /// its path below the mods folder
    pub path: String,
    /// `new`, `replaced`, `removed` or `moved`
    pub change: &'static str,
    /// of one that is `moved`: the path it had
    pub from: Option<String>,
}

impl Written {
    pub fn json(&self) -> Value {
        match &self.from {
            Some(from) => json!({ "path": self.path, "change": self.change, "from": from }),
            None => json!({ "path": self.path, "change": self.change }),
        }
    }
}

/// Every file `mod install` of the mod folder `src` would write, replace, move or remove in the mods folder `root` as it is
/// now, by path, but not vicerpf's own lists (`mods.json`, `loose.json` and `modpack::SIGNED`). The archives come from what
/// `deploy` picks them with (`Going`, `modpack::would_build`), and nothing is written. An error says why it can't be told, or
/// why the install would fail. `made`, `zip`, `beside`: as in `As`.
pub(crate) fn writes(ctx: &Ctx, game: &Path, root: &Path, src: &Path, made: bool, zip: bool, beside: bool) -> Result<Vec<Written>> {
    not_ps5(game)?;
    own_vicerpf(game, root)?;
    own_rpf(game, root)?;
    let was = State::load(root)?;
    let mut st = State::load(root)?;
    let half = !st.undo.is_empty() || !st.moved.is_empty() || st.packing.is_some() || st.swap.is_some();
    ensure!(!half, "a mod command that did not finish left {} half changed, and the next one puts that right first: run `vicerpf mod list`, then check again", root.display());
    if let Some(d) = old_copy(&st) {
        bail!("{} is left from an earlier upgrade: run `vicerpf mod list`, which removes it, or remove it yourself, then check again", d.display());
    }
    let list = st.dir().join("loose.json");
    ensure!(!list.exists() || read_json(&list).is_ok_and(|v| v.is_object()), "{} can't be read, so it can't be told which streamed files are vicerpf's", list.display());
    let mut m = as_installed(game, src, made)?;
    let pack = if made { None } else { own::find(src, beside)? };
    let placed = place(&mut st, &mut m, zip, false)?;
    let name = placed.name.clone();
    let had = can_be(&st, &name, src)?.unwrap_or_default();
    st.packs = st.packs_for(&m, pack.as_ref(), placed.old.as_ref(), false, &mut Vec::new())?;
    let from = Some((name.as_str(), src));
    let rpf = root.join("rpf");
    let (built, gone) = smallest(&mod_files(&st, from), |small| {
        let mut to = Going::new(game, &st, &was, from, Some(&placed.touched), small)?;
        let files = std::mem::take(&mut to.files);
        let built = if files.is_empty() { Vec::new() } else { modpack::would_build(ctx, game, files, small)? };
        let gone = to.gone(&st, &built);
        Ok((built, gone))
    })?;
    for rel in built.iter().chain(st.packs.iter().map(|p| &p.0)) {
        modpack::not_the_games(&rpf.join(rel), game, rel, Some(root))?;
    }
    let mut out = Vec::new();
    let mut put = |path: String, change, from| out.push(Written { path, change, from });
    let written = |there: bool| if there { "replaced" } else { "new" };
    let (_, moved) = in_the_way(&was, &built);
    for (rel, kept) in &moved {
        put(format!("rpf/{kept}"), "moved", Some(format!("rpf/{rel}")));
    }
    for rel in &built {
        put(format!("rpf/{rel}"), written(rpf.join(rel).is_file() && moved.iter().all(|m| m.0 != *rel)), None);
    }
    for rel in gone.iter().filter(|d| rpf.join(d).is_file()) {
        put(format!("rpf/{rel}"), "removed", None);
    }
    for (rel, new) in &st.packs {
        put(format!("rpf/{rel}"), if new.is_some() { written(rpf.join(rel).is_file()) } else { "removed" }, None);
    }
    // the mod's own files, and those of the version it takes the place of
    let new: Vec<&str> = files_of(std::slice::from_ref(&m)).chain([MANIFEST]).collect();
    let its = |f: &str, all: &[&str]| all.iter().any(|n| n.eq_ignore_ascii_case(f));
    let pkg = st.package(&name);
    let old: Vec<String> = if pkg.is_dir() { modpack::files(&pkg)?.into_iter().map(|f| f.0).collect() } else { Vec::new() };
    let old: Vec<&str> = old.iter().map(String::as_str).collect();
    for f in &new {
        put(format!("vicerpf/packages/{name}/{f}"), written(its(f, &old)), None);
    }
    for f in old.iter().filter(|f| !its(f, &new)) {
        put(format!("vicerpf/packages/{name}/{f}"), "removed", None);
    }
    let loose = st.loose(&name);
    for f in streams(&m) {
        put(format!("loose/{name}/stream/{f}"), written(loose.join(f).is_file()), None);
    }
    for f in had.iter().filter(|f| loose.join(f).is_file() && !streams(&m).any(|n| n.eq_ignore_ascii_case(f))) {
        put(format!("loose/{name}/stream/{f}"), "removed", None);
    }
    // the other mods' streamed files, which every change makes as their packages have them (`State::sync_loose`)
    let ours = st.loose_ours();
    for m in st.mods.iter().filter(|m| State::name(m) != name) {
        let (other, none) = (State::name(m), BTreeSet::new());
        let (d, had) = (st.loose(other), ours.get(other));
        if st.loose_linked(other) || (had.is_none() && taken(&d)) {
            continue;
        }
        for (p, f) in stream_paths(m).filter_map(|p| Some((p, streamed(p)?))) {
            let there = d.join(f).symlink_metadata().is_ok();
            if !there || (has_file(had.unwrap_or(&none), f) && !same_stamp(&st.package(other).join(p), &d.join(f))?) {
                put(format!("loose/{other}/stream/{f}"), written(there), None);
            }
        }
    }
    // the streamed files that no installed mod has any more (`State::sync_loose` too)
    for (other, had) in ours.iter().filter(|o| *o.0 != name) {
        let d = st.loose(other);
        if st.loose_linked(other) {
            continue;
        }
        let has = |f: &str| st.position(other).is_some_and(|i| streams(&st.mods[i]).any(|n| n.eq_ignore_ascii_case(f)));
        for f in had.iter().filter(|f| !has(f) && d.join(f).symlink_metadata().is_ok()) {
            put(format!("loose/{other}/stream/{f}"), "removed", None);
        }
    }
    // the copy of a mod that was off
    let off = st.off_dir(&name);
    if off.is_dir() && !off.parent().unwrap().is_symlink() {
        for (f, _) in modpack::files(&off)? {
            put(format!("vicerpf/off/{name}/{f}"), "removed", None);
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::tests::*;

    const TWICE: &str = "levels/americas/odd/twice.rpf";

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vicerpf-writes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn json_ctx(ctx: Ctx) -> Ctx {
        Ctx { json: true, ..ctx }
    }

    /// The files of a mods folder with their contents and write times, and what `mod check --json` says an install of `src`
    /// writes there.
    type Told = (BTreeMap<String, (Vec<u8>, u64)>, Result<Vec<Written>>);

    fn with_times(root: &Path) -> BTreeMap<String, (Vec<u8>, u64)> {
        crate::modpack::files(root).unwrap_or_default().into_iter().map(|(r, p)| (r, (std::fs::read(&p).unwrap_or_default(), stamp(&p).map_or(0, |s| s.1)))).collect()
    }

    /// What the check says of an install of `src` (a folder or a zip) that is done next. It changes nothing.
    fn told(ctx: &Ctx, g: &Path, root: &Path, src: &Path) -> Told {
        let before = with_times(root);
        let r = modpack::check_report(ctx, g, src, Some(root)).unwrap().1;
        assert_eq!(r.errors, Vec::<String>::new(), "{}", src.display());
        assert!(with_times(root) == before, "the check changed the mods folder");
        (before, r.writes.expect("the check looked at it").map_err(|e| anyhow!(e)))
    }

    /// An install went in: what it changed is what the check said, no file more and none less. An archive that is `replaced`
    /// was written again.
    fn as_told(root: &Path, (before, w): Told) -> Vec<String> {
        let w = w.unwrap();
        let after = with_times(root);
        let mut lists = vec!["vicerpf/lock", "vicerpf/mods.json", "vicerpf/loose.json"];
        let signed = format!("rpf/{}", modpack::SIGNED);
        lists.push(&signed);
        // (what a command that did not finish left is cleared by every command)
        let half = |f: &str| !f.contains("/packages/") && (f.ends_with(".partial") || modpack::aside_of(f).is_some());
        let real: BTreeSet<&String> = before.keys().chain(after.keys()).filter(|f| before.get(*f) != after.get(*f) && !lists.contains(&f.as_str()) && !half(f)).collect();
        let mut said: BTreeSet<String> = w.iter().filter_map(|w| w.from.clone()).collect();
        for w in &w {
            let (b, a) = (before.get(&w.path), after.get(&w.path));
            let right = match w.change {
                "new" => a.is_some() && (b.is_none() || said.contains(&w.path)),
                "replaced" => b.is_some() && a.is_some() && (b != a || !w.path.starts_with("rpf/")),
                "removed" => b.is_some() && a.is_none(),
                "moved" => b.is_none() && a.is_some() && a.map(|x| &x.0) == before.get(w.from.as_ref().unwrap()).map(|x| &x.0),
                _ => false,
            };
            assert!(right, "{w:?} is not what the install did");
            said.insert(w.path.clone());
        }
        let missed: Vec<_> = real.into_iter().filter(|f| !said.contains(*f)).collect();
        assert!(missed.is_empty(), "the check did not say {missed:?}, only {w:#?}");
        w.iter().map(|w| format!("{} {}", w.change, w.path)).collect()
    }

    /// Installs `src`, which writes what the check said. Gives that.
    fn goes(ctx: &Ctx, g: &Path, root: &Path, src: &Path) -> Vec<String> {
        let told = told(ctx, g, root, src);
        install_from(ctx, g, root, src, false).unwrap_or_else(|e| panic!("{}: {e:#}", src.display()));
        as_told(root, told)
    }

    /// The same without the mod's own package.
    fn outside(all: Vec<String>) -> Vec<String> {
        all.into_iter().filter(|w| !w.contains(" vicerpf/packages/")).collect()
    }

    /// A mod in an empty mods folder, a second one on the same archive, a new version with other files, and one that is off.
    #[test]
    fn the_check_lists_what_a_plain_install_writes() {
        let (ctx, dir) = (json_ctx(crate::modpack::tests::ctx()), scratch("plain"));
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let one = a_mod(&dir, "one", &[("a.rpf/hello.txt", b"one"), ("b.rpf/new.txt", b"one"), ("stream/x.dat", &a_stream(1, 16)), ("stream/y.dat", &a_stream(1, 16))]);
        let said = goes(&ctx, &g, &root, &one);
        assert!(root.join("loose/one/stream/x.dat").is_file());
        assert_eq!(said, [
            "new loose/one/stream/x.dat", "new loose/one/stream/y.dat", "new rpf/a.rpf", "new rpf/b.rpf", "new vicerpf/packages/one/a.rpf/hello.txt",
            "new vicerpf/packages/one/b.rpf/new.txt", "new vicerpf/packages/one/stream/x.dat", "new vicerpf/packages/one/stream/y.dat", "new vicerpf/packages/one/vicerpf-mod.json",
        ]);
        // only the archive it goes into, and a streamed file of the first mod that was deleted by hand
        std::fs::remove_file(root.join("loose/one/stream/y.dat")).unwrap();
        let two = a_mod(&dir, "two", &[("a.rpf/w.xml", b"<w>2</w>")]);
        assert_eq!(goes(&ctx, &g, &root, &two), ["new loose/one/stream/y.dat", "replaced rpf/a.rpf", "new vicerpf/packages/two/a.rpf/w.xml", "new vicerpf/packages/two/vicerpf-mod.json"]);
        // the streamed files of a mod that is not installed any more, and of one that has fewer now. The person's own stays
        let list = root.join("vicerpf/loose.json");
        let mut ours = read_json(&list).unwrap();
        ours["gone"] = json!(["z.dat"]);
        ours["one"].as_array_mut().unwrap().push(json!("old.dat"));
        write_json(&list, &ours).unwrap();
        std::fs::create_dir_all(root.join("loose/gone/stream")).unwrap();
        for f in ["gone/stream/z.dat", "gone/stream/my.dat", "one/stream/old.dat"] {
            std::fs::write(root.join("loose").join(f), a_stream(3, 16)).unwrap();
        }
        assert_eq!(outside(goes(&ctx, &g, &root, &two)), ["removed loose/gone/stream/z.dat", "removed loose/one/stream/old.dat", "replaced rpf/a.rpf"]);
        assert!(root.join("loose/gone/stream/my.dat").is_file());
        // the new version has nothing for `b.rpf` any more
        std::fs::remove_dir_all(&one).unwrap();
        let one = a_mod(&dir, "one", &[("a.rpf/hello.txt", b"one, again"), ("stream/x.dat", &a_stream(2, 16))]);
        assert_eq!(goes(&ctx, &g, &root, &one), [
            "replaced loose/one/stream/x.dat", "removed loose/one/stream/y.dat", "replaced rpf/a.rpf", "removed rpf/b.rpf", "replaced vicerpf/packages/one/a.rpf/hello.txt",
            "removed vicerpf/packages/one/b.rpf/new.txt", "replaced vicerpf/packages/one/stream/x.dat", "removed vicerpf/packages/one/stream/y.dat", "replaced vicerpf/packages/one/vicerpf-mod.json",
        ]);
        // an archive that is gone: then all of them are built
        goes(&ctx, &g, &root, &a_mod(&dir, "three", &[("b.rpf/new.txt", b"three")]));
        std::fs::remove_file(root.join("rpf/b.rpf")).unwrap();
        let four = a_mod(&dir, "four", &[("a.rpf/four.txt", b"four")]);
        assert_eq!(outside(goes(&ctx, &g, &root, &four)), ["replaced rpf/a.rpf", "new rpf/b.rpf"]);
        // one that is off: its copy goes
        off::turn_off(&ctx, &g, &root, "four", None).unwrap();
        let said = goes(&ctx, &g, &root, &four);
        assert!(said.contains(&"removed vicerpf/off/four/a.rpf/four.txt".into()) && said.contains(&"new vicerpf/packages/four/a.rpf/four.txt".into()), "{said:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An archive of the person's own is kept under another name; a zip and another tool's package are as the folder made of them.
    #[test]
    fn the_check_lists_a_kept_archive_a_zip_and_another_tools_package() {
        let _one = one_temp();
        let (ctx, dir) = (json_ctx(crate::modpack::tests::ctx()), scratch("other"));
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        std::fs::create_dir_all(root.join("rpf")).unwrap();
        std::fs::write(root.join("rpf/a.rpf"), b"my own").unwrap();
        let zip = dir.join("zipped.zip");
        a_zip(&zip, &[("data/a.rpf/hello.txt", b"zip"), ("data/vicerpf-mod.json", br#"{"name":"zipped","build":"1.0.2.1","files":["a.rpf/hello.txt"]}"#)]);
        assert_eq!(goes(&ctx, &g, &root, &zip), ["new rpf/a.rpf", "moved rpf/a.rpf.kept", "new vicerpf/packages/zipped/a.rpf/hello.txt", "new vicerpf/packages/zipped/vicerpf-mod.json"]);
        assert_eq!(std::fs::read(root.join("rpf/a.rpf.kept")).unwrap(), b"my own");
        // forge9's, in a mods folder of its own: the mod above changed the file this one is made for
        let root = dir.join("mods-two");
        let pkg = dir.join("pkg");
        std::fs::create_dir_all(&pkg).unwrap();
        let a = vicerpf_core::rpf::Archive::open(&ctx.exe, &g.join("a.rpf")).unwrap();
        let hello = a.entries.iter().position(|e| e.name == vicerpf_core::hash::name64("hello.txt")).unwrap();
        let toml = format!("[mod]\nname = \"forged\"\ntarget_archive = \"a.rpf\"\n[[patch]]\npath = \"{hello}\"\nbase_sha256 = \"2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824\"\n[[patch.op]]\ntype = \"text\"\nfind = \"hello\"\nreplace = \"hello there\"\n");
        std::fs::write(pkg.join("mod.toml"), toml).unwrap();
        let said = goes(&ctx, &g, &root, &pkg);
        assert_eq!(said[0], "new rpf/a.rpf");
        assert!(said[1..].iter().all(|w| w.starts_with("new vicerpf/packages/forged/")), "{said:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Files of `levels.rpf` go into copies in `script.rpf`, and into the whole archive when the game's lists name the copied
    /// one twice. A second mod changes which way the first one goes.
    #[test]
    fn the_check_lists_what_a_level_change_writes() {
        let dir = scratch("level");
        let (ctx, g) = level_game(&dir);
        let (ctx, root) = (json_ctx(ctx), dir.join("mods"));
        let small = a_level_mod(&dir, "small", &[PROPS], "hello.txt", "small");
        assert_eq!(outside(goes(&ctx, &g, &root, &small)), ["new rpf/common.rpf", "new rpf/script.rpf"]);
        // the same copy again, and one more that has to go into the whole archive
        assert_eq!(outside(goes(&ctx, &g, &root, &a_level_mod(&dir, "same", &[PROPS], "keep.txt", "same"))), ["replaced rpf/common.rpf", "replaced rpf/script.rpf"]);
        assert_eq!(outside(goes(&ctx, &g, &root, &a_level_mod(&dir, "whole", &[TWICE], "hello.txt", "whole"))), ["new rpf/levels.rpf"]);
        // one of each
        goes(&ctx, &g, &root, &a_level_mod(&dir, "both", &[PROPS, TWICE], "w.xml", "<w/>"));
        // a mod with a file of the copy's own name: nothing goes in as a copy any more, and no list has to name one
        let copy = format!("script.rpf/{}", modpack::copy_path(PROPS));
        let bytes = std::fs::read(dir.join("x.rpf")).unwrap();
        let said = told(&ctx, &g, &root, &a_mod(&dir, "name", &[(&copy, &bytes)]));
        install(&ctx, &g, &root, &dir.join("src-name"), false).unwrap();
        assert_eq!(outside(as_told(&root, said)), ["removed rpf/common.rpf", "replaced rpf/levels.rpf", "replaced rpf/script.rpf"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `a_car_mod` without its model, which is not a real one.
    fn a_car(dir: &Path, name: &str) -> PathBuf {
        let m = a_car_mod(dir, name);
        std::fs::remove_dir_all(m.join("stream")).unwrap();
        let mut of = read_json(&m.join(MANIFEST)).unwrap();
        of["files"].as_array_mut().unwrap().retain(|f| !f.as_str().unwrap().starts_with("stream/"));
        write_json(&m.join(MANIFEST), &of).unwrap();
        m
    }

    /// A car goes into a copy of the car lists, or into `packs.rpf` when the change set names those twice or not at all.
    #[test]
    fn the_check_lists_what_a_car_writes() {
        for (lines, first) in [(1, &["new rpf/common.rpf", "new rpf/data.rpf", "new rpf/script.rpf"][..]), (2, &["new rpf/data.rpf", "new rpf/packs.rpf"]), (0, &["new rpf/data.rpf", "new rpf/packs.rpf"])] {
            let dir = scratch(&format!("car{lines}"));
            let (ctx, g) = small_game(&dir, lines);
            let (ctx, root) = (json_ctx(ctx), dir.join("mods"));
            let archives = |all: Vec<String>| all.into_iter().filter(|w| w.contains(" rpf/")).collect::<Vec<_>>();
            assert_eq!(archives(goes(&ctx, &g, &root, &a_car(&dir, "vrone"))), first, "{lines}");
            let again: Vec<String> = first.iter().map(|w| w.replace("new ", "replaced ")).collect();
            assert_eq!(archives(goes(&ctx, &g, &root, &a_car(&dir, "vrtwo"))), again, "{lines}");
            // a mod in another archive leaves them alone
            assert_eq!(archives(goes(&ctx, &g, &root, &a_mod(&dir, "plain", &[("a.rpf/hello.txt", b"x")]))), ["new rpf/a.rpf"], "{lines}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// The pack of new people or of a place goes in with its mod, is replaced with it, and goes when the new version has none.
    #[test]
    fn the_check_lists_the_pack_of_people_and_of_a_place() {
        for at in own::PLACES {
            let (ctx, dir) = (json_ctx(crate::modpack::tests::ctx()), scratch("pack"));
            let (g, root) = (game(&ctx, &dir), dir.join("mods"));
            let v = |n: &str, pack: &[u8]| with_its_pack(&dir.join(n), "place", at, pack, &[("a.rpf/hello.txt", n.as_bytes())]);
            assert_eq!(outside(goes(&ctx, &g, &root, &v("v1", b"pack 1"))), ["new rpf/a.rpf", &format!("new {at}")]);
            assert_eq!(outside(goes(&ctx, &g, &root, &v("v2", b"pack 2, longer"))), ["replaced rpf/a.rpf", &format!("replaced {at}")]);
            // the same pack stays as it is
            assert_eq!(outside(goes(&ctx, &g, &root, &v("v3", b"pack 2, longer"))), ["replaced rpf/a.rpf"]);
            let bare = a_mod(&dir, "place", &[("a.rpf/hello.txt", b"no pack")]);
            assert_eq!(outside(goes(&ctx, &g, &root, &bare)), ["replaced rpf/a.rpf", &format!("removed {at}")]);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// The JSON has the list, or null and why.
    #[test]
    fn the_json_has_the_list_or_says_why_not() {
        let (ctx, dir) = (json_ctx(crate::modpack::tests::ctx()), scratch("json"));
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let one = a_mod(&dir, "one", &[("a.rpf/hello.txt", b"one")]);
        let says = |src: &Path, mods: Option<&Path>| {
            let mut out = Vec::new();
            modpack::check_to(&ctx, &g, src, mods, &mut out).unwrap();
            let v: Value = serde_json::from_slice(&out).unwrap();
            (v["writes"].clone(), v["writes_unknown"].clone())
        };
        std::fs::create_dir_all(root.join("rpf")).unwrap();
        std::fs::write(root.join("rpf/a.rpf"), b"my own").unwrap();
        assert_eq!(says(&one, Some(&root)), (json!([
            { "path": "rpf/a.rpf", "change": "new" },
            { "path": "rpf/a.rpf.kept", "change": "moved", "from": "rpf/a.rpf" },
            { "path": "vicerpf/packages/one/a.rpf/hello.txt", "change": "new" },
            { "path": "vicerpf/packages/one/vicerpf-mod.json", "change": "new" },
        ]), Value::Null));
        let unknown = |src: &Path, mods: Option<&Path>, why: &str| {
            let (list, said) = says(src, mods);
            assert!(list.is_null() && said.as_str().is_some_and(|s| s.contains(why)), "{list} {said}, not {why}");
        };
        unknown(&one, None, "--mods");
        unknown(&a_mod(&dir, "bad", &[("a.rpf/w.xml.patch.json", b"{")]), Some(&root), "errors");
        // a change that stopped half way, and a list of streamed files that is broken
        install(&ctx, &g, &root, &one, false).unwrap();
        let list = root.join("vicerpf/mods.json");
        let was = read_json(&list).unwrap();
        let mut half = was.clone();
        half["undo"] = json!([["a.rpf", true]]);
        write_json(&list, &half).unwrap();
        unknown(&one, Some(&root), "did not finish");
        write_json(&list, &was).unwrap();
        assert!(says(&one, Some(&root)).0.is_array());
        // an old copy that an upgrade could not remove stops the next install while it is there
        let old = root.join("vicerpf/packages/one~old");
        std::fs::create_dir_all(&old).unwrap();
        unknown(&one, Some(&root), "mod list");
        std::fs::remove_dir_all(&old).unwrap();
        assert!(says(&one, Some(&root)).0.is_array());
        std::fs::write(root.join("vicerpf/loose.json"), b"[").unwrap();
        unknown(&one, Some(&root), "loose.json can't be read");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
