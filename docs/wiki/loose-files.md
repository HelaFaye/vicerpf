# Loose files

A loose mod is a folder with only your changed files. The mod loader gives them to the game one by one, so vicerpf doesn't have to rebuild whole archives.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

This saves a lot of space. A rebuilt `audio.rpf` is about 28.5 GB. The loose files of the same mod are only as big as the files themselves.

## Make one

```bat
vicerpf mod pack "D:\Games\GTA6" mymod -o "%LOCALAPPDATA%\larp\mods\loose\mymod" --loose
```

It checks the files like a normal build does and puts them where [the mod loader](mod-loader.md) looks. You need mod loader 0.2.1 or newer.

To remove the mod, close the game and delete its folder in `loose`. `vicerpf mod list` doesn't show loose mods, because vicerpf didn't install them.

## What is in the folder

You can also put files there yourself.

| Folder | What goes in it |
|---|---|
| `common\` | Files of `common.rpf`. |
| `platform\` | Files of `data.rpf`. |
| `audio\` | Files of `audio.rpf`. |
| `story000\` and other pack names | Files of that pack. |
| `stream\` | Models, textures, collision and map files, by file name only. |
| `g\` | A whole file of the game folder, at its own path. |
| `patch\` | A few new bytes for a file of the game folder. [How to make one](#change-a-few-bytes-in-a-very-large-file). |

A model or texture in `stream\` needs the header the game expects. `vicerpf mod pack --loose` writes it. To take one out of the game with the header on, use `cat`:

```bat
vicerpf cat --loose "D:\Games\GTA6\textures.rpf\textures\ui\ui_pausemenu.rpf\pausemenu_textures.ztd" > pausemenu_textures.ztd
```

## Add something new

A file in `stream\` with a name the game doesn't have is added under that name. A new car needs mod loader 0.2.6 or newer. With an older one the game leaves the car out.

## Change a few bytes in a very large file

`levels.rpf` is about 76 GB, so you don't want a second copy of it. Mod loader 0.2.8 and newer can put new bytes over a small part of a file like that while the game reads it. Nothing on disk changes. vicerpf 0.17.0 and newer get that loader.

This is for people who already know which bytes to change. For any other mod, use `mod pack`.

1. Get [makepatch.py](https://github.com/0x000NULL/vicerpf-modloader/blob/v0.2.8/tools/makepatch.py) from the mod loader's repo. It needs Python 3.
2. Make the patch. This one puts the bytes of `new.bin` at byte 1000 of `levels.rpf`:

   ```bat
   python makepatch.py range "D:\Games\GTA6\levels.rpf" 1000 new.bin "%LOCALAPPDATA%\larp\mods\loose\mymod\patch\levels.rpf\mychange.bin"
   ```

3. Check that it fits your game file:

   ```bat
   python makepatch.py check "D:\Games\GTA6\levels.rpf" "%LOCALAPPDATA%\larp\mods\loose\mymod\patch\levels.rpf\mychange.bin"
   ```

4. Start the game and look in `vicerpf_mods.log`. It says `ready` for a patch the loader took, and `used` when the game read it.

- The new bytes replace the old ones one for one. If they're part of a compressed file, the new block has to be exactly as long as the old one. [Patched ranges](https://github.com/0x000NULL/vicerpf-modloader#patched-ranges) says how to do that.
- `check` and the loader can't check a patch that starts in the middle of a compressed block. The log then says `no compressed block checked`, and the patch is used anyway. If its bytes are wrong, the game can stop when it reads them. Take the patch out of the folder and it starts again.
- One patch can be 64 MB at most.
- A patch made for other bytes, for example from before a game update, is left out. The log says why.
- If two patches overlap, the mod whose folder name comes first wins.
- A rebuilt file in `rpf\` or a whole one in `g\` replaces the game's file, so patches for that file do nothing.
- Patches are read once, when the game starts.

We changed the height of one water this way in the game, under larp. `makepatch.py` was changed after that, and the patches it makes now are only checked outside the game.

## While the game runs

The loader watches the `loose` folder. If you change a file, it reads it again about a second later. The game sees the change the next time it opens that file. For this, the `loose` folder has to be there when the game starts, even if it's empty.

Files in `stream\` and `patch\` are only read when the game starts.

## Two mods with the same file

The mod whose folder name comes first wins. The loader's log names the other one. Loose mods aren't in the [load order](load-order.md).

If an installed mod and a loose mod both have the same archive, in `rpf\` and in `g\`, the installed one wins.

## Limits

- Some archives crash the game when their files are loose. `weapon_metadata.rpf` and the language archives such as `american_final.rpf` are two of them. `--loose` warns you. [Install the mod](how-a-mod-is-laid-out.md#build-and-install-it) the normal way then.
- Since 0.10.0, collision (`.zbn`) that covers another area than before is refused. If the `.zbn` is already in `stream\`, you only get a warning. 0.9.9 packs it without a warning, but the change doesn't work.
- Since 0.10.0, `vicerpf mod check` looks at the files in `stream\` too. It names one that has a wrong header or is cut short. It doesn't read what's inside, `mod pack --loose` does that. 0.9.9 doesn't look there.
- A file whose full path is over 255 bytes is left out, and the log says so.
- Under VODKA, loose files don't work from a real drive G:, except the ones in `g\`. Keep the mods folder on another drive.
