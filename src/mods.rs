//! Mod packages and the installed set: `vicerpf mod init | install | uninstall | list | order`.
//!
//! A mod is a folder of files laid out like the package (as `mod pack` takes them: loose files and
//! converted forms) with a manifest, `vicerpf-mod.json`:
//!
//! ```json
//! { "name": "my-mod", "version": "1.0", "author": "", "description": "",
//!   "build": "1.0.2.1", "files": ["data.rpf/data/lang/american_final.rpf/global.json"] }
//! ```
//!
//! `build` is the game version the mod was made for (the game's appxmanifest.xml Identity Version).
//! Installed mods live in `<mods>/vicerpf/packages/<name>`, their load order in
//! `<mods>/vicerpf/mods.json`. Every change deploys: the archives all installed mods go into are
//! rebuilt together, in load order, into `<mods>/rpf` (where the mod loader looks), and archives no
//! longer needed are deleted. A later mod wins where two change the same thing; converted forms
//! merge (a text table per label, a dictionary per texture, an AWC per stream), raw files do not. Of a
//! raw file and converted edits of one entry the load order decides: a raw file replaces what the
//! mods before it did, and edits of later mods are applied on top of it (`conflicts`).
//! Uninstalling the last mod removes everything the manager made. A mod that is off is in `<mods>/vicerpf/off/<name>`,
//! and nowhere else (`off`).

use crate::modpack::{self, Small};
use crate::said::coded;
use crate::{newcar, Ctx};
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use vicerpf_core::platform::PLATFORMS;
use vicerpf_core::write;

pub(crate) mod off;
pub(crate) mod own;
pub(crate) mod writes;

pub const MANIFEST: &str = "vicerpf-mod.json";

/// The layer the game runs under (`--layer`): it decides the default mods folder. The loader works the same
/// under each (it finds the game by its image's name or PDB name).
#[derive(Clone, Copy, Debug, PartialEq, clap::ValueEnum)]
pub enum Layer {
    Victory,
    Larp,
    Darner,
    Vodka,
}
impl Layer {
    pub const ALL: [Layer; 4] = [Layer::Victory, Layer::Larp, Layer::Darner, Layer::Vodka];

    /// The name `--layer` takes.
    pub fn id(self) -> &'static str {
        match self {
            Layer::Victory => "victory",
            Layer::Larp => "larp",
            Layer::Darner => "darner",
            Layer::Vodka => "vodka",
        }
    }

    /// The name its players know.
    pub fn name(self) -> &'static str {
        match self {
            Layer::Victory => "VIctory",
            Layer::Vodka => "VODKA",
            l => l.id(),
        }
    }

    pub fn from_id(id: &str) -> Option<Layer> {
        Layer::ALL.into_iter().find(|l| l.id() == id)
    }
}

static LAYER: std::sync::OnceLock<Layer> = std::sync::OnceLock::new();
pub fn set_layer(l: Layer) {
    let _ = LAYER.set(l);
}

/// The layer `--layer` named, if it was given.
pub fn layer() -> Option<Layer> {
    LAYER.get().copied()
}

/// The mods folder the loader reads, by each layer's own rule (as ViceHook's install.ps1 finds them).
/// VIctory (the default): `mods` in the folder `VICTORY_HOME` names when it is set (VIctory's home moved, as
/// its README tells people with a full C: drive), else %LOCALAPPDATA%\victory\mods. larp:
/// %LOCALAPPDATA%\larp\mods. darner: %LOCALAPPDATA%\darner\mods, also with DARNER_HOME set: that moves its data, and it loads no
/// mods from there, unless darner itself is in it (`darners_own`). VODKA: LARP_MODS_DIR (its other folder is beside vodka.exe: give --mods).
/// For darner it prints, once, which mods are still where 0.18.0 put them (`left_behind`).
pub fn default_root() -> Result<PathBuf> {
    let (layer, env) = (*LAYER.get().unwrap_or(&Layer::Victory), |k: &str| std::env::var_os(k));
    let root = layer_root(layer, env)?;
    static SAID: std::sync::Once = std::sync::Once::new();
    if layer == Layer::Darner {
        SAID.call_once(|| {
            if let Some(w) = left_behind(&root, env) {
                eprintln!("warning: {w}");
            }
        });
    }
    Ok(root)
}

/// `--mods`: refused with %LOCALAPPDATA% (or another variable that is set) still in it. Only Command Prompt fills those in, and a
/// folder with that very name would be made here, which no launcher loads mods from. An empty one is refused too: it would be the
/// folder vicerpf runs in.
pub fn folder_arg() -> impl clap::builder::TypedValueParser<Value = PathBuf> {
    use clap::builder::TypedValueParser;
    clap::builder::PathBufValueParser::new().try_map(filled)
}

/// The same for `diff --mods`, where an empty one is the launcher's own folder.
pub fn folder_or_usual() -> impl clap::builder::TypedValueParser<Value = PathBuf> {
    use clap::builder::TypedValueParser;
    clap::builder::OsStringValueParser::new().try_map(|v| filled(v.into()))
}

fn filled(path: PathBuf) -> Result<PathBuf, String> {
    unfilled(&path.to_string_lossy(), |k| std::env::var_os(k).is_some()).map_or(Ok(path), Err)
}

fn unfilled(path: &str, set: impl Fn(&str) -> bool) -> Option<String> {
    let name = path.split('%').find(|n| !n.is_empty() && !n.contains(['/', '\\']) && path.contains(&format!("%{n}%")) && set(n))?;
    let (left, word) = (format!("%{name}%"), |c: char| c.is_alphanumeric() || c == '_');
    // PowerShell takes a name up to the first character that is no letter, digit or _, unless it is in braces
    let braces = !name.chars().all(word) || path.split(&left).skip(1).any(|after| after.starts_with(word));
    let put = if braces { format!("${{env:{name}}}") } else { format!("$env:{name}") };
    Some(format!("only Command Prompt fills in {left}. In PowerShell, write \"{}\"", path.replace(&left, &put)))
}

/// DARNER_HOME\mods, when darner loads mods from it. By its code it looks beside darner.exe and one folder up, before its usual folder,
/// so that is when darner.exe is in DARNER_HOME or in a folder right in it.
fn darners_own(home: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let home = PathBuf::from(home.filter(|v| !v.is_empty())?);
    let has = |d: &Path| d.join("darner.exe").is_file();
    (has(&home) || std::fs::read_dir(&home).is_ok_and(|d| d.flatten().any(|e| has(&e.path())))).then(|| home.join("mods"))
}

/// vicerpf 0.18.0 and older took DARNER_HOME\mods for darner's mods folder. What to say when it holds mods that are not in `root`,
/// the one in use: nothing is moved or deleted, so it is said until each one is installed again or gone from there.
pub(crate) fn left_behind(root: &Path, env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<String> {
    let old = PathBuf::from(env("DARNER_HOME").filter(|v| !v.is_empty())?).join("mods");
    let same = |a: &Path, b: &Path| a == b || a.canonicalize().is_ok_and(|a| b.canonicalize().is_ok_and(|b| a == b));
    if same(&old, root) || darners_own(env("DARNER_HOME")).is_some() {
        return None;
    }
    // a list that can't be read has nothing to name
    let names = |d: &Path| -> Vec<String> { State::load(d).map(|s| s.every().iter().map(|(m, _)| State::name(m).to_string()).collect()).unwrap_or_default() };
    let now = names(root);
    let left: Vec<String> = names(&old).into_iter().filter(|n| !now.iter().any(|m| m.eq_ignore_ascii_case(n))).collect();
    let more = left.len().saturating_sub(10);
    let list = left[..left.len() - more].join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() };
    (!left.is_empty()).then(|| {
        format!("DARNER_HOME is set, so vicerpf 0.18.0 and older put these mods in {}: {list}. darner doesn't load mods from there. Install them again, and they go into {}. To list the old ones or take them out, add --mods \"{}\".", old.display(), root.display(), old.display())
    })
}

pub(crate) fn layer_root(layer: Layer, env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Result<PathBuf> {
    let set = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let local = |dir: &str| Ok::<_, anyhow::Error>(set("LOCALAPPDATA").context("LOCALAPPDATA is not set: give --mods")?.join(dir).join("mods"));
    match layer {
        Layer::Victory => root_from(env("VICTORY_HOME"), env("LOCALAPPDATA")),
        Layer::Larp => local("larp"),
        Layer::Darner => darners_own(env("DARNER_HOME")).map_or_else(|| local("darner"), Ok),
        Layer::Vodka => set("LARP_MODS_DIR").context("VODKA's mods folder is beside vodka.exe: give --mods (or set LARP_MODS_DIR)"),
    }
}

fn root_from(home: Option<std::ffi::OsString>, local: Option<std::ffi::OsString>) -> Result<PathBuf> {
    if let Some(h) = home.filter(|h| !h.is_empty()) {
        return Ok(PathBuf::from(h).join("mods"));
    }
    Ok(PathBuf::from(local.filter(|l| !l.is_empty()).context("neither VICTORY_HOME nor LOCALAPPDATA is set: give --mods")?).join("victory").join("mods"))
}

/// The game's version (appxmanifest.xml, Identity Version). A game folder with no appxmanifest.xml (a PC
/// build) is named by its executable's PE timestamp instead: "pe-<timestamp>", and a PS5 folder by `ps5_build`.
pub fn game_build(game: &Path) -> Result<String> {
    let manifest = game.join("appxmanifest.xml");
    if !manifest.is_file() {
        let Some(exe) = game_exe(game)? else {
            return ps5_build(game)?.with_context(|| {
                format!("{} has none of the files that tell the game's version: appxmanifest.xml, a game_*_master.exe or the PS5's eboot.bin", game.display())
            });
        };
        let b = std::fs::read(&exe).with_context(|| format!("reading {}", exe.display()))?;
        let pe = b.get(0x3C..0x40).map(|x| u32::from_le_bytes(x.try_into().unwrap()) as usize).unwrap_or(usize::MAX);
        let stamp = b.get(pe..pe + 12).filter(|h| &h[..4] == b"PE\0\0").context("the game executable is not a PE file")?;
        return Ok(format!("pe-{}", u32::from_le_bytes(stamp[8..12].try_into().unwrap())));
    }
    let x = std::fs::read_to_string(&manifest).with_context(|| format!("reading {}", manifest.display()))?;
    let id = &x[x.find("<Identity").context("appxmanifest.xml has no Identity")?..];
    let v = &id[id.find("Version=\"").context("appxmanifest.xml Identity has no Version")? + 9..];
    Ok(v[..v.find('"').unwrap_or(0)].to_string())
}

/// The `game_*_master.exe` in `game`.
fn game_exe(game: &Path) -> Result<Option<PathBuf>> {
    let mut all = std::fs::read_dir(game).with_context(|| format!("reading {}", game.display()))?.filter_map(|e| e.ok().map(|e| e.path()));
    Ok(all.find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
        let n = n.to_ascii_lowercase();
        n.starts_with("game_") && n.ends_with("_master.exe")
    })))
}

/// Whether `game` is a PS5 folder: the folder `game_build` names with `ps5_build`.
pub(crate) fn is_ps5(game: &Path) -> bool {
    !game.join("appxmanifest.xml").is_file() && matches!(game_exe(game), Ok(None)) && game.join(vicerpf_core::platform::PS5.exe).is_file()
}

/// Refuses a PS5 folder for a change of a mods folder: archives built from it are not for the game that reads that folder.
pub(crate) fn not_ps5(game: &Path) -> Result<()> {
    ensure!(!is_ps5(game), "{} is a PS5 folder: vicerpf does not put mods in a mods folder from one", game.display());
    Ok(())
}

/// The version of the PS5 game in `game`, None when its `eboot.bin` is not there: "ps5-<contentVersion>" of
/// sce_sys/param.json, or, without one that says it, "ps5-eboot-<hash>" of the start and the length of `eboot.bin`.
fn ps5_build(game: &Path) -> Result<Option<String>> {
    use std::io::Read;
    let exe = game.join(vicerpf_core::platform::PS5.exe);
    if !exe.is_file() {
        return Ok(None);
    }
    let param = std::fs::read_to_string(game.join("sce_sys/param.json")).ok();
    let param: Option<Value> = param.and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok());
    if let Some(v) = param.as_ref().and_then(|p| p["contentVersion"].as_str()).filter(|v| {
        !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
    }) {
        return Ok(Some(format!("ps5-{v}")));
    }
    let reading = || format!("reading {}", exe.display());
    let f = std::fs::File::open(&exe).with_context(reading)?;
    let mut b = f.metadata().with_context(reading)?.len().to_le_bytes().to_vec();
    f.take(0x10000).read_to_end(&mut b).with_context(reading)?;
    Ok(Some(format!("ps5-eboot-{}", &sha256(&b)[..16])))
}

/// A warning when the mod loader is not in `root`: it is what points the game at the archives in `mods`, so without it
/// the game reads its own.
pub fn loader_missing(root: &Path) -> Option<String> {
    (!root.join(LOADER).is_file()).then(|| {
        let fix = format!("`vicerpf mod loader --mods \"{}\"` downloads it (it asks first) and checks it.", root.display());
        format!("the mod loader ({LOADER}) is not in {}: without it the game does not use your mods. {fix}", root.display())
    })
}

/// A warning when one of `files` changes the game's mount table, or a mod adds a car (`car`), and the loader in `root` (or, with none there, the
/// release `mod loader` downloads) does not tell the game about an archive it does not have: a mod that brings a pack
/// of its own then stops the game at start.
pub fn loader_too_old<'a>(root: &Path, files: impl IntoIterator<Item = &'a str>, car: bool) -> Option<String> {
    let files: Vec<String> = files.into_iter().map(|f| f.replace('\\', "/").to_ascii_lowercase()).collect();
    let table = files.iter().any(|f| f.starts_with("appdata0.rpf/install.dat"));
    if !table && !car {
        return None;
    }
    let which = match std::fs::read(root.join(LOADER)) {
        Ok(b) if takes_new_packs(&b) => return None,
        Ok(_) => format!("the mod loader in {}", root.display()),
        Err(_) if RELEASE_TAKES_NEW_PACKS => return None,
        Err(_) => "the mod loader that vicerpf downloads".into(),
    };
    let fix = if RELEASE_TAKES_NEW_PACKS {
        format!("`vicerpf mod loader --mods \"{}\"` gets a newer one (it asks first).", root.display())
    } else {
        "No released loader can do it yet: until one can, leave such a mod out (`vicerpf mod uninstall <name>`).".into()
    };
    if !table {
        return Some(format!("{which} is too old for a mod that adds a car: the new car doesn't work in the game. {fix}"));
    }
    Some(format!("{which} is too old for a mod that adds a pack of its own: the game can't mount it and may stop at start. The mount table (appdata0.rpf/install.dat) is changed here, so check whether a pack is added. {fix}"))
}

/// `loader_missing` and `loader_too_old`, those that apply.
pub fn loader_warnings<'a>(root: &Path, files: impl IntoIterator<Item = &'a str>, car: bool) -> Vec<String> {
    loader_missing(root).into_iter().chain(loader_too_old(root, files, car)).collect()
}

/// Whether the mod file `rel`, which is at `file`, is a patch that adds a car to the game's list.
pub(crate) fn adds_car(rel: &str, file: &Path) -> bool {
    rel.replace('\\', "/").eq_ignore_ascii_case(&newcar::content_file()) && std::fs::read(file).is_ok_and(|d| !newcar::cars_added(&d).is_empty())
}

/// Whether one of `mods`, installed in `root`, adds a car: its manifest says so, or a patch of it does.
pub fn any_adds_car(root: &Path, mods: &[Value]) -> bool {
    let packages = root.join("vicerpf").join("packages");
    mods.iter().any(|m| newcar::cars_of(m).next().is_some() || files_of(std::slice::from_ref(m)).any(|f| adds_car(f, &packages.join(State::name(m)).join(f))))
}

/// The files of all these mods (their manifests).
pub fn files_of(mods: &[Value]) -> impl Iterator<Item = &str> {
    mods.iter().filter_map(|m| m["files"].as_array()).flatten().filter_map(Value::as_str)
}

/// Whether the loader `dll` also answers the game's question whether an archive is there. It hooks that call by its
/// name in wide characters, which no loader up to v0.2.5 holds.
fn takes_new_packs(dll: &[u8]) -> bool {
    let name: Vec<u8> = "GetFileAttributesExW".encode_utf16().flat_map(u16::to_le_bytes).collect();
    dll.windows(name.len()).any(|w| w == name)
}

/// Whether the release at LOADER_URL does (`takes_new_packs`). To set again whenever LOADER_URL moves, with a line in LOADERS.
const RELEASE_TAKES_NEW_PACKS: bool = true;

const LOADER: &str = "vicerpf_mods.dll";

/// The loader lying beside the running program, where release zips up to 0.3.4 put it.
pub fn loader_beside() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name(LOADER)).filter(|p| p.is_file())
}

/// The loader release this vicerpf takes, from the loader's own repository, and that file's SHA-256.
pub const LOADER_URL: &str = "https://github.com/0x000NULL/vicerpf-modloader/releases/download/v0.2.10/vicerpf_mods.dll";
const LOADER_SHA256: &str = "dabc568192277fb67c71fe68d9835ce3d312624f3eeff28b7544f095da2c2b97";

pub(crate) fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// `bytes`, when their SHA-256 is the pinned release's.
fn pinned(bytes: Vec<u8>, want: &str) -> Result<Vec<u8>> {
    let got = sha256(&bytes);
    if !got.eq_ignore_ascii_case(want) {
        return Err(coded("download", format!("the downloaded loader's SHA-256 is {got}, not {want}: it was not written")));
    }
    Ok(bytes)
}

/// The pinned loader release, downloaded and checked.
pub fn fetch_loader() -> Result<Vec<u8>> {
    let got = ureq::get(LOADER_URL).config().timeout_global(Some(std::time::Duration::from_secs(120))).build().call();
    let bytes = got.and_then(|mut r| r.body_mut().with_config().limit(16 << 20).read_to_vec()).map_err(|e| coded("download", format!("downloading {LOADER_URL}: {e}")))?;
    pinned(bytes, LOADER_SHA256)
}

/// The mod loader's releases, by the SHA-256 of their vicerpf_mods.dll. The file doesn't say its version. The last one is the
/// release at LOADER_URL.
const LOADERS: [(&str, &str); 12] = [
    ("0.1.0", "0d09b392b65ce32cadcd727a5a9a7bc158ed28572deb2f0e100a0cea0310ea69"),
    ("0.1.1", "7914c16d3349c9a123355cc4f73e91dd1a6ff98d6b621649fe9865c31ba44de2"),
    ("0.2.0", "6e7fdf778cfdf6bfda37163cb4cfe75550572338e2643a6ba6164bf11c8a008f"),
    ("0.2.1", "342c9e718b0dc9620e2ac4603783f467f84d5818d8e1c18af46782f7485c58bb"),
    ("0.2.2", "2726fcc232bed54659b34a2b39702d8ca5a6cbfeb3ddfaee63c2ecf7b0229473"),
    ("0.2.3", "525e9577c5acf8c3c684839bbc1cc7c98d0941414545eeddd3ce821baecc4062"),
    ("0.2.4", "e4d6ed852ab97eef9cec891f29a19dd342445b5a404b7e5f0015e3ff0d7bd7c5"),
    ("0.2.5", "345c13d16087f68435574a35525fad9b110b6db51bbcfe0513bc300c277df789"),
    ("0.2.6", "39d4168ec53962440be1646e64f3c86f225d43780ff1a9c368ae4d6e8a11580a"),
    ("0.2.7", "16e38cc67bef19b324ff9493ecbf9af4e2be0d38d78164de951ebe27ca143424"),
    ("0.2.8", "2058b03cee703940027b28994cbcc8c28d365dc3576b9fdfe6df20137be81024"),
    ("0.2.10", LOADER_SHA256),
];

/// The version of the loader `dll`, when it is a release's.
fn loader_version(dll: &[u8]) -> Option<&'static str> {
    let hash = sha256(dll);
    LOADERS.iter().find(|l| l.1 == hash).map(|l| l.0)
}

/// `mod list --json`'s line on the loader in the mods folder `root`: whether one is there, its version when it is a
/// release's, and the version `mod loader` downloads.
fn loader_line(root: &Path) -> Value {
    let dll = std::fs::read(root.join(LOADER));
    // (one that can't be read is there all the same)
    let there = !matches!(&dll, Err(e) if e.kind() == std::io::ErrorKind::NotFound);
    json!({ "loader": there, "loader_version": dll.ok().and_then(|d| loader_version(&d)), "loader_offered": LOADERS[LOADERS.len() - 1].0 })
}

/// Copy the loader `from` into the mods folder `root` (made if it is not there); returns where it went.
pub fn install_loader(root: &Path, from: &Path) -> Result<PathBuf> {
    write_loader(root, &std::fs::read(from).with_context(|| format!("reading {}", from.display()))?)
}

/// Whether `bytes` are a mod loader, of any version.
fn is_loader(bytes: &[u8]) -> bool {
    let tag: Vec<u8> = "vicerpf_mods".encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.starts_with(b"MZ") && bytes.windows(tag.len()).any(|w| w == tag)
}

/// `bytes` written into the mods folder `root` (made if it is not there) as the loader; returns where.
pub fn write_loader(root: &Path, bytes: &[u8]) -> Result<PathBuf> {
    // the loader is a program the game runs: only a DLL that names itself (it writes `vicerpf_mods.log`, in wide characters) is taken
    if !is_loader(bytes) {
        return Err(coded("not_the_loader", "that file is not the mod loader: choose vicerpf_mods.dll"));
    }
    std::fs::create_dir_all(root).with_context(|| format!("making {}", root.display()))?;
    let to = root.join(LOADER);
    whole(&to, &partial(&to), bytes, true)?;
    Ok(to)
}

/// `mod loader`: put the loader into the mods folder, from `from` or else downloaded after asking (`yes` skips the question).
pub fn loader(root: &Path, from: Option<&Path>, yes: bool) -> Result<()> {
    let old = std::fs::read(root.join(LOADER)).ok();
    let bytes = match from {
        Some(f) => {
            there(f)?;
            std::fs::read(f).with_context(|| format!("reading {}", f.display()))?
        }
        None => {
            if !yes {
                eprint!("Download the mod loader from {LOADER_URL} and check its SHA-256? [y/N] ");
                let mut a = String::new();
                std::io::stdin().read_line(&mut a)?;
                ensure!(a.trim().eq_ignore_ascii_case("y") || a.trim().eq_ignore_ascii_case("yes"), "not downloaded; --from takes a loader file you have");
            }
            fetch_loader()?
        }
    };
    let to = write_loader(root, &bytes)?;
    let note = match old { Some(o) if o != bytes => " (replacing a different loader)", _ => "" };
    let mut text = format!("wrote {}{note}", to.display());
    if from.is_some() && sha256(&bytes) != LOADER_SHA256 {
        text += &format!("\n(it is not the release this vicerpf downloads, {LOADER_URL})");
    }
    crate::said::done(json!({ "done": "loader", "written": to.display().to_string(), "loader": loader_version(&bytes) }), &text);
    if let Some(w) = second_loader(root, |k| std::env::var_os(k)) {
        eprintln!("warning: {w}");
    }
    // the loader is written: a mods.json that can't be read is not this command's error
    if let Some(w) = manifests(root).ok().and_then(|m| loader_too_old(root, files_of(&m), any_adds_car(root, &m))) {
        eprintln!("warning: {w}");
    }
    Ok(())
}

/// What to say when `root` is one of the two mods folders larp and VODKA have (`layer_root`) and the other one has a loader
/// too: the game loads the one of the folder it was started with, and that can be another version with other mods.
fn second_loader(root: &Path, env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<String> {
    let two = [Layer::Larp, Layer::Vodka].map(|l| layer_root(l, &env).ok());
    let is = |d: &Option<PathBuf>| d.as_ref().is_some_and(|d| under(root, d).unwrap_or(false) && under(d, root).unwrap_or(false));
    let other = match (is(&two[0]), is(&two[1])) {
        (true, false) => two[1].as_ref()?,
        (false, true) => two[0].as_ref()?,
        _ => return None,
    };
    other.join(LOADER).is_file().then(|| format!("there is a mod loader in {} too. The game uses the one in the mods folder it starts with, so make sure your mods are in that folder", other.display()))
}

/// `f`, tried again for three seconds while it is refused: Windows refuses to rename or remove a file or
/// folder while another program still has it open, and a virus scanner opens what was just written.
pub(crate) fn patiently<T>(mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    #[cfg(test)]
    if tests::each() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    for _ in 0..30 {
        match f() {
            // 32 is Windows' sharing violation, which has no kind of its own
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied || (cfg!(windows) && e.raw_os_error() == Some(32)) => std::thread::sleep(std::time::Duration::from_millis(100)),
            r => return r,
        }
    }
    f()
}

fn read_json(p: &Path) -> Result<Value> {
    serde_json::from_slice(&std::fs::read(p).with_context(|| format!("reading {}", p.display()))?).with_context(|| format!("{} is not JSON", p.display()))
}

/// Written beside and renamed: a stop or a full disk leaves the file as it was, never half a new one.
pub(crate) fn write_json(p: &Path, v: &Value) -> Result<()> {
    std::fs::create_dir_all(p.parent().unwrap())?;
    whole(p, &partial(p), (serde_json::to_string_pretty(v)? + "\n").as_bytes(), true)
}

/// Writes `bytes` as the file `p`: beside it first, as `<p>.<ext>`, then in its place. When that fails, a file that was
/// at `p` is as it was.
pub(crate) fn write_whole(p: &Path, ext: &str, bytes: &[u8]) -> Result<()> {
    let mut tmp = p.as_os_str().to_owned();
    tmp.push(format!(".{ext}"));
    whole(p, Path::new(&tmp), bytes, false)
}

/// Writes `tmp`, which then takes the name `p`; with `flush` the bytes are on the disk before it does.
fn whole(p: &Path, tmp: &Path, bytes: &[u8], flush: bool) -> Result<()> {
    let put = |mut f: std::fs::File| {
        f.write_all(bytes)?;
        if flush { f.sync_all() } else { Ok(()) }
    };
    let r = new_file(tmp).and_then(put).and_then(|_| patiently(|| std::fs::rename(tmp, p)));
    if r.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    r.with_context(|| format!("writing {}", p.display()))
}

/// A mod name that is a folder of its own on every system: no trailing '.' or space and no device name
/// (Windows takes `x.` for `x`, `CON` for the console).
pub fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_. ".contains(c)) && !name.starts_with('.') && crate::safe(name) == name;
    ensure!(ok, "mod name {name:?}: letters, digits, '-', '_', '.' and spaces, not starting with '.', not ending in '.' or a space, and not a name Windows keeps for a device (CON, NUL, COM1, ...)");
    Ok(())
}

/// A file of a manifest: a path relative to the mod folder, of plain names ('/' between them), that
/// `safe` keeps as it is: no root, drive, '\', ':', empty part, '.' or '..', no part ending in '.' or a
/// space (Windows would take `common.rpf.` for `common.rpf`) and no device name.
pub(crate) fn plain(f: &str) -> bool {
    crate::safe(f) == f
}

/// What tells a folder or file apart, however its path is spelled.
#[cfg(unix)]
pub(crate) fn folder_id(p: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).map(|m| (m.dev(), m.ino()))
}
#[cfg(windows)]
pub(crate) fn folder_id(p: &Path) -> std::io::Result<same_file::Handle> {
    same_file::Handle::from_path(p)
}

/// Whether `a` and `b` are one file, however their paths are spelled and under whatever names. A path with no file at it
/// is not another's.
pub(crate) fn one_file(a: &Path, b: &Path) -> Result<bool> {
    if !a.is_file() || !b.is_file() {
        return Ok(false);
    }
    let id = |p: &Path| folder_id(p).with_context(|| format!("reading {}", p.display()));
    Ok(id(a)? == id(b)?)
}

/// The same for a file that is open: its path may be another file's by now.
#[cfg(unix)]
fn open_id(f: &std::fs::File) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    f.metadata().map(|m| (m.dev(), m.ino()))
}
#[cfg(windows)]
fn open_id(f: &std::fs::File) -> std::io::Result<same_file::Handle> {
    same_file::Handle::from_file(f.try_clone()?)
}

/// Whether `p` is the folder `dir` or is in it. The folders are compared, not their paths: `\\localhost\C$` is `C:\`.
pub(crate) fn under(p: &Path, dir: &Path) -> Result<bool> {
    let real = |p: &Path| p.canonicalize().with_context(|| format!("reading {}", p.display()));
    let (p, dir) = (real(p)?, real(dir)?);
    if p.starts_with(&dir) {
        return Ok(true);
    }
    let want = folder_id(&dir).with_context(|| format!("reading {}", dir.display()))?;
    for a in p.ancestors() {
        match folder_id(a) {
            Ok(id) if id == want => return Ok(true),
            Ok(_) => {}
            // a folder above that this user may not list is not `dir`, which was opened just now
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
            Err(e) => return Err(e).with_context(|| format!("reading {}", a.display())),
        }
    }
    Ok(false)
}

/// The name `p` has until it is whole: beside it, ending in `.partial`, and used by no other command or thread that
/// writes the same file. `State::tidy` finds it by its end (`is_partial`).
pub(crate) fn partial(p: &Path) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let mut s = p.as_os_str().to_owned();
    s.push(format!(".{}-{}.partial", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    s.into()
}

/// Whether `name` ends the way `partial` gives it: `.<pid>-<n>.partial`. A plain `<name>.partial` is somebody's own file.
fn is_partial(name: &str) -> bool {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let id = name.strip_suffix(".partial").and_then(|n| n.rsplit_once('.')).and_then(|(_, id)| id.split_once('-'));
    id.is_some_and(|(pid, n)| number(pid) && number(n))
}

/// A new file at `p`. One that is there is deleted first, not emptied: it may be another file's second name.
pub(crate) fn new_file(p: &Path) -> std::io::Result<std::fs::File> {
    match std::fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => std::fs::File::create_new(p),
    }
}

/// The first link or junction on the way from `dir` to `f` in it: it would bring in a file from outside. (On Windows '\\'
/// is between folders too.)
pub(crate) fn link_in(dir: &Path, f: &str) -> Option<PathBuf> {
    let mut p = dir.to_path_buf();
    f.split(|c| c == '/' || cfg!(windows) && c == '\\').find_map(|s| {
        p.push(s);
        p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()).then(|| p.clone())
    })
}

/// A file a manifest lists: a plain path that no link leads out of the mod folder `dir`.
pub(crate) fn listed(dir: &Path, f: &str) -> Result<()> {
    ensure!(plain(f), "{f}: a file of the manifest is a path relative to the mod folder, of plain names with '/' between them (no root, drive, '\\', ':', '.' or '..', no name ending in '.' or a space, no device name such as CON)");
    // (mod pack leaves links out)
    if let Some(p) = link_in(dir, f) {
        bail!("{f}: {} is a link or junction, which would bring in files from outside the mod folder", p.display());
    }
    Ok(())
}

/// Refuses a manifest that is a link: its text would come from outside the mod folder.
pub(crate) fn own_file(p: &Path) -> Result<()> {
    ensure!(!p.is_symlink(), "{} is a link or junction, so it is not read: put the file itself in the mod folder", p.display());
    Ok(())
}

/// The error for a package that points out of its own folder: `what` is wrong with it.
pub(crate) fn unsafe_mod(what: String) -> anyhow::Error {
    coded("bad_mod", format!("{what}, so nothing was installed: do not use this mod"))
}

/// The names and paths of mods.json, checked before a command uses them: each one names something inside the mods
/// folder. Looser than `check_name` and `plain`, which new manifests go through: source builds from before the first
/// release took a name ending in '.' or a space and paths like `./a.rpf/x`.
fn check_list(v: &Value) -> Result<()> {
    let of = |v: &Value| -> Vec<Value> { v.as_array().cloned().unwrap_or_default() };
    let mods = of(&v["mods"]);
    for m in &mods {
        let name = m["name"].as_str().unwrap_or_default();
        ensure!(check_name(name.trim_end_matches(['.', ' '])).is_ok(), "{name:?} is not the name of an installed mod");
    }
    let first = |v: &Value| of(v).into_iter().map(|u| if u.is_array() { u[0].clone() } else { u }).collect::<Vec<_>>();
    let undo = [&v["undo"], &v["left"], &v["live_wrote"], &v["packing"]["files"], &v["moved"], &v["levels"], &v["packing"]["levels"], &v["packing"]["was_levels"]].into_iter().flat_map(first).chain(of(&v["moved"]).into_iter().map(|u| u[1].clone()));
    for f in mods.iter().flat_map(|m| of(&m["files"])).chain(of(&v["deployed"])).chain(undo).filter_map(|f| f.as_str().map(String::from)) {
        ensure!(stays_inside(&f), "{f:?} is not a path inside the mods folder");
    }
    Ok(())
}

/// Whether the relative path `f` stays in the folder it is joined to, on every system: '/' and '\\' both split it, and
/// a part of only dots and spaces is one Windows may take for `..`.
fn stays_inside(f: &str) -> bool {
    let mut parts = f.split(['/', '\\']).filter(|p| !matches!(*p, "" | ".")).peekable();
    parts.peek().is_some() && !f.starts_with(['/', '\\']) && !f.contains(':') && parts.all(|p| !p.trim_end_matches(['.', ' ']).is_empty())
}

/// A mod folder's manifest, checked: a name usable as a folder, every listed file a plain relative path
/// and present, and the load order position, when it asks for one, a number from 1.
pub(crate) fn manifest(dir: &Path) -> Result<Value> {
    own_file(&dir.join(MANIFEST))?;
    if !dir.join(MANIFEST).exists() {
        return Err(coded("no_mod", format!("{} has no {MANIFEST}, so it is not a mod yet: `vicerpf mod init` writes one", dir.display())));
    }
    checked(dir, manifest_json(dir)?).map_err(|e| mistake(dir, format!("{e:#}")))
}

/// The error for a mod with a wrong manifest. A zip is somebody else's mod; a folder can be the author's own.
fn mistake(dir: &Path, what: String) -> anyhow::Error {
    let at = dir.display().to_string();
    let own = if crate::no_temp(at.clone()) == at { "; if it is your own mod, correct that file" } else { "" };
    coded("bad_mod", format!("there is a mistake in the mod itself ({what}): download it again, or tell its author{own}"))
}

/// The manifest in `dir` as it is, not checked. Notepad and PowerShell can save it with a byte order mark or as
/// UTF-16, so those are read too.
pub(crate) fn manifest_json(dir: &Path) -> Result<Value> {
    let p = dir.join(MANIFEST);
    own_file(&p)?;
    let b = std::fs::read(&p).with_context(|| format!("reading {}", p.display()))?;
    let wide = |of: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b[2..].as_chunks::<2>().0.iter().map(|c| of(*c)).collect::<Vec<_>>()).into_bytes();
    let text = match b.get(..2) {
        Some(b"\xFF\xFE") => wide(u16::from_le_bytes),
        Some(b"\xFE\xFF") => wide(u16::from_be_bytes),
        _ => b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b).to_vec(),
    };
    serde_json::from_slice(&text).map_err(|e| mistake(dir, format!("{MANIFEST} is not valid JSON, {e}")))
}

/// The file name of a mod file that is a loose streamed one: `stream/<file>` at the top of the mod, which the loader
/// reads from the mods folder and no archive is rebuilt for.
pub(crate) fn streamed(f: &str) -> Option<&str> {
    f.split_once('/').filter(|(d, n)| d.eq_ignore_ascii_case("stream") && !n.is_empty() && !n.contains('/')).map(|p| p.1)
}

/// `m`'s loose streamed files, as its manifest lists them (`Stream/x.zdr` is one too).
fn stream_paths(m: &Value) -> impl Iterator<Item = &str> {
    m["files"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|f| streamed(f).is_some())
}

/// The streamed files vicerpf put in the mods folder, by mod.
type Loose = BTreeMap<String, BTreeSet<String>>;

/// Whether `files` has the file name `f`, without case, as Windows takes it.
fn has_file(files: &BTreeSet<String>, f: &str) -> bool {
    files.iter().any(|x| x.eq_ignore_ascii_case(f))
}

/// `m`'s loose streamed files, by file name.
fn streams(m: &Value) -> impl Iterator<Item = &str> {
    stream_paths(m).filter_map(streamed)
}

/// Why the mod `name` can't be installed with the others: a car or a streamed file another mod has too. `src` is the
/// folder `name` comes from.
fn clash(st: &State, name: &str, src: &Path) -> Option<anyhow::Error> {
    let content = newcar::content_file();
    let cars = |m: &Value| -> BTreeSet<String> {
        let dir = if State::name(m) == name { src.to_path_buf() } else { st.package(State::name(m)) };
        let list = m["files"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|f| f.eq_ignore_ascii_case(&content));
        let added = list.filter_map(|f| std::fs::read(dir.join(f)).ok()).flat_map(|d| newcar::cars_added(&d));
        added.chain(newcar::cars_of(m).map(str::to_ascii_lowercase)).collect()
    };
    let new = st.mods.iter().find(|m| State::name(m) == name)?;
    let (own, files): (_, BTreeSet<String>) = (cars(new), streams(new).map(str::to_ascii_lowercase).collect());
    for m in st.mods.iter().filter(|m| State::name(m) != name) {
        let theirs = cars(m);
        if let Some(c) = own.intersection(&theirs).next() {
            return Some(coded("conflict", format!("{} already adds a car named {c}: uninstall that mod first, or give this car another name", State::name(m))));
        }
        if let Some(f) = streams(m).find(|f| files.contains(&f.to_ascii_lowercase())) {
            return Some(coded("conflict", format!("{} already has the streamed file {f}: uninstall that mod first", State::name(m))));
        }
    }
    None
}

/// How many cars the game (1.0.2.1) has room for, its own and the added ones: one more stops it.
const CAR_PLACES: usize = 350;

/// How many cars the game has with the rebuilt archive `built`, which has the car lists at `at`: the models its content
/// file lists, and each car file there that the game's own does not have and that is not of one of those models. None
/// when the game's own can't be read, as on a build that keeps it another way.
fn cars_in_all(ctx: &Ctx, game: &Path, built: &Path, at: &str) -> Result<Option<usize>> {
    let (archive, own) = newcar::METADATA.split_once('/').unwrap();
    let Ok(Some((_, stock))) = car_lists(ctx, &game.join(archive), own) else { return Ok(None) };
    let (models, files) = car_lists(ctx, built, at)?.context("vehiclecontent.zmt has no list of cars with these mods")?;
    let folder = |f: &str| f.split('/').next().unwrap_or_default().to_string();
    let added: BTreeSet<String> = files.iter().filter(|f| !stock.contains(f)).map(|f| folder(f)).filter(|c| !models.contains(c)).collect();
    Ok(Some(models.len() + added.len()))
}

/// The car models and the car files that vehiclecontent.zmt lists, in lower case. It is in the archive `at` in the one at `path`.
fn car_lists(ctx: &Ctx, path: &Path, at: &str) -> Result<Option<(Vec<String>, Vec<String>)>> {
    use vicerpf_core::hash::name64;
    let a = modpack::open_unmapped(ctx, path)?;
    let folder = name64(at.trim_end_matches(".rpf"));
    let Some(e) = a.entries.iter().find(|e| e.name == folder && a.is_archive(e)) else { return Ok(None) };
    let inner = a.nested(&ctx.exe, e, "vehicle_metadata")?;
    for e in inner.entries.iter().filter(|e| e.name == name64("vehiclecontent") && !inner.is_archive(e)) {
        let d = inner.read(&ctx.exe, e)?;
        let Some(xml) = crate::pso::to_xml(&d, e.virt, &crate::psin::Dict(&|_: u32| None))? else { continue };
        let doc = roxmltree::Document::parse(&xml)?;
        let list = |name: &str| -> Option<Vec<String>> {
            let l = doc.root_element().children().find(|c| c.has_tag_name(name))?;
            Some(l.children().filter(|i| i.is_element()).map(|i| i.text().unwrap_or_default().trim().to_ascii_lowercase()).collect())
        };
        if let (Some(models), Some(files)) = (list("_0x8FAF0800"), list("_0xBDA5F9F5")) {
            return Ok(Some((models, files)));
        }
    }
    Ok(None)
}

fn checked(dir: &Path, m: Value) -> Result<Value> {
    check_name(m["name"].as_str().with_context(|| format!("{MANIFEST} has no name"))?)?;
    let files = m["files"].as_array().with_context(|| format!("{MANIFEST} has no list of files"))?;
    ensure!(!files.is_empty(), "{MANIFEST} lists no files");
    for f in files {
        let f = f.as_str().with_context(|| format!("a file in {MANIFEST} is not text in quotes"))?;
        let inside = !leaves(f) && !f.contains('\\') && !f.split('/').any(|s| matches!(s, "" | "." | ".."));
        ensure!(plain(f) || !inside, "Windows cannot hold the name {f:?}, which {MANIFEST} lists: the file needs another name");
        listed(dir, f)?;
        ensure!(dir.join(f).is_file(), "{f} is listed in {MANIFEST} but is not in the mod");
    }
    ensure!(m.get("order").is_none_or(|o| o.as_u64().is_some_and(|o| o >= 1)), "order: the place in the load order the mod asks for, a number from 1 (first, lowest priority)");
    for k in RELATIONS {
        ensure!(m.get(k).is_none_or(|v| v.as_array().is_some_and(|a| a.iter().all(|n| n.as_str().is_some_and(|n| !n.is_empty())))), "{k}: a list of mod names");
    }
    Ok(m)
}

/// The manifest's lists of other mods by name: `requires` (installed first), `conflicts` (never installed
/// together), `load_after` and `load_before` (their place in the load order, when both are installed).
const RELATIONS: [&str; 4] = ["requires", "conflicts", "load_after", "load_before"];

fn names_in<'a>(m: &'a Value, k: &str) -> impl Iterator<Item = &'a str> {
    m[k].as_array().into_iter().flatten().filter_map(Value::as_str)
}

fn names(m: &Value, k: &str, other: &str) -> bool {
    names_in(m, k).any(|n| n.eq_ignore_ascii_case(other))
}

/// Why the installed mods, in this order, break what one of them asks: a requirement missing, two that
/// conflict, or one loaded on the wrong side of another it names in load_after or load_before.
fn broken(st: &State) -> Option<anyhow::Error> {
    for (i, m) in st.mods.iter().enumerate() {
        let me = State::name(m);
        if let Some(r) = names_in(m, "requires").find(|r| st.position(r).is_none()) {
            if st.off_one(r).is_some() {
                return Some(coded("needs_mod", format!("{me} requires {r}, which is off: turn {r} on first")));
            }
            return Some(coded("needs_mod", format!("{me} requires {r}, which is not installed: install {r} first (look for it on the page of {me})")));
        }
        for (j, o) in st.mods.iter().enumerate().filter(|(j, _)| *j != i) {
            let other = State::name(o);
            if names(m, "conflicts", other) {
                return Some(coded("conflict", format!("{me} and {other} conflict ({me} says so in its manifest): only one of them can be installed")));
            }
            if (names(m, "load_after", other) || names(o, "load_before", me)) && j > i {
                return Some(coded("order", format!("{me} loads after {other} (one of them says so in its manifest), but would come before it ({} and {} in load order)", i + 1, j + 1)));
            }
        }
    }
    None
}

/// The window's `mod init`: what the person typed goes into the manifest, a field left empty stays as the manifest there has
/// it (or gets the default), and so does every field the window has no box for. Returns the mod's name.
pub fn init(dir: &Path, name: &str, version: &str, author: &str, description: &str, build: &str) -> Result<String> {
    let mut m = earlier(dir)?.unwrap_or_else(|| json!({}));
    for (k, typed, default) in [("name", name, "gui-mod"), ("version", version, "1.0"), ("author", author, ""), ("description", description, "made in vicerpf gui")] {
        if !typed.is_empty() {
            m[k] = json!(typed);
        } else if m.get(k).is_none() {
            m[k] = json!(default);
        }
    }
    m["build"] = json!(build);
    let name = m["name"].as_str().unwrap_or_default().to_string();
    write_manifest(dir, m, None)?;
    Ok(name)
}

/// The manifest `dir` has already, if it has one. One that can't be read is an error: it is not replaced.
fn earlier(dir: &Path) -> Result<Option<Value>> {
    if dir.join(MANIFEST).symlink_metadata().is_err() {
        return Ok(None);
    }
    let m = manifest_json(dir)?;
    ensure!(m.is_object(), "{} is not a mod's manifest: correct it, or move it out of the folder", dir.join(MANIFEST).display());
    Ok(Some(m))
}

/// Files the system makes in any folder, which no game archive holds.
const SYSTEM_FILES: [&str; 3] = ["thumbs.db", "desktop.ini", ".ds_store"];

/// `mod init` with the fields asked for in `given` (name, build, and version, author, description and order if given).
/// A manifest that is there keeps every field it has but the build and the files; a field that was asked for otherwise is said.
pub fn init_with(dir: &Path, given: Value, game: Option<&Path>) -> Result<()> {
    let old = earlier(dir)?;
    let mut m = old.clone().unwrap_or_else(|| json!({ "version": "1.0", "author": "", "description": "" }));
    for (k, v) in given.as_object().into_iter().flatten() {
        match old.as_ref().and_then(|o| o.get(k)) {
            Some(has) if k != "build" => {
                if has != v {
                    eprintln!("warning: {k} stays {has}, as {} has it: change it in that file", dir.join(MANIFEST).display());
                }
            }
            _ => m[k.as_str()] = v.clone(),
        }
    }
    write_manifest(dir, m, game)
}

/// Writes the manifest `m` with the list of its files: every file in the folder but those at its top (a readme.txt), the
/// system's own (Thumbs.db, desktop.ini, .DS_Store) anywhere and, with the game folder, those in no folder named as one
/// of its archives or stores; each left out is said. A manifest that would be refused is not written.
fn write_manifest(dir: &Path, mut m: Value, game: Option<&Path>) -> Result<()> {
    let mut files = Vec::new();
    let pack = own::find(dir, own::beside(dir, None))?;
    let is_pack = |p: &Path| pack.as_ref().is_some_and(|k| std::path::absolute(p).is_ok_and(|p| p == k.file));
    for (rel, p) in modpack::files(dir)?.into_iter().filter(|f| f.0 != MANIFEST && !is_pack(&f.1)) {
        let file = rel.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
        if SYSTEM_FILES.contains(&file.as_str()) {
            eprintln!("warning: {}: a file the system makes, so it is left out", p.display());
        } else if streamed(&rel).is_some() || rel.contains('/') && !rel.to_ascii_lowercase().starts_with("own/") && game.is_none_or(|g| modpack::archive_parts(g, &rel).is_some()) {
            files.push(rel);
        } else {
            eprintln!("warning: {}: not in a folder named as an archive or texture store of the game, so it is left out", p.display());
        }
    }
    ensure!(!files.is_empty(), "{} holds no files", dir.display());
    m["files"] = json!(files);
    if let Some(p) = &pack {
        m["pack"] = json!(p.hash);
    }
    let m = checked(dir, m)?;
    write_json(&dir.join(MANIFEST), &m)?;
    let text = format!("{}: {} files{}", dir.join(MANIFEST).display(), files.len(), if pack.is_some() { " and its pack" } else { "" });
    crate::said::done(json!({ "done": "manifest", "written": dir.join(MANIFEST).display().to_string(), "files": files.len() }), &text);
    if let Some(why) = own::wrong(&m, pack.as_ref(), &[]) {
        eprintln!("warning: {why}");
    }
    Ok(())
}

/// What a `mod live` is about to put in place.
struct Packing {
    /// the live folder
    src: String,
    /// the game version the archives are built from
    build: String,
    /// each archive, with the size and write time it has as `.partial` and keeps when it is renamed
    /// and `not_ours` of the file it replaces: `tidy` does not delete the person's own
    /// (`CHANGES` with no size and time: it is taken out before the others go in)
    files: Vec<(String, u64, u64, Option<bool>)>,
    /// `State::small` with those archives in place, and before
    small: Small,
    was_small: Small,
}

/// What mods.json adds to the game version the archives are built from when `State::small` is set. A vicerpf without the
/// small way takes that for another version, so it builds them all again, in its own way.
const SMALL_MARK: &str = " (cars in script.rpf)";
/// The same for archives of `levels.rpf`, after that one: a vicerpf that knows only the cars' way builds them all again too.
const LEVELS_MARK: &str = " (levels in script.rpf)";

/// The game version `build` with the marks of `small`.
fn marked(build: &str, small: &Small) -> String {
    format!("{build}{}{}", if small.cars { SMALL_MARK } else { "" }, if small.levels.is_empty() { "" } else { LEVELS_MARK })
}

/// `marked` read back. `levels`: the list of them that is saved beside it.
fn unmarked(s: &str, levels: &Value) -> (String, Small) {
    let (s, some) = s.strip_suffix(LEVELS_MARK).map_or((s, false), |s| (s, true));
    let (s, cars) = s.strip_suffix(SMALL_MARK).map_or((s, false), |s| (s, true));
    let levels = levels.as_array().into_iter().flatten().filter(|_| some).filter_map(|x| x.as_str().map(String::from)).collect();
    (s.to_string(), Small { cars, levels })
}

#[derive(Default)]
struct State {
    root: PathBuf,
    /// installed mods in load order (first = lowest priority): their manifests
    mods: Vec<Value>,
    /// archives (relative to rpf/) the last deploy wrote
    deployed: Vec<String>,
    /// the ones of `deployed` that a change could not remove, each with its size and write time then: another file may be there
    /// since. vicerpf 0.9.9 and older drop this when they save the list
    left: Vec<(String, u64, u64)>,
    /// the game version they were built from
    built_for: String,
    /// what the mods' files are in copies of, in `SCRIPT`, which `CHANGES` names: they are not in the archive the game has it
    /// in. mods.json has it as `SMALL_MARK`, and `LEVELS_MARK` with the list `levels`
    small: Small,
    /// the mods' files that name a game entry whole though they end as a converted form does (the game's
    /// own `w_fog.xml`), as the last deploy found them in the game
    entries: Vec<String>,
    /// the executable's entry type extensions as the last deploy read them (`x` and `x.zldbmt` name one entry)
    types: Vec<String>,
    /// the folder `mod live` packed into the archives with the mods (it runs, or it ended without Ctrl+C)
    live: Option<String>,
    /// the archives it wrote (none in the list of an older vicerpf, which `live` alone does not tell of), each
    /// with its size: it writes edits into them, which keeps the size and not the write time. Without a size (a list that has
    /// names only) it does not tell whose the file there is.
    live_wrote: Vec<(String, Option<u64>)>,
    /// what `mod live` is about to put in place, saved before it does. When mods.json still holds it, `live` was stopped
    /// before `track`: `load` lists what got there, and `tidy` looks after the files it replaced.
    packing: Option<Packing>,
    /// the packs that the change under way puts in or takes out. Not saved.
    packs: Vec<own::Change>,
    /// what `tidy` said of the person's own files and of streamed ones, for the notes of the command. Not saved.
    told: Vec<String>,
    /// a change under way: the archives it puts in place or removes, each with whether one was there before
    /// (kept aside, `modpack::aside`). Saved before the change and dropped by the save that keeps it: when
    /// mods.json still holds it, the change did not finish, and `tidy` puts the archives back.
    undo: Vec<(String, bool)>,
    /// archives of the person's own that a change under way moved to another name (`not_ours`), each with that name.
    /// Saved and dropped with `undo`, or with `packing` for a `mod live`: when mods.json still holds it, `tidy` gives them
    /// their names back.
    moved: Vec<(String, String)>,
    /// The installed mod whose package a change under way replaces. Saved and dropped with `undo`: when mods.json still
    /// holds it, `tidy` gives the mod its old package back. A mod with only streamed files has no archive in `undo`.
    swap: Option<String>,
}

/// The mods folder `root` taken by one mod command at a time (a file lock on `vicerpf\lock`), so that one
/// does not remove what another is building. Dropped with nothing installed, it removes what it made.
pub struct Lock {
    file: std::fs::File,
    root: PathBuf,
    made: bool,
}

/// Holds the mods folder `root` for one command, until the lock is dropped.
pub(crate) fn lock(root: &Path) -> Result<Lock> {
    lock_with(root, || ())
}

/// `lock`; `opened` is called each time the lock file has been opened and is not locked yet (for the tests).
fn lock_with(root: &Path, opened: impl FnMut()) -> Result<Lock> {
    let dir = root.join("vicerpf");
    let mut made = false;
    let make = || {
        made |= !root.exists();
        std::fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))
    };
    let Some(file) = take(&dir.join("lock"), make, opened)? else {
        bail!("another vicerpf command is changing the mods folder {} now (an install, an uninstall, `mod live`, `mod pack`, the window's Build and install): run this again when it has finished", root.display())
    };
    Ok(Lock { file, root: root.to_path_buf(), made })
}

/// Opens the lock file `path` and locks it, its folders made by `make`: None when another command holds it. The system
/// lets go of it when the command that holds it ends, however it ends, so a file that is left there holds nobody off.
pub(crate) fn take(path: &Path, mut make: impl FnMut() -> Result<()>, mut opened: impl FnMut()) -> Result<Option<std::fs::File>> {
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let denied = |e: &std::io::Error| e.kind() == std::io::ErrorKind::PermissionDenied;
    let wait = || std::thread::sleep(std::time::Duration::from_millis(50));
    // `waits`: a second at most. `races`: the lock file and its folders can go away with a lock, so
    // another command's may have done so since this one made or opened them, and a lock on a file that is gone holds nobody off
    let (mut waits, mut races) = (0, 0);
    loop {
        // opened again for each try: a command that ends with nothing installed removes the file
        let file = make()
            .and_then(|()| std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).with_context(|| format!("opening {}", path.display())));
        let file = match file {
            Ok(f) => f,
            Err(e) if races < 100 && e.downcast_ref::<std::io::Error>().is_some_and(gone) => {
                races += 1;
                continue;
            }
            // ("access denied" is waited for: Windows says it of a file that is being removed)
            Err(e) if (waits == 0 && races == 0 && !e.downcast_ref::<std::io::Error>().is_some_and(denied)) || waits == 20 || races == 100 => return Err(e),
            Err(_) => {
                waits += 1;
                wait();
                continue;
            }
        };
        opened();
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) if waits == 20 => return Ok(None),
            // up to a second: on Linux a program being started has a copy of every open file, so a lock that was let go is held a moment longer
            Err(std::fs::TryLockError::WouldBlock) => {
                waits += 1;
                wait();
                continue;
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e).with_context(|| format!("locking {}", path.display())),
        }
        let mine = open_id(&file).with_context(|| format!("reading {}", path.display()))?;
        match folder_id(path) {
            Ok(id) if id == mine => return Ok(Some(file)),
            Err(e) if !gone(&e) => return Err(e).with_context(|| format!("reading {}", path.display())),
            _ if races == 100 => return Ok(None),
            _ => races += 1,
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let dir = self.root.join("vicerpf");
        if !dir.join("mods.json").exists() {
            // (removed while held: a command that opens it in that instant is told "access denied", and waits)
            remove_folder(&dir.join("packages"));
            remove_folder(&dir.join("off"));
            remove_folder(&self.root.join("rpf"));
            // (from here on the next command can make its own)
            let _ = std::fs::remove_file(dir.join("lock"));
            remove_folder(&dir);
            if self.made {
                remove_folder(&self.root);
            }
        }
        // not by closing it alone: a program this one starts can hold the file open for a moment longer
        let _ = self.file.unlock();
    }
}

/// Makes `to` the file `from`, as a second name of it where the disk can and else as a copy. A file of its size and
/// write time is taken as done. It is made as `tmp` and moved over what is there, so `to` is never missing or half a file.
fn same_file(from: &Path, to: &Path, tmp: &Path) -> Result<()> {
    if same_stamp(from, to)? {
        return Ok(());
    }
    std::fs::create_dir_all(to.parent().unwrap())?;
    let _ = std::fs::remove_file(tmp);
    let make = || -> Result<()> {
        if std::fs::hard_link(from, tmp).is_err() {
            std::fs::copy(from, tmp)?;
            std::fs::File::options().write(true).open(tmp)?.set_modified(std::fs::metadata(from)?.modified()?)?;
        }
        if patiently(|| std::fs::rename(tmp, to)).is_err() {
            // (a disk that does not move a file over another one)
            if to.exists() {
                patiently(|| std::fs::remove_file(to))?;
            }
            patiently(|| std::fs::rename(tmp, to))?;
        }
        Ok(())
    };
    make().inspect_err(|_| {
        let _ = std::fs::remove_file(tmp);
    })
}

/// Whether `to` has the size and write time of the file `from`.
fn same_stamp(from: &Path, to: &Path) -> std::io::Result<bool> {
    let is = std::fs::metadata(from)?;
    Ok(std::fs::metadata(to).is_ok_and(|t| t.len() == is.len() && t.modified().ok() == is.modified().ok()))
}

/// Gives the file `p`, which vicerpf made, a write time 2 seconds later.
fn later(p: &Path) -> std::io::Result<()> {
    let is = std::fs::metadata(p)?;
    let mut may = is.permissions();
    if may.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        may.set_readonly(false);
        std::fs::set_permissions(p, may)?;
    }
    std::fs::File::options().write(true).open(p)?.set_modified(is.modified()? + std::time::Duration::from_secs(2))
}

/// Whether something is at `p` that is not an empty folder.
fn taken(p: &Path) -> bool {
    p.exists() && !std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_none())
}

/// Removes the folder `p` when it is empty. A link or junction stays: Windows removes one to a full folder too.
pub(crate) fn remove_folder(p: &Path) -> bool {
    !p.is_symlink() && std::fs::remove_dir(p).is_ok()
}

/// Removes the file `p` and the folders it was in, up to `top`, that are then empty.
fn remove_file_and_folders(p: &Path, top: &Path) -> bool {
    if patiently(|| std::fs::remove_file(p)).is_err() {
        return false;
    }
    remove_folders_of(p, top);
    true
}

/// Removes the folders the file `p` was in, up to `top`, that are empty.
fn remove_folders_of(p: &Path, top: &Path) {
    let mut d = p.parent();
    while let Some(dir) = d.filter(|d| *d != top && d.starts_with(top)) {
        if !remove_folder(dir) {
            break;
        }
        d = dir.parent();
    }
}

impl State {
    fn dir(&self) -> PathBuf {
        self.root.join("vicerpf")
    }
    fn package(&self, name: &str) -> PathBuf {
        self.dir().join("packages").join(name)
    }
    fn load(root: &Path) -> Result<State> {
        let p = root.join("vicerpf").join("mods.json");
        let v = if p.is_file() { read_json(&p)? } else { json!({ "mods": [] }) };
        // another shape (`[]`, `{}`) read as "nothing installed" would let tidy remove every package
        ensure!(v["mods"].is_array(), "{} is not the list of installed mods vicerpf writes (it has no \"mods\" list); nothing was changed", p.display());
        check_list(&v).map_err(|e| anyhow::anyhow!("{e:#}, so nothing was changed. Correct it in {}, then run `vicerpf mod redeploy`", p.display()))?;
        let strings = |k: &str| v[k].as_array().into_iter().flatten().filter_map(|d| d.as_str().map(String::from)).collect();
        let stamps = |v: &Value| -> Vec<(String, u64, u64)> { v.as_array().into_iter().flatten().filter_map(|l| Some((l[0].as_str()?.to_string(), l[1].as_u64()?, l[2].as_u64()?))).collect() };
        let (built_for, small) = unmarked(v["built_for"].as_str().unwrap_or_default(), &v["levels"]);
        let mut left = stamps(&v["left"]);
        // `save` lists the two for a vicerpf without the small way
        left.retain(|l| !small.any() || !holds_copy(&l.0));
        let mut st = State {
            root: root.to_path_buf(),
            mods: v["mods"].as_array().cloned().unwrap_or_default(),
            deployed: strings("deployed"),
            left,
            built_for,
            small,
            entries: strings("entries"),
            types: strings("types"),
            live: v["live"].as_str().map(String::from),
            live_wrote: v["live_wrote"].as_array().into_iter().flatten().filter_map(|w| Some((w.as_str().or(w[0].as_str())?.to_string(), w[1].as_u64()))).collect(),
            packing: None,
            packs: Vec::new(),
            told: Vec::new(),
            undo: v["undo"].as_array().into_iter().flatten().filter_map(|u| Some((u[0].as_str()?.to_string(), u[1].as_bool()?))).collect(),
            moved: v["moved"].as_array().into_iter().flatten().filter_map(|u| Some((u[0].as_str()?.to_string(), u[1].as_str()?.to_string()))).collect(),
            swap: v["swap"].as_str().map(String::from),
        };
        // a `mod live` that was stopped before `track`: the ones it did put in place. A name it did not get to is
        // dropped, and so is one that has another file now.
        let packing = &v["packing"];
        if packing.is_object() {
            // no word of whose the file before was: it may be the person's own
            let whose = |f: &Value| f.get(3).map_or(Some(false), Value::as_bool);
            let files: Vec<_> = packing["files"].as_array().into_iter().flatten().filter_map(|f| Some((f[0].as_str()?.to_string(), f[1].as_u64()?, f[2].as_u64()?, whose(f)))).collect();
            let there: Vec<String> = files.iter().filter(|f| stamp(&root.join("rpf").join(&f.0)) == Some((f.1, f.2))).map(|f| f.0.clone()).collect();
            let word = |k: &str| packing[k].as_str().unwrap_or_default().to_string();
            let (build, now_small) = unmarked(&word("build"), &packing["levels"]);
            let was_levels = packing["was_levels"].as_array().map(|l| l.iter().filter_map(|x| x.as_str().map(String::from)).collect());
            let was_small = Small { cars: packing["was_small"].as_bool().unwrap_or(st.small.cars), levels: was_levels.unwrap_or_else(|| st.small.levels.clone()) };
            let p = Packing { src: word("src"), build, files, small: now_small, was_small };
            if !there.is_empty() {
                let small = if holds(&there, modpack::SCRIPT) { p.small.clone() } else { p.was_small.clone() };
                st.live_has(&p.src, &p.build, &there, small);
            }
            st.packing = Some(p);
        }
        Ok(st)
    }
    /// `mod live` of `src` wrote the archives `rels`, built from game version `build`. `small`: `State::small` with them.
    fn live_has(&mut self, src: &str, build: &str, rels: &[String], small: Small) {
        self.built_for = build.to_string();
        self.small = small;
        self.live = Some(src.to_string());
        // what it wrote is not what an earlier change could not remove
        self.left.retain(|l| !holds(rels, &l.0));
        for r in rels {
            if !holds(&self.deployed, r) {
                self.deployed.push(r.clone());
            }
            self.live_wrote.retain(|w| !w.0.eq_ignore_ascii_case(r));
            self.live_wrote.push((r.clone(), stamp(&self.root.join("rpf").join(r)).map(|s| s.0)));
        }
    }
    fn save(&self) -> Result<()> {
        let p = self.dir().join("mods.json");
        if self.mods.is_empty() && self.deployed.is_empty() && self.undo.is_empty() && self.moved.is_empty() && self.packing.is_none() {
            // nothing installed: leave no trace (the lock removes the rest). A list that stays still names the
            // last mod, so the change fails rather than have the mod back with the next command.
            match patiently(|| std::fs::remove_file(&p)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).with_context(|| format!("{} could not be removed. Close the program that has it open and try again", p.display())),
                _ => {}
            }
            remove_folder(&self.dir().join("packages"));
            remove_folder(&self.root.join("rpf"));
            return Ok(());
        }
        let packing = self.packing.as_ref().map(|p| json!({ "src": p.src, "build": marked(&p.build, &p.small), "levels": p.small.levels, "files": p.files, "was_small": p.was_small.cars, "was_levels": p.was_small.levels }));
        // no installed mod has a file in these two as far as a vicerpf without the small way knows: it removes them when the
        // list says that they are vicerpf's own
        let mut left = self.left.clone();
        if self.small.any() {
            let rpf = self.root.join("rpf");
            let two = self.deployed.iter().filter(|d| holds_copy(d) && !left.iter().any(|l| l.0.eq_ignore_ascii_case(d)));
            let two: Vec<_> = two.filter_map(|d| stamp(&rpf.join(d)).map(|(size, time)| (d.clone(), size, time))).collect();
            left.extend(two);
        }
        write_json(&p, &json!({ "mods": self.mods, "deployed": self.deployed, "left": left, "built_for": marked(&self.built_for, &self.small), "levels": self.small.levels, "entries": self.entries, "types": self.types, "live": self.live, "live_wrote": self.live_wrote, "packing": packing, "undo": self.undo, "moved": self.moved, "swap": self.swap }))
    }
    fn name(m: &Value) -> &str {
        m["name"].as_str().unwrap_or_default()
    }
    fn position(&self, name: &str) -> Option<usize> {
        self.mods.iter().position(|m| Self::name(m).eq_ignore_ascii_case(name))
    }

    /// The folder the loader reads the mod `name`'s streamed files from. What else is in `loose/<name>` is the person's own.
    fn loose(&self, name: &str) -> PathBuf {
        self.root.join("loose").join(name).join("stream")
    }

    /// Whether the folder `loose` gives, or the mod's folder it is in, is a link to another place: what is there is not
    /// vicerpf's.
    fn loose_linked(&self, name: &str) -> bool {
        let d = self.loose(name);
        d.is_symlink() || d.parent().unwrap().is_symlink()
    }

    /// Removes `files` from the folder `loose` gives, and that folder and the mod's when they are then empty. Any other
    /// file there is the person's own and stays. Returns whether one did.
    fn remove_loose(&self, name: &str, files: &BTreeSet<String>) -> std::io::Result<bool> {
        let d = self.loose(name);
        if self.loose_linked(name) {
            return Err(std::io::Error::other("it is a link to another folder now, so remove it yourself"));
        }
        for f in files.iter().map(|f| d.join(f)).filter(|f| f.symlink_metadata().is_ok()) {
            patiently(|| std::fs::remove_file(&f))?;
        }
        remove_folder(&d);
        remove_folder(d.parent().unwrap());
        Ok(taken(&d))
    }

    /// Puts the streamed files of the mod `m` that its loose folder does not have yet there, from `src`: before the
    /// archives that need them, so the game never lists a car without its model. They are on vicerpf's list first, so when
    /// the change is undone they go again. What is in the way of one is for `sync_loose` to say.
    fn new_loose(&self, m: &Value, src: &Path) -> Result<()> {
        let name = State::name(m);
        let d = self.loose(name);
        let mut ours = self.loose_ours();
        let list = self.dir().join("loose.json");
        if self.loose_linked(name) || (!ours.contains_key(name) && (taken(&d) || (list.exists() && ours.is_empty()))) {
            return Ok(());
        }
        let new: Vec<&str> = stream_paths(m).filter(|f| d.join(streamed(f).unwrap()).symlink_metadata().is_err()).collect();
        if new.is_empty() {
            return Ok(());
        }
        ours.entry(name.to_string()).or_default().extend(new.iter().filter_map(|f| streamed(f)).map(String::from));
        self.save_loose(&ours)?;
        for f in new {
            let to = d.join(streamed(f).unwrap());
            same_file(&src.join(f), &to, &self.loose_tmp()).with_context(|| format!("writing {}", to.display()))?;
        }
        Ok(())
    }

    /// Where a loose file is made before it is moved to its place: `tidy` removes one that a stop left.
    fn loose_tmp(&self) -> PathBuf {
        self.dir().join("loose.partial")
    }

    /// The files vicerpf put in each mod's loose folder: any other file or folder there is the person's own. A name no
    /// mod or file can have is left out, because these files are removed.
    fn loose_ours(&self) -> Loose {
        let v = std::fs::read(self.dir().join("loose.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let ours = v.iter().flat_map(|v| v.as_object().into_iter().flatten()).filter(|(n, _)| check_name(n).is_ok());
        let file = |f: &&str| !f.contains(['/', '\\']) && crate::safe(f) == **f;
        ours.map(|(n, f)| (n.clone(), f.as_array().into_iter().flatten().filter_map(Value::as_str).filter(file).map(String::from).collect())).collect()
    }

    fn save_loose(&self, ours: &Loose) -> Result<()> {
        let p = self.dir().join("loose.json");
        if ours.is_empty() {
            return if p.exists() { patiently(|| std::fs::remove_file(&p)).with_context(|| format!("removing {}", p.display())) } else { Ok(()) };
        }
        write_json(&p, &json!(ours))
    }

    /// Makes `loose` hold the streamed files of the installed mods as their packages have them, and nothing else that
    /// vicerpf put there. What can't be done now is said, and the next command tries again.
    fn sync_loose(&mut self) -> Result<()> {
        let mut told = Vec::new();
        let mut warn = |text: String| note(&mut told, text, "warning: ");
        let list = self.dir().join("loose.json");
        if list.exists() && !std::fs::read(&list).is_ok_and(|b| serde_json::from_slice::<Value>(&b).is_ok_and(|v| v.is_object())) {
            warn(format!("{} can't be read, so vicerpf doesn't know which files in {} it put there. It leaves them all and adds none. Delete it, move your mods' folders out of there and run `vicerpf mod list`: that puts the installed mods' files back", list.display(), self.root.join("loose").display()));
            // a list saved now would not have the files that are there
            self.told.append(&mut told);
            return Ok(());
        }
        let before = self.loose_ours();
        let mut ours = before.clone();
        let mut making = Vec::new();
        for m in self.mods.iter().filter(|m| streams(m).next().is_some()) {
            let name = State::name(m).to_string();
            let d = self.loose(&name);
            if self.loose_linked(&name) || (!ours.contains_key(&name) && taken(&d)) {
                warn(format!("{} is not from vicerpf, so {name}'s streamed files are not put there: move that folder away and run `vicerpf mod list`", d.display()));
                continue;
            }
            let had = ours.entry(name.clone()).or_default();
            let (mine, theirs): (Vec<_>, Vec<_>) = stream_paths(m).partition(|f| {
                let f = streamed(f).unwrap();
                has_file(had, f) || d.join(f).symlink_metadata().is_err()
            });
            for f in theirs {
                warn(format!("{} is not from vicerpf, so {name}'s own file is not put there: move yours away and run `vicerpf mod list`", d.join(streamed(f).unwrap()).display()));
            }
            had.extend(mine.iter().filter_map(|f| streamed(f)).map(String::from));
            making.push((name, mine));
        }
        if ours.is_empty() {
            self.told.append(&mut told);
            return Ok(());
        }
        // on the list before the files are there: a stop in between leaves none that nobody owns
        if ours != before {
            self.save_loose(&ours)?;
        }
        for (name, files) in &making {
            let (from, to) = (self.package(name), self.loose(name));
            // an older version's go first: one may differ from a new one only in its case
            ours.get_mut(name).unwrap().retain(|f| {
                let p = to.join(f);
                if let Some(n) = files.iter().filter_map(|n| streamed(n)).find(|n| cfg!(windows) && *n != f && n.eq_ignore_ascii_case(f)) {
                    // (the same file to Windows)
                    if patiently(|| std::fs::rename(&p, to.join(n))).is_ok() {
                        return false;
                    }
                }
                files.iter().any(|n| streamed(n) == Some(f.as_str())) || (p.symlink_metadata().is_ok() && patiently(|| std::fs::remove_file(&p)).is_err())
            });
            for f in files {
                let file = to.join(streamed(f).unwrap());
                if let Err(e) = same_file(&from.join(f), &file, &self.loose_tmp()) {
                    warn(format!("{}: {e:#}. Close the game and run `vicerpf mod list`", file.display()));
                }
            }
        }
        let linked: Vec<String> = ours.keys().filter(|n| self.position(n).is_some() && self.loose_linked(n)).cloned().collect();
        ours.retain(|name, files| {
            if linked.contains(name) || making.iter().any(|m| m.0 == *name) {
                return true;
            }
            let d = self.loose(name);
            match self.remove_loose(name, files) {
                Ok(true) => warn(format!("{} has files of your own, so they stay, and the game still reads them: move them away if you don't want that", d.display())),
                Ok(false) => {}
                Err(e) => warn(format!("{} could not be removed, and the game still reads it: {e}. Close the game and run `vicerpf mod list`", d.display())),
            }
            files.iter().any(|f| d.join(f).symlink_metadata().is_ok())
        });
        self.save_loose(&ours)?;
        remove_folder(&self.root.join("loose"));
        self.told.append(&mut told);
        Ok(())
    }

    /// An error when undoing a change that did not finish would replace or remove a file of the game: the folder an archive
    /// was in can be a link by now. Without the game folder that can't be told, so any link is an error then.
    fn undo_is_ours(&self, game: Option<&Path>) -> Result<()> {
        let rpf = self.root.join("rpf");
        // everything `tidy` moves: what a change listed, and what a `mod live` that was stopped listed
        let rels = || self.undo.iter().map(|u| &u.0).chain(self.packing.iter().flat_map(|p| p.files.iter().map(|f| &f.0))).chain(self.moved.iter().flat_map(|m| [&m.0, &m.1]));
        let Some(game) = game else {
            let own = [rpf.clone(), self.dir(), self.dir().join("packages")].into_iter().find(|d| d.is_symlink());
            if let Some(l) = own.or_else(|| rels().find_map(|rel| link_in(&rpf, rel))) {
                bail!("{} is a link, and where it may lead is only known with the game folder (--game)", l.display());
            }
            return Ok(());
        };
        rels().try_for_each(|rel| self.is_ours(game, rel))
    }

    /// `undo_is_ours` for the one archive `rel`.
    fn is_ours(&self, game: &Path, rel: &str) -> Result<()> {
        let rpf = self.root.join("rpf");
        let p = rpf.join(rel);
        for p in [modpack::aside_there(&p).unwrap_or(modpack::aside(&p)), p] {
            modpack::not_the_games(&p, game, rel, Some(&self.root)).with_context(|| {
                let l = link_in(&rpf, rel).map_or(String::new(), |l| format!(": {} is a link: remove it and run the command again", l.display()));
                format!("a mod command did not finish, and {} can't be put back as it was{l}", p.display())
            })?;
        }
        Ok(())
    }

    /// Puts right what a mod command that did not finish left (under the lock): a change mods.json still
    /// lists in `undo` is undone (the archives it replaced or removed go back, the ones it added go, an
    /// upgraded package's old copy goes back, also when it changed no archive: `swap`), then `.partial` files and archives kept aside are removed,
    /// and packages the list does not name. An archive a plain `mod pack` moved aside is never removed here. After a `mod live` that was stopped while it put its archives in place
    /// (`packing`), one it moved aside and did not replace goes back, and the person's own that it did replace stays
    /// under another name (`kept_name`), which is always said. `say`: each is said (not when a command undoes its own change).
    /// One that can't be put back (or is the game's by now, `is_ours`) does not stop the others: it stays listed, and the
    /// error names what is still moved aside. Without the game folder nothing is changed when `undo_is_ours` says no.
    fn tidy(&mut self, game: Option<&Path>, say: bool) -> Result<()> {
        if game.is_none() {
            self.undo_is_ours(None)?;
        }
        let rpf = self.root.join("rpf");
        let packing = self.packing.take();
        let (undo, moved) = (std::mem::take(&mut self.undo), std::mem::take(&mut self.moved));
        let ours = |st: &State, rel: &str| game.map_or(Ok(()), |g| st.is_ours(g, rel));
        // what went wrong, and the archives it went wrong with
        let (mut bad, mut failed): (Vec<anyhow::Error>, Vec<String>) = (Vec::new(), Vec::new());
        let mut said_kept: Vec<String> = Vec::new();
        let mut back = Vec::new();
        let kept_note = |told: &mut Vec<String>, rel: &str, kept: &str, sure: bool| {
            let what = kept_words(&rpf, rel, kept, sure);
            note(told, format!("{what} `mod live` was stopped while it replaced that file. To use yours again, run `vicerpf mod redeploy` and uninstall the mods that go into it, then give it its old name back. If you don't need it, delete it."), "warning: ");
        };
        // `CHANGES` can name the copy that is in `SCRIPT`, and the game does not start when that is not there: here and below
        // it goes out first and comes back last. The cars in that copy need the other archives of that time too, so it waits
        // for all of them.
        let last = |rel: &str| rel.eq_ignore_ascii_case(modpack::CHANGES);
        let names_copy = self.small.any() || packing.as_ref().is_some_and(|p| p.was_small.any());
        let waits = |failed: &[String]| holds(failed, modpack::SCRIPT) || (names_copy && failed.iter().any(|f| !last(f)));
        let mut out_of_list = Vec::new();
        let mut files: Vec<_> = packing.iter().flat_map(|p| &p.files).collect();
        files.sort_by_key(|f| last(&f.0));
        for (rel, _, _, own) in files {
            let p = rpf.join(rel);
            if last(rel) && !p.exists() && modpack::aside_there(&p).is_some() {
                if waits(&failed) {
                    failed.push(rel.clone());
                    continue;
                }
                // the old one names a copy that the new `SCRIPT` does not have: it goes below, and the next deploy builds it
                let new = |l: &Packing| !l.was_small.within(&l.small) && l.files.iter().any(|f| f.0.eq_ignore_ascii_case(modpack::SCRIPT) && stamp(&rpf.join(&f.0)) == Some((f.1, f.2)));
                if packing.as_ref().is_some_and(new) {
                    out_of_list.push(rel.clone());
                    continue;
                }
            }
            let r = ours(self, rel).and_then(|_| {
                let Some(old) = modpack::aside_there(&p) else { return Ok(()) };
                if !p.exists() {
                    patiently(|| std::fs::rename(&old, &p)).with_context(|| format!("putting back {} from {}", p.display(), old.display()))?;
                    back.push(rel.clone());
                } else if let Some(sure) = own {
                    let kept = kept_name(&rpf, rel);
                    patiently(|| std::fs::rename(&old, rpf.join(&kept))).with_context(|| format!("keeping your own {}: close the program that has it open", old.display()))?;
                    kept_note(&mut self.told, rel, &kept, *sure);
                    said_kept.push(kept);
                }
                Ok(())
            });
            if let Err(e) = r {
                bad.push(e);
                failed.push(rel.clone());
            }
        }
        let swap = self.swap.take();
        let mut undone = Vec::new();
        let mut order: Vec<&(String, bool)> = undo.iter().collect();
        order.sort_by_key(|u| last(&u.0));
        let both = order.last().filter(|u| last(&u.0) && undo.iter().any(|u| u.0.eq_ignore_ascii_case(modpack::SCRIPT)));
        if let Some((rel, had)) = both {
            let p = rpf.join(rel);
            // it is the new one when the old one has another name, or there was none
            let kept = moved.iter().any(|m| last(&m.0) && rpf.join(&m.1).symlink_metadata().is_ok());
            if p.is_file() && (!had || kept || modpack::aside_there(&p).is_some()) {
                let r = ours(self, rel).and_then(|_| patiently(|| std::fs::remove_file(&p)).with_context(|| format!("removing {}, which a mod command that did not finish made", p.display())));
                if let Err(e) = r {
                    bad.push(e);
                    // while it is there, all that it goes with stays
                    failed.extend(undo.iter().map(|u| u.0.clone()));
                    self.undo.extend(undo.iter().cloned());
                    order.clear();
                }
            }
        }
        for (rel, had) in order {
            let p = rpf.join(rel);
            if last(rel) && !p.exists() && waits(&failed) {
                failed.push(rel.clone());
                self.undo.push((rel.clone(), *had));
                continue;
            }
            let r = ours(self, rel).and_then(|_| modpack::put_back(&p, *had).with_context(|| format!("putting back {} as it was before a mod command that did not finish", p.display())));
            match r {
                Ok(()) => {
                    if !had {
                        remove_folders_of(&p, &rpf);
                    }
                    undone.push(rel.clone());
                }
                Err(e) => {
                    bad.push(e);
                    failed.push(rel.clone());
                    self.undo.push((rel.clone(), *had));
                }
            }
        }
        // (`said_kept`: the file `moved` was saved for, so it is said once)
        for (rel, kept) in moved.iter().filter(|m| !said_kept.contains(&m.1)) {
            if holds(&failed, rel) {
                self.moved.push((rel.clone(), kept.clone()));
                continue;
            }
            let r = ours(self, rel).and_then(|_| ours(self, kept)).and_then(|_| {
                // not there: the change stopped before it moved the file. Over the mods' archive, if that is in place.
                let (p, k) = (rpf.join(rel), rpf.join(kept));
                if !still_there(&k)? {
                    return Ok(());
                }
                if let Some(live) = packing.as_ref().filter(|_| p.exists()) {
                    // live's archive is in place, or a newer file of the person's: neither is written over
                    let sure = live.files.iter().find(|f| f.0 == *rel).and_then(|f| f.3).unwrap_or(false);
                    kept_note(&mut self.told, rel, kept, sure);
                    return Ok(());
                }
                patiently(|| std::fs::rename(&k, &p)).with_context(|| format!("putting back {} from {}", p.display(), k.display()))?;
                if packing.is_some() {
                    back.push(rel.clone());
                }
                Ok(())
            });
            if let Err(e) = r {
                bad.push(e);
                self.moved.push((rel.clone(), kept.clone()));
            }
        }
        // an archive put back is not the one the list of archives written in place may name: the loader
        // then turns the signature check off, which every archive loads with
        undone.extend(back);
        let mut again = false;
        out_of_list.extend(undone.iter().cloned());
        if !out_of_list.is_empty() {
            if let Err(e) = modpack::signed_list(&rpf, &out_of_list, &[]).with_context(|| format!("writing {}", rpf.join(modpack::SIGNED).display())) {
                bad.push(e);
                again = true;
            }
        }
        let mut gone = Vec::new();
        for d in std::fs::read_dir(self.dir().join("packages")).into_iter().flatten().flatten() {
            let n = d.file_name().to_string_lossy().into_owned();
            // an upgrade undone: its old copy goes back
            if let Some(m) = n.strip_suffix("~old").filter(|m| (!undo.is_empty() || swap.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(m))) && self.position(m).is_some()) {
                let pkg = self.package(m);
                let r = if pkg.exists() { patiently(|| std::fs::remove_dir_all(&pkg)).with_context(|| format!("removing {}", pkg.display())) } else { Ok(()) };
                if let Err(e) = r.and_then(|_| patiently(|| std::fs::rename(d.path(), &pkg)).with_context(|| format!("putting back {}", pkg.display()))) {
                    bad.push(e);
                    again = true;
                }
                continue;
            }
            if self.position(&n).is_none() && patiently(|| std::fs::remove_dir_all(d.path())).is_ok() {
                gone.push(d.path());
            }
        }
        // the list of archives written in place or a package is still to do. What is back already is listed as one that was
        // there before (`true`), so the next command leaves it.
        if again {
            self.undo.extend(undone.iter().map(|rel| (rel.clone(), true)));
            self.swap = swap.clone();
        }
        // (listed until all of it is done: what is done already is not done again)
        let was_packing = packing.is_some();
        let packing_rels: Vec<String> = packing.iter().flat_map(|p| p.files.iter().map(|f| f.0.clone())).collect();
        self.packing = packing.filter(|_| !bad.is_empty());
        if !undo.is_empty() || !moved.is_empty() || was_packing || swap.is_some() {
            if let Err(e) = self.save() {
                bad.push(e);
            }
        }
        if say {
            let listed = undo.iter().filter(|u| u.1).map(|u| &u.0).chain(packing_rels.iter());
            for text in listed.filter_map(|rel| modpack::plain_old(&rpf.join(rel))) {
                note(&mut self.told, text, "warning: ");
            }
        }
        if say && !undone.is_empty() {
            eprintln!("put back the archives of a mod command that did not finish: {}", undone.join(", "));
        }
        if !bad.is_empty() {
            let sure = |rel: &str| self.packing.iter().flat_map(|p| &p.files).any(|f| f.0 == *rel && f.3 == Some(true));
            let mut left = still_kept(&rpf, self.moved.iter().map(|(rel, kept)| (rel.as_str(), kept.as_str(), sure(rel))));
            for rel in &failed {
                let p = rpf.join(rel);
                // (`CHANGES` goes with the others: not back beside a new one of those)
                let not_yet = last(rel) && waits(&failed) && failed.iter().any(|f| !last(f) && rpf.join(f).is_file());
                if let Some(old) = modpack::aside_there(&p).filter(|_| !not_yet && !p.exists() && ours(self, rel).is_ok()) {
                    left += &format!(" {rel} is still called {}: give it its old name back.", old.display());
                }
            }
            return Err(all_of(bad, |others| Unfinished(format!("not all that a mod command left behind when it did not finish could be put back. The next mod command tries again.{left}{others} The cause"))));
        }
        for (rel, p) in modpack::files(&rpf).unwrap_or_default() {
            let name = rel.rsplit('/').next().unwrap_or(&rel);
            if (is_partial(name) || modpack::aside_of(name).is_some()) && remove_file_and_folders(&p, &rpf) {
                gone.push(p);
            } else if let Some(of) = modpack::pack_aside_of(name).map(|of| p.with_file_name(of)).filter(|of| say && of.symlink_metadata().is_err()) {
                note(&mut self.told, format!("{} is the archive {} that a `mod pack` moved aside and did not put back: the next `mod pack` into that folder does, or give it its old name back", p.display(), of.display()), "warning: ");
            }
        }
        for (rel, p) in modpack::files(&self.dir()).unwrap_or_default() {
            // the packages are the mods' own files, whatever they are called
            if rel.ends_with(".partial") && !["packages/", "off/"].iter().any(|d| rel.starts_with(d)) && remove_file_and_folders(&p, &rpf) {
                gone.push(p);
            }
        }
        self.tidy_off(&mut gone);
        if say {
            for p in gone {
                eprintln!("removed {}: left by a mod command that did not finish", p.display());
            }
        }
        self.sync_loose()
    }
}

/// An error when what goes in the `rpf` folder of the mods folder `root` would go among the game's own files: `rpf` leads to
/// a folder the game folder is in, or into the game folder and is not `kept`. Asked before anything in `root` is made or
/// removed. `root` can be the game folder itself: a real `rpf` in it is vicerpf's.
fn own_rpf(game: &Path, root: &Path) -> Result<()> {
    let there = |p: &Path| p.try_exists().with_context(|| format!("reading {}", p.display()));
    let rpf = root.join("rpf");
    if there(&rpf)? && (under(game, &rpf)? || (under(&rpf, game)? && !modpack::kept(&rpf, game, Some(root))?)) {
        bail!("{} leads to the game's own files: choose another mods folder (--mods), or make rpf a folder of its own", rpf.display());
    }
    Ok(())
}

/// The same for the folders vicerpf keeps its list and the packages in.
fn own_vicerpf(game: &Path, root: &Path) -> Result<()> {
    let dir = root.join("vicerpf");
    for d in [dir.join("packages"), dir.join("off"), dir] {
        if d.is_symlink() && d.try_exists().with_context(|| format!("reading {}", d.display()))? && (under(game, &d)? || (under(&d, game)? && !modpack::kept(&d, game, None)?)) {
            bail!("{} leads to the game's own files: choose another mods folder (--mods), or make it a folder of its own", d.display());
        }
    }
    Ok(())
}

/// The copy of a mod's old version that an upgrade left in `st`'s packages, if there is one.
fn old_copy(st: &State) -> Option<PathBuf> {
    std::fs::read_dir(st.dir().join("packages")).into_iter().flatten().flatten().map(|d| d.path()).find(|d| d.to_string_lossy().ends_with("~old"))
}

/// Runs `f`, a change of the mods folder `root`, under its lock, after what a command that did not finish
/// left is put right. When `f` fails, what it did is undone (the archives it put in place or removed, the
/// package it copied in), so the folder is as it was; when it succeeds, what it kept aside is removed. Returns what
/// was warned of after the change.
fn change(game: &Path, root: &Path, f: impl FnOnce(&mut State) -> Result<()>) -> Result<Vec<String>> {
    change_it(game, root, f).map_err(in_use)
}

fn change_it(game: &Path, root: &Path, f: impl FnOnce(&mut State) -> Result<()>) -> Result<Vec<String>> {
    not_ps5(game)?;
    own_vicerpf(game, root)?;
    own_rpf(game, root)?;
    let _lock = lock(root)?;
    let mut st = State::load(root)?;
    st.tidy(Some(game), true)?;
    // an upgrade's old copy tidy could not remove would be put back over the package if this change fails
    if let Some(d) = old_copy(&st) {
        bail!("{} is left from an earlier upgrade and could not be removed (a file in it may be open): remove it, then run this again", d.display());
    }
    let r = f(&mut st);
    let t = State::load(root).and_then(|mut s| s.tidy(Some(game), false).map(|_| s.told));
    match (r, t) {
        (Err(e), Err(t)) => Err(both_failed(e, t, "the change failed, and undoing it failed too", "")),
        (r, t) => r.and(t),
    }
}

/// Adds the warnings `more` that `notes` does not have yet.
fn add_notes(notes: &mut Vec<String>, more: Vec<String>) {
    for n in more {
        if !notes.contains(&n) {
            notes.push(n);
        }
    }
}

/// The error of a change that failed with `e`, and undoing it with `t`: `what`, and `more` after it. The cause is the one
/// that says a file is in use, for `in_use` and the exit code.
fn both_failed(e: anyhow::Error, t: anyhow::Error, what: &str, more: &str) -> anyhow::Error {
    if crate::held(&t) && !crate::held(&e) {
        let text = format!("{what}. The change: {e:#}. The next mod command tries again.{more} The undoing");
        return t.context(text);
    }
    let text = format!("{what} ({t:#}). The next mod command tries again.{more}");
    e.context(text)
}

/// On an error: another program has a file open, so the same command works later.
#[derive(Debug)]
pub(crate) struct InUse;

impl std::fmt::Display for InUse {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "a file is open in another program: close the game (or the other program that has it open) and run this again")
    }
}

/// `e`, with what to do when it comes from a file another program has open. (`HeldZip` says it itself.)
pub(crate) fn in_use(e: anyhow::Error) -> anyhow::Error {
    if crate::held(&e) && !e.is::<HeldZip>() && !e.is::<InUse>() { e.context(InUse) } else { e }
}

/// On an error of `State::tidy`: what is still not put back, and what to do.
#[derive(Debug)]
struct Unfinished(String);

impl std::fmt::Display for Unfinished {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// One error for all of `bad` (at least one): one that says a file is in use goes last, as the cause, and `what` gets the
/// text of the others.
fn all_of<C: std::fmt::Display + Send + Sync + 'static>(mut bad: Vec<anyhow::Error>, what: impl FnOnce(String) -> C) -> anyhow::Error {
    let cause = bad.remove(bad.iter().position(crate::held).unwrap_or(0));
    let others = bad.iter().map(|e| format!(" Also: {e:#}.")).collect();
    cause.context(what(others))
}

/// What to say of those of the person's own files that still have the name they are kept under, or whose folder is away.
pub(crate) fn still_kept<'a>(rpf: &Path, own: impl Iterator<Item = (&'a str, &'a str, bool)>) -> String {
    own.filter_map(|(rel, kept, sure)| {
        let what = kept_words(rpf, rel, kept, sure);
        match still_there(&rpf.join(kept)) {
            Ok(true) => Some(format!(" {what} Give it its old name back.")),
            Ok(false) => None,
            Err(_) => Some(format!(" {what} Give it its old name back when its folder is there again.")),
        }
    })
    .collect()
}

/// Whether the file `kept` is there. An error when that can't be told: its folder is away (a link to a drive that is not
/// connected).
fn still_there(kept: &Path) -> Result<bool> {
    match kept.metadata() {
        Ok(m) => return Ok(m.is_file()),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).with_context(|| format!("reading {}", kept.display())),
        Err(_) => {}
    }
    let dir = kept.parent().unwrap_or(kept);
    ensure!(dir.is_dir(), "{} can't be looked for, because the folder {} is not there: connect the drive it is on, or make the folder again if you deleted it", kept.display(), dir.display());
    Ok(false)
}

/// Whether `list` holds `rel` (archive paths: without case, as the game and the loader take them).
fn holds(list: &[String], rel: &str) -> bool {
    list.iter().any(|d| d.eq_ignore_ascii_case(rel))
}

/// The extensions of the files the loaded plugins write (`<entry>.<ext>`).
pub fn plugin_exts(ctx: &Ctx) -> Vec<String> {
    use vicerpf_core::plugin::Converter;
    ctx.plugins.iter().map(|p| p.ext().to_string()).collect()
}

/// The entry a mod file changes: its path with a converted form's extension (or a plugin's, `exts`) or
/// texture/stream file name taken off (`.../global.json` -> `.../global`, `.../x.ztd/tex.png` or `.dds`
/// -> `.../x.ztd`); a texture of a store names the store (`data/ttdb/ui/ttdb_ui.ttpf/tex.png` ->
/// `data/ttdb/ui/ttdb_ui.ttpf`).
pub fn target(f: &str, exts: &[String]) -> String {
    if let Some(stem) = crate::patch::stem(f).or(modpack::edit_of(f).map(|x| x.0)) {
        return stem.to_string();
    }
    let lower = f.to_ascii_lowercase();
    if let Some((dir, file)) = lower.rsplit_once('/') {
        let member = ((PLATFORMS.iter().any(|p| dir.ends_with(&p.ext("td"))) || crate::ttpf::split(f).is_some()) && (file.ends_with(".png") || file.ends_with(".dds"))) || ((file.ends_with(".opus") || file.ends_with(".wav")) && file.as_bytes().get(3) == Some(&b'_'));
        if member {
            return f[..dir.len()].to_string();
        }
    }
    match f.rsplit_once('.') {
        Some((stem, ext)) if crate::unconvert::WHOLE.contains(&ext.to_ascii_lowercase().as_str()) || exts.iter().any(|x| x == ext) => stem.to_string(),
        _ => f.to_string(),
    }
}

/// Entries changed by more than one installed mod: (entry, each mod's files for it in load order, with
/// whether the file is a converted form rather than a whole file). A path that names an entry itself
/// (`is_entry`, e.g. one of the game's own .xml files) is a whole file whatever its extension, as
/// modpack::rebuild takes it. Paths are compared without case (`COMMON.RPF/...` is `common.rpf/...`).
fn conflicts(st: &State, is_entry: &dyn Fn(&str) -> Result<bool>, exts: &[String]) -> Result<BTreeMap<String, Vec<(String, bool)>>> {
    let mut by: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
    for m in &st.mods {
        let mut seen = std::collections::BTreeSet::new();
        for f in m["files"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let converted = target(f, exts) != f && !is_entry(f)?;
            let key = if converted { target(f, exts) } else { f.to_string() }.to_ascii_lowercase();
            if seen.insert((key.clone(), converted)) {
                by.entry(key).or_default().push((State::name(m).to_string(), converted));
            }
        }
    }
    // `x` and `x.<type extension>` are one entry, as a name without its extension finds the entry
    // (`global.json` of builds before the second extension table, `global.zldbmt.json` now)
    // shortcut: a stem two entries of different types share is merged into the first of them, which can only add a conflict line
    for k in by.keys().cloned().collect::<Vec<_>>() {
        let Some((stem, ext)) = k.rsplit_once('.') else { continue };
        if !st.types.iter().any(|t| t == ext) || !by.contains_key(stem) {
            continue;
        }
        let mut v = by.remove(stem).unwrap();
        v.extend(by.remove(&k).unwrap());
        v.sort_by_key(|m| st.position(&m.0));
        by.insert(k, v);
    }
    by.retain(|_, v| v.iter().any(|m| m.0 != v[0].0));
    Ok(by)
}

/// What deploy makes of an entry that `mods` (in load order, with whether each uses a converted form)
/// change: the last whole file replaces what the mods before it did, converted edits merge and go on
/// top of it (modpack::rebuild).
fn outcome(mods: &[(String, bool)]) -> String {
    let Some(k) = mods.iter().rposition(|m| !m.1) else {
        return format!("their edits merge; {} wins where two change the same thing", mods.last().unwrap().0);
    };
    let mut s = if k == 0 { format!("{}'s whole file is the entry", mods[0].0) } else { format!("{}'s whole file replaces what the mods before it did", mods[k].0) };
    if k + 1 < mods.len() {
        let mut later: Vec<_> = mods[k + 1..].iter().map(|m| m.0.as_str()).collect();
        later.dedup();
        s += &format!("; the edits of {} are applied on top of it", later.join(", "));
    }
    s
}

/// A warning of an install: said on stderr, and kept for whoever asked for the install (the window shows them).
pub(crate) fn note(notes: &mut Vec<String>, text: String, shown: &str) {
    #[cfg(test)]
    tests::said(&text);
    eprintln!("{shown}{text}");
    notes.push(text);
}

/// Says `said` (a line of JSON for `--json`, and the words) and adds the words to `notes`.
fn report(json_out: bool, said: Vec<(Option<Value>, String)>, notes: &mut Vec<String>) {
    for (line, text) in said {
        if json_out {
            if let Some(l) = line {
                crate::said::line(l);
            }
            notes.push(text);
        } else {
            note(notes, text, "");
        }
    }
}

fn report_conflicts(json_out: bool, st: &State, is_entry: &dyn Fn(&str) -> Result<bool>, exts: &[String], notes: &mut Vec<String>) -> Result<()> {
    report(json_out, conflict_words(st, is_entry, exts)?, notes);
    Ok(())
}

fn conflict_words(st: &State, is_entry: &dyn Fn(&str) -> Result<bool>, exts: &[String]) -> Result<Vec<(Option<Value>, String)>> {
    let (mut told, mut said) = (Vec::new(), Vec::new());
    for (entry, mods) in conflicts(st, is_entry, exts)? {
        let what = outcome(&mods);
        let mut names: Vec<_> = mods.into_iter().map(|m| m.0).collect();
        names.dedup();
        let text = format!("conflict: {entry} is changed by {}; {what}", names.join(", "));
        said.push((Some(json!({ "conflict": entry, "mods": names, "wins": names.last(), "outcome": what })), text));
        // the last to win stays, unless that is one of them too and another is not
        let keep = names.iter().rfind(|n| !is_old_zip(st, n)).or(names.last()).cloned().unwrap_or_default();
        for old in names.into_iter().filter(|n| *n != keep && is_old_zip(st, n)) {
            if !told.contains(&old) {
                let text = format!("{old} came from a zip without a name, installed with vicerpf 0.9.9 or older. If it is the same mod as {keep}, uninstall {old}.");
                said.push((None, text));
                told.push(old);
            }
        }
    }
    Ok(said)
}

/// What a change would say of the mods as they are (conflicts, clashes): `uninstall` and `order` return only what they changed.
fn known(ctx: &Ctx, game: &Path, st: &State) -> Vec<String> {
    let exts = plugin_exts(ctx);
    let conflicts = conflict_words(st, &|f| Ok(holds(&st.entries, f)), &exts).unwrap_or_default();
    let said = conflicts.into_iter().chain(clash_words(st, game, &exts)).map(|(_, text)| text);
    said.chain(unread_words(game).into_iter().map(|(_, text)| text)).collect()
}

/// Whether the mod `name` is a package without a name that vicerpf 0.9.9 or older installed from a zip: it was called what its
/// temporary folder was, `vicerpf-zip-<process id>`, so the same zip never replaced it.
fn is_old_zip(st: &State, name: &str) -> bool {
    let id = name.strip_prefix("vicerpf-zip-").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    id && st.position(name).is_some_and(|i| named_after(&st.mods[i]).is_none())
}

/// Whether `f` (a mod file's path in the package) names an entry of the game itself, as modpack::rebuild
/// takes it (a texture of a store never does).
pub fn is_entry(ctx: &Ctx, game: &Path, f: &str) -> Result<bool> {
    match ctx.open(&format!("{}/{f}", game.display())) {
        _ if crate::ttpf::split(f).is_some() => Ok(false),
        Ok((_, e)) => Ok(e.is_some()),
        Err(e) if e.is::<crate::NoEntry>() => Ok(false),
        Err(e) => Err(e.context(format!("looking for {f} in the game"))),
    }
}

/// The files of the installed mods, in load order, as `deploy` packs them: (path in the package, file);
/// the mod `from` names is taken from that folder rather than its package.
fn mod_files(st: &State, from: Option<(&str, &Path)>) -> Vec<(String, PathBuf)> {
    let mut files = Vec::new();
    for m in &st.mods {
        let dir = match from {
            Some((n, d)) if n == State::name(m) => d.to_path_buf(),
            _ => st.package(State::name(m)),
        };
        for f in m["files"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|f| streamed(f).is_none()) {
            // part by part: a message names the file with the system's own separators
            files.push((f.to_string(), f.split('/').fold(dir.clone(), |p, s| p.join(s))));
        }
    }
    files
}

/// The archive or texture store of the game a mod file goes into, as `modpack::build` groups them
/// (lower case: the game and the loader take paths without case); none outside every archive.
fn archive_of(game: &Path, f: &str) -> Option<String> {
    let k = modpack::archive_parts(game, f)?;
    Some(f.split('/').take(k).collect::<Vec<_>>().join("/").to_ascii_lowercase())
}

/// Whether the mod file `f` goes into the game's car lists (`newcar::METADATA`).
fn car_file(f: &str) -> bool {
    let at = newcar::METADATA;
    f.len() > at.len() + 1 && f.is_char_boundary(at.len()) && f[..at.len()].eq_ignore_ascii_case(at) && f[at.len()..].starts_with('/')
}

/// Whether `rel` is one of the two archives the small way changes (`State::small`).
fn holds_copy(rel: &str) -> bool {
    [modpack::SCRIPT, modpack::CHANGES].iter().any(|a| rel.eq_ignore_ascii_case(a))
}

/// Whether the mod file `f` goes into one of the copies `small` tells of.
fn in_copy(f: &str, small: &Small) -> bool {
    (small.cars && car_file(f)) || (!small.levels.is_empty() && modpack::level_of(f).is_some_and(|x| small.levels.contains(&x)))
}

/// `archive_of`, or the two archives that a file which goes into a copy changes (`State::small`).
pub(crate) fn archives_for(game: &Path, f: &str, small: &Small) -> BTreeSet<String> {
    if in_copy(f, small) {
        return [modpack::SCRIPT, modpack::CHANGES].map(String::from).into();
    }
    archive_of(game, f).into_iter().collect()
}

/// The paths of `m`'s files.
fn paths_of(m: &Value) -> impl Iterator<Item = &str> {
    m["files"].as_array().into_iter().flatten().filter_map(Value::as_str)
}

/// The archives `m`'s files go into: what installing, removing or moving that mod can change.
fn archives_of(game: &Path, m: &Value, small: &Small) -> BTreeSet<String> {
    paths_of(m).flat_map(|f| archives_for(game, f, small)).collect()
}

/// What of `files` can go into copies (`State::small`): the car lists, and the archives in `levels.rpf` that a file goes
/// into. Not one that a file replaces, takes out or names another way, and none when a file replaces a whole archive that
/// this way needs.
pub(crate) fn goes_small(files: &[(String, PathBuf)]) -> Small {
    let whole = |a: &str| files.iter().any(|(f, _)| f.eq_ignore_ascii_case(a));
    if whole(modpack::SCRIPT) || whole(modpack::CHANGES) {
        return Small::default();
    }
    let (packs, inner) = newcar::METADATA.split_once('/').unwrap();
    let cars = files.iter().any(|(f, _)| car_file(f)) && !whole(packs);
    let levels: BTreeSet<String> = if whole(modpack::LEVELS) { BTreeSet::new() } else { files.iter().filter_map(|(f, _)| modpack::level_of(f)).collect() };
    // each one by its path without the extension and by the hash of that, as a mod file can name it
    let names = |x: &str| {
        let name = x.trim_end_matches(".rpf").to_ascii_lowercase();
        [format!("{:016x}", vicerpf_core::hash::name64(&name)), name]
    };
    let mut by_name: BTreeMap<String, Vec<&String>> = BTreeMap::new();
    for (n, x) in levels.iter().flat_map(|x| names(x).map(|n| (n, x))) {
        by_name.entry(n).or_default().push(x);
    }
    let lists = names(inner);
    let mut odd = Small::default();
    for (f, _) in files {
        let f = f.to_ascii_lowercase();
        let Some((archive, rest)) = f.split_once('/').filter(|(a, _)| [packs, modpack::LEVELS].contains(a)) else { continue };
        let goes_in = if archive == packs { car_file(&f).then(|| inner.to_ascii_lowercase()) } else { modpack::level_of(&f) };
        for i in rest.match_indices('/').map(|(i, _)| i).chain([rest.len()]) {
            let run = &rest[..i];
            let own = goes_in.as_deref() == Some(run);
            let run = [".delete", ".rename", ".like"].iter().find_map(|x| run.strip_suffix(x)).unwrap_or(run);
            let run = run.strip_suffix(".rpf").unwrap_or(run);
            if archive == packs {
                odd.cars |= goes_in.is_none() && lists.iter().any(|n| n == run);
            } else if let Some(same) = by_name.get(run).filter(|same| !own || same.len() > 1) {
                // (its path in one mod and its hash in another are one archive: all of it goes one way)
                odd.levels.extend(same.iter().map(|x| x.to_string()));
            }
        }
    }
    let mut small = Small { cars, levels: levels.clone() };
    small.take_out(&odd);
    small
}

/// The archives in the mods folder that no installed mod's file goes into: a change could not remove them
/// (the game had them open), and the game still reads them. A mod's file is an archive itself or lies in it.
fn leftovers(st: &State) -> Vec<String> {
    let files: Vec<String> = st.mods.iter().flat_map(|m| m["files"].as_array().into_iter().flatten().filter_map(Value::as_str)).map(str::to_ascii_lowercase).collect();
    let in_it = |f: &str, d: &str| f.strip_prefix(d).is_some_and(|r| r.is_empty() || r.starts_with('/'));
    let used = |d: &str| files.iter().any(|f| if in_copy(f, &st.small) { holds_copy(d) } else { in_it(f, d) });
    st.deployed.iter().filter(|d| !used(&d.to_ascii_lowercase())).cloned().collect()
}

/// What is at a leftover's path now.
#[derive(Clone, Copy, PartialEq)]
enum Left {
    /// nothing: it was deleted by hand
    Gone,
    /// the archive that a change could not remove (`State::left`), or one `mod live` wrote (`State::live_wrote`)
    Ours,
    /// another file, or that archive changed: not vicerpf's to delete
    Changed,
    /// no telling: `State::left` does not have it (the list is from vicerpf 0.9.9 or older), nor `State::live_wrote` its size
    Unknown,
}

/// The size and write time of the file at `p`.
fn stamp(p: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(p).ok().filter(|m| m.is_file())?;
    Some((m.len(), modpack::filetime(&m).ok()?))
}

/// The size of the archive `mod live` wrote as `rel`, when the list has it.
fn live_size(st: &State, rel: &str) -> Option<u64> {
    st.live_wrote.iter().find(|w| w.0.eq_ignore_ascii_case(rel))?.1
}

fn left_now(st: &State, rel: &str) -> Left {
    let p = st.root.join("rpf").join(rel);
    if !p.is_file() {
        return Left::Gone;
    }
    if let Some(size) = live_size(st, rel) {
        return if stamp(&p).is_some_and(|s| s.0 == size) { Left::Ours } else { Left::Changed };
    }
    match st.left.iter().find(|l| l.0.eq_ignore_ascii_case(rel)) {
        None => Left::Unknown,
        Some(l) if stamp(&p) == Some((l.1, l.2)) => Left::Ours,
        Some(_) => Left::Changed,
    }
}

/// Whether the file at `rel` is the person's own and not an archive vicerpf wrote, and whether that is certain. `st` is the
/// list before the change.
fn not_ours(st: &State, rel: &str) -> Option<bool> {
    if !st.root.join("rpf").join(rel).is_file() {
        return None;
    }
    if !holds(&st.deployed, rel) {
        return Some(true);
    }
    // one the installed mods go into is taken for vicerpf's, unless the list has the size `mod live` gave it
    let left = holds(&leftovers(st), rel);
    match left_now(st, rel) {
        Left::Changed if left || live_size(st, rel).is_some() => Some(true),
        Left::Unknown if left => Some(false),
        _ => None,
    }
}

/// A free name to keep the person's own archive `rel` under: neither the loader nor vicerpf reads it as an archive (they
/// go by `.rpf` at the end), and no change removes it, as it does what `modpack::aside` names.
fn kept_name(rpf: &Path, rel: &str) -> String {
    let names = std::iter::once(format!("{rel}.kept")).chain((2..).map(|n| format!("{rel}.kept-{n}")));
    names.into_iter().find(|n| rpf.join(n).symlink_metadata().is_err()).unwrap()
}

/// What to say of the person's archive `rel`, now `kept`. `sure`: it is not one vicerpf wrote (`not_ours`).
fn kept_words(rpf: &Path, rel: &str, kept: &str, sure: bool) -> String {
    // part by part: the system's own separators
    let kept = kept.split('/').fold(rpf.to_path_buf(), |p, s| p.join(s));
    if sure { format!("Your own {rel} was kept as {}.", kept.display()) } else { format!("The {rel} that was there may be your own, so it was kept as {}.", kept.display()) }
}

/// The `leftovers` that are still in the folder: one may have been deleted or replaced by hand since. It stays listed
/// until the next change. While `mod live` has the archives only those that may be the person's own: the next change
/// deletes the others, and `live`'s own warning covers them.
fn left_there(st: &State) -> Vec<String> {
    leftovers(st).into_iter().filter(|d| match left_now(st, d) {
        Left::Ours => st.live.is_none(),
        Left::Unknown => true,
        Left::Gone | Left::Changed => false,
    }).collect()
}

/// How a person gets rid of what `left_there` names, when `State::left` has all of it.
const CLEAR_LEFT: &str = "Close the game, or whatever has the file open, then redeploy (Redeploy all in the window, `vicerpf mod redeploy` in a terminal) or make any other mod change";
/// The same when it does not: only a redeploy, or `mod live` ending, deletes such a file.
const CLEAR_UNKNOWN: &str = "Close the game, or whatever has the file open, then redeploy (Redeploy all in the window, `vicerpf mod redeploy` in a terminal). That deletes the file: if it is your own, move it out of the folder first";

/// What to tell the person of `left_there`.
fn left_text(st: &State) -> Option<String> {
    let left = left_there(st);
    if left.is_empty() {
        return None;
    }
    let clear = if left.iter().any(|d| left_now(st, d) == Left::Unknown) { CLEAR_UNKNOWN } else { CLEAR_LEFT };
    Some(format!("left from an earlier change, no installed mod uses it and the game still reads it: {}. {clear}.", left_paths(st).join(", ")))
}

fn left_paths(st: &State) -> Vec<String> {
    left_there(st).iter().map(|d| st.root.join("rpf").join(d).display().to_string()).collect()
}

/// Rebuilds the archives the installed mods go into, and deletes the ones no longer needed: all of
/// them are built first (`.partial`), what is about to change is listed in mods.json (`State::undo`),
/// then they are put in place, each archive they replace or remove kept aside. The caller's save keeps
/// the change; until then a failure or a stop is undone (`change`, `State::tidy`). The mod `from` names
/// is built from that folder (an install, before its copy is in place). With `touched` (mods' manifests), just the
/// archives those go into are rebuilt (from every mod's files that go into them) and the others stay as they are,
/// unless all must be: `mod live` wrote into them, the game version changed, one is missing, or the car lists go another
/// way (`State::small`: the small one, or `packs.rpf` when these mods or this game don't allow that). What an
/// earlier change could not remove (`leftovers`) goes too, whatever `touched` says, while it is still that file
/// (`left_now`); one of a list that does not tell goes only when `touched` is none or goes into it. A file of the person's
/// own where an archive goes is moved to a name of its own first (`not_ours`, `State::moved`). What it warns of is
/// added to `notes`. Returns what to say of the files it moved, for `keep`: until the change is kept they may go back.
fn deploy(ctx: &Ctx, game: &Path, st: &mut State, from: Option<(&str, &Path)>, touched: Option<&[Value]>, notes: &mut Vec<String>) -> Result<Vec<String>> {
    notes.append(&mut st.told);
    let files = mod_files(st, from);
    smallest(&files, |small| deploy_as(ctx, game, st, from, touched, notes, small))
}

/// Runs `f`, which changes nothing when it gives a `NoLine` error, with all of `files` in the small way that can go that way.
fn smallest<T>(files: &[(String, PathBuf)], mut f: impl FnMut(&Small) -> Result<T>) -> Result<T> {
    let mut small = goes_small(files);
    loop {
        match f(&small) {
            Err(e) if e.downcast_ref::<modpack::NoLine>().is_some_and(|no| small.take_out(&no.0)) => {}
            r => return r,
        }
    }
}

/// What a deploy does with the archives in `rpf`, found out before anything is built (`Going::new`).
struct Going {
    /// the mods' files that go into the archives that are built
    files: Vec<(String, PathBuf)>,
    /// the archives that are built, when not all of them are
    only: Option<BTreeSet<String>>,
    /// `leftovers`: all of them, those that go, those that are not vicerpf's any more and those there is no telling of
    left: Vec<String>,
    going: Vec<String>,
    changed: Vec<String>,
    unknown: Vec<String>,
}

impl Going {
    /// As for `deploy_as`; `was` is the list before the change.
    fn new(game: &Path, st: &State, was: &State, from: Option<(&str, &Path)>, touched: Option<&[Value]>, small: &Small) -> Result<Going> {
        let rpf = st.root.join("rpf");
        let mut files = mod_files(st, from);
        let cars = files.iter().any(|f| car_file(&f.0));
        let had_cars = was.mods.iter().flat_map(paths_of).any(car_file);
        let levels: BTreeSet<String> = files.iter().filter_map(|f| modpack::level_of(&f.0)).collect();
        let had_levels: BTreeSet<String> = was.mods.iter().flat_map(paths_of).filter_map(modpack::level_of).collect();
        let only = touched.map(|t| {
            // (what no mod goes into now was in the way of before)
            let stays = |f: &str| if car_file(f) { cars } else { modpack::level_of(f).is_none_or(|x| levels.contains(&x)) };
            let mut o: BTreeSet<String> = t.iter().flat_map(paths_of).flat_map(|f| archives_for(game, f, if stays(f) { small } else { &st.small })).collect();
            // (the list can have a copy that no mod goes into: `take_off` leaves the archives as they are)
            if (small.any() || st.small.any()) && (*small != st.small || o.iter().any(|a| holds_copy(a))) {
                o.extend([modpack::SCRIPT, modpack::CHANGES].map(String::from));
            }
            // one that goes the other way now goes out of the archive it was in, or comes back into it
            if st.small.levels.symmetric_difference(&small.levels).any(|x| levels.contains(x) && had_levels.contains(x)) {
                o.insert(modpack::LEVELS.to_string());
            }
            o
        });
        let left = leftovers(st);
        let mut going = Vec::new();
        let mut changed = Vec::new();
        let mut unknown = Vec::new();
        for d in &left {
            match left_now(st, d) {
                Left::Gone | Left::Ours => going.push(d.clone()),
                Left::Changed => changed.push(d.clone()),
                Left::Unknown if only.as_ref().is_none_or(|o| o.contains(&d.to_ascii_lowercase())) => going.push(d.clone()),
                Left::Unknown => unknown.push(d.clone()),
            }
        }
        let all = (cars && had_cars && small.cars != st.small.cars) || st.live.is_some() || st.built_for != game_build(game)? || st.deployed.iter().any(|d| !left.contains(d) && !rpf.join(d).is_file());
        let only = only.filter(|_| !all);
        let mut to = Going { files: Vec::new(), only, left, going, changed, unknown };
        // those no mod changes any more are taken away below
        for d in st.deployed.iter().filter(|d| to.rebuilt(d) || to.going.contains(d)) {
            modpack::not_the_games(&rpf.join(d), game, d, Some(&st.root))?;
        }
        files.retain(|(f, _)| {
            let a = archives_for(game, f, small);
            a.is_empty() || a.iter().any(|a| to.rebuilt(a))
        });
        to.files = files;
        Ok(to)
    }

    /// Whether the archive `a` is built again, or goes when no mod goes into it.
    fn rebuilt(&self, a: &str) -> bool {
        self.only.as_ref().is_none_or(|o| o.contains(&a.to_ascii_lowercase()))
    }

    /// The archives of the last deploy that go when `built` are the ones that are written.
    fn gone(&self, st: &State, built: &[String]) -> Vec<String> {
        st.deployed.iter().filter(|d| if self.left.contains(d) { self.going.contains(d) } else { self.rebuilt(d) } && !holds(built, d)).cloned().collect()
    }
}

/// The files of the person's own where the archives `built` go, each with whether that is certain, and the name each is kept
/// under. `was`: the list before the change.
#[allow(clippy::type_complexity)]
fn in_the_way(was: &State, built: &[String]) -> (Vec<(String, bool)>, Vec<(String, String)>) {
    let rpf = was.root.join("rpf");
    let own: Vec<(String, bool)> = built.iter().filter_map(|b| Some((b.clone(), not_ours(was, b)?))).collect();
    let moved = own.iter().map(|(r, _)| (r.clone(), kept_name(&rpf, r))).collect();
    (own, moved)
}

/// Says which of `files`, the ones that are built now, go into a copy of a whole big archive: once for the car lists and once
/// for `LEVELS`, also when `deploy` starts over.
fn tell_whole(files: &[(String, PathBuf)], small: &Small, notes: &mut Vec<String>) {
    let mut tell = |what: String, whole: &str| {
        let goes = format!(" a copy of the game's whole {whole}, which takes longer and more room");
        if !notes.iter().any(|n| n.contains(&goes)) {
            note(notes, what + &goes + ": these mods, or this version of the game, don't allow the small way", "");
        }
    };
    if !small.cars && files.iter().any(|f| car_file(&f.0)) {
        tell("the added cars go into".into(), newcar::METADATA.split('/').next().unwrap());
    }
    // (also a whole archive in there, and a file in none)
    let whole = |f: &str| match modpack::level_of(f) {
        Some(x) => (!small.levels.contains(&x)).then(|| format!("what changes {}/{x}", modpack::LEVELS)),
        None => f.split_once('/').filter(|p| p.0.eq_ignore_ascii_case(modpack::LEVELS)).map(|_| f.to_string()),
    };
    if let Some(what) = files.iter().find_map(|f| whole(&f.0)) {
        tell(what + " goes into", modpack::LEVELS);
    }
}

/// `deploy`, with what `small` has in the small way. A `NoLine` error says what of it can't go that way: nothing is changed
/// then.
fn deploy_as(ctx: &Ctx, game: &Path, st: &mut State, from: Option<(&str, &Path)>, touched: Option<&[Value]>, notes: &mut Vec<String>, small: &Small) -> Result<Vec<String>> {
    let rpf = st.root.join("rpf");
    let mut was = State::load(&st.root)?;
    let had_copies = was.mods.iter().flat_map(paths_of).any(|f| in_copy(f, &was.small));
    let mut to = Going::new(game, st, &was, from, touched, small)?;
    let files = std::mem::take(&mut to.files);
    tell_whole(&files, small, notes);
    for (rel, _) in &st.packs {
        modpack::not_the_games(&rpf.join(rel), game, rel, Some(&st.root))?;
    }
    let built = if files.is_empty() { Vec::new() } else { modpack::build_as(ctx, game, files, &rpf, false, modpack::Dest::Mods(&st.root), small)? };
    let _unused = modpack::Unused::of(&built);
    let (lists, at) = if small.cars { (modpack::SCRIPT, modpack::COPY) } else { newcar::METADATA.split_once('/').unwrap() };
    if let Some(b) = built.iter().find(|b| b.rel.eq_ignore_ascii_case(lists)) {
        // an install is refused; any other change goes on, so that a mod can still be taken out
        match cars_in_all(ctx, game, &b.tmp, at).context("counting the cars") {
            Ok(Some(n)) if n > CAR_PLACES => {
                let text = format!("the game has room for {CAR_PLACES} cars, its own and the added ones, and there would be {n}: uninstall a mod that adds a car first");
                ensure!(from.is_none(), "{text}");
                note(notes, text, "warning: ");
            }
            Err(e) if from.is_some() => return Err(e),
            Err(e) => note(notes, format!("{e:#}"), "warning: "),
            Ok(_) => {}
        }
    }
    let exts = plugin_exts(ctx);
    let mut entries: Vec<String> = Vec::new();
    for f in st.mods.iter().flat_map(|m| m["files"].as_array().into_iter().flatten().filter_map(Value::as_str)) {
        if target(f, &exts) != f && !holds(&entries, f) && is_entry(ctx, game, f)? {
            entries.push(f.to_string());
        }
    }
    let rels: Vec<String> = built.iter().map(|b| b.rel.clone()).collect();
    let gone = to.gone(st, &rels);
    let untouched: Vec<String> = st.deployed.iter().filter(|d| !to.rebuilt(d) && !to.left.contains(d)).cloned().collect();
    let Going { left, changed, unknown, .. } = to;
    // the new packs are copied beside their places before anything is moved
    let mut packs = Vec::new();
    for (rel, new) in &st.packs {
        let to = rpf.join(rel);
        let tmp = partial(&to);
        if let Some((from, hash)) = new {
            own::copy(from, &tmp, hash)?;
        }
        packs.push((to, new.is_some().then_some(tmp)));
    }
    was.undo = built.iter().map(|b| b.rel.clone()).chain(gone.iter().cloned()).chain(st.packs.iter().map(|p| p.0.clone())).map(|r| (r.clone(), rpf.join(&r).is_file())).collect();
    let (own, moved) = in_the_way(&was, &rels);
    was.moved = moved;
    was.swap = from.map(|f| f.0).filter(|n| was.position(n).is_some()).map(String::from);
    was.save()?;
    for (rel, kept) in &was.moved {
        let p = rpf.join(rel);
        patiently(|| std::fs::rename(&p, rpf.join(kept))).with_context(|| format!("moving your own {} aside: close the program that has it open", p.display()))?;
    }
    if let Some((name, src)) = from {
        if let Some(i) = st.position(name) {
            st.new_loose(&st.mods[i], src)?;
        }
    }
    // the old `CHANGES` can name the copies in the old `SCRIPT`: it goes first, and while it can't, that one stays too, and
    // so does all that the cars in it need (the change fails)
    let mut names_copy = None;
    if let Some(old) = gone.iter().find(|d| d.eq_ignore_ascii_case(modpack::CHANGES)).filter(|d| was.small.any() || left.contains(d)) {
        let p = rpf.join(old);
        if p.is_file() {
            names_copy = patiently(|| std::fs::rename(&p, modpack::aside(&p))).err();
        }
    }
    if let Some(e) = names_copy.take_if(|_| had_copies || built.iter().any(|b| b.rel.eq_ignore_ascii_case(modpack::SCRIPT))) {
        return Err(e).with_context(|| format!("replacing {}", rpf.join(modpack::CHANGES).display()));
    }
    for (to, new) in packs {
        let closed = || format!("{} {}: close the game first", if new.is_some() { "writing" } else { "removing" }, to.display());
        if to.is_file() {
            patiently(|| std::fs::rename(&to, modpack::aside(&to))).with_context(closed)?;
        }
        if let Some(tmp) = &new {
            patiently(|| std::fs::rename(tmp, &to)).with_context(closed)?;
        }
    }
    let written = modpack::commit(ctx, built)?;
    let mut kept = Vec::new();
    let mut removed = Vec::new();
    st.left.clear();
    for old in gone {
        let p = rpf.join(&old);
        if p.is_file() {
            let r = match &names_copy {
                Some(e) if holds_copy(&old) => Err(std::io::Error::new(e.kind(), e.to_string())),
                _ => patiently(|| std::fs::rename(&p, modpack::aside(&p))),
            };
            if let Err(e) = r {
                // the game may have it open: listed still, the next deploy removes it
                note(notes, format!("{} is no longer used by any installed mod but could not be removed ({e}). {CLEAR_LEFT}.", p.display()), "warning: ");
                st.left.extend(stamp(&p).map(|(size, time)| (old.clone(), size, time)));
                kept.push(old);
                continue;
            }
        }
        removed.push(old);
    }
    for d in changed {
        let why = if live_size(st, &d).is_some() { "it is not the archive `mod live` wrote there" } else { "it changed since vicerpf could not remove it" };
        note(notes, format!("{} was left alone because {why}.", rpf.join(&d).display()), "warning: ");
        removed.push(d);
    }
    // the list of archives written in place names none that is gone, or that is not vicerpf's
    modpack::signed_list(&rpf, &removed, &[]).with_context(|| format!("writing {}", rpf.join(modpack::SIGNED).display()))?;
    st.deployed = untouched.into_iter().chain(written).chain(kept).chain(unknown).collect();
    st.deployed.sort_by_key(|d| d.to_ascii_lowercase());
    st.built_for = game_build(game)?;
    st.small = small.clone();
    st.entries = entries;
    st.types = (0..=255).filter_map(|t| ctx.exe.ext(t)).map(String::from).collect();
    st.live = None;
    st.live_wrote.clear();
    let mut moved = Vec::new();
    for ((rel, sure), (_, kept)) in own.iter().zip(&was.moved) {
        let what = kept_words(&rpf, rel, kept, *sure);
        moved.push(format!("{what} The game now reads the one built for your mods. To use yours again, uninstall the mods that go into it, then give it its old name back. If you don't need it, delete it."));
    }
    report_conflicts(ctx.json, st, &|f| Ok(holds(&st.entries, f)), &exts, notes)?;
    report_or_loader(ctx.json, st, game, &exts, notes);
    Ok(moved)
}

/// Saves the list, which keeps the change (the last step that can fail), then says what `deploy` returned.
fn keep(st: &State, moved: Vec<String>, notes: &mut Vec<String>) -> Result<()> {
    st.save()?;
    for text in moved {
        note(notes, text, "warning: ");
    }
    Ok(())
}

/// Why `install` failed: its archives could not be built or put in place (the mods folder is as it was).
#[derive(Debug)]
pub struct NotBuilt;
impl std::fmt::Display for NotBuilt {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the mod's archives could not be built and put in place")
    }
}

/// Why `install` refused a mod: it was made for game version `want` and the game is `have` (`--force` installs it).
#[derive(Debug)]
pub struct WrongBuild {
    pub name: String,
    pub want: String,
    pub have: String,
}
impl std::fmt::Display for WrongBuild {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} is for game version {:?}, this game is {}: look for a newer version of the mod, or install it anyway (--force on the command line)", self.name, self.want, self.have)
    }
}
impl std::error::Error for WrongBuild {}

/// What `install` did: the mod's name, and what it warned of on the way (all but the missing mod loader, which
/// `loader_missing` tells).
#[derive(Debug)]
pub struct Installed {
    pub name: String,
    pub notes: Vec<String>,
    /// The one of `notes` that says which mod it took the place of.
    pub replaced: Option<String>,
    /// Whether that mod has the new one's author, or neither names one.
    pub same_author: bool,
}

/// Installs the mod in `src`, all or nothing: its files are copied in beside its package, its archives
/// (with every installed mod's) are built and put in place, the copy takes the package's place and the
/// mod is listed; a failure at any step leaves the mods folder as it was (`change`).
pub fn install(ctx: &Ctx, game: &Path, root: &Path, src: &Path, force: bool) -> Result<Installed> {
    install_as(ctx, game, root, src, None, force)
}

/// The manifest's own field of a mod whose package gave no name: what the name was made from (`{"zip": <name>}` or
/// `{"folder": <name>}`), as it was before another mod held it. A package can't set it (`install_as`).
pub(crate) const NAMED_AFTER: &str = "named_after";

/// Of a mod whose package gave no name: "zip" or "folder", and the name made from it.
fn named_after(m: &Value) -> Option<(&str, &str)> {
    m[NAMED_AFTER].as_object()?.iter().next().and_then(|(k, v)| Some((k.as_str(), v.as_str()?)))
}

/// The name of a mod called `name` after its `kind` (zip or folder): that of the installed mod that was named after the same,
/// which it replaces, else the first of <name>, <name>-<kind>, <name>-<kind>-2 ... that no mod has. So it never takes the
/// place of a mod that gave its own name.
fn free_name(st: &State, kind: &str, name: &str) -> String {
    let all: Vec<Value> = st.every().into_iter().map(|m| m.0).collect();
    if let Some(same) = all.iter().find(|o| named_after(o).is_some_and(|(_, n)| n.eq_ignore_ascii_case(name))) {
        return State::name(same).to_string();
    }
    let held = |n: &String| all.iter().any(|o| State::name(o).eq_ignore_ascii_case(n));
    let ways = [name.to_string(), format!("{name}-{kind}")].into_iter().chain((2..).map(|n| format!("{name}-{kind}-{n}")));
    ways.into_iter().find(|n| !held(n)).unwrap()
}

/// How `install_folder` takes its mod folder.
#[derive(Clone, Copy, Default)]
struct As {
    /// `foreign::convert` made it just now, so its `NAMED_AFTER` is true
    made: bool,
    /// it was in a zip
    zip: bool,
    /// also when it is for another version of the game
    force: bool,
    /// it is an installed mod that was off (`off::turn_on`)
    on: bool,
    /// the folder beside it is the mod's too (`own::beside`)
    beside: bool,
}

/// What an install says when the mod `new` took the place of `old`. `zip`: `new` came in a zip.
fn replaced(old: &Value, new: &Value, zip: bool) -> String {
    let said = |m: &Value, k: &str| m[k].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let was = match (said(old, "version"), said(old, "author")) {
        (Some(v), Some(a)) => format!(", version {v} by {a}"),
        (Some(v), None) => format!(", version {v}"),
        (None, Some(a)) => format!(", by {a}"),
        (None, None) => String::new(),
    };
    let now = said(new, "version").map_or("The new one".into(), |v| format!("Version {v}"));
    let other = match (named_after(new), named_after(old)) {
        (Some(("folder", _)), _) if zip => " If that was a different mod, rename the folder in the zip and install both.".into(),
        (Some((kind, _)), _) => format!(" If that was a different mod, rename the {kind} and install both."),
        // whether the old one came in a zip is not known
        (None, Some(("folder", _))) => " It had its name from its folder, or from the folder in its zip. If that was a different mod, rename that folder and install both.".into(),
        (None, Some((kind, _))) => format!(" It had its name from its {kind}. If that was a different mod, rename that {kind} and install both."),
        (None, None) => String::new(),
    };
    format!("{} was installed already{was}. {now} replaced it.{other}", State::name(new))
}

/// `install`, with the name another tool's package gets when it gives none, and what that name is from ("zip" or "folder"):
/// None for its folder's name.
fn install_as(ctx: &Ctx, game: &Path, root: &Path, src: &Path, name: Option<(&str, &str)>, force: bool) -> Result<Installed> {
    ensure!(src.exists(), "there is no {}", src.display());
    let mut notes = Vec::new();
    // another tool's package: made into a mod folder of vicerpf's own first
    if crate::foreign::kind(src).is_some() {
        let tmp = vicerpf_core::temp::folder("foreign")?;
        // one level down: the patches it writes beside the mod folder are in `tmp` too
        let out = tmp.join("mod");
        std::fs::create_dir(&out).with_context(|| format!("making {}", out.display()))?;
        let d = crate::foreign::convert(ctx, game, src, name, &out, &mut notes)?;
        let i = install_folder(ctx, game, root, &d, As { made: true, zip: name.is_some(), force, ..As::default() })?;
        return Ok(Installed { notes: notes.into_iter().chain(i.notes).collect(), ..i });
    }
    install_folder(ctx, game, root, src, As { zip: name.is_some(), force, beside: own::beside(src, name), ..As::default() })
}

/// `install` of a mod folder of vicerpf's own.
fn install_folder(ctx: &Ctx, game: &Path, root: &Path, src: &Path, As { made, zip, force, on, beside }: As) -> Result<Installed> {
    let not = if on { "stays off" } else { "is not installed" };
    let mut notes = Vec::new();
    let mut m = manifest(src)?;
    if !made && !on {
        m.as_object_mut().unwrap().remove(NAMED_AFTER);
    }
    off::plain_manifest(&mut m);
    let name = State::name(&m).to_string();
    let (want, have) = (m["build"].as_str().unwrap_or_default(), game_build(game)?);
    if want != have && on {
        note(&mut notes, format!("{name} was made for game version {want}, and the game is {have} now: check that it still works"), "warning: ");
    } else if want != have && !force {
        bail!(WrongBuild { name, want: want.to_string(), have });
    }
    let mut left = Vec::new();
    if !on {
        modpack::mod_files(src, &mut left)?;
        own::not_the_pack(&mut left);
    }
    for w in left {
        note(&mut notes, w, "warning: ");
    }
    // a listed file in no archive of the game is said here, once, and not copied in
    let (files, loose): (Vec<&str>, Vec<&str>) = m["files"].as_array().unwrap().iter().filter_map(Value::as_str).partition(|f| modpack::archive_parts(game, f).is_some());
    for f in loose.iter().filter(|f| streamed(f).is_none()) {
        note(&mut notes, format!("{f}: not in a folder named as an archive or texture store of the game, so it is left out"), "warning: ");
    }
    let (files, stream) = (files, loose.iter().copied().filter(|f| streamed(f).is_some()).collect::<Vec<_>>());
    ensure!(files.len() + stream.len() > 0, "{name}: none of its files is in a folder named as an archive or texture store of the game, so there is nothing to install");
    for f in &stream {
        write::read_loose(&std::fs::read(src.join(f)).with_context(|| format!("reading {f}"))?).with_context(|| format!("{name}: {f}: `vicerpf cat --loose` writes a file the loader takes"))?;
    }
    m["files"] = json!(files.into_iter().chain(stream).collect::<Vec<_>>());
    // the folder of another tool's package has no pack, and a mod that was off has its own in place already
    let pack = if made || on { None } else { own::find(src, beside).with_context(|| format!("{name} {not}"))? };
    let mut placed = Placed::default();
    let mut at = (0, 0);
    let after = change(game, root, |st| {
        placed = place(st, &mut m, zip, on)?;
        let (name, touched) = (placed.name.clone(), &placed.touched);
        let ours = can_be(st, &name, src).map_err(|e| crate::said::stays(&format!("{name} {not}"), &e))?;
        let loose = st.loose(&name);
        st.packs = st.packs_for(&m, pack.as_ref(), placed.old.as_ref(), on, &mut notes).with_context(|| format!("{name} {not}"))?;
        // the pack as it is now is the one it has from here
        if let Some(p) = &pack {
            m["pack"] = json!(p.hash);
            let i = st.position(&name).unwrap();
            st.mods[i]["pack"] = json!(p.hash);
        }
        #[cfg(test)]
        tests::meanwhile("copied");
        // the listed files copied in beside first: a name or a disk that does not take them stops here
        let pkg = st.package(&name);
        let (staging, old) = (pkg.with_file_name(format!("{name}~new")), pkg.with_file_name(format!("{name}~old")));
        for f in m["files"].as_array().unwrap().iter().filter_map(Value::as_str) {
            // looked at again now: the folder may have changed since the manifest was read
            listed(src, f).context("nothing was installed")?;
            let to = staging.join(f);
            let copied = if on { same_file(&src.join(f), &to, &st.loose_tmp()) } else { std::fs::create_dir_all(to.parent().unwrap()).and_then(|_| std::fs::copy(src.join(f), &to)).map(drop).map_err(Into::into) };
            copied.with_context(|| format!("copying {f} to {}", staging.display()))?;
            // another file than the one the game reads now, also when their sizes and times are the same
            if let Some(there) = streamed(f).filter(|_| ours.is_some()).map(|n| loose.join(n)) {
                if same_stamp(&to, &there)? {
                    later(&to).with_context(|| format!("copying {f} to {}", staging.display()))?;
                }
            }
        }
        write_json(&staging.join(MANIFEST), &m)?;
        #[cfg(test)]
        tests::meanwhile("built");
        // built from the copy, which is what stays installed; a message names the mod's own files
        let own = |e: anyhow::Error| match format!("{e:#}") {
            // (a file that is held open keeps its own error: `held` looks for it)
            t if !crate::held(&e) && t.contains(&*staging.to_string_lossy()) => anyhow::anyhow!(t.replace(&*staging.to_string_lossy(), &src.to_string_lossy())),
            _ => e,
        };
        let moved = deploy(ctx, game, st, Some((&name, &staging)), Some(touched), &mut notes).map_err(own).context(NotBuilt)?;
        #[cfg(test)]
        tests::step(root, 1)?;
        // the ones the old version has too: `tidy` puts those back when this is undone, and removes the others when it is kept
        if ours.is_some() {
            for f in stream_paths(&m).filter(|f| ours.as_ref().is_some_and(|had| has_file(had, streamed(f).unwrap()))) {
                let to = loose.join(streamed(f).unwrap());
                same_file(&staging.join(f), &to, &st.loose_tmp()).with_context(|| format!("replacing the old file {}: close the game first", to.display()))?;
            }
        }
        #[cfg(test)]
        tests::step(root, 2)?;
        if pkg.exists() {
            patiently(|| std::fs::rename(&pkg, &old)).with_context(|| format!("moving {} aside", pkg.display()))?;
        }
        #[cfg(test)]
        tests::step(root, 3)?;
        patiently(|| std::fs::rename(&staging, &pkg)).with_context(|| format!("moving the mod's files to {}", pkg.display()))?;
        #[cfg(test)]
        tests::step(root, 4)?;
        // the change is kept from here
        keep(st, moved, &mut notes)?;
        for s in &placed.said {
            note(&mut notes, s.clone(), "");
        }
        for w in loader_warnings(root, files_of(&st.mods), any_adds_car(root, &st.mods)) {
            eprintln!("warning: {w}");
        }
        at = (st.position(&name).unwrap() + 1, st.mods.len());
        Ok(())
    })?;
    let line = json!({ "done": if on { "on" } else { "installed" }, "name": placed.name, "version": m["version"], "order": at.0, "of": at.1 });
    crate::said::done(line, &format!("{}{}{} ({} of {} in load order)", if on { "" } else { "installed " }, placed.name, if on { " is on" } else { "" }, at.0, at.1));
    add_notes(&mut notes, after);
    Ok(Installed { name: placed.name, notes, replaced: placed.over, same_author: placed.same_author })
}

/// A new mod's place in the list (`place`).
#[derive(Default)]
struct Placed {
    /// the name it got
    name: String,
    /// what to say of that
    said: Vec<String>,
    /// the one of them that says which mod it replaces, and whether the two have one author
    over: Option<String>,
    same_author: bool,
    /// it, and the version it replaces: a change of their archives alone is enough
    touched: Vec<Value>,
    /// the version it replaces, when that was on
    old: Option<Value>,
}

/// Puts the mod `m` in the list `st` where an install does, and gives it its name. `zip`, `on`: as in `As`.
fn place(st: &mut State, m: &mut Value, zip: bool, on: bool) -> Result<Placed> {
    let mut p = Placed { name: State::name(m).to_string(), ..Placed::default() };
    if let Some((kind, after)) = named_after(m).filter(|_| !on) {
        p.name = free_name(st, kind, after);
        if !p.name.eq_ignore_ascii_case(after) && st.position(&p.name).is_none() && st.off_one(&p.name).is_none() {
            p.said.push(format!("{after} is installed already and may be a different mod, so this one is installed as {}. If it is the same mod, uninstall {after}.", p.name));
        }
        m["name"] = json!(p.name);
    }
    let name = &p.name;
    if let Some(other) = st.every().iter().map(|m| State::name(&m.0)).find(|o| o != name && o.eq_ignore_ascii_case(name)) {
        bail!("{name}: {other} is installed, and Windows does not tell their folders apart: give this mod another name, or spell it {other} to replace that one");
    }
    // what it changes: its own archives, and those of the version it replaces
    p.touched.push(m.clone());
    let was_off = st.off_one(name);
    let author = |m: &Value| m["author"].as_str().unwrap_or("").trim().to_string();
    // an upgrade keeps its place in the load order; a new mod goes where its manifest asks, else last
    match st.position(name) {
        Some(i) => {
            let old = std::mem::replace(&mut st.mods[i], m.clone());
            let text = replaced(&old, m, zip);
            p.over = Some(text.clone());
            p.same_author = author(&old) == author(m);
            p.said.push(text);
            p.touched.push(old.clone());
            p.old = Some(old);
        }
        None => {
            let mut at = match &was_off {
                Some(w) => w.1,
                None => m["order"].as_u64().map_or(st.mods.len(), |o| (o as usize - 1).min(st.mods.len())),
            };
            if let Some((old, _)) = was_off.as_ref().filter(|_| !on) {
                let text = format!("{} It was off, and it is on now.", replaced(old, m, zip));
                p.over = Some(text.clone());
                p.same_author = author(old) == author(m);
                p.said.push(text);
            }
            // after the mods it loads after, before those it loads before (or that load after it)
            let after = |o: &Value| names(m, "load_after", State::name(o)) || names(o, "load_before", name);
            let before = |o: &Value| names(m, "load_before", State::name(o)) || names(o, "load_after", name);
            if let Some(k) = st.mods.iter().rposition(after) {
                at = at.max(k + 1);
            }
            if let Some(k) = st.mods.iter().position(before) {
                at = at.min(k);
            }
            st.mods.insert(at, m.clone());
        }
    }
    Ok(p)
}

/// An error when the mod `name`, which `place` put in the list and whose files are in `src`, can't be installed beside the
/// others. Gives the files of its old version that are in the folder the loader streams from (None: it has none).
fn can_be(st: &State, name: &str, src: &Path) -> Result<Option<BTreeSet<String>>> {
    if let Some(why) = broken(st).or_else(|| clash(st, name, src)) {
        return Err(why);
    }
    let m = &st.mods[st.position(name).unwrap()];
    let loose = st.loose(name);
    let ours = st.loose_ours().remove(name);
    ensure!(ours.is_none() || !st.loose_linked(name), "{} is a link to another folder now, so remove it yourself first", loose.display());
    ensure!(ours.is_some() || streams(m).next().is_none() || !taken(&loose), "{} is there and not from vicerpf. Move that folder away first", loose.display());
    if let Some(f) = ours.as_ref().and_then(|had| streams(m).find(|f| !has_file(had, f) && loose.join(f).exists())) {
        bail!("{} is there and not from vicerpf. Move that file away first", loose.join(f).display());
    }
    Ok(ours)
}

/// The manifest of the mod folder `src` with the files `install_folder` copies in. `made`: as in `As`.
fn as_installed(game: &Path, src: &Path, made: bool) -> Result<Value> {
    let mut m = manifest(src)?;
    if !made {
        m.as_object_mut().unwrap().remove(NAMED_AFTER);
    }
    off::plain_manifest(&mut m);
    let files: Vec<&str> = files_of(std::slice::from_ref(&m)).filter(|f| modpack::archive_parts(game, f).is_some() || streamed(f).is_some()).collect();
    m["files"] = json!(files);
    Ok(m)
}

/// Why `mod install` would refuse the mod folder `src` for what is in the mods folder `root` now, for `mod check --mods`:
/// `pack` came with it. `made`, `zip`: as in `As`. An error is a file that can't be read.
pub(crate) fn refusal(game: &Path, root: &Path, src: &Path, pack: Option<&own::Pack>, made: bool, zip: bool) -> Result<Option<String>> {
    let mut m = as_installed(game, src, made)?;
    let mut st = State::load(root)?;
    let r = place(&mut st, &mut m, zip, false).and_then(|p| {
        can_be(&st, &p.name, src)?;
        st.packs_for(&m, pack, p.old.as_ref(), false, &mut Vec::new())
    });
    match r {
        Err(e) if crate::held(&e) => Err(e),
        r => Ok(r.err().map(|e| format!("{} can't be installed in {}: {e:#}", State::name(&m), root.display()))),
    }
}

/// The error for a mod that no list has.
fn not_installed(name: &str) -> anyhow::Error {
    crate::said::coded("not_installed", format!("{name} is not installed"))
}

/// Says that the mod `name` is gone.
fn uninstalled(name: &str) {
    crate::said::done(json!({ "done": "uninstalled", "name": name }), &format!("uninstalled {name}"));
}

/// Removes an installed mod: the others are rebuilt first, and when that fails nothing has changed.
/// Returns what it warned of, but not what was so before.
pub fn uninstall(ctx: &Ctx, game: &Path, root: &Path, name: &str) -> Result<Vec<String>> {
    not_ps5(game)?;
    if off::remove(game, root, name)? {
        return Ok(Vec::new());
    }
    own_vicerpf(game, root)?;
    if own_rpf(game, root).is_err() {
        return take_off(game, root, name);
    }
    let mut called = String::new();
    let (mut notes, mut before) = (Vec::new(), Vec::new());
    let after = change(game, root, |st| {
        before = known(ctx, game, st);
        let i = st.position(name).ok_or_else(|| not_installed(name))?;
        let m = st.mods.remove(i);
        if let Some(why) = broken(st) {
            return Err(crate::said::stays(&format!("{} stays installed", State::name(&m)), &why));
        }
        st.packs = st.packs_of(&m).with_context(|| format!("{} stays installed", State::name(&m)))?;
        let moved = deploy(ctx, game, st, None, Some(std::slice::from_ref(&m)), &mut notes).with_context(|| format!("{} stays installed: the other mods' archives could not be built without it", State::name(&m)))?;
        // its package, no longer listed, goes with what the change kept aside
        keep(st, moved, &mut notes)?;
        called = State::name(&m).to_string();
        Ok(())
    })?;
    uninstalled(&called);
    add_notes(&mut notes, after);
    notes.retain(|n| !before.contains(n));
    Ok(notes)
}

/// `uninstall` when `rpf` leads to the game's own files (`own_rpf`): the mod goes off the list, and every file in `rpf`
/// stays. The list has the archives' paths, not what was in them, so it can't tell one vicerpf wrote from the game's.
fn take_off(game: &Path, root: &Path, name: &str) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    let _lock = lock(root)?;
    let mut st = State::load(root)?;
    let i = st.position(name).ok_or_else(|| not_installed(name))?;
    let m = st.mods.remove(i);
    let name = State::name(&m).to_string();
    if let Some(why) = broken(&st) {
        return Err(crate::said::stays(&format!("{name} stays installed"), &why));
    }
    let rpf = root.join("rpf");
    let still: BTreeSet<String> = st.mods.iter().flat_map(|m| archives_of(game, m, &st.small)).collect();
    let (there, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut st.deployed).into_iter().partition(|d| rpf.join(d).is_file());
    let its = archives_of(game, &m, &st.small);
    let its_pack = st.packs_of(&m)?;
    let its = there.iter().filter(|d| st.mods.is_empty() || its.contains(&d.to_ascii_lowercase())).chain(its_pack.iter().map(|p| &p.0));
    let left: Vec<String> = its.map(|d| rpf.join(d).display().to_string()).collect();
    // (the two of the small way stay listed: when the old rpf folder is back, they are in it, and one names the other)
    st.deployed = there.into_iter().chain(gone.into_iter().filter(|d| still.contains(&d.to_ascii_lowercase()) || (st.small.any() && holds_copy(d)))).collect();
    let State { left: stays, deployed, .. } = &mut st;
    stays.retain(|l| holds(deployed, &l.0));
    st.save()?;
    let package = st.package(&name);
    if package.is_dir() && patiently(|| std::fs::remove_dir_all(&package)).is_err() {
        note(&mut notes, format!("{} could not be removed: the next mod command does it", package.display()), "warning: ");
    }
    // its streamed files go too
    st.sync_loose()?;
    add_notes(&mut notes, std::mem::take(&mut st.told));
    uninstalled(&name);
    if !left.is_empty() {
        note(&mut notes, format!("left as they are: {}. {} is a link into the game folder, and vicerpf has no record that shows it wrote these files. Delete each one that is a copy vicerpf made; if one is the game's own file, have the game's files verified. For the other mods, make rpf a real folder and run `vicerpf mod redeploy`", left.join(", "), rpf.display()), "warning: ");
    }
    Ok(notes)
}

/// Moves `name` to `to` (1 = first, lowest priority) in the load order. Returns what it warned of, but not what was so before.
pub fn order(ctx: &Ctx, game: &Path, root: &Path, name: &str, to: usize) -> Result<Vec<String>> {
    let (mut notes, mut before) = (Vec::new(), Vec::new());
    let mut at = (String::new(), 0);
    let after = change(game, root, |st| {
        before = known(ctx, game, st);
        let i = st.position(name).ok_or_else(|| not_installed(name))?;
        ensure!(to >= 1 && to <= st.mods.len(), "position {to}: there are {} mods", st.mods.len());
        let m = st.mods.remove(i);
        st.mods.insert(to - 1, m.clone());
        if let Some(why) = broken(st) {
            return Err(crate::said::stays(&format!("{name} stays where it was"), &why));
        }
        let moved = deploy(ctx, game, st, None, Some(&[m]), &mut notes)?;
        at = (State::name(&st.mods[to - 1]).to_string(), st.mods.len());
        keep(st, moved, &mut notes)
    })?;
    crate::said::done_json(json!({ "done": "moved", "name": at.0, "order": to, "of": at.1 }), &format!("{} is {to} of {} in load order", at.0, at.1));
    add_notes(&mut notes, after);
    notes.retain(|n| !before.contains(n));
    Ok(notes)
}

/// The installed mods' manifests, in load order (what `list` prints, for the window).
pub fn manifests(root: &Path) -> Result<Vec<Value>> {
    Ok(State::load(root)?.mods)
}

/// The archives `leftover_note` names.
pub fn leftover_paths(root: &Path) -> Result<Vec<String>> {
    Ok(left_paths(&State::load(root)?))
}

/// What to tell the person when archives no installed mod uses are still there (`left_there`).
pub fn leftover_note(root: &Path) -> Result<Option<String>> {
    Ok(left_text(&State::load(root)?))
}

/// Why `put_right` changed nothing.
enum Kept {
    /// another command is changing the folder now
    Busy(anyhow::Error),
    /// the folder is no good, or a link in it may lead to the game's files; whether a change did not finish there
    Folder(anyhow::Error, bool),
}

/// Puts right what a command that did not finish left in the mods folder `root`, unless another one is changing it now.
fn put_right(root: &Path, game: Option<&Path>) -> Result<(State, Option<Kept>)> {
    let mut st = State::load(root)?;
    if !st.dir().is_dir() {
        return Ok((st, None));
    }
    let unfinished = |st: &State| !st.undo.is_empty() || !st.moved.is_empty() || st.packing.is_some() || st.swap.is_some();
    if let Err(e) = game.map_or(Ok(()), |g| own_vicerpf(g, root).and_then(|_| own_rpf(g, root))) {
        let left = unfinished(&st);
        return Ok((st, Some(Kept::Folder(e, left))));
    }
    let _lock = match lock(root) {
        Ok(l) => l,
        Err(e) => return Ok((st, Some(Kept::Busy(e)))),
    };
    st = State::load(root)?;
    if let Err(e) = st.undo_is_ours(game) {
        let left = unfinished(&st);
        return Ok((st, Some(Kept::Folder(e, left))));
    }
    st.tidy(game, true)?;
    Ok((st, None))
}

/// `put_right` for the window, when it first reads the folder: what to say of it. None while another command is changing the
/// folder: that is no news, and the window tries again.
pub fn put_right_first(root: &Path, game: &Path) -> Option<Vec<String>> {
    match put_right(root, Some(game)) {
        Ok((_, Some(Kept::Busy(_)))) => None,
        Ok((_, Some(Kept::Folder(e, true)))) => Some(vec![format!("{e:#}")]),
        Ok((_, Some(Kept::Folder(_, false)))) => Some(Vec::new()),
        Ok((st, None)) => Some(st.told),
        Err(e) => Some(vec![format!("{:#}", in_use(e))]),
    }
}

/// `mod list`; `exts` are the loaded plugins' extensions (`plugin_exts`). It puts right what a command
/// that did not finish left, unless another command is changing the folder now (then it only reads).
pub fn list(json_out: bool, root: &Path, game: Option<&Path>, exts: &[String]) -> Result<()> {
    let (st, kept) = put_right(root, game)?;
    // (a folder that is no good is no change that did not finish; a lock another command holds is one going on)
    if let Some((e, change)) = kept.map(|k| match k { Kept::Busy(e) => (e, true), Kept::Folder(e, left) => (e, left) }) {
        eprintln!("note: {e:#}{}", if change { "; the list is as it was before that change" } else { "" });
    }
    if let Some(g) = game {
        let now = game_build(g)?;
        if !st.deployed.is_empty() && st.built_for != now {
            eprintln!("warning: the mods were built from game version {}, the game is now {now}: run `vicerpf mod redeploy` (the game would otherwise get old archives)", st.built_for);
        }
    }
    if let Some(l) = &st.live {
        eprintln!("warning: `mod live` of {l} has written its edits into the archives in {} (it is running, or it ended without Ctrl+C): `vicerpf mod redeploy` gives them back the installed mods alone", st.root.join("rpf").display());
    }
    for w in st.packs_gone() {
        eprintln!("warning: {w}");
    }
    let every = st.every();
    let mut place = 0;
    for (m, on) in &every {
        let n = m["files"].as_array().map_or(0, Vec::len);
        if !on {
            if json_out {
                crate::said::line(json!({ "off": true, "name": m["name"], "version": m["version"], "build": m["build"], "files": n }));
            } else {
                crate::said::line(format_args!("off  {}  {}  (game {}, {n} files)", State::name(m), m["version"].as_str().unwrap_or("-"), m["build"].as_str().unwrap_or("?")));
            }
            continue;
        }
        place += 1;
        if json_out {
            crate::said::line(json!({ "order": place, "name": m["name"], "version": m["version"], "build": m["build"], "files": n }));
        } else {
            crate::said::line(format_args!("{place:>3}  {}  {}  (game {}, {n} files)", State::name(m), m["version"].as_str().unwrap_or("-"), m["build"].as_str().unwrap_or("?")));
        }
    }
    if json_out {
        crate::said::line(loader_line(root));
    }
    if every.is_empty() && !json_out {
        crate::said::line(format_args!("no mods installed in {}", root.display()));
    }
    if let Some(text) = left_text(&st) {
        if json_out {
            crate::said::line(json!({ "leftovers": left_there(&st), "note": text }));
        } else {
            eprintln!("warning: {text}");
        }
    }
    // which files name a game entry whole, as the last deploy found them in the game
    report_conflicts(json_out, &st, &|f| Ok(holds(&st.entries, f)), exts, &mut Vec::new())?;
    if let Some(g) = game {
        report_or_loader(json_out, &st, g, exts, &mut Vec::new());
    }
    Ok(())
}

/// Entries an installed mod changes that a mod of ragetools' or_loader.dll (in `<game>\\mods`) changes too: (entry,
/// installed mod, or_loader's mod). Both loaders take the game's file opens; or_loader serves its files through
/// the game's own file functions, so its version is the one the game reads, and neither says so in the game.
fn or_loader_clashes(st: &State, game: &Path, exts: &[String]) -> Vec<(String, String, String)> {
    let theirs = crate::foreign::or_loader_mods(game).0;
    let mut out = Vec::new();
    for m in &st.mods {
        for f in m["files"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let entry = target(f, exts).to_ascii_lowercase();
            for (other, _) in theirs.iter().filter(|o| o.1.contains(&entry)) {
                out.push((entry.clone(), State::name(m).to_string(), other.clone()));
            }
        }
    }
    out.dedup();
    out
}

fn report_or_loader(json_out: bool, st: &State, game: &Path, exts: &[String], notes: &mut Vec<String>) {
    for (line, text) in unread_words(game) {
        if json_out {
            crate::said::line(line);
            notes.push(text);
        } else {
            note(notes, text, "warning: ");
        }
    }
    report(json_out, clash_words(st, game, exts), notes);
}

/// The mods of or_loader.dll whose files vicerpf can't tell, so a clash with one of them is not shown.
fn unread_words(game: &Path) -> Vec<(Value, String)> {
    let words = |(folder, why): (String, String)| {
        let text = format!("{folder}, a mod of or_loader.dll in {}\\mods, can't be read, so its clashes are not shown: {why}", game.display());
        (json!({ "or_loader_unread": folder, "error": why }), text)
    };
    crate::foreign::or_loader_mods(game).1.into_iter().map(words).collect()
}

fn clash_words(st: &State, game: &Path, exts: &[String]) -> Vec<(Option<Value>, String)> {
    let words = |(entry, ours, other): (String, String, String)| {
        let text = format!("clash: {entry} is changed by {ours} and by {other} (or_loader.dll, {}\\mods); the game reads {other}'s", game.display());
        (Some(json!({ "clash": entry, "mod": ours, "or_loader_mod": other, "wins": other })), text)
    };
    or_loader_clashes(st, game, exts).into_iter().map(words).collect()
}

/// `mod redeploy`: rebuilds the installed mods from the game as it is now (after a game update).
pub fn redeploy(ctx: &Ctx, game: &Path, root: &Path) -> Result<()> {
    let mut n = 0;
    change(game, root, |st| {
        let mut stale = Vec::new();
        let now = game_build(game)?;
        for m in &st.mods {
            if m["build"].as_str() != Some(now.as_str()) {
                stale.push(format!("{} (made for {})", State::name(m), m["build"].as_str().unwrap_or("?")));
            }
        }
        if !stale.is_empty() {
            eprintln!("warning: made for another game version, check them: {}", stale.join(", "));
        }
        let mut notes = Vec::new();
        let moved = deploy(ctx, game, st, None, None, &mut notes)?;
        keep(st, moved, &mut notes)?;
        for w in loader_warnings(root, files_of(&st.mods), any_adds_car(root, &st.mods)) {
            eprintln!("warning: {w}");
        }
        n = st.mods.len();
        Ok(())
    })?;
    crate::said::done_json(json!({ "done": "rebuilt", "mods": n }), &format!("rebuilt the archives of {n} mods"));
    Ok(())
}

/// The mod name that the file name of `zip` gives: the same one each time, so a newer zip of that name replaces the mod.
/// A browser calls the second download of `mod.zip` `mod (1).zip`, or `mod(1).zip` (Firefox): that is `mod` too. One or two digits
/// only: `mod (2025).zip` and `mod (2026).zip` are two mods.
pub(crate) fn zip_name(zip: &Path) -> String {
    let stem = zip.file_stem().unwrap_or_default().to_string_lossy();
    let copy = stem.strip_suffix(')').and_then(|s| s.rsplit_once('(')).filter(|(_, n)| (1..=2).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()));
    let stem = copy.map(|(s, _)| s.trim_end()).filter(|s| !s.is_empty()).unwrap_or(&stem);
    let kept: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || "-_. ".contains(c) { c } else { '-' }).collect();
    let kept = kept.trim_start_matches(['.', ' ']).trim_end_matches(['.', ' ']);
    // two names in letters a mod name cannot have would both be "---": the hash keeps them apart
    if stem.is_ascii() && check_name(kept).is_ok() { kept.to_string() } else { format!("mod-{:08x}", vicerpf_core::hash::joaat(stem)) }
}

/// The mod folder in `tmp`, where `zip` was unpacked, the name its package gets when it gives none, and what that is from
/// ("zip" or "folder").
pub(crate) fn package_in(tmp: &Path, zip: &Path) -> Result<(PathBuf, String, &'static str)> {
    let dir = mod_in(tmp)?;
    // a package at the zip's top is in the temporary folder, whose name is a new one each time
    let top = if dir.ends_with("data") { dir.parent().unwrap() } else { &dir };
    let (name, from) = if top == tmp { (zip_name(zip), "zip") } else { (top.file_name().unwrap_or_default().to_string_lossy().into_owned(), "folder") };
    Ok((dir, name, from))
}

/// `mod install` of whatever `src` is: a mod folder, the folder around one, or a zip. A zip under another name
/// (a download with no `.zip`) is taken as one, and any other file is refused with what it is.
pub fn install_from(ctx: &Ctx, game: &Path, root: &Path, src: &Path, force: bool) -> Result<Installed> {
    if src.is_dir() {
        return install(ctx, game, root, &find_mod(src, "folder")?, force);
    }
    there(src)?;
    install_zip(ctx, game, root, src, force)
}

/// An error that says what to do when there is nothing at `src`, a mod given to `mod install` or `mod check`.
pub(crate) fn there(src: &Path) -> Result<()> {
    if let Err(e) = src.metadata() {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(e).with_context(|| format!("opening {}", src.display()));
        }
        // Windows shows no extension unless it is told to
        let zip = PathBuf::from(format!("{}.zip", src.display()));
        let at = src.display();
        let text = if zip.is_file() { format!("there is nothing at {at}, but there is a {}: add .zip to the name", zip.display()) } else { format!("there is nothing at {at}: check the folder and the file name") };
        return Err(coded("not_found", text));
    }
    Ok(())
}

/// `mod install` of a zip: unpacked into a temporary folder, the mod folder found in it (`mod_in`),
/// installed as a folder is, and the temporary folder removed whatever happened.
pub fn install_zip(ctx: &Ctx, game: &Path, root: &Path, zip: &Path, force: bool) -> Result<Installed> {
    let tmp = vicerpf_core::temp::folder("zip")?;
    unzip(zip, &tmp).and_then(|_| {
        let (dir, name, from) = package_in(&tmp, zip)?;
        install_as(ctx, game, root, &dir, Some((&name, from)), force)
    })
}

/// `mod zip`: the mod folder `dir` as one zip, its manifest (checked) at the top and the files it lists, stored
/// deflated. Gives the zip's path.
pub fn zip(dir: &Path, out: Option<&Path>) -> Result<PathBuf> {
    let m = manifest(dir)?;
    let name = State::name(&m);
    let pack = own::find(dir, own::beside(dir, None))?;
    if let Some(why) = own::wrong(&m, pack.as_ref(), &[]) {
        bail!("{name}: {why}");
    }
    let out = match out {
        Some(o) => o.to_path_buf(),
        None => {
            let file = format!("{name}-{}.zip", m["version"].as_str().unwrap_or("1.0"));
            ensure!(plain(&file) && !file.contains('/'), "version: {file:?} cannot be the zip's file name");
            dir.with_file_name(file)
        }
    };
    let tmp = partial(&out);
    let r = (|| -> Result<()> {
        let mut z = zip::ZipWriter::new(new_file(&tmp).with_context(|| format!("creating {}", tmp.display()))?);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
        for f in std::iter::once(MANIFEST).chain(m["files"].as_array().unwrap().iter().filter_map(Value::as_str)) {
            z.start_file(f, opts)?;
            std::io::copy(&mut std::fs::File::open(dir.join(f)).with_context(|| format!("reading {f}"))?, &mut z)?;
        }
        if let Some(p) = &pack {
            z.start_file(format!("own/{}", p.at), opts)?;
            std::io::copy(&mut std::fs::File::open(&p.file).with_context(|| format!("reading {}", p.file.display()))?, &mut z)?;
        }
        z.finish()?;
        Ok(())
    })();
    if let Err(e) = r {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = patiently(|| std::fs::rename(&tmp, &out)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("writing {}", out.display()));
    }
    let n = m["files"].as_array().unwrap().len();
    let text = format!("{name}: {n} files{} -> {}", if pack.is_some() { " and its pack" } else { "" }, out.display());
    crate::said::done(json!({ "done": "zipped", "name": name, "version": m["version"], "written": out.display().to_string(), "files": n }), &text);
    Ok(out)
}

/// Unpack `zip` into `to`. An entry whose path leaves `to` (`..`, a root, a drive), that is a link, or that has a
/// name Windows cannot hold is refused before anything is written.
pub(crate) fn unzip(zip: &Path, to: &Path) -> Result<()> {
    unpack(zip, to).map_err(|e| if crate::held(&e) { e.context(HeldZip(zip.to_path_buf())) } else { e })
}

/// On an error: the zip itself is what another program has open, not a file of the game.
#[derive(Debug)]
pub(crate) struct HeldZip(pub PathBuf);

impl std::fmt::Display for HeldZip {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "the zip is in use")
    }
}

fn unpack(zip: &Path, to: &Path) -> Result<()> {
    let file = std::fs::File::open(zip).with_context(|| format!("opening {}", zip.display()))?;
    let mut a = match zip::ZipArchive::new(file) {
        Ok(a) => a,
        Err(zip::result::ZipError::Io(e)) if e.raw_os_error().is_some() => return Err(e).with_context(|| format!("reading {}", zip.display())),
        Err(_) => return Err(coded("no_mod", not_a_zip(zip)?)),
    };
    // all of it is looked at before any of it is written
    let mut rels = Vec::new();
    for i in 0..a.len() {
        let f = a.by_index_raw(i).map_err(zip_error)?;
        let raw = String::from_utf8_lossy(f.name_raw()).into_owned();
        let name = f.name().map_err(zip_error)?.replace('\\', "/");
        let rel = name.split('/').filter(|s| !s.is_empty() && *s != ".").collect::<Vec<_>>().join("/");
        ensure!(!strays(&raw) && !strays(&name), "{raw} in this zip would be written outside the mod's own folder, so nothing was installed: do not use this zip, and tell the site you got it from");
        ensure!(rel.is_empty() && f.is_dir() || plain(&rel) && f.enclosed_name().is_some(), "{raw:?} in this zip has a name that Windows cannot hold, so nothing was installed: ask the mod's author for a zip with other names");
        ensure!(!f.is_symlink(), "{raw} in this zip is a link, which can point outside the mod's own folder, so nothing was installed: ask the mod's author for a zip with no links");
        ensure!(!f.encrypted(), "this zip has a password: unpack it with the password from the mod's page, zip the folder again without one, and install that");
        ensure!(matches!(f.compression(), zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated), "this zip is packed in a way vicerpf cannot read ({}): unpack it with 7-Zip, then install the folder from the command line, or zip it again with 7-Zip and install that", f.compression());
        rels.push(rel);
    }
    std::fs::create_dir_all(to)?;
    for (i, rel) in rels.iter().enumerate() {
        let mut f = a.by_index(i).map_err(zip_error)?;
        let out = to.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        std::fs::create_dir_all(out.parent().unwrap())?;
        let mut to = std::fs::File::create(&out).with_context(|| format!("writing {}", out.display()))?;
        match std::io::copy(&mut f, &mut to) {
            // the zip's own mistake, not the disk's
            Err(e) if e.raw_os_error().is_none() => bail!("{DAMAGED} ({rel} does not unpack)"),
            r => r.with_context(|| format!("unpacking {rel}"))?,
        };
    }
    Ok(())
}

/// Whether the path `name` in a zip or a manifest goes outside the folder it is in: a root, a drive, or more `..`
/// than folders before it.
fn leaves(name: &str) -> bool {
    let b = name.as_bytes();
    let mut depth = 0i64;
    name.starts_with(['/', '\\'])
        || (b.len() > 1 && b[0].is_ascii_alphabetic() && b[1] == b':')
        || name.split(['/', '\\']).any(|p| {
            depth += match p {
                "" | "." => 0,
                ".." => -1,
                _ => 1,
            };
            depth < 0
        })
}

/// Whether an entry `name` of a zip, one with no place in the folder, has more wrong with it than a name Windows
/// cannot hold: it leaves the folder, or a part of it is a drive or a `..`, also one that Windows makes out of `.. `.
pub(crate) fn strays(name: &str) -> bool {
    let up = |p: &str| p.starts_with("..") && p.trim_end_matches(['.', ' ']).is_empty();
    leaves(name) || name.split(['/', '\\']).any(|p| leaves(p) || p.split(':').any(up))
}

/// A zip that cannot be read: the disk's error as it is (a file another program holds is exit code 3), and
/// anything else is the zip's own mistake.
fn zip_error(e: zip::result::ZipError) -> anyhow::Error {
    match e {
        zip::result::ZipError::Io(e) if e.raw_os_error().is_some() => anyhow::Error::new(e).context("reading the zip"),
        _ => anyhow!(DAMAGED),
    }
}

const DAMAGED: &str = "this zip is damaged, or its download stopped early: download it again";

/// What the file `p` is, which does not open as a zip, and what to do about it.
fn not_a_zip(p: &Path) -> Result<String> {
    use std::io::Read;
    let mut b = Vec::new();
    std::fs::File::open(p).and_then(|f| f.take(256).read_to_end(&mut b)).with_context(|| format!("reading {}", p.display()))?;
    let text = String::from_utf8_lossy(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b)).trim_start().to_ascii_lowercase();
    Ok(match () {
        _ if b.is_empty() => "this file is empty, so its download did not finish: download it again".into(),
        _ if b.starts_with(b"PK") => DAMAGED.into(),
        _ if b.starts_with(b"Rar!") || b.starts_with(b"7z\xBC\xAF") => format!("this is a {} file, not a zip: unpack it with 7-Zip, make a zip of what was in it, and install that", if b[0] == b'R' { ".rar" } else { ".7z" }),
        _ if b.starts_with(b"MZ") => "this is a program or a plugin (.exe, .dll or .asi), not a mod for vicerpf: an .asi plugin needs ViceHook, so follow the steps on the mod's page".into(),
        _ if b.starts_with(b"9FPR") => "this is one of the game's archives (.rpf), not a mod for vicerpf: install the zip the mod came in, or follow the steps on the mod's page".into(),
        _ if text.starts_with("<!doctype html") || text.starts_with("<html") => "this is a web page, not a zip: open the mod's page in your browser and use its download button".into(),
        _ if text.starts_with('{') => "this is one file out of a mod, not the mod: install the zip or the folder it came in".into(),
        _ => "this is not a zip file: install the zip you downloaded, or the folder you unpacked it to".into(),
    })
}

/// The mod folder in an unpacked zip.
pub(crate) fn mod_in(dir: &Path) -> Result<PathBuf> {
    find_mod(dir, "zip")
}

/// The mod folder in `dir` (a `what`: "zip" or "folder"): `dir` itself, its `data\` (a ViceHook package,
/// vicemod.json), its one top folder or that one's `data\`; else the only folder deeper down that is a mod. A
/// folder with a `vicerpf-mod.json` goes before another tool's package, but for one at the top or in the one top
/// folder. With none, or more than one, the error says what is there and what to do.
fn find_mod(dir: &Path, what: &str) -> Result<PathBuf> {
    search(dir, what)?.map_err(|found| coded("no_mod", why_no_mod(&found, what)))
}

/// Why there is no mod in what `search` went through (a `what`: "zip" or "folder"), and what to do.
fn why_no_mod(found: &Found, what: &str) -> String {
    if found.cut {
        return too_big(what);
    }
    let ending = |x: &[&str]| found.files.iter().filter(|f| x.iter().any(|x| f.to_ascii_lowercase().ends_with(x))).cloned().collect::<Vec<_>>();
    let named = |n: &str| found.files.iter().any(|f| f.eq_ignore_ascii_case(n));
    let (zips, packed, rpfs) = (ending(&[".zip"]), ending(&[".rar", ".7z"]), ending(&[".rpf"]));
    let own = if what == "folder" { "; if it is your own mod, `vicerpf mod init` writes that file" } else { "" };
    if named("assembly.xml") {
        return "this is an OpenIV package, made for an older game: it does not work in GTA VI".into();
    }
    if named("vicemod.json") || !ending(&[".asi", ".lua"]).is_empty() {
        return "this is a mod for ViceHook, not for vicerpf: follow the steps on the mod's page to put it in your launcher's mods folder".into();
    }
    if !zips.is_empty() {
        let (it, one) = if zips.len() == 1 { ("it", "that") } else { ("them", "the one you want") };
        return format!("this {what} is not the mod, it has {} in it: take {it} out and install {one}", some(&zips));
    }
    if !packed.is_empty() {
        return format!("this {what} is not the mod, it has {} in it: unpack that with 7-Zip, make a zip of what was in it, and install that", some(&packed));
    }
    if !rpfs.is_empty() {
        return format!("this {what} has whole game archives in it ({}), which vicerpf does not install: follow the steps on the mod's page{own}", some(&rpfs));
    }
    if found.files.is_empty() {
        return format!("this {what} is empty: download the mod again");
    }
    format!("there is no mod for vicerpf in this {what} (no {MANIFEST}): check on the mod's page that this is the right file, and which tool it is for{own}")
}

/// `mod check` of the folder `dir`: the mod `find_mod` finds there, else `dir` itself, which an author checks
/// before it has a manifest.
pub(crate) fn mod_or_self(dir: &Path) -> Result<PathBuf> {
    Ok(search(dir, "folder")?.unwrap_or_else(|_| dir.to_path_buf()))
}

fn some(v: &[String]) -> String {
    v.iter().take(3).cloned().collect::<Vec<_>>().join(", ") + if v.len() > 3 { ", ..." } else { "" }
}

fn too_big(what: &str) -> String {
    let then = if what == "zip" { "unpack it, make a zip of the mod's own folder, and install that" } else { "give the mod's own folder instead" };
    format!("this {what} holds too many files or folders to look through all of it for the mod: {then}")
}

/// The one mod in `dir`, or what is there when there is none. More than one is an error, and so is one with a part
/// of `dir` not looked at, which can hold another. A package vicerpf installs that is `dir` or its one top folder is
/// the mod, whatever is in it. Others count only when there is no `vicerpf-mod.json`, and one vicerpf cannot install
/// only when there is nothing else: its own error says why.
fn search(dir: &Path, what: &str) -> Result<std::result::Result<PathBuf, Found>> {
    let tops: Vec<PathBuf> = std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?.filter_map(|e| e.ok()).filter(|e| !system_made(&e.file_name().to_string_lossy())).map(|e| e.path()).collect();
    let mut places = vec![dir.to_path_buf(), dir.join("data")];
    if let [one] = tops.as_slice() {
        places.extend([one.clone(), one.join("data")]);
    }
    let package = |p: &Path| crate::foreign::kind(p).is_some_and(|k| !refused(k));
    // every other one is a `data\`
    if let Some((_, p)) = places.iter().enumerate().find(|(i, p)| p.join(MANIFEST).is_file() || (i % 2 == 0 && package(p))) {
        return Ok(Ok(p.clone()));
    }
    let mut found = Found::default();
    look(dir, 32, false, &mut found);
    // a package is one mod, whatever is in it, but for a vicerpf-mod.json: looked for on its own, so that a package
    // with many files still installs
    let mut under = Found::default();
    found.packages.iter().for_each(|p| look(p, 32, true, &mut under));
    found.mods.append(&mut under.mods);
    if found.mods.is_empty() {
        if let Some(p) = places.iter().find(|p| found.packages.contains(p)) {
            return Ok(Ok(p.clone()));
        }
        found.mods = std::mem::take(&mut found.packages);
        if found.mods.is_empty() {
            // `look` does not follow links, and one of the places can be one
            if let Some(p) = found.refused.take().or_else(|| places.into_iter().find(|p| crate::foreign::kind(p).is_some())) {
                return Ok(Ok(p));
            }
        }
    } else {
        found.cut |= under.cut;
    }
    if found.mods.len() > 1 {
        let names: Vec<String> = found.mods.iter().map(|m| m.strip_prefix(dir).unwrap_or(m).to_string_lossy().replace('\\', "/")).collect();
        bail!("there are {} mods in this {what} ({}): make a zip of each one's folder and install them one at a time", names.len(), some(&names));
    }
    ensure!(found.mods.is_empty() || !found.cut, too_big(what));
    Ok(found.mods.pop().ok_or(found))
}

/// Files and folders a system adds on its own, to a folder or to a zip it makes (`__MACOSX`).
fn system_made(name: &str) -> bool {
    name.eq_ignore_ascii_case("__MACOSX") || SYSTEM_FILES.iter().any(|s| name.eq_ignore_ascii_case(s))
}

/// What `look` finds: the mod folders, other tools' packages, and the names of the files outside them.
#[derive(Default)]
struct Found {
    /// with a vicerpf-mod.json
    mods: Vec<PathBuf>,
    /// of other tools, that vicerpf installs
    packages: Vec<PathBuf>,
    /// the first of a tool whose packages it cannot install
    refused: Option<PathBuf>,
    files: Vec<String>,
    seen: usize,
    /// a part was not looked at
    cut: bool,
}

/// The most entries `look` goes through (few in the tests, which make that many).
const LOOK: usize = if cfg!(test) { 200 } else { 20_000 };

/// Whether vicerpf has no installer for a package of this `foreign::kind`.
fn refused(kind: &str) -> bool {
    matches!(kind, "Keystone mod.json" | "HorizonMods pack")
}

/// Looks `depth` folders down, not through links, and at `LOOK` entries at most: the folder may be all of Downloads.
/// `package`: in another tool's package, where only a vicerpf-mod.json counts.
fn look(dir: &Path, depth: usize, package: bool, found: &mut Found) {
    if dir.join(MANIFEST).is_file() {
        found.mods.push(dir.to_path_buf());
        return;
    }
    match crate::foreign::kind(dir).filter(|_| !package) {
        Some(k) if refused(k) => {
            found.refused.get_or_insert_with(|| dir.to_path_buf());
        }
        Some(_) => return found.packages.push(dir.to_path_buf()),
        None => {}
    }
    let mut all: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().collect();
    all.sort_by_key(|e| e.file_name());
    for e in all {
        let name = e.file_name().to_string_lossy().into_owned();
        found.seen += 1;
        if found.seen > LOOK {
            found.cut = true;
            return;
        }
        match e.file_type() {
            _ if system_made(&name) => {}
            Ok(t) if t.is_dir() && depth > 0 => look(&e.path(), depth - 1, package, found),
            Ok(t) if t.is_dir() => found.cut = true,
            Ok(t) if t.is_file() => found.files.push(name),
            _ => {}
        }
    }
}

/// An installed mod that adds peds (`ped copy`, `gta5 addon-ped`).
pub(crate) struct WithPeds {
    pub name: String,
    pub peds: Vec<String>,
    /// The hash of its pack, which is beside the mod.
    pub pack: Option<String>,
}

/// The installed mods of the mods folder `root` that add peds.
pub(crate) fn with_peds(root: &Path) -> Result<Vec<WithPeds>> {
    let peds = |m: &Value| -> Option<Vec<String>> { Some(m["peds"].as_array()?.iter().filter_map(|p| p["name"].as_str().map(String::from)).collect()) };
    Ok(State::load(root)?.mods.iter().filter_map(|m| Some(WithPeds { name: State::name(m).to_string(), peds: peds(m)?, pack: m["pack"].as_str().map(String::from) })).collect())
}

/// For `mod live` into the mods folder `root`: the installed mods' files in load order, which it packs
/// before its own, and the folder's lock, held until its archives are packed and tracked.
pub fn installed(game: &Path, root: &Path) -> Result<(Lock, Vec<(String, PathBuf)>)> {
    not_ps5(game)?;
    own_vicerpf(game, root)?;
    own_rpf(game, root)?;
    let lock = lock(root)?;
    let mut st = State::load(root)?;
    st.tidy(Some(game), true).map_err(in_use)?;
    Ok((lock, mod_files(&st, None)))
}

/// A file of the person's own in `rpf` that `mod live` moves aside: its path, the name it is kept under, and whether it is
/// surely theirs (`not_ours`).
pub type Own = (String, String, bool);

/// Lists what `mod live` of `src` is about to put in place, and which of the files there now, or at `out_too` (archives it
/// takes out), are the person's own. Returns those: each with the name it is to be kept under (`State::moved`) and whether
/// it is surely theirs, and whether `CHANGES` is to go out before `SCRIPT` is replaced: it names the copy in the old one, and
/// no new one is built. `small`: `State::small` with the new archives.
fn packing(_held: &Lock, root: &Path, game: &Path, src: &Path, built: &[modpack::Built], out_too: &[String], small: &Small) -> Result<(Vec<Own>, bool)> {
    let mut st = State::load(root)?;
    let mut files: Vec<_> = built.iter().map(|b| stamp(&b.tmp).map(|(size, time)| (b.rel.clone(), size, time, not_ours(&st, &b.rel))).with_context(|| format!("reading {}", b.tmp.display()))).collect::<Result<_>>()?;
    let theirs = files.iter().map(|f| (&f.0, f.3)).chain(out_too.iter().map(|a| (a, not_ours(&st, a))));
    let own: Vec<Own> = theirs.filter_map(|(rel, own)| Some((rel.clone(), kept_name(&root.join("rpf"), rel), own?))).collect();
    own_names(game, root, &own)?;
    st.moved = own.iter().map(|(rel, kept, _)| (rel.clone(), kept.clone())).collect();
    let is_built = |x: &str| built.iter().any(|b| b.rel.eq_ignore_ascii_case(x));
    let theirs = own.iter().any(|o| o.0.eq_ignore_ascii_case(modpack::CHANGES)) || not_ours(&st, modpack::CHANGES).is_some();
    let was_small = if !st.small.any() && holds(&leftovers(&st), modpack::CHANGES) && !theirs { Small::unknown() } else { st.small.clone() };
    let first = was_small.any() && !theirs && is_built(modpack::SCRIPT) && !is_built(modpack::CHANGES) && root.join("rpf").join(modpack::CHANGES).is_file();
    if first {
        files.push((modpack::CHANGES.to_string(), 0, 0, None));
    }
    st.packing = Some(Packing { src: src.display().to_string(), build: game_build(game)?, files, small: small.clone(), was_small });
    st.save()?;
    Ok((own, first))
}

/// An error when one of `own` would be moved from or to a place that is the game's (`undo_is_ours` asks the same later).
fn own_names(game: &Path, root: &Path, own: &[Own]) -> Result<()> {
    let rpf = root.join("rpf");
    own.iter().flat_map(|(rel, kept, _)| [rel, kept]).try_for_each(|n| modpack::not_the_games(&rpf.join(n), game, n, Some(root)))
}

/// Gives the person's own archives in `rpf` that `packing` returned the names they are kept under.
fn move_own(rpf: &Path, own: &[Own]) -> Result<()> {
    for (rel, kept, _) in own {
        let p = rpf.join(rel);
        patiently(|| std::fs::rename(&p, rpf.join(kept))).with_context(|| format!("moving your own {} aside: close the program that has it open", p.display()))?;
        step(&format!("moved {rel}"));
    }
    Ok(())
}

/// Where `pack_live` is, for the tests: they stop it there.
fn step(_at: &str) {
    #[cfg(test)]
    tests::at(_at);
}

/// After `mod live` stopped and the installed mods' archives are back: the person's own files it moved aside (`pack_live`)
/// get their names back. One whose name an installed mod's archive has now stays where it is.
pub fn give_back(game: &Path, root: &Path, own: &[Own]) -> Result<()> {
    if own.is_empty() {
        return Ok(());
    }
    let rpf = root.join("rpf");
    let left = |own: &mut dyn Iterator<Item = &Own>| still_kept(&rpf, own.map(|(rel, kept, sure)| (rel.as_str(), kept.as_str(), *sure)));
    let held = own_vicerpf(game, root).and_then(|_| own_rpf(game, root)).and_then(|_| lock(root));
    let _held = held.with_context(|| format!("your own files could not get their names back.{} The cause", left(&mut own.iter())))?;
    let mut bad = Vec::new();
    for o in own {
        let (rel, kept, sure) = o;
        let (p, k) = (rpf.join(rel), rpf.join(kept));
        match still_there(&k) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                bad.push(e);
                continue;
            }
        }
        if p.symlink_metadata().is_ok() {
            note(&mut Vec::new(), format!("{} Another file has its name now. To use yours again, uninstall the mods that go into it, then give it its old name back.", kept_words(&rpf, rel, kept, *sure)), "warning: ");
            continue;
        }
        let r = own_names(game, root, std::slice::from_ref(o)).with_context(|| link_in(&rpf, rel).map_or(format!("{} can't get its name back", k.display()), |l| format!("{} is a link: remove it", l.display())));
        match r.and_then(|_| patiently(|| std::fs::rename(&k, &p)).with_context(|| format!("giving {} its name {} back: close the program that has it open, then rename it", k.display(), p.display()))) {
            Ok(()) => crate::said::done(json!({ "own_file": rel }), &format!("your own {rel} is back in place")),
            Err(e) => bad.push(e),
        }
    }
    if bad.is_empty() {
        return Ok(());
    }
    // (one another file has the name of was said above)
    let left = left(&mut own.iter().filter(|o| rpf.join(&o.0).symlink_metadata().is_err()));
    Err(all_of(bad, |others| format!("not all of your own files could get their names back.{left}{others} The cause")))
}

/// For `mod live` of `src`: `files` packed into the archives under `out`, `root`'s rpf, and listed (`track`). What it is
/// about to put in place is saved first, so that one stopped in between is not taken for the person's own. A file of the
/// person's own where one goes is moved to a name of its own, as `deploy` does, and so is one at `out_too`, the archives the
/// caller takes out after this. Returns the archives it wrote and those files, for `give_back`.
/// What `small` has goes in the small way (`State::small`). A `NoLine` error says what of it can't: nothing is changed then.
#[allow(clippy::too_many_arguments)]
pub fn pack_live_as(held: &Lock, ctx: &Ctx, game: &Path, root: &Path, src: &Path, files: Vec<(String, PathBuf)>, out: &Path, out_too: &[String], small: &Small) -> Result<(Vec<String>, Vec<Own>)> {
    // (no mods folder given: in the game folder, `mod live` replaces files in a folder called `mods` only)
    let built = modpack::build_as(ctx, game, files, out, true, modpack::Dest::Live(root), small).map_err(in_use)?;
    let tmps: Vec<PathBuf> = built.iter().map(|b| b.tmp.clone()).collect();
    let (mut own, mut first) = (Vec::new(), false);
    let r = packing(held, root, game, src, &built, out_too, small).and_then(|(o, f)| {
        (own, first) = (o, f);
        step("saved");
        move_own(out, &own)?;
        let mut gone: Vec<String> = own.iter().map(|o| o.0.clone()).filter(|rel| !built.iter().any(|b| b.rel == *rel)).collect();
        if first {
            let p = out.join(modpack::CHANGES);
            modpack::not_the_games(&p, game, modpack::CHANGES, Some(root))?;
            patiently(|| std::fs::rename(&p, modpack::aside(&p))).with_context(|| format!("replacing {}", p.display()))?;
            step(&format!("moved {}", modpack::CHANGES));
            gone.push(modpack::CHANGES.to_string());
        }
        if !gone.is_empty() {
            modpack::signed_list(out, &gone, &[])?;
        }
        let written = modpack::commit(ctx, built)?;
        step("written");
        Ok(written)
    });
    let written = match r {
        Ok(w) => w,
        Err(e) => {
            for t in tmps {
                let _ = std::fs::remove_file(t);
            }
            // what is in place all the same is listed, the rest dropped, and the person's own files get their names back.
            let Err(t) = State::load(root).and_then(|mut s| s.tidy(Some(game), false)) else { return Err(in_use(e)) };
            // (`tidy` names them itself, if it came that far)
            let kept = if t.is::<Unfinished>() { String::new() } else { still_kept(out, own.iter().map(|(rel, kept, sure)| (rel.as_str(), kept.as_str(), *sure))) };
            return Err(in_use(both_failed(e, t, "`mod live` could not put its archives in place, and undoing that failed too", &kept)));
        }
    };
    for w in written.iter().map(String::as_str).chain(first.then_some(modpack::CHANGES)) {
        modpack::drop_aside(&out.join(w));
    }
    for (rel, kept, sure) in &own {
        let what = kept_words(out, rel, kept, *sure);
        if !written.contains(rel) {
            note(&mut Vec::new(), format!("{what} Only the installed copy of this mod goes into that archive, so none is there until `mod live` stops. Then the installed copy's is built again. To use yours, uninstall the mods that go into it, then give it its old name back."), "warning: ");
            continue;
        }
        note(&mut Vec::new(), format!("{what} The game now reads the one built for `mod live`. Yours gets its name back when `mod live` stops, if no installed mod goes into it. If it still has the other name after that, run `vicerpf mod redeploy` and uninstall the mods that go into it, then give it its old name back."), "warning: ");
    }
    track(held, root, game, src, &written, small)?;
    Ok((written, own))
}

/// `pack_live_as` with nothing in the small way.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn pack_live(held: &Lock, ctx: &Ctx, game: &Path, root: &Path, src: &Path, files: Vec<(String, PathBuf)>, out: &Path, out_too: &[String]) -> Result<(Vec<String>, Vec<Own>)> {
    pack_live_as(held, ctx, game, root, src, files, out, out_too, &Small::default())
}

/// What of the installed mods is in the small way (`State::small`).
pub(crate) fn small_now(root: &Path) -> Result<Small> {
    Ok(State::load(root)?.small)
}

/// Where the entry `target`, a path as in the game, is in the mods folder: a file that goes into a copy is in that. None
/// when `target` is the change set that names the copy of the car lists: what a mod has there is not what goes in.
pub(crate) fn place_of(target: &str, small: &Small) -> Option<String> {
    if small.cars && target.eq_ignore_ascii_case(&format!("{}/{}", modpack::CHANGES, modpack::CHANGE_SET)) {
        return None;
    }
    if !in_copy(target, small) {
        return Some(target.to_string());
    }
    let (copy, was) = if car_file(target) { (modpack::COPY.to_string(), newcar::METADATA.len()) } else {
        let x = modpack::level_of(target)?;
        (modpack::copy_path(&x), modpack::LEVELS.len() + 1 + x.len())
    };
    Some(format!("{}/{copy}{}", modpack::SCRIPT, &target[was..]))
}

/// For `mod live` of `src`: the archives it wrote under `root`'s rpf are listed as deployed, so that the
/// next deploy (its own when it stops, or an install, uninstall or redeploy) rebuilds or removes them,
/// and `mod list` says that they hold the live folder's edits.
fn track(_held: &Lock, root: &Path, game: &Path, src: &Path, rels: &[String], small: &Small) -> Result<()> {
    let mut st = State::load(root)?;
    // (without a new `SCRIPT` the old one is as it was)
    let small = if holds(rels, modpack::SCRIPT) { small.clone() } else { st.small.clone() };
    st.live_has(&src.display().to_string(), &game_build(game)?, rels, small);
    st.packing = None;
    st.moved.clear();
    st.save()
}

/// For `diff --mods`: a line for each installed mod that changes an entry `d` (an update) changed or
/// removed, saying what to do (on stderr, and for the changelog file).
pub fn affected(root: &Path, d: &crate::package::Diff, exts: &[String]) -> Result<Vec<String>> {
    let lines: Vec<String> = hit_by(&State::load(root)?, d, exts).into_iter().map(|(m, t, k)| format!("mod {m}: {t} was {k} by the update: the mod needs checking (`vicerpf mod check`), then `vicerpf mod redeploy`")).collect();
    for l in &lines {
        eprintln!("{l}");
    }
    Ok(lines)
}

/// (mod, entry, "changed" or "removed") for each entry of `d` a mod's files change. A file whose path is
/// one of the update's own entries (the game's `dlclist.xml`) names it whole, whatever its extension, as
/// modpack::rebuild takes it; any other file is a converted form of the entry `target` gives.
fn hit_by(st: &State, d: &crate::package::Diff, exts: &[String]) -> Vec<(String, String, &'static str)> {
    let lower: BTreeMap<String, &str> = d.changed.iter().map(|(o, _)| (o.path.to_ascii_lowercase(), "changed")).chain(d.removed.iter().map(|r| (r.path.to_ascii_lowercase(), "removed"))).collect();
    let mut out = Vec::new();
    for m in &st.mods {
        let mut seen = std::collections::BTreeSet::new();
        for f in m["files"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let t = if lower.contains_key(&f.to_ascii_lowercase()) { f.to_string() } else { target(f, exts) };
            if let Some(k) = lower.get(&t.to_ascii_lowercase()) {
                if seen.insert(t.clone()) {
                    out.push((State::name(m).to_string(), t, *k));
                }
            }
        }
    }
    out
}

/// The reads of VIctory's DirectStorage request log (`F <id> <path>` names a file, `R <queue> <kind> <id>
/// <offset> <size> ...` is a request), as (the file's path as the title names it, start, end).
fn dstorage_reads(log: &Path) -> Result<Vec<(String, u64, u64)>> {
    let text = std::fs::read_to_string(log).with_context(|| format!("reading {}", log.display()))?;
    let mut files = std::collections::HashMap::new();
    let mut out = Vec::new();
    for l in text.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        match f[..] {
            ["F", id, path, ..] => {
                files.insert(id.to_string(), path.to_string());
            }
            ["R", _, _, id, off, size, ..] => {
                if let (Some(p), Ok(off), Ok(size)) = (files.get(id), off.parse::<u64>(), size.parse::<u64>()) {
                    out.push((p.clone(), off, off + size));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// A title path (`G:\\.\\data\\ttdb\\ui\\ttdb_ui.ttpf`) as a path under the package (`data/ttdb/ui/ttdb_ui.ttpf`).
fn title_rel(p: &str) -> String {
    let p = p.replace('\\', "/");
    let p = p.split_once(':').map_or(p.as_str(), |x| x.1);
    p.split('/').filter(|s| !s.is_empty() && *s != ".").collect::<Vec<_>>().join("/")
}

/// `mod reads`: from the loader's log (reads of the rebuilt files) and, with `dstorage`, VIctory's request
/// log, the entries and store textures the game read, and which of them mods changed.
pub fn reads(ctx: &Ctx, game: &Path, root: &Path, dstorage: Option<&Path>, all: bool) -> Result<()> {
    use vicerpf_core::rpf::Archive;
    let rpf = root.join("rpf");
    let mut by: BTreeMap<String, Vec<(u64, u64)>> = BTreeMap::new();
    let log = root.join("vicerpf_mods.log");
    match std::fs::read_to_string(&log) {
        Ok(text) => {
            for l in text.lines() {
                let Some(rest) = l.strip_prefix("read ") else { continue };
                let mut it = rest.rsplitn(3, ' ');
                let (len, off, path) = (it.next(), it.next(), it.next());
                let parse = |s: Option<&str>, p: &str| s.and_then(|s| s.strip_prefix(p)).and_then(|h| u64::from_str_radix(h.trim_start_matches("0x").trim_start_matches("0X"), 16).ok());
                if let (Some(len), Some(off), Some(path)) = (parse(len, "+"), parse(off, ""), path) {
                    let p = Path::new(path);
                    let rel = p.strip_prefix(&rpf).unwrap_or(p).to_string_lossy().replace('\\', "/");
                    by.entry(rel).or_default().push((off, off + len));
                }
            }
        }
        Err(e) if dstorage.is_none() => return Err(e).with_context(|| format!("reading {}", log.display())),
        Err(_) => {}
    }
    if let Some(d) = dstorage {
        for (p, lo, hi) in dstorage_reads(d)? {
            let rel = title_rel(&p);
            if rpf.join(&rel).is_file() {
                by.entry(rel).or_default().push((lo, hi));
            }
        }
    }
    ensure!(!by.is_empty(), "no reads of rebuilt archives in {}{} (an older loader, or the game read none)", log.display(), dstorage.map(|d| format!(" or {}", d.display())).unwrap_or_default());
    for (rel, ranges) in by {
        let p = rpf.join(&rel);
        if rel.to_ascii_lowercase().ends_with(".ttpf") {
            let st = crate::ttpf::Store::open(&p)?;
            let orig = crate::ttpf::Store::open(&game.join(&rel)).ok();
            let orig_spans: BTreeMap<u64, std::ops::Range<u64>> = orig.as_ref().map(|o| o.spans().into_iter().collect()).unwrap_or_default();
            // the mods' own file names for their textures, then the name list
            let st_mods = State::load(root).map(|s| s.mods).unwrap_or_default();
            let named: BTreeMap<u64, String> = st_mods
                .iter()
                .flat_map(|m| m["files"].as_array().into_iter().flatten().filter_map(Value::as_str))
                .filter_map(|f| crate::ttpf::split(f).filter(|(s, _)| s.eq_ignore_ascii_case(&rel)).map(|(_, file)| file.rsplit_once('.').map_or(file, |x| x.0)))
                .map(|stem| (crate::ttpf::key(stem), stem.to_string()))
                .collect();
            let name = |h: u64| named.get(&h).map(String::as_str).or(ctx.names.get(h)).map_or_else(|| format!("{h:016x}"), |n| format!("{n} ({h:016x})"));
            let mut read = 0;
            let mut lines = Vec::new();
            for (h, span) in st.spans() {
                let hits: Vec<&(u64, u64)> = ranges.iter().filter(|&&(lo, hi)| lo < span.end && hi > span.start).collect();
                if hits.is_empty() {
                    continue;
                }
                read += 1;
                let bytes = |path: &Path, r: &std::ops::Range<u64>| -> Result<Vec<u8>> {
                    use std::io::{Read, Seek};
                    let mut f = std::fs::File::open(path)?;
                    f.seek(std::io::SeekFrom::Start(r.start))?;
                    let mut b = vec![0; (r.end - r.start) as usize];
                    f.read_exact(&mut b)?;
                    Ok(b)
                };
                let how = match orig_spans.get(&h) {
                    None => "added",
                    Some(o) if bytes(&p, &span)? != bytes(&game.join(&rel), o)? => "replaced",
                    Some(_) => continue,
                };
                let at: Vec<String> = hits.iter().map(|&&(lo, hi)| format!("0x{lo:x}+0x{:x}", hi - lo)).collect();
                lines.push(format!("  changed ({how}), read: {} at 0x{:x}..0x{:x}, {} requests: {}", name(h), span.start, span.end, hits.len(), at.join(" ")));
            }
            crate::said::line(format_args!("{rel}: {} reads, {read} textures read, {} of them changed by mods", ranges.len(), lines.len()));
            for l in lines {
                crate::said::line(l);
            }
            continue;
        }
        let a = Archive::open(&ctx.exe, &p)?;
        let orig = Archive::open(&ctx.exe, &game.join(&rel)).ok();
        // a copy is compared with the game's own archive, not called new
        let stock = if rel.eq_ignore_ascii_case(modpack::SCRIPT) { stock_of_copies(ctx, game, &small_now(root)?) } else { BTreeMap::new() };
        let mut out = Vec::new();
        walk_reads(ctx, &a, orig.as_ref(), &stock, &ranges, &mut out)?;
        let changed = out.iter().filter(|o| o.1).count();
        crate::said::line(format_args!("{rel}: {} reads, {} entries read, {changed} of them changed by mods", ranges.len(), out.len()));
        for (name, changed) in out.iter().filter(|o| o.1 || all) {
            crate::said::line(format_args!("  {}read: {name}", if *changed { "changed, " } else { "" }));
        }
    }
    Ok(())
}

/// The game's own archives that `small` has copies of, each by the name the copy has in `SCRIPT`.
fn stock_of_copies(ctx: &Ctx, game: &Path, small: &Small) -> BTreeMap<u64, vicerpf_core::rpf::Archive> {
    let name = |path: &str| vicerpf_core::hash::name64(path.trim_end_matches(".rpf"));
    let (packs, lists) = newcar::METADATA.split_once('/').unwrap();
    let cars = small.cars.then(|| (packs, lists, modpack::COPY.to_string()));
    let all = cars.into_iter().chain(small.levels.iter().map(|x| (modpack::LEVELS, x.as_str(), modpack::copy_path(x))));
    let mut out = BTreeMap::new();
    let mut open: Option<(&str, vicerpf_core::rpf::Archive)> = None;
    for (archive, at, copy) in all {
        if open.as_ref().is_none_or(|o| o.0 != archive) {
            open = vicerpf_core::rpf::Archive::open(&ctx.exe, &game.join(archive)).ok().map(|a| (archive, a));
        }
        let Some((_, a)) = &open else { continue };
        let Some(e) = a.entries.iter().find(|e| e.name == name(at) && a.is_archive(e)) else { continue };
        if let Ok(inner) = a.nested(&ctx.exe, e, at) {
            out.insert(name(&copy), inner);
        }
    }
    out
}

/// `stock`: the game's own archives, by the names of the copies of them that `a` can have.
fn walk_reads(ctx: &Ctx, a: &vicerpf_core::rpf::Archive, orig: Option<&vicerpf_core::rpf::Archive>, stock: &BTreeMap<u64, vicerpf_core::rpf::Archive>, ranges: &[(u64, u64)], out: &mut Vec<(String, bool)>) -> Result<()> {
    for e in &a.entries {
        let (s, t) = (a.base + e.offset, a.base + e.offset + e.stored);
        if !ranges.iter().any(|&(lo, hi)| lo < t && hi > s) {
            continue;
        }
        let o = orig.and_then(|o| o.entries.iter().find(|x| x.name == e.name && x.ty == e.ty));
        if a.is_archive(e) {
            if let Some(own) = stock.get(&e.name) {
                walk_reads(ctx, &a.nested(&ctx.exe, e, &ctx.name(e))?, Some(own), &BTreeMap::new(), ranges, out)?;
                continue;
            }
            let inner = a.nested(&ctx.exe, e, &ctx.name(e))?;
            let inner_orig = match (orig, o) { (Some(oa), Some(oe)) => oa.nested(&ctx.exe, oe, &ctx.name(oe)).ok(), _ => None };
            walk_reads(ctx, &inner, inner_orig.as_ref(), &BTreeMap::new(), ranges, out)?;
            continue;
        }
        // an entry written in place keeps its size and digest: its stored bytes tell
        let changed = match (orig, o) {
            (Some(oa), Some(o)) => o.size != e.size || o.digest != e.digest || o.stored != e.stored || oa.read_raw(o)? != a.read_raw(e)?,
            _ => true,
        };
        out.push((format!("{}/{}", a.label, ctx.name(e)), changed));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    thread_local! {
        /// The notes of this thread, as printed.
        static SAID: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    pub(crate) fn said(text: &str) {
        SAID.with_borrow_mut(|s| s.push(text.to_string()));
    }

    type Hook = Box<dyn FnMut(&str)>;
    thread_local! {
        /// Called at each step of `pack_live` in this thread. A panic in it is a `mod live` killed there.
        static AT: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
    }

    pub(super) fn at(step: &str) {
        AT.with_borrow_mut(|a| a.iter_mut().for_each(|a| a(step)));
    }

    /// `pack_live` of the mod `m`, killed at `stop`.
    fn killed_live(ctx: &Ctx, g: &Path, root: &Path, m: &Path, stop: &'static str, mut before: impl FnMut() + 'static) {
        let files = modpack::mod_files(m, &mut Vec::new()).unwrap();
        AT.set(Some(Box::new(move |s| {
            if s == stop {
                before();
                panic!("killed at {stop}, as the test wants");
            }
        })));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pack_live(&lock(root).unwrap(), ctx, g, root, m, files, &root.join("rpf"), &[]).is_ok()));
        AT.set(None);
        assert!(r.is_err(), "never at {stop}");
    }

    thread_local! {
        /// Where the next install of this thread fails, and the folder that gets the mods folder as a stop there leaves it.
        static STOP: std::cell::RefCell<Option<(usize, PathBuf)>> = const { std::cell::RefCell::new(None) };
    }

    /// Step `n` of an install into `root`.
    pub(super) fn step(root: &Path, n: usize) -> Result<()> {
        let Some((_, copy)) = STOP.with_borrow_mut(|s| s.take_if(|s| s.0 == n)) else { return Ok(()) };
        for (rel, p) in crate::modpack::files(root)?.into_iter().filter(|f| f.0 != "vicerpf/lock") {
            std::fs::create_dir_all(copy.join(&rel).parent().unwrap())?;
            std::fs::copy(p, copy.join(&rel))?;
        }
        bail!("stopped at step {n}")
    }

    thread_local! {
        /// The mods folder that is copied before every move and removal in this thread, the folder for the copies, and how
        /// many there are: each is what a stop there leaves.
        static EACH: std::cell::RefCell<Option<(PathBuf, PathBuf, usize)>> = const { std::cell::RefCell::new(None) };
    }

    /// Whether the move or removal with this number fails.
    type Refused = Box<dyn Fn(usize) -> bool>;

    thread_local! {
        /// The moves and removals in this thread that fail, by number from the first, and how many there were.
        static REFUSED: std::cell::RefCell<Option<(Refused, usize)>> = const { std::cell::RefCell::new(None) };
    }

    /// Before each move and removal: whether it fails.
    pub(super) fn each() -> bool {
        EACH.with_borrow_mut(|e| {
            if let Some((root, to, n)) = e {
                copy_as_it_is(root, &to.join(n.to_string()));
                *n += 1;
            }
        });
        REFUSED.with_borrow_mut(|r| {
            r.as_mut().is_some_and(|(refused, n)| {
                *n += 1;
                refused(*n - 1)
            })
        })
    }

    /// Copies a mods folder, the files' times too, without the lock.
    fn copy_as_it_is(root: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for (rel, p) in crate::modpack::files(root).unwrap_or_default().into_iter().filter(|f| f.0 != "vicerpf/lock") {
            let q = to.join(&rel);
            std::fs::create_dir_all(q.parent().unwrap()).unwrap();
            std::fs::copy(&p, &q).unwrap();
            let when = std::fs::metadata(&p).unwrap().modified().unwrap();
            std::fs::OpenOptions::new().write(true).open(&q).unwrap().set_modified(when).unwrap();
        }
    }

    /// How many files `mod check` counts in the mod, or what it says against it.
    fn mod_check(ctx: &Ctx, g: &Path, p: &Path) -> Result<usize> {
        let (n, r) = crate::modpack::check_report(ctx, g, p, None)?;
        ensure!(r.errors.is_empty(), "{}", r.errors.join("\n"));
        Ok(n)
    }

    /// VIctory's request log: files by id, requests by file, offset and size; title paths as package paths.
    #[test]
    fn a_dstorage_log_gives_the_reads_of_each_file() {
        let log = std::env::temp_dir().join(format!("vicerpf-dslog-{}.log", std::process::id()));
        std::fs::write(&log, "M\t1\t5\nF\t19f\tG:\\.\\data\\ttdb\\ui\\ttdb_ui.ttpf\nR\t16\t3\t19f\t274246336\t17978\t65536\t1\t0\nR\t16\t3\tnope\t1\t2\t3\nF\t1a0\tG:\\data.rpf\nR\t16\t5\t1a0\t4096\t512\t512\n").unwrap();
        let r = dstorage_reads(&log).unwrap();
        assert_eq!(r, [("G:\\.\\data\\ttdb\\ui\\ttdb_ui.ttpf".to_string(), 274246336, 274246336 + 17978), ("G:\\data.rpf".to_string(), 4096, 4608)]);
        assert_eq!(title_rel(&r[0].0), "data/ttdb/ui/ttdb_ui.ttpf");
        assert_eq!(title_rel(&r[1].0), "data.rpf");
        let _ = std::fs::remove_file(log);
    }

    /// A refusal is tried again until it passes; any other error comes back at once.
    #[test]
    fn a_game_without_appxmanifest_is_named_by_its_exe() {
        let d = std::env::temp_dir().join(format!("vicerpf-build-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut exe = vec![0u8; 0x100];
        exe[..2].copy_from_slice(b"MZ");
        exe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        exe[0x80..0x84].copy_from_slice(b"PE\0\0");
        exe[0x88..0x8C].copy_from_slice(&1794606036u32.to_le_bytes());
        std::fs::write(d.join("game_win64_master.exe"), &exe).unwrap();
        assert_eq!(game_build(&d).unwrap(), "pe-1794606036");
        std::fs::write(d.join("appxmanifest.xml"), r#"<Package><Identity Name="x" Version="1.0.2.1" /></Package>"#).unwrap();
        assert_eq!(game_build(&d).unwrap(), "1.0.2.1");
        std::fs::remove_dir_all(&d).unwrap();

        // a PS5 folder: its param.json, or its eboot.bin when that does not say the version
        std::fs::create_dir_all(d.join("sce_sys")).unwrap();
        let e = format!("{:#}", game_build(&d).unwrap_err());
        assert!(e.contains("appxmanifest.xml") && e.contains("eboot.bin"), "{e}");
        std::fs::write(d.join("eboot.bin"), b"\x7FELF one").unwrap();
        let one = game_build(&d).unwrap();
        assert!(one.starts_with("ps5-eboot-") && one.len() == 26, "{one}");
        assert_eq!(game_build(&d).unwrap(), one);
        std::fs::write(d.join("sce_sys/param.json"), r#"{"titleId":"x"}"#).unwrap();
        assert_eq!(game_build(&d).unwrap(), one);
        std::fs::write(d.join("eboot.bin"), b"\x7FELF two").unwrap();
        assert_ne!(game_build(&d).unwrap(), one);
        std::fs::write(d.join("sce_sys/param.json"), "\u{feff}{\"contentVersion\":\"01.002.001\"}").unwrap();
        assert_eq!(game_build(&d).unwrap(), "ps5-01.002.001");
        std::fs::write(d.join("game_win64_master.exe"), &exe).unwrap();
        assert_eq!(game_build(&d).unwrap(), "pe-1794606036");
        std::fs::remove_dir_all(&d).unwrap();
        let e = format!("{:#}", game_build(&std::env::temp_dir().join("vicerpf-no-such-game")).err().unwrap());
        assert!(e.contains("reading"), "{e}");
    }

    #[test]
    fn a_refused_rename_is_tried_again() {
        use std::io::{Error, ErrorKind};
        let mut calls = 0;
        let r = patiently(|| { calls += 1; if calls < 3 { Err(Error::from(ErrorKind::PermissionDenied)) } else { Ok(calls) } });
        assert_eq!(r.unwrap(), 3);
        let mut calls = 0;
        let r: std::io::Result<()> = patiently(|| { calls += 1; Err(Error::from(ErrorKind::NotFound)) });
        assert_eq!((r.unwrap_err().kind(), calls), (ErrorKind::NotFound, 1));
    }

    /// A file `write_loader` takes for the loader.
    fn a_loader(which: &str) -> Vec<u8> {
        b"MZ".iter().copied().chain("vicerpf_mods".encode_utf16().flat_map(u16::to_le_bytes)).chain(which.bytes()).collect()
    }

    /// larp and VODKA have a mods folder each. With a loader in both, the command that puts one in says so.
    #[test]
    fn a_second_loader_is_named() {
        let d = std::env::temp_dir().join(format!("vicerpf-twoloaders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (larp, vodka, other) = (d.join("larp").join("mods"), d.join("vodka"), d.join("other"));
        for r in [&larp, &vodka, &other] {
            std::fs::create_dir_all(r).unwrap();
        }
        let env = |k: &str| match k {
            "LOCALAPPDATA" => Some(d.clone().into_os_string()),
            "LARP_MODS_DIR" => Some(vodka.clone().into_os_string()),
            _ => None,
        };
        let second = |r: &Path| second_loader(r, env);
        write_loader(&larp, &a_loader("1")).unwrap();
        assert_eq!((second(&larp), second(&other)), (None, None));
        assert!(second(&vodka).unwrap().contains(&larp.display().to_string()));
        write_loader(&vodka, &a_loader("1")).unwrap();
        assert!(second(&larp).unwrap().contains(&vodka.display().to_string()));
        assert_eq!(second(&other), None);
        // one folder for both, and only one of the two known
        assert_eq!(second_loader(&larp, |k| if k == "LARP_MODS_DIR" { Some(larp.clone().into()) } else { env(k) }), None);
        assert_eq!(second_loader(&larp, |k| env(k).filter(|_| k == "LOCALAPPDATA")), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The loader is copied into a mods folder that does not exist yet, and the warning goes away.
    #[test]
    fn the_loader_is_copied_into_the_mods_folder() {
        let d = std::env::temp_dir().join(format!("vicerpf-loader-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let from = d.join("built.dll");
        std::fs::write(&from, a_loader("1")).unwrap();
        let root = d.join("mods").join("sub");
        let w = loader_missing(&root).unwrap();
        assert!(w.contains(&root.display().to_string()) && !w.contains("release zip holds"));
        let to = install_loader(&root, &from).unwrap();
        assert_eq!(to, root.join("vicerpf_mods.dll"));
        assert_eq!(std::fs::read(&to).unwrap(), a_loader("1"));
        assert!(loader_missing(&root).is_none());
        assert!(install_loader(&root, &d.join("none.dll")).is_err());
        // --from replaces it and says so; nothing is asked or downloaded
        std::fs::write(&from, a_loader("2")).unwrap();
        loader(&root, Some(&from), false).unwrap();
        assert_eq!(std::fs::read(root.join("vicerpf_mods.dll")).unwrap(), a_loader("2"));
        // any other file is refused, and the loader stays
        for other in [&b"MZ another plugin"[..], b"PK\x03\x04", b"", &a_loader("3")[2..]] {
            std::fs::write(&from, other).unwrap();
            let e = loader(&root, Some(&from), true).unwrap_err().to_string();
            assert!(e.contains("not the mod loader"), "{e}");
            assert_eq!(std::fs::read(root.join("vicerpf_mods.dll")).unwrap(), a_loader("2"));
        }
        assert!(loader(&root, Some(&d.join("none.dll")), true).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A download is kept only when its SHA-256 is the pinned one.
    #[test]
    fn only_the_pinned_loader_is_taken() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(pinned(b"abc".to_vec(), abc).unwrap(), b"abc");
        assert_eq!(pinned(b"abc".to_vec(), &abc.to_uppercase()).unwrap(), b"abc");
        assert!(format!("{:#}", pinned(b"abd".to_vec(), abc).unwrap_err()).contains("not written"));
        assert!(LOADER_URL.starts_with("https://github.com/0x000NULL/vicerpf-modloader/releases/download/"));
        // v0.2.5 is the last release that stops the game on a new pack: with a later one the texts have to change too
        assert!(RELEASE_TAKES_NEW_PACKS != LOADER_URL.contains("/v0.2.5/"), "set RELEASE_TAKES_NEW_PACKS for {LOADER_URL}");
        // `mod list --json` names the release by its file, and the last one as the one to get
        let (version, hash) = LOADERS[LOADERS.len() - 1];
        assert!(LOADER_URL.contains(&format!("/v{version}/")) && hash == LOADER_SHA256, "add {LOADER_URL} to LOADERS");
        assert_eq!(LOADERS.iter().map(|l| l.1).collect::<BTreeSet<_>>().len(), LOADERS.len());
        assert!(LOADERS.iter().all(|l| l.1.len() == 64 && l.1 == l.1.to_lowercase()));
    }

    /// What each `mod` command says with `--json`, in a program of its own (the flag is the whole program's): one object a line,
    /// and the last one says what was done.
    #[test]
    fn the_last_line_says_what_was_done() {
        const DIR: &str = "VICERPF_TEST_LAST_LINE";
        if let Some(d) = std::env::var_os(DIR) {
            let d = PathBuf::from(d);
            let ctx = Ctx { json: true, ..crate::modpack::tests::ctx() };
            crate::said::set_json(true);
            let (g, root) = (game(&ctx, &d), d.join("mods"));
            let one = a_mod(&d, "one", &[("a.rpf/hello.txt", b"changed")]);
            let two = a_mod(&d, "two", &[("a.rpf/w.xml", b"<x/>")]);
            let step = |n: &str| println!("\nSTEP {n}");
            step("install");
            install(&ctx, &g, &root, &one, false).unwrap();
            step("second");
            install(&ctx, &g, &root, &two, false).unwrap();
            step("order");
            super::order(&ctx, &g, &root, "TWO", 1).unwrap();
            step("off");
            off::turn_off(&ctx, &g, &root, "one", None).unwrap();
            step("off again");
            off::turn_off(&ctx, &g, &root, "one", None).unwrap();
            step("on");
            off::turn_on(&ctx, &g, &root, "one").unwrap();
            step("on again");
            off::turn_on(&ctx, &g, &root, "one").unwrap();
            step("redeploy");
            redeploy(&ctx, &g, &root).unwrap();
            step("uninstall");
            uninstall(&ctx, &g, &root, "One").unwrap();
            step("uninstall an off one");
            off::turn_off(&ctx, &g, &root, "two", None).unwrap();
            uninstall(&ctx, &g, &root, "two").unwrap();
            step("list");
            super::list(true, &root, None, &[]).unwrap();
            step("own file");
            std::fs::create_dir_all(root.join("rpf")).unwrap();
            std::fs::write(root.join("rpf/b.rpf.own"), "own").unwrap();
            give_back(&g, &root, &[("b.rpf".into(), "b.rpf.own".into(), true)]).unwrap();
            step("zip");
            super::zip(&one, Some(&d.join("one.zip"))).unwrap();
            step("loader");
            std::fs::write(d.join("own.dll"), a_loader("1")).unwrap();
            loader(&root, Some(&d.join("own.dll")), true).unwrap();
            step("end");
            return;
        }
        let d = std::env::temp_dir().join(format!("vicerpf-last-line-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["mods::tests::the_last_line_says_what_was_done", "--exact", "--nocapture"]).env(DIR, &d).output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).replace('\r', "");
        assert!(o.status.success(), "{out}{}", String::from_utf8_lossy(&o.stderr));
        let mut said: Vec<(&str, Vec<Value>)> = Vec::new();
        for step in out.split("\nSTEP ").skip(1) {
            let (name, lines) = step.split_once('\n').unwrap();
            if name != "end" {
                // nothing but JSON
                said.push((name, lines.lines().filter(|l| !l.is_empty()).map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{name}: {l}: {e}"))).collect()));
            }
        }
        let last: Vec<(&str, &Value)> = said.iter().map(|(n, l)| (*n, l.last().unwrap())).collect();
        let want = [
            ("install", json!({ "done": "installed", "name": "one", "version": null, "order": 1, "of": 1, "text": "installed one (1 of 1 in load order)" })),
            ("second", json!({ "done": "installed", "name": "two", "version": null, "order": 2, "of": 2, "text": "installed two (2 of 2 in load order)" })),
            ("order", json!({ "done": "moved", "name": "two", "order": 1, "of": 2, "text": "two is 1 of 2 in load order" })),
            ("off", json!({ "done": "off", "name": "one", "text": "one is off" })),
            ("off again", json!({ "done": "off", "name": "one", "text": "one is off already" })),
            ("on", json!({ "done": "on", "name": "one", "version": null, "order": 2, "of": 2, "text": "one is on (2 of 2 in load order)" })),
            ("on again", json!({ "done": "on", "name": "one", "version": null, "order": 2, "of": 2, "text": "one is on already" })),
            ("redeploy", json!({ "done": "rebuilt", "mods": 2, "text": "rebuilt the archives of 2 mods" })),
            ("uninstall", json!({ "done": "uninstalled", "name": "one", "text": "uninstalled one" })),
            ("uninstall an off one", json!({ "done": "uninstalled", "name": "two", "text": "uninstalled two" })),
            ("list", json!({ "loader": false, "loader_version": null, "loader_offered": LOADERS[LOADERS.len() - 1].0 })),
            ("own file", json!({ "own_file": "b.rpf", "text": "your own b.rpf is back in place" })),
            ("zip", json!({ "done": "zipped", "name": "one", "version": null, "written": d.join("one.zip"), "files": 1, "text": format!("one: 1 files -> {}", d.join("one.zip").display()) })),
        ];
        assert_eq!(&last[..want.len()], want.iter().map(|(n, v)| (*n, v)).collect::<Vec<_>>());
        let l = &last[want.len()].1;
        assert_eq!((&l["done"], &l["loader"], &l["written"]), (&json!("loader"), &Value::Null, &json!(d.join("mods").join(LOADER))), "{l}");
        // only the last one says so, after the archives' own lines
        for (name, lines) in said.iter().filter(|s| s.0 != "uninstall an off one") {
            assert!(lines[..lines.len() - 1].iter().all(|l| l.get("done").is_none()), "{name}: {lines:?}");
        }
        assert!(said[0].1[0]["archive"].is_string(), "{:?}", said[0]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The loader of a mods folder in `mod list --json`: none, one of a release, one that is no release's.
    #[test]
    fn the_list_says_which_loader_is_there() {
        let d = std::env::temp_dir().join(format!("vicerpf-which-loader-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let offered = LOADERS[LOADERS.len() - 1].0;
        assert_eq!(loader_line(&d), json!({ "loader": false, "loader_version": null, "loader_offered": offered }));
        assert_eq!(loader_line(&d.join("not-there"))["loader"], false);
        std::fs::write(d.join(LOADER), a_loader("own")).unwrap();
        assert_eq!(loader_line(&d), json!({ "loader": true, "loader_version": null, "loader_offered": offered }));
        std::fs::remove_file(d.join(LOADER)).unwrap();
        // it can't be read, but something is there
        std::fs::create_dir(d.join(LOADER)).unwrap();
        assert_eq!((&loader_line(&d)["loader"], &loader_line(&d)["loader_version"]), (&json!(true), &Value::Null));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The short code of each refusal a program can act on, through the commands' own errors.
    #[test]
    fn a_refusal_has_its_code() {
        let d = std::env::temp_dir().join(format!("vicerpf-codes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let ctx = crate::modpack::tests::ctx();
        let (g, root) = (game(&ctx, &d), d.join("mods"));
        let made = |name: &str, more: Value| {
            let m = a_mod(&d, name, &[("a.rpf/hello.txt", name.as_bytes())]);
            let mut v: Value = serde_json::from_slice(&std::fs::read(m.join(MANIFEST)).unwrap()).unwrap();
            more.as_object().unwrap().iter().for_each(|(k, x)| v[k] = x.clone());
            write_json(&m.join(MANIFEST), &v).unwrap();
            m
        };
        let put = |name: &str, more: Value| install(&ctx, &g, &root, &made(name, more), false).map(drop);
        let is = |r: Result<()>, want: &str, says: &str| {
            let e = r.unwrap_err();
            assert_eq!(crate::said::code(&e), want, "{e:#}");
            // a window shows only the first line
            assert!(e.to_string().contains(says), "{e:#}");
        };
        is(put("needs", json!({ "requires": ["base"] })), "needs_mod", "needs is not installed: needs requires base, which is not installed");
        put("base", json!({})).unwrap();
        put("needs", json!({ "requires": ["base"], "load_after": ["base"] })).unwrap();
        is(uninstall(&ctx, &g, &root, "base").map(drop), "needs_mod", "base stays installed: needs requires base");
        is(off::turn_off(&ctx, &g, &root, "base", None).map(drop), "needs_mod", "base stays on: needs requires base");
        is(super::order(&ctx, &g, &root, "needs", 1).map(drop), "order", "needs stays where it was: ");
        is(put("foe", json!({ "conflicts": ["base"] })), "conflict", "only one of them can be installed");
        is(put("old", json!({ "build": "1.0.0.0" })), "wrong_build", "1.0.0.0");
        is(put("out", json!({ "files": ["../x.txt"] })), "bad_mod", "there is a mistake in the mod itself");
        // another loader's package that names a file outside of it
        let out = r#"{"schema":"openrage-mod/1","id":"outside","archive_patches":[{"archive":"a.rpf","row":["x"],"body":"../../x"}]}"#;
        std::fs::create_dir(d.join("outside")).unwrap();
        std::fs::write(d.join("outside/mod.json"), out).unwrap();
        is(install_from(&ctx, &g, &root, &d.join("outside"), false).map(drop), "bad_mod", "do not use this mod");
        install(&ctx, &g, &root, &a_mod(&d, "model", &[("stream/x.zft", &a_stream(1, 16))]), false).unwrap();
        is(install(&ctx, &g, &root, &a_mod(&d, "model2", &[("stream/X.zft", &a_stream(2, 32))]), false).map(drop), "conflict", "model already has the streamed file x.zft");
        for r in [uninstall(&ctx, &g, &root, "none").map(drop), super::order(&ctx, &g, &root, "none", 1).map(drop), off::turn_off(&ctx, &g, &root, "none", None).map(drop), off::turn_on(&ctx, &g, &root, "none").map(drop)] {
            is(r, "not_installed", "none is not installed");
        }
        is(install_from(&ctx, &g, &root, &d.join("nothing.zip"), false).map(drop), "not_found", "there is nothing at");
        std::fs::write(d.join("page.zip"), "<html>").unwrap();
        is(install_from(&ctx, &g, &root, &d.join("page.zip"), false).map(drop), "no_mod", "");
        std::fs::create_dir(d.join("empty")).unwrap();
        is(install_from(&ctx, &g, &root, &d.join("empty"), false).map(drop), "no_mod", "this folder is empty");
        is(pinned(b"abd".to_vec(), LOADER_SHA256).map(drop), "download", "not written");
        std::fs::write(d.join("x.dll"), "MZ").unwrap();
        is(loader(&root, Some(&d.join("x.dll")), true), "not_the_loader", "not the mod loader");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A loader without the attribute hook is told of when a mod changes the mount table, under each name a mod can give
    /// it, and `mod check --mods` gives the same warning. A loader with the hook says nothing.
    #[test]
    fn an_old_loader_is_told_of_with_the_mount_table() {
        let d = std::env::temp_dir().join(format!("vicerpf-old-loader-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let table = ["common.rpf/a.txt", "appdata0.rpf/install.dat"];
        // none there: the release it would get is looked at instead
        assert_eq!(loader_warnings(&d, ["common.rpf/a.txt"], false).len(), 1);
        assert_eq!(loader_warnings(&d, table, false).len(), if RELEASE_TAKES_NEW_PACKS { 1 } else { 2 });
        // an older loader has the name in narrow characters at most, as a function it imports
        std::fs::write(d.join(LOADER), b"MZ GetFileAttributesExW").unwrap();
        for f in ["appdata0.rpf/install.dat", "appdata0.rpf/install.dat.xml", "AppData0.rpf\\Install.dat.patch"] {
            assert!(loader_too_old(&d, ["common.rpf/a.txt", f], false).unwrap().contains("too old"), "{f}");
        }
        assert!(loader_too_old(&d, ["common.rpf/a.txt", "common.rpf/install.dat"], false).is_none());
        let ctx = crate::modpack::tests::ctx();
        let g = game(&ctx, &d);
        let said = |m: &Path| crate::modpack::check_report(&ctx, &g, m, Some(&d)).unwrap().1.warnings.iter().any(|w| w.contains("too old"));
        let (plain, pack) = (a_mod(&d, "plain", &[("a.rpf/hello.txt", b"x")]), a_mod(&d, "pack", &[("a.rpf/hello.txt", b"x"), ("appdata0.rpf/install.dat", b"x")]));
        assert!(!said(&plain) && said(&pack));
        // an earlier mod's table counts too
        let mods = [json!({ "name": "pack", "files": table }), json!({ "name": "plain", "files": ["common.rpf/b.txt"] })];
        assert!(loader_too_old(&d, files_of(&mods), false).is_some() && loader_too_old(&d, files_of(&mods[1..]), false).is_none());
        std::fs::write(d.join(LOADER), "MZ GetFileAttributesExW".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
        assert!(loader_warnings(&d, table, false).is_empty() && !said(&pack));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn files_name_the_entries_they_change() {
        assert_eq!(target("data.rpf/data/lang/american_final.rpf/global.json", &[]), "data.rpf/data/lang/american_final.rpf/global");
        assert_eq!(target("data.rpf/ui/x.ztd/tex_a.png", &[]), "data.rpf/ui/x.ztd");
        assert_eq!(target("data.rpf/ui/x.ztd/tex_a.dds", &[]), "data.rpf/ui/x.ztd");
        assert_eq!(target("audio.rpf/sfx/a.rpf/640c6721c3a9c4a4/001_ca81e8bd.opus", &[]), "audio.rpf/sfx/a.rpf/640c6721c3a9c4a4");
        assert_eq!(target("common.rpf/data/version.txt", &[]), "common.rpf/data/version.txt");
        assert_eq!(target("data/ttdb/ui/ttdb_ui.ttpf/filter_story.png", &[]), "data/ttdb/ui/ttdb_ui.ttpf");
    }

    /// A path that names an entry itself is a whole file, whatever its extension: two mods replacing one
    /// .xml entry do not merge, and the entry keeps its .xml in the report.
    #[test]
    fn a_whole_file_with_a_converted_extension_is_a_whole_file() {
        let f = "common.rpf/data/water.xml";
        let mods = ["xa", "xb"].map(|n| json!({ "name": n, "files": [f] })).to_vec();
        let st = State { mods, ..State::default() };
        let c = conflicts(&st, &|p| Ok(p == f), &[]).unwrap();
        assert_eq!(c[f], vec![("xa".to_string(), false), ("xb".to_string(), false)]);
        assert_eq!(outcome(&c[f]), "xb's whole file replaces what the mods before it did");
        assert!(conflicts(&st, &|_| Ok(false), &[]).unwrap().contains_key("common.rpf/data/water"));
    }

    /// A mod that ships a whole file and an edit of one entry is listed as both, in file order.
    #[test]
    fn a_mod_with_a_whole_file_and_an_edit_is_listed_as_both() {
        let mods = vec![json!({ "name": "xa", "files": ["a.rpf/t", "a.rpf/t.json"] }), json!({ "name": "xb", "files": ["a.rpf/t.json"] })];
        let st = State { mods, ..State::default() };
        let c = conflicts(&st, &|_| Ok(false), &[]).unwrap();
        assert_eq!(outcome(&c["a.rpf/t"]), "xa's whole file is the entry; the edits of xa, xb are applied on top of it");
    }

    /// `diff --mods` names a mod whose file is the game's own .xml entry; it used to strip the extension.
    #[test]
    fn diff_names_a_mod_that_replaces_an_xml_entry() {
        use crate::package::{Diff, Row};
        let row = |p: &str| Row { path: p.into(), size: 1, stored: 1, digest: None };
        let d = Diff { added: Vec::new(), removed: Vec::new(), changed: vec![(row("common.rpf/data/dlclist.xml"), row("common.rpf/data/dlclist.xml")), (row("a.rpf/t"), row("a.rpf/t"))] };
        let mods = vec![json!({ "name": "xa", "files": ["common.rpf/data/dlclist.xml", "a.rpf/t.json", "a.rpf/other.json"] })];
        let st = State { mods, ..State::default() };
        let h = hit_by(&st, &d, &[]);
        let got: Vec<_> = h.iter().map(|h| h.1.as_str()).collect();
        assert_eq!(got, ["common.rpf/data/dlclist.xml", "a.rpf/t"]);
    }

    /// VIctory's rule for its home: VICTORY_HOME when set, else %LOCALAPPDATA%\victory.
    #[test]
    fn the_mods_folder_follows_victory_home() {
        let s = |x: &str| Some(std::ffi::OsString::from(x));
        assert_eq!(root_from(s("E:/vh"), s("C:/l")).unwrap(), Path::new("E:/vh").join("mods"));
        assert_eq!(root_from(s(""), s("C:/l")).unwrap(), Path::new("C:/l").join("victory").join("mods"));
        assert_eq!(root_from(None, s("C:/l")).unwrap(), Path::new("C:/l").join("victory").join("mods"));
        assert!(root_from(None, None).is_err());
    }

    /// Each layer's mods folder, as ViceHook's install.ps1 finds them.
    #[test]
    fn each_layer_has_its_mods_folder() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|p| p.0 == k).map(|p| std::ffi::OsString::from(p.1))
        };
        let l = env(&[("LOCALAPPDATA", "C:/l")]);
        assert_eq!(layer_root(Layer::Victory, &l).unwrap(), Path::new("C:/l").join("victory").join("mods"));
        assert_eq!(layer_root(Layer::Larp, &l).unwrap(), Path::new("C:/l").join("larp").join("mods"));
        assert_eq!(layer_root(Layer::Darner, &l).unwrap(), Path::new("C:/l").join("darner").join("mods"));
        assert!(layer_root(Layer::Vodka, &l).is_err(), "VODKA's folder is beside vodka.exe: --mods");
        let set = env(&[("LOCALAPPDATA", "C:/l"), ("DARNER_HOME", "D:/d"), ("LARP_MODS_DIR", "E:/v/mods"), ("VICTORY_HOME", "F:/vh")]);
        assert_eq!(layer_root(Layer::Darner, &set).unwrap(), Path::new("C:/l").join("darner").join("mods"), "darner loads no mods from DARNER_HOME");
        assert_eq!(layer_root(Layer::Vodka, &set).unwrap(), Path::new("E:/v/mods"));
        assert_eq!(layer_root(Layer::Victory, &set).unwrap(), Path::new("F:/vh").join("mods"));
        assert_eq!(layer_root(Layer::Larp, &set).unwrap(), Path::new("C:/l").join("larp").join("mods"));
        assert!(layer_root(Layer::Larp, env(&[])).is_err());
    }

    /// `--mods "%LOCALAPPDATA%\larp\mods"` as PowerShell passes it on is no folder's name. One with a % in it is.
    #[test]
    fn a_mods_folder_with_a_variable_left_in_it_is_refused() {
        let set = |k: &str| ["LOCALAPPDATA", "ProgramFiles(x86)"].contains(&k);
        for (path, want) in [(r"%LOCALAPPDATA%\larp\mods", r#""$env:LOCALAPPDATA\larp\mods""#), (r"D:\%LOCALAPPDATA%", r#""D:\$env:LOCALAPPDATA""#), (r"D:\5% off\%LOCALAPPDATA%", r#""D:\5% off\$env:LOCALAPPDATA""#), (r"%LOCALAPPDATA%_2\mods", r#""${env:LOCALAPPDATA}_2\mods""#)] {
            let why = unfilled(path, set).unwrap();
            assert!(why.contains(want) && why.contains("%LOCALAPPDATA%"), "{why}");
        }
        let why = unfilled(r"%ProgramFiles(x86)%\darner\mods", set).unwrap();
        assert!(why.contains("fills in %ProgramFiles(x86)%.") && why.contains(r#""${env:ProgramFiles(x86)}\darner\mods""#), "{why}");
        for path in [r"C:\Users\x\AppData\Local\larp\mods", r"D:\100%\mods", r"D:\50% off\20% on", r"%NOT_SET%\mods", "D:/%/LOCALAPPDATA/%", "%%", ""] {
            assert_eq!(unfilled(path, set), None, "{path}");
        }
    }

    /// Mods that vicerpf 0.18.0 put in DARNER_HOME\mods are told of by name until they are in the folder darner loads from, or gone.
    /// They stay as they are.
    #[test]
    fn mods_in_darners_old_folder_are_told_of() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let d = std::env::temp_dir().join(format!("vicerpf-darner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let g = game(&ctx, &d);
        let env = |k: &str| match k {
            "LOCALAPPDATA" => Some(d.clone().into_os_string()),
            "DARNER_HOME" => Some(d.join("home").into_os_string()),
            _ => None,
        };
        let (old, root) = (d.join("home").join("mods"), layer_root(Layer::Darner, env).unwrap());
        assert_eq!(root, d.join("darner").join("mods"));
        assert_eq!(left_behind(&root, env), None, "nothing was ever installed");
        let mods = ["one", "two"].map(|n| a_mod(&d, n, &[("a.rpf/hello.txt", n.as_bytes())]));
        for m in &mods {
            install(&ctx, &g, &old, m, false).unwrap();
        }
        let before = std::fs::read(old.join("vicerpf/mods.json")).unwrap();
        let said = left_behind(&root, env).unwrap();
        for what in ["one, two.", &*old.to_string_lossy(), &format!("they go into {}.", root.display()), &format!("--mods \"{}\"", old.display())] {
            assert!(said.contains(what), "{what}: {said}");
        }
        assert_eq!(left_behind(&old, env), None, "the old folder is the one in use");
        assert_eq!(left_behind(&d.join("home/../home/mods"), env), None, "written in another way");
        assert_eq!(left_behind(&root, |k| env(k).filter(|_| k != "DARNER_HOME")), None);
        // one is installed again and the other is taken out of the old folder
        install(&ctx, &g, &root, &mods[0], false).unwrap();
        let said = left_behind(&root, env).unwrap();
        assert!(said.contains(": two. "), "{said}");
        assert_eq!(std::fs::read(old.join("vicerpf/mods.json")).unwrap(), before);
        // darner loads mods beside darner.exe and one folder up: with DARNER_HOME there, its mods folder is the right one
        for at in ["home/darner.exe", "home/bin/darner.exe"] {
            std::fs::create_dir_all(d.join(at).parent().unwrap()).unwrap();
            std::fs::write(d.join(at), "x").unwrap();
            assert_eq!((layer_root(Layer::Darner, env).unwrap(), left_behind(&root, env)), (old.clone(), None), "{at}");
            std::fs::remove_file(d.join(at)).unwrap();
        }
        std::fs::create_dir_all(d.join("home/a/b")).unwrap();
        std::fs::write(d.join("home/a/b/darner.exe"), "x").unwrap();
        assert_eq!(layer_root(Layer::Darner, env).unwrap(), root, "two folders down is not one of its places");
        uninstall(&ctx, &g, &old, "two").unwrap();
        assert_eq!(left_behind(&root, env), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Manifest paths and mod names that would leave the mods folder, or be another folder's alias, are refused.
    #[test]
    fn hostile_manifest_paths_and_names_are_refused() {
        for bad in [r"\planted\payload.txt", "/etc/x", "../x", "a/../../x", "C:x", r"C:\x", "a\\b", "./a", "a//b", "", "a/./b", "x:ads", "common.rpf./data/x.xml", "common.rpf /data/x.xml", "common.rpf/data/x.xml.", "a/con.xml", "a/b?"] {
            assert!(!plain(bad), "{bad}");
        }
        assert!(plain("common.rpf/data/timecycle/w_fog.xml") && plain("data/ttdb/ui/ttdb_ui.ttpf/filter_story.png"));
        for bad in ["x.", "x ", "CON", "nul", "com1", "LPT9", ".x", "a/b", "a:b", ""] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
        for good in ["x", "my-mod 2", "v1.0_final"] {
            check_name(good).unwrap();
        }
    }

    /// Paths that differ only in case are one entry for conflicts; a plugin's converted file is its entry.
    #[test]
    fn case_variants_and_plugin_files_conflict() {
        let mods = vec![json!({ "name": "a", "files": ["common.rpf/data/w_fog.xml"] }), json!({ "name": "b", "files": ["COMMON.RPF/data/W_FOG.xml"] })];
        let st = State { mods, ..State::default() };
        let c = conflicts(&st, &|_| Ok(true), &[]).unwrap();
        assert_eq!(c["common.rpf/data/w_fog.xml"], vec![("a".to_string(), false), ("b".to_string(), false)]);
        let mods = vec![json!({ "name": "a", "files": ["common.rpf/data/tune/c.meta.lf"] }), json!({ "name": "b", "files": ["common.rpf/data/tune/c.meta"] })];
        let st = State { mods, ..State::default() };
        assert!(conflicts(&st, &|_| Ok(false), &[]).unwrap().is_empty());
        let c = conflicts(&st, &|f| Ok(f == "common.rpf/data/tune/c.meta"), &["lf".to_string()]).unwrap();
        assert_eq!(outcome(&c["common.rpf/data/tune/c.meta"]), "b's whole file replaces what the mods before it did");
        assert!(holds(&["COMMON.RPF".to_string()], "common.rpf") && !holds(&["common.rpf".to_string()], "data.rpf"));
        assert_eq!(target("data.rpf/UI/X.ZTD/TEX.PNG", &[]), "data.rpf/UI/X.ZTD");
    }

    /// A text table's JSON named as before the second extension table (`global.json`) and as now
    /// (`global.zldbmt.json`) is one entry: one conflict, in load order; two entries of one stem stay two.
    #[test]
    fn a_name_with_and_without_its_extension_is_one_entry() {
        let t = "data.rpf/data/lang/american_final.rpf/global";
        let mods = vec![json!({ "name": "a", "files": [format!("{t}.zldbmt.json")] }), json!({ "name": "b", "files": [format!("{t}.json")] }), json!({ "name": "c", "files": [format!("{t}.zldbmt.json")] })];
        let types = ["ztd", "zmap", "ztyp", "zldbmt"].map(String::from).to_vec();
        let st = State { mods, types: types.clone(), ..State::default() };
        let c = conflicts(&st, &|_| Ok(false), &[]).unwrap();
        assert_eq!(c.keys().collect::<Vec<_>>(), [&format!("{t}.zldbmt")]);
        assert_eq!(c[&format!("{t}.zldbmt")].iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(outcome(&c[&format!("{t}.zldbmt")]), "their edits merge; c wins where two change the same thing");
        let mods = vec![json!({ "name": "a", "files": ["a.rpf/m.zmap.xml"] }), json!({ "name": "b", "files": ["a.rpf/m.ztyp.xml"] })];
        assert!(conflicts(&State { mods, types: types.clone(), ..State::default() }, &|_| Ok(false), &[]).unwrap().is_empty());
        // an extension that is no entry type's names another entry (`c.meta.lf` is not `c.meta`)
        let mods = vec![json!({ "name": "a", "files": ["a.rpf/c.meta.lf"] }), json!({ "name": "b", "files": ["a.rpf/c.meta"] })];
        assert!(conflicts(&State { mods, types, ..State::default() }, &|_| Ok(false), &[]).unwrap().is_empty());
    }

    /// A synthetic game: appxmanifest.xml, a.rpf with hello.txt, b.rpf with a text table `lang`.
    pub(crate) fn game(ctx: &Ctx, dir: &Path) -> PathBuf {
        use crate::modpack::tests::archive;
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let g = dir.join("game");
        std::fs::create_dir_all(&g).unwrap();
        std::fs::write(g.join("appxmanifest.xml"), r#"<Package><Identity Name="x" Version="1.0.2.1" /></Package>"#).unwrap();
        archive(ctx, &g.join("a.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("hello.txt", None, b"hello".to_vec()), ("w.xml", None, b"<w/>".to_vec())]);
        archive(ctx, &g.join("b.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("lang", None, crate::texttable::tests::table())]);
        g
    }

    /// No command changes a mods folder from a PS5 folder: its archives are not for the game that reads that folder.
    #[test]
    fn a_ps5_folder_changes_no_mods_folder() {
        let d = std::env::temp_dir().join(format!("vicerpf-ps5-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let ctx = crate::modpack::tests::ctx();
        let (g, root) = (game(&ctx, &d), d.join("mods"));
        let m = a_mod(&d, "m1", &[("a.rpf/hello.txt", b"changed")]);
        install(&ctx, &g, &root, &m, false).unwrap();
        install(&ctx, &g, &root, &a_mod(&d, "m3", &[("a.rpf/w.xml", b"<x/>")]), false).unwrap();
        let before = snapshot(&root);
        assert!(!before.is_empty());
        std::fs::remove_file(g.join("appxmanifest.xml")).unwrap();
        std::fs::write(g.join("eboot.bin"), b"\x7FELF").unwrap();
        assert!(game_build(&g).unwrap().starts_with("ps5-"));
        let m2 = a_mod(&d, "m2", &[("a.rpf/w.xml", b"<v/>")]);
        for (what, r) in [
            ("redeploy", redeploy(&ctx, &g, &root).map(drop)),
            ("install", install(&ctx, &g, &root, &m2, true).map(drop)),
            ("uninstall", uninstall(&ctx, &g, &root, "m1").map(drop)),
            ("order", order(&ctx, &g, &root, "m1", 2).map(drop)),
            ("live", installed(&g, &root).map(drop)),
        ] {
            let e = format!("{:#}", r.unwrap_err());
            assert!(e.contains("is a PS5 folder"), "{what}: {e}");
            assert!(snapshot(&root) == before, "{what} changed the mods folder");
        }
        // nor makes one
        assert!(install(&ctx, &g, &d.join("other"), &m, true).is_err() && !d.join("other").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A mod folder `name` with `files` (path, contents) and its manifest.
    pub(crate) fn a_mod(dir: &Path, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let d = dir.join(format!("src-{name}"));
        for (p, b) in files {
            std::fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
            std::fs::write(d.join(p), b).unwrap();
        }
        let list: Vec<&str> = files.iter().map(|f| f.0).collect();
        write_json(&d.join(MANIFEST), &json!({ "name": name, "build": "1.0.2.1", "files": list })).unwrap();
        d
    }

    /// Every file under `d` and its bytes; the list of archives written in place without its write times,
    /// which a rebuild of the same bytes changes.
    pub fn snapshot(d: &Path) -> Vec<(String, Vec<u8>)> {
        let untimed = |b: Vec<u8>| String::from_utf8_lossy(&b).lines().map(|l| l.rsplit_once('\t').map_or(l, |x| x.0).to_string() + "\n").collect::<String>().into_bytes();
        crate::modpack::files(d).unwrap_or_default().into_iter().map(|(r, p)| {
            let b = std::fs::read(&p).unwrap();
            let b = if r.ends_with(crate::modpack::SIGNED) { untimed(b) } else { b };
            (r, b)
        }).collect()
    }

    /// Two car mods each add a name to the game's list of car files with a patch, a short one and a long one. The
    /// list has both after its own lines. Without one mod the other's is still there, without both the original is.
    #[test]
    fn two_car_mods_add_to_one_list() {
        use vicerpf_core::{hash::name64, rpf::{Archive, COL_LOC, COL_NAME}};
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-cars-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let stock = crate::pso::tests::texts();
        crate::modpack::tests::archive(&ctx, &g.join("a.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("cars.zmt", None, stock.clone()), ("hello.txt", None, b"hello".to_vec())]);
        let car = |name: &str, line: &str| {
            let p = serde_json::to_vec(&json!({ "patches": [{ "xpath": "/*/_0xBDA5F9F5", "add": format!("<Item>{line}</Item>") }] })).unwrap();
            a_mod(&dir, name, &[("a.rpf/cars.zmt.patch.json", &p)])
        };
        let (short, long) = (car("car1", "vrcar1/veh"), car("car2", "vrcar2/vehicleinfo"));
        let read = || {
            let a = Archive::open(&ctx.exe, &root.join("rpf").join("a.rpf")).unwrap();
            let e = a.entries.iter().find(|e| e.name == name64("cars.zmt")).unwrap();
            a.read(&ctx.exe, e).unwrap()
        };
        let lines = |d: &[u8]| -> Vec<String> {
            let x = crate::pso::to_xml(d, 0, &crate::psin::Dict(&|_| None)).unwrap().unwrap();
            let list = &x[x.find("<_0xBDA5F9F5 ").unwrap()..x.find("</_0xBDA5F9F5>").unwrap()];
            list.lines().filter_map(|l| Some(l.trim().strip_prefix("<Item>")?.strip_suffix("</Item>")?.to_string())).collect()
        };
        let own = ["base_game/vehicleinfo", "base/a", "other_pack/vehicleinfo", ""];
        assert_eq!(lines(&stock), own);
        let with = |more: &[&str]| own.iter().chain(more).map(|s| s.to_string()).collect::<Vec<_>>();
        for (first, last) in [("car1", "car2"), ("car2", "car1")] {
            let line = |m: &str| if m == "car1" { "vrcar1/veh" } else { "vrcar2/vehicleinfo" };
            for m in [first, last] {
                install(&ctx, &g, &root, if m == "car1" { &short } else { &long }, false).unwrap();
            }
            assert_eq!(lines(&read()), with(&[line(first), line(last)]));
            uninstall(&ctx, &g, &root, first).unwrap();
            assert_eq!(lines(&read()), with(&[line(last)]));
            uninstall(&ctx, &g, &root, last).unwrap();
            // the rebuilt archive is gone, so the game reads its own
            assert!(!root.join("rpf").join("a.rpf").exists());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two mods change one archive, each a file of its own that keeps its size, so the archive is written in place. Without
    /// the second one every file is as it was before it, and the list the mod loader reads has the size and write time of the
    /// archive that is there now.
    #[test]
    fn a_mod_that_shares_its_archive_leaves_nothing_behind() {
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        crate::modpack::tests::archive(&ctx, &g.join("a.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("one.txt", None, b"one".to_vec()), ("two.txt", None, b"two".to_vec())]);
        let a = root.join("rpf").join("a.rpf");
        let fits = || {
            let m = std::fs::metadata(&a).unwrap();
            let list = std::fs::read_to_string(root.join("rpf").join(modpack::SIGNED)).unwrap();
            assert_eq!(list, format!("a.rpf\t{}\t{}\n", m.len(), modpack::filetime(&m).unwrap()));
        };
        install(&ctx, &g, &root, &a_mod(&dir, "m1", &[("a.rpf/one.txt", b"ONE")]), false).unwrap();
        fits();
        let was = snapshot(&root);
        install(&ctx, &g, &root, &a_mod(&dir, "m2", &[("a.rpf/two.txt", b"TWO")]), false).unwrap();
        fits();
        assert!(snapshot(&root) != was);
        uninstall(&ctx, &g, &root, "m2").unwrap();
        assert!(snapshot(&root) == was);
        fits();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Files that two mods add to an archive go in between its own by their joaat, where the game's search finds them.
    #[test]
    fn an_install_keeps_the_table_in_the_order_the_game_searches() {
        use vicerpf_core::{rpf::{Archive, COL_HASH32, COL_LOC, COL_NAME}, write};
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-installorder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let start = dir.join("start.rpf");
        write::empty_archive(&start, &[(COL_LOC, 24), (COL_NAME, 8), (COL_HASH32, 4)]);
        let stock = ["one.txt", "two.txt", "three.txt"].map(|n| {
            let (name, ty, hash32) = write::naming(&ctx.exe, n);
            write::Change { virt: None, name, hash32, ty, bytes: n.into(), raw: false }
        });
        write::rebuild(&ctx.exe, &Archive::open(&ctx.exe, &start).unwrap(), stock.into(), &mut std::fs::File::create(g.join("c.rpf")).unwrap()).unwrap();
        let root = dir.join("mods");
        let files = |names: [&'static str; 4]| names.map(|n| (n, n.as_bytes()));
        install(&ctx, &g, &root, &a_mod(&dir, "m1", &files(["c.rpf/a.txt", "c.rpf/b.txt", "c.rpf/c.txt", "c.rpf/d.txt"])), false).unwrap();
        install(&ctx, &g, &root, &a_mod(&dir, "m2", &files(["c.rpf/e.txt", "c.rpf/f.txt", "c.rpf/g.txt", "c.rpf/h.txt"])), false).unwrap();
        let a = Archive::open(&ctx.exe, &root.join("rpf").join("c.rpf")).unwrap();
        let joaats: Vec<u32> = a.entries.iter().map(|e| e.hash32.unwrap()).collect();
        assert!(joaats.len() == 11 && joaats.is_sorted(), "{joaats:08x?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An install whose second archive fails changes nothing (no archive put in place, the mod not listed,
    /// no package), so the next install works; an uninstall that cannot rebuild the others changes nothing;
    /// what a stopped command left is removed by the next one; a name Windows folds into an installed
    /// one is refused; the load order a manifest asks for is given.
    #[test]
    fn an_install_is_all_or_nothing() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-allornothing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        install(&ctx, &g, &root, &a_mod(&dir, "m1", &[("a.rpf/hello.txt", b"from m1")]), false).unwrap();
        let before = snapshot(&root);
        assert_eq!(before.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["rpf/a.rpf", "vicerpf/lock", "vicerpf/mods.json", "vicerpf/packages/m1/a.rpf/hello.txt", "vicerpf/packages/m1/vicerpf-mod.json"]);
        let bad = a_mod(&dir, "m2", &[("a.rpf/hello.txt", b"from m2"), ("b.rpf/lang.json", b"{ not json")]);
        let gone = dir.join("gone.zip");
        assert_eq!(install(&ctx, &g, &root, &gone, false).unwrap_err().to_string(), format!("there is no {}", gone.display()));
        let e = install(&ctx, &g, &root, &bad, false).unwrap_err();
        assert!(e.is::<NotBuilt>(), "{e:#}");
        assert_eq!(snapshot(&root), before);
        // into a mods folder that was not there: still not there
        let fresh = dir.join("fresh");
        assert!(install(&ctx, &g, &fresh, &bad, false).is_err());
        assert!(!fresh.exists());
        // a stopped command's leftovers go at the next one
        std::fs::write(root.join("rpf").join("b.rpf.1-0.partial"), b"half").unwrap();
        std::fs::create_dir_all(root.join("vicerpf").join("packages").join("ghost")).unwrap();
        list(false, &root, None, &[]).unwrap();
        assert_eq!(snapshot(&root), before);
        assert!(!root.join("vicerpf").join("packages").join("ghost").exists());
        // a case variant of an installed name
        let e = install(&ctx, &g, &root, &a_mod(&dir, "M1", &[("a.rpf/hello.txt", b"x")]), false).unwrap_err();
        assert!(format!("{e:#}").contains("Windows does not tell"), "{e:#}");
        // asked for first in the load order
        let first = a_mod(&dir, "m0", &[("b.rpf/lang.json", br#"{"0x7C407083": "Edit"}"#)]);
        let mut m = read_json(&first.join(MANIFEST)).unwrap();
        m["order"] = json!(1);
        write_json(&first.join(MANIFEST), &m).unwrap();
        let a_rpf = root.join("rpf").join("a.rpf");
        let when = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        let a_was = when(&a_rpf);
        install(&ctx, &g, &root, &first, false).unwrap();
        let st = State::load(&root).unwrap();
        assert_eq!(st.mods.iter().map(State::name).collect::<Vec<_>>(), ["m0", "m1"]);
        assert_eq!(st.deployed, ["a.rpf", "b.rpf"]);
        // a mod that goes into b.rpf alone leaves the a.rpf m1 made as it was
        assert_eq!(when(&a_rpf), a_was, "a.rpf was rebuilt for a mod of b.rpf");
        // a rebuild that fails changes nothing (redeploy rebuilds every archive)
        let pkg = root.join("vicerpf").join("packages").join("m0").join("b.rpf").join("lang.json");
        std::fs::write(&pkg, b"{ broken").unwrap();
        let now = snapshot(&root);
        assert!(redeploy(&ctx, &g, &root).is_err());
        assert_eq!(snapshot(&root), now);
        // an uninstall rebuilds only the archives of the mod it removes: not b.rpf, which m0's broken file goes into
        let b_rpf = root.join("rpf").join("b.rpf");
        let b_was = (when(&b_rpf), std::fs::read(&b_rpf).unwrap());
        uninstall(&ctx, &g, &root, "m1").unwrap();
        assert!(!a_rpf.exists());
        assert_eq!((when(&b_rpf), std::fs::read(&b_rpf).unwrap()), b_was);
        assert_eq!(State::load(&root).unwrap().deployed, ["b.rpf"]);
        std::fs::write(&pkg, br#"{"0x7C407083": "Edit"}"#).unwrap();
        uninstall(&ctx, &g, &root, "m0").unwrap();
        assert!(!root.exists() || snapshot(&root).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A failure after the first archive is in place puts it back: the second archive's place is taken (a
    /// folder, as a file the game holds open refuses), or the mod's name is too long for its package
    /// folder. A command stopped between putting the archives in place and saving the list is undone by the
    /// next one, `mod list` too.
    #[test]
    fn a_change_that_fails_or_stops_half_way_is_undone() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        install(&ctx, &g, &root, &a_mod(&dir, "m1", &[("a.rpf/hello.txt", b"from m1")]), false).unwrap();
        let before = snapshot(&root);
        std::fs::create_dir_all(root.join("rpf").join("b.rpf")).unwrap();
        std::fs::write(root.join("rpf").join("b.rpf").join("x"), b"x").unwrap();
        let both = [("a.rpf/hello.txt", &b"from m2"[..]), ("b.rpf/lang.json", br#"{"0x7C407083": "Edit"}"#)];
        let e = install(&ctx, &g, &root, &a_mod(&dir, "m2", &both), false).unwrap_err();
        assert!(e.is::<NotBuilt>(), "{e:#}");
        std::fs::remove_dir_all(root.join("rpf").join("b.rpf")).unwrap();
        assert_eq!(snapshot(&root), before);
        let long = a_mod(&dir, "long", &[("a.rpf/hello.txt", b"long")]);
        let mut m = read_json(&long.join(MANIFEST)).unwrap();
        m["name"] = json!("n".repeat(256));
        write_json(&long.join(MANIFEST), &m).unwrap();
        assert!(install(&ctx, &g, &root, &long, false).is_err());
        assert_eq!(snapshot(&root), before);
        // stopped after m2's archives were put in place and its package copied in, before the list was saved
        install(&ctx, &g, &root, &a_mod(&dir, "m2", &both), false).unwrap();
        let after = snapshot(&root);
        let mut st = State::load(&root).unwrap();
        st.mods.retain(|m| State::name(m) == "m1");
        st.deployed = vec!["a.rpf".into()];
        st.undo = vec![("a.rpf".into(), true), ("b.rpf".into(), false)];
        st.save().unwrap();
        let rpf = root.join("rpf");
        std::fs::write(modpack::aside(&rpf.join("a.rpf")), &before.iter().find(|f| f.0 == "rpf/a.rpf").unwrap().1).unwrap();
        list(false, &root, None, &[]).unwrap();
        assert_eq!(snapshot(&root), before);
        // the same with an upgrade of m1 stopped between its package's two renames
        let pkg = root.join("vicerpf").join("packages");
        std::fs::rename(pkg.join("m1"), pkg.join("m1~old")).unwrap();
        let mut st = State::load(&root).unwrap();
        st.undo = vec![("a.rpf".into(), true)];
        st.save().unwrap();
        list(false, &root, None, &[]).unwrap();
        assert_eq!(snapshot(&root), before);
        // stopped between the two renames, by another process: the archive goes back
        let mut st = State::load(&root).unwrap();
        st.undo = vec![("a.rpf".into(), true)];
        st.save().unwrap();
        std::fs::rename(rpf.join("a.rpf"), rpf.join("a.rpf.vicerpf-1.old")).unwrap();
        list(false, &root, None, &[]).unwrap();
        assert_eq!(snapshot(&root), before);
        // kept: what the change kept aside goes, and a file of the person's own called .old does not
        std::fs::write(modpack::aside(&rpf.join("a.rpf")), b"old").unwrap();
        std::fs::write(rpf.join("a.rpf.old"), b"mine").unwrap();
        install(&ctx, &g, &root, &a_mod(&dir, "m2", &both), false).unwrap();
        assert_eq!(std::fs::read(rpf.join("a.rpf.old")).unwrap(), b"mine");
        // `mod live` leaves it too
        let live = a_mod(&dir, "l", &[("a.rpf/hello.txt", b"live")]);
        let files = modpack::mod_files(&live, &mut Vec::new()).unwrap();
        pack_live(&lock(&root).unwrap(), &ctx, &g, &root, &live, files, &rpf, &[]).unwrap();
        assert_eq!(std::fs::read(rpf.join("a.rpf.old")).unwrap(), b"mine");
        redeploy(&ctx, &g, &root).unwrap();
        // the archive missing and only that one there: said, and left
        std::fs::remove_file(rpf.join("a.rpf")).unwrap();
        let mut st = State::load(&root).unwrap();
        st.undo = vec![("a.rpf".into(), true)];
        st.save().unwrap();
        SAID.take();
        list(false, &root, None, &[]).unwrap();
        assert_eq!(SAID.take().iter().filter(|s| s.contains("a.rpf.old") && s.contains("was not there")).count(), 1);
        redeploy(&ctx, &g, &root).unwrap();
        std::fs::remove_file(rpf.join("a.rpf.old")).unwrap();
        let archives = |s: Vec<(String, Vec<u8>)>| s.into_iter().filter(|f| f.0.starts_with("rpf/")).collect::<Vec<_>>();
        assert_eq!(archives(snapshot(&root)), archives(after));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An upgrade's old copy that could not be removed stops the next change before it starts, rather
    /// than being put back over the package when that change fails.
    #[cfg(windows)]
    #[test]
    fn a_stale_old_copy_stops_the_next_change() {
        use std::os::windows::fs::OpenOptionsExt;
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-staleold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        install(&ctx, &g, &root, &a_mod(&dir, "m1", &[("a.rpf/hello.txt", b"from m1")]), false).unwrap();
        let before = snapshot(&root);
        let old = root.join("vicerpf").join("packages").join("m1~old");
        std::fs::create_dir_all(&old).unwrap();
        // held without sharing: tidy cannot remove it
        let held = std::fs::OpenOptions::new().create(true).truncate(false).write(true).share_mode(0).open(old.join("x")).unwrap();
        let e = install(&ctx, &g, &root, &a_mod(&dir, "m1", &[("a.rpf/hello.txt", b"m1 again")]), false).unwrap_err();
        assert!(format!("{e:#}").contains("left from an earlier upgrade"), "{e:#}");
        drop(held);
        let _ = std::fs::remove_dir_all(&old);
        assert_eq!(snapshot(&root), before);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Puts `bytes` back as the archive `rel` in the mods folder and lists it, as a change does that could
    /// not remove it.
    pub(crate) fn leave(root: &Path, rel: &str, bytes: &[u8]) {
        leave_unknown(root, rel, bytes);
        let m = std::fs::metadata(root.join("rpf").join(rel)).unwrap();
        let time = m.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64 / 100 + 116_444_736_000_000_000;
        let list = root.join("vicerpf").join("mods.json");
        let mut v = read_json(&list).unwrap();
        let mut left = v["left"].as_array().cloned().unwrap_or_default();
        left.push(json!([rel, m.len(), time]));
        v["left"] = json!(left);
        write_json(&list, &v).unwrap();
    }

    /// `leave` as vicerpf 0.9.9 lists it: without the archive's size and write time.
    fn leave_unknown(root: &Path, rel: &str, bytes: &[u8]) {
        std::fs::create_dir_all(root.join("rpf")).unwrap();
        std::fs::create_dir_all(root.join("vicerpf")).unwrap();
        std::fs::write(root.join("rpf").join(rel), bytes).unwrap();
        let mut st = State::load(root).unwrap();
        st.deployed.push(rel.to_string());
        st.deployed.sort();
        st.built_for = "1.0.2.1".to_string();
        st.save().unwrap();
    }

    /// An archive no installed mod goes into any more, left because it was open: the next change removes
    /// it whatever archives that change is about, and rebuilds nothing for it.
    #[test]
    fn a_leftover_archive_goes_with_the_next_change() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-unused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        std::fs::copy(g.join("a.rpf"), g.join("c.rpf")).unwrap();
        let root = dir.join("mods");
        let (a, b) = (root.join("rpf").join("a.rpf"), root.join("rpf").join("b.rpf"));
        let edit: &[(&str, &[u8])] = &[("b.rpf/lang.json", br#"{"0x7C407083": "Edit"}"#)];
        install(&ctx, &g, &root, &a_mod(&dir, "m1", &[("a.rpf/hello.txt", b"from m1")]), false).unwrap();
        let left = std::fs::read(&a).unwrap();
        install(&ctx, &g, &root, &a_mod(&dir, "m2", edit), false).unwrap();
        install(&ctx, &g, &root, &a_mod(&dir, "m3", edit), false).unwrap();
        uninstall(&ctx, &g, &root, "m1").unwrap();
        assert!(!a.exists());
        let mut wrong = Vec::new();
        let mut gone = |what: &str, deployed: &[&str]| {
            let st = State::load(&root).unwrap();
            if a.exists() || st.deployed != deployed {
                wrong.push(format!("{what}: a.rpf there: {}, listed: {:?}", a.exists(), st.deployed));
            }
        };
        leave(&root, "a.rpf", &left);
        install(&ctx, &g, &root, &a_mod(&dir, "m4", edit), false).unwrap();
        gone("install", &["b.rpf"]);
        assert_eq!(leftover_note(&root).unwrap(), None);
        let _ = std::fs::remove_file(&a);
        leave(&root, "a.rpf", &left);
        let note = leftover_note(&root).unwrap().unwrap();
        assert!(note.contains(&a.display().to_string()) && !note.contains("b.rpf") && note.contains("Close the game"), "{note}");
        uninstall(&ctx, &g, &root, "m4").unwrap();
        gone("uninstall", &["b.rpf"]);
        leave(&root, "a.rpf", &left);
        order(&ctx, &g, &root, "m3", 1).unwrap();
        gone("order", &["b.rpf"]);
        leave(&root, "a.rpf", &left);
        redeploy(&ctx, &g, &root).unwrap();
        gone("redeploy", &["b.rpf"]);
        // b.rpf is not rebuilt for it, nor when the leftover was deleted by hand
        let when = || std::fs::metadata(&b).unwrap().modified().unwrap();
        let was = when();
        leave(&root, "a.rpf", &left);
        install(&ctx, &g, &root, &a_mod(&dir, "m5", &[("c.rpf/hello.txt", b"from m5")]), false).unwrap();
        gone("install into another archive", &["b.rpf", "c.rpf"]);
        let kept = when() == was;
        leave(&root, "a.rpf", &left);
        std::fs::remove_file(&a).unwrap();
        uninstall(&ctx, &g, &root, "m5").unwrap();
        gone("uninstall, the leftover deleted by hand", &["b.rpf"]);
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert!(kept, "b.rpf was rebuilt for a leftover");
        assert_eq!(when(), was, "b.rpf was rebuilt for a leftover deleted by hand");
        // with no mod left, redeploy removes it and leaves no trace
        uninstall(&ctx, &g, &root, "m2").unwrap();
        uninstall(&ctx, &g, &root, "m3").unwrap();
        leave(&root, "a.rpf", &left);
        redeploy(&ctx, &g, &root).unwrap();
        assert_eq!(snapshot(&root), []);
        let _ = std::fs::remove_dir_all(dir);
    }

    const EDIT: &[(&str, &[u8])] = &[("b.rpf/lang.json", br#"{"0x7C407083": "Edit"}"#)];

    /// The player deleted a leftover archive and put a file of their own there: no change touches it, and the first one says so.
    #[test]
    fn a_file_put_in_place_of_a_leftover_stays() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-ownfile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let a = root.join("rpf").join("a.rpf");
        let own = b"the player's own archive";
        for m in ["m1", "m2"] {
            install(&ctx, &g, &root, &a_mod(&dir, m, EDIT), false).unwrap();
        }
        let m3 = a_mod(&dir, "m3", EDIT);
        type Change<'a> = (&'a str, Box<dyn Fn() -> Option<Vec<String>> + 'a>);
        let changes: [Change; 4] = [
            ("install", Box::new(|| Some(install(&ctx, &g, &root, &m3, false).unwrap().notes))),
            ("order", Box::new(|| Some(order(&ctx, &g, &root, "m3", 1).unwrap()))),
            ("uninstall", Box::new(|| Some(uninstall(&ctx, &g, &root, "m3").unwrap()))),
            // it says so on stderr only
            ("redeploy", Box::new(|| redeploy(&ctx, &g, &root).map(|_| None).unwrap())),
        ];
        let mut wrong = Vec::new();
        for (what, change) in &changes {
            leave(&root, "a.rpf", b"what vicerpf could not remove");
            std::fs::remove_file(&a).unwrap();
            std::fs::write(&a, own).unwrap();
            if let Some(n) = leftover_note(&root).unwrap() {
                wrong.push(format!("{what}: named before it: {n}"));
            }
            let said = change();
            if std::fs::read(&a).ok().as_deref() != Some(&own[..]) {
                wrong.push(format!("{what}: the player's file is gone"));
            }
            if said.is_some_and(|n| n.iter().filter(|n| n.contains("a.rpf") && n.contains("left alone because it changed")).count() != 1) {
                wrong.push(format!("{what}: not said"));
            }
            let listed = State::load(&root).unwrap().deployed;
            if listed != ["b.rpf"] {
                wrong.push(format!("{what}: listed {listed:?}"));
            }
            // said once
            if order(&ctx, &g, &root, "m1", 1).unwrap().iter().any(|n| n.contains("a.rpf")) || !a.is_file() {
                wrong.push(format!("{what}: the change after it"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    const OWN: &[u8] = b"the player's own archive";
    const INTO_A: &[(&str, &[u8])] = &[("a.rpf/hello.txt", b"from a mod")];

    /// What is wrong after a change that wrote a.rpf over the player's own: that has to be a.rpf.kept, and `said` once.
    fn kept_wrong(what: &str, root: &Path, said: Option<&[String]>) -> Vec<String> {
        let rpf = root.join("rpf");
        let (a, kept) = (std::fs::read(rpf.join("a.rpf")).unwrap_or_default(), rpf.join("a.rpf.kept"));
        let mut wrong = Vec::new();
        if a == OWN || a.is_empty() {
            wrong.push(format!("{what}: the mod's archive is not in place"));
        }
        if std::fs::read(&kept).ok().as_deref() != Some(OWN) {
            wrong.push(format!("{what}: the player's file is gone"));
        }
        if said.is_some_and(|n| n.iter().filter(|n| n.contains(&format!("kept as {}.", kept.display()))).count() != 1) {
            wrong.push(format!("{what}: not said once: {said:?}"));
        }
        let st = State::load(root).unwrap();
        if !holds(&st.deployed, "a.rpf") || !st.undo.is_empty() || !st.moved.is_empty() {
            wrong.push(format!("{what}: listed {:?} {:?} {:?}", st.deployed, st.undo, st.moved));
        }
        wrong
    }

    /// A file of the player's own where a mod's archive goes is kept under another name and named, whatever the change and
    /// however it got there; uninstalling the mods leaves it.
    #[test]
    fn an_archive_of_the_players_own_is_kept() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-keepown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let v1 = a_mod(&dir.join("v1"), "m1", EDIT);
        let v2 = a_mod(&dir.join("v2"), "m1", &[INTO_A[0], EDIT[0]]);
        let m2 = a_mod(&dir, "m2", INTO_A);
        let mut wrong = Vec::new();
        for how in ["never listed", "changed", "unknown"] {
            for change in ["install", "update", "order", "redeploy"] {
                // no mod uses a leftover, so these two never write one
                if how != "never listed" && matches!(change, "order" | "redeploy") {
                    continue;
                }
                let what = format!("{how}, {change}");
                let root = dir.join(what.replace(", ", "-"));
                let a = root.join("rpf").join("a.rpf");
                install(&ctx, &g, &root, &v1, false).unwrap();
                match how {
                    "changed" => {
                        leave(&root, "a.rpf", b"what vicerpf could not remove");
                        std::fs::write(&a, OWN).unwrap();
                    }
                    "unknown" => leave_unknown(&root, "a.rpf", OWN),
                    _ => std::fs::write(&a, OWN).unwrap(),
                }
                if matches!(change, "order" | "redeploy") {
                    // a list that lost the archive, and the player's file in its place
                    std::fs::remove_file(&a).unwrap();
                    install(&ctx, &g, &root, &m2, false).unwrap();
                    let mut st = State::load(&root).unwrap();
                    st.deployed.retain(|d| d != "a.rpf");
                    st.save().unwrap();
                    std::fs::write(&a, OWN).unwrap();
                }
                let said = match change {
                    "install" => Some(install(&ctx, &g, &root, &m2, false).unwrap().notes),
                    "update" => Some(install(&ctx, &g, &root, &v2, false).unwrap().notes),
                    "order" => Some(order(&ctx, &g, &root, "m2", 1).unwrap()),
                    // it says so on stderr only
                    _ => redeploy(&ctx, &g, &root).map(|_| None).unwrap(),
                };
                wrong.extend(kept_wrong(&what, &root, said.as_deref()));
                for m in ["m2", "m1"] {
                    if State::load(&root).unwrap().position(m).is_some() {
                        uninstall(&ctx, &g, &root, m).unwrap();
                    }
                }
                let there = snapshot(&root);
                if there != [("rpf/a.rpf.kept".to_string(), OWN.to_vec())] {
                    wrong.push(format!("{what}: after the uninstall {:?}", there.iter().map(|f| &f.0).collect::<Vec<_>>()));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A kept file is never written over: the next one gets a number.
    #[test]
    fn a_kept_archive_is_not_written_over() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-kepttwice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let rpf = root.join("rpf");
        std::fs::create_dir_all(&rpf).unwrap();
        std::fs::write(rpf.join("a.rpf.kept"), b"first").unwrap();
        std::fs::write(rpf.join("a.rpf.kept-2"), b"second").unwrap();
        std::fs::write(rpf.join("a.rpf"), OWN).unwrap();
        let said = install(&ctx, &g, &root, &a_mod(&dir, "m1", INTO_A), false).unwrap().notes;
        let read = |n: &str| std::fs::read(rpf.join(n)).unwrap_or_default();
        assert_eq!((read("a.rpf.kept"), read("a.rpf.kept-2"), read("a.rpf.kept-3")), (b"first".to_vec(), b"second".to_vec(), OWN.to_vec()));
        assert!(said.iter().any(|n| n.contains(&format!("kept as {}.", rpf.join("a.rpf.kept-3").display()))), "{said:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A change that fails, or that was stopped at any point, gives the player's own archive its name back.
    #[test]
    fn a_kept_archive_goes_back_when_the_change_does_not_finish() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-keptback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let rpf = root.join("rpf");
        std::fs::copy(g.join("b.rpf"), g.join("c.rpf")).unwrap();
        install(&ctx, &g, &root, &a_mod(&dir, "m1", &[("c.rpf/lang.json", EDIT[0].1)]), false).unwrap();
        std::fs::write(rpf.join("a.rpf"), OWN).unwrap();
        let before = snapshot(&root);
        // b.rpf cannot be put in place, after a.rpf was
        std::fs::create_dir_all(rpf.join("b.rpf")).unwrap();
        std::fs::write(rpf.join("b.rpf").join("x"), b"x").unwrap();
        let e = install(&ctx, &g, &root, &a_mod(&dir, "m2", &[INTO_A[0], EDIT[0]]), false).unwrap_err();
        assert!(e.is::<NotBuilt>(), "{e:#}");
        std::fs::remove_dir_all(rpf.join("b.rpf")).unwrap();
        assert_eq!(snapshot(&root), before);
        // stopped before the file was moved, after it, and after the mods' archive was put in place
        for (what, moved, written) in [("before", false, false), ("moved", true, false), ("written", true, true)] {
            let mut st = State::load(&root).unwrap();
            st.undo = vec![("a.rpf".into(), true)];
            st.moved = vec![("a.rpf".into(), "a.rpf.kept".into())];
            st.save().unwrap();
            if moved {
                std::fs::rename(rpf.join("a.rpf"), rpf.join("a.rpf.kept")).unwrap();
            }
            if written {
                std::fs::write(rpf.join("a.rpf"), b"the mods' archive").unwrap();
            }
            list(false, &root, None, &[]).unwrap();
            assert_eq!(snapshot(&root), before, "{what}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// vicerpf's own archives are written again with no copy: one the mods use, a leftover that is still the same file, and
    /// what a stopped `mod live` wrote.
    #[test]
    fn an_archive_of_vicerpf_is_not_kept() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-notkept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let into_a = a_mod(&dir, "m1", INTO_A);
        for what in ["used", "leftover", "live"] {
            let root = dir.join(what);
            match what {
                "used" => drop(install(&ctx, &g, &root, &a_mod(&dir, "m2", INTO_A), false).unwrap()),
                "leftover" => leave(&root, "a.rpf", b"left"),
                _ => {
                    leave(&root, "a.rpf", b"left");
                    std::fs::write(root.join("rpf").join("a.rpf"), b"what live wrote").unwrap();
                    track(&lock(&root).unwrap(), &root, &g, &dir, &["a.rpf".to_string()], &Small::default()).unwrap();
                }
            }
            let mut said = install(&ctx, &g, &root, &into_a, false).unwrap().notes;
            said.extend(order(&ctx, &g, &root, "m1", 1).unwrap());
            redeploy(&ctx, &g, &root).unwrap();
            assert!(!said.iter().any(|n| n.contains("kept as")), "{what}: {said:?}");
            let files: Vec<String> = snapshot(&root).into_iter().map(|f| f.0).filter(|f| f.starts_with("rpf/")).collect();
            assert_eq!(files, ["rpf/a.rpf"], "{what}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A stopped `mod live` wrote b.rpf only: the player's file where vicerpf 0.9.9 left an a.rpf is kept, b.rpf is live's
    /// own and goes. A list from before the names were saved keeps the file too, and no change deletes it.
    #[test]
    fn a_stopped_live_does_not_claim_the_players_archive() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-liveclaim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        std::fs::copy(g.join("b.rpf"), g.join("c.rpf")).unwrap();
        let (into_a, into_c) = (a_mod(&dir, "m1", INTO_A), a_mod(&dir, "m2", &[("c.rpf/lang.json", EDIT[0].1)]));
        let mut wrong = Vec::new();
        for old in [false, true] {
            let root = dir.join(if old { "old" } else { "new" });
            let rpf = root.join("rpf");
            leave_unknown(&root, "a.rpf", OWN);
            std::fs::write(rpf.join("b.rpf"), b"what live wrote").unwrap();
            track(&lock(&root).unwrap(), &root, &g, &dir, &["b.rpf".to_string()], &Small::default()).unwrap();
            if old {
                let list = root.join("vicerpf").join("mods.json");
                let mut v = read_json(&list).unwrap();
                assert!(v["live"].is_string());
                v.as_object_mut().unwrap().retain(|k, _| k != "live_wrote" && k != "packing");
                write_json(&list, &v).unwrap();
                install(&ctx, &g, &root, &into_c, false).unwrap();
                if std::fs::read(rpf.join("a.rpf")).ok().as_deref() != Some(OWN) {
                    wrong.push("old: a change about c.rpf took the player's file".to_string());
                }
            }
            let said = install(&ctx, &g, &root, &into_a, false).unwrap().notes;
            wrong.extend(kept_wrong(if old { "old" } else { "new" }, &root, Some(&said)));
            if rpf.join("b.rpf.kept").exists() || (!old && rpf.join("b.rpf").exists()) {
                wrong.push(format!("old {old}: live's own archive is still there"));
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `mod live` stopped between putting its archive in place and listing it: that is still its own, not the player's. A
    /// name it saved but never wrote claims nothing.
    #[test]
    fn a_live_stopped_while_it_writes_knows_its_own_archive() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-livestop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let into_a = a_mod(&dir, "m1", INTO_A);
        let mut wrong = Vec::new();
        for (what, placed, own) in [("placed", true, false), ("not placed", false, false), ("not placed, the player's own there", false, true)] {
            let root = dir.join(what);
            let rpf = root.join("rpf");
            std::fs::create_dir_all(root.join("vicerpf")).unwrap();
            let files = vec![("a.rpf/hello.txt".to_string(), into_a.join("a.rpf").join("hello.txt"))];
            let built = crate::modpack::build(&ctx, &g, files, &rpf, true, crate::modpack::Dest::Mods(&root)).unwrap();
            assert_eq!(built.len(), 1);
            packing(&lock(&root).unwrap(), &root, &g, &dir, &built, &[], &Small::default()).unwrap();
            if placed {
                crate::modpack::commit(&ctx, built).unwrap();
            }
            if own {
                std::fs::write(rpf.join("a.rpf"), OWN).unwrap();
            }
            let st = State::load(&root).unwrap();
            if (st.live.is_some(), holds(&st.deployed, "a.rpf"), live_size(&st, "a.rpf").is_some()) != (placed, placed, placed) {
                wrong.push(format!("{what}: listed {:?} {:?} {:?}", st.live, st.deployed, st.live_wrote));
            }
            let said = install(&ctx, &g, &root, &into_a, false).unwrap().notes;
            if own {
                wrong.extend(kept_wrong(what, &root, Some(&said)));
            } else if said.iter().any(|n| n.contains("kept as")) || rpf.join("a.rpf.kept").exists() {
                wrong.push(format!("{what}: live's own archive was kept: {said:?}"));
            }
            uninstall(&ctx, &g, &root, "m1").unwrap();
            if rpf.join("a.rpf").exists() {
                wrong.push(format!("{what}: a.rpf stays after the uninstall"));
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The player's own file in place of an archive that a stopped `mod live` wrote stays, whatever comes next, and it is said.
    #[test]
    fn a_file_put_where_live_wrote_stays() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-livegone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let (m0, into_a, into_b) = (a_mod(&dir, "m0", INTO_A), a_mod(&dir, "m1", INTO_A), a_mod(&dir, "m2", EDIT));
        let mut wrong = Vec::new();
        for what in ["install", "uninstall", "order", "redeploy", "install into it", "uninstall of a mod in it", "names only, install", "names only, install into it"] {
            let root = dir.join(what);
            let b = root.join("rpf").join("b.rpf");
            install(&ctx, &g, &root, &m0, false).unwrap();
            if what == "order" {
                install(&ctx, &g, &root, &into_a, false).unwrap();
            }
            if what == "uninstall of a mod in it" {
                install(&ctx, &g, &root, &into_b, false).unwrap();
            }
            std::fs::write(&b, b"live's archive, longer than the player's").unwrap();
            track(&lock(&root).unwrap(), &root, &g, &dir, &["b.rpf".to_string()], &Small::default()).unwrap();
            std::fs::write(&b, OWN).unwrap();
            let names_only = what.starts_with("names only");
            if names_only {
                let list = root.join("vicerpf").join("mods.json");
                let mut v = read_json(&list).unwrap();
                v["live_wrote"] = json!(["b.rpf"]);
                write_json(&list, &v).unwrap();
            }
            super::list(false, &root, None, &[]).unwrap();
            if std::fs::read(&b).unwrap() != OWN {
                wrong.push(format!("{what}: gone after mod list"));
            }
            SAID.take();
            match what {
                "uninstall" => uninstall(&ctx, &g, &root, "m0").map(drop).unwrap(),
                "uninstall of a mod in it" => uninstall(&ctx, &g, &root, "m2").map(drop).unwrap(),
                "order" => order(&ctx, &g, &root, "m1", 1).map(drop).unwrap(),
                "redeploy" => redeploy(&ctx, &g, &root).map(drop).unwrap(),
                w if w.ends_with("into it") => install(&ctx, &g, &root, &into_b, false).map(drop).unwrap(),
                _ => install(&ctx, &g, &root, &into_a, false).map(drop).unwrap(),
            }
            let mut said = SAID.take();
            // a list with names only does not tell: the text for that is the leftover's
            said.extend(leftover_note(&root).unwrap());
            let into = what.ends_with("into it");
            let kept = if into { b.with_extension("rpf.kept") } else { b.clone() };
            if std::fs::read(&kept).ok().as_deref() != Some(OWN) {
                wrong.push(format!("{what}: the player's file is gone"));
            }
            let word = if into { "kept as" } else if names_only { "move it out" } else { "left alone" };
            if said.iter().filter(|n| n.contains("b.rpf") && n.contains(word)).count() != 1 {
                wrong.push(format!("{what}: not said once: {said:?}"));
            }
            if holds(&State::load(&root).unwrap().deployed, "b.rpf") != (into || names_only) {
                wrong.push(format!("{what}: the list is wrong"));
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `mod live` stopped while it puts its archives in place: a file it moved aside goes back when nothing took its place.
    /// Where live's archive is in place, the player's own is kept under another name and said, and vicerpf's own goes.
    #[test]
    fn a_live_stopped_while_it_replaces_a_file_loses_none() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-liveaside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let m1 = a_mod(&dir, "m1", INTO_A);
        let mut wrong = Vec::new();
        for (what, placed, own) in [("own, not placed", false, true), ("own, placed", true, true), ("the mod's, not placed", false, false), ("the mod's, placed", true, false)] {
            let root = dir.join(what);
            let rpf = root.join("rpf");
            let a = rpf.join("a.rpf");
            if own {
                std::fs::create_dir_all(&rpf).unwrap();
                std::fs::create_dir_all(root.join("vicerpf")).unwrap();
                std::fs::write(&a, OWN).unwrap();
            } else {
                install(&ctx, &g, &root, &m1, false).unwrap();
            }
            let before = std::fs::read(&a).unwrap();
            let files = vec![("a.rpf/hello.txt".to_string(), m1.join("a.rpf").join("hello.txt"))];
            let built = crate::modpack::build(&ctx, &g, files, &rpf, true, crate::modpack::Dest::Mods(&root)).unwrap();
            packing(&lock(&root).unwrap(), &root, &g, &dir, &built, &[], &Small::default()).unwrap();
            if placed {
                crate::modpack::commit(&ctx, built).unwrap();
            } else {
                std::fs::rename(&a, crate::modpack::aside(&a)).unwrap();
            }
            SAID.take();
            super::list(false, &root, None, &[]).unwrap();
            let said = SAID.take();
            let kept = rpf.join("a.rpf.kept");
            if !placed && std::fs::read(&a).ok().as_ref() != Some(&before) {
                wrong.push(format!("{what}: the file did not go back"));
            }
            if placed && own && std::fs::read(&kept).ok().as_deref() != Some(OWN) {
                wrong.push(format!("{what}: the player's file is gone"));
            }
            if kept.exists() != (placed && own) || said.iter().filter(|n| n.contains(&format!("Your own a.rpf was kept as {}.", kept.display()))).count() != usize::from(placed && own) {
                wrong.push(format!("{what}: kept {}, said {said:?}", kept.exists()));
            }
            let st = State::load(&root).unwrap();
            if crate::modpack::aside(&a).exists() || st.packing.is_some() || st.live.is_some() != placed || live_size(&st, "a.rpf").is_some() != placed {
                wrong.push(format!("{what}: after it {:?} {:?}", st.live, st.live_wrote));
            }
        }
        // a list without the word on the file: it may be the player's
        let root = dir.join("own, placed, no word");
        let a = root.join("rpf").join("a.rpf");
        std::fs::create_dir_all(root.join("vicerpf")).unwrap();
        std::fs::create_dir_all(root.join("rpf")).unwrap();
        std::fs::write(&a, b"live's").unwrap();
        std::fs::write(crate::modpack::aside(&a), OWN).unwrap();
        let (size, time) = stamp(&a).unwrap();
        write_json(&root.join("vicerpf").join("mods.json"), &json!({ "mods": [], "packing": { "src": "x", "build": "1", "files": [["a.rpf", size, time]] } })).unwrap();
        // the next change gives the note to the window too
        let notes = install(&ctx, &g, &root, &m1, false).unwrap().notes;
        if std::fs::read(a.with_extension("rpf.kept")).ok().as_deref() != Some(OWN) || notes.iter().filter(|n| n.contains("may be your own, so it was kept as")).count() != 1 {
            wrong.push(format!("no word: {notes:?}"));
        }
        assert_eq!(wrong, Vec::<String>::new());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file of the player's own where `mod live` writes an archive is kept under another name, named in full, never listed
    /// as vicerpf's, and has its name back after the stop. That goes for a file vicerpf never listed and for a leftover that changed.
    #[test]
    fn mod_live_keeps_the_players_archive() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-livekeeps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let m1 = a_mod(&dir, "m1", INTO_A);
        let mut wrong = Vec::new();
        for (what, sure) in [("never listed", true), ("changed leftover", true), ("leftover of an old list", false), ("a kept one there", true)] {
            let root = dir.join(what);
            let rpf = root.join("rpf");
            std::fs::create_dir_all(&rpf).unwrap();
            match what {
                "changed leftover" => leave(&root, "a.rpf", b"left"),
                "leftover of an old list" => leave_unknown(&root, "a.rpf", b"left"),
                "a kept one there" => std::fs::write(rpf.join("a.rpf.kept"), b"an earlier one").unwrap(),
                _ => {}
            }
            std::fs::write(rpf.join("a.rpf"), OWN).unwrap();
            let kept = rpf.join(if what == "a kept one there" { "a.rpf.kept-2" } else { "a.rpf.kept" });
            SAID.take();
            let files = vec![("a.rpf/hello.txt".to_string(), m1.join("a.rpf").join("hello.txt"))];
            let (written, own) = pack_live(&lock(&root).unwrap(), &ctx, &g, &root, &dir, files, &rpf, &[]).unwrap();
            let said = SAID.take();
            let word = if sure { format!("Your own a.rpf was kept as {}.", kept.display()) } else { format!("may be your own, so it was kept as {}.", kept.display()) };
            if written != ["a.rpf"] || said.iter().filter(|n| n.contains(&word)).count() != 1 {
                wrong.push(format!("{what}: wrote {written:?}, said {said:?}"));
            }
            let st = State::load(&root).unwrap();
            if !st.moved.is_empty() || st.packing.is_some() || st.deployed != ["a.rpf"] || std::fs::read(rpf.join("a.rpf")).unwrap() == OWN {
                wrong.push(format!("{what}: listed {:?} {:?}", st.deployed, st.moved));
            }
            redeploy(&ctx, &g, &root).unwrap();
            give_back(&g, &root, &own).unwrap();
            if std::fs::read(rpf.join("a.rpf")).ok().as_deref() != Some(OWN) || kept.exists() {
                wrong.push(format!("{what}: after the stop {:?}", snapshot(&root).iter().map(|f| &f.0).collect::<Vec<_>>()));
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `mod live` moves the player's archives in the mods folder only: not one that is a file of the game under a second name,
    /// and none back through a folder that leads into the game's since then.
    #[test]
    fn mod_live_moves_no_file_of_the_game() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-livenames-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let m1 = a_mod(&dir, "m1", INTO_A);
        let root = dir.join("mods");
        let rpf = root.join("rpf");
        std::fs::create_dir_all(&rpf).unwrap();
        std::fs::hard_link(g.join("a.rpf"), rpf.join("a.rpf")).unwrap();
        std::fs::create_dir_all(g.join("sub")).unwrap();
        std::fs::write(g.join("sub").join("a.rpf.kept"), b"the game's").unwrap();
        let before = (snapshot(&g), snapshot(&rpf));
        let files = modpack::mod_files(&m1, &mut Vec::new()).unwrap();
        let e = format!("{:#}", pack_live(&lock(&root).unwrap(), &ctx, &g, &root, &dir, files, &rpf, &[]).unwrap_err());
        assert!(e.contains("the output folder is the game's") && !e.contains("undoing"), "{e}");
        assert!((snapshot(&g), snapshot(&rpf)) == before);
        let st = State::load(&root).unwrap();
        assert!(st.packing.is_none() && st.moved.is_empty());
        link(&g.join("sub"), &rpf.join("sub"));
        let own = [("sub/a.rpf".to_string(), "sub/a.rpf.kept".to_string(), true)];
        let e = format!("{:#}", give_back(&g, &root, &own).unwrap_err());
        assert!(e.contains("could get their names back") && e.contains("a.rpf.kept"), "{e}");
        assert!(snapshot(&g) == before.0);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `mod live` that cannot put its archives in place gives the player's own its name back and says nothing of a kept file.
    #[test]
    fn a_failed_live_puts_the_players_archive_back() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-livefail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let m1 = a_mod(&dir, "m1", &[INTO_A[0], EDIT[0]]);
        let root = dir.join("mods");
        let rpf = root.join("rpf");
        // a folder has the place of the second archive
        std::fs::create_dir_all(rpf.join("b.rpf").join("x")).unwrap();
        std::fs::write(rpf.join("b.rpf").join("x").join("y"), b"y").unwrap();
        std::fs::write(rpf.join("a.rpf"), OWN).unwrap();
        let before = snapshot(&rpf);
        SAID.take();
        let files = modpack::mod_files(&m1, &mut Vec::new()).unwrap();
        // where the player's file is at each step, and whether the list says so
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (to, r) = (seen.clone(), root.clone());
        AT.set(Some(Box::new(move |s| {
            let there = ["a.rpf", "a.rpf.kept"].map(|n| std::fs::read(r.join("rpf").join(n)).is_ok_and(|b| b == OWN));
            to.borrow_mut().push((s.to_string(), there, State::load(&r).unwrap().moved));
        })));
        let e = pack_live(&lock(&root).unwrap(), &ctx, &g, &root, &dir, files, &rpf, &[]).unwrap_err();
        AT.set(None);
        let moved = vec![("a.rpf".to_string(), "a.rpf.kept".to_string())];
        assert_eq!(*seen.borrow(), [("saved".to_string(), [true, false], moved.clone()), ("moved a.rpf".to_string(), [false, true], moved)]);
        assert!(format!("{e:#}").contains("replacing"), "{e:#}");
        assert_eq!(SAID.take(), Vec::<String>::new());
        assert_eq!(snapshot(&rpf), before);
        let st = State::load(&root).unwrap();
        assert!(st.packing.is_none() && st.moved.is_empty() && st.deployed.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `mod live` killed after it saved what it is about to do, after it moved the player's archive, or after it wrote its own:
    /// the next command gives the player's its name back, or leaves it under the other name and says so.
    #[test]
    fn a_killed_live_loses_no_file_of_the_players() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-livekill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let m1 = a_mod(&dir, "m1", INTO_A);
        let mut wrong = Vec::new();
        for (step, what) in ["the save", "the rename", "the write", "the write, a newer file there"].into_iter().enumerate() {
            let root = dir.join(what);
            let rpf = root.join("rpf");
            let (a, kept) = (rpf.join("a.rpf"), rpf.join("a.rpf.kept"));
            std::fs::create_dir_all(&rpf).unwrap();
            std::fs::write(&a, OWN).unwrap();
            killed_live(&ctx, &g, &root, &m1, ["saved", "moved a.rpf", "written", "written"][step], || {});
            if step > 2 {
                std::fs::write(&a, b"newer").unwrap();
            }
            SAID.take();
            super::list(false, &root, None, &[]).unwrap();
            let said = SAID.take().iter().filter(|n| n.contains(&format!("Your own a.rpf was kept as {}.", kept.display()))).count();
            let st = State::load(&root).unwrap();
            if std::fs::read(if step > 1 { &kept } else { &a }).ok().as_deref() != Some(OWN) || kept.exists() != (step > 1) || said != usize::from(step > 1) {
                wrong.push(format!("{what}: said {said}, {:?}", snapshot(&root).iter().map(|f| &f.0).collect::<Vec<_>>()));
            }
            if holds(&st.deployed, "a.rpf") != (step == 2) || st.packing.is_some() || !st.moved.is_empty() {
                wrong.push(format!("{what}: listed {:?} {:?}", st.deployed, st.moved));
            }
            redeploy(&ctx, &g, &root).unwrap();
            let there = std::fs::read(&a).ok();
            let want = match step { 0 | 1 => Some(OWN), 2 => None, _ => Some(&b"newer"[..]) };
            if there.as_deref() != want || (step > 1 && std::fs::read(&kept).ok().as_deref() != Some(OWN)) {
                wrong.push(format!("{what}: gone after a redeploy"));
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two archives of the player's own, and `mod live` killed between them: while it moves them aside, or while it puts its own
    /// in place. The next command gives back each one whose name is free, and says where the other is.
    #[test]
    fn a_live_killed_between_two_archives_loses_neither() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-livetwo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let m1 = a_mod(&dir, "m1", &[INTO_A[0], EDIT[0]]);
        let own = |n: &str| [OWN, n.as_bytes()].concat();
        for (what, stop) in [("moving", "moved a.rpf"), ("writing", "moved b.rpf")] {
            let root = dir.join(what);
            let rpf = root.join("rpf");
            std::fs::create_dir_all(&rpf).unwrap();
            for n in ["a.rpf", "b.rpf"] {
                std::fs::write(rpf.join(n), own(n)).unwrap();
            }
            let to = rpf.clone();
            killed_live(&ctx, &g, &root, &m1, stop, move || {
                if stop == "moved b.rpf" {
                    // `commit` got as far as the first one
                    let written = modpack::tests::partials(&to.join("a.rpf"));
                    std::fs::rename(&written[0], to.join("a.rpf")).unwrap();
                }
            });
            SAID.take();
            super::list(false, &root, None, &[]).unwrap();
            let said: Vec<String> = SAID.take().into_iter().filter(|n| n.contains("kept as")).collect();
            let read = |n: &str| std::fs::read(rpf.join(n)).ok();
            assert_eq!(read("b.rpf"), Some(own("b.rpf")), "{what}");
            assert!(read("b.rpf.kept").is_none() && modpack::tests::partials(&rpf.join("b.rpf")).is_empty(), "{what}");
            let st = State::load(&root).unwrap();
            assert!(st.packing.is_none() && st.moved.is_empty(), "{what}");
            if what == "moving" {
                assert_eq!((read("a.rpf"), read("a.rpf.kept"), said), (Some(own("a.rpf")), None, Vec::new()));
            } else {
                assert_eq!((read("a.rpf.kept"), st.deployed), (Some(own("a.rpf")), vec!["a.rpf".to_string()]));
                assert!(said.len() == 1 && said[0].contains(&rpf.join("a.rpf.kept").display().to_string()), "{said:?}");
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A change fails for a reason of its own, and undoing it on a file in use: the error is one of a file in use.
    #[cfg(windows)]
    #[test]
    fn a_file_in_use_while_undoing_is_the_cause() {
        let t = anyhow::Error::from(std::io::Error::from_raw_os_error(32)).context("putting back x.rpf");
        let e = in_use(both_failed(anyhow::anyhow!("no such entry"), t, "the change failed, and undoing it failed too", ""));
        let text = format!("{e:#}");
        assert!(e.is::<InUse>() && crate::failure(&e).0 == 3, "{text}");
        assert!(text.contains("no such entry") && text.contains("putting back x.rpf"), "{text}");
    }

    /// `mod live` that fails and cannot undo it either: the error says where the player's archive is, and the next command
    /// puts it back. The undo fails before it did anything (the list cannot be read) or at its end (it cannot be written).
    #[test]
    fn an_undo_of_live_that_fails_is_done_by_the_next_command() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-liveundo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let m1 = a_mod(&dir, "m1", &[INTO_A[0], EDIT[0]]);
        for what in ["read", "write"] {
            let root = dir.join(what);
            let (rpf, list) = (root.join("rpf"), root.join("vicerpf").join("mods.json"));
            // a folder has the place of the second archive
            std::fs::create_dir_all(rpf.join("b.rpf").join("x")).unwrap();
            std::fs::write(rpf.join("a.rpf"), OWN).unwrap();
            if what == "write" {
                // with nothing in it the list is deleted, not written
                std::fs::write(rpf.join("c.rpf"), b"deployed").unwrap();
                track(&lock(&root).unwrap(), &root, &g, &dir, &["c.rpf".to_string()], &Small::default()).unwrap();
            }
            if what == "write" {
                let Some(free) = unsavable(&list) else { continue };
                free();
            }
            let saved = dir.join("list");
            // lets the list be written again
            type Free = Option<Box<dyn FnOnce()>>;
            let free: std::rc::Rc<std::cell::RefCell<Free>> = Default::default();
            let (l, s, f) = (list.clone(), saved.clone(), free.clone());
            AT.set(Some(Box::new(move |s_| match what {
                _ if s_ != "moved a.rpf" => {}
                "read" => {
                    std::fs::copy(&l, &s).unwrap();
                    std::fs::write(&l, b"{").unwrap();
                }
                _ => *f.borrow_mut() = unsavable(&l),
            })));
            let files = modpack::mod_files(&m1, &mut Vec::new()).unwrap();
            let e = format!("{:#}", pack_live(&lock(&root).unwrap(), &ctx, &g, &root, &dir, files, &rpf, &[]).unwrap_err());
            AT.set(None);
            let kept = rpf.join("a.rpf.kept");
            assert!(e.contains("undoing that failed too") && e.contains("replacing"), "{e}");
            assert_eq!(e.contains(&format!("Your own a.rpf was kept as {}.", kept.display())), what == "read", "{e}");
            assert_eq!(kept.exists(), what == "read");
            if what == "read" {
                std::fs::copy(&saved, &list).unwrap();
            } else {
                let free = free.take().unwrap();
                free();
            }
            SAID.take();
            super::list(false, &root, None, &[]).unwrap();
            assert_eq!(SAID.take().iter().filter(|n| n.contains("kept as")).count(), 0);
            let st = State::load(&root).unwrap();
            assert!(st.packing.is_none() && st.moved.is_empty());
            assert_eq!(st.deployed, if what == "write" { vec!["c.rpf".to_string()] } else { Vec::new() });
            assert!(std::fs::read(rpf.join("a.rpf")).unwrap() == OWN && !kept.exists());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A mod command removes the files a stopped one left in `rpf`, by the exact names vicerpf gives them. The archive that a
    /// `mod pack` into that folder moved aside may be the only copy: it stays, and is named when its archive is missing.
    #[test]
    fn a_mod_command_leaves_what_mod_pack_moved_aside() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-packaside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        install(&ctx, &g, &root, &a_mod(&dir, "m1", &[("a.rpf/hello.txt", b"from m1")]), false).unwrap();
        let rpf = root.join("rpf");
        let stay = ["x.rpf.vicerpf-pack-1.old", "a.rpf.vicerpf-pack-1.old", "mine.partial", "b.rpf.1.partial"];
        let go = ["b.rpf.1-0.partial", "a.rpf.vicerpf-1.old"];
        for n in stay.iter().chain(&go) {
            std::fs::write(rpf.join(n), n).unwrap();
        }
        SAID.take();
        list(false, &root, None, &[]).unwrap();
        for n in stay {
            assert_eq!(std::fs::read(rpf.join(n)).unwrap(), n.as_bytes(), "{n}");
        }
        for n in go {
            assert!(!rpf.join(n).exists(), "{n}");
        }
        let said = SAID.take();
        let named: Vec<_> = said.iter().filter(|t| t.contains("`mod pack` moved aside")).collect();
        assert!(named.len() == 1 && named[0].contains("x.rpf.vicerpf-pack-1.old"), "{said:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A redeploy deletes a leftover that the list does not describe, so the text names it while `mod live` is on too.
    #[test]
    fn a_leftover_the_list_does_not_describe_is_named_during_live() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-unknownlive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        std::fs::create_dir_all(root.join("rpf")).unwrap();
        std::fs::create_dir_all(root.join("vicerpf")).unwrap();
        std::fs::write(root.join("rpf").join("b.rpf"), b"live's").unwrap();
        track(&lock(&root).unwrap(), &root, &g, &dir, &["b.rpf".to_string()], &Small::default()).unwrap();
        assert_eq!((leftover_note(&root).unwrap(), leftover_paths(&root).unwrap()), (None, Vec::new()));
        leave_unknown(&root, "a.rpf", OWN);
        let note = leftover_note(&root).unwrap().unwrap_or_default();
        assert!(note.contains("a.rpf") && !note.contains("b.rpf") && note.contains("move it out"), "{note}");
        assert_eq!(leftover_paths(&root).unwrap(), [root.join("rpf").join("a.rpf").display().to_string()]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// "was kept as" is said when the change is kept, not by one that fails after the archives were built: that puts the
    /// file back.
    #[test]
    fn a_change_that_fails_late_does_not_say_kept() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-latefail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let a = root.join("rpf").join("a.rpf");
        let kept_said = || SAID.take().iter().filter(|n| n.contains("kept as")).count();
        install(&ctx, &g, &root, &a_mod(&dir.join("v1"), "m1", EDIT), false).unwrap();
        std::fs::write(&a, OWN).unwrap();
        SAID.take();
        #[cfg(windows)]
        {
            // the installed package cannot be moved aside for the new one
            use std::os::windows::fs::OpenOptionsExt;
            // undoing takes the archives off the list of signed ones: the loader then turns the signature check off
            let there = || snapshot(&root).into_iter().filter(|f| f.0 != format!("rpf/{}", modpack::SIGNED)).collect::<Vec<_>>();
            let signed = || std::fs::read_to_string(root.join("rpf").join(modpack::SIGNED)).unwrap_or_default().lines().map(String::from).collect::<Vec<_>>();
            let before = there();
            let mut left: Vec<String> = signed();
            assert!(left.iter().any(|l| l.starts_with("b.rpf\t")), "{left:?}");
            left.retain(|l| !["a.rpf", "b.rpf"].contains(&l.split('\t').next().unwrap()));
            let f = root.join("vicerpf").join("packages").join("m1").join("b.rpf").join("lang.json");
            let open = std::fs::OpenOptions::new().read(true).share_mode(1).open(&f).unwrap();
            let e = install(&ctx, &g, &root, &a_mod(&dir.join("v2"), "m1", INTO_A), false).unwrap_err();
            drop(open);
            assert!(!e.is::<NotBuilt>(), "{e:#}");
            assert_eq!(kept_said(), 0);
            assert!(there() == before, "the change was not undone");
            // the names it undid, and no others
            assert_eq!(signed(), left);
        }
        install(&ctx, &g, &root, &a_mod(&dir.join("v2"), "m1", INTO_A), false).unwrap();
        assert_eq!((kept_said(), kept_wrong("install", &root, None)), (1, Vec::new()));
        // the player's own in place of the mods' one, and a list that does not have it
        std::fs::remove_file(root.join("rpf").join("a.rpf.kept")).unwrap();
        std::fs::write(&a, OWN).unwrap();
        let mut st = State::load(&root).unwrap();
        st.deployed.clear();
        st.save().unwrap();
        let e = change(&g, &root, |st| {
            deploy(&ctx, &g, st, None, None, &mut Vec::new())?;
            assert_ne!(std::fs::read(&a).unwrap(), OWN);
            bail!("no room for the list")
        });
        assert!(e.unwrap_err().to_string().contains("no room"));
        assert_eq!((kept_said(), std::fs::read(&a).unwrap()), (0, OWN.to_vec()));
        redeploy(&ctx, &g, &root).unwrap();
        assert_eq!((kept_said(), kept_wrong("redeploy", &root, None)), (1, Vec::new()));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A list of vicerpf 0.9.9 does not tell whose the file is: only a redeploy deletes it, and the text says so.
    #[test]
    fn a_leftover_the_list_does_not_describe_waits_for_redeploy() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-unknown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let a = root.join("rpf").join("a.rpf");
        install(&ctx, &g, &root, &a_mod(&dir, "m1", EDIT), false).unwrap();
        leave_unknown(&root, "a.rpf", b"left");
        let there = |what: &str| {
            assert!(a.is_file(), "{what} deleted it");
            let note = leftover_note(&root).unwrap().unwrap();
            assert!(note.contains("a.rpf") && note.contains("mod redeploy") && note.contains("move it out") && !note.contains("any other mod change"), "{what}: {note}");
        };
        there("nothing");
        install(&ctx, &g, &root, &a_mod(&dir, "m2", EDIT), false).unwrap();
        there("install");
        order(&ctx, &g, &root, "m2", 1).unwrap();
        there("order");
        uninstall(&ctx, &g, &root, "m2").unwrap();
        there("uninstall");
        redeploy(&ctx, &g, &root).unwrap();
        assert!(!a.exists());
        assert_eq!(leftover_note(&root).unwrap(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `mod live` wrote over a leftover: that archive is its own, and goes when it stops.
    #[test]
    fn what_live_wrote_over_a_leftover_goes() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-liveleft-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        leave(&root, "a.rpf", b"left");
        std::fs::write(root.join("rpf").join("a.rpf"), b"what live wrote").unwrap();
        track(&lock(&root).unwrap(), &root, &g, &dir, &["a.rpf".to_string()], &Small::default()).unwrap();
        redeploy(&ctx, &g, &root).unwrap();
        assert_eq!(snapshot(&root), []);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A change returns what it changed of the conflicts, not the ones that were there. The same for a mod of
    /// or_loader.dll that can't be read.
    #[test]
    fn a_change_does_not_return_an_old_conflict() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-oldconflict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        for (m, text) in [("m1", &b"one"[..]), ("m2", b"two")] {
            install(&ctx, &g, &root, &a_mod(&dir, m, &[("a.rpf/hello.txt", text)]), false).unwrap();
        }
        std::fs::create_dir_all(g.join("mods").join("broken")).unwrap();
        std::fs::write(g.join("mods").join("broken").join("mod.json"), b"{").unwrap();
        let said = install(&ctx, &g, &root, &a_mod(&dir, "m3", EDIT), false).unwrap().notes;
        assert!(said.iter().any(|n| n.contains("broken")), "{said:?}");
        assert_eq!(order(&ctx, &g, &root, "m3", 1).unwrap(), Vec::<String>::new());
        assert_eq!(uninstall(&ctx, &g, &root, "m3").unwrap(), Vec::<String>::new());
        // who wins is another now
        let said = order(&ctx, &g, &root, "m2", 1).unwrap();
        assert!(said.len() == 1 && said[0].starts_with("conflict: "), "{said:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A leftover archive deleted by hand is not named any more; one that is still there is.
    #[test]
    fn a_leftover_deleted_by_hand_is_not_named() {
        let root = std::env::temp_dir().join(format!("vicerpf-byhand-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        leave(&root, "a.rpf", b"left");
        leave(&root, "b.rpf", b"left");
        std::fs::remove_file(root.join("rpf").join("a.rpf")).unwrap();
        let note = leftover_note(&root).unwrap().unwrap();
        assert!(!note.contains("a.rpf") && note.contains("b.rpf") && note.contains("left from an earlier change"), "{note}");
        assert_eq!(left_there(&State::load(&root).unwrap()), ["b.rpf"]);
        std::fs::remove_file(root.join("rpf").join("b.rpf")).unwrap();
        assert_eq!(leftover_note(&root).unwrap(), None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The archive of a removed mod is open in another program (the game): it stays and is listed, the
    /// change says so, and the next one removes it.
    #[cfg(windows)]
    #[test]
    fn an_archive_held_open_is_removed_by_the_next_change() {
        use std::os::windows::fs::OpenOptionsExt;
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-heldopen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let a = root.join("rpf").join("a.rpf");
        // others may read it, nobody may delete or rename it
        let hold = || std::fs::OpenOptions::new().read(true).share_mode(1).open(&a).unwrap();
        let m1 = a_mod(&dir, "m1", &[("a.rpf/hello.txt", b"from m1")]);
        install(&ctx, &g, &root, &m1, false).unwrap();
        install(&ctx, &g, &root, &a_mod(&dir, "m2", &[("b.rpf/lang.json", br#"{"0x7C407083": "Edit"}"#)]), false).unwrap();
        let held = hold();
        let told = |notes: Vec<String>| {
            assert!(notes.len() == 1 && notes[0].contains("a.rpf") && notes[0].contains("could not be removed") && notes[0].contains("Close the game"), "{notes:?}");
        };
        told(uninstall(&ctx, &g, &root, "m1").unwrap());
        assert!(a.is_file());
        assert_eq!(State::load(&root).unwrap().deployed, ["a.rpf", "b.rpf"]);
        // still open: still there, and said again
        told(order(&ctx, &g, &root, "m2", 1).unwrap());
        assert!(a.is_file() && leftover_note(&root).unwrap().is_some());
        drop(held);
        assert_eq!(order(&ctx, &g, &root, "m2", 1).unwrap(), Vec::<String>::new());
        assert!(!a.exists(), "order left a.rpf there");
        assert_eq!(State::load(&root).unwrap().deployed, ["b.rpf"]);
        // the same with the last mod: redeploy finishes it
        uninstall(&ctx, &g, &root, "m2").unwrap();
        install(&ctx, &g, &root, &m1, false).unwrap();
        let held = hold();
        uninstall(&ctx, &g, &root, "m1").unwrap();
        assert_eq!(State::load(&root).unwrap().deployed, ["a.rpf"]);
        drop(held);
        redeploy(&ctx, &g, &root).unwrap();
        assert_eq!(snapshot(&root), []);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The save after the last mod goes removes mods.json: when it cannot, it says so. An uninstall that
    /// only seemed to work would have the mod back with the next command.
    #[test]
    fn a_list_that_cannot_be_removed_is_said() {
        let root = std::env::temp_dir().join(format!("vicerpf-listkept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let st = State::load(&root).unwrap();
        // none there: nothing to do
        st.save().unwrap();
        // a folder of that name is the one thing neither system removes as a file
        std::fs::create_dir_all(root.join("vicerpf").join("mods.json")).unwrap();
        let e = st.save().unwrap_err();
        assert!(format!("{e:#}").contains("mods.json") && format!("{e:#}").contains("Close the program that has it open"), "{e:#}");
        let _ = std::fs::remove_dir_all(root);
    }

    /// Another program has mods.json open just as the last mod goes: for a moment, and the mod goes; for
    /// longer, and the change fails, with the mod still installed after it.
    #[cfg(windows)]
    #[test]
    fn the_last_mod_does_not_come_back_when_the_list_is_open() {
        use std::os::windows::fs::OpenOptionsExt;
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-listopen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let m1 = a_mod(&dir, "m1", &[("a.rpf/hello.txt", b"from m1")]);
        install(&ctx, &g, &root, &m1, false).unwrap();
        let before = snapshot(&root);
        // others may read it, nobody may delete or replace it
        let hold = || std::fs::OpenOptions::new().read(true).share_mode(1).open(root.join("vicerpf").join("mods.json")).unwrap();
        // what `uninstall` does, with the list opened right before its save
        let last_goes = |opened: &mut dyn FnMut()| {
            change(&g, &root, |st| {
                st.mods.clear();
                deploy(&ctx, &g, st, None, None, &mut Vec::new())?;
                opened();
                st.save()
            })
        };
        let mut held = None;
        assert!(last_goes(&mut || held = Some(hold())).is_err());
        drop(held);
        list(false, &root, None, &[]).unwrap();
        assert_eq!(snapshot(&root), before);
        last_goes(&mut || {
            let held = hold();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(500));
                drop(held);
            });
        })
        .unwrap();
        assert!(snapshot(&root).is_empty(), "the mod is back");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A manifest that lists a file through a link is refused: the file is not the mod folder's.
    #[cfg(unix)]
    #[test]
    fn a_listed_file_through_a_link_is_refused() {
        let dir = std::env::temp_dir().join(format!("vicerpf-maniflink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src = a_mod(&dir, "m", &[("a.rpf/hello.txt", b"x")]);
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        std::fs::write(dir.join("outside/secret.txt"), b"s").unwrap();
        std::os::unix::fs::symlink(dir.join("outside"), src.join("a.rpf/j")).unwrap();
        let m = json!({ "name": "m", "build": "1.0.2.1", "files": ["a.rpf/j/secret.txt"] });
        let e = checked(&src, m).unwrap_err();
        assert!(format!("{e:#}").contains("link or junction"), "{e:#}");
        checked(&src, json!({ "name": "m", "files": ["a.rpf/hello.txt"] })).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A lock that is let go within a second is waited for, also when the command that held it removes the file and
    /// the folders. One that is held longer is refused with the note, after that second.
    #[test]
    fn a_lock_let_go_within_a_second_is_waited_for() {
        let dir = vicerpf_core::temp::folder("lock-wait").unwrap();
        for installed in [true, false] {
            let root = dir.join(format!("mods-{installed}"));
            let held = lock(&root).unwrap();
            if installed {
                std::fs::write(root.join("vicerpf").join("mods.json"), b"{}").unwrap();
            }
            let at = std::time::Instant::now();
            let e = lock(&root).err().expect("two hold the lock");
            assert!(format!("{e:#}").contains("another vicerpf command") && at.elapsed().as_millis() >= 1000, "{e:#}, after {:?}", at.elapsed());
            let ends = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(200));
                drop(held);
            });
            let got = lock(&root).unwrap_or_else(|e| panic!("installed {installed}: {e:#}"));
            ends.join().unwrap();
            assert!(lock(&root).is_err(), "installed {installed}: two hold the lock");
            drop(got);
            // with nothing installed the empty folder can stay: this try can land while the other one removes it
            assert!(root.exists() || !installed, "the mods folder is gone");
        }
    }

    /// "Access denied" on the lock file is waited for, up to a second: Windows says it of a file that is being removed.
    #[cfg(windows)]
    #[test]
    fn a_lock_file_that_cannot_be_opened_is_tried_again() {
        let root = vicerpf_core::temp::folder("lock-denied").unwrap().join("mods");
        // (a folder there is "access denied" too)
        let at = root.join("vicerpf").join("lock");
        std::fs::create_dir_all(&at).unwrap();
        assert!(lock(&root).is_err());
        let ends = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            std::fs::remove_dir(at).unwrap();
        });
        let got = lock(&root);
        ends.join().unwrap();
        got.unwrap();
    }

    /// A mods.json with a name or path that is not in the mods folder is refused by every command that reads it: the
    /// error says which one and in what file, and no file changes.
    #[test]
    fn a_list_with_a_path_outside_the_mods_folder_is_refused() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("in").join("mods");
        let (m1, m2) = (a_mod(&dir, "m1", &[("a.rpf/hello.txt", b"from m1")]), a_mod(&dir, "m2", &[("a.rpf/hello.txt", b"from m2")]));
        install(&ctx, &g, &root, &m1, false).unwrap();
        // files that have to stay as they are
        for f in ["in/mods/keep.rpf", "in/mods/keep.rpf~old", "in/keep.rpf", "in/keep.rpf~old", "in/mods/vicerpf/keep/x"] {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), b"kept").unwrap();
        }
        let mj = root.join("vicerpf").join("mods.json");
        let good = read_json(&mj).unwrap();
        let abs = dir.join("in").join("keep.rpf").display().to_string();
        let mut bad = Vec::new();
        for p in ["../keep.rpf", "../../keep.rpf", "..\\keep.rpf", "a.rpf/../../keep.rpf", "a.rpf/.. /../keep.rpf", "a.rpf\\...\\keep.rpf", "/keep.rpf", "\\keep.rpf", "c:keep.rpf", "", ".", &abs] {
            for (k, v) in [("undo", json!([["a.rpf", true], [p, true]])), ("undo", json!([[p, false]])), ("deployed", json!(["a.rpf", p]))] {
                let mut j = good.clone();
                j[k] = v;
                bad.push((p, j));
            }
            let mut j = good.clone();
            j["mods"][0]["files"] = json!(["a.rpf/hello.txt", p]);
            bad.push((p, j));
        }
        for n in ["../keep", "..", "", " ", "a/b"] {
            let mut j = good.clone();
            j["mods"][0]["name"] = json!(n);
            bad.push((n, j));
        }
        for (what, j) in &bad {
            write_json(&mj, j).unwrap();
            let before = snapshot(&dir);
            for r in [list(false, &root, None, &[]), install(&ctx, &g, &root, &m2, false).map(|_| ()), uninstall(&ctx, &g, &root, "m1").map(|_| ()), redeploy(&ctx, &g, &root).map(|_| ())] {
                let e = format!("{:#}", r.expect_err(&j.to_string()));
                assert!(e.starts_with(&format!("{what:?} is not ")) && e.contains("nothing was changed. Correct it in ") && e.ends_with("mods.json, then run `vicerpf mod redeploy`"), "{e}");
            }
            assert!(snapshot(&dir) == before, "{j}");
        }
        write_json(&mj, &good).unwrap();
        uninstall(&ctx, &g, &root, "m1").unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The mods.json of the first version (only the mods and the deployed archives) and of the ones after it, and the
    /// names and paths that source builds from before the first release wrote.
    #[test]
    fn the_lists_of_earlier_versions_are_read() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-oldlist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let m1 = a_mod(&dir, "m1", &[("a.rpf/hello.txt", b"from m1")]);
        let mj = root.join("vicerpf").join("mods.json");
        for keys in [&["mods", "deployed"][..], &["mods", "deployed", "built_for"], &["mods", "deployed", "built_for", "entries", "live", "undo"]] {
            install(&ctx, &g, &root, &m1, false).unwrap();
            let mut j = read_json(&mj).unwrap();
            j.as_object_mut().unwrap().retain(|k, _| keys.contains(&k.as_str()));
            write_json(&mj, &j).unwrap();
            list(false, &root, None, &[]).unwrap();
            redeploy(&ctx, &g, &root).unwrap();
            assert!(root.join("rpf").join("a.rpf").is_file());
            write_json(&mj, &j).unwrap();
            uninstall(&ctx, &g, &root, "m1").unwrap();
            assert!(!root.join("rpf").join("a.rpf").exists());
        }
        check_list(&json!({ "mods": [{ "name": "My Mod 1.", "files": ["./a.rpf/hello.txt", "a.rpf//hello.txt", "a.rpf/./hello.txt"] }], "undo": [["levels.rpf", true]] })).unwrap();
        // (the archive is listed as the file's path spells it)
        for again in [false, true] {
            install(&ctx, &g, &root, &m1, false).unwrap();
            let mut j = read_json(&mj).unwrap();
            j["mods"][0]["files"] = json!(["./a.rpf/hello.txt"]);
            j["deployed"] = json!(["./a.rpf"]);
            write_json(&mj, &j).unwrap();
            list(false, &root, None, &[]).unwrap();
            if again {
                redeploy(&ctx, &g, &root).unwrap();
                assert!(root.join("rpf").join("a.rpf").is_file());
            }
            uninstall(&ctx, &g, &root, "m1").unwrap();
            assert!(!root.join("rpf").join("a.rpf").exists() && !mj.exists(), "redeployed: {again}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// On Linux a program that another thread starts holds a copy of the lock until it runs.
    #[cfg(unix)]
    #[test]
    fn a_program_that_starts_does_not_hold_the_lock() {
        let dir = vicerpf_core::temp::folder("lock-start").unwrap();
        let root = dir.join("mods");
        drop(lock(&root).unwrap());
        std::fs::create_dir_all(root.join("vicerpf")).unwrap();
        std::fs::write(root.join("vicerpf").join("mods.json"), b"{}").unwrap();
        let end = std::sync::atomic::AtomicBool::new(false);
        let failed = std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| {
                    while !end.load(std::sync::atomic::Ordering::Relaxed) {
                        std::process::Command::new("true").status().unwrap();
                    }
                });
            }
            let failed = (0..2000).filter(|_| lock(&root).is_err()).count();
            end.store(true, std::sync::atomic::Ordering::Relaxed);
            failed
        });
        assert_eq!(failed, 0, "of 2000");
    }

    /// One command at a time: while one holds the folder, another change is refused and `mod list` removes
    /// nothing it is building. A mods.json of another shape is refused, not read as "nothing installed".
    #[test]
    fn one_command_at_a_time_and_a_list_of_another_shape_is_refused() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let m1 = a_mod(&dir, "m1", &[("a.rpf/hello.txt", b"from m1")]);
        install(&ctx, &g, &root, &m1, false).unwrap();
        let held = lock(&root).unwrap();
        let building = root.join("rpf").join("b.rpf.1-0.partial");
        std::fs::write(&building, b"half").unwrap();
        list(false, &root, None, &[]).unwrap();
        assert!(building.is_file());
        let e = uninstall(&ctx, &g, &root, "m1").unwrap_err();
        assert!(format!("{e:#}").contains("another vicerpf command"), "{e:#}");
        drop(held);
        std::fs::remove_file(&building).unwrap();
        let before = snapshot(&root);
        let mj = root.join("vicerpf").join("mods.json");
        let good = std::fs::read(&mj).unwrap();
        for bad in ["[1,2,3]", "{}", r#"{"mods": 1}"#] {
            std::fs::write(&mj, bad).unwrap();
            assert!(list(false, &root, None, &[]).is_err());
            assert!(install(&ctx, &g, &root, &m1, false).is_err());
            assert!(root.join("vicerpf").join("packages").join("m1").is_dir());
        }
        std::fs::write(&mj, good).unwrap();
        assert_eq!(snapshot(&root), before);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The game's own .xml shipped whole by two mods: the list says what the install said (the later one
    /// replaces), as deploy found it in the game. A mod whose files go into no archive is not installed; a
    /// file of it in no archive is not copied in. `mod init` writes no manifest it would refuse, and leaves
    /// out the system's own files. `mod live`'s archives are said until a deploy.
    #[test]
    fn what_the_list_and_the_package_hold() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-listed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        install(&ctx, &g, &root, &a_mod(&dir, "xa", &[("a.rpf/w.xml", b"<a/>"), ("readme.txt", b"hi")]), false).unwrap();
        install(&ctx, &g, &root, &a_mod(&dir, "xb", &[("a.rpf/w.xml", b"<b/>")]), false).unwrap();
        let st = State::load(&root).unwrap();
        assert_eq!(st.entries, ["a.rpf/w.xml"]);
        assert_eq!(st.mods[0]["files"], json!(["a.rpf/w.xml"]));
        assert!(!root.join("vicerpf").join("packages").join("xa").join("readme.txt").exists());
        let c = conflicts(&st, &|f| Ok(holds(&st.entries, f)), &[]).unwrap();
        assert_eq!(outcome(&c["a.rpf/w.xml"]), "xb's whole file replaces what the mods before it did");
        let e = install(&ctx, &g, &root, &a_mod(&dir, "loose", &[("readme.txt", b"hi")]), false).unwrap_err();
        assert!(format!("{e:#}").contains("nothing to install"), "{e:#}");
        assert!(!root.join("vicerpf").join("packages").join("loose").exists());
        track(&lock(&root).unwrap(), &root, &g, &dir.join("live"), &["a.rpf".into()], &Small::default()).unwrap();
        assert!(State::load(&root).unwrap().live.is_some());
        redeploy(&ctx, &g, &root).unwrap();
        assert!(State::load(&root).unwrap().live.is_none());
        let src = dir.join("init");
        std::fs::create_dir_all(src.join("a.rpf")).unwrap();
        for f in ["a.rpf/hello.txt", "a.rpf/Thumbs.db", "a.rpf/desktop.ini", "a.rpf/.DS_Store"] {
            std::fs::write(src.join(f), b"x").unwrap();
        }
        assert!(init_with(&src, json!({ "name": "ok", "build": "1.0.2.1", "order": 0 }), None).is_err());
        assert!(init_with(&src, json!({ "name": "bad name.", "build": "1.0.2.1" }), None).is_err());
        assert!(!src.join(MANIFEST).exists());
        init_with(&src, json!({ "name": "ok", "build": "1.0.2.1" }), Some(&g)).unwrap();
        assert_eq!(read_json(&src.join(MANIFEST)).unwrap()["files"], json!(["a.rpf/hello.txt"]));
        assert_eq!(read_json(&src.join(MANIFEST)).unwrap()["version"], json!("1.0"));
        // a manifest that is there: only the files and the build change
        let mut own = json!({ "name": "ok", "version": "2.5", "author": "Ann", "build": "1.0.0.0", "files": ["a.rpf/gone.txt"],
            "requires": ["base"], "conflicts": ["other"], "load_after": ["base"], "homepage": "x" });
        write_json(&src.join(MANIFEST), &own).unwrap();
        init_with(&src, json!({ "name": "new", "version": "3.0", "build": "1.0.2.1", "order": 2 }), Some(&g)).unwrap();
        (own["files"], own["build"], own["order"]) = (json!(["a.rpf/hello.txt"]), json!("1.0.2.1"), json!(2));
        assert_eq!(read_json(&src.join(MANIFEST)).unwrap(), own);
        // the window writes what was typed, and keeps the rest
        assert_eq!(init(&src, "typed", "", "", "words", "1.0.2.2").unwrap(), "typed");
        (own["name"], own["description"], own["build"]) = (json!("typed"), json!("words"), json!("1.0.2.2"));
        assert_eq!(read_json(&src.join(MANIFEST)).unwrap(), own);
        assert_eq!(init(&src, "", "", "", "", "1.0.2.2").unwrap(), "typed");
        assert_eq!(read_json(&src.join(MANIFEST)).unwrap(), own);
        // one that can't be read is not replaced
        for bad in ["{ \"name\": \"ok\", ", "[]"] {
            std::fs::write(src.join(MANIFEST), bad).unwrap();
            assert!(init_with(&src, json!({ "name": "ok", "build": "1.0.2.1" }), Some(&g)).is_err());
            assert!(init(&src, "ok", "", "", "", "1.0.2.1").is_err());
            assert_eq!(std::fs::read_to_string(src.join(MANIFEST)).unwrap(), bad);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An entry that is written whole from one edited file takes one mod's: the second mod does not go in, and the first stays.
    #[test]
    fn a_second_edit_of_a_network_or_a_menu_is_refused() {
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-one-edit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let net = crate::movenet::from_json(&crate::movenet::tests::made_up().to_string()).unwrap();
        let hud = crate::menu::tests::sample();
        crate::modpack::tests::archive(&ctx, &g.join("c.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("hud", None, hud.clone()), ("net", None, net.clone())]);
        let json = crate::movenet::to_json(&net, &crate::psin::Dict(&|_| None)).unwrap();
        let swf = crate::menu::to_swf(&hud).unwrap();
        for (file, bytes, ext) in [("c.rpf/net.json", json.as_bytes(), ".json"), ("c.rpf/hud.swf", &swf[..], ".swf")] {
            let root = dir.join(format!("mods{ext}"));
            install(&ctx, &g, &root, &a_mod(&dir, "xa", &[(file, bytes)]), false).unwrap();
            let e = install(&ctx, &g, &root, &a_mod(&dir, "xb", &[(file, bytes)]), false).unwrap_err();
            assert!(format!("{e:#}").contains(&format!("more than one {ext} file for this entry")), "{e:#}");
            assert_eq!(State::load(&root).unwrap().mods.len(), 1);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_conflict_report_says_what_deploy_does() {
        let m = |l: &[(&str, bool)]| outcome(&l.iter().map(|(n, c)| (n.to_string(), *c)).collect::<Vec<_>>());
        assert_eq!(m(&[("a", true), ("b", true)]), "their edits merge; b wins where two change the same thing");
        assert_eq!(m(&[("a", true), ("b", false)]), "b's whole file replaces what the mods before it did");
        assert_eq!(m(&[("a", false), ("b", true), ("c", true)]), "a's whole file is the entry; the edits of b, c are applied on top of it");
        assert_eq!(m(&[("a", false), ("b", false), ("c", true)]), "b's whole file replaces what the mods before it did; the edits of c are applied on top of it");
    }

    /// A zip of `files` (path, contents), deflated.
    pub(crate) fn a_zip(path: &Path, files: &[(&str, &[u8])]) {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (n, b) in files {
            z.start_file(*n, o).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap();
    }

    /// A folder an earlier install could not remove, with another mod in it, does not change what the next zip installs.
    #[test]
    fn a_leftover_folder_is_not_installed() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-leftover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let m = |n: &str| serde_json::to_vec(&json!({ "name": n, "build": "1.0.2.1", "files": ["a.rpf/hello.txt"] })).unwrap();
        let base = std::env::temp_dir().join(format!("vicerpf-zip-{}", std::process::id())).display().to_string();
        // the names that older versions gave these folders
        let mut left = Vec::new();
        for d in std::iter::once(PathBuf::from(&base)).chain((0..64).map(|i| PathBuf::from(format!("{base}-{i}")))) {
            if std::fs::create_dir(&d).is_err() {
                continue; // another test's
            }
            std::fs::create_dir(d.join("a.rpf")).unwrap();
            std::fs::write(d.join(MANIFEST), m("leftover")).unwrap();
            std::fs::write(d.join("a.rpf/hello.txt"), b"from the leftover").unwrap();
            // held open without letting it be deleted, as a virus scanner holds it
            let mut o = std::fs::OpenOptions::new();
            #[cfg(windows)]
            std::os::windows::fs::OpenOptionsExt::share_mode(&mut o, 1);
            left.push((o.read(true).open(d.join(MANIFEST)).unwrap(), d));
        }
        assert!(left.len() > 1);
        let z = dir.join("mine.zip");
        a_zip(&z, &[("top/vicerpf-mod.json", &m("mine")), ("top/a.rpf/hello.txt", b"from mine")]);
        let done = install_zip(&ctx, &g, &dir.join("mods"), &z, false);
        for (held, d) in left {
            drop(held);
            let _ = std::fs::remove_dir_all(d);
        }
        assert_eq!(done.unwrap().name, "mine");
        assert_eq!(std::fs::read(dir.join("mods/vicerpf/packages/mine/a.rpf/hello.txt")).unwrap(), b"from mine");
        assert!(!dir.join("mods/vicerpf/packages/leftover").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A package that gives no name replaces only a mod that was named after the same zip or folder, and every note about it says
    /// what to do when that was wrong.
    #[test]
    fn a_package_without_a_name_never_replaces_another_mod() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-named-after-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let install = |file: &str, files: &[(&str, &[u8])]| {
            let z = dir.join(file);
            a_zip(&z, files);
            let i = install_zip(&ctx, &g, &root, &z, false).unwrap();
            let man: Value = serde_json::from_slice(&std::fs::read(root.join("vicerpf/packages").join(&i.name).join(MANIFEST)).unwrap()).unwrap();
            assert_eq!(&man, manifests(&root).unwrap().iter().find(|m| State::name(m) == i.name).unwrap());
            (i.name, i.notes.join("\n"), man[NAMED_AFTER].clone())
        };
        let own = |name: &str, version: &str, author: &str| {
            // a package can't say itself that it was named after a zip
            let man = json!({ "name": name, "build": "1.0.2.1", "version": version, "author": author, "files": ["a.rpf/hello.txt"], NAMED_AFTER: { "zip": name } });
            serde_json::to_vec(&man).unwrap()
        };
        let lml: &[u8] = b"<EasyInstall><FileReplacement><GamePath>a.rpf/hello.txt</GamePath><FilePath>new.txt</FilePath></FileReplacement></EasyInstall>";
        let names = || manifests(&root).unwrap().iter().map(|m| State::name(m).to_string()).collect::<Vec<_>>();
        let text = |name: &str| std::fs::read(root.join("vicerpf/packages").join(name).join("a.rpf/hello.txt")).unwrap();

        // Ann's mod gives its own name. Bob's gives none and is mod.zip: both stay, and Bob's next one replaces his
        let (name, notes, after) = install("ann.zip", &[(MANIFEST, &own("mod", "1.0", "Ann")), ("a.rpf/hello.txt", b"ann")]);
        assert_eq!((name.as_str(), notes.contains("installed already"), &after), ("mod", false, &Value::Null));
        let (name, notes, after) = install("mod.zip", &[("install.xml", lml), ("new.txt", b"bob")]);
        assert_eq!((name.as_str(), &after), ("mod-zip", &json!({ "zip": "mod" })));
        assert!(notes.contains("mod is installed already and may be a different mod, so this one is installed as mod-zip. If it is the same mod, uninstall mod."), "{notes}");
        let (name, notes, _) = install("mod (1).zip", &[("install.xml", lml), ("new.txt", b"bob two")]);
        assert_eq!((name.as_str(), names()), ("mod-zip", vec!["mod".to_string(), "mod-zip".into()]));
        assert!(notes.contains("mod-zip was installed already, version 1.0. Version 1.0 replaced it. If that was a different mod, rename the zip and install both."), "{notes}");
        assert_eq!((text("mod"), text("mod-zip")), (b"ann".to_vec(), b"bob two".to_vec()));
        let (files, found) = crate::modpack::check_report(&ctx, &g, &dir.join("mod (1).zip"), None).unwrap();
        assert_eq!((files, found.errors), (1, Vec::new()));
        // a zip of the name that Bob's got is another mod's
        assert_eq!(install("mod-zip.zip", &[("install.xml", lml), ("new.txt", b"c")]).0, "mod-zip-zip");
        // named after a folder in the zip
        let (name, notes, after) = install("other.zip", &[("mod/install.xml", lml), ("mod/new.txt", b"bob three")]);
        assert_eq!((name.as_str(), after), ("mod-zip", json!({ "folder": "mod" })));
        assert!(notes.ends_with(" If that was a different mod, rename the folder in the zip and install both."), "{notes}");
        // installed as a folder, it is that folder
        std::fs::create_dir_all(dir.join("mod")).unwrap();
        std::fs::write(dir.join("mod/install.xml"), lml).unwrap();
        std::fs::write(dir.join("mod/new.txt"), b"bob four").unwrap();
        let i = super::install(&ctx, &g, &root, &dir.join("mod"), false).unwrap();
        assert!(i.name == "mod-zip" && i.replaced.unwrap().ends_with(" If that was a different mod, rename the folder and install both."));

        // one that gives its own name replaces the mod of that name, and says which it was
        let (_, notes, _) = install("ann.zip", &[(MANIFEST, &own("mod", "2.0", "Ann")), ("a.rpf/hello.txt", b"ann 2")]);
        assert!(notes.ends_with("mod was installed already, version 1.0 by Ann. Version 2.0 replaced it."), "{notes}");
        let versioned = String::from_utf8_lossy(lml).replace("<EasyInstall>", "<EasyInstall><Version>0.9</Version><Author>Bob</Author>");
        install("solo.zip", &[("install.xml", versioned.as_bytes()), ("new.txt", b"solo")]);
        let (name, notes, after) = install("x.zip", &[(MANIFEST, &own("solo", "1.1", "Cy")), ("a.rpf/hello.txt", b"cy")]);
        assert_eq!((name.as_str(), after, text("solo")), ("solo", Value::Null, b"cy".to_vec()));
        assert!(notes.ends_with("solo was installed already, version 0.9 by Bob. Version 1.1 replaced it. It had its name from its zip. If that was a different mod, rename that zip and install both."), "{notes}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// vicerpf 0.9.9 called a package without a name `vicerpf-zip-<process id>`. The next install of it is a second copy: the
    /// conflict says which one is the old, once.
    #[test]
    fn a_copy_an_older_vicerpf_named_is_told_of() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-old-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let files: &[(&str, &[u8])] = &[("a.rpf/hello.txt", b"one"), ("a.rpf/w.xml", b"<w/>")];
        let told = |i: &Installed| i.notes.iter().filter(|n| n.contains("0.9.9")).cloned().collect::<Vec<_>>();
        for name in ["vicerpf-zip-12", "vicerpf-zip-x"] {
            let i = install(&ctx, &g, &root, &a_mod(&dir, name, files), false).unwrap();
            assert!(name == "vicerpf-zip-12" && i.notes.is_empty() || told(&i) == ["vicerpf-zip-12 came from a zip without a name, installed with vicerpf 0.9.9 or older. If it is the same mod as vicerpf-zip-x, uninstall vicerpf-zip-12."], "{:?}", i.notes);
        }
        uninstall(&ctx, &g, &root, "vicerpf-zip-x").unwrap();
        let z = dir.join("mod.zip");
        a_zip(&z, &[("install.xml", b"<EasyInstall><FileReplacement><GamePath>a.rpf/hello.txt</GamePath><FilePath>new.txt</FilePath></FileReplacement></EasyInstall>"), ("new.txt", b"two")]);
        let i = install_zip(&ctx, &g, &root, &z, false).unwrap();
        assert_eq!((i.name.as_str(), told(&i)), ("mod", vec!["vicerpf-zip-12 came from a zip without a name, installed with vicerpf 0.9.9 or older. If it is the same mod as mod, uninstall vicerpf-zip-12.".to_string()]));
        // of two old ones, one stays
        uninstall(&ctx, &g, &root, "mod").unwrap();
        let i = install(&ctx, &g, &root, &a_mod(&dir, "vicerpf-zip-34", files), false).unwrap();
        assert!(told(&i).len() == 1 && told(&i)[0].ends_with("same mod as vicerpf-zip-34, uninstall vicerpf-zip-12."), "{:?}", i.notes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A browser names the second download of mod.zip "mod (1).zip", and Firefox "mod(1).zip".
    #[test]
    fn a_second_download_has_the_first_ones_name() {
        for (file, want) in [("mod.zip", "mod"), ("mod (1).zip", "mod"), ("mod (12).zip", "mod"), ("Hello (v2).zip", "Hello -v2-"), ("Hello (v2) (1).zip", "Hello -v2-"), ("mod().zip", "mod--"), ("mod(1).zip", "mod"), ("mod(12).zip", "mod"), ("Realism (2025).zip", "Realism -2025-"), ("Realism (2026).zip", "Realism -2026-"), ("mod(123).zip", "mod-123-"), ("mod ().zip", "mod --")] {
            assert_eq!(zip_name(Path::new(file)), want, "{file}");
        }
        let odd = |s: &str| zip_name(Path::new(&format!("\u{43c}\u{43e}\u{434}{s}.zip")));
        assert_eq!(odd(""), odd(" (1)"));
        check_name(&zip_name(Path::new(" (1).zip"))).unwrap();
    }

    /// A package that gives no name is called what its zip is, each time, so the next zip of that name replaces it.
    #[test]
    fn a_package_without_a_name_is_called_what_its_zip_is() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-nameless-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let lml: &[u8] = b"<EasyInstall><FileReplacement><GamePath>a.rpf/hello.txt</GamePath><FilePath>new.txt</FilePath></FileReplacement></EasyInstall>";
        let openrage: &[u8] = br#"{"schema":"openrage-mod/1","archive_patches":[{"archive":"a.rpf","row":["hello.txt"],"body":"new.txt"}]}"#;
        let install = |file: &str, at: &str, manifest: (&str, &[u8]), text: &[u8]| {
            let z = dir.join(file);
            a_zip(&z, &[(&format!("{at}{}", manifest.0), manifest.1), (&format!("{at}new.txt"), text)]);
            install_zip(&ctx, &g, &root, &z, false).unwrap().name
        };
        let names = || manifests(&root).unwrap().iter().map(|m| State::name(m).to_string()).collect::<Vec<_>>();
        for (file, manifest, want) in [("Better Hello (v2).zip", ("install.xml", lml), "Better Hello -v2-"), ("Hello-Again.zip", ("mod.json", openrage), "hello-again")] {
            for text in [b"one", b"two"] {
                assert_eq!(install(file, "", manifest, text), want);
                assert_eq!(names(), [want]);
                assert_eq!(std::fs::read(root.join("vicerpf/packages").join(want).join("a.rpf/hello.txt")).unwrap(), text);
            }
            // in data\ too; in a top folder of its own it keeps that folder's name
            assert_eq!(install(file, "data/", manifest, b"three"), want);
            assert_eq!(names(), [want]);
            assert_eq!(install(file, "own/", manifest, b"four"), "own");
            assert_eq!(install(file, "own/data/", manifest, b"five"), "own");
            assert_eq!(names(), [want, "own"]);
            uninstall(&ctx, &g, &root, want).unwrap();
            uninstall(&ctx, &g, &root, "own").unwrap();
        }
        // names a mod cannot have
        let (a, b) = (zip_name(Path::new("\u{43c}\u{43e}\u{434}.zip")), zip_name(Path::new("\u{43c}\u{43e}\u{442}.zip")));
        assert!(a.starts_with("mod-") && b.starts_with("mod-") && a != b, "{a} {b}");
        for file in ["con.zip", "...zip", " .zip"] {
            check_name(&zip_name(Path::new(file))).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A zip installs as its folder does, with the mod at its top, in data\ (a ViceHook package) or in its
    /// one top folder; no copy is left behind; a zip with no manifest, or a path that leaves the folder, is
    /// refused before anything is written.
    #[test]
    fn a_zip_installs_as_its_folder_does() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-zip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let old = std::env::temp_dir().join(format!("vicerpf-zip-{}", std::process::id()));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("mine.txt"), b"mine").unwrap();
        let m = |n: &str| serde_json::to_vec(&json!({ "name": n, "build": "1.0.2.1", "files": ["a.rpf/hello.txt"] })).unwrap();
        for (i, (man, file)) in [("vicerpf-mod.json", "a.rpf/hello.txt"), ("data/vicerpf-mod.json", "data/a.rpf/hello.txt"), ("top/vicerpf-mod.json", "top/a.rpf/hello.txt"), ("top/data/vicerpf-mod.json", "top/data/a.rpf/hello.txt")].into_iter().enumerate() {
            let z = dir.join(format!("z{i}.zip"));
            let name = format!("z{i}");
            let body = format!("from {name}");
            let manifest = m(&name);
            let mut files: Vec<(&str, &[u8])> = vec![(man, &manifest), (file, body.as_bytes())];
            if i == 1 {
                files.push(("vicemod.json", b"{}"));
            }
            a_zip(&z, &files);
            // mod check takes the zip as install does
            crate::modpack::check(&ctx, &g, &z, None).unwrap();
            let done = install_zip(&ctx, &g, &root, &z, false).unwrap();
            // each changes the file the ones before it change: the caller is told, not only the console
            assert_eq!((done.name, done.notes.len()), (name.clone(), usize::from(i > 0)), "{:?}", done.notes);
            assert!(done.notes.iter().all(|n| n.starts_with("conflict: a.rpf/hello.txt is changed by z0, ")), "{:?}", done.notes);
            assert_eq!(std::fs::read(root.join("vicerpf/packages").join(&name).join("a.rpf/hello.txt")).unwrap(), body.as_bytes());
        }
        assert_eq!(temps("zip"), 0);
        // a folder that was there before is not ours
        assert_eq!(std::fs::read(old.join("mine.txt")).unwrap(), b"mine");
        std::fs::remove_dir_all(&old).unwrap();
        let before = snapshot(&root);
        let z = dir.join("none.zip");
        a_zip(&z, &[("readme.txt", b"hi")]);
        assert!(format!("{:#}", install_zip(&ctx, &g, &root, &z, false).unwrap_err()).contains("no vicerpf-mod.json"));
        a_zip(&z, &[("../evil.txt", b"x"), ("vicerpf-mod.json", &m("evil"))]);
        assert!(format!("{:#}", install_zip(&ctx, &g, &root, &z, false).unwrap_err()).contains("outside the mod's own folder"));
        assert!(!std::env::temp_dir().join("evil.txt").exists());
        std::fs::write(&z, b"not a zip").unwrap();
        assert!(format!("{:#}", install_zip(&ctx, &g, &root, &z, false).unwrap_err()).contains("not a zip"));
        // another game version: said with both versions, until it is installed anyway
        let old = serde_json::to_vec(&json!({ "name": "old", "build": "1.0.1.0", "files": ["a.rpf/hello.txt", "loose.txt"] })).unwrap();
        a_zip(&z, &[("vicerpf-mod.json", &old), ("a.rpf/hello.txt", b"old"), ("loose.txt", b"x")]);
        let e = install_zip(&ctx, &g, &root, &z, false).unwrap_err();
        assert!(format!("{e:#}").contains("install it anyway (--force on the command line)"));
        let w = e.downcast_ref::<WrongBuild>().unwrap();
        assert_eq!((w.name.as_str(), w.want.as_str(), w.have.as_str()), ("old", "1.0.1.0", "1.0.2.1"));
        assert_eq!(snapshot(&root), before);
        let done = install_zip(&ctx, &g, &root, &z, true).unwrap();
        assert!(done.notes.iter().any(|n| n.contains("loose.txt: not in a folder named as an archive")), "{:?}", done.notes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const LML: &[u8] = br#"<?xml version="1.0"?><EasyInstall><Name>LML Deep</Name><Author>a</Author><Version>0.1</Version><Resources><Resource><FileReplacement><GamePath>a.rpf\hello.txt</GamePath><FilePath>bodies/hello.txt</FilePath></FileReplacement></Resource></Resources></EasyInstall>"#;

    const KEYSTONE: &[u8] = br#"{"spec":1,"id":"p"}"#;

    /// Every wrong thing given to `mod install`, and what is said: one line, what it is and what to do. The mods
    /// folder stays as it was.
    #[test]
    fn a_wrong_install_says_what_to_do() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-wrong-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        std::fs::create_dir_all(&root).unwrap();
        let before = snapshot(&root);
        let said = |p: &Path, want: &[&str]| {
            let e = crate::explain(&install_from(&ctx, &g, &root, p, false).unwrap_err());
            assert!(want.iter().all(|w| e.contains(w)) && !e.contains('\n') && !e.contains("vicerpf-zip-"), "{}: {e}", p.display());
            // a zip is somebody else's mod
            assert!(p.is_dir() || !e.contains("your own mod"), "{e}");
            assert_eq!(snapshot(&root), before);
        };
        let m = |n: &str| serde_json::to_vec(&json!({ "name": n, "build": "1.0.2.1", "files": ["a.rpf/hello.txt"] })).unwrap();
        let (good, file) = (m("good"), ("a.rpf/hello.txt", b"hi".as_slice()));

        let check = |p: &Path| mod_check(&ctx, &g, p);

        // not there, and the name typed without the .zip that Windows does not show
        said(&dir.join("gone.zip"), &["there is nothing at", "check the folder and the file name"]);
        a_zip(&dir.join("hidden.zip"), &[(MANIFEST, &good), file]);
        said(&dir.join("hidden"), &["hidden.zip", "add .zip to the name"]);
        for n in ["gone.zip", "hidden"] {
            assert_eq!(check(&dir.join(n)).unwrap_err().to_string(), install_from(&ctx, &g, &root, &dir.join(n), false).unwrap_err().to_string());
        }

        // files that are no zip, whatever they are called
        let whole = std::fs::read(dir.join("hidden.zip")).unwrap();
        for (i, (bytes, want)) in [
            (b"".as_slice(), ["is empty", "download it again"]),
            (b"\n<!DOCTYPE html><html>", ["web page", "download button"]),
            (b"<html><body>", ["web page", "download button"]),
            (&whole[..whole.len() / 2], ["damaged", "download it again"]),
            (b"Rar!\x1a\x07\x01\x00", ["a .rar file", "make a zip"]),
            (b"7z\xBC\xAF\x27\x1C", ["a .7z file", "make a zip"]),
            (b"MZ\x90\x00", ["program or a plugin", "ViceHook"]),
            (b"9FPR\x00\x00", ["game's archives", "mod's page"]),
            (&good, ["one file out of a mod", "install the zip or the folder"]),
            (b"hello", ["not a zip file", "install the zip you downloaded"]),
        ].into_iter().enumerate() {
            let p = dir.join(format!("file{i}.zip"));
            std::fs::write(&p, bytes).unwrap();
            said(&p, &want);
        }

        // zips that hold something else
        let z = dir.join("z.zip");
        for (files, want) in [
            (vec![("readme.txt", b"hi".as_slice())], ["no mod for vicerpf in this zip (no vicerpf-mod.json)", "which tool it is for"]),
            (vec![], ["this zip is empty", "download the mod again"]),
            (vec![("one/vicerpf-mod.json", &good), ("two/vicerpf-mod.json", &good)], ["2 mods in this zip (one, two)", "one at a time"]),
            (vec![("mod.zip", b"x"), ("readme.txt", b"x")], ["it has mod.zip in it", "take it out and install that"]),
            (vec![("a.zip", b"x"), ("b.zip", b"x")], ["it has a.zip, b.zip in it", "install the one you want"]),
            (vec![("mod.rar", b"x")], ["it has mod.rar in it", "make a zip"]),
            (vec![("x/plugin.asi", b"MZ")], ["for ViceHook", "mods folder"]),
            (vec![("vicemod.json", b"{}"), ("main.lua", b"")], ["for ViceHook", "mods folder"]),
            (vec![("assembly.xml", b"<package/>")], ["OpenIV", "does not work in GTA VI"]),
            (vec![("mods/common.rpf", b"9FPR")], ["whole game archives in it (common.rpf)", "mod's page"]),
            (vec![(MANIFEST, b"{ name: 1 }")], ["mistake in the mod itself (vicerpf-mod.json is not valid JSON", "tell its author"]),
            (vec![(MANIFEST, &good)], ["a.rpf/hello.txt is listed in vicerpf-mod.json but is not in the mod", "download it again"]),
            (vec![(MANIFEST, b"{}")], ["vicerpf-mod.json has no name", "tell its author"]),
            (vec![(MANIFEST, br#"{"name":"x"}"#)], ["vicerpf-mod.json has no list of files", "tell its author"]),
            (vec![(MANIFEST, br#"{"name":"x","files":[]}"#)], ["vicerpf-mod.json lists no files", "tell its author"]),
            (vec![(MANIFEST, br#"{"name":"x","files":["../a"]}"#)], ["a file of the manifest is a path relative to the mod folder", "tell its author"]),
            (vec![("../evil.txt", b"x"), (MANIFEST, &good)], ["outside the mod's own folder", "do not use this zip"]),
            (vec![("a/../../evil.txt", b"x"), (MANIFEST, &good)], ["outside the mod's own folder", "do not use this zip"]),
            (vec![("../aux.txt", b"x"), (MANIFEST, &good)], ["outside the mod's own folder", "do not use this zip"]),
            (vec![(MANIFEST, br#"{"name":"x","files":["a.rpf/aux.txt"]}"#), ("a.rpf/aux.txt", b"x")], ["\"a.rpf/aux.txt\" in this zip has a name that Windows cannot hold", "zip with other names"]),
            (vec![(MANIFEST, br#"{"name":"x","files":["a.rpf/What is this?.txt"]}"#), ("a.rpf/x.txt", b"x")], ["Windows cannot hold the name \"a.rpf/What is this?.txt\"", "needs another name"]),
            (vec![("one/data/vicerpf-mod.json", &good), ("two/data/vicerpf-mod.json", &good)], ["2 mods in this zip (one/data, two/data)", "one at a time"]),
            (vec![("one/install.xml", LML), ("two/install.xml", LML)], ["2 mods in this zip (one, two)", "one at a time"]),
            (vec![("one/vicerpf-mod.json", &good), ("two/vicerpf-mod.json", &good), ("three/install.xml", LML)], ["2 mods in this zip (one, two)", "one at a time"]),
            // a package of a tool vicerpf has no installer for keeps its own error, and does not count beside another
            (vec![("readme.txt", b""), ("p/mod.json", KEYSTONE)], ["Keystone", ""]),
            (vec![("a/mod.json", KEYSTONE), ("b/mod.json", KEYSTONE)], ["Keystone", ""]),
        ] {
            a_zip(&z, &files);
            said(&z, &want);
        }

        // more than a name is wrong: the error says not to use the zip. A colon is only a name
        let stray = ["outside the mod's own folder", "do not use this zip"];
        let colon = ["in this zip has a name that Windows cannot hold", "ask the mod's author for a zip with other names"];
        for (files, want) in [
            (vec![(".. /evil.txt", b"x".as_slice()), (MANIFEST, &good), file], stray),
            (vec![("b/.. /../../evil.txt", b"x"), (MANIFEST, &good), file], stray),
            (vec![("b/C:../../../evil.txt", b"x"), (MANIFEST, &good), file], stray),
            (vec![("b/C:..", b"x"), (MANIFEST, &good), file], stray),
            (vec![("a.rpf/hello.txt:evil", b"x"), (MANIFEST, &good), file], colon),
            (vec![("b/x:..", b"x"), (MANIFEST, &good), file], stray),
            (vec![("Notes 12:30.txt", b"x"), (MANIFEST, &good), file], colon),
        ] {
            a_zip(&z, &files);
            said(&z, &want);
            assert_eq!(crate::explain(&install_from(&ctx, &g, &root, &z, false).unwrap_err()).contains("do not use"), want == stray);
        }

        // one byte of a stored file changed; then the same entry marked as having a password, and as LZMA
        {
            use std::io::Write;
            let mut w = zip::ZipWriter::new(std::fs::File::create(&z).unwrap());
            w.start_file("a.txt", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
            w.write_all(b"SOMETEXT").unwrap();
            w.finish().unwrap();
        }
        let stored = std::fs::read(&z).unwrap();
        let at = |b: &[u8]| stored.windows(b.len()).position(|w| w == b).unwrap();
        let (local, central) = (at(b"PK\x03\x04"), at(b"PK\x01\x02"));
        for (edits, want) in [
            (vec![(at(b"SOMETEXT"), b'X')], ["damaged", "download it again"]),
            (vec![(local + 6, 1), (central + 8, 1)], ["has a password", "zip the folder again without one"]),
            (vec![(local + 8, 14), (central + 10, 14)], ["cannot read", "install the folder"]),
        ] {
            let mut b = stored.clone();
            edits.into_iter().for_each(|(i, v)| b[i] = v);
            std::fs::write(&z, b).unwrap();
            said(&z, &want);
        }

        // a name Windows cannot hold, where the mod needs the file and where it does not: refused, and it is named
        for n in ["My mod?/vicerpf-mod.json", "bodies/hello?.txt", "What is this?.txt"] {
            a_zip(&z, &[(MANIFEST, &good), file, (n, b"x")]);
            said(&z, &[&format!("{n:?} in this zip has a name that Windows cannot hold"), "a zip with other names"]);
            assert!(crate::explain(&check(&z).unwrap_err()).contains(&format!("{n:?}")));
        }

        // a drive or a root in front, and a name Windows cannot hold: refused, and nothing is unpacked
        let to = dir.join("rooted");
        for (n, want) in [("/one.txt", "outside the mod's own folder"), ("C:/two.txt", "outside the mod's own folder"), ("C:three.txt", "outside the mod's own folder"), ("\\four.txt", "outside the mod's own folder")]
            .into_iter()
            .chain(["Icon\r", "What is this?.txt", "notes /a.txt", "docs./a.txt", "aux.txt"].map(|n| (n, "a name that Windows cannot hold")))
        {
            a_zip(&z, &[("good.txt", b"x"), (n, b"x")]);
            let e = format!("{:#}", unzip(&z, &to).unwrap_err());
            assert!(e.contains(want) && !to.exists(), "{n:?}: {e}");
        }

        // a search that stops early says so: another mod can be in the part not looked at
        let many: Vec<String> = (0..LOOK).map(|i| format!("b/{i}.txt")).collect();
        let mut files: Vec<(&str, &[u8])> = vec![("a/vicerpf-mod.json", &good), ("a/a.rpf/hello.txt", b"hi")];
        files.extend(many.iter().map(|n| (n.as_str(), b"".as_slice())));
        files.extend([("c/vicerpf-mod.json", good.as_slice()), ("c/a.rpf/hello.txt", b"hi")]);
        a_zip(&z, &files);
        said(&z, &["too many files or folders", "the mod's own folder"]);
        a_zip(&z, &files[2..]);
        said(&z, &["too many files or folders", "the mod's own folder"]);
        let far = format!("{}vicerpf-mod.json", "d/".repeat(34));
        a_zip(&z, &[("a/vicerpf-mod.json", &good), ("a/a.rpf/hello.txt", b"hi"), (&far, &good)]);
        said(&z, &["too many files or folders", "the mod's own folder"]);

        // the disk's error, not the zip's: a file another program holds keeps its exit code
        let disk = zip_error(zip::result::ZipError::Io(std::io::Error::from_raw_os_error(33)));
        assert!(disk.chain().any(|c| c.downcast_ref::<std::io::Error>().is_some_and(|e| e.raw_os_error() == Some(33))) && !format!("{disk:#}").contains("damaged"));
        #[cfg(windows)]
        {
            let held = std::fs::File::open(&z).unwrap();
            held.lock().unwrap();
            let z = z.display().to_string();
            for e in [install_from(&ctx, &g, &root, z.as_ref(), false).unwrap_err(), check(z.as_ref()).unwrap_err()] {
                let (code, line) = crate::failure(&e);
                assert!(code == 3 && line.starts_with(&format!("{z} is open in another program: close whatever has it open")), "{line}");
            }
        }

        // folders
        let own = a_mod(&dir, "own", &[("a.rpf/hello.txt", b"hi")]);
        std::fs::write(own.join(MANIFEST), b"{").unwrap();
        said(&own, &["is not valid JSON", "if it is your own mod, correct that file"]);
        std::fs::write(own.join(MANIFEST), b"{}").unwrap();
        said(&own, &["has no name", "if it is your own mod, correct that file"]);
        std::fs::remove_file(own.join(MANIFEST)).unwrap();
        said(&own, &["no mod for vicerpf in this folder", "if it is your own mod, `vicerpf mod init` writes that file"]);
        assert!(format!("{:#}", zip(&own, None).unwrap_err()).contains("`vicerpf mod init` writes one"));
        let f = dir.join("folder");
        std::fs::create_dir_all(&f).unwrap();
        said(&f, &["this folder is empty"]);
        std::fs::write(f.join("mod.zip"), b"x").unwrap();
        said(&f, &["this folder is not the mod, it has mod.zip in it"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No error names a folder a zip was unpacked to: a file in it is named as it is in the mod.
    #[test]
    fn no_error_names_a_temporary_folder() {
        for kind in ["install", "check", "zip", "check-zip", "foreign", "foreign-check"] {
            let d = std::env::temp_dir().join(format!("vicerpf-{kind}-{}-3", std::process::id()));
            let e = anyhow!("reading {}: {} holds no files", d.join("a.txt").display(), d.display());
            assert_eq!(crate::explain(&e), "reading a.txt: the mod holds no files");
        }
        // a folder of the person's own, whatever its name starts with
        for own in ["own", "vicerpf-zip", "vicerpf-my-mod-2"] {
            let e = anyhow!("reading {}", std::env::temp_dir().join(own).join("a.txt").display());
            assert_eq!(crate::explain(&e), format!("{e}"));
        }
    }

    /// What used to be refused and is a mod all the same: the folder around the mod, a mod further down in its
    /// zip, a zip a Mac made, a zip with no `.zip` to its name, and a manifest saved with a byte order mark or as
    /// UTF-16.
    #[test]
    fn a_mod_is_found_where_it_is() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-found-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let m = |n: &str| serde_json::to_vec(&json!({ "name": n, "build": "1.0.2.1", "files": ["a.rpf/hello.txt"] })).unwrap();
        let ok = |p: &Path, n: &str| {
            let (files, r) = crate::modpack::check_report(&ctx, &g, p, None).unwrap();
            assert!(files == 1 && r.errors.is_empty(), "{n}: {files} files, {:?}", r.errors);
            install_from(&ctx, &g, &root, p, false).unwrap();
            assert_eq!(std::fs::read(root.join("vicerpf/packages").join(n).join("a.rpf/hello.txt")).unwrap(), b"hi", "{n}");
            assert_eq!(read_json(&root.join("vicerpf/packages").join(n).join(MANIFEST)).unwrap()["name"], n);
        };
        let z = dir.join("z.zip");
        a_zip(&z, &[("readme.txt", b""), ("x/y/vicerpf-mod.json", &m("deep")), ("x/y/a.rpf/hello.txt", b"hi")]);
        ok(&z, "deep");
        a_zip(&z, &[("mac/vicerpf-mod.json", &m("mac")), ("mac/a.rpf/hello.txt", b"hi"), ("__MACOSX/mac/._vicerpf-mod.json", b"x"), (".DS_Store", b"x")]);
        ok(&z, "mac");
        let around = dir.join("around");
        std::fs::create_dir_all(&around).unwrap();
        std::fs::write(around.join("readme.txt"), b"").unwrap();
        std::fs::rename(a_mod(&dir, "inner", &[("a.rpf/hello.txt", b"hi")]), around.join("inner")).unwrap();
        ok(&around, "inner");
        let said = |p: &Path| crate::modpack::check_report(&ctx, &g, p, None).unwrap().1.warnings;
        assert!(said(&around).iter().any(|w| w == "the mod is in the folder inner in there, so that is what was checked") && !said(&around.join("inner")).iter().any(|w| w.contains("in there")));
        a_zip(&dir.join("no-ending"), &[(MANIFEST, &m("no-ending")), ("a.rpf/hello.txt", b"hi")]);
        ok(&dir.join("no-ending"), "no-ending");
        // the one vicerpf-mod.json is the mod, whatever is beside it
        for (i, (at, other, b)) in [("vicerpf", "LML/install.xml", LML), ("mod", "plugin/mod.json", KEYSTONE), ("mod", "src/mod.json", b"{}"), ("M/files", "M/mod.json", KEYSTONE), ("M", "M/install.xml", LML), ("mod", "pack.json", b"{}")].into_iter().enumerate() {
            let n = format!("one{i}");
            a_zip(&z, &[(&format!("{at}/vicerpf-mod.json"), &m(&n)), (&format!("{at}/a.rpf/hello.txt"), b"hi"), (other, b)]);
            ok(&z, &n);
        }
        // and so is one below a mod.json that is another program's
        a_zip(&z, &[("mod.json", br#"{"name":"x","version":"2"}"#), ("x/vicerpf-mod.json", &m("under")), ("x/a.rpf/hello.txt", b"hi")]);
        ok(&z, "under");
        uninstall(&ctx, &g, &root, "under").unwrap();
        // but a package at the top, or in the one top folder, is the mod, whatever is further down in it
        for (top, old) in [("", "old"), ("M/", "M/files"), ("", "data")] {
            a_zip(&z, &[(&format!("{top}install.xml"), LML), (&format!("{top}bodies/hello.txt"), b"hi"), (&format!("{old}/vicerpf-mod.json"), &m("old")), (&format!("{old}/a.rpf/hello.txt"), b"old")]);
            ok(&z, "LML Deep");
            uninstall(&ctx, &g, &root, "LML Deep").unwrap();
        }
        a_zip(&z, &[("M/install.xml", LML), ("M/bodies/hello.txt", b"hi"), ("M/vicerpf-mod.json", &m("beside")), ("M/a.rpf/hello.txt", b"hi")]);
        ok(&z, "beside");
        uninstall(&ctx, &g, &root, "beside").unwrap();
        // a link to a package, which the search does not follow
        let real = dir.join("real");
        for (n, b) in [("lml/install.xml", LML), ("lml/bodies/hello.txt", b"hi"), ("key/mod.json", KEYSTONE)] {
            std::fs::create_dir_all(real.join(n).parent().unwrap()).unwrap();
            std::fs::write(real.join(n), b).unwrap();
        }
        for (i, (link, to, beside)) in [("p", "lml", false), ("data", "lml", true), ("p", "key", false)].into_iter().enumerate() {
            let d = dir.join(format!("linked{i}"));
            std::fs::create_dir_all(&d).unwrap();
            if beside {
                std::fs::write(d.join("readme.txt"), b"").unwrap();
            }
            #[cfg(unix)]
            std::os::unix::fs::symlink(real.join(to), d.join(link)).unwrap();
            #[cfg(windows)]
            assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([d.join(link), real.join(to)]).output().unwrap().status.success());
            if to == "lml" {
                ok(&d, "LML Deep");
                uninstall(&ctx, &g, &root, "LML Deep").unwrap();
            } else {
                let e = format!("{:#}", install_from(&ctx, &g, &root, &d, false).unwrap_err());
                assert!(e.contains("Keystone"), "{e}");
            }
        }
        // a package with more files than are looked through, and one inside it
        let many: Vec<String> = (0..LOOK).map(|i| format!("p/b/{i}.txt")).collect();
        let mut files: Vec<(&str, &[u8])> = vec![("readme.txt", b""), ("k/mod.json", KEYSTONE), ("p/install.xml", LML), ("p/bodies/hello.txt", b"hi"), ("p/old/install.xml", LML)];
        files.extend(many.iter().map(|n| (n.as_str(), b"".as_slice())));
        a_zip(&z, &files);
        ok(&z, "LML Deep");
        uninstall(&ctx, &g, &root, "LML Deep").unwrap();
        // another tool's package one folder down, with a file next to it: in a zip and as a folder
        a_zip(&z, &[("readme.txt", b""), ("p/install.xml", LML), ("p/bodies/hello.txt", b"hi")]);
        ok(&z, "LML Deep");
        uninstall(&ctx, &g, &root, "LML Deep").unwrap();
        a_zip(&z, &[("readme.txt", b""), ("p/mod.json", br#"{"schema":"openrage-mod/1","id":"or-deep","version":"1"}"#), ("p/data/a/hello.txt", b"hi")]);
        ok(&z, "or-deep");
        let deep = dir.join("lml-deep");
        std::fs::create_dir_all(deep.join("p/bodies")).unwrap();
        for (n, b) in [("readme.txt", b"".as_slice()), ("p/install.xml", LML), ("p/bodies/hello.txt", b"hi")] {
            std::fs::write(deep.join(n), b).unwrap();
        }
        ok(&deep, "LML Deep");
        let text = |n: &str| String::from_utf8(m(n)).unwrap();
        let wide = |n: &str, of: fn(u16) -> [u8; 2]| std::iter::once(0xFEFF).chain(text(n).encode_utf16()).flat_map(of).collect::<Vec<u8>>();
        for (n, b) in [("bom", format!("\u{feff}{}", text("bom")).into_bytes()), ("le", wide("le", u16::to_le_bytes)), ("be", wide("be", u16::to_be_bytes))] {
            a_zip(&z, &[(MANIFEST, &b), ("a.rpf/hello.txt", b"hi")]);
            ok(&z, n);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `mod check` has an error for a mod whose manifest `mod install` refuses, in the same words.
    #[test]
    fn check_refuses_the_manifests_install_refuses() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-refuses-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let z = dir.join("z.zip");
        let hello = ("a.rpf/hello.txt", b"hi".as_slice());
        for (files, extra) in [(json!(["a.rpf/hello.txt", "a.rpf/aux.txt"]), "a.rpf/aux.txt"), (json!(["a.rpf/aux.txt"]), "a.rpf/aux.txt"), (json!(["a.rpf/hello.txt", "a.rpf/gone.txt"]), "readme.txt")] {
            let m = serde_json::to_vec(&json!({ "name": "listed", "build": "1.0.2.1", "files": files })).unwrap();
            a_zip(&z, &[(MANIFEST, &m), hello, (extra, b"x")]);
            let install = crate::explain(&install_from(&ctx, &g, &root, &z, false).unwrap_err());
            // refused as a whole, or an error of the report
            let said = match crate::modpack::check_report(&ctx, &g, &z, None) {
                Ok((_, r)) => r.errors.first().expect("an error").clone(),
                Err(e) => crate::explain(&e),
            };
            assert!(install.starts_with(&said) || said.contains(&install), "{install}: {said}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// requires, conflicts, load_after and load_before: an install that would break one is refused and names
    /// both mods, a mod goes after what it loads after (and before what loads after it), an uninstall or a
    /// move that would break one is refused; `mod zip` makes a zip that installs as its folder does.
    #[test]
    fn manifests_name_other_mods() {
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-relations-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let with = |name: &str, extra: Value| {
            let d = a_mod(&dir, name, &[("a.rpf/hello.txt", format!("from {name}").as_bytes())]);
            let mut m = read_json(&d.join(MANIFEST)).unwrap();
            for (k, v) in extra.as_object().unwrap() {
                m[k] = v.clone();
            }
            write_json(&d.join(MANIFEST), &m).unwrap();
            d
        };
        let names_now = |root: &Path| State::load(root).unwrap().mods.iter().map(|m| State::name(m).to_string()).collect::<Vec<_>>();
        fn err<T: std::fmt::Debug>(r: Result<T>) -> String {
            format!("{:#}", r.unwrap_err())
        }
        let needs = with("needs-base", json!({ "requires": ["base"] }));
        assert!(err(install(&ctx, &g, &root, &needs, false)).contains("needs-base requires base, which is not installed"));
        install(&ctx, &g, &root, &with("base", json!({})), false).unwrap();
        install(&ctx, &g, &root, &needs, false).unwrap();
        // asked to be first, it still goes after what it loads after
        install(&ctx, &g, &root, &with("late", json!({ "order": 1, "load_after": ["needs-base"] })), false).unwrap();
        assert_eq!(names_now(&root), ["base", "needs-base", "late"]);
        // one another mod says loads before it: put ahead of that one
        install(&ctx, &g, &root, &with("early", json!({ "load_before": ["base"] })), false).unwrap();
        assert_eq!(names_now(&root), ["early", "base", "needs-base", "late"]);
        let e = err(install(&ctx, &g, &root, &with("rival", json!({ "conflicts": ["Base"] })), false));
        assert!(e.contains("rival and base conflict"), "{e}");
        // the other way round: an installed mod names the new one
        install(&ctx, &g, &root, &with("picky", json!({ "conflicts": ["newcomer"] })), false).unwrap();
        assert!(err(install(&ctx, &g, &root, &with("newcomer", json!({})), false)).contains("picky and newcomer conflict"));
        assert!(err(uninstall(&ctx, &g, &root, "base")).contains("base stays installed: needs-base requires base"));
        assert!(err(super::order(&ctx, &g, &root, "late", 1)).contains("late stays where it was: late loads after"));
        assert!(err(install(&ctx, &g, &root, &with("bad", json!({ "requires": "base" })), false)).contains("requires: a list of mod names"));
        assert_eq!(names_now(&root), ["early", "base", "needs-base", "late", "picky"]);
        // a one-file package
        let z = zip(&with("zipped", json!({ "version": "2.1" })), None).unwrap();
        assert_eq!(z.file_name().unwrap(), "zipped-2.1.zip");
        install_zip(&ctx, &g, &root, &z, false).unwrap();
        assert_eq!(std::fs::read(root.join("vicerpf/packages/zipped/a.rpf/hello.txt")).unwrap(), b"from zipped");
        let _ = std::fs::remove_dir_all(&dir);
    }


    /// Other tools' packages install as vicerpf mods: ragetools' openrage-mod/1 (and its older form), LML's
    /// install.xml and forge9's mod.toml (an XML op guarded by base_sha256); Keystone's and HorizonMods' are
    /// refused with the reason; a conflict one of them declares names both mods.
    #[test]
    fn other_tools_packages_install() {
        let _one = one_temp();
        use sha2::Digest;
        use vicerpf_core::{hash::name64, rpf::Archive};
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-foreign-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let put = |rel: &str, body: &[u8]| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        let entry = |n: &str| {
            // unmapped: a map of the file this path held before would be read otherwise
            let a = crate::modpack::open_unmapped(&ctx, &root.join("rpf/a.rpf")).unwrap();
            let e = a.entries.iter().find(|e| e.name == name64(n)).unwrap().clone();
            a.read(&ctx.exe, &e).unwrap()
        };
        // openrage-mod/1: a data/<device>/ file, and a conflict with the LML mod below
        put("or/mod.json", br#"{"schema":"openrage-mod/1","id":"OR-Hello","version":"1.2.0","targets":[{"title":"gta6","platform":"xbox-series","builds":["1.0.2.1"]}],"conflicts":["lml hello"],"load_after":[]}"#);
        put("or/data/a/hello.txt", b"from openrage");
        install(&ctx, &g, &root, &dir.join("or"), false).unwrap();
        assert_eq!(entry("hello.txt"), b"from openrage");
        // LML install.xml: a replacement by archive and row; it clashes with the openrage mod
        put("lml/install.xml", br#"<?xml version="1.0"?><EasyInstall><Name>LML Hello</Name><Author>a</Author><Version>0.1</Version><Resources><Resource><FileReplacement><GamePath>a.rpf\hello.txt</GamePath><FilePath>bodies/hello.txt</FilePath></FileReplacement></Resource></Resources></EasyInstall>"#);
        put("lml/bodies/hello.txt", b"from lml");
        // mod check takes the package as install does
        crate::modpack::check(&ctx, &g, &dir.join("lml"), None).unwrap();
        let e = format!("{:#}", install(&ctx, &g, &root, &dir.join("lml"), false).unwrap_err());
        assert!(e.contains("or-hello and LML Hello conflict"), "{e}");
        uninstall(&ctx, &g, &root, "or-hello").unwrap();
        install(&ctx, &g, &root, &dir.join("lml"), false).unwrap();
        assert_eq!(entry("hello.txt"), b"from lml");
        // the older openrage form: archive, row and body
        put("legacy/mod.json", br#"{"format":"openrage-gta6-mod","name":"legacy","version":"1.0","author":"s","about":"x","files":[{"archive":"a.rpf","row":["w.xml"],"body":"bodies/w.xml"}]}"#);
        put("legacy/bodies/w.xml", b"<w a='1'/>");
        install(&ctx, &g, &root, &dir.join("legacy"), false).unwrap();
        assert_eq!(entry("w.xml"), b"<w a='1'/>");
        uninstall(&ctx, &g, &root, "legacy").unwrap();
        // forge9 mod.toml: an XML attribute set on the entry by index, guarded by its SHA-256
        let a = Archive::open(&ctx.exe, &g.join("a.rpf")).unwrap();
        let idx = a.entries.iter().position(|e| e.name == name64("w.xml")).unwrap();
        let sum: String = sha2::Sha256::digest(b"<w/>").iter().map(|b| format!("{b:02x}")).collect();
        put("f9/mod.toml", format!("[mod]\nname = \"f9-tweak\"\nversion = \"0.1.0\"\ntarget_archive = \"a.rpf\"\n\n[[patch]]\npath = \"{idx}\"\nbase_sha256 = \"{sum}\"\n\n[[patch.op]]\ntype = \"xml\"\npath = \"w\"\nattr = \"k\"\nvalue = \"v\"\n").as_bytes());
        install(&ctx, &g, &root, &dir.join("f9"), false).unwrap();
        assert_eq!(entry("w.xml"), b"<w k=\"v\"/>");
        // made against another w.xml: refused with the reason
        put("f9bad/mod.toml", format!("[mod]\nname = \"f9-bad\"\nversion = \"0.1.0\"\ntarget_archive = \"a.rpf\"\n\n[[patch]]\npath = \"{idx}\"\nbase_sha256 = \"{}\"\n\n[[patch.op]]\ntype = \"xml\"\npath = \"w\"\nattr = \"k\"\nvalue = \"w\"\n", "0".repeat(64)).as_bytes());
        assert!(format!("{:#}", install(&ctx, &g, &root, &dir.join("f9bad"), false).unwrap_err()).contains("the game was updated"));
        // Keystone and HorizonMods carry nothing for the game's archives
        put("ks/mod.json", br#"{"spec":1,"id":"someone.horn","name":"Horn","version":"1.0.0","authors":["s"],"license":"MIT","kind":"plugin","framework":{"id":"vicehook"},"entry":"horn.asi","builds":["xbox-1.0.2.1"]}"#);
        assert!(format!("{:#}", install(&ctx, &g, &root, &dir.join("ks"), false).unwrap_err()).contains("Keystone package carries plugins"));
        put("hz/pack.json", br#"{"ident":"a/b","title":"t","rev":"1.0.0","blurb":"By HorizonMods","credits":[{"who":"x","role":"y"}],"licence":"MIT","class":"asset","target":{"game":"gta6","builds":["1.0.2.1"]},"place":[]}"#);
        assert!(format!("{:#}", install(&ctx, &g, &root, &dir.join("hz"), false).unwrap_err()).contains("HorizonMods pack writes only under"));
        // an or_loader mod in the game's own mods folder that changes what an installed mod does is named
        put("game/mods/or-weather/mod.json", br#"{"schema":"openrage-mod/1","id":"or-weather"}"#);
        put("game/mods/or-weather/data/a/hello.txt", b"from or_loader");
        put("game/mods/off.disabled/mod.json", br#"{"schema":"openrage-mod/1","id":"off"}"#);
        put("game/mods/off.disabled/data/a/hello.txt", b"x");
        let st = State::load(&root).unwrap();
        assert_eq!(or_loader_clashes(&st, &g, &[]), [("a.rpf/hello.txt".to_string(), "LML Hello".to_string(), "or-weather".to_string())]);
        let _ = std::fs::remove_dir_all(&dir);
    }


    /// The `[[patch]]`es of a forge9 package apply in their order: ops on an entry before its whole file are gone with what they
    /// changed, ops after it change the file.
    #[test]
    fn a_forge9_package_keeps_its_order() {
        use vicerpf_core::hash::name64;
        let _one = one_temp();
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-forge9-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let idx = |n: &str| crate::modpack::open_unmapped(&ctx, &g.join("a.rpf")).unwrap().entries.iter().position(|e| e.name == name64(n)).unwrap();
        let (w, hello) = (idx("w.xml"), idx("hello.txt"));
        let op = |v: &str| format!("[[patch]]\npath = \"{w}\"\n[[patch.op]]\ntype = \"xml\"\npath = \"w\"\nattr = \"k\"\nvalue = \"{v}\"\n");
        let file = |f: &str| format!("[[patch]]\npath = \"{w}\"\nfile = \"{f}\"\n");
        // another entry's op stays, whatever is dropped
        let text = format!("[[patch]]\npath = \"{hello}\"\nbase_sha256 = \"2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824\"\n[[patch.op]]\ntype = \"text\"\nfind = \"hello\"\nreplace = \"hi\"\n");
        for (what, patches, want, told) in [
            ("op, file", vec![op("v"), file("one.xml")], "<w a=\"1\"/>", true),
            ("file, op", vec![file("one.xml"), op("v")], "<w a=\"1\" k=\"v\"/>", false),
            ("op, file, op", vec![op("v"), file("one.xml"), op("x")], "<w a=\"1\" k=\"x\"/>", true),
            ("file, op, file", vec![file("one.xml"), op("v"), file("two.xml")], "<w a=\"2\"/>", true),
        ] {
            let m = dir.join("order");
            std::fs::create_dir_all(&m).unwrap();
            std::fs::write(m.join("one.xml"), "<w a=\"1\"/>").unwrap();
            std::fs::write(m.join("two.xml"), "<w a=\"2\"/>").unwrap();
            std::fs::write(m.join("mod.toml"), format!("[mod]\nname = \"order\"\ntarget_archive = \"a.rpf\"\n{text}{}", patches.concat())).unwrap();
            let i = install(&ctx, &g, &root, &m, false).unwrap();
            let a = crate::modpack::open_unmapped(&ctx, &root.join("rpf/a.rpf")).unwrap();
            let read = |n: &str| String::from_utf8(a.read(&ctx.exe, a.entries.iter().find(|e| e.name == name64(n)).unwrap()).unwrap()).unwrap();
            assert_eq!((read("w.xml").as_str(), read("hello.txt").as_str()), (want, "hi"), "{what}");
            assert_eq!(i.notes.iter().any(|n| n.contains("the ops before it are not used")), told, "{what}: {:?}", i.notes);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `<entry>.delete` takes an entry out of an archive and `<entry>.rename` gives it the name the file holds; an
    /// entry the game does not have is refused; uninstalling puts both back.
    #[test]
    fn entries_are_taken_out_and_renamed_by_a_mod() {
        use vicerpf_core::hash::name64;
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-entry-edits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let root = dir.join("mods");
        let names = |root: &Path| {
            let a = crate::modpack::open_unmapped(&ctx, &root.join("rpf/a.rpf")).unwrap();
            let mut v: Vec<(u64, Vec<u8>)> = a.entries.iter().map(|e| (e.name, a.read(&ctx.exe, e).unwrap())).collect();
            v.sort();
            v
        };
        install(&ctx, &g, &root, &a_mod(&dir, "edits", &[("a.rpf/w.xml.delete", b""), ("a.rpf/hello.txt.rename", b"hi.txt\n")]), false).unwrap();
        assert_eq!(names(&root), [(name64("hi.txt"), b"hello".to_vec())]);
        let bad = a_mod(&dir, "bad", &[("a.rpf/nope.txt.delete", b"")]);
        assert!(format!("{:#}", install(&ctx, &g, &root, &bad, false).unwrap_err()).contains("nope.txt is not in the game, so it cannot be taken out"));
        uninstall(&ctx, &g, &root, "edits").unwrap();
        assert!(!root.join("rpf/a.rpf").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    type Step = (&'static str, Box<dyn FnOnce()>);
    thread_local! {
        /// What another program does while an install of this test runs, and just before which step.
        static MEANWHILE: std::cell::RefCell<Option<Step>> = const { std::cell::RefCell::new(None) };
    }

    pub(crate) fn meanwhile(step: &str) {
        let f = MEANWHILE.with_borrow_mut(|m| if m.as_ref().is_some_and(|m| m.0 == step) { m.take() } else { None });
        if let Some((_, f)) = f {
            f();
        }
    }

    /// A mod folder that changes while it is installed: a folder that became a link is refused, and what is built is
    /// what was copied in.
    #[test]
    fn a_mod_that_changes_during_its_install() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-meanwhile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        std::fs::create_dir_all(dir.join("else")).unwrap();
        std::fs::write(dir.join("else/hello.txt"), b"else").unwrap();
        let src = a_mod(&dir, "m", &[("a.rpf/hello.txt", b"mine")]);
        let swap = |at: &Path| {
            let (at, to) = (at.to_path_buf(), dir.join("else"));
            move || {
                std::fs::remove_dir_all(&at).unwrap();
                link(&to, &at);
            }
        };
        MEANWHILE.set(Some(("copied", Box::new(swap(&src.join("a.rpf"))))));
        let e = format!("{:#}", install(&ctx, &g, &root, &src, false).unwrap_err());
        assert!(e.contains("is a link or junction"), "{e}");
        assert!(!root.join("rpf/a.rpf").exists() && !root.join("vicerpf/packages/m").exists());

        let src = a_mod(&dir, "n", &[("a.rpf/hello.txt", b"mine")]);
        MEANWHILE.set(Some(("built", Box::new(swap(&src.join("a.rpf"))))));
        install(&ctx, &g, &root, &src, false).unwrap();
        assert!(src.join("a.rpf").is_symlink());
        let bytes = std::fs::read(root.join("rpf/a.rpf")).unwrap();
        assert!(bytes.windows(4).any(|w| w == b"mine") && !bytes.windows(4).any(|w| w == b"else"));

        // another tool's package, between its check and its copy
        let _one = one_temp();
        let src = dir.join("forge");
        std::fs::create_dir_all(src.join("f")).unwrap();
        std::fs::write(src.join("f/hello.txt"), b"mine").unwrap();
        std::fs::write(src.join("mod.toml"), "[mod]\nname = \"o\"\ntarget_archive = \"a.rpf\"\n[[replace]]\nentry = 0\nfile = \"f/hello.txt\"\n").unwrap();
        let before = snapshot(&root);
        MEANWHILE.set(Some(("converted", Box::new(swap(&src.join("f"))))));
        let e = format!("{:#}", install(&ctx, &g, &root, &src, false).unwrap_err());
        assert!(e.contains("is a link or junction"), "{e}");
        assert!(snapshot(&root) == before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A mod's own files keep their names: the clean-up of the next command leaves them.
    #[test]
    fn the_clean_up_leaves_a_mods_own_files() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-own-partial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        install(&ctx, &g, &root, &a_mod(&dir, "m", &[("a.rpf/x.partial", b"mine"), ("a.rpf/x.old", b"mine")]), false).unwrap();
        std::fs::write(root.join("vicerpf/left.partial"), b"half").unwrap();
        install(&ctx, &g, &root, &a_mod(&dir, "n", &[("a.rpf/hello.txt", b"hi")]), false).unwrap();
        for f in ["x.partial", "x.old"] {
            assert_eq!(std::fs::read(root.join("vicerpf/packages/m/a.rpf").join(f)).unwrap(), b"mine", "{f}");
        }
        assert!(!root.join("vicerpf/left.partial").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// How many temp folders of this process made for `tag` are there.
    fn temps(tag: &str) -> usize {
        let start = format!("vicerpf-{tag}-{}-", std::process::id());
        std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&start)).count()
    }

    /// Tests that count the temp folders installs leave behind run one at a time.
    pub fn one_temp() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A folder link: a junction on Windows (which needs no rights), a symbolic link elsewhere.
    pub(crate) fn link(to: &Path, at: &Path) {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(to, at).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([at, to].map(|p| p.to_str().unwrap().replace('/', "\\"))).output().unwrap().status.success());
        assert!(at.symlink_metadata().unwrap().file_type().is_symlink());
    }

    /// `rpf` of the mods folder as a link to a folder elsewhere stays, and so does what is in that folder:
    /// after an install that fails, and after the last mod is taken out.
    #[test]
    fn a_linked_rpf_folder_stays() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-linkedrpf-{}", std::process::id()));
        for (to, works) in [("game", false), ("full", true), ("none", true)] {
            let _ = std::fs::remove_dir_all(&dir);
            let (g, root) = (game(&ctx, &dir), dir.join("mods"));
            std::fs::create_dir_all(dir.join("none")).unwrap();
            std::fs::create_dir_all(dir.join("full")).unwrap();
            std::fs::write(dir.join("full/keep.txt"), b"keep").unwrap();
            link(&dir.join(to), &root.join("rpf"));
            let m = a_mod(&dir, "one", &[("a.rpf/hello.txt", b"changed")]);
            let before = crate::modpack::files(&dir).unwrap();
            let r = install(&ctx, &g, &root, &m, false);
            assert_eq!(r.is_ok(), works, "{to}: {r:?}");
            assert!(root.join("rpf").is_symlink(), "{to}: the link is gone after the install");
            if works {
                uninstall(&ctx, &g, &root, "one").unwrap();
                assert!(root.join("rpf").is_symlink(), "{to}: the link is gone after the uninstall");
            }
            assert_eq!(crate::modpack::files(&dir).unwrap(), before, "{to}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A mods folder in the game folder, whatever it is called and also through a link, and the game folder itself: mods are installed, upgraded,
    /// added to an archive that is there, rebuilt and taken out, and the game's own files stay as they are.
    #[test]
    fn a_mods_folder_in_the_game_folder() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-rootingame-{}", std::process::id()));
        for (name, to) in [("vicemods", None), ("mods", Some("vm")), ("mods", None), (".", None), ("again", Some("."))] {
            let _ = std::fs::remove_dir_all(&dir);
            let g = game(&ctx, &dir);
            let root = g.join(name);
            if let Some(to) = to {
                std::fs::create_dir_all(g.join(to)).unwrap();
                link(&g.join(to), &root);
            }
            let own = || snapshot(&g).into_iter().filter(|f| !f.0.contains('/')).collect::<Vec<_>>();
            let before = own();
            let read = |rel: &str, e: &str| {
                let a = crate::modpack::open_unmapped(&ctx, &root.join("rpf").join(rel)).unwrap();
                let e = a.entries.iter().find(|x| x.name == vicerpf_core::hash::name64(e)).unwrap().clone();
                a.read(&ctx.exe, &e).unwrap()
            };
            install(&ctx, &g, &root, &a_mod(&dir, "one", &[("a.rpf/hello.txt", b"first")]), false).unwrap();
            install(&ctx, &g, &root, &a_mod(&dir, "one", &[("a.rpf/hello.txt", b"second")]), false).unwrap_or_else(|e| panic!("{name}, upgrade: {e:#}"));
            assert_eq!(read("a.rpf", "hello.txt"), b"second");
            install(&ctx, &g, &root, &a_mod(&dir, "two", &[("a.rpf/w.xml", b"<w b='1'/>"), ("b.rpf/new.txt", b"new")]), false).unwrap_or_else(|e| panic!("{name}, second mod: {e:#}"));
            assert_eq!(read("a.rpf", "hello.txt"), b"second");
            redeploy(&ctx, &g, &root).unwrap_or_else(|e| panic!("{name}, redeploy: {e:#}"));
            order(&ctx, &g, &root, "two", 1).unwrap_or_else(|e| panic!("{name}, order: {e:#}"));
            uninstall(&ctx, &g, &root, "two").unwrap_or_else(|e| panic!("{name}, uninstall: {e:#}"));
            assert!(!root.join("rpf/b.rpf").exists());
            assert_eq!(read("a.rpf", "hello.txt"), b"second");
            uninstall(&ctx, &g, &root, "one").unwrap_or_else(|e| panic!("{name}, last uninstall: {e:#}"));
            assert!(!root.join("rpf").exists());
            assert_eq!(own(), before, "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A mods folder whose `rpf` leads to the game's files: every command stops with nothing
    /// made, replaced or removed, a file of the game whose name ends in `.old` or `.partial` too.
    #[test]
    fn the_games_own_files_stay() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-ownfiles-{}", std::process::id()));
        // the mods folder, and where its `rpf` leads
        for (at, to) in [("elsewhere", Some("game")), ("game", Some("game")), ("game", Some("game/pack")), ("game/vicemods", Some("game")), ("game/vicemods", Some("game/pack")), ("elsewhere", Some("game/pack")), ("elsewhere", Some(".")), ("game/pack", Some("game/pack")), ("game/pack", Some("game/pack/sub"))] {
            let _ = std::fs::remove_dir_all(&dir);
            let g = game(&ctx, &dir);
            std::fs::create_dir_all(g.join("pack/sub")).unwrap();
            for f in ["game/pack/x.rpf", "game/keep.old", "game/pack/keep.partial", "game/pack/sub/a.rpf", "game/pack/sub/keep.old"] {
                std::fs::write(dir.join(f), b"the game's").unwrap();
            }
            let root = dir.join(at);
            if let Some(to) = to {
                link(&dir.join(to), &root.join("rpf"));
            }
            let m = a_mod(&dir, "one", &[("a.rpf/hello.txt", b"changed")]);
            let before = snapshot(&dir);
            let what = format!("{at}, rpf {to:?}");
            for r in [
                install(&ctx, &g, &root, &m, false).map(|_| ()),
                redeploy(&ctx, &g, &root).map(|_| ()),
                order(&ctx, &g, &root, "one", 1).map(|_| ()),
                installed(&g, &root).map(|_| ()),
            ] {
                let e = format!("{:#}", r.expect_err(&what));
                assert!(e.contains("choose a"), "{what}: {e}");
            }
            let e = format!("{:#}", uninstall(&ctx, &g, &root, "one").expect_err(&what));
            assert!(e.contains("is not installed"), "{what}: {e}");
            assert!(snapshot(&dir) == before, "{what}: a file changed");
            assert!(!root.join("vicerpf").exists(), "{what}");
        }
        // a link further down, and an archive that is the game's own under a second name
        for case in ["link", "name"] {
            let _ = std::fs::remove_dir_all(&dir);
            let g = game(&ctx, &dir);
            std::fs::create_dir_all(g.join("pack")).unwrap();
            std::fs::copy(g.join("a.rpf"), g.join("pack/x.rpf")).unwrap();
            let root = g.join("vicemods");
            std::fs::create_dir_all(root.join("rpf")).unwrap();
            if case == "link" {
                link(&g.join("pack"), &root.join("rpf/pack"));
            } else {
                std::fs::create_dir_all(root.join("rpf/pack")).unwrap();
                std::fs::hard_link(g.join("pack/x.rpf"), root.join("rpf/pack/x.rpf")).unwrap();
            }
            let before = snapshot(&dir.join("game"));
            let e = format!("{:#}", install(&ctx, &g, &root, &a_mod(&dir, "one", &[("pack/x.rpf/hello.txt", b"changed")]), false).unwrap_err());
            assert!(e.contains("the output folder is the game's"), "{case}: {e}");
            assert!(snapshot(&dir.join("game")) == before, "{case}: a file changed");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Mods installed while `rpf` was a link to a folder in the game folder: they can be taken off the list, one that another
    /// needs only after that one, and every file there stays. With a real `rpf` the others are then built again.
    #[test]
    fn uninstall_with_a_linked_rpf() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-takeoff-{}", std::process::id()));
        for to in ["game/myrpf", "game"] {
            let _ = std::fs::remove_dir_all(&dir);
            let g = game(&ctx, &dir);
            let root = g.join("vicemods");
            let one = a_mod(&dir, "one", &[("a.rpf/hello.txt", b"changed")]);
            install(&ctx, &g, &root, &one, false).unwrap();
            let two = a_mod(&dir, "two", &[("b.rpf/new.txt", b"new")]);
            let mut manifest = read_json(&two.join(MANIFEST)).unwrap();
            manifest["requires"] = json!(["one"]);
            write_json(&two.join(MANIFEST), &manifest).unwrap();
            install(&ctx, &g, &root, &two, false).unwrap();
            // (as the version before made it)
            for f in ["a.rpf", "b.rpf"] {
                std::fs::create_dir_all(dir.join(to)).unwrap();
                std::fs::copy(root.join("rpf").join(f), dir.join(to).join(f)).unwrap();
            }
            std::fs::remove_dir_all(root.join("rpf")).unwrap();
            link(&dir.join(to), &root.join("rpf"));
            for f in ["mine.rpf", "keep.old", "keep.partial"] {
                std::fs::write(dir.join(to).join(f), b"mine").unwrap();
            }
            let files = || snapshot(&g).into_iter().filter(|f| !f.0.starts_with("vicemods/")).collect::<Vec<_>>();
            let before = files();
            let names = || State::load(&root).unwrap().mods.iter().map(|m| State::name(m).to_string()).collect::<Vec<_>>();
            let e = uninstall(&ctx, &g, &root, "one").unwrap_err().to_string();
            assert!(e.contains("one stays installed: two requires one"), "{to}: {e}");
            assert_eq!(names(), ["one", "two"], "{to}");
            uninstall(&ctx, &g, &root, "two").unwrap_or_else(|e| panic!("{to}: {e:#}"));
            assert_eq!(names(), ["one"], "{to}");
            assert!(!root.join("vicerpf/packages/two").exists() && root.join("vicerpf/packages/one").is_dir(), "{to}");
            assert!(files() == before, "{to}: a file changed");
            assert!(redeploy(&ctx, &g, &root).is_err() && files() == before, "{to}");
            if to == "game" {
                uninstall(&ctx, &g, &root, "one").unwrap_or_else(|e| panic!("{to}: {e:#}"));
                assert!(names().is_empty() && files() == before, "{to}");
                continue;
            }
            // a real folder again
            #[cfg(windows)]
            std::fs::remove_dir(root.join("rpf")).unwrap();
            #[cfg(unix)]
            std::fs::remove_file(root.join("rpf")).unwrap();
            redeploy(&ctx, &g, &root).unwrap_or_else(|e| panic!("{to}: {e:#}"));
            assert_eq!(State::load(&root).unwrap().deployed, ["a.rpf"], "{to}");
            assert!(!root.join("rpf/b.rpf").exists() && root.join("rpf/a.rpf").is_file() && files() == before, "{to}");
            uninstall(&ctx, &g, &root, "one").unwrap_or_else(|e| panic!("{to}: {e:#}"));
            assert!(!root.join("rpf").exists() && files() == before, "{to}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The folders vicerpf keeps its list and packages in, and those a change that did not finish is undone in, are looked
    /// at before anything is put right: when one leads to the game's files, no command changes anything there.
    #[test]
    fn a_leftover_change_and_a_link() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-leftlink-{}", std::process::id()));
        let x = "pack/x.rpf";
        let mut cases = vec![("rpf/pack", true, x), ("rpf/pack", false, x), ("vicerpf", false, x), ("vicerpf/packages", false, x)];
        // (elsewhere '\\' is part of a name)
        if cfg!(windows) {
            cases.extend([("rpf/pack", true, r"pack\x.rpf"), ("rpf/pack", false, r"pack\x.rpf")]);
        }
        for (at, had, rel) in cases {
            let _ = std::fs::remove_dir_all(&dir);
            let g = game(&ctx, &dir);
            let (root, pack) = (g.join("vicemods"), g.join("pack"));
            install(&ctx, &g, &root, &a_mod(&dir, "one", &[("a.rpf/hello.txt", b"changed")]), false).unwrap();
            std::fs::create_dir_all(pack.join("other")).unwrap();
            for f in ["x.rpf", "x.rpf.old", "keep.partial", "other/file"] {
                std::fs::write(pack.join(f), b"the game's").unwrap();
            }
            if at == "rpf/pack" {
                if !had {
                    std::fs::remove_file(pack.join("x.rpf.old")).unwrap();
                }
                let mut st = State::load(&root).unwrap();
                st.undo = vec![(rel.into(), had)];
                st.save().unwrap();
            } else {
                if at == "vicerpf" {
                    std::fs::copy(root.join("vicerpf/mods.json"), pack.join("mods.json")).unwrap();
                }
                std::fs::remove_dir_all(root.join(at)).unwrap();
            }
            link(&pack, &root.join(at));
            let before = snapshot(&g);
            let what = format!("{at}, {had}, {rel}");
            let m = a_mod(&dir, "two", &[("a.rpf/w.xml", b"<w b='1'/>")]);
            let mut said = Vec::new();
            for r in [
                install(&ctx, &g, &root, &m, false).map(|_| ()),
                redeploy(&ctx, &g, &root).map(|_| ()),
                uninstall(&ctx, &g, &root, "one").map(|_| ()),
                order(&ctx, &g, &root, "one", 1).map(|_| ()),
                installed(&g, &root).map(|_| ()),
            ] {
                let e = format!("{:#}", r.expect_err(&what));
                assert!(e.contains("the game's"), "{what}: {e}");
                said.push(e);
            }
            for g in [Some(g.as_path()), None] {
                list(false, &root, g, &[]).unwrap_or_else(|e| panic!("{what}, list: {e:#}"));
            }
            // (the lock file is made where the list is, and stays with it)
            let after: Vec<_> = snapshot(&g).into_iter().filter(|f| !f.0.ends_with("/lock")).collect();
            assert!(after == before.into_iter().filter(|f| !f.0.ends_with("/lock")).collect::<Vec<_>>(), "{what}: a file changed");
            let l = format!("{} is a link: remove it", root.join("rpf").join("pack").display());
            assert!(at != "rpf/pack" || said.iter().all(|e| e.contains(&l)), "{what}: {said:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What this program prints when it runs the test `name` of this module again, with `VICERPF_TEST_AGAIN` set to `dir`.
    fn again(name: &str, dir: &Path) -> String {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        let o = cmd.args([&format!("mods::tests::{name}"), "--exact", "--nocapture"]).env("VICERPF_TEST_AGAIN", dir).output().unwrap();
        let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success() && said.contains("1 passed"), "{said}");
        said
    }

    /// An archive that is new to the mods folder does not go into the game's files either, by a link inside `rpf`.
    #[test]
    fn a_new_archive_and_a_link() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-newlink-{}", std::process::id()));
        for at in ["game", "game/vicemods", "mods"] {
            let _ = std::fs::remove_dir_all(&dir);
            let g = game(&ctx, &dir);
            let root = dir.join(at);
            for d in ["pack", "other"] {
                std::fs::create_dir_all(g.join(d)).unwrap();
            }
            std::fs::copy(g.join("a.rpf"), g.join("pack/x.rpf")).unwrap();
            std::fs::write(g.join("other/x.rpf.partial"), b"the game's").unwrap();
            link(&g.join("other"), &root.join("rpf/pack"));
            let before = snapshot(&g);
            let e = install(&ctx, &g, &root, &a_mod(&dir, "one", &[("pack/x.rpf/hello.txt", b"changed")]), false).expect_err(at);
            assert!(format!("{e:#}").contains("the output folder is the game's"), "{at}: {e:#}");
            let after: Vec<_> = snapshot(&g).into_iter().filter(|f| !f.0.ends_with("/lock")).collect();
            assert!(after == before, "{at}: a file changed");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Keeps the file `p` from being replaced until the returned function is called; it can be read. None as for `stuck`.
    fn unsavable(p: &Path) -> Option<Box<dyn FnOnce()>> {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // (1: others may read it)
            let f = std::fs::OpenOptions::new().read(true).share_mode(1).open(p).unwrap();
            Some(Box::new(move || drop(f)))
        }
        #[cfg(unix)]
        {
            stuck(p)
        }
    }

    /// Keeps the file `p` from getting another name until the returned function is called. None when that cannot be done (root).
    fn stuck(p: &Path) -> Option<Box<dyn FnOnce()>> {
        #[cfg(windows)]
        return crate::live::tests::hold(p);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let d = p.parent().unwrap().to_path_buf();
            let rights = |d: &Path, m| std::fs::set_permissions(d, std::fs::Permissions::from_mode(m)).unwrap();
            rights(&d, 0o555);
            let root = std::fs::write(d.join("try"), b"").is_ok();
            if root {
                let _ = std::fs::remove_file(d.join("try"));
                rights(&d, 0o755);
                println!("SKIPPED, not tested: root renames any file");
            }
            (!root).then(|| Box::new(move || rights(&d, 0o755)) as Box<dyn FnOnce()>)
        }
    }

    /// A start of `mod live` that fails: one archive that can't be put back does not keep the player's others from it, and
    /// each that is still moved aside is named.
    #[test]
    fn a_failed_live_puts_back_what_it_can() {
        let ctx = crate::modpack::tests::ctx();
        for what in ["link", "stuck"] {
            let dir = std::env::temp_dir().join(format!("vicerpf-livepart-{what}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let g = game(&ctx, &dir);
            for d in ["sub", "other"] {
                std::fs::create_dir_all(g.join(d)).unwrap();
            }
            std::fs::copy(g.join("a.rpf"), g.join("sub/c.rpf")).unwrap();
            let (root, m) = (dir.join("mods"), a_mod(&dir, "m1", &[INTO_A[0], EDIT[0], ("sub/c.rpf/hello.txt", b"new")]));
            let rpf = root.join("rpf");
            // a folder has the place of an archive, so not all can go in place
            std::fs::create_dir_all(rpf.join("b.rpf/x")).unwrap();
            std::fs::write(rpf.join("b.rpf/x/y"), b"y").unwrap();
            std::fs::write(rpf.join("a.rpf"), OWN).unwrap();
            if what == "stuck" {
                std::fs::create_dir_all(rpf.join("sub")).unwrap();
                std::fs::write(rpf.join("sub/c.rpf"), OWN).unwrap();
            }
            let before = snapshot(&g);
            let free = std::rc::Rc::new(std::cell::RefCell::new(None));
            let (free2, rpf2, away, other) = (free.clone(), rpf.clone(), dir.join("away"), g.join("other"));
            AT.set(Some(Box::new(move |s| match (what, s) {
                ("link", "moved a.rpf") => {
                    std::fs::rename(rpf2.join("sub"), &away).unwrap();
                    link(&other, &rpf2.join("sub"));
                }
                ("stuck", "moved sub/c.rpf") => *free2.borrow_mut() = stuck(&rpf2.join("sub/c.rpf.kept")),
                _ => {}
            })));
            let files = modpack::mod_files(&m, &mut Vec::new()).unwrap();
            let r = pack_live(&lock(&root).unwrap(), &ctx, &g, &root, &m, files, &rpf, &[]);
            AT.set(None);
            let e = format!("{:#}", r.unwrap_err());
            assert_eq!(std::fs::read(rpf.join("a.rpf")).unwrap(), OWN, "{what}: {e}");
            assert!(!rpf.join("a.rpf.kept").exists() && !e.contains("a.rpf.kept"), "{what}: {e}");
            assert!(snapshot(&g) == before, "{what}: a file of the game changed: {e}");
            let free = free.take();
            if what == "link" {
                assert!(e.contains(&format!("{} is a link: remove it", rpf.join("sub").display())), "{e}");
                std::fs::remove_dir(rpf.join("sub")).or_else(|_| std::fs::remove_file(rpf.join("sub"))).unwrap();
            } else if let Some(free) = free {
                assert!(e.contains("c.rpf.kept") && e.contains("Give it its old name back"), "{e}");
                free();
                assert_eq!(std::fs::read(rpf.join("sub/c.rpf.kept")).unwrap(), OWN);
            }
            // the next command does the rest
            std::fs::remove_dir_all(rpf.join("b.rpf")).unwrap();
            redeploy(&ctx, &g, &root).unwrap();
            assert_eq!(std::fs::read(rpf.join("a.rpf")).unwrap(), OWN, "{what}");
            assert!(what == "link" || std::fs::read(rpf.join("sub/c.rpf")).unwrap() == OWN);
            let st = State::load(&root).unwrap();
            assert!(st.packing.is_none() && st.moved.is_empty() && st.undo.is_empty(), "{what}");
            assert!(snapshot(&g) == before, "{what}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// What the window says of its first look: a change that can't be put right is said, a folder that is only no good is not
    /// (each command says that), and what the player has to do by hand is said.
    #[test]
    fn the_first_look_says_what_is_left_to_do() {
        let dir = std::env::temp_dir().join(format!("vicerpf-firstlook-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&crate::modpack::tests::ctx(), &dir);
        let (root, rpf) = (dir.join("mods"), dir.join("mods").join("rpf"));
        let list = |undo: Value| write_json(&root.join("vicerpf/mods.json"), &json!({ "mods": [], "undo": undo })).unwrap();
        std::fs::create_dir_all(root.join("vicerpf")).unwrap();
        std::fs::create_dir_all(g.join("other")).unwrap();
        // in the mods folder's own `rpf` this would be an old archive to remove
        std::fs::write(g.join("other/b.rpf.vicerpf-1.old"), OWN).unwrap();
        link(&g.join("other"), &rpf);
        let before = snapshot(&g);
        list(json!([]));
        assert_eq!(put_right_first(&root, &g), Some(Vec::new()));
        list(json!([["a.rpf", true]]));
        let said = put_right_first(&root, &g).unwrap();
        assert!(said.len() == 1 && said[0].contains("leads to the game's own files"), "{said:?}");
        assert!(snapshot(&g) == before);
        std::fs::remove_dir(&rpf).or_else(|_| std::fs::remove_file(&rpf)).unwrap();
        // an archive a stopped `mod pack` moved aside
        std::fs::create_dir_all(&rpf).unwrap();
        std::fs::write(rpf.join("a.rpf"), OWN).unwrap();
        let aside = rpf.join("a.rpf.vicerpf-pack-1.old");
        std::fs::rename(rpf.join("a.rpf"), &aside).unwrap();
        list(json!([]));
        let said = put_right_first(&root, &g).unwrap();
        assert!(said.len() == 1 && said[0].contains(&*aside.to_string_lossy()) && said[0].contains("give it its old name back"), "{said:?}");
        assert_eq!(std::fs::read(&aside).unwrap(), OWN);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// One file that can't get its name back when `mod live` stops does not keep the others from theirs, and it is named.
    #[test]
    fn give_back_goes_on_after_a_file_it_cannot_rename() {
        let dir = std::env::temp_dir().join(format!("vicerpf-giveback-{}", std::process::id()));
        for what in ["stuck", "game's"] {
            let _ = std::fs::remove_dir_all(&dir);
            let g = game(&crate::modpack::tests::ctx(), &dir);
            let (root, rpf) = (dir.join("mods"), dir.join("mods/rpf"));
            std::fs::create_dir_all(rpf.join("sub")).unwrap();
            for n in ["a.rpf.kept", "sub/c.rpf.kept"] {
                std::fs::write(rpf.join(n), OWN).unwrap();
            }
            let mut free = None;
            if what == "stuck" {
                free = stuck(&rpf.join("sub/c.rpf.kept"));
                if free.is_none() {
                    continue;
                }
            } else {
                std::fs::create_dir_all(g.join("other")).unwrap();
                std::fs::rename(rpf.join("sub/c.rpf.kept"), g.join("other/c.rpf.kept")).unwrap();
                std::fs::remove_dir(rpf.join("sub")).unwrap();
                link(&g.join("other"), &rpf.join("sub"));
            }
            let own = ["sub/c.rpf", "a.rpf"].map(|n| (n.to_string(), format!("{n}.kept"), true));
            let e = format!("{:#}", give_back(&g, &root, &own).unwrap_err());
            assert_eq!(std::fs::read(rpf.join("a.rpf")).unwrap(), OWN, "{what}: {e}");
            assert!(e.contains("c.rpf.kept") && e.contains("Give it its old name back") && !e.contains("a.rpf.kept"), "{what}: {e}");
            assert!(rpf.join("sub/c.rpf.kept").is_file() && !rpf.join("sub/c.rpf").exists(), "{what}");
            if let Some(free) = free {
                free();
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `mod pack` puts no archive in the game folder, also not a new one, but in a folder called `mods` there it does.
    #[test]
    fn pack_puts_no_new_archive_in_the_game() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-packnew-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        std::fs::create_dir_all(g.join("other")).unwrap();
        for n in ["partial", "old"] {
            std::fs::write(g.join("other").join(format!("a.rpf.{n}")), b"the game's").unwrap();
        }
        let before = snapshot(&g);
        let m = a_mod(&dir, "one", &[("a.rpf/hello.txt", b"changed")]);
        let pack = |out: &Path| modpack::pack_files(&ctx, &g, modpack::mod_files(&m, &mut Vec::new()).unwrap(), out);
        link(&g.join("other"), &dir.join("linked"));
        for out in [g.join("other"), g.join("none"), dir.join("linked")] {
            let e = pack(&out).expect_err(&out.display().to_string());
            assert!(e.is::<modpack::InGame>(), "{}: {e:#}", out.display());
            assert!(snapshot(&g) == before && !g.join("none").exists(), "{}", out.display());
        }
        for out in [g.join("mods"), g.join("mods/x"), g.join("vicemods/rpf"), dir.join("out")] {
            pack(&out).unwrap_or_else(|e| panic!("{}: {e:#}", out.display()));
            assert!(out.join("a.rpf").is_file());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The loader is a new file in the mods folder: a file that had its name keeps what is in it under its other name.
    #[test]
    fn the_loader_is_a_file_of_its_own() {
        let d = std::env::temp_dir().join(format!("vicerpf-ownloader-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (root, from, other, to) = (d.join("mods"), d.join("built.dll"), d.join("game.dll"), d.join("mods").join(LOADER));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&from, a_loader("1")).unwrap();
        std::fs::write(&other, b"the game's").unwrap();
        // somebody's own file, not one of ours on the way
        let kept = root.join(format!("{LOADER}.partial"));
        std::fs::write(&kept, b"kept").unwrap();
        type Put<'a> = &'a dyn Fn() -> Result<()>;
        let puts: [(&str, Put); 3] = [
            ("write_loader", &|| write_loader(&root, &a_loader("1")).map(|_| ())),
            ("install_loader", &|| install_loader(&root, &from).map(|_| ())),
            ("loader", &|| loader(&root, Some(&from), false)),
        ];
        for (what, put) in puts {
            let _ = std::fs::remove_file(&to);
            std::fs::hard_link(&other, &to).unwrap();
            put().unwrap();
            assert_eq!(std::fs::read(&to).unwrap(), a_loader("1"), "{what}");
            assert_eq!(std::fs::read(&other).unwrap(), b"the game's", "{what}");
            assert_eq!(std::fs::read(&kept).unwrap(), b"kept", "{what}");
            assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2, "{what}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// `mod list` says which installed mod has lost its pack.
    #[test]
    fn the_list_says_that_a_pack_is_gone() {
        if let Some(d) = std::env::var_os("VICERPF_TEST_AGAIN").map(PathBuf::from) {
            return list(false, &d.join("mods"), Some(&d.join("game")), &[]).unwrap();
        }
        let dir = std::env::temp_dir().join(format!("vicerpf-listgone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ctx = crate::modpack::tests::ctx();
        let (g, root, q) = (game(&ctx, &dir), dir.join("mods"), own::PLACES[0]);
        install(&ctx, &g, &root, &with_its_pack(&dir.join("made"), "peds", q, b"pack", &[("a.rpf/hello.txt", b"new")]), false).unwrap();
        let said = || again("the_list_says_that_a_pack_is_gone", &dir);
        assert!(!said().contains("the pack of peds"));
        std::fs::remove_file(root.join(q)).unwrap();
        let now = said();
        assert!(now.contains("warning: the pack of peds is not in "), "{now}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `uninstall` with a linked `rpf` names the archive left there, whatever letter case the mod has it in.
    #[cfg(windows)]
    #[test]
    fn what_is_left_is_named_in_any_letter_case() {
        let dir = match std::env::var_os("VICERPF_TEST_AGAIN") {
            Some(d) => PathBuf::from(d),
            None => std::env::temp_dir().join(format!("vicerpf-leftcase-{}", std::process::id())),
        };
        let (g, root) = (dir.join("game"), dir.join("game/vicemods"));
        let ctx = crate::modpack::tests::ctx();
        if std::env::var_os("VICERPF_TEST_AGAIN").is_some() {
            uninstall(&ctx, &g, &root, "one").unwrap();
            return;
        }
        let _ = std::fs::remove_dir_all(&dir);
        game(&ctx, &dir);
        install(&ctx, &g, &root, &a_mod(&dir, "one", &[("A.rpf/hello.txt", b"changed")]), false).unwrap();
        install(&ctx, &g, &root, &a_mod(&dir, "two", &[("b.rpf/new.txt", b"new")]), false).unwrap();
        assert_eq!(State::load(&root).unwrap().deployed.iter().filter(|d| *d == "A.rpf").count(), 1);
        std::fs::rename(root.join("rpf"), g.join("myrpf")).unwrap();
        link(&g.join("myrpf"), &root.join("rpf"));
        let said = again("what_is_left_is_named_in_any_letter_case", &dir);
        assert!(said.contains(&format!("left as they are: {}.", root.join("rpf").join("A.rpf").display())), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `mod list` without the game folder and with a linked `rpf` speaks of a change only when one did not finish.
    #[test]
    fn list_speaks_of_a_change_only_when_there_is_one() {
        if let Some(d) = std::env::var_os("VICERPF_TEST_AGAIN") {
            return list(false, &Path::new(&d).join("mods"), None, &[]).unwrap();
        }
        let dir = std::env::temp_dir().join(format!("vicerpf-listnote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ctx = crate::modpack::tests::ctx();
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        install(&ctx, &g, &root, &a_mod(&dir, "one", &[("a.rpf/hello.txt", b"changed")]), false).unwrap();
        std::fs::rename(root.join("rpf"), dir.join("elsewhere")).unwrap();
        link(&dir.join("elsewhere"), &root.join("rpf"));
        for unfinished in [false, true] {
            if unfinished {
                let mut st = State::load(&root).unwrap();
                st.undo = vec![("a.rpf".into(), true)];
                st.save().unwrap();
            }
            let said = again("list_speaks_of_a_change_only_when_there_is_one", &dir);
            assert!(said.contains("is a link, and where it may lead"), "{said}");
            assert_eq!(said.contains("the list is as it was before that change"), unfinished, "{said}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A mods folder given by the computer's own share: a linked `rpf` in it that leads into the game folder is refused.
    #[cfg(windows)]
    #[test]
    fn a_linked_rpf_by_a_share() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-sharelink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = game(&ctx, &dir);
        let m = a_mod(&dir, "one", &[("a.rpf/hello.txt", b"changed")]);
        for (at, to) in [("game/vicemods", "game/myrpf"), ("mods", "game")] {
            std::fs::create_dir_all(dir.join(to)).unwrap();
            link(&dir.join(to), &dir.join(at).join("rpf"));
            let before = snapshot(&g);
            for other in by_share(&dir) {
                let e = install(&ctx, &g, &other.join(at), &m, false).expect_err(at);
                assert!(format!("{e:#}").contains("choose a"), "{at}: {e:#}");
                assert!(snapshot(&g) == before, "{at}: a file changed");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The mods folder is free for the next command when a lock is dropped, also when another program still has the lock
    /// file open.
    #[test]
    fn a_dropped_lock_is_free() {
        let root = std::env::temp_dir().join(format!("vicerpf-lockfree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // (with no mods.json the lock file goes away with the lock)
        write_json(&root.join("vicerpf/mods.json"), &json!({})).unwrap();
        let held = lock(&root).unwrap();
        assert!(lock(&root).is_err());
        let open = held.file.try_clone().unwrap();
        drop(held);
        lock(&root).map(drop).unwrap();
        drop(open);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A lock is on the lock file that is there: when that was removed, or removed and made again, after a command opened it,
    /// the command locks the new one.
    #[test]
    fn a_lock_is_on_the_file_that_is_there() {
        let root = std::env::temp_dir().join(format!("vicerpf-lockfile-{}", std::process::id()));
        for again in [false, true] {
            let _ = std::fs::remove_dir_all(&root);
            let mut times = 0;
            let held = lock_with(&root, || {
                times += 1;
                if times == 1 {
                    std::fs::remove_file(root.join("vicerpf/lock")).unwrap();
                    if again {
                        std::fs::write(root.join("vicerpf/lock"), b"").unwrap();
                    }
                }
            }).unwrap();
            assert_eq!(times, 2);
            assert!(lock(&root).is_err(), "made again {again}: two locks at a time");
            drop(held);
            assert!(!root.exists());
        }
    }

    /// `dir` as other paths to it: through this PC's own drive share. One that can't be reached is left out, and the
    /// test run says so (written to stderr itself, as the output of a test that passes is not shown).
    #[cfg(windows)]
    pub(crate) fn by_share(dir: &Path) -> Vec<PathBuf> {
        let real = dir.canonicalize().unwrap().display().to_string();
        let real = real.trim_start_matches(r"\\?\");
        let all = ["localhost", "127.0.0.1"].map(|host| PathBuf::from(format!(r"\\{host}\{}$\{}", &real[..1], &real[3..])));
        all.into_iter().filter(|p| {
            let there = p.is_dir();
            if !there {
                let _ = writeln!(std::io::stderr(), "SKIPPED, not tested: {} can't be reached", p.display());
            }
            there
        }).collect()
    }

    /// A file that can't be replaced is still there: on a share, one that is open elsewhere.
    #[cfg(windows)]
    #[test]
    fn a_file_that_cannot_be_replaced_stays() {
        let dir = std::env::temp_dir().join(format!("vicerpf-stays-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.txt");
        for other in by_share(&dir).iter().chain([&dir]) {
            std::fs::write(&p, b"old").unwrap();
            // (the standard library shares a file it opens for deleting too)
            let open = std::fs::File::open(other.join("a.txt")).unwrap();
            let r = write_whole(&other.join("a.txt"), "partial", b"new");
            drop(open);
            let now = std::fs::read(&p).unwrap_or_else(|e| panic!("{}: gone ({e}), {r:?}", other.display()));
            assert_eq!(now, if r.is_ok() { b"new" } else { b"old" }, "{}: {r:?}", other.display());
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
            write_whole(&other.join("a.txt"), "partial", b"new").unwrap();
            assert_eq!(std::fs::read(&p).unwrap(), b"new");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The folders for zips and other tools' packages that this process has in the temp folder. The caller holds `one_temp`.
    pub fn left_in_temp() -> Vec<String> {
        let own = |n: &String| ["foreign", "foreign-check", "zip", "check-zip", "install"].iter().any(|k| n.starts_with(&format!("vicerpf-{k}-{}-", std::process::id())));
        std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().map(|d| d.file_name().to_string_lossy().into_owned()).filter(own).collect()
    }

    /// A game, a mods folder with one mod in it, and `victim.txt` beside them. The folder's own name ends in
    /// `.rpf`, so a path out of a package to the victim still looks like one into an archive.
    pub struct Field {
        pub ctx: Ctx,
        pub dir: PathBuf,
        g: PathBuf,
        pub root: PathBuf,
        _one: std::sync::MutexGuard<'static, ()>,
    }

    impl Field {
        pub fn new(tag: &str) -> Field {
            let _one = one_temp();
            let ctx = crate::modpack::tests::ctx();
            let dir = std::env::temp_dir().join(format!("vicerpf-{tag}-{}.rpf", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let g = game(&ctx, &dir);
            let root = dir.join("mods");
            std::fs::write(dir.join("victim.txt"), b"untouched").unwrap();
            install(&ctx, &g, &root, &a_mod(&dir, "first", &[("a.rpf/w.xml", b"<w b='1'/>")]), false).unwrap();
            Field { ctx, dir, g, root, _one }
        }

        /// Paths no package may give: each that leads somewhere leads to the victim (or, with a drive alone,
        /// into the build's `target`).
        pub fn hostile(&self) -> Vec<String> {
            let d = self.dir.file_name().unwrap().to_str().unwrap();
            let full = self.dir.join("victim.txt").to_str().unwrap().replace('\\', "/");
            let mut v = vec![
                format!("../{d}/victim.txt"),
                format!("a.rpf/../../{d}/victim.txt"),
                full.clone(),
                full.split_once(':').map_or(full.clone(), |x| x.1.to_string()),
                "C:target/none.rpf/victim.txt".into(),
                "C:/none.rpf/../victim.txt".into(),
                "//no-such-server.invalid/none.rpf/victim.txt".into(),
                format!("//?/{full}"),
            ];
            v.extend(v.clone().iter().map(|p| p.replace('/', "\\")));
            v.extend(["a.rpf/hello.txt:s", "a.rpf/CON", "a.rpf/nul.txt", "a.rpf/COM1.x", "a.rpf/LPT9"].map(String::from));
            v
        }

        fn package(&self, files: &[(&str, &str)]) -> PathBuf {
            let d = self.dir.join("pkg");
            let _ = std::fs::remove_dir_all(&d);
            for (f, b) in files {
                std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
                std::fs::write(d.join(f), b).unwrap();
            }
            d
        }

        /// `src` is refused by install and by check, with nothing written anywhere.
        fn refused(&self, src: &Path, what: &str) -> String {
            let before = snapshot(&self.dir);
            let i = if src.is_dir() { install(&self.ctx, &self.g, &self.root, src, false) } else { install_zip(&self.ctx, &self.g, &self.root, src, false) };
            let c = mod_check(&self.ctx, &self.g, src).map(|_| ());
            let after: Vec<_> = snapshot(&self.dir).into_iter().filter(|x| !before.contains(x)).map(|x| x.0).collect();
            assert!(after.is_empty(), "{what}: wrote {after:?}, install said {i:?}");
            assert!(snapshot(&self.dir) == before, "{what}: a file is gone");
            assert_eq!(std::fs::read(self.dir.join("victim.txt")).unwrap(), b"untouched", "{what}");
            assert!(!Path::new("target/none.rpf").exists(), "{what}: written through a drive");
            assert_eq!(left_in_temp(), Vec::<String>::new(), "{what}: left behind");
            let (i, c) = (format!("{:#}", i.expect_err(&format!("{what}: installed"))), format!("{:#}", c.expect_err(&format!("{what}: check passed it"))));
            assert!(!i.contains("no such file") && !c.contains("no such file"), "{what}: {i}");
            i
        }

        /// The same for the package as a folder and as a zip; another tool's is told to the player plainly.
        fn refused_both(&self, src: &Path, what: &str) {
            let mut said = vec![self.refused(src, what)];
            let files: Vec<(String, Vec<u8>)> = crate::modpack::files(src).unwrap().into_iter().map(|(r, p)| (r, std::fs::read(p).unwrap())).collect();
            let z = self.dir.join("pkg.zip");
            a_zip(&z, &files.iter().map(|(r, b)| (r.as_str(), b.as_slice())).collect::<Vec<_>>());
            said.push(self.refused(&z, &format!("{what}, as a zip")));
            std::fs::remove_file(z).unwrap();
            if !src.join(MANIFEST).is_file() {
                assert!(said.iter().all(|e| e.contains("nothing was installed")), "{what}: {said:?}");
            }
        }

        /// A forge9 mod.toml of the target archive `t` whose first entry is replaced by `file`.
        fn forge9(&self, name: &str, t: &str, file: &str) -> String {
            format!("[mod]\nname = {}\nversion = \"1\"\ntarget_archive = {}\n\n[[replace]]\nentry = 0\nfile = {}\n", json!(name), json!(t), json!(file))
        }
    }

    impl Drop for Field {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    pub fn lml(name: &str, to: &str, from: &str) -> String {
        format!("<EasyInstall><Name>{name}</Name><FileReplacement><GamePath>{to}</GamePath><FilePath>{from}</FilePath></FileReplacement></EasyInstall>")
    }

    /// A package that names a place outside its own folder, in any field and as a folder or a zip, is refused
    /// by install and by check before anything is written, made or removed.
    #[test]
    fn a_package_cannot_name_a_path_outside_its_folder() {
        // the text alone decides, so no disk or server is asked about a path that is refused
        for p in ["//no-such-server.invalid/s/x", "\\\\no-such-server.invalid\\s\\x", "\\\\?\\C:\\x", "a.rpf/\\\\no-such-server.invalid\\s\\x"] {
            assert!(!plain(p), "{p}");
        }
        let f = Field::new("paths");
        for p in f.hostile() {
            let (head, tail) = p.rsplit_once(['/', '\\']).unwrap();
            let or = |k: &str, v: Value| json!({ "schema": "openrage-mod/1", "id": "x", k: v }).to_string();
            let old = |v: Value| json!({ "format": "openrage-gta6-mod", "name": "x", "files": [v] }).to_string();
            let cases = [
                ("lml GamePath", "install.xml", lml("x", &p, "b.txt")),
                ("lml FilePath", "install.xml", lml("x", "a.rpf/hello.txt", &p)),
                ("openrage archive", "mod.json", or("archive_patches", json!([{ "archive": head, "row": [tail], "body": "b.txt" }]))),
                ("openrage row", "mod.json", or("archive_patches", json!([{ "archive": "a.rpf", "row": [p], "body": "b.txt" }]))),
                ("openrage row, in parts", "mod.json", or("archive_patches", json!([{ "archive": "a.rpf", "row": p.split(['/', '\\']).collect::<Vec<_>>(), "body": "b.txt" }]))),
                ("openrage body", "mod.json", or("archive_patches", json!([{ "archive": "a.rpf", "row": ["hello.txt"], "body": p }]))),
                ("openrage virtual", "mod.json", or("replacements", json!([{ "virtual": format!("files/{p}"), "source": "b.txt" }]))),
                ("openrage virtual under data", "mod.json", or("replacements", json!([{ "virtual": format!("data/a/{p}"), "source": "b.txt" }]))),
                ("openrage source", "mod.json", or("replacements", json!([{ "virtual": "data/a/hello.txt", "source": p }]))),
                ("openrage mounts", "mod.json", or("mounts", json!({ "files": head }))),
                ("older openrage archive", "mod.json", old(json!({ "archive": head, "row": [tail], "body": "b.txt" }))),
                ("older openrage row", "mod.json", old(json!({ "archive": "a.rpf", "row": [p], "body": "b.txt" }))),
                ("older openrage body", "mod.json", old(json!({ "archive": "a.rpf", "row": ["hello.txt"], "body": p }))),
                ("forge9 file", "mod.toml", f.forge9("x", "a.rpf", &p)),
                ("own files", MANIFEST, json!({ "name": "x", "build": "1.0.2.1", "files": ["a.rpf/hello.txt", p] }).to_string()),
            ];
            for (what, man, text) in cases {
                // the folder part of the names that only end badly is a plain mount
                if what == "openrage mounts" && head == "a.rpf" {
                    continue;
                }
                // one slash in front is the game folder's root: see `a_game_path_may_start_with_one_slash`
                if what == "lml GamePath" && p.starts_with(['/', '\\']) && plain(&p[1..].replace('\\', "/")) {
                    continue;
                }
                let src = f.package(&[(man, &text), ("b.txt", "evil"), ("a.rpf/hello.txt", "evil"), ("data/a/hello.txt", "evil")]);
                f.refused_both(&src, &format!("{what} {p:?}"));
            }
            // forge9's target: a path that starts with `..` or has a drive counts by its file name alone
            let t = p.replace('\\', "/");
            if !t.starts_with("..") && !t.contains(':') {
                f.refused_both(&f.package(&[("mod.toml", &f.forge9("x", &p, "b.txt")), ("b.txt", "evil")]), &format!("forge9 target_archive {p:?}"));
            }
            // a zip's own entry names
            let z = f.dir.join("entry.zip");
            let m = json!({ "name": "x", "build": "1.0.2.1", "files": ["a.rpf/hello.txt"] }).to_string();
            a_zip(&z, &[("vicerpf-mod.json", m.as_bytes()), ("a.rpf/hello.txt", b"evil"), (&p, b"evil")]);
            assert!(f.refused(&z, &format!("zip entry {p:?}")).contains("nothing was installed"));
            std::fs::remove_file(z).unwrap();
        }
    }

    /// LML's `GamePath` may start with one slash of either kind; two, a drive or a `..` after it are refused.
    #[test]
    fn a_game_path_may_start_with_one_slash() {
        let f = Field::new("slash");
        for p in ["//a.rpf/hello.txt", "\\\\a.rpf\\hello.txt", "/\\a.rpf/hello.txt", "/C:/a.rpf/hello.txt", "/../a.rpf/hello.txt", "\\..\\a.rpf\\hello.txt", "/a.rpf/../hello.txt", "/./a.rpf/hello.txt"] {
            f.refused_both(&f.package(&[("install.xml", &lml("x", p, "b.txt")), ("b.txt", "evil")]), p);
        }
        for (i, p) in ["/a.rpf/hello.txt", "\\a.rpf\\hello.txt"].into_iter().enumerate() {
            let src = f.package(&[("install.xml", &lml(&format!("s{i}"), p, "b.txt")), ("b.txt", p)]);
            mod_check(&f.ctx, &f.g, &src).unwrap();
            install(&f.ctx, &f.g, &f.root, &src, false).unwrap();
            assert_eq!(std::fs::read(f.root.join(format!("vicerpf/packages/s{i}/a.rpf/hello.txt"))).unwrap(), p.as_bytes(), "{p}");
        }
        // the full path of a file outside, without its drive, is one of the game's folder
        let full = f.dir.join("victim.txt").to_str().unwrap().replace('\\', "/");
        let p = &full[full.find('/').unwrap()..];
        let src = f.package(&[("install.xml", &lml("x", p, "b.txt")), ("b.txt", "evil")]);
        let before = snapshot(&f.dir);
        install(&f.ctx, &f.g, &f.root, &src, false).unwrap_err();
        assert!(snapshot(&f.dir) == before);
    }

    /// An openrage `virtual` that is not under `data/<device>/` or `files/` is left out with a warning, and the rest of the
    /// package installs.
    #[test]
    fn a_virtual_that_is_not_placed_is_left_out() {
        let f = Field::new("virtual");
        let or = |v: &str| json!({ "schema": "openrage-mod/1", "id": "v", "replacements": [{ "virtual": v, "source": "b.txt" }] }).to_string();
        for v in ["data/a/../../x", "data/../x/y", "files//x", "files/../x", "data\\a\\..\\x"] {
            f.refused_both(&f.package(&[("mod.json", &or(v)), ("b.txt", "evil"), ("data/a/hello.txt", "new")]), v);
        }
        for v in f.hostile().into_iter().chain(["/data/a/hello.txt", "platform:/hello.txt", "/files/a.rpf/hello.txt", "../data/a/hello.txt"].map(String::from)) {
            let src = f.package(&[("mod.json", &or(&v)), ("b.txt", "evil"), ("data/a/hello.txt", "new")]);
            let before = snapshot(&f.dir);
            mod_check(&f.ctx, &f.g, &src).unwrap();
            install(&f.ctx, &f.g, &f.root, &src, false).unwrap_or_else(|e| panic!("{v}: {e:#}"));
            let of = f.root.join("vicerpf/packages/v");
            let files: Vec<_> = crate::modpack::files(&of).unwrap().into_iter().map(|x| x.0).collect();
            assert_eq!(files, ["a.rpf/hello.txt", MANIFEST], "{v}");
            assert_eq!(std::fs::read(of.join("a.rpf/hello.txt")).unwrap(), b"new", "{v}");
            uninstall(&f.ctx, &f.g, &f.root, "v").unwrap();
            assert!(snapshot(&f.dir) == before, "{v}: a file outside the mod changed");
        }
        // a folder `own` of another tool's package holds no pack: the check passes it like the install, and nothing of it goes in
        let src = f.package(&[("mod.json", &or("files/own/rpf/common.rpf")), ("b.txt", "evil"), ("data/a/hello.txt", "new")]);
        mod_check(&f.ctx, &f.g, &src).unwrap();
        install(&f.ctx, &f.g, &f.root, &src, false).unwrap();
        assert!(!f.root.join("rpf/common.rpf").exists());
    }

    /// A `target_archive` with a `..` in it is refused, and nothing is written for it.
    #[test]
    fn a_target_archive_cannot_leave_the_game_folder() {
        let f = Field::new("target");
        let beside = std::env::temp_dir().join("game");
        // (one from another run may be there: then its files and their times stay as they are)
        let state = || beside.exists().then(|| crate::modpack::files(&beside).unwrap().into_iter().map(|(r, p)| (r, std::fs::metadata(p).unwrap().modified().unwrap())).collect::<Vec<_>>());
        let before = state();
        for t in ["x/../../game/a.rpf", "x\\..\\..\\game\\a.rpf", "x/../a.rpf"] {
            let one = f.forge9("x", t, "b.txt");
            let patch = one.replace("[[replace]]\nentry = 0\nfile = \"b.txt\"", "[[patch]]\npath = \"0\"\n[[patch.op]]\ntype = \"text\"\nfind = \"a\"\nreplace = \"b\"");
            for text in [one, patch] {
                f.refused_both(&f.package(&[("mod.toml", &text), ("b.txt", "evil")]), t);
                assert_eq!(state(), before, "{t}: written to {}", beside.display());
            }
        }
    }

    /// The name a package gives becomes a folder's: one that is not a plain folder name is refused.
    #[test]
    fn a_package_cannot_name_a_folder_outside_the_mods_folder() {
        let f = Field::new("names");
        let hello = ("a.rpf/hello.txt", "evil");
        for n in ["../x", "..\\x", "a/../../x", "/x", "C:x", "C:/x", "CON", "nul.txt", "..", "x."] {
            let mut cases = vec![
                ("mod.json", json!({ "schema": "openrage-mod/1", "id": n }).to_string()),
                ("mod.json", json!({ "format": "openrage-gta6-mod", "id": n, "files": [{ "archive": "a.rpf", "row": ["hello.txt"], "body": "a.rpf/hello.txt" }] }).to_string()),
                ("mod.toml", f.forge9(n, "a.rpf", "a.rpf/hello.txt")),
                (MANIFEST, json!({ "name": n, "build": "1.0.2.1", "files": ["a.rpf/hello.txt"] }).to_string()),
            ];
            // (an LML name has its other characters made '-', so only these are left to refuse)
            if n.starts_with('.') || !n.contains(['/', ':']) {
                cases.push(("install.xml", lml(n, "a.rpf/hello.txt", "a.rpf/hello.txt")));
            }
            for (man, text) in cases {
                f.refused_both(&f.package(&[(man, &text), hello, ("data/a/hello.txt", "evil")]), &format!("{man} name {n:?}"));
            }
        }
        // no name: the package folder's own
        for n in [".x", #[cfg(unix)] "C:x", #[cfg(unix)] "CON"] {
            for (man, text) in [("mod.json", json!({ "schema": "openrage-mod/1" }).to_string()), ("install.xml", lml("", "a.rpf/hello.txt", "a.rpf/hello.txt").replace("<Name></Name>", ""))] {
                if man == "install.xml" && n == "C:x" {
                    continue;
                }
                let src = f.dir.join(n);
                std::fs::rename(f.package(&[(man, &text), hello, ("data/a/hello.txt", "evil")]), &src).unwrap();
                f.refused(&src, &format!("{man} in the folder {n:?}"));
                std::fs::remove_dir_all(src).unwrap();
            }
        }
        install(&f.ctx, &f.g, &f.root, &f.package(&[("install.xml", &lml("C:x", "a.rpf/hello.txt", "a.rpf/hello.txt")), hello]), false).unwrap();
        assert!(f.root.join("vicerpf/packages/C-x/a.rpf/hello.txt").is_file());
        // `mod zip` names its file after the version
        let src = f.package(&[(MANIFEST, r#"{"name":"x","version":"/../../y","files":["a.rpf/hello.txt"]}"#), hello]);
        let before = snapshot(&f.dir);
        assert!(format!("{:#}", zip(&src, None).unwrap_err()).contains("version"));
        assert!(snapshot(&f.dir) == before);
    }

    /// A link or junction in a package brings nothing in from outside it: as the folder a file is taken from,
    /// as a mount, deeper in a mount, in a mod folder of vicerpf's own, and as an entry of a zip.
    #[test]
    fn a_package_cannot_reach_out_through_a_link() {
        let f = Field::new("links");
        let out = f.dir.join("outside");
        std::fs::create_dir_all(out.join("a")).unwrap();
        for p in ["hello.txt", "a/hello.txt"] {
            std::fs::write(out.join(p), b"secret").unwrap();
        }
        let or = |v: Value| {
            let mut m = json!({ "schema": "openrage-mod/1", "id": "x" });
            m.as_object_mut().unwrap().extend(v.as_object().unwrap().clone());
            m.to_string()
        };
        for (what, man, text, at) in [
            ("lml FilePath", "install.xml", lml("x", "a.rpf/hello.txt", "l/hello.txt"), "l"),
            ("openrage body", "mod.json", or(json!({ "archive_patches": [{ "archive": "a.rpf", "row": ["hello.txt"], "body": "l/hello.txt" }] })), "l"),
            ("openrage source", "mod.json", or(json!({ "replacements": [{ "virtual": "data/a/hello.txt", "source": "l/hello.txt" }] })), "l"),
            ("openrage default mount", "mod.json", or(json!({})), "data"),
            ("openrage named mount", "mod.json", or(json!({ "mounts": { "data": "l" } })), "l"),
            ("openrage under a linked folder", "mod.json", or(json!({ "mounts": { "files": "l/a" } })), "l"),
            ("openrage deeper in a mount", "mod.json", or(json!({})), "data/a"),
            ("older openrage body", "mod.json", json!({ "format": "openrage-gta6-mod", "name": "x", "files": [{ "archive": "a.rpf", "row": ["hello.txt"], "body": "l/hello.txt" }] }).to_string(), "l"),
            ("forge9 file", "mod.toml", f.forge9("x", "a.rpf", "l/hello.txt"), "l"),
            ("own files", MANIFEST, json!({ "name": "x", "build": "1.0.2.1", "files": ["a.rpf/hello.txt"] }).to_string(), "a.rpf"),
        ] {
            let src = f.package(&[(man, &text)]);
            link(&out, &src.join(at));
            assert!(f.refused(&src, what).contains("link or junction"), "{what}");
            // (the link alone, so that no cleanup goes through it)
            std::fs::remove_dir(src.join(at)).or_else(|_| std::fs::remove_file(src.join(at))).unwrap();
        }
        let z = f.dir.join("l.zip");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&z).unwrap());
        w.add_symlink("a.rpf", "../outside", zip::write::SimpleFileOptions::default()).unwrap();
        w.finish().unwrap();
        assert!(f.refused(&z, "a link in a zip").contains("is a link"));
        assert_eq!(std::fs::read(out.join("hello.txt")).unwrap(), b"secret");
    }

    /// A package folder reached through a link installs, with a mount that is the folder itself; a link in it is still refused.
    #[test]
    fn a_linked_package_folder_installs() {
        let f = Field::new("linkpkg");
        for (i, mount) in ["", ".", "./"].into_iter().enumerate() {
            let m = json!({ "schema": "openrage-mod/1", "id": format!("p{i}"), "mounts": { "data": mount } }).to_string();
            let src = f.package(&[("mod.json", &m), ("a/hello.txt", "new")]);
            let by = f.dir.join(format!("by{i}"));
            link(&src, &by);
            mod_check(&f.ctx, &f.g, &by).unwrap();
            install(&f.ctx, &f.g, &f.root, &by, false).unwrap();
            assert_eq!(std::fs::read(f.root.join(format!("vicerpf/packages/p{i}/a.rpf/hello.txt"))).unwrap(), b"new", "{mount:?}");
            // a link below it, seen from the same linked folder
            let out = f.dir.join("outside");
            std::fs::create_dir_all(&out).unwrap();
            std::fs::write(out.join("hello.txt"), b"secret").unwrap();
            link(&out, &src.join("b"));
            assert!(f.refused(&by, mount).contains("link or junction"), "{mount:?}");
            let m = json!({ "schema": "openrage-mod/1", "id": "q", "mounts": { "data": "./b" } }).to_string();
            std::fs::write(src.join("mod.json"), m).unwrap();
            assert!(f.refused(&by, mount).contains("link or junction"), "{mount:?}");
            for l in [src.join("b"), by] {
                std::fs::remove_dir(&l).or_else(|_| std::fs::remove_file(&l)).unwrap();
            }
        }
    }

    /// A manifest that is a link is refused before it is read.
    #[test]
    fn a_manifest_that_is_a_link_is_refused() {
        let f = Field::new("manlink");
        for (man, text) in [
            (MANIFEST, json!({ "name": "x", "build": "1.0.2.1", "files": ["a.rpf/hello.txt"] }).to_string()),
            ("mod.json", json!({ "schema": "openrage-mod/1", "id": "x" }).to_string()),
            ("install.xml", lml("x", "a.rpf/hello.txt", "a.rpf/hello.txt")),
            ("mod.toml", f.forge9("x", "a.rpf", "a.rpf/hello.txt")),
        ] {
            let src = f.package(&[("a.rpf/hello.txt", "new"), ("data/a/hello.txt", "new")]);
            let to = f.dir.join("elsewhere.txt");
            std::fs::write(&to, text).unwrap();
            #[cfg(windows)]
            let made = std::os::windows::fs::symlink_file(&to, src.join(man));
            #[cfg(unix)]
            let made = std::os::unix::fs::symlink(&to, src.join(man));
            if made.is_err() {
                return eprintln!("skipped: no right to make a link to a file here");
            }
            for r in [install(&f.ctx, &f.g, &f.root, &src, false).map(|_| ()), mod_check(&f.ctx, &f.g, &src).map(|_| ()), crate::modpack::mod_files(&src, &mut vec![]).map(|_| ())].into_iter().take(if man == MANIFEST { 3 } else { 2 }) {
                assert!(format!("{:#}", r.unwrap_err()).contains(&format!("{man} is a link or junction")), "{man}");
            }
        }
    }

    /// A mount may be the package folder itself or any plain folder in it, written either way.
    #[test]
    fn a_mount_inside_the_package_still_installs() {
        let f = Field::new("mounts");
        for (i, (mount, at)) in [("", ""), (".", ""), ("./data", "data/"), ("data/", "data/"), ("in/side", "in/side/"), ("in\\side", "in/side/")].into_iter().enumerate() {
            let m = json!({ "schema": "openrage-mod/1", "id": format!("m{i}"), "mounts": { "data": mount } }).to_string();
            let src = f.package(&[("mod.json", &m), (&format!("{at}a/hello.txt"), mount)]);
            mod_check(&f.ctx, &f.g, &src).unwrap();
            install(&f.ctx, &f.g, &f.root, &src, false).unwrap();
            assert_eq!(std::fs::read(f.root.join(format!("vicerpf/packages/m{i}/a.rpf/hello.txt"))).unwrap(), mount.as_bytes(), "{mount:?}");
        }
    }

    /// A streamed file with `len` (a multiple of 16) bytes `b`, with the header the loader reads.
    pub(crate) fn a_stream(b: u8, len: usize) -> Vec<u8> {
        write::loose_resource(&[5, 0, 0, 0, 0, 0, 0, 0], &vec![b; len], Some(len as u64)).unwrap()
    }

    /// The mods folder without the lock's file, which a command may leave.
    fn unlocked(root: &Path) -> Vec<(String, Vec<u8>)> {
        snapshot(root).into_iter().filter(|f| f.0 != "vicerpf/lock").collect()
    }

    /// Fails the install of `src` at each step. The folder is as it was after the failure, and so is one where the
    /// command stopped there, once the next command has run.
    fn fails_at_each_step(ctx: &Ctx, g: &Path, root: &Path, src: &Path, dir: &Path) {
        let before = unlocked(root);
        for n in 1..=4 {
            let copy = dir.join(format!("stopped-{n}"));
            let _ = std::fs::remove_dir_all(&copy);
            STOP.set(Some((n, copy.clone())));
            let e = format!("{:#}", install(ctx, g, root, src, false).err().expect("the install fails"));
            assert!(e.contains(&format!("stopped at step {n}")), "{e}");
            assert!(unlocked(root) == before, "failed at step {n}");
            assert!(unlocked(&copy) != before, "step {n} is in the middle of the install");
            list(false, &copy, None, &[]).unwrap();
            assert!(unlocked(&copy) == before, "stopped at step {n}");
        }
    }

    /// An upgrade of a mod with only streamed files, which changes no archive, that fails or stops leaves the old one:
    /// its package, its loose folder and the list.
    #[test]
    fn a_stream_only_upgrade_that_fails_or_stops_leaves_the_old_mod() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-streamupgrade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let (one, two) = (a_stream(1, 16), a_stream(2, 32));
        install(&ctx, &g, &root, &a_mod(&dir, "models", &[("stream/x.zft", &one), ("stream/y.zft", &one)]), false).unwrap();
        let loose = |n: &str| std::fs::read(root.join("loose/models/stream").join(n)).ok();
        assert_eq!((loose("x.zft"), loose("y.zft")), (Some(one.clone()), Some(one.clone())));
        let new = a_mod(&dir.join("v2"), "models", &[("stream/x.zft", &two), ("stream/z.zft", &two)]);
        fails_at_each_step(&ctx, &g, &root, &new, &dir);
        assert_eq!((loose("x.zft"), loose("y.zft"), loose("z.zft")), (Some(one.clone()), Some(one), None));
        install(&ctx, &g, &root, &new, false).unwrap();
        assert_eq!((loose("x.zft"), loose("y.zft"), loose("z.zft")), (Some(two.clone()), None, Some(two)));
        assert!(!root.join("vicerpf/packages/models~old").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The same for a new mod: into an empty folder, and beside another one.
    #[test]
    fn a_new_stream_only_mod_that_fails_or_stops_leaves_nothing() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-streamnew-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        let data = a_stream(1, 16);
        let new = a_mod(&dir, "models", &[("stream/x.zft", &data)]);
        fails_at_each_step(&ctx, &g, &root, &new, &dir);
        assert!(unlocked(&root).is_empty());
        install(&ctx, &g, &root, &a_mod(&dir, "other", &[("stream/y.zft", &data), ("a.rpf/hello.txt", b"mod")]), false).unwrap();
        fails_at_each_step(&ctx, &g, &root, &new, &dir);
        assert!(!root.join("loose/models").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Only `stream` in a mod's loose folder is vicerpf's: a file the person put next to it stays, and the mod can go
    /// in again. A name in loose.json that leads out of `loose` removes nothing.
    #[test]
    fn a_file_of_your_own_next_to_stream_stays() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-looseown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root, data) = (game(&ctx, &dir), dir.join("mods"), a_stream(1, 16));
        let (own, stream) = (root.join("loose/models/common/a.txt"), root.join("loose/models/stream"));
        let new = |v: &str, f: &str| a_mod(&dir.join(v), "models", &[(f, &data)]);
        install(&ctx, &g, &root, &new("v1", "stream/x.zft"), false).unwrap();
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, "mine").unwrap();
        install(&ctx, &g, &root, &new("v2", "stream/y.zft"), false).unwrap();
        assert!(own.is_file() && !stream.join("x.zft").exists() && stream.join("y.zft").is_file());
        uninstall(&ctx, &g, &root, "models").unwrap();
        assert!(own.is_file() && !stream.exists());
        install(&ctx, &g, &root, &new("v3", "stream/x.zft"), false).unwrap();
        assert!(own.is_file() && stream.join("x.zft").is_file());
        // an empty stream folder is in nobody's way
        uninstall(&ctx, &g, &root, "models").unwrap();
        std::fs::create_dir_all(&stream).unwrap();
        install(&ctx, &g, &root, &new("v3b", "stream/x.zft"), false).unwrap();
        assert!(stream.join("x.zft").is_file());
        // one with files vicerpf did not put there is not touched
        uninstall(&ctx, &g, &root, "models").unwrap();
        std::fs::create_dir_all(&stream).unwrap();
        std::fs::write(stream.join("mine.zft"), &data).unwrap();
        let e = format!("{:#}", install(&ctx, &g, &root, &new("v4", "stream/x.zft"), false).err().unwrap());
        assert!(e.contains("not from vicerpf") && stream.join("mine.zft").is_file(), "{e}");
        let out = dir.join("out/stream/keep.txt");
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        std::fs::write(&out, "keep").unwrap();
        write_json(&root.join("vicerpf/loose.json"), &json!({ "../../out": ["keep.txt"], "models": ["../../../../out/stream/keep.txt"] })).unwrap();
        list(false, &root, None, &[]).unwrap();
        assert!(out.is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file the person put in the `stream` folder of an installed mod stays through every command, and so does what a
    /// link there leads to.
    #[test]
    fn a_file_of_your_own_in_stream_stays() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-streamown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root, data) = (game(&ctx, &dir), dir.join("mods"), a_stream(1, 16));
        let stream = root.join("loose/models/stream");
        let (own, sub) = (stream.join("mine.zft"), stream.join("more/mine.zft"));
        let new = |v: &str, f: &str| a_mod(&dir.join(v), "models", &[(f, &data)]);
        let mine = || std::fs::read(&own).is_ok_and(|b| b == b"mine") && std::fs::read(&sub).is_ok_and(|b| b == b"mine");
        install(&ctx, &g, &root, &new("v1", "stream/x.zft"), false).unwrap();
        std::fs::create_dir_all(sub.parent().unwrap()).unwrap();
        std::fs::write(&own, "mine").unwrap();
        std::fs::write(&sub, "mine").unwrap();
        list(false, &root, None, &[]).unwrap();
        assert!(mine() && stream.join("x.zft").is_file());
        install(&ctx, &g, &root, &new("v2", "stream/y.zft"), false).unwrap();
        assert!(mine() && !stream.join("x.zft").exists() && stream.join("y.zft").is_file());
        // a version that has a file of that name does not go in over it
        let before = unlocked(&root);
        let e = format!("{:#}", install(&ctx, &g, &root, &new("v3", "stream/mine.zft"), false).err().unwrap());
        assert!(e.contains("mine.zft is there and not from vicerpf") && unlocked(&root) == before, "{e}");
        let notes = uninstall(&ctx, &g, &root, "models").unwrap();
        assert!(mine() && !stream.join("y.zft").exists() && !root.join("vicerpf/loose.json").exists());
        assert!(notes.iter().any(|n| n.contains("has files of your own")), "{notes:?}");
        std::fs::remove_dir_all(root.join("loose")).unwrap();
        // the mod's folder is a link to another one now
        install(&ctx, &g, &root, &new("v4", "stream/x.zft"), false).unwrap();
        let other = dir.join("other");
        std::fs::create_dir_all(other.join("stream")).unwrap();
        std::fs::write(other.join("stream/x.zft"), "mine").unwrap();
        std::fs::remove_dir_all(root.join("loose/models")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&other, root.join("loose/models")).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(root.join("loose").join("models")).arg(&other).output().unwrap().status.success());
        list(false, &root, None, &[]).unwrap();
        assert!(install(&ctx, &g, &root, &new("v5", "stream/y.zft"), false).is_err());
        let notes = uninstall(&ctx, &g, &root, "models").unwrap();
        assert!(notes.iter().any(|n| n.contains("it is a link")), "{notes:?}");
        assert_eq!(std::fs::read(other.join("stream/x.zft")).unwrap(), b"mine");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A list of streamed files that can't be read is said, and no file goes. With the folders moved away as the message
    /// says, the next command puts the mod's files back.
    #[test]
    fn a_broken_list_of_streamed_files_is_said() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-loosebroken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root, data) = (game(&ctx, &dir), dir.join("mods"), a_stream(1, 16));
        install(&ctx, &g, &root, &a_mod(&dir, "models", &[("stream/x.zft", &data)]), false).unwrap();
        let (list_file, file) = (root.join("vicerpf/loose.json"), root.join("loose/models/stream/x.zft"));
        std::fs::write(&list_file, "{").unwrap();
        let said = |name: &str| {
            let i = install(&ctx, &g, &root, &a_mod(&dir, name, &[("a.rpf/hello.txt", b"mod")]), false).unwrap();
            i.notes.iter().filter(|n| n.contains("loose.json can't be read")).count()
        };
        assert_eq!(said("other"), 1);
        assert!(file.is_file());
        // the list stays as it is, or nobody would know about x.zft after the next mod with streamed files
        install(&ctx, &g, &root, &a_mod(&dir, "more", &[("stream/y.zft", &data)]), false).unwrap();
        let more = root.join("loose/more/stream/y.zft");
        assert!(!more.exists() && std::fs::read(&list_file).unwrap() == b"{");
        std::fs::remove_file(&list_file).unwrap();
        std::fs::rename(root.join("loose/models"), dir.join("away")).unwrap();
        list(false, &root, None, &[]).unwrap();
        assert!(more.is_file());
        assert_eq!((std::fs::read(&file).unwrap(), said("third")), (data, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A streamed file that can't be put in place is in the notes, which the window shows.
    #[test]
    fn a_streamed_file_that_cannot_go_in_is_in_the_notes() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-streamnote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root, data) = (game(&ctx, &dir), dir.join("mods"), a_stream(1, 16));
        install(&ctx, &g, &root, &a_mod(&dir, "models", &[("stream/x.zft", &data)]), false).unwrap();
        // a folder where the file goes
        let file = root.join("loose/models/stream/x.zft");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("in the way")).unwrap();
        let i = install(&ctx, &g, &root, &a_mod(&dir, "other", &[("a.rpf/hello.txt", b"mod")]), false).unwrap();
        assert_eq!(i.notes.iter().filter(|n| n.contains("x.zft") && n.contains("Close the game")).count(), 1, "{:?}", i.notes);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A folder spelled `Stream` is read as `stream` is.
    #[test]
    fn a_stream_folder_in_any_case_is_put_in_place() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-streamcase-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root, data) = (game(&ctx, &dir), dir.join("mods"), a_stream(1, 16));
        install(&ctx, &g, &root, &a_mod(&dir, "models", &[("Stream/x.zft", &data)]), false).unwrap();
        assert_eq!(std::fs::read(root.join("loose/models/stream/x.zft")).unwrap(), data);
        uninstall(&ctx, &g, &root, "models").unwrap();
        assert!(!root.join("loose").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `cars` in a manifest may be another tool's: only a list of names is read.
    #[test]
    fn another_shape_of_cars_is_ignored() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-carshape-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        for (i, cars) in [json!(3), json!({ "a": 1 }), json!(["x"]), json!([{ "name": 5 }]), Value::Null].into_iter().enumerate() {
            let src = a_mod(&dir, &format!("m{i}"), &[("a.rpf/hello.txt", b"x")]);
            let mut m = read_json(&src.join(MANIFEST)).unwrap();
            m["cars"] = cars.clone();
            write_json(&src.join(MANIFEST), &m).unwrap();
            install(&ctx, &g, &root, &src, false).unwrap_or_else(|e| panic!("{cars}: {e:#}"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A content file as the game's: 2 car models, their 2 car files and `more` ones, and 2 class files.
    fn car_content(more: usize) -> Vec<u8> {
        use crate::pso::tests::{far, psin, short};
        let mut files = vec!["fast/vehicleinfo".to_string(), "x/y".into()];
        files.extend((0..more).map(|i| format!("c{i}/x")));
        let lists = [vec!["fast".to_string(), "other".into()], files, vec!["one/one".into(), "two/two".into()]];
        let members: &[_] = &[(0x8FAF_0800, 0, 92, 3, 0), (0xBDA5_F9F5, 16, 92, 3, 0), (0x7DF6_A53C, 32, 92, 3, 0), (0x100, 0, 68, 0, 0)];
        let value = |t: &String| if t.len() < 15 { short(t) } else { far(5, 0, t.len() as u16) };
        let mut blocks: Vec<(u32, Vec<u8>)> = lists.iter().map(|l| (0x44, l.iter().flat_map(value).collect())).collect();
        let head = |(l, b): (&Vec<String>, u64)| [&(l.len() as u32).to_le_bytes()[..], &(l.len() as u32).to_le_bytes(), &b.to_le_bytes()].concat();
        blocks.push((0xF2, lists.iter().zip(1..).flat_map(head).collect()));
        blocks.push((0x10, b"fast/vehicleinfo\0".to_vec()));
        psin(&blocks, &[(0xF2, 48, members)], 4)
    }

    /// A game with that content file in `packs.rpf`.
    pub(crate) fn car_game(dir: &Path) -> (Ctx, PathBuf) {
        use crate::modpack::tests::archive;
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let mut exts = vec![""; 12];
        (exts[0], exts[11]) = ("rpf", "zmt");
        let mut ctx = Ctx { exe: vicerpf_core::exe::Exe::with_exts(&exts), ..crate::modpack::tests::ctx() };
        ctx.names.add("packs/base/data/vehicles/vehicle_metadata");
        let g = game(&ctx, dir);
        let (cols, inner) = ([(COL_LOC, 24), (COL_NAME, 8)], dir.join("m.rpf"));
        archive(&ctx, &inner, &cols, vec![("vehiclecontent", Some(11), car_content(0)), ("stock.txt", None, b"stock".to_vec())]);
        archive(&ctx, &g.join("packs.rpf"), &cols, vec![("packs/base/data/vehicles/vehicle_metadata", Some(0), std::fs::read(&inner).unwrap())]);
        (ctx, g)
    }

    /// The cars are counted in the content file an install would write, however a mod adds them: the game has 2 here, so
    /// 348 more fit.
    #[test]
    fn more_cars_than_the_game_has_room_for_are_refused() {
        for small in [false, true] {
            let dir = std::env::temp_dir().join(format!("vicerpf-carroom-{small}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let (ctx, g) = if small { small_game(&dir, 1) } else { car_game(&dir) };
            too_many_cars(&ctx, &g, &dir, small);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    fn too_many_cars(ctx: &Ctx, g: &Path, dir: &Path, small: bool) {
        let root = dir.join("mods");
        let whole = format!("{}/vehiclecontent.zmt", newcar::METADATA);
        let items = |n: usize| (0..n).map(|i| format!("<Item>c{i}/x</Item>")).collect::<String>();
        let patch = |name: &str, p: Value| a_mod(dir, name, &[(&newcar::content_file(), &serde_json::to_vec(&json!({ "patches": [p] })).unwrap())]);
        let list = |n: usize| format!("<_0xBDA5F9F5 n=\"{}\"><Item>fast/vehicleinfo</Item><Item>x/y</Item>{}</_0xBDA5F9F5>", n + 2, items(n));
        let ways = |n: usize| [
            patch(&format!("add{n}"), json!({ "xpath": "/*/_0xBDA5F9F5", "add": items(n) })),
            patch(&format!("any{n}"), json!({ "xpath": "/*/*[2]", "add": items(n) })),
            patch(&format!("list{n}"), json!({ "xpath": "/*/_0xBDA5F9F5", "replace": list(n) })),
            a_mod(dir, &format!("file{n}"), &[(&whole, &car_content(n))]),
        ];
        install(ctx, g, &root, &a_mod(dir, "first", &[("a.rpf/hello.txt", b"x")]), false).unwrap();
        let before = unlocked(&root);
        for src in ways(349) {
            let e = format!("{:#}", install(ctx, g, &root, &src, false).err().unwrap_or_else(|| panic!("{} went in", src.display())));
            assert!(e.contains("room for 350 cars") && e.contains("there would be 351"), "{}: {e}", src.display());
            assert!(unlocked(&root) == before, "{}", src.display());
        }
        for (src, name) in ways(348).iter().zip(["add348", "any348", "list348", "file348"]) {
            install(ctx, g, &root, src, false).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            assert_eq!(root.join("rpf/packs.rpf").exists(), !small, "{name}");
            // one more, in a mod of its own
            let e = format!("{:#}", install(ctx, g, &root, &patch("more", json!({ "xpath": "/*/_0xBDA5F9F5", "add": "<Item>more/x</Item>" })), false).err().unwrap());
            assert!(e.contains("there would be 351"), "{name}: {e}");
            uninstall(ctx, g, &root, name).unwrap();
        }
    }

    const LINE: &str = "$(target)/packs/base/data/vehicles/vehicle_metadata.rpf";

    /// `car_game` with the change set that names the car lists, `lines` times, and an archive of its own for `script.rpf`
    /// and `data.rpf`.
    pub(crate) fn small_game(dir: &Path, lines: usize) -> (Ctx, PathBuf) {
        use crate::modpack::tests::archive;
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let (mut ctx, g) = car_game(dir);
        for n in ["changesets/ccs_core_vehicle.meta", "vicerpf/addon/vehicle_metadata"] {
            ctx.names.add(n);
        }
        for (n, own) in [("script.rpf", "scripts.txt"), ("data.rpf", "data.txt")] {
            archive(&ctx, &g.join(n), &[(COL_LOC, 24), (COL_NAME, 8)], vec![(own, None, own.as_bytes().to_vec())]);
        }
        change_set(&ctx, &g, lines);
        (ctx, g)
    }

    fn change_set(ctx: &Ctx, g: &Path, lines: usize) {
        use crate::modpack::tests::archive;
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let set = format!("<a>\n{}</a>\n", format!("  <Item>{LINE}</Item>\n").repeat(lines));
        archive(ctx, &g.join("common.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], vec![("common.txt", None, b"c".to_vec()), (modpack::CHANGE_SET, None, set.into_bytes())]);
    }

    /// A mod that adds the car `name`: its line in the lists, a file in `data.rpf` for its handling and its model.
    pub(crate) fn a_car_mod(dir: &Path, name: &str) -> PathBuf {
        let patch = json!({ "patches": [{ "xpath": "/*/_0xBDA5F9F5", "add": format!("<Item>{name}/vehicleinfo</Item>") }] });
        a_mod(dir, name, &[(&newcar::content_file(), &serde_json::to_vec(&patch).unwrap()), (&format!("data.rpf/{name}.txt"), name.as_bytes()), (&format!("stream/{name}.zft"), &a_stream(1, 16))])
    }

    fn reads_entry(ctx: &Ctx, archive: &Path, name: &str) -> Option<Vec<u8>> {
        let a = vicerpf_core::rpf::Archive::open(&ctx.exe, archive).ok()?;
        let e = a.entries.iter().find(|e| ctx.names_entry(name, e))?;
        Some(a.read(&ctx.exe, e).unwrap())
    }

    /// The added cars the game would see in the mods folder, and whether they are in the copy. A game that starts has what
    /// its change set names, and every car it lists has its handling and its model.
    fn cars_seen(ctx: &Ctx, root: &Path, at: &str) -> (Vec<String>, bool) {
        cars_seen_but(ctx, root, at, None)
    }

    /// The same with the car `live` of a mod that is not installed: `mod live` leaves its model out, and says so.
    fn cars_seen_but(ctx: &Ctx, root: &Path, at: &str, live: Option<&str>) -> (Vec<String>, bool) {
        let rpf = root.join("rpf");
        copies_are_there(ctx, &rpf, at);
        let set = reads_entry(ctx, &rpf.join("common.rpf"), modpack::CHANGE_SET).map(|b| String::from_utf8(b).unwrap());
        let small = set.is_some_and(|s| s.contains(modpack::COPY));
        let (packs, inner) = newcar::METADATA.split_once('/').unwrap();
        let (file, inner) = if small { (rpf.join(modpack::SCRIPT), modpack::COPY) } else { (rpf.join(packs), inner) };
        if !small && !file.is_file() {
            return (Vec::new(), false);
        }
        assert!(file.is_file(), "{at}: the change set names a copy and there is no {}", file.display());
        let (_, files) = car_lists(ctx, &file, inner).unwrap().unwrap_or_else(|| panic!("{at}: {} has no car lists", file.display()));
        let cars: Vec<String> = files.iter().filter_map(|f| f.strip_suffix("/vehicleinfo")).filter(|c| *c != "fast").map(String::from).collect();
        if small {
            for c in &cars {
                assert!(reads_entry(ctx, &rpf.join("data.rpf"), &format!("{c}.txt")).is_some(), "{at}: {c} is listed without its handling");
                assert!(live == Some(c) || root.join(format!("loose/{c}/stream/{c}.zft")).is_file(), "{at}: {c} is listed without its model");
            }
        }
        (cars, small)
    }

    /// Runs `f`, which changes `root`, and looks at what a stop before each of its moves and removals leaves: a game that
    /// starts, and once the next command has put it in order the folder as it was before or as it is after. The same for a
    /// stop in that command.
    fn at_every_stop(ctx: &Ctx, root: &Path, dir: &Path, what: &str, f: impl FnOnce()) {
        let to = dir.join("stops");
        let _ = std::fs::remove_dir_all(&to);
        let before = unlocked(root);
        EACH.set(Some((root.to_path_buf(), to.clone(), 0)));
        f();
        let n = EACH.take().unwrap().2;
        let after = unlocked(root);
        assert!(n > 3, "{what}: {n} steps");
        cars_seen(ctx, root, what);
        let whole = |r: &Path, at: &str| {
            let now = unlocked(r);
            let names = |s: &[(String, Vec<u8>)]| s.iter().map(|f| format!("{} {}", f.0, f.1.len())).collect::<Vec<_>>();
            // (an archive that was put back goes off the list of those written in place, see `tidy`)
            let same = |then: &[(String, Vec<u8>)]| {
                let is_list = |f: &&(String, Vec<u8>)| f.0.ends_with(modpack::SIGNED);
                let lines = |s: &[(String, Vec<u8>)]| s.iter().filter(is_list).flat_map(|f| String::from_utf8_lossy(&f.1).lines().map(String::from).collect::<Vec<_>>()).collect::<Vec<_>>();
                now.iter().filter(|f| !is_list(f)).eq(then.iter().filter(|f| !is_list(f))) && lines(&now).iter().all(|l| lines(then).contains(l))
            };
            assert!(same(&before) || same(&after), "{at}: {:?}\nbefore {:?}\nafter {:?}", names(&now), names(&before), names(&after));
            cars_seen(ctx, r, at);
        };
        for i in 0..n {
            let (stop, at) = (to.join(i.to_string()), format!("{what}, stop {i} of {n}"));
            cars_seen(ctx, &stop, &at);
            let again = to.join(format!("{i}-again"));
            EACH.set(Some((stop.clone(), again.clone(), 0)));
            list(false, &stop, None, &[]).unwrap();
            let m = EACH.take().unwrap().2;
            // (slow: every second one)
            let m = if i % 2 == 0 { m } else { 0 };
            whole(&stop, &at);
            for k in 0..m {
                let (stop, at) = (again.join(k.to_string()), format!("{at}, then {k} of {m}"));
                cars_seen(ctx, &stop, &at);
                list(false, &stop, None, &[]).unwrap();
                whole(&stop, &at);
            }
        }
    }

    /// What an install of cars writes, byte for byte: a change of how other files go in leaves it as it is.
    #[test]
    fn a_car_install_writes_the_same_archives_as_before() {
        let dir = std::env::temp_dir().join(format!("vicerpf-samecars-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = small_game(&dir, 1);
        let root = dir.join("mods");
        for c in ["one", "two"] {
            install(&ctx, &g, &root, &a_car_mod(&dir, c), false).unwrap();
        }
        let of = |rel: &str| sha256(&std::fs::read(root.join("rpf").join(rel)).unwrap());
        assert_eq!([modpack::CHANGES, modpack::SCRIPT, "data.rpf"].map(of), [
            "aacf06b67a8db1d3aadac127d9446c25cc5ddff7720a674538800667443acf35",
            "bc23bed1a285bc9b957329f2f63496be385474c743d3b12ae712e96187475fc7",
            "ce1c8c3a778a08384d9c971bc439f82e262badedbc02c695933da1401422514e",
        ]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Added cars go into a copy of the car lists in `script.rpf`, and the game's `packs.rpf` is left alone. A stop at any
    /// step of an install, a second car, an upgrade, an uninstall leaves a game that starts, and without the cars the
    /// folder is as it was.
    #[test]
    fn a_stop_at_any_step_of_the_small_way_leaves_a_game_that_starts() {
        for others in [false, true] {
            let dir = std::env::temp_dir().join(format!("vicerpf-smallstops-{others}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let (ctx, g) = small_game(&dir, 1);
            let root = dir.join("mods");
            install(&ctx, &g, &root, &a_mod(&dir, "plain", &[("a.rpf/hello.txt", b"x")]), false).unwrap();
            if others {
                // mods that have files in the same two archives
                install(&ctx, &g, &root, &a_mod(&dir, "scripts", &[("script.rpf/scripts.txt", b"s")]), false).unwrap();
                install(&ctx, &g, &root, &a_mod(&dir, "common", &[("common.rpf/common.txt", b"n")]), false).unwrap();
            }
            let stock = unlocked(&root);
            let seen = |want: &[&str]| assert_eq!(cars_seen(&ctx, &root, "now"), (want.iter().map(|c| c.to_string()).collect(), !want.is_empty()));
            let put = |src: &Path| install(&ctx, &g, &root, src, false).map(drop).unwrap();
            at_every_stop(&ctx, &root, &dir, "first car", || put(&a_car_mod(&dir, "vrone")));
            seen(&["vrone"]);
            assert!(!root.join("rpf/packs.rpf").exists());
            let one = unlocked(&root);
            at_every_stop(&ctx, &root, &dir, "second car", || put(&a_car_mod(&dir, "vrtwo")));
            seen(&["vrone", "vrtwo"]);
            at_every_stop(&ctx, &root, &dir, "upgrade", || put(&a_car_mod(&dir.join("v2"), "vrtwo")));
            seen(&["vrone", "vrtwo"]);
            at_every_stop(&ctx, &root, &dir, "off", || off::turn_off(&ctx, &g, &root, "vrone", None).map(drop).unwrap());
            seen(&["vrtwo"]);
            at_every_stop(&ctx, &root, &dir, "on", || off::turn_on(&ctx, &g, &root, "vrone").map(drop).unwrap());
            seen(&["vrone", "vrtwo"]);
            at_every_stop(&ctx, &root, &dir, "one of two out", || uninstall(&ctx, &g, &root, "vrtwo").map(drop).unwrap());
            seen(&["vrone"]);
            assert!(unlocked(&root).iter().map(|f| &f.0).eq(one.iter().map(|f| &f.0)));
            at_every_stop(&ctx, &root, &dir, "last out", || uninstall(&ctx, &g, &root, "vrone").map(drop).unwrap());
            seen(&[]);
            let (now, names) = (unlocked(&root), |s: &[(String, Vec<u8>)]| s.iter().map(|f| f.0.clone()).collect::<Vec<_>>());
            assert_eq!(names(&now), names(&stock));
            for (a, b) in now.iter().zip(&stock).filter(|(a, _)| !a.0.ends_with("mods.json")) {
                assert!(a.1 == b.1, "{} is not as it was", a.0);
            }
            if others {
                assert_eq!(reads_entry(&ctx, &root.join("rpf/script.rpf"), "scripts.txt").unwrap(), b"s");
                assert_eq!(reads_entry(&ctx, &root.join("rpf/common.rpf"), "common.txt").unwrap(), b"n");
            }
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// A mod folder as `addon ped` and `gta5 addon-map` leave it: `package`, and beside it `own` with the pack for `at`.
    pub(crate) fn with_its_pack(dir: &Path, name: &str, at: &str, pack: &[u8], files: &[(&str, &[u8])]) -> PathBuf {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        let to = dir.join("package");
        std::fs::rename(a_mod(dir, name, files), &to).unwrap();
        let mut m = read_json(&to.join(MANIFEST)).unwrap();
        m["pack"] = json!(sha256(pack));
        write_json(&to.join(MANIFEST), &m).unwrap();
        let its = dir.join("own").join(at);
        std::fs::create_dir_all(its.parent().unwrap()).unwrap();
        std::fs::write(its, pack).unwrap();
        to
    }

    /// A mod's pack goes in, is replaced and goes out in the same change as the mod: a stop or a failure at any step leaves
    /// both as they were or both as they will be.
    #[test]
    fn a_stop_at_any_step_leaves_a_mod_and_its_pack_together() {
        let ctx = crate::modpack::tests::ctx();
        let dir = std::env::temp_dir().join(format!("vicerpf-packstops-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (g, root) = (game(&ctx, &dir), dir.join("mods"));
        install(&ctx, &g, &root, &a_mod(&dir, "plain", &[("b.rpf/lang.json", br#"{"0x7C407083": "Edit"}"#)]), false).unwrap();
        let (q, v) = (own::PLACES[0], own::PLACES[1]);
        let made = |n: &str, at: &str, pack: &[u8], text: &[u8]| with_its_pack(&dir.join(n), "peds", at, pack, &[("a.rpf/hello.txt", text)]);
        let there = || [q, v].map(|at| std::fs::read(root.join(at)).ok());
        let none = unlocked(&root);
        let (one, two, three) = (made("1", q, b"pack one", b"1"), made("2", q, b"pack two", b"2"), made("3", v, b"pack three", b"3"));
        fails_at_each_step(&ctx, &g, &root, &one, &dir);
        // the pack's folders go with it
        assert!((1..=4).all(|n| !dir.join(format!("stopped-{n}/rpf/pack")).exists()) && !root.join("rpf/pack").exists());
        at_every_stop(&ctx, &root, &dir, "first", || install(&ctx, &g, &root, &one, false).map(drop).unwrap());
        assert_eq!(there(), [Some(b"pack one".to_vec()), None]);
        fails_at_each_step(&ctx, &g, &root, &two, &dir);
        at_every_stop(&ctx, &root, &dir, "upgrade", || install(&ctx, &g, &root, &two, false).map(drop).unwrap());
        assert_eq!(there(), [Some(b"pack two".to_vec()), None]);
        // the new version has its pack in the other place
        fails_at_each_step(&ctx, &g, &root, &three, &dir);
        at_every_stop(&ctx, &root, &dir, "other place", || install(&ctx, &g, &root, &three, false).map(drop).unwrap());
        assert_eq!(there(), [None, Some(b"pack three".to_vec())]);
        at_every_stop(&ctx, &root, &dir, "out", || uninstall(&ctx, &g, &root, "peds").map(drop).unwrap());
        assert!(!root.join("rpf/pack").exists());
        assert!(unlocked(&root) == none);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The same for moves and removals that fail (another program has the file open): each one alone, all from one on, and
    /// each two (with other mods installed, as this one takes long).
    #[test]
    fn a_move_that_fails_in_the_small_way_leaves_a_game_that_starts() {
        for others in [false, true] {
            let dir = std::env::temp_dir().join(format!("vicerpf-smallfails-{others}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let (ctx, g) = small_game(&dir, 1);
            let root = dir.join("mods");
            if others {
                install(&ctx, &g, &root, &a_mod(&dir, "both", &[("script.rpf/scripts.txt", b"s"), ("common.rpf/common.txt", b"n")]), false).unwrap();
            }
            let cars = ["vrone", "vrtwo"].map(|n| a_car_mod(&dir, n));
            let run = |what: &str, f: &dyn Fn(&Path) -> Result<()>| {
                let (before, on) = (unlocked(&root), dir.join("on"));
                let try_with = |refused: Refused, at: &str| {
                    let _ = std::fs::remove_dir_all(&on);
                    copy_as_it_is(&root, &on);
                    REFUSED.set(Some((refused, 0)));
                    let r = f(&on);
                    let n = REFUSED.take().unwrap().1;
                    cars_seen(&ctx, &on, at);
                    if r.is_err() {
                        REFUSED.set(Some((Box::new(|k| k == 0), 0)));
                        let _ = list(false, &on, None, &[]);
                        REFUSED.take();
                        cars_seen(&ctx, &on, &format!("{at}, then the next command's first move"));
                    }
                    list(false, &on, None, &[]).unwrap();
                    cars_seen(&ctx, &on, &format!("{at}, then the next command"));
                    // (an archive that was put back goes off the list of those written in place, see `tidy`)
                    let files = |s: &[(String, Vec<u8>)]| s.iter().filter(|f| !f.0.ends_with(modpack::SIGNED)).cloned().collect::<Vec<_>>();
                    if let Err(e) = r {
                        let now = unlocked(&on);
                        let odd: Vec<_> = files(&now).iter().filter(|f| !before.contains(f)).chain(files(&before).iter().filter(|f| !now.contains(f))).map(|f| f.0.clone()).collect();
                        assert!(odd.is_empty() || State::load(&on).unwrap().mods != State::load(&root).unwrap().mods, "{at}: {odd:?} {e:#}");
                    }
                    n
                };
                let n = try_with(Box::new(|_| false), what);
                assert!(n > 3, "{what}: {n} steps");
                for i in 0..n {
                    // (a failure adds the steps that put things back)
                    let m = try_with(Box::new(move |k| k == i), &format!("{what}, {i} of {n} fails"));
                    for j in (i + 1..m).filter(|_| others) {
                        try_with(Box::new(move |k| k == i || k == j), &format!("{what}, {i} and {j} of {n} fail"));
                    }
                    try_with(Box::new(move |k| k >= i), &format!("{what}, all from {i} of {n} fail"));
                }
                f(&root).unwrap();
            };
            run("first car", &|r| install(&ctx, &g, r, &cars[0], false).map(drop));
            run("second car", &|r| install(&ctx, &g, r, &cars[1], false).map(drop));
            run("one of two out", &|r| uninstall(&ctx, &g, r, "vrtwo").map(drop));
            run("last out", &|r| uninstall(&ctx, &g, r, "vrone").map(drop));
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// The last car is taken off the list while rpf is a link into the game folder, then the person's rpf folder is back:
    /// the next install takes the cars out of it, whatever archives its mod goes into.
    #[test]
    fn the_cars_go_when_the_rpf_folder_is_back_after_the_last_one_was_taken_off() {
        for (to, file) in [("game", "script.rpf/scripts.txt"), ("game", "a.rpf/hello.txt"), ("game", "common.rpf/common.txt"), ("game/sub", "script.rpf/scripts.txt"), ("game/sub", "a.rpf/hello.txt")] {
            let dir = std::env::temp_dir().join(format!("vicerpf-smallback-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let (ctx, g) = small_game(&dir, 1);
            std::fs::create_dir_all(g.join("sub")).unwrap();
            assert_eq!(g, dir.join("game"));
            let (root, at) = (dir.join("mods"), format!("{to}, {file}"));
            install(&ctx, &g, &root, &a_car_mod(&dir, "vrone"), false).unwrap();
            let stock = snapshot(&g);
            std::fs::rename(root.join("rpf"), dir.join("away")).unwrap();
            link(&dir.join(to), &root.join("rpf"));
            uninstall(&ctx, &g, &root, "vrone").unwrap();
            std::fs::remove_dir(root.join("rpf")).or_else(|_| std::fs::remove_file(root.join("rpf"))).unwrap();
            std::fs::rename(dir.join("away"), root.join("rpf")).unwrap();
            install(&ctx, &g, &root, &a_mod(&dir, "next", &[(file, b"new")]), false).unwrap();
            assert_eq!(cars_seen(&ctx, &root, &at), (Vec::new(), false), "{at}");
            let (archive, inner) = file.split_once('/').unwrap();
            assert_eq!(reads_entry(&ctx, &root.join("rpf").join(archive), inner).unwrap(), b"new", "{at}");
            for a in ["script.rpf", "common.rpf"] {
                assert_eq!(root.join("rpf").join(a).exists(), a == archive, "{at}: {a}");
            }
            assert!(snapshot(&g) == stock, "{at}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// A game whose change set does not name the car lists exactly once gets the whole `packs.rpf`, as before, and the
    /// person is told. When it can go the small way later, and back, every stop on the way still leaves a game that starts.
    #[test]
    fn the_two_ways_of_the_added_cars_switch() {
        let dir = std::env::temp_dir().join(format!("vicerpf-smallswitch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = small_game(&dir, 1);
        let root = dir.join("mods");
        let put = |src: &Path| install(&ctx, &g, &root, src, false).map(drop).unwrap();
        for lines in [0, 2] {
            change_set(&ctx, &g, lines);
            SAID.take();
            put(&a_car_mod(&dir, "vrone"));
            assert!(SAID.take().iter().any(|n| n.contains("takes longer and more room")), "{lines}");
            assert_eq!(cars_seen(&ctx, &root, "old"), (vec!["vrone".to_string()], false));
            assert!(root.join("rpf/packs.rpf").is_file() && !root.join("rpf/script.rpf").exists() && !root.join("rpf/common.rpf").exists());
            uninstall(&ctx, &g, &root, "vrone").unwrap();
        }
        change_set(&ctx, &g, 2);
        put(&a_car_mod(&dir, "vrone"));
        // another mod with the same car
        let same = a_car_mod(&dir.join("same"), "vrone");
        let mut m = manifest_json(&same).unwrap();
        m["name"] = json!("other");
        write_json(&same.join(MANIFEST), &m).unwrap();
        let e = install(&ctx, &g, &root, &same, false).map(drop).unwrap_err();
        assert_eq!((crate::said::code(&e), e.to_string().contains("vrone already adds a car named vrone")), ("conflict", true), "{e:#}");
        change_set(&ctx, &g, 1);
        SAID.take();
        at_every_stop(&ctx, &root, &dir, "to the small way", || put(&a_car_mod(&dir, "vrtwo")));
        assert!(!SAID.take().iter().any(|n| n.contains("takes longer and more room")));
        assert_eq!(cars_seen(&ctx, &root, "small"), (vec!["vrone".to_string(), "vrtwo".into()], true));
        assert!(!root.join("rpf/packs.rpf").exists());
        // a mod with a change set of its own that does not name the lists
        let own = a_mod(&dir, "own", &[(&format!("common.rpf/{}", modpack::CHANGE_SET), b"<a/>")]);
        at_every_stop(&ctx, &root, &dir, "back to the old way", || put(&own));
        assert_eq!(cars_seen(&ctx, &root, "old again"), (vec!["vrone".to_string(), "vrtwo".into()], false));
        assert!(!root.join("rpf/script.rpf").exists() && root.join("rpf/packs.rpf").is_file());
        at_every_stop(&ctx, &root, &dir, "small again", || uninstall(&ctx, &g, &root, "own").map(drop).unwrap());
        assert_eq!(cars_seen(&ctx, &root, "small again"), (vec!["vrone".to_string(), "vrtwo".into()], true));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `mod live` with added cars installed in the small way: of a mod in the same archives, of one of the cars, and of a
    /// mod that doesn't allow the small way. A stop at any step leaves a game that starts, `mod redeploy`
    /// gives the mods their archives back, and so does the end of `mod live`.
    #[test]
    fn a_stop_of_mod_live_in_the_small_way_leaves_a_game_that_starts() {
        let dir = std::env::temp_dir().join(format!("vicerpf-smalllive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = small_game(&dir, 1);
        let root = dir.join("mods");
        let cars = ["vrone", "vrtwo"].map(|n| a_car_mod(&dir, n));
        for c in &cars {
            install(&ctx, &g, &root, c, false).unwrap();
        }
        let shared = a_mod(&dir, "shared", &[("script.rpf/scripts.txt", b"live"), ("common.rpf/common.txt", b"live")]);
        let own = a_mod(&dir, "own", &[(&format!("common.rpf/{}", modpack::CHANGE_SET), b"<a/>")]);
        let both = vec!["vrone".to_string(), "vrtwo".into()];
        // (the list is written anew, and an archive that was put back goes off the list of those written in place)
        let files = |r: &Path| unlocked(r).into_iter().filter(|f| f.0 != "vicerpf/mods.json" && !f.0.ends_with(modpack::SIGNED)).collect::<Vec<_>>();
        let before = files(&root);
        for (what, src) in [("shared", &shared), ("a car", &cars[1]), ("the old way", &own)] {
            let to = dir.join("stops");
            let _ = std::fs::remove_dir_all(&to);
            EACH.set(Some((root.clone(), to.clone(), 0)));
            crate::live::run_as(&ctx, &g, src, Some(&root.join("rpf")), None, &std::sync::atomic::AtomicBool::new(true)).unwrap();
            let n = EACH.take().unwrap().2;
            assert!(n > 6, "{what}: {n} steps");
            assert!(files(&root) == before, "{what}");
            assert_eq!(cars_seen(&ctx, &root, what), (both.clone(), true));
            for i in 0..n {
                let (stop, at) = (to.join(i.to_string()), format!("live of {what}, stop {i} of {n}"));
                cars_seen(&ctx, &stop, &at);
                list(false, &stop, None, &[]).unwrap();
                // (what `mod live` had in place already stays until the redeploy: the cars can be out of the lists until then)
                cars_seen(&ctx, &stop, &at);
                redeploy(&ctx, &g, &stop).unwrap();
                assert!(files(&stop) == before, "{at}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The same for moves and removals of `mod live` that fail, the ones at its end too: each one alone, all from one on and
    /// each two. Also for a car that is only live, beside an installed mod in the same archives.
    #[test]
    fn a_move_that_fails_in_mod_live_the_small_way_leaves_a_game_that_starts() {
        let dir = std::env::temp_dir().join(format!("vicerpf-smalllivefails-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = small_game(&dir, 1);
        let cars = ["vrone", "vrtwo"].map(|n| a_car_mod(&dir, n));
        let both = a_mod(&dir, "both", &[("script.rpf/scripts.txt", b"s"), ("common.rpf/common.txt", b"n")]);
        let shared = a_mod(&dir, "shared", &[("script.rpf/scripts.txt", b"live"), ("common.rpf/common.txt", b"live")]);
        let own = a_mod(&dir, "own", &[(&format!("common.rpf/{}", modpack::CHANGE_SET), b"<a/>")]);
        let (with_cars, without) = (dir.join("cars"), dir.join("nocars"));
        for c in &cars {
            install(&ctx, &g, &with_cars, c, false).unwrap();
        }
        install(&ctx, &g, &without, &both, false).unwrap();
        // (the list is written anew, and an archive that was put back goes off the list of those written in place)
        let files = |r: &Path| unlocked(r).into_iter().filter(|f| f.0 != "vicerpf/mods.json" && !f.0.ends_with(modpack::SIGNED)).collect::<Vec<_>>();
        for (what, root, src, live) in [("shared", &with_cars, &shared, None), ("a car", &with_cars, &cars[1], None), ("the old way", &with_cars, &own, None), ("a new car", &without, &cars[0], Some("vrone"))] {
            let (before, on) = (files(root), dir.join("on"));
            let try_with = |refused: Refused, at: &str| {
                let _ = std::fs::remove_dir_all(&on);
                copy_as_it_is(root, &on);
                REFUSED.set(Some((refused, 0)));
                let _ = crate::live::run_as(&ctx, &g, src, Some(&on.join("rpf")), None, &std::sync::atomic::AtomicBool::new(true));
                let n = REFUSED.take().unwrap().1;
                cars_seen_but(&ctx, &on, at, live);
                REFUSED.set(Some((Box::new(|k| k == 0), 0)));
                let _ = redeploy(&ctx, &g, &on);
                REFUSED.take();
                cars_seen_but(&ctx, &on, &format!("{at}, then the redeploy's first move"), live);
                list(false, &on, None, &[]).unwrap();
                cars_seen_but(&ctx, &on, &format!("{at}, then the next command"), live);
                redeploy(&ctx, &g, &on).unwrap();
                let now = files(&on);
                let odd: Vec<_> = now.iter().filter(|f| !before.contains(f)).chain(before.iter().filter(|f| !now.contains(f))).map(|f| &f.0).collect();
                assert!(odd.is_empty(), "{at}: {odd:?}");
                n
            };
            let n = try_with(Box::new(|_| false), what);
            assert!(n > 6, "{what}: {n} steps");
            for i in 0..n {
                let m = try_with(Box::new(move |k| k == i), &format!("live of {what}, {i} of {n} fails"));
                for j in i + 1..m {
                    try_with(Box::new(move |k| k == i || k == j), &format!("live of {what}, {i} and {j} of {n} fail"));
                }
                try_with(Box::new(move |k| k >= i), &format!("live of {what}, all from {i} of {n} fail"));
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `mod reads` compares the copy of the car lists with the game's own, not all of it as a file the mods added.
    #[test]
    fn mod_reads_tells_the_games_own_files_in_the_copy_of_the_car_lists() {
        let dir = std::env::temp_dir().join(format!("vicerpf-smallreads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = small_game(&dir, 1);
        let root = dir.join("mods");
        install(&ctx, &g, &root, &a_car_mod(&dir, "vrone"), false).unwrap();
        let open = |p: PathBuf| vicerpf_core::rpf::Archive::open(&ctx.exe, &p).unwrap();
        let (a, stock, copies) = (open(root.join("rpf/script.rpf")), open(g.join("script.rpf")), stock_of_copies(&ctx, &g, &small_now(&root).unwrap()));
        let mut out = Vec::new();
        walk_reads(&ctx, &a, Some(&stock), &copies, &[(0, u64::MAX)], &mut out).unwrap();
        let changed: Vec<&str> = out.iter().filter(|f| f.1).map(|f| f.0.as_str()).collect();
        assert_eq!((out.len(), changed.len()), (3, 1), "{out:?}");
        assert!(changed[0].starts_with("script.rpf/vicerpf/addon/") && changed[0].ends_with(".zmt"), "{out:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A patch of the content file that adds no car needs no newer loader.
    #[test]
    fn an_old_loader_is_told_of_only_for_a_mod_that_adds_a_car() {
        let dir = std::env::temp_dir().join(format!("vicerpf-carloader-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("mods");
        let mods = ["class", "car"].map(|n| json!({ "name": n, "files": [newcar::content_file()] }));
        for (m, (list, line)) in mods.iter().zip([("_0x7DF6A53C", "new/new"), ("_0xBDA5F9F5", "vrcar1/vehicleinfo")]) {
            let p = root.join("vicerpf/packages").join(State::name(m)).join(newcar::content_file());
            write_json(&p, &json!({ "patches": [{ "xpath": format!("/*/{list}"), "add": format!("<Item>{line}</Item>") }] })).unwrap();
        }
        std::fs::write(root.join(LOADER), b"MZ GetFileAttributesExW").unwrap();
        let told = |mods: &[Value]| loader_too_old(&root, files_of(mods), any_adds_car(&root, mods));
        assert_eq!(told(&mods[..1]), None);
        assert!(told(&mods).unwrap().contains("too old for a mod that adds a car"));
        // the manifest's own word is enough
        assert!(told(&[json!({ "name": "said", "files": ["a.rpf/x"], "cars": [{ "name": "vrcar2" }] })]).is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The archives in `levels.rpf` of the test game: named by the props' list, by the map's list, by the change set, and
    /// one that no list names, one that a list names twice.
    pub(crate) const PROPS: &str = "levels/americas/props/am_props.rpf";
    const MAP: &str = "levels/americas/map/island/tr_map.rpf";
    const RIDES: &str = "levels/americas/vehicles/rides.rpf";
    const UNNAMED: &str = "levels/americas/odd/unnamed.rpf";
    const TWICE: &str = "levels/americas/odd/twice.rpf";
    pub(crate) const LISTS: [&str; 2] = ["data/levels/americas/props.meta", "data/levels/americas/area.meta"];

    /// `small_game` with a `levels.rpf`, and lists in `common.rpf` that name its archives.
    pub(crate) fn level_game(dir: &Path) -> (Ctx, PathBuf) {
        let (mut ctx, g) = small_game(dir, 1);
        for x in [PROPS, MAP, RIDES, UNNAMED, TWICE] {
            ctx.names.add(x.trim_end_matches(".rpf"));
            ctx.names.add(modpack::copy_path(x).trim_end_matches(".rpf"));
        }
        for n in LISTS.iter().chain(&["levels/readme.txt", "hello.txt", "keep.txt", "added.txt", "w.xml"]) {
            ctx.names.add(n);
        }
        level_files(&ctx, dir, &g, "stock");
        level_lists(&ctx, &g, &[(PROPS, 1), (MAP, 1), (RIDES, 1), (TWICE, 2)]);
        (ctx, g)
    }

    /// The game's `levels.rpf`, each file with `text` in it.
    fn level_files(ctx: &Ctx, dir: &Path, g: &Path, text: &str) {
        use crate::modpack::tests::archive;
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let (cols, inner) = ([(COL_LOC, 24), (COL_NAME, 8)], dir.join("x.rpf"));
        let mut all = vec![("levels/readme.txt", None, format!("{text} readme").into_bytes())];
        for x in [PROPS, MAP, RIDES, UNNAMED, TWICE] {
            let file = |n: &str| format!("{text} {n} of {x}").into_bytes();
            archive(ctx, &inner, &cols, vec![("hello.txt", None, file("hello")), ("keep.txt", None, file("keep")), ("w.xml", None, b"<w><a>1</a></w>".to_vec())]);
            all.push((x.trim_end_matches(".rpf"), Some(0), std::fs::read(&inner).unwrap()));
        }
        archive(ctx, &g.join("levels.rpf"), &cols, all);
    }

    /// The game's `common.rpf`, whose lists name each archive so many times. `RIDES` is in the change set, behind the car lists.
    fn level_lists(ctx: &Ctx, g: &Path, named: &[(&str, usize)]) {
        use crate::modpack::tests::archive;
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let lines = |xs: &[&str], before: &str| named.iter().filter(|(x, _)| xs.contains(x)).map(|(x, n)| format!("  <Item><Name>{before}{x}</Name></Item>\n").repeat(*n)).collect::<String>();
        let set = format!("<a>\n  <Item>{LINE}</Item>\n{}</a>\n", lines(&[RIDES], "$(target)/"));
        let props = format!("<b>\n  <Item>platform:/levels/americas/props/am_props_2.rpf</Item>\n{}</b>\n", lines(&[PROPS, UNNAMED, TWICE], "platform:/"));
        let area = format!("<c>\n{}</c>\n", lines(&[MAP], "platform:/"));
        let files = vec![("common.txt", None, b"c".to_vec()), (modpack::CHANGE_SET, None, set.into_bytes()), (LISTS[0], None, props.into_bytes()), (LISTS[1], None, area.into_bytes())];
        archive(ctx, &g.join("common.rpf"), &[(COL_LOC, 24), (COL_NAME, 8)], files);
    }

    /// Every file of `common.rpf` as text.
    fn list_texts(ctx: &Ctx, common: &Path) -> Vec<(u64, String)> {
        let Ok(a) = vicerpf_core::rpf::Archive::open(&ctx.exe, common) else { return Vec::new() };
        a.entries.iter().map(|e| (e.name, String::from_utf8_lossy(&a.read(&ctx.exe, e).unwrap()).into_owned())).collect()
    }

    /// Each copy that a list in the mods folder `rpf` names is in its `script.rpf`, and opens. Without that the game would
    /// not start.
    pub(crate) fn copies_are_there(ctx: &Ctx, rpf: &Path, at: &str) {
        use vicerpf_core::{hash::name64, rpf::Archive};
        let names: Vec<String> = list_texts(ctx, &rpf.join("common.rpf")).iter().flat_map(|(_, t)| t.match_indices("vicerpf/addon/").map(|(i, _)| t[i..].split('<').next().unwrap().to_string()).collect::<Vec<_>>()).collect();
        if names.is_empty() {
            return;
        }
        let a = Archive::open(&ctx.exe, &rpf.join("script.rpf")).unwrap_or_else(|e| panic!("{at}: a list names {names:?} and there is no script.rpf: {e:#}"));
        for n in names {
            let e = a.entries.iter().find(|e| e.name == name64(n.trim_end_matches(".rpf")) && a.is_archive(e)).unwrap_or_else(|| panic!("{at}: a list names {n}, script.rpf does not have it"));
            assert!(!a.nested(&ctx.exe, e, &n).unwrap().entries.is_empty(), "{at}: {n}");
        }
    }

    /// The bytes of the archive `x` of `levels.rpf` that the game would open: by the line that names it, in the mods folder
    /// or else in the game's. And whether that is a copy.
    fn level_bytes(ctx: &Ctx, g: &Path, root: &Path, x: &str) -> (Vec<u8>, bool) {
        use vicerpf_core::{hash::name64, rpf::Archive};
        let at = |rel: &str| Some(root.join("rpf").join(rel)).filter(|p| p.is_file()).unwrap_or_else(|| g.join(rel));
        let copy = modpack::copy_path(x);
        let small = list_texts(ctx, &at("common.rpf")).iter().any(|(_, t)| t.contains(&format!("/{copy}<")));
        let (file, name) = if small { ("script.rpf", copy.as_str()) } else { ("levels.rpf", x) };
        let a = Archive::open(&ctx.exe, &at(file)).unwrap();
        let e = a.entries.iter().find(|e| e.name == name64(name.trim_end_matches(".rpf"))).unwrap();
        (a.read(&ctx.exe, e).unwrap(), small)
    }

    /// The file `name` in `x` as the game would read it, and whether from a copy.
    pub(crate) fn level_file(ctx: &Ctx, g: &Path, root: &Path, x: &str, name: &str) -> (String, bool) {
        let (bytes, small) = level_bytes(ctx, g, root, x);
        let p = root.parent().unwrap().join("one-level.rpf");
        std::fs::write(&p, bytes).unwrap();
        let a = vicerpf_core::rpf::Archive::open(&ctx.exe, &p).unwrap();
        let e = a.entries.iter().find(|e| e.name == vicerpf_core::hash::name64(name)).unwrap_or_else(|| panic!("{x} has no {name}"));
        (String::from_utf8(a.read(&ctx.exe, e).unwrap()).unwrap(), small)
    }

    /// A mod with `text` as the file `name` of each of `xs`.
    pub(crate) fn a_level_mod(dir: &Path, mod_name: &str, xs: &[&str], name: &str, text: &str) -> PathBuf {
        let paths: Vec<String> = xs.iter().map(|x| format!("levels.rpf/{x}/{name}")).collect();
        a_mod(dir, mod_name, &paths.iter().map(|p| (p.as_str(), text.as_bytes())).collect::<Vec<_>>())
    }

    /// The archives in the mods folder.
    fn archives_there(root: &Path) -> Vec<String> {
        let mut all: Vec<String> = std::fs::read_dir(root.join("rpf")).into_iter().flatten().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| n.ends_with(".rpf")).collect();
        all.sort();
        all
    }

    fn same_but_the_list(now: &[(String, Vec<u8>)], then: &[(String, Vec<u8>)], at: &str) {
        let files = |s: &[(String, Vec<u8>)]| s.iter().filter(|f| !f.0.ends_with("mods.json") && !f.0.ends_with(modpack::SIGNED)).cloned().collect::<Vec<_>>();
        let names = |s: &[(String, Vec<u8>)]| s.iter().map(|f| (f.0.clone(), f.1.len())).collect::<Vec<_>>();
        assert!(files(now) == files(then), "{at}: {:?}\nnot {:?}", names(now), names(then));
    }

    const TWO: [&str; 2] = ["common.rpf", "script.rpf"];

    /// What changes an archive in `levels.rpf` goes into a copy of that one archive, byte for byte what it would be in the
    /// rebuilt `levels.rpf`, and only the line that names it is changed. The game's `levels.rpf` is left alone.
    #[test]
    fn an_archive_of_levels_goes_into_a_copy() {
        let dir = std::env::temp_dir().join(format!("vicerpf-level-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        let game = snapshot(&g);
        for (i, x) in [PROPS, MAP, RIDES].into_iter().enumerate() {
            let root = dir.join(format!("mods{i}"));
            let src = a_mod(&dir, &format!("m{i}"), &[(&format!("levels.rpf/{x}/hello.txt"), b"new"), (&format!("levels.rpf/{x}/added.txt"), b"added"), (&format!("levels.rpf/{x}/w.xml.patch.json"), br#"{"patches":[{"xpath":"/w/a","set":"2"}]}"#)]);
            SAID.take();
            install(&ctx, &g, &root, &src, false).unwrap();
            let said = SAID.take();
            assert!(!said.iter().any(|s| s.contains("more room")), "{x}");
            // the archives that are written are named as rebuilt, the game's `levels.rpf` is not
            let rebuilt: Vec<_> = said.iter().filter(|s| s.contains("is rebuilt")).collect();
            assert!(rebuilt.iter().any(|s| s.contains("so script.rpf is rebuilt")) && !rebuilt.iter().any(|s| s.contains("levels.rpf")), "{x}: {rebuilt:?}");
            assert_eq!(archives_there(&root), TWO, "{x}");
            for (name, text) in [("hello.txt", "new"), ("added.txt", "added"), ("keep.txt", &format!("stock keep of {x}"))] {
                assert_eq!(level_file(&ctx, &g, &root, x, name), (text.to_string(), true), "{x}");
            }
            assert!(level_file(&ctx, &g, &root, x, "w.xml").0.contains("<a>2</a>"));
            // the way without copies writes the same archive
            let files = crate::modpack::files(&src).unwrap().into_iter().filter(|f| f.0 != MANIFEST).collect();
            let old = dir.join(format!("old{i}"));
            assert_eq!(modpack::pack_files(&ctx, &g, files, &old.join("rpf")).unwrap(), ["levels.rpf"]);
            let (was, now) = (level_bytes(&ctx, &g, &old, x), level_bytes(&ctx, &g, &root, x));
            assert_eq!((was.1, now.1), (false, true));
            assert!(was.0 == now.0, "{x}: {} bytes, {} in levels.rpf", now.0.len(), was.0.len());
            // one line of one list
            let (stock, lists) = (list_texts(&ctx, &g.join("common.rpf")), list_texts(&ctx, &root.join("rpf/common.rpf")));
            assert_eq!(stock.len(), lists.len());
            let changed: Vec<_> = stock.iter().filter(|s| !lists.contains(s)).collect();
            assert_eq!(changed.len(), 1);
            assert!(lists.contains(&(changed[0].0, changed[0].1.replace(x, &modpack::copy_path(x)))), "{x}");
            for y in [PROPS, MAP, RIDES, UNNAMED, TWICE].into_iter().filter(|y| *y != x) {
                assert_eq!(level_file(&ctx, &g, &root, y, "hello.txt"), (format!("stock hello of {y}"), false));
            }
            uninstall(&ctx, &g, &root, &format!("m{i}")).unwrap();
            assert_eq!(snapshot(&root), []);
        }
        assert!(snapshot(&g) == game);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Two mods in one archive and a third in another one, in and out again, with a stop at every step: a game that starts,
    /// and at the end the folder as it was. The same twice changes nothing.
    #[test]
    fn a_stop_at_any_step_with_copies_of_levels_leaves_a_game_that_starts() {
        let dir = std::env::temp_dir().join(format!("vicerpf-levelstops-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        let root = dir.join("mods");
        let put = |src: &Path| install(&ctx, &g, &root, src, false).map(drop).unwrap();
        let out = |name: &str| uninstall(&ctx, &g, &root, name).map(drop).unwrap();
        let hello = |x: &str| level_file(&ctx, &g, &root, x, "hello.txt");
        let keep = |x: &str| level_file(&ctx, &g, &root, x, "keep.txt");
        // (a mod with a file in the same two archives, too)
        put(&a_mod(&dir, "plain", &[("script.rpf/scripts.txt", b"s"), ("common.rpf/common.txt", b"n")]));
        let plain = unlocked(&root);
        let (one, two, map) = (a_level_mod(&dir, "one", &[PROPS], "hello.txt", "one"), a_level_mod(&dir, "two", &[PROPS], "keep.txt", "two"), a_level_mod(&dir, "map", &[MAP, RIDES], "hello.txt", "map"));
        at_every_stop(&ctx, &root, &dir, "one", || put(&one));
        assert_eq!((hello(PROPS), keep(PROPS)), (("one".to_string(), true), (format!("stock keep of {PROPS}"), true)));
        let with_one = unlocked(&root);
        put(&one);
        same_but_the_list(&unlocked(&root), &with_one, "the same again");
        at_every_stop(&ctx, &root, &dir, "two", || put(&two));
        assert_eq!((hello(PROPS), keep(PROPS)), (("one".to_string(), true), ("two".to_string(), true)));
        at_every_stop(&ctx, &root, &dir, "map", || put(&map));
        assert_eq!((hello(PROPS).0, keep(PROPS).0, hello(MAP), hello(RIDES)), ("one".into(), "two".into(), ("map".to_string(), true), ("map".to_string(), true)));
        assert_eq!(archives_there(&root), TWO);
        let with_all = unlocked(&root);
        redeploy(&ctx, &g, &root).unwrap();
        same_but_the_list(&unlocked(&root), &with_all, "redeploy");
        at_every_stop(&ctx, &root, &dir, "map out", || out("map"));
        assert_eq!((hello(PROPS).0, keep(PROPS).0, hello(MAP).1, hello(RIDES).1), ("one".into(), "two".into(), false, false));
        at_every_stop(&ctx, &root, &dir, "two out", || out("two"));
        assert_eq!((hello(PROPS), keep(PROPS)), (("one".to_string(), true), (format!("stock keep of {PROPS}"), true)));
        same_but_the_list(&unlocked(&root), &with_one, "two is out again");
        at_every_stop(&ctx, &root, &dir, "one out", || out("one"));
        same_but_the_list(&unlocked(&root), &plain, "all are out again");
        assert_eq!((hello(PROPS), hello(MAP)), ((format!("stock hello of {PROPS}"), false), (format!("stock hello of {MAP}"), false)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Moves and removals that fail with a copy of a level: each one alone, all from one on, and each two.
    #[test]
    fn a_move_that_fails_with_copies_of_levels_leaves_a_game_that_starts() {
        let dir = std::env::temp_dir().join(format!("vicerpf-levelfails-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        let root = dir.join("mods");
        let (one, map) = (a_level_mod(&dir, "one", &[PROPS], "hello.txt", "one"), a_level_mod(&dir, "map", &[MAP], "hello.txt", "map"));
        let car = a_car_mod(&dir, "vrone");
        // (slow: each two only where `two` says so)
        let run = |what: &str, two: bool, f: &dyn Fn(&Path) -> Result<()>| {
            let on = dir.join("on");
            let before = State::load(&root).unwrap().mods;
            let try_with = |refused: Refused, at: &str| {
                let _ = std::fs::remove_dir_all(&on);
                copy_as_it_is(&root, &on);
                REFUSED.set(Some((refused, 0)));
                let r = f(&on);
                let n = REFUSED.take().unwrap().1;
                cars_seen(&ctx, &on, at);
                list(false, &on, None, &[]).unwrap();
                cars_seen(&ctx, &on, &format!("{at}, then the next command"));
                if r.is_err() {
                    // what is installed is what the game would read, once a redeploy went through
                    redeploy(&ctx, &g, &on).unwrap();
                    let mods = State::load(&on).unwrap().mods;
                    let has = |n: &str| mods.iter().any(|m| State::name(m) == n);
                    for (n, x) in [("one", PROPS), ("map", MAP)] {
                        let want = if has(n) { (n.to_string(), true) } else { (format!("stock hello of {x}"), false) };
                        assert_eq!(level_file(&ctx, &g, &on, x, "hello.txt"), want, "{at}: {} mods, {} before", mods.len(), before.len());
                    }
                    cars_seen(&ctx, &on, &format!("{at}, then a redeploy"));
                }
                n
            };
            let n = try_with(Box::new(|_| false), what);
            assert!(n > 3, "{what}: {n} steps");
            for i in 0..n {
                let m = try_with(Box::new(move |k| k == i), &format!("{what}, {i} of {n} fails"));
                for j in (i + 1..m).filter(|_| two) {
                    try_with(Box::new(move |k| k == i || k == j), &format!("{what}, {i} and {j} of {n} fail"));
                }
                try_with(Box::new(move |k| k >= i), &format!("{what}, all from {i} of {n} fail"));
            }
            f(&root).unwrap();
        };
        run("first level", true, &|r| install(&ctx, &g, r, &one, false).map(drop));
        run("a second one", false, &|r| install(&ctx, &g, r, &map, false).map(drop));
        run("a car", false, &|r| install(&ctx, &g, r, &car, false).map(drop));
        run("the first out", true, &|r| uninstall(&ctx, &g, r, "one").map(drop));
        run("the car out", false, &|r| uninstall(&ctx, &g, r, "vrone").map(drop));
        run("the last out", false, &|r| uninstall(&ctx, &g, r, "map").map(drop));
        assert_eq!(snapshot(&root), []);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An added car and a level together: `script.rpf` and `common.rpf` hold both, also when one list names both. Taking one
    /// out leaves the other as it is alone.
    #[test]
    fn a_car_and_a_level_are_in_together_and_out_alone() {
        let dir = std::env::temp_dir().join(format!("vicerpf-levelcar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        let (car, level) = (a_car_mod(&dir, "vrone"), a_level_mod(&dir, "level", &[PROPS, RIDES], "hello.txt", "new"));
        let alone = |src: &Path, name: &str| {
            let root = dir.join(format!("only-{name}"));
            install(&ctx, &g, &root, src, false).unwrap();
            unlocked(&root)
        };
        let (only_car, only_level) = (alone(&car, "car"), alone(&level, "level"));
        for (first, second, name, other, left) in [(&car, &level, "vrone", "level", &only_level), (&level, &car, "level", "vrone", &only_car)] {
            let root = dir.join("mods");
            let cars = || cars_seen(&ctx, &root, name);
            let levels = || [PROPS, RIDES].map(|x| level_file(&ctx, &g, &root, x, "hello.txt"));
            let (new, one) = ([("new".to_string(), true), ("new".to_string(), true)], (vec!["vrone".to_string()], true));
            install(&ctx, &g, &root, first, false).unwrap();
            at_every_stop(&ctx, &root, &dir, &format!("{other} beside {name}"), || install(&ctx, &g, &root, second, false).map(drop).unwrap());
            assert_eq!((levels(), cars(), archives_there(&root)), (new, one, ["common.rpf", "data.rpf", "script.rpf"].map(String::from).to_vec()));
            at_every_stop(&ctx, &root, &dir, &format!("{name} out, {other} stays"), || uninstall(&ctx, &g, &root, name).map(drop).unwrap());
            same_but_the_list(&unlocked(&root), left, other);
            uninstall(&ctx, &g, &root, other).unwrap();
            assert_eq!(snapshot(&root), []);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A mod that changes archives of `levels.rpf` goes off and on: its copies in `script.rpf` and the lines in `common.rpf`
    /// that name them go away and come back, alone and beside an added car or another mod in the same archive.
    #[test]
    fn a_mod_in_levels_goes_off_and_on() {
        let dir = std::env::temp_dir().join(format!("vicerpf-leveloff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        let level = a_level_mod(&dir, "level", &[PROPS, RIDES], "hello.txt", "new");
        let beside = [None, Some(a_car_mod(&dir, "vrone")), Some(a_level_mod(&dir, "other", &[PROPS], "keep.txt", "kept"))];
        for (i, other) in beside.iter().enumerate() {
            let root = dir.join(format!("mods-{i}"));
            if let Some(o) = other {
                install(&ctx, &g, &root, o, false).unwrap();
            }
            let without = unlocked(&root);
            install(&ctx, &g, &root, &level, false).unwrap();
            let was = unlocked(&root);
            let hello = |x: &str| level_file(&ctx, &g, &root, x, "hello.txt");
            let named = |x: &str| list_texts(&ctx, &root.join("rpf/common.rpf")).iter().any(|(_, t)| t.contains(&modpack::copy_path(x)));
            assert!([PROPS, RIDES].iter().all(|x| hello(x) == ("new".into(), true) && named(x)), "{i}: on");
            at_every_stop(&ctx, &root, &dir, &format!("{i}: level off"), || off::turn_off(&ctx, &g, &root, "level", None).map(drop).unwrap());
            // the other level mod keeps its own copy of the first archive, without this mod's file
            assert_eq!((hello(PROPS), named(PROPS)), ((format!("stock hello of {PROPS}"), i == 2), i == 2), "{i}");
            assert_eq!((hello(RIDES), named(RIDES)), ((format!("stock hello of {RIDES}"), false), false), "{i}");
            let rpf = |s: &[(String, Vec<u8>)]| s.iter().filter(|f| f.0.starts_with("rpf/")).cloned().collect::<Vec<_>>();
            same_but_the_list(&rpf(&unlocked(&root)), &rpf(&without), &format!("{i}: off"));
            at_every_stop(&ctx, &root, &dir, &format!("{i}: level on"), || off::turn_on(&ctx, &g, &root, "level").map(drop).unwrap());
            same_but_the_list(&unlocked(&root), &was, &format!("{i}: on again"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An archive that no list names, one that is named twice, and a file in no archive go into the whole `levels.rpf`, byte
    /// for byte as before, and the person is told. A mod that also has a copy keeps that.
    #[test]
    fn what_no_list_names_once_goes_into_the_whole_levels() {
        let dir = std::env::temp_dir().join(format!("vicerpf-levelwhole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        for (i, path) in [format!("levels.rpf/{UNNAMED}/hello.txt"), format!("levels.rpf/{TWICE}/hello.txt"), "levels.rpf/levels/readme.txt".into()].iter().enumerate() {
            let root = dir.join(format!("mods{i}"));
            let src = a_mod(&dir, &format!("m{i}"), &[(path, b"new")]);
            SAID.take();
            install(&ctx, &g, &root, &src, false).unwrap();
            let told = || SAID.take().iter().filter(|s| s.contains("a copy of the game's whole levels.rpf")).count();
            assert_eq!(told(), 1, "{path}");
            assert_eq!(archives_there(&root), ["levels.rpf"], "{path}");
            let old = dir.join(format!("old{i}"));
            modpack::pack_files(&ctx, &g, vec![(path.clone(), src.join(path))], &old).unwrap();
            assert!(std::fs::read(old.join("levels.rpf")).unwrap() == std::fs::read(root.join("rpf/levels.rpf")).unwrap(), "{path}");
            // one that can be a copy, beside it
            at_every_stop(&ctx, &root, &dir, path, || install(&ctx, &g, &root, &a_level_mod(&dir, "props", &[PROPS], "hello.txt", "props"), false).map(drop).unwrap());
            assert_eq!(archives_there(&root), ["common.rpf", "levels.rpf", "script.rpf"], "{path}");
            // (`levels.rpf` stays as it is then, so it's not said again)
            assert_eq!(told(), 0, "{path}");
            assert_eq!(level_file(&ctx, &g, &root, PROPS, "hello.txt"), ("props".into(), true));
            assert!(std::fs::read(old.join("levels.rpf")).unwrap() == std::fs::read(root.join("rpf/levels.rpf")).unwrap(), "{path}");
            uninstall(&ctx, &g, &root, &format!("m{i}")).unwrap();
            assert_eq!(archives_there(&root), TWO, "{path}");
            assert_eq!(level_file(&ctx, &g, &root, PROPS, "hello.txt"), ("props".into(), true));
        }
        // the first is known at the start, the second makes the install start over: it's still said once
        let both = a_mod(&dir, "both", &[("levels.rpf/levels/readme.txt", b"new"), (&format!("levels.rpf/{UNNAMED}/hello.txt"), b"new")]);
        SAID.take();
        install(&ctx, &g, &dir.join("both"), &both, false).unwrap();
        assert_eq!(SAID.take().iter().filter(|s| s.contains("a copy of the game's whole levels.rpf")).count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// That no list names an archive is found before anything else is built.
    #[test]
    fn a_list_without_the_line_is_found_before_the_long_part() {
        let dir = std::env::temp_dir().join(format!("vicerpf-levelfirst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        // (before `common.rpf` by name)
        std::fs::copy(g.join("data.rpf"), g.join("audio.rpf")).unwrap();
        let src = a_mod(&dir, "m", &[(&format!("levels.rpf/{UNNAMED}/hello.txt"), b"new"), ("audio.rpf/hello.txt", b"x")]);
        let first = std::rc::Rc::new(std::cell::RefCell::new(None));
        let f = first.clone();
        SAID.take();
        modpack::tests::WRITTEN.set(Some(Box::new(move || *f.borrow_mut() = Some(SAID.with_borrow(|s| s.iter().any(|s| s.contains("a copy of the game's whole levels.rpf")))))));
        install(&ctx, &g, &dir.join("mods"), &src, false).unwrap();
        assert_eq!(*first.borrow(), Some(true));
        // they are put in place by name all the same
        let new = src.join("audio.rpf/hello.txt");
        let files = ["common.rpf/more.txt", "audio.rpf/hello.txt"].map(|f| (f.to_string(), new.clone())).to_vec();
        assert_eq!(modpack::pack_files(&ctx, &g, files, &dir.join("packed")).unwrap(), ["audio.rpf", "common.rpf"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Mod files that name things so that a copy can't hold them: those archives go into `levels.rpf`, another one keeps its
    /// copy.
    #[test]
    fn a_mod_that_names_a_level_another_way_gets_the_whole_levels() {
        let dir = std::env::temp_dir().join(format!("vicerpf-levelodd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        let hash = format!("{:016x}", vicerpf_core::hash::name64(PROPS.trim_end_matches(".rpf")));
        let inner = dir.join("inner.rpf");
        std::fs::write(&inner, level_bytes(&ctx, &g, &dir.join("none"), PROPS).0).unwrap();
        let list = |x: &str| format!("<b><Item>platform:/{x}</Item></b>").into_bytes();
        let odd: [(&str, Vec<(String, Vec<u8>)>); 4] = [
            ("by its hash", vec![(format!("levels.rpf/{hash}.rpf/keep.txt"), b"odd".to_vec())]),
            ("a file where the copy goes", vec![(format!("script.rpf/{}", modpack::copy_path(PROPS)), std::fs::read(&inner).unwrap())]),
            ("a list of its own without it", vec![(format!("common.rpf/{}", LISTS[0]), list("levels/x.rpf"))]),
            ("a second list with it", vec![("common.rpf/data/more.meta".into(), list(PROPS))]),
        ];
        for (i, (what, files)) in odd.iter().enumerate() {
            let root = dir.join(format!("mods{i}"));
            install(&ctx, &g, &root, &a_level_mod(&dir, "level", &[PROPS, MAP], "hello.txt", "new"), false).unwrap();
            let with = unlocked(&root);
            let src = a_mod(&dir, &format!("odd{i}"), &files.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect::<Vec<_>>());
            SAID.take();
            at_every_stop(&ctx, &root, &dir, what, || install(&ctx, &g, &root, &src, false).map(drop).unwrap());
            assert!(SAID.take().iter().any(|s| s.contains("a copy of the game's whole levels.rpf")), "{what}");
            let levels = vicerpf_core::rpf::Archive::open(&ctx.exe, &root.join("rpf/levels.rpf")).unwrap();
            assert_eq!(levels.entries.len(), 6, "{what}");
            let e = levels.entries.iter().find(|e| ctx.names_entry(PROPS, e)).unwrap();
            let a = levels.nested(&ctx.exe, e, PROPS).unwrap();
            let e = a.entries.iter().find(|e| ctx.names_entry("hello.txt", e)).unwrap();
            assert_eq!(a.read(&ctx.exe, e).unwrap(), b"new", "{what}");
            if i == 0 {
                let e = a.entries.iter().find(|e| ctx.names_entry("keep.txt", e)).unwrap();
                assert_eq!(a.read(&ctx.exe, e).unwrap(), b"odd", "{what}");
                assert!(list_texts(&ctx, &root.join("rpf/common.rpf")).iter().all(|(_, t)| !t.contains("addon/am_props")), "{what}");
            }
            assert_eq!(level_file(&ctx, &g, &root, MAP, "hello.txt"), ("new".into(), true), "{what}");
            at_every_stop(&ctx, &root, &dir, &format!("{what}, out again"), || uninstall(&ctx, &g, &root, &format!("odd{i}")).map(drop).unwrap());
            same_but_the_list(&unlocked(&root), &with, what);
        }
        // the whole archive from a mod: not in a copy, and not beside files for it, as before
        let root = dir.join("mods-whole");
        install(&ctx, &g, &root, &a_level_mod(&dir, "map", &[MAP], "hello.txt", "new"), false).unwrap();
        let src = a_mod(&dir, "archive", &[(&format!("levels.rpf/{PROPS}"), &std::fs::read(&inner).unwrap())]);
        SAID.take();
        install(&ctx, &g, &root, &src, false).unwrap();
        assert!(SAID.take().iter().any(|s| s.starts_with(&format!("levels.rpf/{PROPS} goes into a copy of the game's whole levels.rpf"))));
        assert_eq!((level_file(&ctx, &g, &root, PROPS, "hello.txt").1, level_file(&ctx, &g, &root, MAP, "hello.txt")), (false, ("new".into(), true)));
        assert_eq!(archives_there(&root).len(), 3);
        let with = unlocked(&root);
        let e = install(&ctx, &g, &root, &a_level_mod(&dir, "level", &[PROPS], "hello.txt", "new"), false).unwrap_err();
        assert!(format!("{e:#}").contains("give the archive or the files inside it, not both"), "{e:#}");
        same_but_the_list(&unlocked(&root), &with, "after the error");
        // a mod with a list of its own that names it once is fine
        let root = dir.join("mods-list");
        install(&ctx, &g, &root, &a_level_mod(&dir, "level", &[PROPS], "hello.txt", "new"), false).unwrap();
        install(&ctx, &g, &root, &a_mod(&dir, "list", &[(&format!("common.rpf/{}", LISTS[0]), &[b"<!-- mine -->".to_vec(), list(PROPS)].concat())]), false).unwrap();
        assert_eq!(level_file(&ctx, &g, &root, PROPS, "hello.txt"), ("new".into(), true));
        assert!(list_texts(&ctx, &root.join("rpf/common.rpf")).iter().any(|(_, t)| t.starts_with("<!-- mine -->") && t.contains("platform:/vicerpf/addon/am_props.rpf<")));
        // a mod can't hold script.rpf or common.rpf whole. Should a list of files have one, nothing goes into copies
        let with = unlocked(&root);
        let a_file = (format!("levels.rpf/{PROPS}/hello.txt"), PathBuf::new());
        assert!(goes_small(std::slice::from_ref(&a_file)).any());
        for whole in TWO {
            install(&ctx, &g, &root, &a_mod(&dir, "whole", &[(whole, &std::fs::read(g.join(whole)).unwrap())]), false).unwrap_err();
            same_but_the_list(&unlocked(&root), &with, whole);
            assert!(!goes_small(&[a_file.clone(), (whole.to_string(), PathBuf::new())]).any(), "{whole}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Two archives of one name in two folders would be one copy: both go into the whole `levels.rpf`.
    #[test]
    fn two_levels_of_one_name_get_the_whole_levels() {
        use crate::modpack::tests::archive;
        use vicerpf_core::rpf::{COL_LOC, COL_NAME};
        let dir = std::env::temp_dir().join(format!("vicerpf-leveltwo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (mut ctx, g) = level_game(&dir);
        let xs = ["levels/one/same.rpf", "levels/two/same.rpf", "levels/three/vehicle_metadata.rpf"];
        let cols = [(COL_LOC, 24), (COL_NAME, 8)];
        archive(&ctx, &dir.join("x.rpf"), &cols, vec![("hello.txt", None, b"stock".to_vec())]);
        let inner = std::fs::read(dir.join("x.rpf")).unwrap();
        for x in xs {
            ctx.names.add(x.trim_end_matches(".rpf"));
        }
        archive(&ctx, &g.join("levels.rpf"), &cols, xs.iter().map(|x| (x.trim_end_matches(".rpf"), Some(0), inner.clone())).collect());
        let text = xs.iter().map(|x| format!("<Item>platform:/{x}</Item>")).collect::<String>();
        archive(&ctx, &g.join("common.rpf"), &cols, vec![(LISTS[0], None, text.into_bytes()), (modpack::CHANGE_SET, None, LINE.as_bytes().to_vec())]);
        let root = dir.join("mods");
        let hello = |x: &str| level_file(&ctx, &g, &root, x, "hello.txt").0;
        // (alone it has its copy)
        install(&ctx, &g, &root, &a_level_mod(&dir, "one", &xs[..1], "hello.txt", "one"), false).unwrap();
        assert_eq!(archives_there(&root), TWO);
        at_every_stop(&ctx, &root, &dir, "the other", || install(&ctx, &g, &root, &a_level_mod(&dir, "two", &xs[1..2], "hello.txt", "two"), false).map(drop).unwrap());
        assert_eq!((archives_there(&root), hello(xs[0]), hello(xs[1])), (vec!["levels.rpf".to_string()], "one".into(), "two".into()));
        at_every_stop(&ctx, &root, &dir, "the first out", || uninstall(&ctx, &g, &root, "one").map(drop).unwrap());
        assert_eq!(archives_there(&root), TWO);
        assert_eq!(level_file(&ctx, &g, &root, xs[1], "hello.txt"), ("two".into(), true));
        uninstall(&ctx, &g, &root, "two").unwrap();
        // the name of the car lists' copy
        install(&ctx, &g, &root, &a_level_mod(&dir, "lists", &xs[2..], "hello.txt", "three"), false).unwrap();
        assert_eq!((archives_there(&root), hello(xs[2])), (vec!["levels.rpf".to_string()], "three".into()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Mods installed by a vicerpf that rebuilds `levels.rpf` go over to the copies with the next change, and back when the
    /// game no longer allows it. Every stop on the way leaves a game that starts.
    #[test]
    fn the_two_ways_of_the_levels_switch() {
        let dir = std::env::temp_dir().join(format!("vicerpf-levelswitch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        let root = dir.join("mods");
        let named = [(PROPS, 1), (MAP, 1), (RIDES, 1), (TWICE, 2)];
        let hello = |x: &str| level_file(&ctx, &g, &root, x, "hello.txt");
        // the old way, as a game without the lines has it
        level_lists(&ctx, &g, &[(MAP, 1)]);
        install(&ctx, &g, &root, &a_level_mod(&dir, "props", &[PROPS], "hello.txt", "props"), false).unwrap();
        assert_eq!((archives_there(&root), hello(PROPS)), (vec!["levels.rpf".to_string()], ("props".into(), false)));
        let old = unlocked(&root);
        level_lists(&ctx, &g, &named);
        at_every_stop(&ctx, &root, &dir, "the copies on top", || install(&ctx, &g, &root, &a_level_mod(&dir, "map", &[MAP], "hello.txt", "map"), false).map(drop).unwrap());
        assert_eq!((archives_there(&root), hello(PROPS), hello(MAP)), (TWO.map(String::from).to_vec(), ("props".into(), true), ("map".into(), true)));
        level_lists(&ctx, &g, &[(MAP, 1)]);
        at_every_stop(&ctx, &root, &dir, "one of them back", || redeploy(&ctx, &g, &root).map(drop).unwrap());
        assert_eq!((archives_there(&root), hello(PROPS), hello(MAP)), (["common.rpf", "levels.rpf", "script.rpf"].map(String::from).to_vec(), ("props".into(), false), ("map".into(), true)));
        level_lists(&ctx, &g, &[]);
        at_every_stop(&ctx, &root, &dir, "all of them back", || redeploy(&ctx, &g, &root).map(drop).unwrap());
        assert_eq!((archives_there(&root), hello(PROPS), hello(MAP)), (vec!["levels.rpf".to_string()], ("props".into(), false), ("map".into(), false)));
        uninstall(&ctx, &g, &root, "map").unwrap();
        same_but_the_list(&unlocked(&root), &old, "as the old way had it");
        // the last mod out while the old way is in place
        level_lists(&ctx, &g, &named);
        uninstall(&ctx, &g, &root, "props").unwrap();
        assert_eq!(snapshot(&root), []);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// After a game update the next install builds every copy from the new game, and nothing of the old one is left.
    #[test]
    fn a_game_update_builds_the_copies_of_levels_again() {
        let dir = std::env::temp_dir().join(format!("vicerpf-levelupdate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        let root = dir.join("mods");
        let install = |src: &Path| install(&ctx, &g, &root, src, true).map(drop);
        install(&a_level_mod(&dir, "level", &[PROPS, MAP], "hello.txt", "new")).unwrap();
        install(&a_car_mod(&dir, "vrone")).unwrap();
        let was = snapshot(&root);
        std::fs::write(g.join("appxmanifest.xml"), r#"<Package><Identity Name="x" Version="1.0.3.0" /></Package>"#).unwrap();
        level_files(&ctx, &dir, &g, "updated");
        level_lists(&ctx, &g, &[(MAP, 1), (PROPS, 1)]);
        // (nothing changes the folder before a command that builds)
        list(false, &root, Some(&g), &[]).unwrap();
        assert!(snapshot(&root) == was);
        let e = super::install(&ctx, &g, &root, &a_mod(&dir, "other", &[("a.rpf/hello.txt", b"x")]), false).unwrap_err();
        assert!(format!("{e:#}").contains(r#"is for game version "1.0.2.1", this game is 1.0.3.0"#) && snapshot(&root) == was, "{e:#}");
        let keep = |x: &str| level_file(&ctx, &g, &root, x, "keep.txt");
        at_every_stop(&ctx, &root, &dir, "after the update", || install(&a_mod(&dir, "other", &[("a.rpf/hello.txt", b"x")])).unwrap());
        assert_eq!((keep(PROPS), keep(MAP)), ((format!("updated keep of {PROPS}"), true), (format!("updated keep of {MAP}"), true)));
        assert_eq!(level_file(&ctx, &g, &root, PROPS, "hello.txt"), ("new".into(), true));
        assert_eq!(State::load(&root).unwrap().built_for, "1.0.3.0");
        // the lists and the scripts of the new game, too
        assert!(!list_texts(&ctx, &root.join("rpf/common.rpf")).iter().any(|(_, t)| t.contains(RIDES)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `mod live` with copies of levels: of a mod in the same archive, of one in another, of an installed one, and of a mod
    /// that doesn't allow the copies. The end of `mod live` and a redeploy after a stop give the mods their archives back.
    #[test]
    fn a_stop_of_mod_live_with_copies_of_levels_leaves_a_game_that_starts() {
        let dir = std::env::temp_dir().join(format!("vicerpf-levellive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        let one = a_level_mod(&dir, "one", &[PROPS], "hello.txt", "one");
        let own = a_mod(&dir, "own", &[(&format!("common.rpf/{}", LISTS[0]), b"<a/>")]);
        let lives = [("the same archive", a_level_mod(&dir, "same", &[PROPS], "keep.txt", "live")), ("another", a_level_mod(&dir, "map", &[MAP], "hello.txt", "live")), ("the installed one", one.clone()), ("the old way", own), ("a car", a_car_mod(&dir, "vrone"))];
        let files = |r: &Path| unlocked(r).into_iter().filter(|f| f.0 != "vicerpf/mods.json" && !f.0.ends_with(modpack::SIGNED)).collect::<Vec<_>>();
        for (n, car) in [false, true].into_iter().enumerate() {
            let root = dir.join(format!("mods{n}"));
            install(&ctx, &g, &root, &one, false).unwrap();
            if car {
                install(&ctx, &g, &root, &a_car_mod(&dir, "vrtwo"), false).unwrap();
            }
            let before = files(&root);
            for (what, src) in &lives {
                let to = dir.join("stops");
                let _ = std::fs::remove_dir_all(&to);
                EACH.set(Some((root.clone(), to.clone(), 0)));
                crate::live::run_as(&ctx, &g, src, Some(&root.join("rpf")), None, &std::sync::atomic::AtomicBool::new(true)).unwrap();
                let n = EACH.take().unwrap().2;
                assert!(n > 6, "{what}: {n} steps");
                assert!(files(&root) == before, "{what}");
                let seen = |r: &Path, at: &str| cars_seen_but(&ctx, r, at, Some("vrone"));
                for i in 0..n {
                    let (stop, at) = (to.join(i.to_string()), format!("live of {what}, stop {i} of {n}"));
                    seen(&stop, &at);
                    list(false, &stop, None, &[]).unwrap();
                    seen(&stop, &at);
                    redeploy(&ctx, &g, &stop).unwrap();
                    assert!(files(&stop) == before, "{at}");
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Moves and removals that fail in `mod live` with copies of levels: each one alone, and all from one on. The next
    /// command and a redeploy leave the installed mods' archives.
    #[test]
    fn a_move_that_fails_in_mod_live_with_copies_of_levels_leaves_a_game_that_starts() {
        let dir = std::env::temp_dir().join(format!("vicerpf-levellivefails-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        let (root, on) = (dir.join("mods"), dir.join("on"));
        install(&ctx, &g, &root, &a_level_mod(&dir, "one", &[PROPS], "hello.txt", "one"), false).unwrap();
        let files = |r: &Path| unlocked(r).into_iter().filter(|f| f.0 != "vicerpf/mods.json" && !f.0.ends_with(modpack::SIGNED)).collect::<Vec<_>>();
        let before = files(&root);
        let own = a_mod(&dir, "own", &[(&format!("common.rpf/{}", LISTS[0]), b"<a/>")]);
        for (what, src) in [("another", a_level_mod(&dir, "map", &[MAP, PROPS], "keep.txt", "live")), ("the old way", own)] {
            let try_with = |refused: Refused, at: &str| {
                let _ = std::fs::remove_dir_all(&on);
                copy_as_it_is(&root, &on);
                REFUSED.set(Some((refused, 0)));
                let _ = crate::live::run_as(&ctx, &g, &src, Some(&on.join("rpf")), None, &std::sync::atomic::AtomicBool::new(true));
                let n = REFUSED.take().unwrap().1;
                cars_seen(&ctx, &on, at);
                list(false, &on, None, &[]).unwrap();
                cars_seen(&ctx, &on, &format!("{at}, then the next command"));
                redeploy(&ctx, &g, &on).unwrap();
                assert!(files(&on) == before, "{at}");
                n
            };
            let n = try_with(Box::new(|_| false), what);
            assert!(n > 6, "{what}: {n} steps");
            for i in 0..n {
                try_with(Box::new(move |k| k == i), &format!("live of {what}, {i} of {n} fails"));
                try_with(Box::new(move |k| k >= i), &format!("live of {what}, all from {i} of {n} fail"));
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `mod reads` compares a copy of a level with the game's own.
    #[test]
    fn mod_reads_tells_the_games_own_files_in_the_copy_of_a_level() {
        let dir = std::env::temp_dir().join(format!("vicerpf-levelreads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ctx, g) = level_game(&dir);
        let root = dir.join("mods");
        install(&ctx, &g, &root, &a_level_mod(&dir, "one", &[PROPS, MAP], "hello.txt", "one"), false).unwrap();
        install(&ctx, &g, &root, &a_car_mod(&dir, "vrone"), false).unwrap();
        let open = |p: PathBuf| vicerpf_core::rpf::Archive::open(&ctx.exe, &p).unwrap();
        let (a, stock, copies) = (open(root.join("rpf/script.rpf")), open(g.join("script.rpf")), stock_of_copies(&ctx, &g, &small_now(&root).unwrap()));
        assert_eq!(copies.len(), 3);
        let mut out = Vec::new();
        walk_reads(&ctx, &a, Some(&stock), &copies, &[(0, u64::MAX)], &mut out).unwrap();
        let changed: Vec<&str> = out.iter().filter(|f| f.1).map(|f| f.0.as_str()).collect();
        // (one of three files in each level's copy, one of two in the car lists', and the script that is no mod's)
        assert_eq!((out.len(), changed.len()), (9, 3), "{out:?}");
        assert!(changed.iter().filter(|c| c.ends_with("hello.txt")).count() == 2, "{changed:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The list a vicerpf without the copies wrote is read as it was, and one with them comes back the same.
    #[test]
    fn the_copies_are_in_the_list_of_the_mods() {
        let small = |cars: bool, levels: &[&str]| Small { cars, levels: levels.iter().map(|x| x.to_string()).collect() };
        for s in [small(false, &[]), small(true, &[]), small(false, &[PROPS]), small(true, &[MAP, PROPS])] {
            assert_eq!(unmarked(&marked("1.0.2.1", &s), &json!(s.levels)), ("1.0.2.1".to_string(), s));
        }
        assert_eq!(unmarked("1.0.2.1", &Value::Null), ("1.0.2.1".into(), Small::default()));
        assert_eq!(unmarked("1.0.2.1 (cars in script.rpf)", &Value::Null), ("1.0.2.1".into(), small(true, &[])));
        // a vicerpf that knows only the cars' way takes each list with a level for another version of the game
        for s in [small(false, &[PROPS]), small(true, &[PROPS])] {
            assert!(!marked("1.0.2.1", &s).ends_with(SMALL_MARK) && marked("1.0.2.1", &s) != "1.0.2.1");
        }
    }
}
