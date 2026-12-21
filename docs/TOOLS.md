# Calling vicerpf from another program

How a tool (a mod manager, a character editor, a script) runs `vicerpf.exe` and tells what happened. Installing
mods for players is in [LAUNCHERS.md](LAUNCHERS.md); this page is what every command does at the edges.

## Exit codes

| code | meaning |
|---|---|
| 0 | done |
| 1 | the command failed: the reason is the last line on stderr |
| 2 | the command line is wrong (an unknown command, a missing argument): stderr has the usage |
| 3 | a game file is open in another program, most likely the running game: close it and run the command again |

`mod check` and `verify` exit 1 when they find a problem, after listing every one.

## Errors

An error is one line, the last one on stderr: `error: ` and then the whole reason, its causes joined by `: ` and
`; `. Show that line to the user as it is. For example:

```
error: opening C:\Games\GTA VI\x.rpf: The system cannot find the file specified. (os error 2)
```

When the running game holds a file vicerpf needs (`packs.rpf` while the game runs under larp), the line starts
`error: a game file is open in another program, most likely the running game` and the exit code is 3, so a tool can
ask the player to close the game instead of showing a bare open error. Warnings and notes go to stderr before it,
as `warning: ` and `note: ` lines.

## JSON

`--json` goes anywhere on the command line. Lists are one JSON object per line, so an empty list is no output at all;
a summary is one object. These give JSON:

- `ls --json <archive>`: one object per entry: `path`, `hash`, `name` (null when the name list doesn't have it),
  `type`, `size`, `virtual` (a resource's virtual block, else null), `stored`, `offset`, `encrypted`, and the chunks.
- `extract --json <archive>`: one `{"path": ...}` per file written, then `{"extracted": n, "failed": n}`.
- `info --json <archive>`: one object with the header and table summary.
- `mod list --json`, `mod check --json`, `mod install --json`: as in [LAUNCHERS.md](LAUNCHERS.md).
- `find --json <game folder> <pattern>` and `grep --json <path> <text>`: one `{"path": ...}` per entry found.
- `verify --json <path>`: one `{"archive": ..., "problem": ...}` (or `"note"`) per finding, then one summary,
  `{"archives": n, "entries": n, "decoded": bool, "read": bool, "problems": n, "notes": n}`.
- `diff --json <old> <new>`: one object, `{"added": [...], "changed": [...], "removed": [...], "unnamed_added": n}`.
- `names stats --json <game folder>`: one `{"archive": ..., "entries": n, "named": n, "mismatch": n}` per archive.
- `hash --json <text>` gives `joaat`, `joaat_signed`, `name64` and `text`. `whatis --json <hash>` gives `hash`,
  `kind`, `name`, `reading` and `source`.
- `refs`, `search` and `texture` take `--json` too. Run one and read the fields.

## Access-profile inspection

`vicerpf profile inspect <access.json>` validates a version 1
`repack.upload/access-profile` sidecar and prints a sanitized summary. It needs no game folder,
executable, decryption key or name list. Add `--json` for one machine-readable summary object.

The inspection reports source/range counts, exact versus approximate versus address-only provenance,
collector completeness, and DirectStorage file/memory counters. Request counts are per touched 64 KiB
bucket; exact file-byte buckets partition file-source bytes, while non-exact full-extent memory records
can aggregate the same operation across several buckets. Their memory byte/request/duration fields may
therefore exceed the run-level totals and are not unique-operation totals. The inspector validates those
relationships without treating bucket aggregates as run totals. It does not print source paths, raw
addresses or offsets. It does not open archives, map source ranges to entries, generate a repack or
prefetch plan, or modify any file.

Mapping is deliberately not inferred from a filename. The current OpenEra/SixEra exporter leaves source
sizes and SHA-256 fingerprints unknown, and a consumer must independently verify source identity against
a local archive before mapping offsets. Even a profile with fingerprints is only inspected by this
command; archive mapping remains a separate, explicit operation. CPU loads, GPU shader loads and ordinary
file I/O are not observed by the current DirectStorage instrumentation.

## Without the name list

Every command works without a name list. Entries it doesn't name show as their 64-bit hash (`common.rpf/fe9d2147482661cc`),
and `name` is null in JSON. `vicerpf names build <game folder>` makes the list once (`VICERPF_NAMES` points at
another one). A list named with `--names` must exist, or the command fails (exit 1).

## Checked by

`tests/failures.rs` runs each command's failure case through the built program: exit 1 with one `error:` line last
on stderr, 2 for a wrong command line, and 3 for a file held open by another program (Windows).
