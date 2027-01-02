//! The window's button for a GTA V mod: takes what was dropped, says what it is (`gta5mod`), and with one press converts,
//! checks and installs it with the code of the commands (`gta5 addon`, `addon-ped`, `addon-map`, `handling`, `mod install`).
//! What fails leaves the mods folder as it was, and Undo takes out what was added.
//!
//! One mod at a time: /api/gta5/new makes its set, /file takes the dropped files, /find looks at them, /add works, /cancel
//! stops that, /undo takes it out again. /state is what the page shows.

use super::*;
use crate::carbody::Came;
use crate::gta5mod::{self, Found, From as Source, Item};
use crate::gta5texts::{self as say, fill};
use crate::mapmod::{self, Lacks};
use crate::unpack::{self, Unpacked};
use crate::{addon, carbody, gta5, handling, newcar, newped, ydd};
use std::collections::BTreeSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::AtomicU64;
use std::sync::MutexGuard;
use vicerpf_core::names::Names;

/// The command that does the same into a folder.
#[path = "gta5convert.rs"]
mod convert;
pub(crate) use convert::{run as convert, Convert};

/// The converted map's pack in the mods folder. There is room for one.
const PACK: &str = crate::mapmod::IN_MODS;
const PEDS: &str = "gta5_peds";
const GB: u64 = 1 << 30;

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn start() -> Value {
    json!({ "at": "start" })
}

/// `f`, where a panic is an error as well: the mods folder is put back after either.
fn safe<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let why = p.downcast_ref::<String>().map(String::as_str).or_else(|| p.downcast_ref::<&str>().copied()).unwrap_or("no reason given");
        Err(anyhow::anyhow!("vicerpf stopped: {why}"))
    })
}

/// The mod the page shows.
#[derive(Default)]
pub(super) struct Sets {
    now: Mutex<Option<Arc<Set>>>,
}

/// One drop: its files in the folder `dir`, and how far it is.
struct Set {
    id: String,
    dir: PathBuf,
    state: Mutex<Value>,
    items: Mutex<Vec<Item>>,
    busy: AtomicBool,
    /// the number of the add that works, and that of the one to stop. The native app gives them, from 1 on, because its Cancel can
    /// be here before the add is
    run: AtomicU64,
    stop: AtomicU64,
    /// the program is to end (`App::closing`)
    closing: Arc<AtomicBool>,
    /// what is in a mods folder now, for Undo
    added: Mutex<Vec<(PathBuf, Added)>>,
    downloads: Mutex<Option<PathBuf>>,
    /// where the map is that was taken out and could not be put back
    spare: Mutex<Option<PathBuf>>,
}

impl Drop for Set {
    fn drop(&mut self) {
        // the only copy of a map that is still out stays
        if held(&self.added).is_empty() || !held(&self.spare).as_ref().is_some_and(|p| p.starts_with(&self.dir)) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// Something that was put in the mods folder.
#[derive(Clone, Debug)]
enum Added {
    Mod { name: String },
    /// `kept` is the folder with every ped made so far
    Ped { name: String, kept: PathBuf },
    /// `hash` is that of its pack, `old` the map it took the place of
    Map { name: String, hash: String, old: Option<Old> },
}

#[derive(Clone, Debug)]
struct Old {
    name: Option<String>,
    package: Option<PathBuf>,
    pack: PathBuf,
}

/// One thing to add, with what was chosen for it.
pub(super) struct Want {
    item: Item,
    name: String,
    shown: String,
    base: String,
    colour: Option<u32>,
    turn: f32,
    lamps: bool,
    keep: bool,
    at: [f32; 3],
}

/// What the converter made: `dir` holds all of it, `package` is what `mod install` takes.
pub(super) struct Made {
    dir: PathBuf,
    package: PathBuf,
    pack: Option<PathBuf>,
    name: String,
    /// how a car's body came over
    came: Option<Came>,
    /// the spot on a map's floor to go to, when it has one
    go: Option<[f32; 3]>,
    /// what a map lacks
    lacks: Lacks,
    /// a folder outside the set's, which goes when this does
    _gone: Option<Gone>,
}

/// Makes a thing to add. It gets the set's folder and the mods folder.
type Make<'t> = &'t dyn Fn(&Ctx, &Path, &Path, &Want) -> Result<Made>;

/// What needs the internet or the whole game, so the tests can do without.
pub(super) struct Tools<'t> {
    fetch: &'t dyn Fn() -> Result<Vec<u8>>,
    make: Make<'t>,
    /// whether the game has a car of that name
    cars: &'t dyn Fn(&Ctx, &str) -> Result<bool>,
    /// where the peds made so far are kept
    peds: &'t Path,
    downloads: Option<&'t Path>,
}

/// A failure with a sentence for the person.
#[derive(Debug, Default)]
struct Fail {
    title: Option<&'static str>,
    why: String,
    details: Option<String>,
    /// a map is in the way, and can be replaced
    replace: bool,
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}
impl std::error::Error for Fail {}

fn fail(why: impl Into<String>, details: Option<String>) -> anyhow::Error {
    Fail { why: why.into(), details, ..Fail::default() }.into()
}

/// Cancel was pressed.
#[derive(Debug)]
struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}
impl std::error::Error for Cancelled {}

/// What the page shows for an error.
fn said(e: &anyhow::Error) -> Value {
    if e.is::<Cancelled>() {
        return start();
    }
    let all = || Some(crate::no_temp(crate::explain(e)));
    let (title, why, details, replace) = if let Some(f) = e.downcast_ref::<Fail>() {
        (f.title, f.why.clone(), f.details.clone(), f.replace)
    } else if crate::held(e) {
        (None, say::CLOSE.to_string(), all(), false)
    } else if let Some(r) = e.downcast_ref::<Refused>() {
        (None, r.0.clone(), None, false)
    } else if e.is::<mapmod::OnlyStock>() {
        (None, say::MOVES.to_string(), all(), false)
    } else if e.is::<crate::groundcut::TooLarge>() {
        // the details name an option of the command, which the window doesn't have
        (None, say::TOO_LARGE.to_string(), None, false)
    } else {
        (None, say::GENERIC.to_string(), all(), false)
    };
    json!({ "at": "failed", "title": title, "why": why, "details": details, "replace": replace, "undo": false })
}

struct Busy<'s>(&'s Set);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::SeqCst);
    }
}

impl Set {
    fn take(&self) -> Result<Busy<'_>> {
        ensure!(!self.busy.swap(true, Ordering::SeqCst), Refused(say::BUSY.into()));
        Ok(Busy(self))
    }

    fn say(&self, mut v: Value) -> Value {
        v["set"] = json!(self.id);
        *held(&self.state) = v.clone();
        v
    }

    fn state(&self) -> Value {
        held(&self.state).clone()
    }

    fn at(&self) -> String {
        held(&self.state)["at"].as_str().unwrap_or_default().to_string()
    }

    /// What to say when a map that was taken out is still out. A copy of it goes in Downloads: the next drop takes the set's files.
    fn old_map(&self) -> Option<Fail> {
        let (dir, name) = held(&self.added).iter().find_map(|(root, a)| match a {
            Added::Map { old: Some(o), .. } if !root.join(PACK).is_file() => Some((o.pack.parent()?.to_path_buf(), o.name.clone())),
            _ => None,
        })?;
        let mut spare = held(&self.spare);
        let at = spare.get_or_insert_with(|| keep(&dir, held(&self.downloads).as_deref(), name.as_deref().unwrap_or("v.rpf")).unwrap_or(dir));
        Some(Fail { title: Some(say::OLD_MAP), why: fill(say::COPY_IN, &[("folder", &at.display().to_string())]), ..Fail::default() })
    }

    /// Whether Cancel was pressed for the add that works.
    fn unwanted(&self) -> bool {
        self.stop.load(Ordering::SeqCst) == self.run.load(Ordering::SeqCst)
    }

    /// Ends an add that isn't through: Cancel was pressed, or the program is to end.
    fn cancelled(&self) -> Result<()> {
        ensure!(!self.unwanted() && !self.closing.load(Ordering::SeqCst), Cancelled);
        Ok(())
    }

    /// The same once thing `i` of `of` is in. After the last one all of it is in, and it stays when only the program is to end.
    fn go_on(&self, i: usize, of: usize) -> Result<()> {
        if i < of {
            return self.cancelled();
        }
        ensure!(!self.unwanted(), Cancelled);
        Ok(())
    }
}

/// Where the work is: thing `i` of `of`, called `name`.
struct Step<'s> {
    set: &'s Set,
    name: String,
    i: usize,
    of: usize,
}

impl Step<'_> {
    /// Step `n` of the page's list starts, unless Cancel was pressed.
    fn on(&self, n: usize, note: Option<&str>) -> Result<()> {
        self.set.cancelled()?;
        self.set.say(json!({ "at": "working", "name": self.name, "i": self.i, "of": self.of, "step": n, "note": note }));
        Ok(())
    }
}

/// That the game doesn't run: it holds the loader open.
fn closed(root: &Path) -> Result<()> {
    let dll = root.join("vicerpf_mods.dll");
    if std::fs::metadata(&dll).map_or(true, |m| m.permissions().readonly()) {
        return Ok(());
    }
    std::fs::OpenOptions::new().write(true).open(&dll).map(drop).map_err(|e| fail(say::CLOSE, Some(format!("{}: {e}", dll.display()))))
}

/// The free space where `p` is or will be.
#[cfg(windows)]
fn free_space(p: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, free: *mut u64, total: *mut u64, all: *mut u64) -> i32;
    }
    let dir = p.ancestors().find(|d| d.is_dir())?;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
fn free_space(_: &Path) -> Option<u64> {
    None
}

fn drive(p: &Path) -> String {
    let first = p.components().next().map(|c| c.as_os_str().to_string_lossy().to_uppercase()).unwrap_or_default();
    first.trim_start_matches(r"\\?\").to_string()
}

/// Why there is no room for `need` GB on the drive `on`, which has `have` bytes free.
fn no_room(on: &str, need: u64, have: Option<u64>) -> Option<String> {
    have.filter(|h| *h < need * GB).map(|h| fill(if h < GB { say::LITTLE_ROOM } else { say::ROOM }, &[("drive", on), ("need", &need.to_string()), ("have", &(h / GB).to_string())]))
}

fn room_for(root: &Path, wants: &[Want]) -> Result<()> {
    let need = wants.iter().map(|w| match w.item.from {
        Source::Ped { .. } => 3,
        Source::Vehicle { .. } | Source::Handling { .. } => 2,
        Source::Map { .. } => 1,
    });
    let (mods, temp) = (drive(root), std::env::temp_dir());
    let lack = no_room(&mods, need.max().unwrap_or(1), free_space(root)).or_else(|| (drive(&temp) != mods).then(|| no_room(&drive(&temp), 1, free_space(&temp))).flatten());
    lack.map_or(Ok(()), |why| Err(fail(why, None)))
}

/// Whether the mods folder needs the loader, or a newer one.
fn lacks_loader(root: &Path) -> bool {
    mods::loader_missing(root).is_some() || mods::loader_too_old(root, std::iter::empty::<&str>(), true).is_some()
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).with_context(|| format!("making {}", to.display()))?;
    for f in std::fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let f = f?;
        let (a, b) = (f.path(), to.join(f.file_name()));
        if f.file_type()?.is_dir() {
            copy_dir(&a, &b)?;
        } else {
            std::fs::copy(&a, &b).with_context(|| format!("copying {} to {}", a.display(), b.display()))?;
        }
    }
    Ok(())
}

/// The folder in `peds` with the peds made for the mods folder `root`. They all go in one mod, which has the folder's name.
fn kept_peds(peds: &Path, root: &Path) -> PathBuf {
    peds.join(&mods::sha256(root.to_string_lossy().to_lowercase().as_bytes())[..12]).join(PEDS)
}

/// Puts the folder `kept` in order: a good copy that a stopped run left beside it goes back, and the peds of a mod that isn't
/// installed any more go.
fn tidy_peds(kept: &Path, root: &Path) -> Result<()> {
    let Some(home) = kept.parent() else { return Ok(()) };
    for f in std::fs::read_dir(home).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.starts_with(&format!("{PEDS}.old-")) && !kept.exists() {
            mods::patiently(|| std::fs::rename(f.path(), kept)).with_context(|| format!("moving {} back", f.path().display()))?;
        }
        let old = || f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t > Duration::from_secs(86400));
        if name.starts_with("new-") && old() {
            let _ = std::fs::remove_dir_all(f.path());
        }
    }
    if kept.exists() && !mods::with_peds(root)?.iter().any(|w| w.name.eq_ignore_ascii_case(PEDS)) {
        std::fs::remove_dir_all(kept).with_context(|| format!("removing {}", kept.display()))?;
    }
    Ok(())
}

/// Whether the installed mod `m` is a map `gta5 addon-map` made.
fn is_map(m: &Value) -> bool {
    m["description"].as_str().is_some_and(|d| d.starts_with("Adds the map "))
}

/// What was chosen on the page for `item`. What isn't a value it can have is the one the finder gave.
fn want(item: &Item, a: &Value) -> Result<Want> {
    let vehicle = matches!(item.from, Source::Vehicle { .. });
    // an empty one is chosen too: the car keeps the color it has in the game
    let own = a["colour"].as_str().is_some_and(|c| c.trim().is_empty());
    let text = |k: &str| a[k].as_str().map(str::trim).filter(|t| !t.is_empty());
    let number = |v: &Value| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).filter(|n| n.is_finite()).map(|n| n as f32);
    let name = text("name").map(|n| say::plain(n, item.most())).filter(|n| !n.is_empty() && (!vehicle || newcar::check_name(n).is_ok()));
    let base = text("base").filter(|b| matches!(item.from, Source::Handling { .. }) || item.bases.contains(b));
    let spot: Vec<f32> = text("at").unwrap_or(gta5mod::PLACE_AT).split(|c: char| c.is_whitespace() || c == ',').filter(|t| !t.is_empty()).map(|t| t.parse().unwrap_or(f32::NAN)).collect();
    let at = <[f32; 3]>::try_from(spot).ok().filter(|p| p.iter().all(|v| v.is_finite())).ok_or_else(|| fail(say::SPOT, None))?;
    Ok(Want {
        name: name.unwrap_or_else(|| item.name.clone()),
        shown: text("shown").map_or_else(|| item.shown.clone(), |s| s.chars().take(60).collect()),
        base: base.map_or_else(|| item.base.clone(), String::from),
        colour: text("colour").or(item.colour.filter(|_| !own)).and_then(|c| addon::colour(c).ok()),
        turn: number(&a["turn"]).unwrap_or(0.0),
        lamps: a["lamps"].as_bool().unwrap_or(true),
        keep: a["keep"].as_bool().unwrap_or(false),
        at,
        item: item.clone(),
    })
}

/// What is known not to be as in GTA V, for the page's last screen. `came` is how a car's body came over, `lacks`
/// what a map has too little of.
fn differs(w: &Want, came: Option<Came>, lacks: Lacks) -> Vec<String> {
    let own = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let percent = |part: f64| format!("{:.0}", part * 100.0);
    match w.item.kind {
        "ped" => own(&say::PED),
        "map" => {
            let about = |text, m: f32| fill(text, &[("n", &format!("{:.0}", (m / 10.0).round() * 10.0))]);
            let mut out = own(&say::MAP);
            out.extend(lacks.unseen.map(|m| about(say::MAP_UNSEEN, m)));
            out.extend(lacks.plain.map(|m| about(say::MAP_PLAIN, m)));
            if lacks.lost {
                out.push(say::MAP_LOST.into());
            }
            out
        }
        "handling" => own(&[say::GRIP]),
        kind => {
            let car = ("car", w.base.as_str());
            let mut out = vec![say::PLAIN_COLOR.into(), fill(say::PARTS_OF, &[car])];
            if matches!(w.item.from, Source::Vehicle { meta: None, .. }) {
                out.push(fill(say::DRIVES_LIKE, &[car]));
            }
            // a little is hard to see
            if let Some(c) = came.filter(|c| (c.size - 1.0).abs() > 0.15) {
                out.push(fill(say::SIZE, &[("n", &percent(c.size)), car]));
            }
            if let Some(c) = came.filter(|c| c.lost >= 0.01) {
                out.push(fill(say::HOLES, &[("n", &percent(c.lost))]));
            }
            if kind != "bike" {
                out.push(say::LAMPS.into());
                if w.base != carbody::FOUR_DOORS {
                    out.push(say::REAR_DOORS.into());
                }
            }
            out
        }
    }
}

/// Where to go for a map at `at` without a spot of its own: beside it, not inside a wall. In whole metres, as ViceMenu's
/// Go to coordinates takes no point.
fn beside(at: [f32; 3]) -> [f32; 3] {
    // + 0.0 so that it never says -0
    [(at[0] - 13.8).round() + 0.0, at[1].round() + 0.0, at[2].ceil() + 0.0]
}

/// A spot as you type it in the game.
fn typed(at: [f32; 3]) -> String {
    at.map(|v| format!("{v:.1}").trim_end_matches(".0").to_string()).join(" ")
}

fn downloads() -> Option<PathBuf> {
    Some(Path::new(&std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?).join("Downloads"))
}

/// Copies what was made into the folder `dir`. Gives where it is.
fn keep(from: &Path, dir: Option<&Path>, name: &str) -> Result<PathBuf> {
    let dir = dir.context("no home folder")?;
    let to = (1..).map(|n| dir.join(if n == 1 { format!("{name} for GTA VI") } else { format!("{name} for GTA VI ({n})") })).find(|p| !p.exists()).unwrap();
    copy_dir(from, &to).inspect_err(|_| drop(std::fs::remove_dir_all(&to)))?;
    Ok(to)
}

/// GTA VI's own handling as XML.
fn game_handling(ctx: &Ctx, game: &Path) -> Result<String> {
    let (a, e) = ctx.open(&format!("{}/{}", game.to_string_lossy().replace('\\', "/"), handling::ENTRY))?;
    let entry = a.read(&ctx.exe, &e.with_context(|| format!("no {} in {}", handling::ENTRY, game.display()))?)?;
    crate::pso::to_xml(&entry, 0, &crate::psin::Dict(&|_| None))?.with_context(|| format!("{} does not convert to XML", handling::ENTRY))
}

/// `meta` with the handling of `car` alone.
fn one_car(meta: &str, car: &str) -> Result<String> {
    let meta = meta.trim_start_matches('\u{feff}');
    let doc = roxmltree::Document::parse(meta).context("reading the handling.meta")?;
    let item = handling::items(&doc).into_iter().rfind(|i| handling::text(i, "handlingName").eq_ignore_ascii_case(car)).with_context(|| format!("the handling.meta has no car {car}"))?;
    Ok(format!("<CHandlingDataMgr><HandlingData>{}</HandlingData></CHandlingDataMgr>", &meta[item.range()]))
}

/// The files `want` of the mod in `dir`.
fn files<const N: usize>(dir: &Path, want: [&String; N]) -> Result<[Vec<u8>; N]> {
    let got = gta5::take(&dir.join("in"), &want.map(String::clone))?;
    got.try_into().map_err(|_| anyhow::anyhow!("a file of the mod is gone"))
}

/// The folder a map's files are put into, beside the one that has the mod's name. A name has no dot, so no mod can have this one.
const MAP_FILES: &str = "map.in";

/// The GTA VI cars that the handling of `car` in the mod's file `meta` can go on, the best one first.
fn takers(ctx: &Ctx, game: &Path, dir: &Path, meta: &String, car: &str) -> Result<Vec<String>> {
    let [b] = files(dir, [meta])?;
    handling::takers(&gta5::text_of(&b, Path::new(meta))?, &game_handling(ctx, game)?, car)
}

/// Converts `w` for the window. `dir` is the set's folder, `root` the mods folder, `peds` where the peds are kept.
fn make(ctx: &Ctx, game: &Path, dir: &Path, root: &Path, w: &Want, peds: &Path) -> Result<Made> {
    let work = (0..).map(|n| dir.join("work").join(n.to_string())).find(|p| !p.exists()).unwrap();
    std::fs::create_dir_all(&work).with_context(|| format!("making {}", work.display()))?;
    let done = |(made, why): (Made, Option<anyhow::Error>)| why.map_or(Ok(made), Err);
    if !matches!(w.item.from, Source::Ped { .. }) {
        return done(one(ctx, game, dir, Some(root), w, &work, &work.join(&w.name))?);
    }
    // on the drive of the kept ones, so that it can take their place at once
    let kept = kept_peds(peds, root);
    let new = kept.with_file_name(format!("new-{}", std::process::id()));
    if new.exists() {
        std::fs::remove_dir_all(&new).with_context(|| format!("removing {}", new.display()))?;
    }
    std::fs::create_dir_all(&new).with_context(|| format!("making {}", new.display()))?;
    let gone = Gone(new.clone());
    let copy = new.join(PEDS);
    if kept.exists() {
        copy_dir(&kept, &copy)?;
    }
    let made = done(one(ctx, game, dir, Some(root), w, &work, &copy)?)?;
    Ok(Made { _gone: Some(gone), ..made })
}

/// Converts `w` with the commands' code into the folder `out`. `dir` has the mod's files in `in`, `root` is a mods folder to keep
/// clear of, and `work` a folder for this one alone. The error beside it is why a map that was made should not be used.
fn one(ctx: &Ctx, game: &Path, dir: &Path, root: Option<&Path>, w: &Want, work: &Path, out: &Path) -> Result<(Made, Option<anyhow::Error>)> {
    let write = |name: &str, b: &[u8]| -> Result<PathBuf> {
        let p = under(work, name)?;
        std::fs::write(&p, b).with_context(|| format!("writing {}", p.display()))?;
        Ok(p)
    };
    let plain = || Made { dir: out.into(), package: out.into(), pack: None, name: w.name.clone(), came: None, go: None, lacks: Lacks::default(), _gone: None };
    match &w.item.from {
        Source::Vehicle { meta, handling, yft, hi, model } => {
            let [y] = files(dir, [yft])?;
            write(&format!("{model}.yft"), &y)?;
            for (path, name) in [(meta, "vehicles.meta".to_string()), (handling, "handling.meta".to_string()), (hi, format!("{model}_hi.yft"))] {
                if let Some(path) = path {
                    let [b] = files(dir, [path])?;
                    write(&name, &b)?;
                }
            }
            let came = addon::run(ctx, game, &addon::Ask { dir: work, ours: true, to: &w.base, body: None, car: Some(model), name: Some(&w.name), shown: Some(&w.shown), colour: w.colour, installed: root, out })?;
            Ok((Made { came, ..plain() }, None))
        }
        Source::Handling { meta, car } => {
            let [b] = files(dir, [meta])?;
            let mut text = gta5::text_of(&b, Path::new(meta))?;
            let mut pairs = Vec::new();
            if let Some(car) = car {
                text = one_car(&text, car)?;
                pairs.push(format!("{car}={}", w.base));
            }
            let meta = write("handling.meta", text.as_bytes())?;
            handling::print(ctx, game, &meta, out, car.is_some(), &pairs)?;
            mods::init(out, &w.name, "1.0.0", "", &format!("The handling of {}, from a GTA V mod", w.item.title), &mods::game_build(game)?)?;
            Ok((plain(), None))
        }
        Source::Map { files: all } => {
            let from = work.join(MAP_FILES);
            for (path, b) in all.iter().zip(gta5::take(&dir.join("in"), all)?) {
                let p = under(&from, path.rsplit(['/', '\\']).next().unwrap_or(path))?;
                std::fs::write(&p, b).with_context(|| format!("writing {}", p.display()))?;
            }
            let mapmod::Added { refuse, go, lacks } = mapmod::addon(ctx, &mapmod::Ask { folder: &from, game, gta5: None, name: &w.name, at: w.at, from: None, turn: w.turn, skip: &[], lamps: &[], no_lamps: !w.lamps, whole_ground: false, out })?;
            // GTA V's ground under the map would lie over the whole place
            let far = refuse.iter().find(|r| r.why == mapmod::Why::TooFar);
            let why = far.or(refuse.first()).map(|r| fail(if far.is_some() { say::GROUND_FAR } else { say::FALL_THROUGH }, Some(r.text.clone())));
            Ok((Made { package: out.join("package"), pack: Some(out.join("own").join(PACK)), go, lacks, ..plain() }, why))
        }
        Source::Ped { at } => {
            let to = match w.base.as_str() {
                say::WOMAN => "a_f_y_aa_genpop_casual_mixed_mid_00",
                say::MAN => "cs_ricardo_diaz",
                ped => ped,
            };
            ydd::addon(ctx, &ydd::Addon { install: None, ped: &dir.join("in"), pick: Some(at), all: false, to: Some(to), name: Some(&w.name), wear: &[], yft: None, ytd: None, game, out })?;
            Ok((Made { package: out.join("package"), ..plain() }, None))
        }
    }
}

impl App<'_> {
    /// The routes under /api/gta5/ but /file, whose body `handle` gives to `g5_file`.
    pub(super) fn g5_route(&self, method: &str, what: &str, q: &HashMap<String, String>, body: &[u8]) -> Result<Reply> {
        let set = q.get("set").map_or("", String::as_str);
        let run = q.get("run").and_then(|r| r.parse::<u64>().ok());
        ok_json(match (method, what) {
            ("POST", "new") => self.g5_new()?,
            ("POST", "find") => self.g5_find(set)?,
            ("POST", "add") => {
                let peds = Names::data_dir().context("no folder for the peds")?.join("window-peds");
                let downloads = downloads();
                let tools = Tools {
                    fetch: &mods::fetch_loader,
                    make: &|ctx, dir, root, w| make(ctx, &self.game, dir, root, w, &peds),
                    cars: &|ctx, name| Ok(newcar::Game::open(ctx, &self.game)?.check_new(name).is_err()),
                    peds: &peds,
                    downloads: downloads.as_deref(),
                };
                self.g5_add(set, q.get("root").map(String::as_str), q.get("replace").is_some_and(|r| r == "1"), run, body, &tools)?
            }
            ("POST", "cancel") => {
                if let Some(s) = self.g5_get(set) {
                    s.stop.store(run.unwrap_or_else(|| s.run.load(Ordering::SeqCst)), Ordering::SeqCst);
                }
                json!({})
            }
            ("POST", "undo") => self.g5_undo(set)?,
            ("GET", "state") => self.g5_get(set).map_or_else(start, |s| s.state()),
            _ => return Ok(Reply { status: "404 Not Found", kind: "text/plain", body: b"not found".to_vec(), name: None }),
        })
    }

    /// The set `id`; with no id the one there is.
    fn g5_get(&self, id: &str) -> Option<Arc<Set>> {
        held(&self.gta5.now).clone().filter(|s| id.is_empty() || s.id == id)
    }

    /// A new set in the place of the last one, whose files go.
    pub(super) fn g5_new(&self) -> Result<Value> {
        let mut now = held(&self.gta5.now);
        ensure!(!now.as_ref().is_some_and(|s| s.busy.load(Ordering::SeqCst)), Refused(say::BUSY.into()));
        let dir = vicerpf_core::temp::folder("window")?.keep();
        let id = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        *now = Some(Arc::new(Set { state: Mutex::new(json!({ "at": "reading", "set": id })), items: Mutex::default(), busy: AtomicBool::new(false), run: AtomicU64::new(0), stop: AtomicU64::new(0), closing: self.closing.clone(), added: Mutex::default(), downloads: Mutex::default(), spare: Mutex::default(), id: id.clone(), dir }));
        Ok(json!({ "set": id }))
    }

    /// The dropped file `path`, which is `len` bytes of `r`.
    pub(super) fn g5_file(&self, r: &mut impl Read, len: u64, id: &str, path: &str) -> Result<Reply> {
        let set = self.g5_get(id);
        let to = || -> Result<PathBuf> {
            self.not_closing()?;
            let set = set.as_ref().filter(|s| s.at() == "reading").context("the file came for no mod")?;
            let to = under(&set.dir.join("in"), path)?;
            let dir = to.parent().context("a file with no folder")?;
            std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
            Ok(to)
        };
        // the body is read to its end in any case: the next request comes after it
        spool(r, len, to())?;
        ok_json(json!({}))
    }

    /// Looks at what was dropped.
    pub(super) fn g5_find(&self, id: &str) -> Result<Value> {
        let Some(set) = self.g5_get(id) else { return Ok(start()) };
        let _busy = set.take()?;
        if set.at() != "reading" {
            return Ok(set.state());
        }
        let found = safe(|| {
            let dir = set.dir.join("in");
            // a GB is to be left over
            let room = |bytes: u64| no_room(&drive(&dir), bytes.div_ceil(GB) + 1, free_space(&dir));
            // the folder is not there when nothing was sent
            Ok(match dir.is_dir().then(|| unpack::all(&dir, &set.dir.join("unpack"), &room)).transpose()? {
                Some(Unpacked::Unsafe) => Found::No(say::DAMAGED.into()),
                Some(Unpacked::NoRoom(why)) => Found::No(why),
                Some(Unpacked::Fine) | None => gta5mod::find(&dir)?,
            })
        });
        Ok(set.say(match found {
            Ok(Found::Items(mut items)) => {
                let shown: Vec<Value> = items.iter_mut().enumerate().map(|(n, item)| self.g5_shown(&set, n, item)).collect();
                *held(&set.items) = items;
                json!({ "at": "found", "items": shown })
            }
            Ok(Found::GtaVi) => json!({ "at": "gtavi" }),
            Ok(Found::No(why)) => json!({ "at": "no", "why": why }),
            Err(e) => said(&e),
        }))
    }

    /// `item` for the page. One car's handling gets the GTA VI cars it can go on.
    fn g5_shown(&self, set: &Set, n: usize, item: &mut Item) -> Value {
        let mut takers = Vec::new();
        if let Source::Handling { meta, car: Some(car) } = &item.from {
            let all = safe(|| self::takers(self.ctx(), &self.game, &set.dir, meta, car));
            // a game that can't be read says why when it is added
            takers = all.unwrap_or_default();
            item.base = takers.first().cloned().unwrap_or_else(|| "banshee".into());
        }
        let mut v = item.json(n);
        if !takers.is_empty() {
            v["bases"] = json!(takers);
        }
        v
    }

    /// Adds what `body` asks for to the mods folder the page showed: all of it or nothing. `run` is its number, when it has one.
    pub(super) fn g5_add(&self, id: &str, shown: Option<&str>, replace: bool, run: Option<u64>, body: &[u8], tools: &Tools) -> Result<Value> {
        let Some(set) = self.g5_get(id) else { return Ok(start()) };
        let _busy = set.take()?;
        if !matches!(set.at().as_str(), "found" | "failed") || !held(&set.added).is_empty() {
            return Ok(set.state());
        }
        let _adding = held(&self.adding);
        self.not_closing()?;
        if run.is_none() {
            set.stop.store(0, Ordering::SeqCst);
        }
        set.run.store(run.unwrap_or(u64::MAX), Ordering::SeqCst);
        *held(&set.downloads) = tools.downloads.map(Path::to_path_buf);
        let mut end = safe(|| self.g5_all(&set, shown, replace, body, tools)).unwrap_or_else(|e| said(&e));
        // what could not be taken out again: Try again does that first
        if end["at"] == "failed" {
            end["undo"] = json!(!held(&set.added).is_empty());
            let _ = std::fs::remove_dir_all(set.dir.join("work"));
        }
        Ok(set.say(end))
    }

    fn g5_all(&self, set: &Set, shown: Option<&str>, replace: bool, body: &[u8], tools: &Tools) -> Result<Value> {
        let asked: Vec<Value> = serde_json::from_slice(body).context("reading what to add")?;
        let items = held(&set.items).clone();
        let mut ns = BTreeSet::new();
        let mut wants = Vec::new();
        for a in &asked {
            let n = a["n"].as_u64().context("n: a number")? as usize;
            let item = items.get(n).filter(|i| i.why.is_none()).with_context(|| format!("there is nothing {n} to add"))?;
            ensure!(ns.insert(n), "{n} is there twice");
            wants.push(want(item, a)?);
        }
        ensure!(!wants.is_empty(), "nothing to add");
        self.launcher_known()?;
        // this page has no list to look at again
        let root = self.same_mods_root(shown).map_err(|_| Refused(say::LAUNCHER_CHANGED.into()))?;
        closed(&root)?;
        let maps = wants.iter().filter(|w| w.item.kind == "map").count();
        ensure!(maps < 2, Fail { why: say::ONE_MAP.into(), ..Fail::default() });
        if maps == 1 && !replace {
            if let Some(name) = in_the_way(&root)? {
                return Err(one_map(&name));
            }
        }
        room_for(&root, &wants)?;

        let of = wants.len();
        let step = |i: usize, w: &Want| Step { set, name: w.item.title.clone(), i: i + 1, of };
        let first = step(0, &wants[0]);
        first.on(0, None)?;
        self.g5_loader(shown, &root, tools.fetch)?;
        let peds = wants.iter().any(|w| w.item.kind == "ped");
        let own = if peds { self.g5_names(&|note| first.on(0, note))? } else { None };
        let ctx = own.as_ref().unwrap_or(self.ctx());

        // names nothing has: not an installed mod, a car in one, a ped made before or a car of the game
        let installed = mods::manifests(&root)?;
        let stay = installed.iter().filter(|m| !(maps == 1 && is_map(m)));
        let mut taken: BTreeSet<String> = stay.flat_map(|m| m["name"].as_str().into_iter().chain(newcar::cars_of(m))).map(str::to_lowercase).collect();
        if peds {
            let kept = kept_peds(tools.peds, &root);
            tidy_peds(&kept, &root)?;
            taken.insert(PEDS.into());
            if kept.exists() {
                taken.extend(newped::ready(&self.game, &kept)?);
            }
        }
        for w in &mut wants {
            let vehicle = matches!(w.item.from, Source::Vehicle { .. });
            let asked = std::mem::take(&mut w.name);
            for _ in 0..10 {
                let name = gta5mod::free(&asked, w.item.most(), &mut taken);
                if !vehicle || !(tools.cars)(ctx, &name)? {
                    w.name = name;
                    break;
                }
            }
            ensure!(!w.name.is_empty(), "every name like {asked} is taken");
        }

        let mut added = Vec::new();
        let mut kept = Vec::new();
        let done = wants.iter().enumerate().try_for_each(|(i, w)| {
            let (v, dir) = safe(|| self.g5_one(ctx, &root, shown, w, &step(i, w), replace, tools))?;
            added.push(v);
            if w.keep {
                // the mod is in the game: not getting the copy is no reason to take it out
                kept.push(keep(&dir, tools.downloads, &w.name).map_err(|e| eprintln!("warning: {} was not kept: {e:#}", w.name)).ok());
            }
            // the last thing can't be stopped while it goes in, so it comes out
            set.go_on(i + 1, of)
        });
        if let Err(e) = done {
            if let Err(also) = safe(|| self.g5_back(ctx, set)) {
                let both = format!("{}\nTaking it out again: {}", crate::explain(&e), crate::explain(&also));
                let left = set.old_map().unwrap_or_else(|| Fail { why: say::LEFT_IN.into(), ..Fail::default() });
                return Err(Fail { details: Some(crate::no_temp(both)), ..left }.into());
            }
            return Err(e);
        }
        // Undo needs neither, and a map can be large
        for d in ["in", "work"] {
            let _ = std::fs::remove_dir_all(set.dir.join(d));
        }
        let menu = [root.join("ViceMenu.asi"), root.join("plugins").join("ViceMenu.asi")].iter().any(|p| p.is_file());
        Ok(json!({ "at": "done", "added": added, "menu": menu, "kept": kept.iter().map(|k| k.as_ref().map(crate::shown)).collect::<Vec<_>>(), "title": null, "why": null, "details": null, "note": null, "undo": false, "replace": false }))
    }

    /// The mod loader in the mods folder, new enough for what is converted.
    fn g5_loader(&self, shown: Option<&str>, root: &Path, fetch: &dyn Fn() -> Result<Vec<u8>>) -> Result<()> {
        if !lacks_loader(root) {
            return Ok(());
        }
        let put = || {
            self.put_loader(shown, &[], fetch)?;
            // the one beside the program can be old
            if lacks_loader(root) {
                self.put_loader(shown, &fetch()?, fetch)?;
            }
            anyhow::Ok(())
        };
        put().map_err(|e| if crate::held(&e) || e.is::<Refused>() { e } else { fail(say::LOADER, Some(crate::explain(&e))) })
    }

    /// The game with the names of its files, when the window opened without them. The list is made if there is none.
    fn g5_names(&self, on: &dyn Fn(Option<&str>) -> Result<()>) -> Result<Option<Ctx>> {
        if self.ctx().names.len() > 0 {
            return Ok(None);
        }
        let load = || Names::load(self.names.clone().or_else(Names::default_path));
        let mut names = load()?;
        if names.len() == 0 {
            on(Some(say::NAMES))?;
            // the window's own start of it counts too
            let running = || held(&self.jobs).iter().find(|j| crate::gui::names_job(&j.kind) && j.running()).cloned();
            let (job, mine) = match self.start_job("names-build-quick", None, None) {
                Ok(v) => (self.job(v["id"].as_u64().context("no job")? as usize)?, true),
                Err(e) => (running().ok_or(e)?, false),
            };
            // the first names, saved early on, are enough: those of the game's peds are in vicerpf's own list
            let there = || self.list_path().and_then(|p| Names::stamp(&p)).is_some_and(|s| s.0 > 0);
            while job.running() && !there() {
                std::thread::sleep(Duration::from_millis(400));
                let far = held(&job.log).iter().skip(1).last().map_or_else(|| say::NAMES.to_string(), |l| fill(say::NAMES_AT, &[("line", l)]));
                if let Err(e) = on(Some(&far)) {
                    if mine {
                        job.stop();
                    }
                    return Err(e);
                }
            }
            names = load()?;
            ensure!(names.len() > 0, "the names of the game's files could not be made: {}", held(&job.log).last().map_or("", String::as_str));
        }
        Ok(Some(Ctx { exe: self.ctx().exe.clone(), names, failed: Default::default(), json: false, plugins: Vec::new(), overwrite: Default::default(), models: Default::default() }))
    }

    /// Converts, checks and installs one thing. Gives its line for the last screen and the folder with what was made.
    #[allow(clippy::too_many_arguments)]
    fn g5_one(&self, ctx: &Ctx, root: &Path, shown: Option<&str>, w: &Want, step: &Step, replace: bool, tools: &Tools) -> Result<(Value, PathBuf)> {
        step.on(1, None)?;
        let made = (tools.make)(ctx, &step.set.dir, root, w)?;
        step.on(2, None)?;
        let (_, report) = modpack::check_report(ctx, &self.game, &made.package, None)?;
        if !report.errors.is_empty() {
            return Err(fail(say::GENERIC, Some(crate::no_temp(report.errors.join("\n")))));
        }
        step.on(3, None)?;
        let _held = held(&self.install);
        step.set.cancelled()?;
        self.launcher_known()?;
        ensure!(self.same_mods_root(shown)? == root, Refused(say::LAUNCHER_CHANGED.into()));
        closed(root)?;
        let mut dir = made.dir.clone();
        let put = |a| held(&step.set.added).push((root.to_path_buf(), a));
        match &w.item.from {
            Source::Ped { .. } => {
                let kept = kept_peds(tools.peds, root);
                if kept.exists() {
                    newped::in_place_of(&made.dir, &kept, || newped::put_in(ctx, &self.game, &kept, root))?;
                } else {
                    mods::patiently(|| std::fs::rename(&made.dir, &kept)).with_context(|| format!("writing {}", kept.display()))?;
                    newped::put_in(ctx, &self.game, &kept, root).inspect_err(|_| drop(std::fs::remove_dir_all(&kept)))?;
                }
                dir = kept.clone();
                put(Added::Ped { name: made.name.clone(), kept });
            }
            Source::Map { .. } => {
                let pack = made.pack.as_deref().context("the map has no pack")?;
                let hash = hash_of(pack)?;
                let old = self.g5_old(step.set, root)?;
                if let Some(o) = &old {
                    let name = o.name.as_deref().unwrap_or("v.rpf");
                    if !replace {
                        return Err(one_map(name));
                    }
                    self.g5_take_map(ctx, root, o.name.as_deref())?;
                }
                // before it is in: the old map is out now, and goes back whatever comes next
                put(Added::Map { name: made.name.clone(), hash, old });
                newped::with_pack(pack, &root.join(PACK), || mods::install_from(ctx, &self.game, root, &made.package, false).map(drop))?;
            }
            Source::Vehicle { .. } | Source::Handling { .. } => {
                mods::install(ctx, &self.game, root, &made.package, false)?;
                put(Added::Mod { name: made.name.clone() });
            }
        }
        let go = (w.item.kind == "map").then(|| typed(made.go.unwrap_or_else(|| beside(w.at))));
        Ok((json!({ "kind": w.item.kind, "title": w.item.title, "name": made.name, "base": w.base, "differs": differs(w, made.came, made.lacks), "go": go }), dir))
    }

    /// The converted map in the mods folder, copied so that it can go back.
    fn g5_old(&self, set: &Set, root: &Path) -> Result<Option<Old>> {
        let pack = root.join(PACK);
        if !pack.is_file() {
            return Ok(None);
        }
        let dir = (0..).map(|n| set.dir.join(format!("old-{n}"))).find(|p| !p.exists()).unwrap();
        std::fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
        let copy = dir.join("v.rpf");
        std::fs::copy(&pack, &copy).with_context(|| format!("copying {}", pack.display()))?;
        let mut old = Old { name: None, package: None, pack: copy };
        if let Some(m) = mods::manifests(root)?.into_iter().find(is_map) {
            let name = m["name"].as_str().unwrap_or_default().to_string();
            let package = dir.join("package");
            copy_dir(&root.join("vicerpf").join("packages").join(&name), &package)?;
            std::fs::write(package.join("vicerpf-mod.json"), serde_json::to_vec_pretty(&m)?)?;
            old.name = Some(name);
            old.package = Some(package);
        }
        Ok(Some(old))
    }

    fn g5_put_old(&self, ctx: &Ctx, root: &Path, old: &Old) -> Result<()> {
        newped::with_pack(&old.pack, &root.join(PACK), || old.package.as_ref().map_or(Ok(()), |p| mods::install_from(ctx, &self.game, root, p, false).map(drop)))
    }

    /// Takes the map `name` out, its pack and its mod. When that fails, both stay.
    fn g5_take_map(&self, ctx: &Ctx, root: &Path, name: Option<&str>) -> Result<()> {
        let there = name.map(|n| listed(root, n)).transpose()?.unwrap_or(false);
        let out = || if there { mods::uninstall(ctx, &self.game, root, name.unwrap_or_default()).map(drop) } else { Ok(()) };
        let pack = root.join(PACK);
        if !pack.is_file() {
            return out();
        }
        newped::away(&pack, out)?;
        // only empty folders go, the deepest first
        for d in pack.ancestors().skip(1).take(2) {
            let _ = std::fs::remove_dir(d);
        }
        Ok(())
    }

    /// Takes one thing out of the mods folder. One that was uninstalled since is out already.
    fn g5_out(&self, ctx: &Ctx, root: &Path, a: &Added) -> Result<()> {
        match a {
            Added::Mod { name } => {
                if listed(root, name)? {
                    mods::uninstall(ctx, &self.game, root, name)?;
                }
                Ok(())
            }
            Added::Ped { name, kept } => {
                if mods::with_peds(root)?.iter().any(|w| w.name.eq_ignore_ascii_case(PEDS)) {
                    newped::take_out(ctx, &self.game, kept, root, name)
                } else if kept.exists() {
                    std::fs::remove_dir_all(kept).with_context(|| format!("removing {}", kept.display()))
                } else {
                    Ok(())
                }
            }
            Added::Map { name, hash, old } => {
                let pack = root.join(PACK);
                // somebody has put another pack there since: it stays
                if pack.is_file() && hash_of(&pack)? != *hash {
                    ensure!(old.is_none(), "{} is not the pack that was added, so the map before it can't go back", pack.display());
                    if listed(root, name)? {
                        mods::uninstall(ctx, &self.game, root, name)?;
                    }
                    return Ok(());
                }
                self.g5_take_map(ctx, root, Some(name))?;
                old.as_ref().map_or(Ok(()), |o| self.g5_put_old(ctx, root, o))
            }
        }
    }

    /// Takes out all that `set` added, the last thing first.
    fn g5_back(&self, ctx: &Ctx, set: &Set) -> Result<()> {
        let _held = held(&self.install);
        loop {
            let last = held(&set.added).last().cloned();
            let Some((root, a)) = last else { return Ok(()) };
            self.g5_out(ctx, &root, &a)?;
            held(&set.added).pop();
        }
    }

    pub(super) fn g5_undo(&self, id: &str) -> Result<Value> {
        let Some(set) = self.g5_get(id) else { return Ok(start()) };
        let _busy = set.take()?;
        let added = held(&set.added).clone();
        if added.is_empty() {
            // cancelled or failed before anything was in, or taken out already
            return Ok(if set.at() == "done" { set.say(start()) } else { set.state() });
        }
        let _adding = held(&self.adding);
        self.not_closing()?;
        let out = safe(|| {
            added.iter().try_for_each(|(root, _)| closed(root))?;
            let own = if added.iter().any(|a| matches!(a.1, Added::Ped { .. })) { self.g5_names(&|_| Ok(()))? } else { None };
            self.g5_back(own.as_ref().unwrap_or(self.ctx()), &set)
        });
        Ok(set.say(match out {
            Ok(()) => start(),
            Err(e) => {
                let mut v = said(&e);
                v["title"] = json!(say::NOT_OUT);
                if v["why"] == say::GENERIC {
                    v["why"] = json!(say::LEFT_IN);
                }
                if let Some(f) = set.old_map() {
                    (v["title"], v["why"]) = (json!(f.title), json!(f.why));
                }
                v["undo"] = json!(true);
                v
            }
        }))
    }
}

fn hash_of(file: &Path) -> Result<String> {
    Ok(mods::sha256(&std::fs::read(file).with_context(|| format!("reading {}", file.display()))?))
}

/// Whether a mod `name` is installed.
fn listed(root: &Path, name: &str) -> Result<bool> {
    Ok(mods::manifests(root)?.iter().any(|m| m["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name))))
}

/// The name of the converted map that is in the mods folder.
fn in_the_way(root: &Path) -> Result<Option<String>> {
    if !root.join(PACK).is_file() {
        return Ok(None);
    }
    let m = mods::manifests(root)?.into_iter().find(is_map);
    Ok(Some(m.and_then(|m| Some(m["name"].as_str()?.to_string())).unwrap_or_else(|| "v.rpf".into())))
}

fn one_map(name: &str) -> anyhow::Error {
    Fail { why: fill(say::MAP_IN, &[("name", name)]), replace: true, ..Fail::default() }.into()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{fake_loader, get, post, window};
    use super::*;
    use crate::gta5mod::tests::{part, vehicles, ymap_of};
    use crate::mods::tests::{a_mod, snapshot, Field};
    use vicerpf_core::hash::joaat;

    type Files = Vec<(&'static str, Vec<u8>)>;

    /// A loader that is new enough, or one from before.
    fn loader(new: bool) -> Vec<u8> {
        let mut b = fake_loader();
        if new {
            b.extend("GetFileAttributesExW".encode_utf16().flat_map(u16::to_le_bytes));
        }
        b
    }

    /// A game, and a mods folder with the loader and one mod.
    fn stage(tag: &str) -> Field {
        let mut f = Field::new(tag);
        f.ctx.names.add("some name");
        std::fs::write(f.root.join("vicerpf_mods.dll"), loader(true)).unwrap();
        f
    }

    /// The window on that game, with its launcher picked.
    fn open(f: &Field) -> App<'_> {
        let mut app = window(&f.ctx, &f.dir, true, &|_| None);
        app.launcher = std::sync::RwLock::new(Launcher::open(Some(f.root.clone()), None, None, &|_| None).unwrap());
        app
    }

    fn cars(models: &[&'static str]) -> Files {
        let all: Vec<_> = models.iter().map(|m| (*m, "", "VEHICLE_TYPE_CAR", "VC_SPORT")).collect();
        let yft = |m: &&str| match *m {
            "coolcar" => "m/coolcar.yft",
            "onecar" => "m/onecar.yft",
            _ => "m/twocar.yft",
        };
        [("m/vehicles.meta", vehicles(&all))].into_iter().chain(models.iter().map(|m| (yft(m), part(162, "")))).collect()
    }

    fn map() -> Files {
        vec![("a_model.ydr", part(165, "")), ("big_hall.ymap", ymap_of(&[joaat("a_model")]))]
    }

    fn ped() -> Files {
        ["m/cool_man/head_000_r.ydd", "m/cool_man/uppr_000_u.ydd", "m/cool_man/lowr_000_u.ydd"].map(|p| (p, part(165, ""))).to_vec()
    }

    /// Drops `files` on the window. Gives the set and what the page shows then.
    fn dropped(app: &App, files: &Files) -> (String, Value) {
        let id = app.g5_new().unwrap()["set"].as_str().unwrap().to_string();
        for (p, b) in files {
            app.g5_file(&mut &b[..], b.len() as u64, &id, p).unwrap();
        }
        let v = app.g5_find(&id).unwrap();
        (id, v)
    }

    fn found(app: &App, files: &Files) -> String {
        let (id, v) = dropped(app, files);
        assert_eq!(v["at"], "found", "{v}");
        id
    }

    type Maker<'m> = &'m dyn Fn(&Path, &Want) -> Result<Made>;

    fn tools<'t>(fetch: &'t dyn Fn() -> Result<Vec<u8>>, make: Make<'t>, peds: &'t Path) -> Tools<'t> {
        // the Downloads folder of a test is the one the peds are in
        Tools { fetch, make, cars: &|_, n| Ok(n == "my_car"), peds, downloads: peds.parent() }
    }

    fn add(app: &App, f: &Field, id: &str, replace: bool, body: Value, make: Maker) -> Value {
        add_as(app, f, id, replace, None, body, make).unwrap()
    }

    /// The add with the number `run`.
    fn add_as(app: &App, f: &Field, id: &str, replace: bool, run: Option<u64>, body: Value, make: Maker) -> Result<Value> {
        let peds = f.dir.join("peds");
        let make = |_: &Ctx, d: &Path, _: &Path, w: &Want| make(d, w);
        app.g5_add(id, f.root.to_str(), replace, run, body.to_string().as_bytes(), &tools(&|| bail!("no internet"), &make, &peds))
    }

    const HELLO: &[(&str, &[u8])] = &[("a.rpf/hello.txt", b"new")];
    /// These pass the check, and fail once something is in the place of b.rpf (`block`).
    const BOTH: &[(&str, &[u8])] = &[("a.rpf/hello.txt", b"new"), ("b.rpf/lang.json", br#"{"0x7C407083": "Edit"}"#)];

    fn block(f: &Field) {
        std::fs::create_dir_all(f.root.join("rpf/b.rpf")).unwrap();
        std::fs::write(f.root.join("rpf/b.rpf/x"), b"x").unwrap();
    }

    fn unblock(f: &Field) {
        std::fs::remove_dir_all(f.root.join("rpf/b.rpf")).unwrap();
    }

    fn a_car(dir: &Path, w: &Want, files: &[(&str, &[u8])]) -> Result<Made> {
        let out = a_mod(&dir.join("work"), &w.name, files);
        Ok(Made { dir: out.clone(), package: out, pack: None, name: w.name.clone(), came: None, go: None, lacks: Lacks::default(), _gone: None })
    }

    fn change(package: &Path, with: impl FnOnce(&mut Value)) {
        let p = package.join("vicerpf-mod.json");
        let mut m = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        with(&mut m);
        std::fs::write(p, m.to_string()).unwrap();
    }

    fn a_map(dir: &Path, w: &Want, files: &[(&str, &[u8])]) -> Result<Made> {
        let made = a_car(dir, w, files)?;
        let package = dir.join("work").join("package");
        std::fs::rename(&made.package, &package)?;
        change(&package, |m| m["description"] = format!("Adds the map {}", w.name).into());
        let pack = dir.join("work/own").join(PACK);
        let bytes = format!("the pack of {}", w.name);
        change(&package, |m| m["pack"] = mods::sha256(bytes.as_bytes()).into());
        std::fs::create_dir_all(pack.parent().unwrap())?;
        std::fs::write(&pack, bytes)?;
        Ok(Made { dir: dir.join("work"), package, pack: Some(pack), ..made })
    }

    /// The kept folder with one more ped, as `ydd::addon` leaves it.
    fn a_ped(f: &Field, w: &Want, files: &[(&str, &[u8])]) -> Result<Made> {
        let kept = kept_peds(&f.dir.join("peds"), &f.root);
        let new = kept.with_file_name("new-1");
        let dir = new.join(PEDS);
        let mut peds: Vec<Value> = Vec::new();
        if kept.exists() {
            let m: Value = serde_json::from_slice(&std::fs::read(kept.join("package/vicerpf-mod.json"))?)?;
            peds = m["peds"].as_array().unwrap().clone();
        }
        peds.push(json!({ "name": w.name, "from": "x", "own": true }));
        let pack = json!(peds).to_string();
        std::fs::create_dir_all(dir.join("own/rpf/pack/q"))?;
        std::fs::write(dir.join("own/rpf/pack/q/q.rpf"), &pack)?;
        std::fs::rename(a_mod(&new, PEDS, files), dir.join("package"))?;
        change(&dir.join("package"), |m| {
            m["peds"] = json!(peds);
            m["pack"] = mods::sha256(pack.as_bytes()).into();
        });
        Ok(Made { package: dir.join("package"), dir, pack: None, name: w.name.clone(), came: None, go: None, lacks: Lacks::default(), _gone: Some(Gone(new)) })
    }

    fn never(_: &Path, w: &Want) -> Result<Made> {
        panic!("{} was converted", w.name)
    }

    fn installed(f: &Field) -> Vec<String> {
        mods::manifests(&f.root).unwrap().iter().map(|m| m["name"].as_str().unwrap().to_string()).collect()
    }

    fn end(app: App, f: &Field) {
        drop(app);
        let _ = std::fs::remove_dir_all(&f.dir);
    }

    /// One drop, one press. The name it gets is one that nothing has, and Undo leaves the mods folder as it was.
    #[test]
    fn a_car_goes_in_and_undo_takes_it_out() {
        let f = stage("g5car");
        let app = open(&f);
        let was = snapshot(&f.root);
        let (id, v) = dropped(&app, &cars(&["coolcar"]));
        assert_eq!((&v["set"], &v["items"][0]["kind"], &v["items"][0]["name"]), (&json!(id), &json!("car"), &json!("coolcar")));
        let done = add(&app, &f, &id, false, json!([{ "n": 0, "name": "My Car", "shown": " My Car ", "base": "boxville" }]), &|d, w| {
            assert_eq!((w.shown.as_str(), w.base.as_str(), w.keep), ("My Car", "boxville", false));
            // the page shows how far it is, and nothing else starts
            let now = app.g5_get(&id).unwrap().state();
            assert_eq!((&now["at"], &now["step"], &now["i"], &now["of"]), (&json!("working"), &json!(1), &json!(1), &json!(1)));
            assert!(app.g5_new().unwrap_err().is::<Refused>() && app.g5_undo(&id).unwrap_err().is::<Refused>());
            a_car(d, w, HELLO)
        });
        assert_eq!((&done["at"], &done["menu"], &done["kept"]), (&json!("done"), &json!(false), &json!([])), "{done}");
        // the game has a my_car
        assert_eq!((&done["added"][0]["name"], &done["added"][0]["base"], &done["added"][0]["go"]), (&json!("my_car_2"), &json!("boxville"), &Value::Null));
        assert_eq!(installed(&f), ["first", "my_car_2"]);
        let dir = app.g5_get(&id).unwrap().dir.clone();
        assert!(!dir.join("in").exists() && !dir.join("work").exists());
        // a second press does nothing
        assert_eq!(add(&app, &f, &id, false, json!([{ "n": 0 }]), &never), done);
        assert_eq!(app.g5_undo(&id).unwrap()["at"], "start");
        assert_eq!(snapshot(&f.root), was);
        assert_eq!(app.g5_undo(&id).unwrap()["at"], "start");
        app.g5_new().unwrap();
        assert!(!dir.exists(), "the files of the last drop go");
        end(app, &f);
    }

    /// The converted files are kept when asked, beside those of an earlier time. Undo leaves them.
    #[test]
    fn the_converted_files_are_kept() {
        let f = stage("g5keep");
        let app = open(&f);
        let old = f.dir.join("coolcar for GTA VI");
        std::fs::create_dir(&old).unwrap();
        let id = found(&app, &cars(&["coolcar"]));
        let done = add(&app, &f, &id, false, json!([{ "n": 0, "keep": true }]), &|d, w| a_car(d, w, HELLO));
        let to = f.dir.join("coolcar for GTA VI (2)");
        assert_eq!((&done["at"], &done["kept"]), (&json!("done"), &json!([to])), "{done}");
        assert!(to.join("vicerpf-mod.json").is_file() && std::fs::read_dir(&old).unwrap().next().is_none());
        assert_eq!(app.g5_undo(&id).unwrap()["at"], "start");
        assert!(to.join("vicerpf-mod.json").is_file());
        // nowhere to put them, or nothing to copy: no half copy is left
        assert!(keep(&to, None, "x").is_err());
        assert!(keep(&f.dir.join("gone"), Some(&f.dir), "x").is_err() && !f.dir.join("x for GTA VI").exists());
        end(app, &f);
    }

    /// Whichever step fails, the mods folder is as it was and Try again works.
    #[test]
    fn a_failure_leaves_nothing() {
        let f = stage("g5fail");
        let app = open(&f);
        let id = found(&app, &cars(&["coolcar"]));
        let was = snapshot(&f.root);
        let fails: [(&str, Maker); 4] = [
            ("no good", &|_, _| bail!("no good")),
            ("vicerpf stopped: oh no", &|_, _| panic!("oh no")),
            ("lang.json", &|d, w| a_car(d, w, &[("a.rpf/hello.txt", b"new"), ("b.rpf/lang.json", b"{ not json")])),
            ("b.rpf", &|d, w| {
                block(&f);
                a_car(d, w, BOTH)
            }),
        ];
        for (what, make) in fails {
            let v = add(&app, &f, &id, false, json!([{ "n": 0 }]), make);
            assert_eq!((&v["at"], &v["why"], &v["undo"], &v["replace"]), (&json!("failed"), &json!(say::GENERIC), &json!(false), &json!(false)), "{what}: {v}");
            assert!(v["details"].as_str().unwrap().contains(what), "{what}: {v}");
            if f.root.join("rpf/b.rpf").exists() {
                unblock(&f);
            }
            assert_eq!(snapshot(&f.root), was, "{what}");
            assert!(!app.g5_get(&id).unwrap().dir.join("work").exists(), "{what}");
        }
        // what the page can't have asked for
        for body in [json!([]), json!([{ "n": 9 }]), json!([{ "n": 0 }, { "n": 0 }]), json!({})] {
            assert_eq!(add(&app, &f, &id, false, body, &never)["at"], "failed");
        }
        assert_eq!(add(&app, &f, &id, false, json!([{ "n": 0 }]), &|d, w| a_car(d, w, BOTH))["at"], "done");
        assert_eq!(installed(&f), ["first", "coolcar"]);
        end(app, &f);
    }

    #[test]
    fn two_things_go_in_together_or_not_at_all() {
        let f = stage("g5two");
        let app = open(&f);
        let id = found(&app, &cars(&["onecar", "twocar"]));
        let was = snapshot(&f.root);
        let two = json!([{ "n": 0, "name": "same" }, { "n": 1, "name": "same" }]);
        let first_is_in = || assert_eq!(installed(&f), ["first", "same"]);
        let v = add(&app, &f, &id, false, two.clone(), &|d, w| {
            if w.name == "same_2" {
                first_is_in();
                bail!("no good");
            }
            a_car(d, w, HELLO)
        });
        assert_eq!((&v["at"], &v["undo"]), (&json!("failed"), &json!(false)), "{v}");
        assert_eq!(snapshot(&f.root), was);
        // Cancel while the second one is made
        let v = add(&app, &f, &id, false, two.clone(), &|d, w| {
            if w.name == "same_2" {
                first_is_in();
                post(&app, &format!("/api/gta5/cancel?set={id}"), None, b"");
            }
            a_car(d, w, HELLO)
        });
        assert_eq!(v["at"], "start", "{v}");
        assert_eq!(snapshot(&f.root), was);

        let id = found(&app, &cars(&["onecar", "twocar"]));
        let v = add(&app, &f, &id, false, two, &|d, w| a_car(d, w, HELLO));
        assert_eq!((&v["added"][0]["name"], &v["added"][1]["name"]), (&json!("same"), &json!("same_2")), "{v}");
        assert_eq!(installed(&f), ["first", "same", "same_2"]);
        assert_eq!(app.g5_undo(&id).unwrap()["at"], "start");
        assert_eq!(snapshot(&f.root), was);
        end(app, &f);
    }

    /// The native app's Cancel can be here before the add it is for: it stops that one, and no other.
    #[test]
    fn a_cancel_that_comes_first_counts() {
        let f = stage("g5first");
        let app = open(&f);
        let was = snapshot(&f.root);
        let one = || json!([{ "n": 0 }]);
        let cancel = |id: &str, run: &str| assert_eq!(post(&app, &format!("/api/gta5/cancel?set={id}{run}"), None, b"").0, "200 OK");
        let id = found(&app, &cars(&["coolcar"]));
        cancel(&id, "&run=1");
        assert_eq!(add_as(&app, &f, &id, false, Some(1), one(), &never).unwrap()["at"], "start");
        assert_eq!(snapshot(&f.root), was);
        // while it works, by its number
        let id = found(&app, &cars(&["coolcar"]));
        let v = add_as(&app, &f, &id, false, Some(2), one(), &|d, w| {
            cancel(&id, "&run=2");
            a_car(d, w, HELLO)
        });
        assert_eq!(v.unwrap()["at"], "start");
        assert_eq!(snapshot(&f.root), was);
        // one that was for the add before this one
        let id = found(&app, &cars(&["coolcar"]));
        assert_eq!(add_as(&app, &f, &id, false, Some(3), one(), &|_, _| bail!("no good")).unwrap()["at"], "failed");
        cancel(&id, "&run=3");
        assert_eq!(add_as(&app, &f, &id, false, Some(4), one(), &|d, w| a_car(d, w, HELLO)).unwrap()["at"], "done");
        // the window's page has no numbers: its Cancel is for what works then
        let id = found(&app, &cars(&["onecar"]));
        cancel(&id, "");
        assert_eq!(add(&app, &f, &id, false, one(), &|d, w| a_car(d, w, HELLO))["at"], "done");
        // and one that came too late does not stop the page's next try
        let id = found(&app, &cars(&["twocar"]));
        assert_eq!(add(&app, &f, &id, false, one(), &|_, _| bail!("no good"))["at"], "failed");
        cancel(&id, "");
        assert_eq!(add(&app, &f, &id, false, one(), &|d, w| a_car(d, w, HELLO))["at"], "done");
        end(app, &f);
    }

    /// vicerpf is closed while it adds: it ends only after the add, which leaves the mods folder as it was. When all of it is in already,
    /// it stays. After that nothing is added or taken out any more.
    #[test]
    fn closing_waits_for_an_add_and_leaves_nothing() {
        let f = stage("g5close");
        let app = open(&f);
        let was = snapshot(&f.root);
        let id = found(&app, &cars(&["onecar", "twocar"]));
        let (say, ended) = std::sync::mpsc::channel();
        let v = add(&app, &f, &id, false, json!([{ "n": 0 }, { "n": 1 }]), &|d, w| {
            if w.name == "twocar" {
                assert_eq!(installed(&f), ["first", "onecar"]);
                let (c, say) = (app.changes(), say.clone());
                std::thread::spawn(move || {
                    drop(finish(&c, &|| false));
                    say.send(()).unwrap();
                });
                assert!(ended.recv_timeout(Duration::from_millis(500)).is_err(), "it ended during an add");
                // one that hangs is not waited for longer than the limit
                drop(finish(&app.changes(), &|| true));
            }
            a_car(d, w, HELLO)
        });
        assert_eq!(v["at"], "start", "{v}");
        assert_eq!(snapshot(&f.root), was);
        ended.recv_timeout(Duration::from_secs(10)).expect("still waiting after the add");

        let set = app.g5_get(&id).unwrap();
        assert!(set.cancelled().is_err() && set.go_on(1, 2).is_err() && set.go_on(2, 2).is_ok());
        set.stop.store(set.run.load(Ordering::SeqCst), Ordering::SeqCst);
        assert!(set.go_on(2, 2).is_err());

        app.closing.store(false, Ordering::SeqCst);
        let id = found(&app, &cars(&["coolcar"]));
        let one = || json!([{ "n": 0 }]);
        let refused = |r: Result<Value>| assert_eq!(r.unwrap_err().downcast_ref::<Refused>().unwrap().0, say::CLOSING);
        app.closing.store(true, Ordering::SeqCst);
        refused(add_as(&app, &f, &id, false, None, one(), &never));
        app.closing.store(false, Ordering::SeqCst);
        assert_eq!(add(&app, &f, &id, false, one(), &|d, w| a_car(d, w, HELLO))["at"], "done");
        app.closing.store(true, Ordering::SeqCst);
        refused(app.g5_undo(&id));
        assert_eq!(installed(&f), ["first", "coolcar"]);
        end(app, &f);
    }

    /// A map.zip gives the mod the name "map", and what is made of it goes to the folder with that name.
    #[test]
    fn no_name_is_the_folder_of_a_maps_files() {
        assert_eq!(say::plain("map.zip", 24), "map");
        assert_ne!(say::plain(MAP_FILES, 24), MAP_FILES);
    }

    /// There is room for one map. Another one takes its place only when asked to, and Undo brings the first one back.
    #[test]
    fn a_map_takes_the_place_of_a_map() {
        let f = stage("g5map");
        let app = open(&f);
        let none = snapshot(&f.root);
        let pack = || std::fs::read_to_string(f.root.join(PACK)).unwrap();
        let id = found(&app, &map());
        let v = add(&app, &f, &id, false, json!([{ "n": 0, "at": "1, 2, 3.01" }]), &|d, w| a_map(d, w, HELLO));
        assert_eq!((&v["at"], &v["added"][0]["go"]), (&json!("done"), &json!("-13 2 4")), "{v}");
        assert_eq!((installed(&f), pack()), (vec!["first".to_string(), "big_hall".into()], "the pack of big_hall".into()));
        app.g5_undo(&id).unwrap();
        assert_eq!(snapshot(&f.root), none);
        assert!(!f.root.join("rpf/pack").exists());

        // the converter's own spot goes before that
        let id = found(&app, &map());
        let v = add(&app, &f, &id, false, json!([{ "n": 0 }]), &|d, w| Ok(Made { go: Some([-176.0, 1722.0, 28.0]), ..a_map(d, w, HELLO)? }));
        assert_eq!(v["added"][0]["go"], "-176 1722 28", "{v}");
        let usual = v["added"][0]["differs"].as_array().unwrap().clone();
        let one = snapshot(&f.root);
        let id = found(&app, &map());
        let next = json!([{ "n": 0, "name": "next" }]);
        let v = add(&app, &f, &id, false, next.clone(), &never);
        assert_eq!((&v["why"], &v["replace"]), (&json!("You have a converted map in already: big_hall. Only one fits."), &json!(true)), "{v}");
        assert_eq!(snapshot(&f.root), one);
        let v = add(&app, &f, &id, true, next.clone(), &|d, w| {
            block(&f);
            a_map(d, w, BOTH)
        });
        assert_eq!((&v["at"], &v["undo"]), (&json!("failed"), &json!(false)), "{v}");
        unblock(&f);
        assert_eq!(snapshot(&f.root), one);
        let v = add(&app, &f, &id, true, next, &|d, w| a_map(d, w, BOTH));
        assert_eq!(v["at"], "done", "{v}");
        assert_eq!((installed(&f), pack()), (vec!["first".to_string(), "next".into()], "the pack of next".into()));
        assert_eq!(app.g5_undo(&id).unwrap()["at"], "start");
        assert_eq!(snapshot(&f.root), one);

        // the same name again is free: the map that has it goes
        let id = found(&app, &map());
        let v = add(&app, &f, &id, true, json!([{ "n": 0 }]), &|d, w| Ok(Made { lacks: Lacks { lost: true, unseen: Some(2338.0), plain: Some(1257.0) }, ..a_map(d, w, HELLO)? }));
        assert_eq!(v["added"][0]["name"], "big_hall", "{v}");
        // this one has ground that shows nothing ground that is plain and collision that is left out, which are three lines more
        let more = v["added"][0]["differs"].as_array().unwrap();
        assert_eq!((&more[..usual.len()], more.len()), (&usual[..], usual.len() + 3));
        assert_eq!(more[usual.len()], "You can walk on about 2340 square meters of this map where nothing is drawn, so buildings can seem to float above GTA VI's ground there. It's most likely with a mod that only changes the buildings.");
        assert_eq!(more[usual.len() + 1], "About 1260 square meters of this map's ground are plain gray, because the mod doesn't bring how it looks. It's most likely with a mod that only changes the buildings.");
        assert_eq!(more[usual.len() + 2], "This map has collision that vicerpf couldn't place, so you may fall through a floor or walk through a wall.");
        app.g5_undo(&id).unwrap();
        assert_eq!(snapshot(&f.root), one);
        end(app, &f);
    }

    /// A pack that no installed mod brought is in the way as well, and comes back too.
    #[test]
    fn a_map_that_was_put_there_by_hand_comes_back() {
        let f = stage("g5hand");
        let app = open(&f);
        std::fs::create_dir_all(f.root.join("rpf/pack/v")).unwrap();
        std::fs::write(f.root.join(PACK), b"by hand").unwrap();
        let was = snapshot(&f.root);
        let id = found(&app, &map());
        let v = add(&app, &f, &id, false, json!([{ "n": 0 }]), &never);
        assert_eq!(v["why"], "You have a converted map in already: v.rpf. Only one fits.");
        assert_eq!(add(&app, &f, &id, true, json!([{ "n": 0 }]), &|d, w| a_map(d, w, HELLO))["at"], "done");
        assert_eq!(app.g5_undo(&id).unwrap()["at"], "start");
        assert_eq!(snapshot(&f.root), was);
        end(app, &f);
    }

    /// The new map can't go in and the old one can't go back: the window says where a copy is, and Try again puts it back.
    #[test]
    fn a_map_that_cannot_go_back_is_not_lost() {
        let f = stage("g5spare");
        let app = open(&f);
        let id = found(&app, &map());
        add(&app, &f, &id, false, json!([{ "n": 0 }]), &|d, w| a_map(d, w, HELLO));
        let one = snapshot(&f.root);
        // no pack can be written while this is there
        let stop = f.root.join(PACK).with_extension(format!("rpf.{}-0.partial", std::process::id()));
        let blocked = |d: &Path, w: &Want| {
            std::fs::create_dir_all(&stop).unwrap();
            a_map(d, w, HELLO)
        };
        let next = json!([{ "n": 0, "name": "next" }]);
        let id = found(&app, &map());
        let v = add(&app, &f, &id, true, next.clone(), &blocked);
        let copy = f.dir.join("big_hall for GTA VI");
        let says = json!(format!("Press Try again to put it back. There's a copy in {}.", copy.display()));
        assert_eq!((&v["at"], &v["title"], &v["why"], &v["undo"], &v["replace"]), (&json!("failed"), &json!(say::OLD_MAP), &says, &json!(true), &json!(false)), "{v}");
        assert_eq!(installed(&f), ["first"]);
        assert_eq!(std::fs::read_to_string(copy.join("v.rpf")).unwrap(), "the pack of big_hall");
        assert!(copy.join("package/vicerpf-mod.json").is_file());
        // still not, and there is no second copy
        let v = app.g5_undo(&id).unwrap();
        assert_eq!((&v["at"], &v["title"], &v["why"], &v["undo"]), (&json!("failed"), &json!(say::OLD_MAP), &says, &json!(true)), "{v}");
        assert!(!f.dir.join("big_hall for GTA VI (2)").exists());
        std::fs::remove_dir(&stop).unwrap();
        assert_eq!(app.g5_undo(&id).unwrap()["at"], "start");
        assert_eq!(snapshot(&f.root), one);

        // with no Downloads folder the set's own copy is the one, and the next drop leaves it
        let id = found(&app, &map());
        let dir = app.g5_get(&id).unwrap().dir.clone();
        let peds = f.dir.join("peds");
        let make = |_: &Ctx, d: &Path, _: &Path, w: &Want| blocked(d, w);
        let v = app.g5_add(&id, f.root.to_str(), true, None, next.to_string().as_bytes(), &Tools { downloads: None, ..tools(&|| bail!("no internet"), &make, &peds) }).unwrap();
        assert_eq!(v["why"], json!(format!("Press Try again to put it back. There's a copy in {}.", dir.join("old-0").display())), "{v}");
        app.g5_new().unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("old-0/v.rpf")).unwrap(), "the pack of big_hall");
        std::fs::remove_dir_all(&dir).unwrap();
        end(app, &f);
    }

    /// Uninstall under Changes takes the pack of a map or of peds too, but not one that was put there by hand.
    #[test]
    fn uninstall_takes_the_pack_too() {
        let f = stage("g5unin");
        let app = open(&f);
        let none = snapshot(&f.root);
        let uninstall = |name: &str| post(&app, &format!("/api/uninstall?name={name}"), Some(&f.root), b"");
        let one = json!([{ "n": 0 }]);
        let id = found(&app, &map());
        add(&app, &f, &id, false, one.clone(), &|d, w| a_map(d, w, HELLO));
        let with_map = snapshot(&f.root);
        let id = found(&app, &ped());
        add(&app, &f, &id, false, one.clone(), &|_, w| a_ped(&f, w, HELLO));
        let was = snapshot(&f.root);
        assert_ne!(uninstall("nothing").0, "200 OK");
        assert_eq!(snapshot(&f.root), was);
        assert_eq!(uninstall(PEDS).0, "200 OK");
        assert_eq!(snapshot(&f.root), with_map);
        assert_eq!(uninstall("big_hall").0, "200 OK");
        assert_eq!(snapshot(&f.root), none);
        assert!(!f.root.join("rpf/pack").exists());
        // Undo after it has nothing left to do
        assert_eq!(app.g5_undo(&id).unwrap()["at"], "start");
        assert_eq!(snapshot(&f.root), none);

        let id = found(&app, &map());
        add(&app, &f, &id, false, one, &|d, w| a_map(d, w, HELLO));
        std::fs::write(f.root.join(PACK), b"by hand").unwrap();
        assert_eq!(uninstall("big_hall").0, "200 OK");
        assert_eq!(std::fs::read(f.root.join(PACK)).unwrap(), b"by hand");
        assert_eq!(app.g5_undo(&id).unwrap()["at"], "start");
        assert_eq!(std::fs::read(f.root.join(PACK)).unwrap(), b"by hand");
        end(app, &f);
    }

    /// Every ped made so far is in one mod. One that fails leaves the others, in the kept folder too.
    #[test]
    fn a_ped_joins_the_ones_before_it() {
        let f = stage("g5ped");
        let app = open(&f);
        let kept = kept_peds(&f.dir.join("peds"), &f.root);
        let peds = || mods::with_peds(&f.root).unwrap().into_iter().map(|w| (w.name, w.peds)).collect::<Vec<_>>();
        let none = snapshot(&f.root);
        let one = json!([{ "n": 0 }]);
        let id = found(&app, &ped());
        let v = add(&app, &f, &id, false, one.clone(), &|_, w| {
            block(&f);
            a_ped(&f, w, BOTH)
        });
        assert_eq!(v["at"], "failed", "{v}");
        unblock(&f);
        assert!(snapshot(&f.root) == none && !kept.exists());
        let v = add(&app, &f, &id, false, one.clone(), &|_, w| a_ped(&f, w, HELLO));
        assert_eq!((&v["at"], &v["added"][0]["name"]), (&json!("done"), &json!("cool_man")), "{v}");
        assert_eq!(peds(), [(PEDS.to_string(), vec!["cool_man".to_string()])]);
        assert!(f.root.join("rpf/pack/q/q.rpf").is_file());
        assert_eq!(app.g5_undo(&id).unwrap()["at"], "start");
        assert!(snapshot(&f.root) == none && !kept.exists());

        let id = found(&app, &ped());
        add(&app, &f, &id, false, one.clone(), &|_, w| a_ped(&f, w, HELLO));
        let (was, folder) = (snapshot(&f.root), snapshot(&kept));
        // the same ped again gets a name of its own
        let id = found(&app, &ped());
        let v = add(&app, &f, &id, false, one.clone(), &|_, w| {
            block(&f);
            a_ped(&f, w, BOTH)
        });
        assert_eq!(v["at"], "failed", "{v}");
        unblock(&f);
        assert!(snapshot(&f.root) == was && snapshot(&kept) == folder);
        let v = add(&app, &f, &id, false, one, &|_, w| a_ped(&f, w, HELLO));
        assert_eq!(v["added"][0]["name"], "cool_man_2", "{v}");
        assert_eq!(peds(), [(PEDS.to_string(), vec!["cool_man".to_string(), "cool_man_2".into()])]);
        // Undo makes the pack again, and this one is none: it says so, and all stays
        let (was, folder) = (snapshot(&f.root), snapshot(&kept));
        let v = app.g5_undo(&id).unwrap();
        assert_eq!((&v["at"], &v["title"], &v["why"], &v["undo"]), (&json!("failed"), &json!(say::NOT_OUT), &json!(say::LEFT_IN), &json!(true)), "{v}");
        assert!(snapshot(&f.root) == was && snapshot(&kept) == folder);
        let beside: Vec<_> = std::fs::read_dir(kept.parent().unwrap()).unwrap().flatten().map(|d| d.file_name()).collect();
        assert_eq!(beside, [PEDS], "nothing is left beside it");
        end(app, &f);
    }

    #[test]
    fn the_kept_peds_are_put_in_order() {
        let f = stage("g5tidy");
        let kept = kept_peds(&f.dir.join("peds"), &f.root);
        assert_ne!(kept, kept_peds(&f.dir.join("peds"), &f.dir.join("other")), "each mods folder has its own");
        tidy_peds(&kept, &f.root).unwrap();
        // the mod is installed, and a stopped run left the folder under another name
        let m = a_mod(&f.dir, PEDS, HELLO);
        change(&m, |m| m["peds"] = json!([{ "name": "one", "from": "x", "own": true }]));
        std::fs::create_dir_all(m.join("own/rpf/pack/q")).unwrap();
        std::fs::write(m.join("own/rpf/pack/q/q.rpf"), b"pack").unwrap();
        mods::install(&f.ctx, &f.dir.join("game"), &f.root, &m, false).unwrap();
        let old = kept.with_file_name(format!("{PEDS}.old-1"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("a"), b"a").unwrap();
        tidy_peds(&kept, &f.root).unwrap();
        assert!(kept.join("a").is_file() && !old.exists());
        tidy_peds(&kept, &f.root).unwrap();
        assert!(kept.exists());
        mods::uninstall(&f.ctx, &f.dir.join("game"), &f.root, PEDS).unwrap();
        tidy_peds(&kept, &f.root).unwrap();
        assert!(!kept.exists(), "their mod was taken out");
        let _ = std::fs::remove_dir_all(&f.dir);
    }

    #[test]
    fn the_loader_is_downloaded_when_it_is_missing_or_old() {
        let f = stage("g5loader");
        let app = open(&f);
        let dll = f.root.join("vicerpf_mods.dll");
        let make = |_: &Ctx, d: &Path, _: &Path, w: &Want| a_car(d, w, HELLO);
        let press = |id: &str, fetch: &dyn Fn() -> Result<Vec<u8>>| app.g5_add(id, f.root.to_str(), false, None, br#"[{"n":0}]"#, &tools(fetch, &make, &f.dir)).unwrap();
        for before in [None, Some(loader(false))] {
            match &before {
                Some(b) => std::fs::write(&dll, b).unwrap(),
                None => std::fs::remove_file(&dll).unwrap(),
            }
            let id = found(&app, &cars(&["coolcar"]));
            let was = snapshot(&f.root);
            let v = press(&id, &|| bail!("no internet"));
            assert_eq!((&v["at"], &v["why"]), (&json!("failed"), &json!(say::LOADER)), "{v}");
            assert!(v["details"].as_str().unwrap().contains("no internet"));
            assert_eq!(snapshot(&f.root), was);
            assert_eq!(press(&id, &|| Ok(loader(true)))["at"], "done");
            assert_eq!(std::fs::read(&dll).unwrap(), loader(true));
            app.g5_undo(&id).unwrap();
        }
        end(app, &f);
    }

    /// The game holds the loader open while it runs.
    #[cfg(windows)]
    #[test]
    fn a_running_game_is_to_be_closed_first() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = stage("g5runs");
        let app = open(&f);
        let hold = || std::fs::OpenOptions::new().read(true).share_mode(1).open(f.root.join("vicerpf_mods.dll")).unwrap();
        let id = found(&app, &cars(&["coolcar"]));
        let was = snapshot(&f.root);
        let runs = hold();
        assert_eq!(add(&app, &f, &id, false, json!([{ "n": 0 }]), &never)["why"], say::CLOSE);
        drop(runs);
        assert_eq!(snapshot(&f.root), was);
        assert_eq!(add(&app, &f, &id, false, json!([{ "n": 0 }]), &|d, w| a_car(d, w, HELLO))["at"], "done");
        let runs = hold();
        let v = app.g5_undo(&id).unwrap();
        assert_eq!((&v["title"], &v["why"], &v["undo"]), (&json!(say::NOT_OUT), &json!(say::CLOSE), &json!(true)), "{v}");
        assert_eq!(installed(&f), ["first", "coolcar"]);
        drop(runs);
        assert_eq!(app.g5_undo(&id).unwrap()["at"], "start");
        assert_eq!(snapshot(&f.root), was);
        end(app, &f);
    }

    #[test]
    fn nothing_goes_into_a_folder_that_was_not_shown() {
        let f = stage("g5shown");
        let make = |_: &Ctx, d: &Path, _: &Path, w: &Want| never(d, w);
        let was = snapshot(&f.root);
        let press = |app: &App, shown: Option<&str>| {
            let id = found(app, &cars(&["coolcar"]));
            let v = app.g5_add(&id, shown, false, None, br#"[{"n":0}]"#, &tools(&|| bail!("no internet"), &make, &f.dir)).unwrap();
            assert_eq!(v["at"], "failed", "{v}");
            v["why"].as_str().unwrap().to_string()
        };
        let app = window(&f.ctx, &f.dir, true, &|_| None);
        assert_eq!(press(&app, f.root.to_str()), say::NO_LAUNCHER);
        let app = open(&f);
        assert_eq!(press(&app, None), say::LAUNCHER_CHANGED);
        assert_eq!(press(&app, Some("elsewhere")), say::LAUNCHER_CHANGED);
        assert_eq!(snapshot(&f.root), was);
        end(app, &f);
    }

    /// The page's own calls, and a drop that can't be added.
    #[test]
    fn a_drop_that_is_no_mod_gets_an_answer() {
        let f = stage("g5no");
        let app = open(&f);
        assert_eq!(get(&app, "/api/gta5/state?set="), start());
        assert_eq!(app.g5_undo("none").unwrap(), start());
        let (status, body) = post(&app, "/api/gta5/new?", None, b"");
        assert_eq!(status, "200 OK");
        let id = serde_json::from_str::<Value>(&body).unwrap()["set"].as_str().unwrap().to_string();
        assert_eq!(get(&app, &format!("/api/gta5/state?set={id}"))["at"], "reading");
        assert!(app.g5_file(&mut &b"x"[..], 1, &id, "../out.txt").is_err());
        app.g5_file(&mut &b"hi"[..], 2, &id, "readme.txt").unwrap();
        let (_, body) = post(&app, &format!("/api/gta5/find?set={id}"), None, b"");
        let v: Value = serde_json::from_str(&body).unwrap();
        assert!(v["at"] == "no" && !v["why"].as_str().unwrap().is_empty(), "{v}");
        assert_eq!(get(&app, &format!("/api/gta5/state?set={id}")), v);
        assert_eq!(add(&app, &f, &id, false, json!([{ "n": 0 }]), &never), v);
        assert!(app.g5_file(&mut &b"x"[..], 1, &id, "late.txt").is_err(), "it was looked at already");
        assert_eq!(dropped(&app, &vec![("vicerpf-mod.json", b"{}".to_vec())]).1["at"], "gtavi");
        assert_eq!(get(&app, &format!("/api/gta5/state?set={id}")), start(), "that set is gone");
        assert_eq!(post(&app, "/api/gta5/other?", None, b"").0, "404 Not Found");
        end(app, &f);
    }

    /// A `.7z` is unpacked first, and goes in like any other drop.
    #[cfg(windows)]
    #[test]
    fn a_car_in_a_7z_goes_in() {
        let files = cars(&["coolcar"]);
        let all: Vec<_> = files.iter().map(|(p, b)| (*p, b'0', b.as_slice())).collect();
        let Some(packed) = crate::unpack::tests::a_7z(&all) else { return eprintln!("this Windows makes no .7z") };
        let f = stage("g57z");
        let app = open(&f);
        let (id, v) = dropped(&app, &vec![("Some Car.7z", packed)]);
        assert_eq!((&v["at"], &v["items"][0]["name"]), (&json!("found"), &json!("coolcar")), "{v}");
        assert_eq!(add(&app, &f, &id, false, json!([{ "n": 0 }]), &|d, w| a_car(d, w, HELLO))["at"], "done");
        let bad = crate::unpack::tests::a_7z(&[("../x.txt", b'0', b"x")]).unwrap();
        let v = dropped(&app, &vec![("a.7z", bad)]).1;
        assert_eq!((&v["at"], &v["why"]), (&json!("no"), &json!(say::DAMAGED)));
        end(app, &f);
    }

    fn item(from: Source) -> Item {
        let (kind, bases): (_, &[&str]) = if matches!(from, Source::Vehicle { .. }) { ("car", &["banshee", "feroci", "boxville"]) } else { ("ped", &["a man", "a woman"]) };
        Item { kind, title: "Cool".into(), name: "cool".into(), shown: "Cool".into(), base: bases[0].into(), bases, colour: Some("#c81e1e"), secs: 1, why: None, from }
    }

    #[test]
    fn a_car_says_how_it_drives_and_how_its_body_came_over() {
        let of = |meta, came| differs(&want(&item(Source::Vehicle { meta, handling: None, yft: String::new(), hi: None, model: "car".into() }), &json!({ "base": "boxville" })).unwrap(), came, Lacks::default());
        let (body, whole) = (of(None, None), of(Some(String::new()), None));
        assert_eq!(body.iter().filter(|l| !whole.contains(l)).collect::<Vec<_>>(), ["It drives like the boxville. A handling file in the mod isn't used."]);
        // one that had to grow or shrink a lot says so, also when it is a whole car
        let with = |size, lost| of(Some(String::new()), Some(Came { size, lost })).into_iter().filter(|l| !whole.contains(l)).collect::<Vec<_>>();
        let sized = |size| with(size, 0.0);
        assert_eq!(sized(1.386), ["Its body is 139% of its own size, so that its wheels fit the boxville's."]);
        assert_eq!(sized(0.8), ["Its body is 80% of its own size, so that its wheels fit the boxville's."]);
        assert!(sized(1.0).is_empty() && sized(1.14).is_empty() && sized(0.86).is_empty());
        // and so does one with more triangles than fit
        assert_eq!(with(1.0, 0.411), ["Its body has more triangles than fit. 41% of them are left out, so it can have holes."]);
        assert!(with(1.0, 0.009).is_empty());
        // the rear doors open only on the one that has some
        let shut = |base: &str| {
            let car = item(Source::Vehicle { meta: None, handling: None, yft: String::new(), hi: None, model: "car".into() });
            differs(&want(&car, &json!({ "base": base })).unwrap(), None, Lacks::default()).iter().any(|l| l == "The rear doors of a 4-door car don't open.")
        };
        assert_eq!(["banshee", "feroci", "boxville"].map(shut), [true, false, true]);
        // a bike has no rear doors, and its lamps aren't talked about
        let mut bike = item(Source::Vehicle { meta: None, handling: None, yft: String::new(), hi: None, model: "bike".into() });
        assert!(whole.iter().any(|l| l == say::LAMPS));
        bike.kind = "bike";
        let bike = differs(&want(&bike, &json!({})).unwrap(), None, Lacks::default());
        assert_eq!(bike, [say::PLAIN_COLOR, "The wheels, sound and tuning parts are those of the banshee.", "It drives like the banshee. A handling file in the mod isn't used."]);
    }

    #[test]
    fn what_was_typed_is_taken_when_it_can_be() {
        let car = item(Source::Vehicle { meta: Some(String::new()), handling: None, yft: String::new(), hi: None, model: "cool".into() });
        let w = want(&car, &json!({})).unwrap();
        assert_eq!((w.name.as_str(), w.shown.as_str(), w.base.as_str(), w.turn, w.lamps, w.keep, w.at), ("cool", "Cool", "banshee", 0.0, true, false, [-2426.2, -5771.2, 3.12]));
        assert!(w.colour.is_some());
        // no color at all is the one the car has in the game
        for none in ["", " "] {
            assert_eq!(want(&car, &json!({ "colour": none })).unwrap().colour, None);
        }
        assert_eq!(want(&car, &json!({ "colour": "#010203" })).unwrap().colour, addon::colour("#010203").ok());
        let w = want(&car, &json!({ "name": "  A Very Long Name Of A Car ", "base": "stanier", "colour": "zz", "turn": "90", "lamps": false, "keep": true, "at": "1,2  -3.5" })).unwrap();
        assert!(w.name.len() <= 15 && w.name.starts_with("a_very"), "{}", w.name);
        assert_eq!((w.base.as_str(), w.colour, w.turn, w.lamps, w.keep, w.at), ("banshee", None, 90.0, false, true, [1.0, 2.0, -3.5]));
        assert_eq!(want(&car, &json!({ "name": "!!!", "turn": "x" })).unwrap().name, "cool");
        for at in ["1 2", "1 2 3 4", "1 2 x", "1 2 inf"] {
            assert_eq!(want(&car, &json!({ "at": at })).map(drop).unwrap_err().to_string(), "The spot needs three numbers: x y z.");
        }
        assert_eq!(want(&item(Source::Ped { at: String::new() }), &json!({ "base": "a woman" })).unwrap().base, "a woman");
    }

    /// What is said in this file and in `gta5mod` comes from `gta5texts`, or the app couldn't say it in another language.
    #[test]
    fn every_sentence_is_in_the_list_of_texts() {
        for (file, code) in [("gta5add.rs", include_str!("gta5add.rs")), ("gta5mod.rs", include_str!("gta5mod.rs"))] {
            let code = code.replace("\r\n", "\n");
            let (code, _) = code.split_once("mod tests {").unwrap();
            // what a mod's own files say, and what is written into a package
            let ours = ["Adds the map ", "The handling of {}, from a GTA V mod"];
            let found: Vec<&str> = code.lines().filter(|l| !l.trim_start().starts_with("//")).flat_map(|l| l.split('"').skip(1).step_by(2)).filter(|t| t.starts_with(|c: char| c.is_ascii_uppercase()) && t.contains(' ') && !ours.contains(t)).collect();
            assert!(found.is_empty(), "{file}: {found:?}");
        }
        // the window's own checks that adding a mod goes through
        let code = include_str!("gui.rs").replace("\r\n", "\n");
        for name in ["not_closing", "same_mods_root", "launcher_known", "put_loader"] {
            let (_, body) = code.split_once(&format!("    fn {name}(&self")).unwrap();
            let (body, _) = body.split_once("\n    }\n").unwrap();
            assert!(body.contains("ensure!") == (name != "put_loader") && !body.contains('"'), "{name}: {body}");
        }
    }

    #[test]
    fn the_sentences_of_the_page() {
        assert_eq!(no_room("C:", 6, Some(6 * GB)), None);
        assert_eq!(no_room("C:", 6, None), None);
        assert_eq!(no_room("C:", 6, Some(6 * GB - 1)).unwrap(), "Drive C: needs 6 GB free, it has 5 GB.");
        assert_eq!(no_room("C:", 1, Some(5)).unwrap(), "Drive C: needs 1 GB free, it has less than 1 GB.");
        assert_eq!(typed(beside([-2426.2, -5771.2, 3.12])), "-2440 -5771 4");
        assert_eq!(said(&Cancelled.into()), start());
        assert_eq!(said(&anyhow::Error::from(Refused("no".into())).context("more"))["why"], "no");
        // a map that only moves GTA V's own objects says so
        assert_eq!(said(&mapmod::only_stock().context("more"))["why"], say::MOVES);
        // and so does one over a limit, without the command's options
        let v = said(&anyhow::Error::from(crate::groundcut::large()).context("--whole-ground"));
        assert_eq!((&v["why"], &v["details"]), (&json!("This map is too large, so it can't be added."), &Value::Null));
        let v = said(&anyhow::anyhow!("deep").context("top"));
        assert_eq!((&v["why"], &v["replace"]), (&json!(say::GENERIC), &json!(false)));
        assert!(v["details"].as_str().unwrap().contains("deep"));
        assert_eq!(said(&one_map("x"))["replace"], true);
    }

    #[test]
    fn one_car_is_cut_out_of_a_handling_file() {
        let one = |n: &str, m: u32| format!("<Item type=\"CHandlingData\"><handlingName>{n}</handlingName><fMass value=\"{m}\"/></Item>");
        let meta = format!("\u{feff}<CHandlingDataMgr><HandlingData>{}{}{}</HandlingData></CHandlingDataMgr>", one("COOL", 1), one("OTHER", 2), one("COOL", 3));
        assert_eq!(one_car(&meta, "cool").unwrap(), format!("<CHandlingDataMgr><HandlingData>{}</HandlingData></CHandlingDataMgr>", one("COOL", 3)));
        assert!(one_car(&meta, "gone").is_err());
    }
}
