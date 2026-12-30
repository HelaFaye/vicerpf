# vicerpf mods in a launcher

How a launcher or mod site installs a vicerpf mod for its users. It runs `vicerpf.exe` and reads its JSON, so
there is no library to link and nothing to port. Exit codes, errors and JSON for every command are in [TOOLS.md](TOOLS.md).
If you call `extract` or `convert` into a folder that has files from before, pass `--overwrite`. Without it, a file with
other contents stays as it is and the exit code is 1. `replace`, `delete`, `rename`, `add` and `repack` need it for any
archive that is there at `-o`, `fit` for any file there, and `diff` for a `--changelog` file that is there.

A vicerpf mod is a folder (or a zip of one) with `vicerpf-mod.json` at the top and its files laid out like the
game's package: `data.rpf/data/lang/american_final.rpf/global.zldbmt.json`, `data/ttdb/ui/ttdb_ui.ttpf/filter_story.png`.
`vicerpf mod install` rebuilds the archives those files go into and puts them in the mods folder. The mod loader
(`vicerpf_mods.dll`) serves them to the game in place of the originals.

## Install a mod

1. Find the mods folder of the layer your user runs. VIctory: `%VICTORY_HOME%\mods`, else
   `%LOCALAPPDATA%\victory\mods`. larp: `%LOCALAPPDATA%\larp\mods`. darner: `%DARNER_HOME%\mods`, else
   `%LOCALAPPDATA%\darner\mods`. VODKA: the `mods` folder beside `vodka.exe`. Pass it with `--mods` every time,
   so nothing depends on vicerpf's defaults. If you open `vicerpf gui` for your user, pass `--mods` or `--layer` there
   too. Without one, the window asks the user which launcher they play with and remembers it. The other commands do
   not read that pick.
2. Put the loader in that folder once. It downloads the release vicerpf names and checks its SHA-256:

   ```
   vicerpf mod loader --mods "<mods folder>" --yes --json
   ```

   Or ship the DLL yourself and pass `--from <vicerpf_mods.dll>`. A file that is not the loader is refused.
3. Check the mod before installing it, if you want to show its problems first. It writes nothing:

   ```
   vicerpf mod check "<game folder>" "<mod folder or zip>" --mods "<mods folder>" --json
   ```

   It exits non-zero on errors and prints `{"files": n, "errors": [...], "warnings": [...]}`. A mod that is refused
   (a file name Windows can't hold, a file outside its folder or behind a link) has the reason in `errors`, and
   `files` is 0. When there is no mod to check (nothing at the path, not a zip, two mods in it), it prints an error
   line on stderr instead. It does the same when another program has a file open, and exits 3.
   A mod for another game version is only a warning here and exits 0, so show the warnings too.
4. Install it:

   ```
   vicerpf mod install "<game folder>" "<mod folder or zip>" --mods "<mods folder>" --json
   ```

   One line of JSON per archive written (`{"archive": "data.rpf", "files": 1, "signed": false, "written": "..."}`;
   a texture store has `store` in place of `archive`). The `conflict`, `clash` and `or_loader_unread` lines of step 5
   can come after them. The last line is plain text, not JSON:
   `installed <name> (2 of 5 in load order)`. It exits non-zero and leaves the mods folder as it was
   when anything fails, with the reason on stderr.
5. List what is installed, in load order (later ones win where two change the same thing):

   ```
   vicerpf mod list --mods "<mods folder>" --json
   ```

   One object per mod: `{"name", "version", "build", "files", "order"}`. A mod that is off has `"off": true` and no
   `order`. After the mods come one line for each entry
   that more than one mod changes, `{"conflict": <entry>, "mods": [...], "wins": <name>, "outcome": <text>}`, and,
   with `--game`, one `{"clash": <entry>, "mod": <name>, "or_loader_mod": <name>, "wins": <name>}` for each entry a
   mod of `or_loader.dll` also changes. A mod of `or_loader.dll` that vicerpf can't read gets the line
   `{"or_loader_unread": <folder>, "error": <text>}`. Its clashes are not known, and the exit code is still 0.
   `{"leftovers": [...], "note": <text>}` names archives left from an earlier change that no installed mod uses. They
   are still in the folder because the game had them open, and the game still reads them. `note` says how to clear them.
   A line with no `name` is not a mod.
6. Remove a mod with `vicerpf mod uninstall "<game folder>" <name> --mods "<mods folder>"`, move one with
   `mod order`, turn one off or on again with `mod off` and `mod on` (the same arguments as `mod uninstall`), and after a
   game update rebuild everything with `mod redeploy`.
   Close the game first. If it has an archive of the removed mod open, `mod uninstall` still ends with 0, warns on
   stderr and leaves that archive. The next `mod` command that changes the folder deletes it, if it is still the same
   file. A file of your own put there since then stays. If a mod goes into that same archive, your file is kept beside it
   as `<archive>.kept`, and a warning on stderr gives its full path. For an archive that 0.9.9 or older left, only
   `mod redeploy`, or turning Live off, deletes it.

## Other packages

`mod install` and `mod check` also take ragetools' `openrage-mod/1` packages, LML's `install.xml` and forge9's
`mod.toml`, as folders or zips. Keystone `mod.json` and HorizonMods packs are refused with the reason, because they
carry nothing for the game's archives. A launcher can hand vicerpf any of these and let it decide. An
`openrage-mod/1` or LML package that gives no name gets its folder's name, or the zip's file name when the zip has no
top folder. If another mod has that name already, `-folder` or `-zip` is added, so read the name from what the install prints. A forge9
package with no name is refused.

## Making a package

`vicerpf mod init <folder>` writes the manifest from the files in a folder, and `vicerpf mod zip <folder>` makes the
zip to upload. With a manifest there already, `mod init` changes only its files and game version. A mod site can run `mod check` on an upload to say if it will install, without the user's game
having to be the same folder: give it any copy of the same game build.

## Limits

- vicerpf needs the game folder to rebuild from. It reads it and never writes to it.
- The mods folder holds the rebuilt archives, which can be large: a mod that changes one sound rebuilds
  `audio.rpf` (28.5 GB). Mods that change only files of the same size are written in place instead, and those
  keep the game's signature.
- Two mods that change the same entry are both applied in load order. `.patch.json` files merge; whole files
  replace. `mod list` names every entry more than one mod changes.
- The manifest's `build` is checked against the game. `--force` installs a mod made for another build.
- vicerpf runs on Windows, Linux and macOS. The mod loader is a Windows DLL for the layers that load DLLs from a
  mods folder.
