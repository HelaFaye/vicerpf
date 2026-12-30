# Names and hashes

The archives don't store file names. They store two numbers made from each name, called hashes. vicerpf keeps a list of names and looks up which one fits.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

## The commands

| Command | What it does |
|---|---|
| `vicerpf names build` | Builds the name list from your copy of the game. |
| `vicerpf names stats` | Shows how many files of each archive have a name. `--unnamed` lists where the names are missing. |
| `vicerpf names export` | Writes your list to a file, to share or keep. A name that ends in `.gz` packs it. |
| `vicerpf names textures` | Finds words for textures that have no name. |
| `vicerpf hash` | Shows the hashes of a name. |
| `vicerpf whatis` | Shows what a hash stands for. |

## Build the list

The window builds the list the first time it starts. In a terminal you do it yourself:

```bat
vicerpf names build "D:\Games\GTA6"
```

It took about 9 minutes on our PC. The window makes the same list, but in two steps. You can use nearly all of the names after about 5 minutes, and it finds the last ones behind the window. The list goes to `%LOCALAPPDATA%\vicerpf\names.txt`. Build it again after a game update.

The names come from three places:

- The list that comes with vicerpf.
- The game files on your PC. Many of them have other files' names written in them.
- ViceViewerVI's public list, which vicerpf downloads. Most of the names in that one come from the work of OpenVI-CE. `--offline` skips the download.

| You build | Files with a name |
|---|---|
| Normally | 95.5% of 1,255,039 |
| With `--offline` | 79.9% |

More options:

- `--add FILE` also takes the names in a list you have. It can have any layout. Read the license of a list before you share anything made with it.
- `--no-scan` doesn't read the game files, only the lists.
- `--names FILE` uses a list in another place. It works with every command. So does the setting `VICERPF_NAMES`.

```bat
vicerpf names stats "D:\Games\GTA6"
```

Most of the files without a name are speech, and the text tables that go with it.

## Look up a hash

```bat
vicerpf hash picador
```

```text
picador
  joaat   0x59E0FBF3  (1507916787, 1507916787 signed)
  name64  0x0BF60E4074345147  (MurmurHash3 x64 low 64: entry names)
```

`joaat` is the short hash the game's data uses. `name64` is the one for file names in the archives.

The other way round:

```bat
vicerpf whatis 0x59E0FBF3
```

```text
picador  (joaat, name list)
```

`whatis` takes hex numbers, normal numbers and negative ones. A hash that's in no list is looked up in the full-text index, if you [built one](search.md#search-every-text).

## Give textures a label

Most textures in the big stores only have a number. This command finds the files that use them and makes a label from that:

```bat
vicerpf names textures "D:\Games\GTA6"
```

Run `names build` first. After that, this command takes about a minute. A labelled texture shows like this:

```text
jet/sticker_6 de78289907531ad3
```

The words are a hint, not the real name. The number is still what counts. A PNG you convert is called `jet.sticker_6.de78289907531ad3.png`, and `vicerpf mod pack` takes it back under that name.

## Limits

- A hash can't be turned back into a name by itself. The name has to be in a list or in a file.
- Two different names can have the same `joaat`. That's rare, but check a name that looks out of place.
