//! `gta5 convert`: a GTA V mod as it was downloaded, made into mods for GTA VI in a new folder. It finds what is in the mod and
//! makes each thing with the same code as the window, and nothing goes in the mods folder.

use super::*;

/// What `gta5 convert` is asked for. What is None is as the mod has it, or as the game's car has it.
pub(crate) struct Convert<'a> {
    pub from: &'a Path,
    pub game: &'a Path,
    pub out: &'a Path,
    /// the names or titles of the ones to make, all of them when it is empty
    pub pick: &'a [String],
    pub to: Option<&'a str>,
    pub name: Option<&'a str>,
    pub shown: Option<&'a str>,
    pub colour: Option<u32>,
    pub at: Option<[f32; 3]>,
    pub turn: Option<f32>,
    pub no_lamps: bool,
    /// a mods folder whose names to keep clear of
    pub installed: Option<&'a Path>,
}

/// What needs the game, so the tests can do without.
struct Parts<'t> {
    /// `one`, with the mod's folder, a folder to work in and the one to write
    make: &'t dyn Fn(&Want, &Path, &Path, &Path) -> Result<(Made, Option<anyhow::Error>)>,
    /// `takers`, with the mod's folder
    takers: &'t dyn Fn(&Path, &String, &str) -> Result<Vec<String>>,
    /// Why no new car can have this name.
    new_car: &'t dyn Fn(&str) -> Result<()>,
}

pub(crate) fn run(ctx: &Ctx, c: &Convert) -> Result<()> {
    crate::mcp::out_allowed(c.game, c.out)?;
    let game = std::cell::OnceCell::new();
    let new_car = |name: &str| {
        if game.get().is_none() {
            let _ = game.set(newcar::Game::open(ctx, c.game)?);
        }
        game.get().context("no game")?.check_new(name)
    };
    let parts = Parts {
        make: &|w, dir, work, out| one(ctx, c.game, dir, c.installed, w, work, out),
        takers: &|dir, meta, car| takers(ctx, c.game, dir, meta, car),
        new_car: &new_car,
    };
    all(ctx, c, &parts)
}

fn all(ctx: &Ctx, c: &Convert, parts: &Parts) -> Result<()> {
    newcar::check_out(c.out)?;
    let dir = vicerpf_core::temp::folder("convert")?;
    let items = found(c, &dir)?;
    let mut wants = picked(c, items)?.into_iter().map(|i| want(c, &dir, i, parts)).collect::<Result<Vec<_>>>()?;
    name_all(c, &mut wants, parts)?;

    std::fs::create_dir_all(c.out).with_context(|| format!("making {}", c.out.display()))?;
    let (mut made, mut left) = (Vec::new(), Vec::new());
    for (n, w) in wants.iter().enumerate() {
        let ped = matches!(w.item.from, Source::Ped { .. });
        let out = c.out.join(if ped { PEDS } else { &w.name });
        if !ctx.json {
            println!("{}{} ({}), as {}", if n > 0 { "\n" } else { "" }, w.item.title, w.item.kind, w.name);
        }
        let work = dir.join("work").join(n.to_string());
        let done = safe(|| {
            std::fs::create_dir_all(&work).with_context(|| format!("making {}", work.display()))?;
            (parts.make)(w, &dir, &work, &out)
        });
        let _ = std::fs::remove_dir_all(&work);
        match done {
            Ok((m, bad)) => {
                let bad = bad.as_ref().map(why);
                if !ctx.json {
                    // a car and a ped say it themselves, and so does a map
                    if matches!(w.item.from, Source::Handling { .. }) {
                        println!("Put it in the game with: vicerpf mod install \"{}\" \"{}\"", c.game.display(), m.package.display());
                    }
                    if let Some(bad) = &bad {
                        println!("Before you put {} in the game: {bad}", w.name);
                    }
                }
                made.push(json!({ "title": w.item.title, "kind": w.item.kind, "name": w.name, "dir": crate::shown(&m.dir), "package": crate::shown(&m.package), "pack": m.pack.as_ref().map(crate::shown), "warning": bad }));
            }
            Err(e) => {
                // the folder was new, but the peds share one
                if !ped || !made.iter().any(|m| m["kind"] == "ped") {
                    let _ = std::fs::remove_dir_all(&out);
                }
                let e = why(&e);
                if !ctx.json {
                    eprintln!("{} was not made: {e}", w.name);
                }
                left.push(json!({ "title": w.item.title, "kind": w.item.kind, "name": w.name, "why": e }));
            }
        }
    }
    let (n, lost) = (wants.len(), left.len());
    if ctx.json {
        crate::emit(&mut std::io::stdout(), json!({ "made": made, "failed": left }))?;
    }
    if made.is_empty() {
        // only when it is empty
        let _ = std::fs::remove_dir(c.out);
    }
    ensure!(lost == 0, "{lost} of the {n} things in {} could not be made", c.from.display());
    Ok(())
}

/// An error in words, with what the window shows under Details.
fn why(e: &anyhow::Error) -> String {
    let more = e.downcast_ref::<Fail>().and_then(|f| f.details.as_deref()).map(|d| format!(" ({d})"));
    crate::no_temp(format!("{}{}", crate::explain(e), more.unwrap_or_default()))
}

/// How many bytes the files in `p` have.
fn size(p: &Path) -> Result<u64> {
    let m = std::fs::metadata(p).with_context(|| format!("reading {}", p.display()))?;
    if !m.is_dir() {
        return Ok(m.len());
    }
    let all = std::fs::read_dir(p).with_context(|| format!("reading {}", p.display()))?;
    all.map(|f| size(&f?.path())).sum()
}

/// What is in the mod. A copy of it goes in `dir`, where the packed files in it are unpacked.
fn found(c: &Convert, dir: &Path) -> Result<Vec<Item>> {
    let from = c.from.canonicalize().with_context(|| c.from.display().to_string())?;
    ensure!(!dir.canonicalize()?.starts_with(&from), "{} has the temporary folder in it: give the mod's own folder", c.from.display());
    let here = dir.join("in");
    let to = here.join(from.file_name().with_context(|| format!("{} is a whole drive: give the mod's own folder", c.from.display()))?);
    // a GB is to be left over
    let room = |bytes: u64| no_room(&drive(dir), bytes.div_ceil(GB) + 1, free_space(dir));
    if let Some(why) = room(size(&from)?) {
        bail!(why);
    }
    if from.is_dir() {
        copy_dir(&from, &to)?;
    } else {
        std::fs::create_dir_all(&here)?;
        std::fs::copy(&from, &to).with_context(|| format!("copying {}", c.from.display()))?;
    }
    let found = match unpack::all(&here, &dir.join("unpack"), &room)? {
        Unpacked::Unsafe => Found::No(say::DAMAGED.into()),
        Unpacked::NoRoom(why) => Found::No(why),
        Unpacked::Fine => gta5mod::find(&here)?,
    };
    match found {
        Found::Items(items) => Ok(items),
        Found::GtaVi => bail!("{} is a mod for GTA VI already: put it in the game with `vicerpf mod install`", c.from.display()),
        Found::No(why) => bail!("{}: {why}", c.from.display()),
    }
}

/// The ones `--pick` names, all that can be made without it.
fn picked(c: &Convert, items: Vec<Item>) -> Result<Vec<Item>> {
    let is = |i: &Item, p: &str| i.name.eq_ignore_ascii_case(p) || i.title.eq_ignore_ascii_case(p);
    if let Some(p) = c.pick.iter().find(|p| !items.iter().any(|i| is(i, p))) {
        bail!("the mod has no {p}. It has {}", listed(&items));
    }
    let (good, bad): (Vec<_>, Vec<_>) = items.into_iter().filter(|i| c.pick.is_empty() || c.pick.iter().any(|p| is(i, p))).partition(|i| i.why.is_none());
    for i in &bad {
        let text = format!("{}: {}", i.title, i.why.unwrap_or_default());
        ensure!(c.pick.is_empty(), text);
        eprintln!("left out: {text}");
    }
    let one = [("--to", c.to.is_some()), ("--name", c.name.is_some()), ("--shown", c.shown.is_some()), ("--colour", c.colour.is_some())];
    if let Some((option, _)) = one.iter().find(|o| o.1 && good.len() != 1) {
        bail!("{option} is for one thing, and the mod has {}: choose one with --pick", listed(&good));
    }
    let has = |kinds: &[&str]| good.iter().any(|i| kinds.contains(&i.kind));
    for (option, given, kinds, what) in [
        ("--shown", c.shown.is_some(), &["car", "van", "bike"][..], "cars"),
        ("--colour", c.colour.is_some(), &["car", "van", "bike"], "cars"),
        ("--at", c.at.is_some(), &["map"], "maps"),
        ("--turn", c.turn.is_some(), &["map"], "maps"),
        ("--no-lamps", c.no_lamps, &["map"], "maps"),
    ] {
        ensure!(!given || has(kinds), "{option} is for {what}, and this is {}", listed(&good));
    }
    Ok(good)
}

fn listed(items: &[Item]) -> String {
    items.iter().map(|i| format!("{} ({})", i.name, i.kind)).collect::<Vec<_>>().join(", ")
}

/// `item` with what was asked for. A wrong value is an error here, where the window goes back to the mod's own.
fn want(c: &Convert, dir: &Path, item: Item, parts: &Parts) -> Result<Want> {
    let base = match (&item.from, c.to) {
        (Source::Map { .. }, Some(_)) => bail!("--to is for a car, a ped or one car's handling, and {} is a map", item.name),
        (Source::Handling { car: None, .. }, Some(_)) => bail!("--to is for one car's handling, and this is for {}", item.title),
        (Source::Handling { meta, car: Some(car) }, to) => {
            let all = (parts.takers)(dir, meta, car)?;
            match to {
                Some(to) => all.iter().find(|a| a.eq_ignore_ascii_case(to)).cloned().with_context(|| format!("the handling of {car} doesn't fit {to}. It fits {}", all.join(", ")))?,
                None => all.into_iter().next().with_context(|| format!("no car of the game takes the handling of {car}"))?,
            }
        }
        (_, to) => to.map_or_else(|| item.base.clone(), str::to_ascii_lowercase),
    };
    if let Some(name) = c.name {
        let fits = (1..=item.most()).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') && crate::safe(name) == name;
        ensure!(fits, "--name {name:?}: use 1 to {} of a to z, 0 to 9 and _, and not a name Windows keeps for a device", item.most());
    }
    let at = gta5mod::PLACE_AT.split(' ').map(str::parse).collect::<Result<Vec<f32>, _>>()?;
    Ok(Want {
        name: c.name.unwrap_or(&item.name).into(),
        shown: c.shown.unwrap_or(&item.shown).into(),
        base,
        colour: c.colour,
        turn: c.turn.unwrap_or(0.0),
        lamps: !c.no_lamps,
        keep: false,
        at: c.at.map_or_else(|| at.try_into().map_err(|_| anyhow::anyhow!("the lawn has no spot")), Ok)?,
        item,
    })
}

/// Gives each a name that no installed mod and no car of the game has. One that `--name` gave has to be free.
fn name_all(c: &Convert, wants: &mut [Want], parts: &Parts) -> Result<()> {
    let installed = c.installed.map_or_else(|| Ok(Vec::new()), mods::manifests)?;
    let mut taken: BTreeSet<String> = installed.iter().flat_map(|m| m["name"].as_str().into_iter().chain(newcar::cars_of(m))).map(str::to_lowercase).collect();
    // the folder of the peds
    taken.insert(PEDS.into());
    for w in wants {
        let car = matches!(w.item.from, Source::Vehicle { .. });
        if c.name.is_some() {
            ensure!(!taken.contains(&w.name), "--name {}: your mods folder has one of that name", w.name);
            if car {
                (parts.new_car)(&w.name)?;
            }
            continue;
        }
        let asked = w.name.clone();
        let mut last = Ok(());
        for _ in 0..10 {
            w.name = gta5mod::free(&asked, w.item.most(), &mut taken);
            last = if car { (parts.new_car)(&w.name) } else { Ok(()) };
            if last.is_ok() {
                break;
            }
        }
        last?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gta5mod::tests::{part, vehicles, ymap_of};
    use vicerpf_core::hash::joaat;
    use vicerpf_core::temp::Temp;

    /// A mod with the cars coolcar and onecar, a ped and a map, in a new folder.
    fn a_mod() -> Temp {
        let dir = vicerpf_core::temp::folder("convert-test").unwrap();
        let car = |m| (m, "", "VEHICLE_TYPE_CAR", "VC_SPORT");
        let mut files = vec![("m/vehicles.meta", vehicles(&[car("coolcar"), car("onecar")])), ("m/coolcar.yft", part(162, "")), ("m/onecar.yft", part(162, ""))];
        files.extend([("map/a_model.ydr", part(165, "")), ("map/big_hall.ymap", ymap_of(&[joaat("a_model")]))]);
        files.extend(["ped/cool_man/head_000_r.ydd", "ped/cool_man/uppr_000_u.ydd", "ped/cool_man/lowr_000_u.ydd"].map(|p| (p, part(165, ""))));
        for (p, b) in files {
            let p = dir.join("the mod").join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        }
        dir
    }

    fn ask<'a>(from: &'a Path, out: &'a Path, pick: &'a [String]) -> Convert<'a> {
        Convert { from, game: Path::new("G"), out, pick, to: None, name: None, shown: None, colour: None, at: None, turn: None, no_lamps: false, installed: None }
    }

    type Make<'t> = &'t dyn Fn(&Want, &Path) -> Result<Option<anyhow::Error>>;

    /// Runs it on that mod, where `make` gets the folder to write. Gives the result and the folders there are then.
    fn converted(set: impl FnOnce(&mut Convert), pick: &[&str], make: Make) -> (Result<()>, Vec<String>) {
        let dir = a_mod();
        let (from, out, pick) = (dir.join("the mod"), dir.join("out"), pick.iter().map(|p| p.to_string()).collect::<Vec<_>>());
        let mut c = ask(&from, &out, &pick);
        set(&mut c);
        let make = |w: &Want, mod_: &Path, work: &Path, out: &Path| {
            assert!(work.is_dir() && mod_.join("in/the mod/m/coolcar.yft").is_file());
            std::fs::create_dir_all(out)?;
            std::fs::write(out.join(&w.name), &w.base)?;
            let bad = make(w, out)?;
            Ok((Made { dir: out.into(), package: out.into(), pack: None, name: w.name.clone(), came: None, go: None, lacks: Lacks::default(), _gone: None }, bad))
        };
        let new_car = |n: &str| if n == "coolcar" { bail!("the game has a car named coolcar: use another name") } else { newcar::check_name(n) };
        let done = all(&crate::modpack::tests::ctx(), &c, &Parts { make: &make, takers: &|_, _, _| bail!("no handling"), new_car: &new_car });
        let mut there: Vec<_> = std::fs::read_dir(&out).into_iter().flatten().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        there.sort();
        (done, there)
    }

    fn said(set: impl FnOnce(&mut Convert), pick: &[&str]) -> String {
        let (done, there) = converted(set, pick, &|w, _| panic!("{} was made", w.name));
        assert!(there.is_empty(), "{there:?}");
        format!("{:#}", done.unwrap_err())
    }

    #[test]
    fn all_of_a_mod_is_made_and_what_fails_leaves_nothing() {
        let fine: Make = &|_, _| Ok(None);
        let (done, there) = converted(|_| (), &[], fine);
        done.unwrap();
        // the game has a coolcar
        assert_eq!(there, ["coolcar_2", PEDS, "onecar", "the_mod"]);

        for bad in ["onecar", "the_mod", "cool_man"] {
            let (done, there) = converted(|_| (), &[], &|w, _| if w.name == bad { bail!("no such luck") } else { Ok(None) });
            assert!(done.unwrap_err().to_string().starts_with("1 of the 4 things in "), "{bad}");
            let folder = if bad == "cool_man" { PEDS } else { bad };
            assert_eq!(there.len(), 3, "{there:?}");
            assert!(!there.iter().any(|t| t == folder), "{there:?}");
        }
        // one that panics is no worse, and an empty folder does not stay
        let (done, there) = converted(|_| (), &["onecar"], &|_, _| panic!("a bug"));
        assert!(done.is_err() && there.is_empty());
        // a map to look at first stays
        let (done, there) = converted(|_| (), &["the_mod"], &|_, _| Ok(Some(fail("a hole", None))));
        done.unwrap();
        assert_eq!(there, ["the_mod"]);
    }

    #[test]
    fn one_thing_gets_what_was_asked_for() {
        let is: Make = &|w, out| {
            assert!(out.ends_with("mine"));
            assert_eq!((&w.name[..], &w.shown[..], &w.base[..], w.colour), ("mine", "My Car", "feroci", Some(0xFF112233)));
            Ok(None)
        };
        let set = |c: &mut Convert| (c.name, c.shown, c.to, c.colour) = (Some("mine"), Some("My Car"), Some("Feroci"), Some(0xFF112233));
        converted(set, &["OneCar"], is).0.unwrap();
        // the stock car's own paint, where the window starts with red
        converted(|_| (), &["onecar"], &|w, _| { assert_eq!((w.colour, w.lamps, w.at), (None, true, [-2426.2, -5771.2, 3.12])); Ok(None) }).0.unwrap();
        converted(|c| (c.at, c.turn, c.no_lamps) = (Some([1.0, 2.0, 3.0]), Some(90.0), true), &[], &|w, _| { assert_eq!((w.lamps, w.at, w.turn), (false, [1.0, 2.0, 3.0], 90.0)); Ok(None) }).0.unwrap();
    }

    #[test]
    fn a_wrong_option_says_so_before_anything_is_made() {
        let all = "coolcar (car), onecar (car), cool_man (ped), the_mod (map)";
        assert_eq!(said(|_| (), &["twocar"]), format!("the mod has no twocar. It has {all}"));
        assert_eq!(said(|c| c.name = Some("x"), &[]), format!("--name is for one thing, and the mod has {all}: choose one with --pick"));
        assert_eq!(said(|c| c.colour = Some(1), &["cool_man"]), "--colour is for cars, and this is cool_man (ped)");
        assert_eq!(said(|c| c.at = Some([0.0; 3]), &["onecar"]), "--at is for maps, and this is onecar (car)");
        assert!(said(|c| c.to = Some("banshee"), &["the_mod"]).contains("the_mod is a map"));
        assert!(said(|c| c.name = Some("coolcar"), &["onecar"]).contains("the game has a car named coolcar"));
        for name in ["", "My Car", "../x", "a_name_that_is_long", "con"] {
            assert!(said(|c| c.name = Some(name), &["onecar"]).starts_with("--name "), "{name}");
        }
        // a folder with something in it stays as it is
        let dir = a_mod();
        std::fs::create_dir_all(dir.join("out")).unwrap();
        std::fs::write(dir.join("out/mine.txt"), "x").unwrap();
        let (from, out) = (dir.join("the mod"), dir.join("out"));
        let parts = Parts { make: &|_, _, _, _| panic!(), takers: &|_, _, _| panic!(), new_car: &|_| panic!() };
        assert!(super::all(&crate::modpack::tests::ctx(), &ask(&from, &out, &[]), &parts).unwrap_err().to_string().contains("already holds something"));
        assert_eq!(std::fs::read(dir.join("out/mine.txt")).unwrap(), b"x");
        // a copy of it would go into itself
        let (temp, new) = (std::env::temp_dir(), dir.join("new"));
        assert!(super::all(&crate::modpack::tests::ctx(), &ask(&temp, &new, &[]), &parts).unwrap_err().to_string().contains("has the temporary folder in it"));
        assert!(!new.exists());
    }
}
