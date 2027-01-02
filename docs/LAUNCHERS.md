# vicerpf mods in a launcher

How a launcher or mod site installs a vicerpf mod for its users. It runs `vicerpf.exe` and reads its JSON, so
there is no library to link and nothing to port. Exit codes, errors and JSON for every command are in [TOOLS.md](TOOLS.md).
Read stdout line by line, and skip a line that has no field you know: a later version can add new ones.
If you call `extract` or `convert` into a folder that has files from before, pass `--overwrite`. Without it, a file with
other contents stays as it is and the exit code is 1. `replace`, `delete`, `rename`, `add` and `repack` need it for any
archive that is there at `-o`, `fit` for any file there, and `diff` for a `--changelog` file that is there.

A vicerpf mod is a folder (or a zip of one) with `vicerpf-mod.json` at the top and its files laid out like the
game's package: `data.rpf/data/lang/american_final.rpf/global.zldbmt.json`, `data/ttdb/ui/ttdb_ui.ttpf/filter_story.png`.
`vicerpf mod install` rebuilds the archives those files go into and puts them in the mods folder. The mod loader
(`vicerpf_mods.dll`) serves them to the game in place of the originals.

## Install a mod

1. Find the mods folder of the layer your user runs. VIctory: `%VICTORY_HOME%\mods`, else
   `%LOCALAPPDATA%\victory\mods`. larp: `%LOCALAPPDATA%\larp\mods`. darner:
   `%LOCALAPPDATA%\darner\mods`, also when `DARNER_HOME` is set, since darner doesn't load mods from there
   (0.18.0 and older use `DARNER_HOME\mods` with `--layer darner`, 0.19.0 and later don't).
   Only when `darner.exe` is in the `DARNER_HOME` folder or one folder down is it `DARNER_HOME\mods`.
   VODKA: the `mods` folder beside `vodka.exe`. Pass it with `--mods` every time,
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

   It exits non-zero on errors and prints `{"name": <text>, "version": <text>, "author": <text>, "files": n,
   "errors": [...], "warnings": [...], "writes": [...], "writes_unknown": <text>}`. `name`, `version` and `author` come from the mod's manifest and need
   0.18.0 or newer. Each is null when the manifest doesn't say it or can't be read, and for
   a package of another tool that can't be converted. A mod that is refused
   (a file name Windows can't hold, a file outside its folder or behind a link) has the reason in `errors`, and
   `files` is 0. The texts in `errors` have no codes. When there is no mod to check (nothing at the path, not a zip, two
   mods in it), it prints an error line instead ([Errors](#errors)). It does the same when another program has a file
   open, and exits 3.
   A mod for another game version is only a warning here and exits 0, so show the warnings too.

   `writes` (0.18.0 and newer) is every file that `mod install` of this mod would change in the mods folder as it is
   now, so you can show it or back those files up first:

   ```
   "writes": [
     {"path": "rpf/data.rpf", "change": "new"},
     {"path": "rpf/data.rpf.kept", "change": "moved", "from": "rpf/data.rpf"},
     {"path": "rpf/packs.rpf", "change": "replaced"},
     {"path": "vicerpf/packages/mymod/vicerpf-mod.json", "change": "new"}
   ]
   ```

   - `path` is below the mods folder, with `/`. The list is in the order of the paths, and each path is in it once.
   - `change` is `new`, `replaced`, `removed` or `moved`. `moved` is an archive of the player's own that is in the way: it
     gets the name in `path`, and `from` is the name it had.
   - It has the archives in `rpf` (the other installed mods' files are in those too), the pack of new people or of a place, the
     streamed files in `loose`, and the mod's own copy in `vicerpf/packages`. An upgrade also removes what only the old version had.
     Streamed files that vicerpf put there for a mod that is gone are removed too. 0.18.0 removes them but doesn't list them,
     0.19.0 and newer do.
   - It leaves out vicerpf's own lists (`vicerpf/mods.json`, `vicerpf/loose.json`, `vicerpf/lock` and `rpf/vicerpf-signed.txt`)
     and half files from a command that was stopped.
   - `writes` is null when it can't be known, and `writes_unknown` says why in plain text, without a code. Else `writes_unknown` is
     null. The reasons:
     - there is no `--mods`
     - the mod has errors
     - an earlier mod command was stopped half way, or an upgrade left an old copy (`<name>~old`) in `vicerpf/packages`:
       `vicerpf mod list` puts both right (0.18.0 doesn't look for the old copy, 0.19.0 and newer do)
     - `vicerpf/loose.json` can't be read, so it isn't known which streamed files are vicerpf's
     - a file or folder that only the list needs can't be read, or another program has it open. The rest of the check is still
       true then, so this one exits 0 and not 3
     - the install would stop at something the check has no error for, such as an archive in `rpf` that is a link to the game's own
   - It is true for the mods folder at that moment. Another mod that goes in or out can change it, so check again after that.
   - The install can still be refused later, for example when the disk is full, there are more cars than the game has
     room for or the mod is for another game version. Then it changes none of these files.
4. Install it:

   ```
   vicerpf mod install "<game folder>" "<mod folder or zip>" --mods "<mods folder>" --json
   ```

   One line of JSON per archive written (`{"archive": "data.rpf", "files": 1, "signed": false, "written": "..."}`;
   a texture store has `store` in place of `archive`). The `conflict`, `clash` and `or_loader_unread` lines of step 5
   can come after them. The last line says it is done:
   `{"done": "installed", "name": "...", "version": "1.2", "order": 2, "of": 5, "text": "installed ... (2 of 5 in load order)"}`.
   Up to 0.17.1 that last line is the plain text alone, not JSON.
   An archive that takes longer than half a second says how far it is:
   `{"progress": "audio.rpf", "percent": 40, "part": 1, "parts": 3}`. `part` and `parts` count the archives of this
   command. It never says 100: the archive's own line comes when it is checked and in place. A texture store has
   no progress lines.
   The command exits non-zero and leaves the mods folder as it was when anything fails, with the reason in an
   error line ([Errors](#errors)).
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
   One more line, from 0.18.0 on, is about the mod loader:
   `{"loader": true, "loader_version": "0.2.8", "loader_offered": "0.2.10"}`. `loader` says if there is a
   `vicerpf_mods.dll` in the folder. `loader_version` is null when that file is no release this vicerpf knows, such as a
   newer one or one you built. `loader_offered` is the one that `mod loader` puts there.
   A line with no `name` is not a mod.
6. Remove a mod with `vicerpf mod uninstall "<game folder>" <name> --mods "<mods folder>"`, move one with
   `mod order`, turn one off or on again with `mod off` and `mod on` (the same arguments as `mod uninstall`), and after a
   game update rebuild everything with `mod redeploy`.
   Close the game first. If it has an archive of the removed mod open, `mod uninstall` still ends with 0, warns on
   stderr and leaves that archive. The next `mod` command that changes the folder deletes it, if it is still the same
   file. A file of your own put there since then stays. If a mod goes into that same archive, your file is kept beside it
   as `<archive>.kept`, and a warning on stderr gives its full path. For an archive that 0.9.9 or older left, only
   `mod redeploy`, or turning Live off, deletes it.

   Each of these ends with a line like the one of `mod install`, from 0.18.0 on:

   | command | last line |
   |---|---|
   | `mod uninstall` | `{"done": "uninstalled", "name": ...}` |
   | `mod off` | `{"done": "off", "name": ...}` |
   | `mod on` | `{"done": "on", "name": ..., "version": ..., "order": n, "of": n}` |
   | `mod order` | `{"done": "moved", "name": ..., "order": n, "of": n}` |
   | `mod redeploy` | `{"done": "rebuilt", "mods": n}` |
   | `mod loader` | `{"done": "loader", "written": <path>, "loader": <version>}`, null when it is no release's |
   | `mod init` | `{"done": "manifest", "written": <path>, "files": n}` |
   | `mod zip` | `{"done": "zipped", "name": ..., "version": ..., "written": <path>, "files": n}` |

   All of them have the line's words in `text` too. When `mod live` ends, a file of the user's own that it had put aside
   gets `{"own_file": <path>}` once it is back in place.

## Errors

With `--json`, a `mod` command that fails prints one last line on stdout, from 0.18.0 on (not for a mistake in the
command line itself, which exits with 2):
`{"error": "...", "code": "needs_mod"}`. `error` is the text of the last line on stderr, without `error: ` in front. Show it
to the user as it is. The words can change with a version, `code` does not:

| code | meaning |
|---|---|
| `in_use` | another program has a file open, most likely the running game (exit code 3) |
| `disk_full` | the disk is full |
| `wrong_build` | the mod is for another version of the game: `--force` installs it all the same |
| `needs_mod` | a mod that this one, or another installed one, needs is not there or is off |
| `conflict` | an installed mod does not go together with this one |
| `order` | a mod has to load after another one |
| `not_installed` | no mod of that name is installed |
| `not_found` | there is nothing at the path |
| `no_mod` | what is there is not a mod for vicerpf |
| `bad_mod` | there is a mistake in the mod itself |
| `download` | the mod loader could not be downloaded, or its SHA-256 was wrong |
| `not_the_loader` | the file for `mod loader --from` is not the mod loader |
| `not_built` | the archives could not be built with the mod |
| `failed` | anything else |

A version can add codes. Take one you don't know as `failed`.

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
