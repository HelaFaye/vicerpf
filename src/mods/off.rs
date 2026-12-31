//! Installed mods that are off: vicerpf keeps their files, and no archive of the mods folder has them.
//!
//! Such a mod is not on the list (`mods.json`), so everything that reads the list takes it as not installed, an older
//! vicerpf too. Its files and its manifest are in `vicerpf/off/<name>`. A change that was stopped can leave a mod in both
//! places: the list is right then, and `tidy` removes this copy.

use super::*;

/// The fields a manifest has only while its mod is off. The mods that came before it in the load order, on or off: it goes
/// back after the last of them.
const AFTER: &str = "off_after";
/// The place in the mods folder of the pack that came with it, which is kept as `PACK` beside the manifest.
const PACK_AT: &str = "off_pack";
const PACK: &str = "~pack";

/// Takes out of `m` what only a mod that is off has.
pub(super) fn plain_manifest(m: &mut Value) {
    if let Some(m) = m.as_object_mut() {
        m.remove(AFTER);
        m.remove(PACK_AT);
    }
}

fn folder(root: &Path) -> PathBuf {
    root.join("vicerpf").join("off")
}

/// The pack of the mod `name`, which is off: the file, and its place in the mods folder.
pub(crate) fn pack_of(root: &Path, name: &str) -> Result<Option<(PathBuf, String)>> {
    let st = State::load(root)?;
    let off = st.off();
    let Some(m) = off.iter().find(|m| State::name(m).eq_ignore_ascii_case(name)) else { return Ok(None) };
    let p = st.off_dir(State::name(m)).join(PACK);
    Ok(m[PACK_AT].as_str().filter(|_| p.is_file()).map(|at| (p, at.to_string())))
}

impl State {
    pub(super) fn off_dir(&self, name: &str) -> PathBuf {
        folder(&self.root).join(name)
    }

    /// The manifests of the mods that are off. One that can't be read has its name alone: it can be removed.
    pub(super) fn off(&self) -> Vec<Value> {
        let mut all = Vec::new();
        for d in std::fs::read_dir(folder(&self.root)).into_iter().flatten().flatten() {
            let name = d.file_name().to_string_lossy().into_owned();
            // (`~` is in no mod's name: a copy that was being made or removed)
            if !d.file_type().is_ok_and(|t| t.is_dir()) || check_name(&name).is_err() || self.position(&name).is_some() {
                continue;
            }
            let m = manifest_json(&d.path()).ok().filter(|m| State::name(m) == name && m["files"].is_array());
            all.push(m.unwrap_or_else(|| json!({ "name": name, "files": [] })));
        }
        all.sort_by_key(|m| State::name(m).to_ascii_lowercase());
        all
    }

    /// Every installed mod in load order, each with whether it is on.
    pub(super) fn every(&self) -> Vec<(Value, bool)> {
        let mut all: Vec<_> = self.mods.iter().map(|m| (m.clone(), true)).collect();
        let mut off = self.off();
        while !off.is_empty() {
            // first the ones that come after none of the others
            let i = off.iter().position(|m| !off.iter().any(|o| names(m, AFTER, State::name(o)))).unwrap_or(0);
            let m = off.remove(i);
            let at = all.iter().rposition(|(o, _)| names(&m, AFTER, State::name(o))).map_or(0, |k| k + 1);
            all.insert(at, (m, false));
        }
        all
    }

    /// The mod `name` when it is off, and its place among the ones that are on.
    pub(super) fn off_one(&self, name: &str) -> Option<(Value, usize)> {
        let all = self.every();
        let i = all.iter().position(|(m, on)| !on && State::name(m).eq_ignore_ascii_case(name))?;
        Some((all[i].0.clone(), all[..i].iter().filter(|m| m.1).count()))
    }

    /// Removes what a change that was stopped left with the mods that are off, and the copy of a mod that is on.
    pub(super) fn tidy_off(&self, gone: &mut Vec<PathBuf>) {
        let dir = folder(&self.root);
        // (where a link leads is not vicerpf's)
        if dir.is_symlink() {
            return;
        }
        for d in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = d.file_name().to_string_lossy().into_owned();
            if (name.contains('~') || self.position(&name).is_some()) && patiently(|| std::fs::remove_dir_all(d.path())).is_ok() {
                gone.push(d.path());
            }
        }
        remove_folder(&dir);
    }
}

/// The installed mods' manifests in load order, each with whether it is on.
pub fn all(root: &Path) -> Result<Vec<(Value, bool)>> {
    Ok(State::load(root)?.every())
}

/// Turns the installed mod `name` off: the others are rebuilt without it, and its files are kept. When that fails nothing has
/// changed. `pack`: the pack that came with it as it is now, and its place in the mods folder. Returns what it warned of, but
/// not what was so before.
pub(crate) fn turn_off(ctx: &Ctx, game: &Path, root: &Path, name: &str, pack: Option<(&Path, &str)>) -> Result<Vec<String>> {
    let (mut notes, mut before) = (Vec::new(), Vec::new());
    let (mut end, mut called) = (String::new(), String::new());
    let after = change(game, root, |st| {
        before = known(ctx, game, st);
        let Some(i) = st.position(name) else {
            let (m, _) = st.off_one(name).ok_or_else(|| not_installed(name))?;
            end = format!("{} is off already", State::name(&m));
            called = State::name(&m).to_string();
            return Ok(());
        };
        let all = st.every();
        let earlier: Vec<String> = all.iter().map(|(m, _)| State::name(m).to_string()).take_while(|n| *n != State::name(&st.mods[i])).collect();
        let m = st.mods.remove(i);
        let name = State::name(&m).to_string();
        if let Some(why) = broken(st) {
            return Err(crate::said::stays(&format!("{name} stays on"), &why));
        }
        // its files under a second name first: a stop from here on leaves it as it was, until the list is saved
        let (from, to) = (st.package(&name), st.off_dir(&name));
        let staging = to.with_file_name(format!("{name}~new"));
        let keep_file = |from: &Path, f: &str| same_file(from, &staging.join(f), &st.loose_tmp()).with_context(|| format!("{name} stays on: keeping its {f}"));
        for f in m["files"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            keep_file(&from.join(f), f)?;
        }
        let mut kept = m.clone();
        kept[AFTER] = json!(earlier);
        if let Some((p, at)) = pack {
            keep_file(p, PACK)?;
            kept[PACK_AT] = json!(at);
        }
        write_json(&staging.join(MANIFEST), &kept)?;
        let moved = deploy(ctx, game, st, None, Some(std::slice::from_ref(&m)), &mut notes).with_context(|| format!("{name} stays on: the other mods' archives could not be built without it"))?;
        patiently(|| std::fs::rename(&staging, &to)).with_context(|| format!("moving the mod's files to {}", to.display()))?;
        // its package, no longer listed, goes with what the change kept aside
        keep(st, moved, &mut notes)?;
        end = format!("{name} is off");
        called = name;
        Ok(())
    })?;
    crate::said::done(json!({ "done": "off", "name": called }), &end);
    add_notes(&mut notes, after);
    notes.retain(|n| !before.contains(n));
    Ok(notes)
}

/// Turns the mod `name` on again, in the place it had in the load order. When that fails it stays off. Returns what it warned
/// of.
pub(crate) fn turn_on(ctx: &Ctx, game: &Path, root: &Path, name: &str) -> Result<Vec<String>> {
    not_ps5(game)?;
    let st = State::load(root)?;
    if let Some(i) = st.position(name) {
        let name = State::name(&st.mods[i]);
        crate::said::done(json!({ "done": "on", "name": name, "version": st.mods[i]["version"], "order": i + 1, "of": st.mods.len() }), &format!("{name} is on already"));
        return Ok(Vec::new());
    }
    let (m, _) = st.off_one(name).ok_or_else(|| not_installed(name))?;
    Ok(install_folder(ctx, game, root, &st.off_dir(State::name(&m)), As { on: true, ..As::default() })?.notes)
}

/// Removes the mod `name` when it is off. Returns whether it was.
pub(super) fn remove(game: &Path, root: &Path, name: &str) -> Result<bool> {
    if State::load(root)?.off_one(name).is_none() {
        return Ok(false);
    }
    own_vicerpf(game, root)?;
    let _lock = lock(root)?;
    let st = State::load(root)?;
    let Some((m, _)) = st.off_one(name) else { return Ok(false) };
    let name = State::name(&m);
    let (dir, gone) = (st.off_dir(name), st.off_dir(&format!("{name}~gone")));
    if gone.exists() {
        patiently(|| std::fs::remove_dir_all(&gone)).with_context(|| format!("removing {}", gone.display()))?;
    }
    patiently(|| std::fs::rename(&dir, &gone)).with_context(|| format!("removing {}: close the program that has it open", dir.display())).map_err(in_use)?;
    st.tidy_off(&mut Vec::new());
    uninstalled(name);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::tests::{a_mod, game, snapshot};

    /// A game, a mods folder and the mods m1, m2 and m3 on it, which all change the same archive.
    fn three(what: &str) -> (PathBuf, Ctx, PathBuf, PathBuf) {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-off-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        for (n, t) in [("m1", "1"), ("m2", "2"), ("m3", "3")] {
            let own = format!("a.rpf/{n}.txt");
            install(&ctx, &g, &root, &a_mod(&dir, n, &[("a.rpf/hello.txt", t.as_bytes()), (&own, t.as_bytes())]), false).unwrap();
        }
        (dir, ctx, g, root)
    }

    fn order_of(root: &Path) -> String {
        all(root).unwrap().iter().map(|(m, on)| format!("{}{} ", if *on { "" } else { "-" }, State::name(m))).collect::<String>().trim().to_string()
    }

    /// The archives, without what is kept in `vicerpf`.
    fn archives(root: &Path) -> Vec<(String, Vec<u8>)> {
        snapshot(root).into_iter().filter(|f| f.0.starts_with("rpf/")).collect()
    }

    /// A mod that is off is in no archive, and once it is on again all is as it was, whichever went off first.
    #[test]
    fn a_mod_goes_off_and_on() {
        let (dir, ctx, g, root) = three("round");
        let was = snapshot(&root);
        let off = |n: &str| turn_off(&ctx, &g, &root, n, None).unwrap();
        let on = |n: &str| turn_on(&ctx, &g, &root, n).unwrap();
        // (the two that are left still change the same entry, which it says as an uninstall does)
        assert!(off("M2").iter().all(|n| !n.contains("m2")));
        assert_eq!(order_of(&root), "m1 -m2 m3");
        assert_eq!(manifests(&root).unwrap().iter().map(|m| State::name(m).to_string()).collect::<Vec<_>>(), ["m1", "m3"]);
        // the same archives as with the mod uninstalled
        let without = archives(&root);
        assert!(without != archives(&root.with_file_name("none")) && without != was.iter().filter(|f| f.0.starts_with("rpf/")).cloned().collect::<Vec<_>>());
        on("m2");
        assert!(snapshot(&root) == was, "after m2 went off and on");
        for (first, then) in [("m1", "m2"), ("m2", "m1"), ("m2", "m3"), ("m3", "m2"), ("m1", "m3")] {
            for back in [[first, then], [then, first]] {
                off(first);
                off(then);
                assert_eq!(order_of(&root).replace('-', ""), "m1 m2 m3");
                back.iter().for_each(|n| drop(on(n)));
                assert!(snapshot(&root) == was, "{first}, {then} off, {back:?} on: {}", order_of(&root));
            }
        }
        // off and on twice changes nothing
        off("m3");
        let s = snapshot(&root);
        off("m3");
        assert!(snapshot(&root) == s);
        on("m3");
        on("m3");
        assert!(snapshot(&root) == was);
        uninstall(&ctx, &g, &root, "m2").unwrap();
        assert!(archives(&root) == without, "off is not the same as uninstalled");
        // the last one: no archive is left, and it still comes back
        for n in ["m1", "m3"] {
            off(n);
        }
        assert!(archives(&root).is_empty() && order_of(&root) == "-m1 -m3");
        on("m3");
        on("m1");
        assert!(archives(&root) == without);
        assert!(turn_off(&ctx, &g, &root, "m4", None).unwrap_err().to_string().contains("m4 is not installed"));
        assert!(turn_on(&ctx, &g, &root, "m4").unwrap_err().to_string().contains("m4 is not installed"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Other changes while a mod is off leave it off, and it can be uninstalled and upgraded.
    #[test]
    fn a_mod_that_is_off_is_still_an_installed_mod() {
        let (dir, ctx, g, root) = three("others");
        turn_off(&ctx, &g, &root, "m2", None).unwrap();
        install(&ctx, &g, &root, &a_mod(&dir, "m4", &[("a.rpf/m4.txt", b"4")]), false).unwrap();
        redeploy(&ctx, &g, &root).unwrap();
        assert_eq!(order_of(&root), "m1 -m2 m3 m4");
        // a mod whose name differs only in its case would have the same folder
        let e = install(&ctx, &g, &root, &a_mod(&dir, "M2", &[("a.rpf/x.txt", b"x")]), false).map(drop).unwrap_err().to_string();
        assert!(e.contains("m2"), "{e}");
        // an upgrade puts it on, in its place, and says so
        let new = install(&ctx, &g, &root, &a_mod(&dir.join("v2"), "m2", &[("a.rpf/hello.txt", b"2b")]), false).unwrap();
        assert!(new.notes.iter().any(|n| n.contains("It was off, and it is on now.")), "{:?}", new.notes);
        assert_eq!(order_of(&root), "m1 m2 m3 m4");
        assert!(!root.join("vicerpf/off").exists());
        // out while it is off: the archives stay as they are
        turn_off(&ctx, &g, &root, "m2", None).unwrap();
        let was = archives(&root);
        uninstall(&ctx, &g, &root, "m2").unwrap();
        assert!(order_of(&root) == "m1 m3 m4" && archives(&root) == was && !root.join("vicerpf/off").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// What needs a mod keeps it on, and says which one is off.
    #[test]
    fn a_mod_that_another_needs_stays_on() {
        let (dir, ctx, g, root) = three("needs");
        let needs = a_mod(&dir, "m4", &[("a.rpf/m4.txt", b"4")]);
        let mut m = manifest_json(&needs).unwrap();
        m["requires"] = json!(["m1"]);
        write_json(&needs.join(MANIFEST), &m).unwrap();
        install(&ctx, &g, &root, &needs, false).unwrap();
        let was = snapshot(&root);
        let e = turn_off(&ctx, &g, &root, "m1", None).unwrap_err().to_string();
        assert!(e.starts_with("m1 stays on: ") && e.contains("m4"), "{e}");
        assert!(snapshot(&root) == was);
        turn_off(&ctx, &g, &root, "m4", None).unwrap();
        turn_off(&ctx, &g, &root, "m1", None).unwrap();
        let was = snapshot(&root);
        let e = turn_on(&ctx, &g, &root, "m4").unwrap_err().to_string();
        assert!(e.starts_with("m4 stays off: ") && e.contains("turn m1 on first"), "{e}");
        assert!(snapshot(&root) == was);
        turn_on(&ctx, &g, &root, "m1").unwrap();
        turn_on(&ctx, &g, &root, "m4").unwrap();
        assert_eq!(order_of(&root), "m1 m2 m3 m4");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A folder in `off` that is not whole shows by its name, and can be removed.
    #[test]
    fn a_damaged_copy_can_be_removed() {
        let (dir, ctx, g, root) = three("damaged");
        turn_off(&ctx, &g, &root, "m2", None).unwrap();
        std::fs::write(root.join("vicerpf/off/m2").join(MANIFEST), "{").unwrap();
        assert!(order_of(&root).contains("-m2"));
        let was = archives(&root);
        assert!(turn_on(&ctx, &g, &root, "m2").is_err());
        assert!(archives(&root) == was);
        uninstall(&ctx, &g, &root, "m2").unwrap();
        assert_eq!(order_of(&root), "m1 m3");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
