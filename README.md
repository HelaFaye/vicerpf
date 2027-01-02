# vicerpf: OpenIV-style tool for GTA VI RPF9 archives

[![Latest release](https://img.shields.io/github/v/release/0x000NULL/vicerpf?label=release)](https://github.com/0x000NULL/vicerpf/releases/latest) [![GitHub downloads](https://img.shields.io/github/downloads/0x000NULL/vicerpf/total?label=GitHub%20downloads)](https://github.com/0x000NULL/vicerpf/releases) [![License: MIT](https://img.shields.io/github/license/0x000NULL/vicerpf)](LICENSE)

![A first mod in the vicerpf desktop window: a texture replaced with a PNG, then Build and install](https://projects.ethanaldrich.net/vicerpf/screenshots/first-mod.gif)

| A model in 3D, with glTF export | A map file as XML, ready to edit |
|---|---|
| ![The vicerpf window with a model open in 3D](https://projects.ethanaldrich.net/vicerpf/screenshots/window-model.png) | ![The vicerpf window with a map file open as XML](https://projects.ethanaldrich.net/vicerpf/screenshots/window-xml.png) |

[中文说明](README.zh-CN.md)

vicerpf is an OpenIV-style tool for GTA VI's RPF9 archives (Xbox Series 1.0.2.1). It has a desktop window and a
command line program. You use them to extract, search, mount, convert and repack game files. It decrypts the archive
tables and the file data and decompresses them. It goes through nested archives, shows entries by name, and writes
changed copies of archives.

The keys and cipher tables come from your own `game_scarlett_master.exe` when the tool runs. It looks above the
archive, or you can give `--exe`. Nothing from the game is in this repository.

The project page, a mirror of the releases and the RPF9 format write-up are at
[projects.ethanaldrich.net/vicerpf](https://projects.ethanaldrich.net/vicerpf/).

## Where to download

vicerpf only comes from two places: the [releases on GitHub](https://github.com/0x000NULL/vicerpf/releases) and the
mirror at [projects.ethanaldrich.net/vicerpf/releases](https://projects.ethanaldrich.net/vicerpf/releases/). Both list
each file's SHA-256 in `SHA256SUMS`. A copy from anywhere else isn't from me.

Some GitHub repos that show up next to the real GTA VI tools look like malware. Two are named OpenIV and one says it's
a PC port. They link to installers. Don't run them.

## First mod in 5 minutes

This is for GTA VI for Xbox Series (1.0.2.1) on Windows, under any Xbox compatibility layer. That's VIctory, darner,
larp and their forks.

1. Download `vicerpf-v<version>-windows-x64.zip` from the
   [releases](https://github.com/0x000NULL/vicerpf/releases) and unpack it anywhere.
2. Double-click `vicerpf.exe`. When it asks, pick the game folder. That's the one with `game_scarlett_master.exe` in
   it. It remembers it. The first start also builds the name list, so entries show by name. That only happens once.
   It takes several minutes.
3. In the window, click Changes. If it warns that the mod loader is missing, click "Download the mod loader". It downloads the loader and checks it.
   Without `vicerpf_mods.dll` in the mods folder, the game stops on a rebuilt archive.
4. Type `pausemenu_textures` in the search box and open the texture dictionary. Click a texture's PNG button to save
   it.
5. Paint the PNG and keep it the same size. Drop it on the texture's picture. Changes now shows 1.
6. Name the mod in the Changes panel and click "Build and install". It goes into VIctory's mods folder
   (`%LOCALAPPDATA%\victory\mods`). For another layer, start vicerpf with `--layer larp`, `darner` or `vodka`, or
   give `--mods`.
7. Start the game under your layer like normal and open the pause menu. The icons on its first page come from this
   dictionary. So the one you painted shows up there.

To undo it, click Uninstall next to the mod in the Changes panel. Texts (a table's labels), sounds (from a WAV, Ogg,
FLAC or MP3 file) and other entries are replaced the same way, and a `new_<name>.wav` adds a sound to a pack. A `.patch.json` file changes part of an entry, so
two mods can each add to one list. ragetools', LML and forge9 packages install the same way. [Desktop app](docs/REFERENCE.md#desktop-app) and [Mods](docs/REFERENCE.md#mods) say what
each one takes.

## Use

```
vicerpf names build H:\GTA6\GTA6.Xbox.v1.0.2.1     # once: collect names from your copy (about 16 min)
vicerpf names stats H:\GTA6\GTA6.Xbox.v1.0.2.1     # how many entries of each archive have a name
vicerpf names stats H:\GTA6\GTA6.Xbox.v1.0.2.1 --unnamed   # archives and entry types by unnamed entries

vicerpf profile inspect access.json           # validate and summarize a DirectStorage access profile
vicerpf info  common.rpf
vicerpf ls    levels.rpf -r -l              # -r: inside nested archives, -l: sizes and storage
vicerpf cat   common.rpf/data/version.txt
vicerpf cat   --raw appdata0.rpf/092df78629f7833a   # stored bytes, undecoded; unnamed entries by hash
vicerpf extract data.rpf -o out -r          # -r: nested archives' contents instead of the .rpf files
vicerpf extract common.rpf -p "*.meta"
vicerpf find  H:\GTA6\GTA6.Xbox.v1.0.2.1 "*picador*"
vicerpf verify H:\GTA6\GTA6.Xbox.v1.0.2.1        # signatures, layout, names; --data decodes everything, --deep reads it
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

`py/` is a Python module on top of it. Build it with `maturin build --release -m py/Cargo.toml`, or take the wheel
from a release:

```python
import vicerpf
a = vicerpf.Archive(r"H:\GTA6\GTA6.Xbox.v1.0.2.1\common.rpf")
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

I use an AI coding agent for a lot of this project. Pull requests made with one are fine. Say
so in the PR, and test it in the game first.

## How it's built

Most of this code is written by an AI coding agent. I set the goals and the rules, write some
of the code myself and review the rest. I test releases in the game before they ship.

## Also for GTA VI

- [ViceHook](https://github.com/0x000NULL/vicehook) is a script hook, .asi plugin loader and mod menu (ViceMenu) for
  GTA VI story mode on Xbox Series. It works under any Xbox compatibility layer.
  [Project page](https://projects.ethanaldrich.net/vicehook/)
- The [GTA VI save editor](https://projects.ethanaldrich.net/gta6-save-editor/) edits GTA VI story saves in your
  browser. There's nothing to install ([source](https://github.com/0x000NULL/gta6-save-editor), MIT).
- Format write-ups: [RPF9 archives](https://projects.ethanaldrich.net/vicerpf/FORMAT.txt.html),
  [NATIVES.txt](https://projects.ethanaldrich.net/vicehook/NATIVES.txt.html) (GTA VI's natives and script VM) and
  [save files](https://projects.ethanaldrich.net/gta6-save-editor/FORMAT.txt.html)
