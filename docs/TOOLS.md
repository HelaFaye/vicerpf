# Calling vicerpf from another program

How a tool (a mod manager, a character editor, a script) runs `vicerpf.exe` and tells what happened. Installing
mods for players is in [LAUNCHERS.md](LAUNCHERS.md); this page is what every command does at the edges.

## Exit codes

| code | meaning |
|---|---|
| 0 | done |
| 1 | the command failed: the reason is the last line on stderr |
| 2 | the command line is wrong (an unknown command, a missing argument): stderr has the usage |
| 3 | a game file is open in another program, most likely the running game, or the mod's zip is: close it and run the command again |

`mod check` and `verify` exit 1 when they find a problem, after listing every one.

`extract` and `convert` leave a file that is there with other contents as it is: they name it on stderr, write the
rest, count it as failed and exit 1. If your tool runs them again into the same folder and wants the new contents,
pass `--overwrite`. The same contents again is exit 0.

`replace`, `delete`, `rename`, `add` and `repack` stop with exit 1 when a file is there at `-o`, whatever is in it, and
leave it as it is. `--overwrite` writes over it. If your tool writes the same archive on every run, pass it.
`fit` and `lang export` do the same for their `-o`, and `diff` for its `--changelog` file. `lang import` stops when one of
its tables is there with other contents, and writes none of them.

## Errors

An error is one line, the last one on stderr: `error: ` and then the whole reason, its causes joined by `: ` and
`; `. Show that line to the user as it is. For example:

```
error: opening C:\Games\GTA VI\x.rpf: The system cannot find the file specified. (os error 2)
```

When the running game holds a file vicerpf needs (`packs.rpf` while the game runs under larp), the line starts
`error: a game file is open in another program, most likely the running game` and the exit code is 3, so a tool can
ask the player to close the game instead of showing a bare open error. When it is the mod's zip that is open in
another program, the exit code is 3 too, and the line starts with the zip's path: `error: <zip> is open in another
program: close whatever has it open and run this again`. Warnings and notes go to stderr before it,
as `warning: ` and `note: ` lines.

With `--json`, a `mod` command also prints the error as its last line on stdout (not for a mistake in the command line, exit code 2), with a short code that stays the same when
the words change (from 0.18.0 on): [LAUNCHERS.md](LAUNCHERS.md#errors) has the codes.

## JSON

`--json` goes anywhere on the command line. Lists are one JSON object per line, so an empty list is no output at all (but `mod list` always has its line about the loader);
a summary is one object. Skip a line that has no field you know: a later version can add new ones. These give JSON:

- `ls --json <archive>`: one object per entry: `path`, `hash`, `name` (null when the name list doesn't have it),
  `type`, `size`, `virtual` (a resource's virtual block, else null), `stored`, `offset`, `encrypted`, and the chunks.
- `extract --json <archive>`: one `{"path": ...}` per file written, then `{"extracted": n, "failed": n}`.
- `info --json <archive>`: one object with the header and table summary.
- `mod list --json`, `mod check --json`, `mod install --json` and the other commands that change the mods folder: as in
  [LAUNCHERS.md](LAUNCHERS.md).
- `find --json <game folder> <pattern>` and `grep --json <path> <text>`: one `{"path": ...}` per entry found.
- `verify --json <path>`: one `{"archive": ..., "problem": ...}` (or `"note"`) per finding, then one summary,
  `{"archives": n, "entries": n, "decoded": bool, "read": bool, "problems": n, "notes": n}`.
- `diff --json <old> <new>`: one object, `{"added": [...], "changed": [...], "removed": [...], "unnamed_added": n}`.
- `names stats --json <game folder>`: one `{"archive": ..., "entries": n, "named": n, "mismatch": n}` per archive.
- `hash --json <text>` gives `joaat`, `joaat_signed`, `name64` and `text`. `whatis --json <hash>` gives `hash`,
  `kind`, `name`, `reading` and `source`.
- `refs`, `search` and `texture` take `--json` too. Run one and read the fields.

## Without the name list

Every command works without a name list. Entries it doesn't name show as their 64-bit hash (`common.rpf/fe9d2147482661cc`),
and `name` is null in JSON. `vicerpf names build <game folder>` makes the list once (`VICERPF_NAMES` points at
another one). A list named with `--names` must exist, or the command fails (exit 1).

## Checked by

`tests/failures.rs` runs each command's failure case through the built program: exit 1 with one `error:` line last
on stderr, 2 for a wrong command line, and 3 for a file held open by another program (Windows).
