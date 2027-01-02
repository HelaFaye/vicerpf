# vicerpf: OpenIV-style tool for GTA VI RPF9 archives

[![Latest release](https://img.shields.io/github/v/release/0x000NULL/vicerpf?label=release)](https://github.com/0x000NULL/vicerpf/releases/latest) [![GitHub downloads](https://img.shields.io/github/downloads/0x000NULL/vicerpf/total?label=GitHub%20downloads)](https://github.com/0x000NULL/vicerpf/releases) [![License: MIT](https://img.shields.io/github/license/0x000NULL/vicerpf)](LICENSE)

![A first mod in the vicerpf desktop window: a texture replaced with a PNG, then Build and install](https://vicehook.com/vicerpf/screenshots/first-mod.gif)

| A model in 3D, with glTF export | A map file as XML, ready to edit |
|---|---|
| ![The vicerpf window with a model open in 3D](https://vicehook.com/vicerpf/screenshots/window-model.png) | ![The vicerpf window with a map file open as XML](https://vicehook.com/vicerpf/screenshots/window-xml.png) |

[中文说明](README.zh-CN.md)

vicerpf is an OpenIV-style tool for GTA VI's RPF9 archives (Xbox Series 1.0.2.1). It has a desktop window and a
command line program. You use them to extract, search, mount, convert and repack game files. It decrypts the archive
tables and the file data and decompresses them. It goes through nested archives, shows entries by name, and writes
changed copies of archives.

The keys and cipher tables come from your own `game_scarlett_master.exe` when the tool runs. It looks above the
archive, or you can give `--exe`. Nothing from the game is in this repository.

The project page, a mirror of the releases and the RPF9 format write-up are at
[vicehook.com/vicerpf](https://vicehook.com/vicerpf/).

## Where to download

The program only comes from two places: the [releases on GitHub](https://github.com/0x000NULL/vicerpf/releases) and the
mirror at [vicehook.com/vicerpf/releases](https://vicehook.com/vicerpf/releases/). Both list
each file's SHA-256 in `SHA256SUMS`. A copy from anywhere else isn't from me.

For code of your own there are also the Rust crate `vicerpf-core` on crates.io and the Python module `vicerpf` on
PyPI.

Some GitHub repos that show up next to the real GTA VI tools look like malware. Two are named OpenIV and one says it's
a PC port. They link to installers. Don't run them.

## Install a mod someone else made

This is for playing with a mod you downloaded. You need Windows and GTA VI for Xbox Series (1.0.2.1), and the game
already runs in your launcher. That's VIctory, larp, darner or VODKA.

1. Download `vicerpf-v<version>-windows-x64.zip` from the
   [releases](https://github.com/0x000NULL/vicerpf/releases). Right-click it, click Extract All. Open the
   folder you get, and the one inside it.
2. Close the game. Double-click `vicerpf.exe`. When it asks, pick the game folder. That's the one with
   `game_scarlett_master.exe` in it. vicerpf's own window opens. The first time, it also makes a list of file names, which
   took about 5 minutes on a fast PC. You don't have to wait for it. Just leave the window open.
3. Click Changes. When it asks "Which launcher do you play with?", click yours. For VODKA it asks for the folder with
   `vodka.exe` in it.
4. If it warns that the mod loader is missing, click "Download the mod loader". The game needs it to open mods.
5. Click "Install a mod..." and pick the mod's `.zip`. Leave it zipped. You can also drop the zip anywhere in the
   window.
6. Wait until it says the mod is installed. If it says it was not installed, the same line says why and what to do.
   Nothing has changed in your game then.
7. Start the game in your launcher like normal.

If the mod was made for another game version, the window asks first. Click Cancel and look for a newer version of the
mod. If there isn't one, you can click "Install it anyway", but the game may not start with it.

**A mod made for GTA V:** click "Add a GTA V mod", drop the mod and press "Add to GTA VI". It takes cars, vans, bikes,
peds and handling. Most downloaded maps are refused in this version. Not everything comes over.
[The guide](https://vicehook.com/vicerpf/wiki/gta5-window.html) says what's different.

**To remove a mod:** close the game, click Changes, and click Uninstall next to the mod under Installed mods. Your
game folder isn't changed by any of this. The mods are only in your launcher's mods folder.

**After a game update:** get the newest vicerpf first. Open it, click Changes, then click "Redeploy all". That makes your
mods again from the updated game. If the game still stops when it starts, uninstall the mods one at a time until it
runs. The last one you removed needs a new version from its author.

If the update is in a new folder and you kept the old one, vicerpf still opens the old one. Close vicerpf, delete
`%LOCALAPPDATA%\vicerpf\gui-folder.txt`, and start it again. Then it asks for the folder.

If a mod's page says it needs ViceHook, or the download is an `.asi` or `.lua` file, it isn't for vicerpf. Follow the
steps on the mod's page.

### The same from a command line

Open the vicerpf folder, click the address bar, type `cmd` and press Enter. Put your own folders in these. The last
one is your launcher's mods folder:

| Launcher | Mods folder |
|---|---|
| VIctory | `%LOCALAPPDATA%\victory\mods`, or `%VICTORY_HOME%\mods` if you set `VICTORY_HOME` |
| larp | `%LOCALAPPDATA%\larp\mods` |
| darner | `%LOCALAPPDATA%\darner\mods`, also when you moved darner's own folder |
| VODKA | the `mods` folder next to `vodka.exe` |

If `DARNER_HOME` is set in Windows, vicerpf 0.18.0 and older use `%DARNER_HOME%\mods`, and darner doesn't load mods from
there. Add `--mods "%LOCALAPPDATA%\darner\mods"` to those. 0.19.0 and newer use the right folder and tell you which mods are
still in the old one. If `darner.exe` is in the `DARNER_HOME` folder or one folder down, darner's code does load mods from there,
and every version uses it.

The commands here are for the `cmd` window. PowerShell doesn't fill in `%LOCALAPPDATA%`, so vicerpf 0.18.0 and older make a
folder with that name, and 0.19.0 and newer stop. In PowerShell, write `$env:LOCALAPPDATA` and `$env:USERPROFILE` instead, like
`--mods "$env:LOCALAPPDATA\darner\mods"`.

Get the mod loader once, then install the mod. `--yes` downloads the loader without asking first:

```
vicerpf mod loader --yes --mods "%LOCALAPPDATA%\larp\mods"
vicerpf mod install "D:\Games\GTA6" "%USERPROFILE%\Downloads\some-mod.zip" --mods "%LOCALAPPDATA%\larp\mods"
```

These list your mods, remove one by its name in the list, and make them all again after a game update:

```
vicerpf mod list --mods "%LOCALAPPDATA%\larp\mods"
vicerpf mod uninstall "D:\Games\GTA6" "Some mod" --mods "%LOCALAPPDATA%\larp\mods"
vicerpf mod redeploy "D:\Games\GTA6" --mods "%LOCALAPPDATA%\larp\mods"
```

## Your first mod

This is for GTA VI for Xbox Series (1.0.2.1) on Windows, under any Xbox compatibility layer. That's VIctory, darner,
larp and their forks.

1. Download `vicerpf-v<version>-windows-x64.zip` from the
   [releases](https://github.com/0x000NULL/vicerpf/releases) and unpack it anywhere.
2. Double-click `vicerpf.exe`. When it asks, pick the game folder. That's the one with `game_scarlett_master.exe` in
   it. It remembers it. The first start also builds the name list behind the window, so entries show by name. That only
   happens once, and it took about 5 minutes on a fast PC. Until the first names are in, entries show as codes. A line at
   the top says when, and **Show them** puts the names in. The steps below don't have to wait for it, except the search in
   step 4.
3. In the window, click Changes and pick the launcher you play with: VIctory, larp, darner or VODKA. For VODKA it asks for
   the folder with `vodka.exe` in it. It remembers your pick. If it then warns that the mod loader is missing, click "Download the mod loader". It downloads the loader and checks it.
   Without `vicerpf_mods.dll` in the mods folder, the game doesn't use your mods.
4. Type `pausemenu_textures` in the search box and open the texture dictionary. Click a texture's PNG button to save
   it.
5. Paint the PNG and keep it the same size. Drop it on the texture's picture. Changes now shows 1.
6. Name the mod in the Changes panel and click "Build and install". It goes into the mods folder of the
   launcher you picked. To use another one, click Change under Installed mods.
7. Start the game under your layer like normal and open the pause menu. The icons on its first page come from this
   dictionary. So the one you painted shows up there.

To undo it, click Uninstall next to the mod in the Changes panel. Texts (a table's labels), sounds (from a WAV, Ogg,
FLAC or MP3 file) and other entries are replaced the same way, and a `new_<name>.wav` adds a sound to a pack. A `.patch.json` file changes part of an entry, so
two mods can each add to one list. ragetools', LML and forge9 packages install the same way. [Desktop app](docs/REFERENCE.md#desktop-app) and [Mods](docs/REFERENCE.md#mods) say what
each one takes.

## Use

```
vicerpf names build D:\Games\GTA6     # once: collect names from your copy (about 9 min on a fast PC)
vicerpf names stats D:\Games\GTA6     # how many entries of each archive have a name
vicerpf names stats D:\Games\GTA6 --unnamed   # archives and entry types by unnamed entries

vicerpf info  common.rpf
vicerpf ls    levels.rpf -r -l              # -r: inside nested archives, -l: sizes and storage
vicerpf cat   common.rpf/data/version.txt
vicerpf cat   --raw appdata0.rpf/092df78629f7833a   # stored bytes, undecoded; unnamed entries by hash
vicerpf extract data.rpf -o out -r          # -r: nested archives' contents instead of the .rpf files
vicerpf extract common.rpf -p "*.meta"
vicerpf find  D:\Games\GTA6 "*picador*"
vicerpf verify D:\Games\GTA6        # signatures, layout, names; --data decodes everything, --deep reads it
```

A path names an archive on disk and then the entries inside it, through nested archives:
`levels.rpf/levels/americas/vehicles/vehicles_cars_sedan.rpf/stanierg2_roofext_taxi_cv_01.zft`.
The archive is the shortest leading part of the path that is a file. So any form the system takes works: a drive, a
folder relative to here, `/home/...`, `\\server\share\...`, `\\?\H:\...`. Extracted entries go to their own paths
under the output folder.

Everything else is in [docs/REFERENCE.md](docs/REFERENCE.md): [Names](docs/REFERENCE.md#names), [Browse](docs/REFERENCE.md#browse), [In the browser](docs/REFERENCE.md#in-the-browser), [Desktop app](docs/REFERENCE.md#desktop-app), [Convert](docs/REFERENCE.md#convert), [Plugins](docs/REFERENCE.md#plugins), [Mount](docs/REFERENCE.md#mount), [Search and compare](docs/REFERENCE.md#search-and-compare), [Scripting and AI agents](docs/REFERENCE.md#scripting-and-ai-agents), [Writing](docs/REFERENCE.md#writing), [Mods](docs/REFERENCE.md#mods), [Verify](docs/REFERENCE.md#verify), [Performance](docs/REFERENCE.md#performance), [Testing](docs/REFERENCE.md#testing), [Limits](docs/REFERENCE.md#limits).
Launchers and mod sites that want to install vicerpf mods for their users: [docs/LAUNCHERS.md](docs/LAUNCHERS.md). Programs that call vicerpf (exit codes, errors, JSON): [docs/TOOLS.md](docs/TOOLS.md).

- Where it's going: [ROADMAP.md](ROADMAP.md)

The main limits:

- It's tested on Xbox Series 1.0.2.1. The PS5 build 01.002.001 reads too (archives and textures), but mods for PS5 aren't tried.
- The game only takes rebuilt archives through the mod loader, which turns its signature check off. A mod whose
  changes keep each entry's size is written in place, and the check stays on.
- A model goes back in from glTF only with the same triangles. A clip goes back in with the same bones and frames.

The whole list is in [Limits](docs/REFERENCE.md#limits).

## Library and Python

`core/` is the `vicerpf-core` crate. It has everything above except the command line: open, decode, name, verify,
rebuild. So other tools can build on it. They don't have to carve streams out of archives themselves.

```rust
use vicerpf_core::{exe::Exe, rpf::Archive};
let exe = Exe::load("game_scarlett_master.exe".as_ref())?;
let a = Archive::open(&exe, "common.rpf".as_ref())?;
let bytes = a.read(&exe, &a.entries[0])?;
```

`py/` is a Python module on top of it. `pip install vicerpf` gets it. To build it yourself, run
`maturin build --release -m py/Cargo.toml`:

```python
import vicerpf
a = vicerpf.Archive(r"D:\Games\GTA6\common.rpf")
for e in a.entries():                      # name, hash, type, size, stored, encrypted, archive
    print(e["name"], e["size"])
text = a.read("data/version.txt")          # bytes
credits = vicerpf.Archive(r"...\data.rpf").open("data/credits/credits.rpf")
```

## Build

```
cargo build --release
```

[docs/FORMAT.md](docs/FORMAT.md) has the format. It has every entry type, the game address of its handler, and the
formats `convert` reads. There's also a write-up on my blog:
[Reverse-engineering GTA VI's RPF9 archive format](https://ethanaldrich.org/blog/rpf9-format). `tools/rpfdump` is the
one-run VIctory mod that dumped the decrypted tables I used to confirm it.

## Help

Ask in the [Discord server](https://discord.gg/JMUHz5CDF3). If you're pretty sure it's a bug, open an
[issue](https://github.com/0x000NULL/vicerpf/issues). For the mod loader, attach `mods\vicerpf_mods.log`.

Want to change something? [CONTRIBUTING.md](CONTRIBUTING.md) has the steps. You don't need the game. I use an AI coding
agent for a lot of this project. Pull requests made with one are fine, just say so in the PR.

## How it's built

Most of this code is written by an AI coding agent. I set the goals and the rules, write some
of the code myself and review the rest. I test releases in the game before they ship.

## Also for GTA VI

- [ViceHook](https://github.com/0x000NULL/vicehook) is a script hook, .asi plugin loader and mod menu (ViceMenu) for
  GTA VI story mode on Xbox Series. It works under any Xbox compatibility layer.
  [Project page](https://vicehook.com/)
- The [GTA VI save editor](https://vicehook.com/save-editor/) edits GTA VI story saves in your
  browser. There's nothing to install ([source](https://github.com/0x000NULL/gta6-save-editor), MIT).
- Format write-ups: [RPF9 archives](https://vicehook.com/vicerpf/FORMAT.txt.html),
  [NATIVES.txt](https://vicehook.com/NATIVES.txt.html) (GTA VI's natives and script VM) and
  [save files](https://vicehook.com/save-editor/FORMAT.txt.html)
