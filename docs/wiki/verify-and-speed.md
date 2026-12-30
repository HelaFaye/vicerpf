# Check the game's files

Use this when a game won't start, after a copy to another drive, or on an archive you made.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

| Command | What it does |
|---|---|
| `vicerpf verify` | Checks an archive, a texture store or a whole game folder. |

```bat
vicerpf verify "D:\Games\GTA6"
```

```text
4373 archives, 1255039 entries: 0 problems
```

For an archive that isn't in a game folder, say where the game's program is:

```bat
vicerpf verify my.rpf --exe "D:\Games\GTA6\game_scarlett_master.exe"
```

There are three levels:

| You type | What it checks | Time for the whole game |
|---|---|---|
| Nothing extra | Signatures, layout and names | 2 seconds |
| `--data` | Also unpacks every file | 2 minutes 28 seconds |
| `--deep` | Also reads each file of a kind vicerpf knows, like texts, data files, dictionaries, models and sounds | 8 minutes 58 seconds |

A changed archive gets a note about its signature. That's not a problem. If there is a problem, vicerpf lists it and the exit code is 1.

If a game archive has a problem, copy that file again from your own source.

## How long things take

Measured on Windows 11 with an NVMe drive. Your PC will differ, and the first run after a restart is slower.

| Command | Time |
|---|---|
| `find` | 1.7 seconds, or 0.7 with an index |
| `index` | 2.4 seconds |
| `extract` of all of `common.rpf` | 0.6 seconds |
| `names build` | About 9 minutes |
| `search` with `build` | 1 minute 24 seconds |
| `search` for a word | 0.4 seconds |
| `refs` with `build` | 2 minutes 47 seconds |
| `refs` for a name | 0.7 seconds |

The game is 209 GB in 22 archives, with 4,373 archives when you count the ones inside.

## Limits

- 0.9.9 and older miss two things: damaged textures in a texture store (`.ttpf`), and an archive inside another one whose start is damaged. Use 0.10.0 or newer. For a texture store, give `verify` the `.ttpf` file and `--data`.
