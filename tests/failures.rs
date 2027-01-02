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
fn profile_inspect_is_read_only_sanitized_and_needs_no_game() {
    let d = scratch("profile-inspect");
    let path = d.join("access.json");
    let profile = serde_json::json!({
        "format": "repack.upload/access-profile",
        "format_version": 1,
        "producer": {
            "name": "SixEra",
            "revision": null,
            "instrumentation": "directstorage-source-v1"
        },
        "run": {
            "started_at": null,
            "ended_at": null,
            "game_build": null,
            "workload_id": null,
            "cache_state": "unknown",
            "storage": {"medium": "unknown", "device": null, "filesystem": null},
            "host": {"os": "Windows", "architecture": "x86_64"}
        },
        "coverage": {
            "event_sources": [
                "directstorage_file_source",
                "directstorage_explicit_memory_source"
            ],
            "cpu_loads": "not_observed",
            "gpu_shader_loads": "not_observed",
            "ordinary_file_io": "not_observed",
            "sampling": "unsampled",
            "ranges_complete": true,
            "range_count": 1,
            "omitted_range_count": 0,
            "dropped_event_count": 0,
            "duration_semantics": "source_operation_time_inclusive_per_touched_bucket"
        },
        "sources": [{
            "source_id": "s0",
            "path": "data/common.rpf",
            "path_scope": "title_relative",
            "size_bytes": null,
            "sha256": null
        }],
        "ranges": [{
            "source_id": "s0",
            "precision": "exact",
            "offset_bytes": 0,
            "bin_size_bytes": 65536,
            "file_requests": 1,
            "file_bytes": 4096,
            "memory_requests": 0,
            "memory_bytes": 0,
            "duration_ns": 1000
        }],
        "totals": {
            "file_requests": 1,
            "file_bytes": 4096,
            "memory_requests": 0,
            "memory_bytes": 0,
            "unattributed_memory_requests": 0,
            "dropped_event_count": 0
        }
    });
    let bytes = serde_json::to_vec_pretty(&profile).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let path_arg = path.to_string_lossy().into_owned();
    let output = Command::new(env!("CARGO_BIN_EXE_vicerpf"))
        .args(["profile", "inspect", &path_arg, "--json"])
        .env_remove("VICERPF_NAMES")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let summary: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(summary["valid"], true);
    assert_eq!(summary["source_identity"]["quality"], "missing_fingerprints");
    assert_eq!(summary["source_identity"]["verified_against_archive"], false);
    assert_eq!(summary["archive_mapping"]["performed"], false);
    assert_eq!(summary["optimization_allowed"], false);

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("data/common.rpf"));
    assert!(!stdout.contains("offset_bytes"));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);

    let _ = std::fs::remove_dir_all(&d);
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
