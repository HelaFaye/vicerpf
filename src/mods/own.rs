//! The pack that comes with a mod: an archive of new peds or of a place, which goes in the mods folder as it is. A mod has
//! it in the folder `own`, in the mod folder or beside it (`package\` and `own\`). It goes in, is replaced and goes out
//! with its mod, in the same change (`State::packs`).

use super::*;

/// The places in a mods folder that the pack of a mod may have: peds and converted maps have one.
pub(crate) const PLACES: [&str; 2] = ["rpf/pack/q/q.rpf", crate::mapmod::IN_MODS];

/// The pack found with a mod.
#[derive(Debug)]
pub(crate) struct Pack {
    /// where it goes in the mods folder
    pub at: &'static str,
    pub file: PathBuf,
    pub hash: String,
}

/// The place `at` below `rpf`.
fn rel(at: &str) -> String {
    at.trim_start_matches("rpf/").to_string()
}

/// The SHA-256 of a file, which can be big.
pub(crate) fn hash_of(p: &Path) -> Result<String> {
    let mut from = std::fs::File::open(p).with_context(|| format!("reading {}", p.display()))?;
    hashed(&mut from, &mut std::io::sink()).with_context(|| format!("reading {}", p.display()))
}

/// Copies `from` to `to`, and gives the SHA-256 of what was copied.
fn hashed(from: &mut impl std::io::Read, to: &mut impl Write) -> std::io::Result<String> {
    use sha2::Digest;
    let (mut sum, mut some) = (sha2::Sha256::new(), vec![0; 1 << 20]);
    loop {
        let n = match from.read(&mut some) {
            Ok(0) => return Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            n => n?,
        };
        sum.update(&some[..n]);
        to.write_all(&some[..n])?;
    }
}

/// Copies the pack `from` to the new file `to`: an error when it is not the one with the SHA-256 `hash` any more.
pub(super) fn copy(from: &Path, to: &Path, hash: &str) -> Result<()> {
    let mut f = std::fs::File::open(from).with_context(|| format!("reading {}", from.display()))?;
    std::fs::create_dir_all(to.parent().unwrap()).with_context(|| format!("making {}", to.parent().unwrap().display()))?;
    let mut out = new_file(to).with_context(|| format!("writing {}", to.display()))?;
    let got = hashed(&mut f, &mut out).with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
    ensure!(got == hash, "{} changed while it was read: run this again", from.display());
    Ok(())
}

/// The pack a manifest says its mod was made with.
fn asked(m: &Value) -> Option<String> {
    m.get("pack").filter(|p| !p.is_null()).map(|p| p.as_str().unwrap_or_default().to_ascii_lowercase())
}

/// Whether the folder beside the mod folder `src` belongs to the mod too. `name`: what `package_in` gave, for a mod in a zip.
/// A mod at the top of a zip has nothing beside it, and of folders on the disk only one named `package` does: the
/// folder beside another one is the person's own.
pub(crate) fn beside(src: &Path, name: Option<(&str, &str)>) -> bool {
    match name {
        Some((_, "zip")) => src.ends_with("data"),
        Some(_) => true,
        None => std::path::absolute(src).is_ok_and(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("package"))),
    }
}

/// The pack in the folder `own` of the mod folder `src` or, when `beside`, in the one beside it.
pub(crate) fn find(src: &Path, beside: bool) -> Result<Option<Pack>> {
    let src = std::path::absolute(src)?;
    let up = src.parent().filter(|_| beside).map(|p| p.join("own")).filter(|o| *o != src);
    let mut all: Vec<(&'static str, PathBuf)> = Vec::new();
    for own in [Some(src.join("own")), up].into_iter().flatten() {
        let dir = own.join("rpf");
        if !dir.is_dir() {
            continue;
        }
        own_file(&own)?;
        own_file(&dir)?;
        let (files, links) = modpack::files_and_links(&dir)?;
        links.iter().try_for_each(|l| own_file(l))?;
        for (f, p) in files {
            if SYSTEM_FILES.iter().any(|s| f.rsplit('/').next().unwrap_or(&f).eq_ignore_ascii_case(s)) {
                continue;
            }
            let at = PLACES.into_iter().find(|at| rel(at).eq_ignore_ascii_case(&f));
            all.push((at.with_context(|| format!("{}: a mod's own pack goes in own/{} or own/{}, and vicerpf puts in no other file of own/rpf. Tell the mod's author", p.display(), PLACES[0], PLACES[1]))?, p));
        }
    }
    ensure!(all.len() < 2, "there are {} packs in it, and a mod can have one: {}", all.len(), all.iter().map(|a| a.1.display().to_string()).collect::<Vec<_>>().join(", "));
    all.pop().map(|(at, file)| Ok(Pack { at, hash: hash_of(&file)?, file })).transpose()
}

/// What is wrong with the pack of the mod `m`: `found` came with it, and `there` are those in the mods folder (their places and
/// SHA-256). A mod without its pack would be listed as installed, and its peds or its place would not be in the game.
pub(crate) fn wrong(m: &Value, found: Option<&Pack>, there: &[(&'static str, String)]) -> Option<String> {
    let want = asked(m);
    match (found, &want) {
        (Some(p), Some(w)) if p.hash != *w => Some(format!("its pack {} is not the one this mod was made with: download the mod again", p.file.display())),
        (Some(_), _) => None,
        (None, Some(w)) if there.iter().any(|t| t.1 == *w) => None,
        // (a mod of an older vicerpf does not say which pack it has, and those with one had peds)
        (None, None) if there.iter().any(|t| t.0 == PLACES[0]) || m["peds"].as_array().is_none_or(Vec::is_empty) => None,
        _ => Some("its pack is missing, so its peds or its place would not be in the game. The pack is in the folder own, beside the folder package: install the whole zip, or the folder that has both".into()),
    }
}

/// Without the warnings `mod_files` has for a pack in the mod folder: it is no file of the manifest.
pub(crate) fn not_the_pack(warnings: &mut Vec<String>) {
    warnings.retain(|w| !PLACES.iter().any(|at| w.get(..at.len() + 5).is_some_and(|s| s.eq_ignore_ascii_case(&format!("own/{at}:")))));
}

/// The pack in the mods folder `root` that came with the installed mod `name`, and its place there. One that somebody else put
/// there is not it.
pub(crate) fn came_with(root: &Path, name: &str) -> Result<Option<(PathBuf, &'static str)>> {
    let st = State::load(root)?;
    let Some(hash) = st.position(name).and_then(|i| asked(&st.mods[i])) else { return Ok(None) };
    Ok(there(root)?.into_iter().find(|t| t.1 == hash).map(|(at, _)| (root.join(at), at)))
}

/// Whether another installed mod has the pack that came with the mod `name`, which can be off.
pub(crate) fn shared(root: &Path, name: &str) -> Result<bool> {
    let st = State::load(root)?;
    let its = st.every().into_iter().map(|(m, _)| m).find(|m| State::name(m).eq_ignore_ascii_case(name));
    Ok(its.is_some_and(|m| asked(&m).is_some_and(|h| st.whose(&h, State::name(&m)).is_some())))
}

/// The packs in the mods folder `root`: the place and the SHA-256 of each.
fn there(root: &Path) -> Result<Vec<(&'static str, String)>> {
    PLACES.into_iter().filter(|at| root.join(at).is_file()).map(|at| Ok((at, hash_of(&root.join(at))?))).collect()
}

impl State {
    /// The installed mod, not `name`, that came with a pack of this SHA-256.
    fn whose(&self, hash: &str, name: &str) -> Option<&str> {
        self.mods.iter().filter(|m| asked(m).is_some_and(|h| h == hash)).map(State::name).find(|n| *n != name)
    }

    /// What a change does to the packs when it installs the mod `m`, which `found` came with and which replaces `old`. An error
    /// says why it can't be. `on`: the mod was off, and one without its pack is only said (in `notes`).
    pub(super) fn packs_for(&self, m: &Value, found: Option<&Pack>, old: Option<&Value>, on: bool, notes: &mut Vec<String>) -> Result<Vec<Change>> {
        let had = old.and_then(asked);
        if found.is_none() && had.is_none() && wrong(m, None, &[]).is_none() {
            return Ok(Vec::new());
        }
        let (name, there) = (State::name(m), there(&self.root)?);
        if let Some(why) = wrong(m, found, &there) {
            ensure!(on, why);
            note(notes, format!("{name}: {why}"), "warning: ");
        }
        let mut all: Vec<Change> = Vec::new();
        for (at, hash) in &there {
            // the old version's, in a place where the new one has none
            let its = had.as_ref() == Some(hash) && asked(m).as_ref() != Some(hash);
            if its && found.is_none_or(|p| p.at != *at) && self.whose(hash, name).is_none() {
                all.push((rel(at), None));
            }
        }
        let Some(p) = found else { return Ok(all) };
        if let Some((_, hash)) = there.iter().find(|t| t.0 == p.at) {
            if let Some(other) = self.whose(hash, name) {
                bail!("{other} has its pack in the same place, so only one of them can be in the game. Uninstall {other} first");
            }
            if *hash == p.hash {
                return Ok(all);
            }
            ensure!(had.as_ref() == Some(hash), "{} is there and is not from an installed mod. Move it away first", self.root.join(p.at).display());
        }
        all.push((rel(p.at), Some((p.file.clone(), p.hash.clone()))));
        Ok(all)
    }

    /// The pack of the mod `m`, which goes out: none when another installed mod has the same one.
    pub(super) fn packs_of(&self, m: &Value) -> Result<Vec<Change>> {
        let Some(hash) = asked(m).filter(|h| self.whose(h, State::name(m)).is_none()) else { return Ok(Vec::new()) };
        Ok(there(&self.root)?.into_iter().filter(|t| t.1 == hash).map(|t| (rel(t.0), None)).collect())
    }

    /// What `mod list` says of the installed mods whose pack is not there. The packs can be big, so it only reads them when
    /// there are fewer than the mods came with.
    pub(super) fn packs_gone(&self) -> Vec<String> {
        let mut here: Vec<_> = PLACES.into_iter().filter(|at| self.root.join(at).is_file()).map(|at| (at, String::new())).collect();
        let fewer = here.len() < self.mods.iter().filter_map(asked).collect::<std::collections::BTreeSet<_>>().len();
        if fewer {
            let Ok(read) = there(&self.root) else { return Vec::new() };
            here = read;
        }
        let gone = self.mods.iter().filter(|m| (fewer || asked(m).is_none()) && wrong(m, None, &here).is_some()).map(State::name);
        gone.map(|n| format!("the pack of {n} is not in {}, so its peds or its place are not in the game: install the mod again", self.root.join("rpf").join("pack").display())).collect()
    }
}

/// A pack that a change puts in or takes out: its path below `rpf`, and the new file with its SHA-256.
pub(super) type Change = (String, Option<(PathBuf, String)>);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::tests::{a_mod, a_stream, a_zip, game, link, one_temp, snapshot, with_its_pack};

    const Q: &str = PLACES[0];
    const V: &str = PLACES[1];

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vicerpf-own-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// The manifest of the mod folder `package`, changed by `with`.
    fn change(package: &Path, with: impl FnOnce(&mut Value)) {
        let mut m = read_json(&package.join(MANIFEST)).unwrap();
        with(&mut m);
        write_json(&package.join(MANIFEST), &m).unwrap();
    }

    /// `mod install` and `mod check --mods` both refuse `src` with `why`, and nothing in the mods folder changed.
    fn refused(ctx: &Ctx, g: &Path, root: &Path, src: &Path, why: &str) {
        let before = snapshot(root);
        let e = format!("{:#}", install_from(ctx, g, root, src, false).err().unwrap_or_else(|| panic!("{} was installed, not refused: {why}", src.display())));
        assert!(e.contains(why), "{e}");
        assert!(snapshot(root) == before || before.is_empty() && !root.join("rpf").exists(), "{why}: {:?}", snapshot(root).iter().map(|f| &f.0).collect::<Vec<_>>());
        let says = modpack::check_report(ctx, g, src, Some(root)).unwrap().1.errors;
        assert!(says.iter().any(|e| e.contains(why)), "the check says {says:?}, not {why}");
    }

    /// `mod check` finds nothing wrong with `src`, with the mods folder and without, and it goes in.
    fn goes_in(ctx: &Ctx, g: &Path, root: &Path, src: &Path) -> Installed {
        for mods in [None, Some(root)] {
            let r = modpack::check_report(ctx, g, src, mods).unwrap().1;
            assert!(r.errors.is_empty(), "{}: {:?}", src.display(), r.errors);
            assert!(!r.warnings.iter().any(|w| w.contains("own/rpf")), "{:?}", r.warnings);
        }
        let done = install_from(ctx, g, root, src, false).unwrap();
        assert!(!done.notes.iter().any(|n| n.contains("own/rpf")), "{:?}", done.notes);
        done
    }

    const HELLO: &[(&str, &[u8])] = &[("a.rpf/hello.txt", b"new")];

    /// Each way a mod's pack can be missing or wrong is refused, by the check too, and nothing is installed.
    #[test]
    fn a_mod_without_its_right_pack_is_refused() {
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("refused");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        install(&ctx, &g, &root, &a_mod(&dir, "plain", &[("a.rpf/w.xml", b"<x/>")]), false).unwrap();
        let made = || with_its_pack(&dir.join("made"), "peds", Q, b"the pack", HELLO);
        let own = dir.join("made/own");
        let no = |why: &str, src: &Path| {
            refused(&ctx, &g, &root, src, why);
            // the check says it without a mods folder too
            let says = modpack::check_report(&ctx, &g, src, None).unwrap().1.errors;
            assert!(says.iter().any(|e| e.contains(why)), "without a mods folder the check says {says:?}, not {why}");
        };

        let src = made();
        std::fs::write(own.join(Q), b"another pack").unwrap();
        no("is not the one this mod was made with", &src);

        let src = made();
        std::fs::remove_dir_all(&own).unwrap();
        no("its pack is missing", &src);
        // the same for peds of an older vicerpf, which do not say which pack they have
        change(&src, |m| {
            m.as_object_mut().unwrap().remove("pack");
            m["peds"] = json!([{ "name": "anna", "from": "x", "own": true }]);
        });
        no("its pack is missing", &src);

        // a pack value that is no SHA-256 is not a mod without a pack
        for odd in [json!(""), json!(1), json!("0".repeat(64))] {
            let src = made();
            change(&src, |m| m["pack"] = odd);
            no("is not the one this mod was made with", &src);
        }

        let src = made();
        std::fs::create_dir_all(own.join(V).parent().unwrap()).unwrap();
        std::fs::write(own.join(V), b"the pack").unwrap();
        no("there are 2 packs in it", &src);
        // one of them in the mod folder, the other beside it
        let src = made();
        std::fs::create_dir_all(src.join("own").join(Q).parent().unwrap()).unwrap();
        std::fs::write(src.join("own").join(Q), b"the pack").unwrap();
        no("there are 2 packs in it", &src);

        for other in ["rpf/pack/q/more.rpf", "rpf/common.rpf", "rpf/pack/q.rpf"] {
            let src = made();
            std::fs::write(own.join(other), b"x").unwrap();
            no("puts in no other file of own/rpf", &src);
        }

        // a pack that is a link is somebody's other folder
        for (n, folder) in ["rpf", "rpf/pack/q"].into_iter().enumerate() {
            let (src, at, other) = (made(), own.join(folder), dir.join(format!("else{n}")));
            std::fs::rename(&at, &other).unwrap();
            link(&other, &at);
            no("link", &src);
            std::fs::remove_dir(&at).or_else(|_| std::fs::remove_file(&at)).unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The place of a pack in the mods folder: another mod's pack and a file nobody knows are left alone, and the mod is refused.
    #[test]
    fn a_pack_takes_no_other_files_place() {
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("place");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let one = with_its_pack(&dir.join("one"), "one", V, b"pack one", HELLO);
        let two = with_its_pack(&dir.join("two"), "two", V, b"pack two", &[("a.rpf/w.xml", b"<x/>")]);
        let at = root.join(V);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, b"by hand").unwrap();
        refused(&ctx, &g, &root, &one, "is not from an installed mod");
        std::fs::remove_file(&at).unwrap();

        goes_in(&ctx, &g, &root, &one);
        refused(&ctx, &g, &root, &two, "one has its pack in the same place");
        // its own next version is no other mod
        let big = with_its_pack(&dir.join("big"), "one", V, b"pack big", HELLO);
        let (st, m, its) = (State::load(&root).unwrap(), read_json(&big.join(MANIFEST)).unwrap(), find(&big, true).unwrap());
        // one file is replaced: that is one change, not one out and one in
        assert_eq!(st.packs_for(&m, its.as_ref(), st.mods.first(), false, &mut Vec::new()).unwrap().len(), 1);
        goes_in(&ctx, &g, &root, &big);
        assert_eq!(std::fs::read(&at).unwrap(), b"pack big");
        // an upgrade of the mod itself, over a pack somebody changed since
        std::fs::write(&at, b"by hand").unwrap();
        let next = with_its_pack(&dir.join("next"), "one", V, b"pack next", HELLO);
        refused(&ctx, &g, &root, &next, "is not from an installed mod");
        // and that one stays when the mod goes
        uninstall(&ctx, &g, &root, "one").unwrap();
        assert_eq!(std::fs::read(&at).unwrap(), b"by hand");
        // the pack that was copied by hand before the mod is installed, as older versions said, is taken as its own
        std::fs::write(&at, b"pack two").unwrap();
        goes_in(&ctx, &g, &root, &two);
        uninstall(&ctx, &g, &root, "two").unwrap();
        assert!(!root.join("rpf/pack").exists());
        // so is one that is there without the folder own
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, b"pack two").unwrap();
        std::fs::remove_dir_all(dir.join("two/own")).unwrap();
        // (installed again too)
        for _ in 0..2 {
            install(&ctx, &g, &root, &two, false).unwrap();
            assert_eq!(std::fs::read(&at).unwrap(), b"pack two");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The pack's folder in the mods folder leads into the game: the pack is not put among the game's files.
    #[test]
    fn a_pack_never_goes_into_the_game() {
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("ingame");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let src = with_its_pack(&dir.join("made"), "peds", Q, b"pack", HELLO);
        let (theirs, pack) = (g.join("pack"), root.join("rpf/pack"));
        std::fs::create_dir_all(theirs.join("q")).unwrap();
        link(&theirs, &pack);
        let e = format!("{:#}", install_from(&ctx, &g, &root, &src, false).err().unwrap());
        assert!(e.contains("the output folder is the game's"), "{e}");
        assert!(State::load(&root).unwrap().mods.is_empty());
        assert_eq!(std::fs::read_dir(theirs.join("q")).unwrap().count(), 0);
        std::fs::remove_dir(&pack).or_else(|_| std::fs::remove_file(&pack)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A mod of an older vicerpf does not say which pack it has. The one it came with is written down, so it goes with the mod.
    #[test]
    fn an_older_mods_pack_goes_with_it_too() {
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("older");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let src = with_its_pack(&dir.join("made"), "peds", Q, b"pack", HELLO);
        change(&src, |m| {
            m.as_object_mut().unwrap().remove("pack");
            m["peds"] = json!([{ "name": "anna", "from": "x", "own": true }]);
        });
        // as those versions said it: the pack is copied by hand, and the mod folder is installed alone
        std::fs::create_dir_all(root.join(Q).parent().unwrap()).unwrap();
        std::fs::write(root.join(Q), b"pack").unwrap();
        std::fs::rename(dir.join("made/own"), dir.join("made/away")).unwrap();
        install(&ctx, &g, &root, &src, false).unwrap();
        std::fs::rename(dir.join("made/away"), dir.join("made/own")).unwrap();
        goes_in(&ctx, &g, &root, &src);
        assert_eq!(came_with(&root, "PEDS").unwrap(), Some((root.join(Q), Q)));
        assert!(!shared(&root, "peds").unwrap());
        // the mod's own copy of the manifest says it like the list does
        assert_eq!(read_json(&root.join("vicerpf/packages/peds").join(MANIFEST)).unwrap()["pack"], json!(sha256(b"pack")));
        uninstall(&ctx, &g, &root, "peds").unwrap();
        assert!(!root.join("rpf/pack").exists());
        // the copy is what the hash was made of, or the change ends there
        let e = copy(&dir.join("made/own").join(Q), &dir.join("to"), &"0".repeat(64)).unwrap_err().to_string();
        assert!(e.contains("changed while it was read"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The check says what an install would stop at in the mods folder, for a mod without a pack too: here a folder of the person's own.
    #[test]
    fn a_folder_of_your_own_in_loose_is_said_by_the_check() {
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("loose");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        install(&ctx, &g, &root, &a_mod(&dir, "plain", &[("a.rpf/w.xml", b"<x/>")]), false).unwrap();
        let mine = root.join("loose/models/stream/mine.zft");
        std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
        std::fs::write(&mine, b"mine").unwrap();
        let src = a_mod(&dir, "models", &[("stream/x.zft", &a_stream(1, 16))]);
        refused(&ctx, &g, &root, &src, "is there and not from vicerpf. Move that folder away first");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// With `rpf` a link into the game folder an uninstall removes nothing there: the mod's pack is named with its archives, to delete by hand.
    #[test]
    fn a_pack_left_behind_a_link_is_named() {
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("behind");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        install(&ctx, &g, &root, &a_mod(&dir, "plain", &[("b.rpf/new.txt", b"new")]), false).unwrap();
        install(&ctx, &g, &root, &with_its_pack(&dir.join("made"), "peds", Q, b"pack", HELLO), false).unwrap();
        std::fs::rename(root.join("rpf"), g.join("moved")).unwrap();
        link(&g.join("moved"), &root.join("rpf"));
        let notes = uninstall(&ctx, &g, &root, "peds").unwrap();
        let its = [rel(Q), "a.rpf".into()].map(|f| root.join("rpf").join(f).display().to_string());
        assert!(notes.iter().any(|n| n.contains("left as they are: ") && its.iter().all(|f| n.contains(f))), "{notes:?}");
        assert_eq!(std::fs::read(g.join("moved").join(rel(Q))).unwrap(), b"pack");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Two mods with one pack: it stays until the last of them goes.
    #[test]
    fn a_pack_two_mods_have_stays_with_the_last() {
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("shared");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let one = with_its_pack(&dir.join("one"), "one", Q, b"pack", HELLO);
        let two = with_its_pack(&dir.join("two"), "two", Q, b"pack", &[("a.rpf/w.xml", b"<x/>")]);
        install(&ctx, &g, &root, &one, false).unwrap();
        // the second has the pack only by the first, so it can't go in beside it
        refused(&ctx, &g, &root, &two, "one has its pack in the same place");
        std::fs::remove_dir_all(dir.join("two/own")).unwrap();
        install(&ctx, &g, &root, &two, false).unwrap();
        // the first gets another pack, in the other place
        install(&ctx, &g, &root, &with_its_pack(&dir.join("one"), "one", V, b"next", HELLO), false).unwrap();
        assert_eq!([Q, V].map(|at| std::fs::read(root.join(at)).unwrap()), [b"pack".to_vec(), b"next".to_vec()]);
        std::fs::remove_dir_all(dir.join("one/own")).unwrap();
        change(&one, |m| m["pack"] = json!(sha256(b"pack")));
        install(&ctx, &g, &root, &one, false).unwrap();
        assert!(!root.join(V).exists());
        uninstall(&ctx, &g, &root, "one").unwrap();
        assert_eq!(std::fs::read(root.join(Q)).unwrap(), b"pack");
        uninstall(&ctx, &g, &root, "two").unwrap();
        assert!(!root.join("rpf/pack").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A zip with a pack goes in whole, whatever folder it has around the two.
    #[test]
    fn a_zip_with_a_pack_goes_in_whole() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("zips");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let man = |pack: &[u8]| serde_json::to_vec(&json!({ "name": "new", "build": "1.0.2.1", "files": ["a.rpf/hello.txt"], "pack": sha256(pack).to_ascii_uppercase() })).unwrap();
        for (i, (package, own)) in [("package/", "own/"), ("my_peds/package/", "my_peds/own/"), ("data/", "own/"), ("", "own/"), ("my_place/", "my_place/own/"), ("my_place/data/", "my_place/own/")].into_iter().enumerate() {
            for at in PLACES {
                let zip = dir.join(format!("z{i}.zip"));
                let pack = format!("pack {i} {at}");
                a_zip(&zip, &[(&format!("{package}{MANIFEST}"), &man(pack.as_bytes())), (&format!("{package}a.rpf/hello.txt"), b"hi"), (&format!("{own}{at}"), pack.as_bytes())]);
                goes_in(&ctx, &g, &root, &zip);
                assert_eq!(std::fs::read(root.join(at)).unwrap(), pack.as_bytes(), "{package}");
                uninstall(&ctx, &g, &root, "new").unwrap();
                assert!(!root.join("rpf/pack").exists(), "{package}");
            }
            // the same zip without its pack
            let zip = dir.join(format!("n{i}.zip"));
            a_zip(&zip, &[(&format!("{package}{MANIFEST}"), &man(b"pack")), (&format!("{package}a.rpf/hello.txt"), b"hi")]);
            refused(&ctx, &g, &root, &zip, "its pack is missing");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The folder `own` beside a mod folder is the mod's only when that one is named `package`: beside another it is the
    /// person's own, and other files in it are never looked at.
    #[test]
    fn another_folder_named_own_is_left_alone() {
        // beside a mod at the top of a zip is the temporary folder of the PC
        let at = |src: &str, from: &str| beside(Path::new(src), Some(("m", from)));
        assert!(!at("temp/x", "zip") && at("temp/x/data", "zip") && at("temp/x/m", "folder"));
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("theirs");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let m = a_mod(&dir, "plain", HELLO);
        std::fs::create_dir_all(dir.join("own/rpf")).unwrap();
        std::fs::write(dir.join("own/rpf/common.rpf"), b"mine").unwrap();
        goes_in(&ctx, &g, &root, &m);
        let p = with_its_pack(&dir.join("made"), "peds", Q, b"pack", &[("a.rpf/w.xml", b"<x/>")]);
        std::fs::write(dir.join("made/own/readme.txt"), b"x").unwrap();
        std::fs::write(dir.join("made/own/rpf/Thumbs.db"), b"x").unwrap();
        goes_in(&ctx, &g, &root, &p);
        assert_eq!(modpack::files(&root.join("rpf/pack")).unwrap().iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["q/q.rpf"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `mod init` writes the pack in the manifest, `mod zip` puts it in the zip, and that zip goes in whole.
    #[test]
    fn init_and_zip_take_the_pack_along() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("init");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let package = with_its_pack(&dir.join("made"), "peds", Q, b"pack one", HELLO);
        // the pack was made again, so the manifest is wrong until `mod init`
        std::fs::write(dir.join("made/own").join(Q), b"pack two").unwrap();
        let e = zip(&package, Some(&dir.join("old.zip"))).unwrap_err().to_string();
        assert!(e.contains("is not the one this mod was made with") && !dir.join("old.zip").exists(), "{e}");
        init_with(&package, json!({}), Some(&g)).unwrap();
        let m = read_json(&package.join(MANIFEST)).unwrap();
        assert_eq!((&m["pack"], &m["files"]), (&json!(sha256(b"pack two")), &json!(["a.rpf/hello.txt"])));
        let out = zip(&package, Some(&dir.join("new.zip"))).unwrap();
        goes_in(&ctx, &g, &root, &out);
        assert_eq!(std::fs::read(root.join(Q)).unwrap(), b"pack two");
        // the pack in the mod folder itself is no file of the mod
        std::fs::rename(dir.join("made/own"), package.join("own")).unwrap();
        init_with(&package, json!({}), Some(&g)).unwrap();
        assert_eq!(read_json(&package.join(MANIFEST)).unwrap()["files"], json!(["a.rpf/hello.txt"]));
        goes_in(&ctx, &g, &root, &package);
        std::fs::remove_dir_all(package.join("own")).unwrap();
        let e = zip(&package, Some(&dir.join("none.zip"))).unwrap_err().to_string();
        assert!(e.contains("its pack is missing"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A map's pack is not the one that an older mod with peds needs: that mod is refused, and `mod list` names it.
    #[test]
    fn a_maps_pack_is_not_the_one_of_older_peds() {
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("oldpeds");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        goes_in(&ctx, &g, &root, &with_its_pack(&dir.join("map"), "house", V, b"map", &[("a.rpf/w.xml", b"<x/>")]));
        let peds = with_its_pack(&dir.join("made"), "peds", Q, b"pack", HELLO);
        change(&peds, |m| {
            m.as_object_mut().unwrap().remove("pack");
            m["peds"] = json!([{ "name": "anna", "from": "x", "own": true }]);
        });
        std::fs::remove_dir_all(dir.join("made/own")).unwrap();
        refused(&ctx, &g, &root, &peds, "its pack is missing");
        std::fs::create_dir_all(root.join(Q).parent().unwrap()).unwrap();
        std::fs::write(root.join(Q), b"pack").unwrap();
        install(&ctx, &g, &root, &peds, false).unwrap();
        let gone = || State::load(&root).unwrap().packs_gone();
        assert_eq!(gone(), Vec::<String>::new());
        std::fs::remove_file(root.join(Q)).unwrap();
        assert!(gone().len() == 1 && gone()[0].starts_with("the pack of peds is not in"), "{:?}", gone());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `mod list` names an installed mod whose pack was taken away by hand.
    #[test]
    fn a_pack_that_is_gone_is_said() {
        let ctx = crate::modpack::tests::ctx();
        let dir = scratch("gone");
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let package = with_its_pack(&dir.join("made"), "peds", Q, b"pack", HELLO);
        goes_in(&ctx, &g, &root, &package);
        let gone = || State::load(&root).unwrap().packs_gone();
        assert_eq!(gone(), Vec::<String>::new());
        std::fs::remove_file(root.join(Q)).unwrap();
        assert!(gone().len() == 1 && gone()[0].starts_with("the pack of peds is not in"), "{:?}", gone());
        goes_in(&ctx, &g, &root, &package);
        assert_eq!(gone(), Vec::<String>::new());
        // with the pack of another mod there, only the mod without its own is named
        goes_in(&ctx, &g, &root, &with_its_pack(&dir.join("map"), "house", V, b"map", &[("a.rpf/w.xml", b"<x/>")]));
        assert_eq!(gone(), Vec::<String>::new());
        std::fs::remove_file(root.join(Q)).unwrap();
        assert!(gone().len() == 1 && gone()[0].starts_with("the pack of peds is not in"), "{:?}", gone());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
