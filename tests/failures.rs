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
        vec!["profile", "inspect", &file],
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
