- `mod pack` writes each archive under a temporary name of its own, `<name>.<number>-<number>.partial`, so two commands can build
  into one folder at the same time. If a command was killed, that file is safe to delete.
- One `mod pack` at a time puts its files into an output folder, and with `--loose` the whole run has the folder to itself.
  Another one waits about a second, then stops with an error that says what to do. A lock file that a killed command left does
  not stop the next one.
- `mod pack` into the `rpf` folder of a mods folder and the commands that change that folder, such as `mod install`, take
  turns too.
- `vicerpf mcp --out` finds out whether the folder is in the game folder by the folder itself, not by how its path is written.
  `extract`, `convert` and `patch` ask that for each file too, so `--out` can be a folder the game folder is in.
- `mod pack --loose` puts new files into a mods folder in the game folder, whatever that folder is called.
- `mod live` keeps a file of your own in place of an archive that only the installed copy of the mod changes. It is called
  `<archive>.kept`.
- A file that vicerpf kept for you stays on its list while its folder is away, for example on a drive that is not connected.
  The message names it.
- `mod live` calls the game's own archive under a second name in the mods folder a link, and says to remove it.
- When undoing a change stops on a file in use, the message says to close the game, and the exit code is 3.
- `replace`, `add`, `delete`, `rename`, `repack` and the MCP `patch` refuse the archive they read as `-o` under any name of it,
  such as a hard link or a path through a share.
- An archive that is being replaced is kept as `<name>.vicerpf-<number>.old` until the new one is in place. If a command was
  stopped there, the next one that writes to that folder puts it back and says so. `mod pack` calls it
  `<name>.vicerpf-pack-<number>.old`, and only the next `mod pack` into that folder puts it back. The other `mod` commands
  leave it alone, and name it when the archive is missing. A file of your own called `<name>.old` or `<name>.partial` stays.
- If a command was killed while it put a converted ped or map into the mods folder, the next `mod` command removes the
  half-written pack. `gta5 handling` leaves a file of your own beside the patch alone.
- `repack --only` refuses a folder that holds no files, and names it.
- **Changed for scripts:** `mod init` in a folder that has a manifest changes only the files and the game version in it, and
  keeps every other field. `--name`, `--version` and the like no longer change a field that is there: it warns, the exit code
  is 0, and you edit the file. The window writes what you typed and keeps the rest. A manifest that cannot be read is refused.
- **Changed for scripts:** `extract` and `convert` leave a file that is there with other contents as it is, name it, write the
  rest and exit 1. `--overwrite` writes over it. The same contents again is no error. `tui` has the flag too, and the MCP
  `extract` and `convert` have `overwrite`.
- **Changed for scripts:** `replace`, `delete`, `rename`, `add` and `repack` stop with exit 1 when a file is there at `-o`, and
  leave it as it is. `--overwrite` writes over it. The MCP `patch` does the same and has `overwrite`.
- **Changed for scripts:** `fit` does the same for a file at `-o`, and `diff` for a file at `--changelog`. Both have `--overwrite`.
- **Changed for scripts:** `lang export` leaves a file that is there at `-o`, so it no longer writes over a translation. `lang import`
  writes nothing when a table is there with other contents. Both exit 1, and both have `--overwrite`.
- **Changed for scripts:** `convert --clip` into a folder that was converted before without `--clip` needs `--overwrite`, because
  the `.glb` files have other contents then.
- **Changed for scripts:** `repack` refuses an `-o` that is there in the folder it reads, with `--overwrite` too.
- `--overwrite` puts a new file in the place of the old one when the new one is whole. If the old file has a second name (a hard
  link), that name keeps the old contents. A command that is stopped leaves the old file.
- An output file that is read-only is an error on Linux and macOS too, as on Windows, and stays as it is.
- `diff --changelog` refuses to write over one of the two archives. `replace` and `add` refuse an `-o` that is the file they put in.
- Saving a file or a model from the native app (app/) over an old one keeps the old one until the new one is whole.
