//! Each command's failure, as a program that calls vicerpf sees it (docs/TOOLS.md): exit code 1 and one line,
//! "error: ...", last on stderr; 2 for a command line that is wrong; 3 for a file another program holds open.

use std::path::{Path, PathBuf};
use std::process::Command;

fn run(args: &[&str]) -> (i32, String) {
    // no name list and no remembered game folder change what is tried
    let out = Command::new(env!("CARGO_BIN_EXE_vicerpf")).args(args).env_remove("VICERPF_NAMES").output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn last_line(err: &str) -> &str {
    err.trim_end().lines().last().unwrap_or("")
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("vicerpf-failures-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn every_command_fails_with_one_error_line_and_exit_code_1() {
    let d = scratch("cmds");
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let (missing, exe) = (s(&d.join("missing")), s(&d.join("missing").join("game_scarlett_master.exe")));
    let (rpf, entry, file) = (format!("{missing}/x.rpf"), format!("{missing}/x.rpf/a.txt"), s(&d.join("missing.txt")));
    let out = s(&d.join("out"));
    let cases: Vec<Vec<&str>> = vec![
        vec!["info", &rpf],
        vec!["ls", &rpf],
        vec!["convert", &rpf],
        vec!["toc", &rpf],
        vec!["cat", &entry],
        vec!["extract", &rpf],
        vec!["find", &missing, "*"],
        vec!["index", &missing],
        vec!["grep", &rpf, "text"],
        vec!["diff", &rpf, &rpf],
        vec!["replace", "--out", &out, &entry, &file],
        vec!["delete", "--out", &out, &entry],
        vec!["rename", "--out", &out, &entry, "b.txt"],
        vec!["add", "--out", &out, &rpf, "a.txt", &file],
        vec!["repack", "--out", &out, &rpf, &missing],
        vec!["verify", &rpf],
        vec!["refs", &missing, "name"],
        vec!["search", &missing, "word"],
        vec!["catalog", "weapons", &missing],
        vec!["map", "export", &missing],
        vec!["lang", "export", "--out", &out, &missing, "american"],
        vec!["texture", "encode", "--header", &file, "--stored", &file, "--out", &out, &file],
        vec!["gta5", "handling", &file, "--out", &out],
        vec!["gta5", "handling", &file, "--game", &missing, "--out", &out],
        vec!["mod", "check", &missing, &missing],
        vec!["mod", "pack", &missing, &missing, "--out", &missing],
        vec!["mod", "install", "--mods", &missing, &missing, &file],
        vec!["mod", "zip", &missing],
        vec!["--exe", &exe, "ls", &rpf],
        vec!["--names", &file, "ls", &rpf],
    ];
    let mut wrong = Vec::new();
    for c in &cases {
        let (code, err) = run(c);
        let last = last_line(&err);
        if code != 1 || !last.starts_with("error: ") || err.lines().filter(|l| l.starts_with("error: ")).count() != 1 {
            wrong.push(format!("{c:?}: exit {code}, stderr {err:?}"));
        }
    }
    let _ = std::fs::remove_dir_all(&d);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_wrong_command_line_exits_2() {
    assert_eq!(run(&["ls"]).0, 2);
    assert_eq!(run(&["no-such-command"]).0, 2);
    // --car is for one car: with --game every car would be converted
    let (code, err) = run(&["gta5", "handling", "x", "--game", "g", "--car", "X", "--out", "o"]);
    assert!(code == 2 && err.contains("--car") && err.contains("--game"), "exit {code}: {err}");
}

/// The running game holds packs.rpf without sharing it: vicerpf says so plainly and exits 3.
#[cfg(windows)]
#[test]
fn a_file_another_program_holds_exits_3() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = scratch("held");
    let exe = d.join("game_scarlett_master.exe");
    std::fs::write(&exe, b"MZ").unwrap();
    std::fs::write(d.join("packs.rpf"), b"RPF9").unwrap();
    let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&exe).unwrap();
    let (code, err) = run(&["--exe", &exe.to_string_lossy(), "ls", &d.join("packs.rpf").to_string_lossy()]);
    drop(held);
    let _ = std::fs::remove_dir_all(&d);
    let last = last_line(&err);
    assert!(code == 3 && last.starts_with("error: a game file is open in another program, most likely the running game"), "exit {code}: {err}");
}

/// `mod list --game` names each or_loader mod it can't read: on stderr, or with `--json` as a line of its own that is
/// not a mod (it has no `name`). The list is still a list, so the exit code is 0.
#[test]
fn mod_list_names_the_or_loader_mods_it_cannot_read() {
    let d = scratch("or-loader");
    let put = |f: &str, t: &str| {
        std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
        std::fs::write(d.join(f), t).unwrap();
    };
    put("game/appxmanifest.xml", r#"<Package><Identity Name="x" Version="1.0.2.1"/></Package>"#);
    // not JSON; a file it names is outside; an install.xml with no path; one that is read, one turned off, one of another loader
    put("game/mods/broken/mod.json", r#"{"schema":"openrage-mod/1","#);
    put("game/mods/outside/mod.json", r#"{"schema":"openrage-mod/1","id":"outside","archive_patches":[{"archive":"a.rpf","row":["x"],"body":"../../x"}]}"#);
    put("game/mods/lml/install.xml", "<EasyInstall><Name>L</Name><Resources><Resource><FileReplacement></FileReplacement></Resource></Resources></EasyInstall>");
    put("game/mods/good/mod.json", r#"{"schema":"openrage-mod/1","id":"good"}"#);
    put("game/mods/good/data/a/hello.txt", "x");
    put("game/mods/off/mod.json", r#"{"schema":"openrage-mod/1","id":"off","enabled":false}"#);
    put("game/mods/other/mod.json", r#"{"name":"another loader's"}"#);
    put("mods/readme.txt", "");
    let (g, m) = (d.join("game"), d.join("mods"));
    let list = |json: &[&str]| {
        let args = [json, &["mod", "list", "--mods", m.to_str().unwrap(), "--game", g.to_str().unwrap()]].concat();
        let out = Command::new(env!("CARGO_BIN_EXE_vicerpf")).args(args).env_remove("VICERPF_NAMES").output().unwrap();
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
        (out.status.code(), text(out.stdout), text(out.stderr))
    };
    let bad = ["broken", "lml", "outside"];
    let (code, out, err) = list(&[]);
    assert_eq!(code, Some(0), "{err}");
    let mut told: Vec<_> = err.lines().filter(|l| l.contains("or_loader")).collect();
    told.sort();
    assert_eq!(told.len(), bad.len(), "{out}{err}");
    assert!(told.iter().zip(bad).all(|(t, b)| t.starts_with("warning: ") && t.contains(b)), "{told:?}");
    let (code, out, err) = list(&["--json"]);
    assert_eq!(code, Some(0), "{err}");
    let lines: Vec<serde_json::Value> = out.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect();
    let mut names: Vec<_> = lines.iter().filter(|l| l["error"].as_str().is_some_and(|e| !e.is_empty())).filter_map(|l| l["or_loader_unread"].as_str()).collect();
    names.sort();
    assert_eq!(names, bad, "{out}");
    assert!(lines.iter().all(|l| l.get("name").is_none()), "{out}");
    std::fs::remove_dir_all(&d).unwrap();
}

/// `mod init` writes down the pack in the mod folder's own `own`, and says nothing of it as a file it left out.
#[test]
fn mod_init_takes_the_pack_in_the_mod_folder() {
    let d = scratch("init-pack");
    for f in ["a.rpf/hello.txt", "own/rpf/pack/q/q.rpf"] {
        std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
        std::fs::write(d.join(f), "x").unwrap();
    }
    let (code, err) = run(&["mod", "init", "--name", "m", "--build", "1.0.2.1", d.to_str().unwrap()]);
    assert!(code == 0 && !err.contains("left out"), "{code} {err}");
    let m: serde_json::Value = serde_json::from_slice(&std::fs::read(d.join("vicerpf-mod.json")).unwrap()).unwrap();
    assert!(m["files"] == serde_json::json!(["a.rpf/hello.txt"]) && m["pack"].is_string(), "{m}");
    std::fs::remove_dir_all(&d).unwrap();
}

/// `fit` leaves a file that is there as it is: it needs `--overwrite`, and that gets as far as reading the donor.
#[test]
fn fit_needs_overwrite_for_a_file_that_is_there() {
    let d = scratch("fit");
    let s = |n: &str| d.join(n).to_string_lossy().into_owned();
    let (donor, model, out) = (s("donor.glb"), s("model.obj"), s("out.glb"));
    for f in [&donor, &model, &out] {
        std::fs::write(f, b"mine").unwrap();
    }
    let (code, err) = run(&["fit", &donor, &model, "-o", &out]);
    assert!(code == 1 && last_line(&err).contains("is there and stays as it is: --overwrite"), "{code} {err}");
    let (code, err) = run(&["fit", "--overwrite", &donor, &model, "-o", &out]);
    assert!(code == 1 && !last_line(&err).contains("--overwrite"), "{code} {err}");
    assert_eq!(std::fs::read(&out).unwrap(), b"mine");
    let _ = std::fs::remove_dir_all(&d);
}

/// `fit` makes the folders of its new file, as the other commands do.
#[test]
fn fit_makes_the_folder_it_writes_to() {
    let d = scratch("fit-folder");
    let s = |n: &str| d.join(n).to_string_lossy().into_owned();
    // one triangle: three corners, then its three indices
    let mut bin: Vec<u8> = [0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
    bin.extend([0u16, 1, 2, 0].iter().flat_map(|i| i.to_le_bytes()));
    let mut doc = br#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],"buffers":[{"byteLength":44}],"bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":6}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}]}"#.to_vec();
    doc.resize(doc.len().next_multiple_of(4), b' ');
    let mut glb = b"glTF".to_vec();
    for n in [2, 28 + doc.len() + bin.len(), doc.len()] {
        glb.extend((n as u32).to_le_bytes());
    }
    glb.extend([b"JSON", &doc[..]].concat());
    glb.extend((bin.len() as u32).to_le_bytes());
    glb.extend([b"BIN\0", &bin[..]].concat());
    std::fs::write(s("donor.glb"), glb).unwrap();
    std::fs::write(s("model.obj"), "v 0 0 0\nv 2 0 0\nv 0 2 0\nf 1 2 3\n").unwrap();
    let out = d.join("mod").join("some.rpf").join("prop.zdr.glb");
    let (code, err) = run(&["fit", &s("donor.glb"), &s("model.obj"), "-o", &out.to_string_lossy()]);
    assert_eq!(code, 0, "{err}");
    assert!(out.is_file());
    let _ = std::fs::remove_dir_all(&d);
}

/// With VICERPF_GAME_DIR: `--like` and `--textures` on add, and `repack --only` with `--like`: the new archive's id is
/// name64 of its file's name, and --like with no added file of that type is an error.
#[test]
#[ignore = "reads the package: VICERPF_GAME_DIR=... cargo test --release -- --ignored"]
fn new_models_on_the_command_line() {
    let Ok(game) = std::env::var("VICERPF_GAME_DIR") else { return };
    let game = game.replace('\\', "/");
    let d = scratch("models");
    let s = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let ok = |args: &[&str]| {
        let (code, err) = run(args);
        assert_eq!(code, 0, "{args:?}: {err}");
    };
    let exe = format!("{game}/game_scarlett_master.exe");
    // its list has one texture more than its model names, so a list made from the model is not the same
    let stock = "088f72932ab51f5b.zdr";
    ok(&["--exe", &exe, "extract", &format!("{game}/levels.rpf"), "-p", "*/am_billboards.rpf", "-o", &s(&d.join("x"))]);
    let rpf = s(&d.join("x/levels.rpf/levels/americas/props/roadside/am_billboards.rpf"));
    let model = d.join("new/vh_test_billboard.zdr");
    std::fs::create_dir_all(model.parent().unwrap()).unwrap();
    let cat = Command::new(env!("CARGO_BIN_EXE_vicerpf")).args(["--exe", &exe, "cat", "--loose", &format!("{rpf}/{stock}")]).output().unwrap();
    assert!(cat.status.success());
    std::fs::write(&model, &cat.stdout).unwrap();

    let e = vicerpf_core::exe::Exe::load(Path::new(&exe)).unwrap();
    let open = |p: &Path| vicerpf_core::rpf::Archive::open(&e, p).unwrap();
    let name = |n: &str| vicerpf_core::write::naming(&e, n).0;
    let list = |p: &Path, n: &str| {
        let a = open(p);
        let h = if n == stock { 0x088f_7293_2ab5_1f5b } else { name(n) };
        let i = a.entries.iter().position(|x| x.name == h).unwrap();
        a.texture_lists(&e).unwrap()[i].clone().unwrap()
    };
    let new = "vh_test_billboard.zdr";
    let added = d.join("added.rpf");
    ok(&["--exe", &exe, "add", "--out", &s(&added), &rpf, new, &s(&model), "--like", stock]);
    assert_eq!(list(&added, new), list(Path::new(&rpf), stock));
    // another path: this process keeps the first one open
    let added = d.join("added2.rpf");
    ok(&["--exe", &exe, "add", "--out", &s(&added), &rpf, new, &s(&model), "--like", stock, "--textures", "0000000000000005,vh_tex"]);
    let mut want = vec![5, vicerpf_core::hash::name64("vh_tex")];
    want.sort_unstable();
    assert_eq!(list(&added, new), want);

    let only = d.join("VH_Extra.rpf");
    ok(&["--exe", &exe, "repack", "--only", "--out", &s(&only), &rpf, &s(&d.join("new")), "--like", stock]);
    assert_eq!((open(&only).entries.len(), list(&only, new)), (1, list(Path::new(&rpf), stock)));
    let id = |p: &Path| u64::from_le_bytes(std::fs::read(p).unwrap()[0x10..0x18].try_into().unwrap());
    assert_eq!(id(&only), vicerpf_core::hash::name64("vh_extra"));
    assert_eq!(id(&added), id(Path::new(&rpf)));

    // an archive that is there is written over only with --overwrite
    let there = d.join("there.rpf");
    std::fs::write(&there, b"another archive").unwrap();
    let (code, err) = run(&["--exe", &exe, "add", "--out", &s(&there), &rpf, new, &s(&model), "--like", stock]);
    assert!(code == 1 && last_line(&err).contains("--overwrite"), "{code} {err}");
    assert_eq!(std::fs::read(&there).unwrap(), b"another archive");
    // the other commands that write one, and the changelog
    let (to, entry, folder) = (s(&there), format!("{rpf}/{stock}"), s(&d.join("new")));
    let cases: [&[&str]; 5] = [
        &["replace", "--out", &to, &entry, &s(&model)],
        &["delete", "--out", &to, &entry],
        &["rename", "--out", &to, &entry, new],
        &["repack", "--out", &to, &rpf, &folder, "--like", stock],
        &["diff", &rpf, &s(&added), "--changelog", &to],
    ];
    for c in cases {
        let mut args = vec!["--exe", exe.as_str()];
        args.extend(c);
        let (code, err) = run(&args);
        assert!(code == 1 && last_line(&err).contains("is there and stays as it is: --overwrite"), "{c:?}: {code} {err}");
        assert_eq!(std::fs::read(&there).unwrap(), b"another archive", "{c:?}");
    }
    // a file in the folder that `repack` reads is no output either
    let inside = d.join("inside/vh_test_billboard.zdr");
    std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
    std::fs::copy(&model, &inside).unwrap();
    let (code, err) = run(&["--exe", &exe, "repack", "--overwrite", "--out", &s(&inside), &rpf, &s(&d.join("inside")), "--like", stock]);
    assert!(code == 1 && last_line(&err).contains("is in the folder being read"), "{code} {err}");
    assert!(std::fs::read(&inside).unwrap() == cat.stdout);
    ok(&["--exe", &exe, "add", "--overwrite", "--out", &s(&there), &rpf, new, &s(&model), "--like", stock]);
    assert!(std::fs::read(&there).unwrap().starts_with(b"9FPR"));

    // a file the command reads is no output, whatever the flag
    let was = std::fs::read(&rpf).unwrap();
    let refused = |args: &[&str]| {
        let (code, err) = run(args);
        assert!(code == 1 && err.contains("is a file being read"), "{args:?}: {code} {err}");
    };
    refused(&["--exe", &exe, "replace", "--overwrite", "--out", &s(&model), &format!("{rpf}/{stock}"), &s(&model)]);
    refused(&["--exe", &exe, "add", "--overwrite", "--out", &s(&model), &rpf, new, &s(&model), "--like", stock]);
    refused(&["--exe", &exe, "diff", &rpf, &s(&there), "--changelog", &rpf]);
    assert!(std::fs::read(&model).unwrap() == cat.stdout && std::fs::read(&rpf).unwrap() == was);

    std::fs::create_dir_all(d.join("text")).unwrap();
    std::fs::write(d.join("text/a.txt"), b"a").unwrap();
    let (code, err) = run(&["--exe", &exe, "repack", "--out", &s(&d.join("no.rpf")), &rpf, &s(&d.join("text")), "--like", stock]);
    assert!(code == 1 && last_line(&err).contains("no added file is of its type"), "{code} {err}");
    // a header on a file that isn't stored as a resource is refused
    let (code, err) = run(&["--exe", &exe, "add", "--out", &s(&d.join("no.rpf")), &rpf, "a.txt", &s(&model)]);
    assert!(code == 1 && last_line(&err).contains("given as a resource"), "{code} {err}");
    let _ = std::fs::remove_dir_all(d);
}
