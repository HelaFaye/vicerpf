# Change an archive by hand

These commands write a new copy of one archive with your change in it. They never write to the original.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

**For a mod, use a mod folder.** [How a mod is laid out](how-a-mod-is-laid-out.md) shows how. It works together with other mods, can be uninstalled and can be made again after a game update. The commands here are for tools and for trying things out.

## The commands

| Command | What it does |
|---|---|
| `vicerpf replace` | Puts your file in place of one in the archive. |
| `vicerpf add` | Adds a file. You give the archive, the full name inside it and your file. |
| `vicerpf delete` | Takes a file out. |
| `vicerpf rename` | Gives a file another name. |
| `vicerpf repack` | Puts a whole folder of files in at once. With `--only`, the new archive has just those files. |

All five need `-o` with the name of the new archive:

```bat
vicerpf replace "D:\Games\GTA6\common.rpf\data\version.txt" version.txt -o new.rpf
vicerpf add "D:\Games\GTA6\common.rpf" data/hello.txt hello.txt -o new.rpf
vicerpf delete "D:\Games\GTA6\common.rpf\data\version.txt" -o new.rpf
vicerpf rename "D:\Games\GTA6\common.rpf\data\version.txt" data/version2.txt -o new.rpf
vicerpf repack "D:\Games\GTA6\common.rpf" myfiles -o new.rpf
```

- Since 0.16.0, a command stops when `new.rpf` is there already. Use another name, or add `--overwrite`. The old file stays until the new one is whole.
- `-o` can't be the archive you read, with `--overwrite` too.
- For `rename`, a new name without a folder stays in the same folder.
- For `repack`, `myfiles` has the same folders as the archive, like `myfiles\data\version.txt`.
- For a file in a nested archive, the new copy is of the outermost archive.
- For an archive that isn't in a game folder, add `--exe` with the path of `game_scarlett_master.exe`.

vicerpf reads the changed files back before it's done.

## Check the new archive

```bat
vicerpf verify new.rpf --data --exe "D:\Games\GTA6\game_scarlett_master.exe"
vicerpf diff "D:\Games\GTA6\common.rpf" new.rpf --exe "D:\Games\GTA6\game_scarlett_master.exe"
```

`verify` gives a note that the signature doesn't match. That's normal for a changed archive. The game only loads it with [the mod loader](mod-loader.md).

## Limits

- The game can miss a file you added or renamed with 0.9.9 or earlier. Make the archive again with a newer version.
- In 0.9.9, `repack` can pick the wrong file when yours is named by its hash and two kinds of file share it. Use names where you have them.
- A new name isn't in your name list yet, so `ls` and `diff` show it as 16 hex digits.
- These commands put in the bytes you give them. To turn a PNG or XML back into the game's kind of file, use a mod folder. For one texture, [Textures](textures.md) also has a command.
