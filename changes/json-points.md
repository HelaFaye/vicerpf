- For launchers and other programs: with `--json`, `mod install`, `uninstall`, `on`, `off`, `order`, `redeploy`, `loader`, `init`
  and `zip` now end with a line of JSON that says what was done. Before this, the last line was plain text. If your program
  reads that text, it is in the field `text` now.
- A `mod` command that fails with `--json` prints `{"error": ..., "code": ...}` as its last line on stdout. The code stays the
  same when the words change. docs/LAUNCHERS.md lists them. The errors inside `mod check --json` have no codes yet.
- `mod check --json` also gives the mod's `name`, `version` and `author`.
- `mod list --json` has one more line: whether the mod loader is there, its version, and the version `mod loader` gets.
- A big archive now says how far it is with `--json`, at most twice a second. A texture store does not yet.
