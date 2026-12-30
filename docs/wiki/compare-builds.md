# Compare two builds

See what a game update changed, or how two archives differ. You need both copies on your PC.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

| Command | What it does |
|---|---|
| `vicerpf diff` | Compares two game folders or two archives. The older one goes first. |

```bat
vicerpf diff "D:\Games\GTA6-old" "D:\Games\GTA6"
```

A line with `+` is a new file, `-` is a removed one and `~` is a changed one. Near the end is a line with the totals. If added files have no name, a line after it says how to get names:

```text
1 added, 0 removed, 0 changed
```

It compares names, checksums and sizes from the file tables. It doesn't read the files, so it's fast.

## Vehicles, weapons and texts

`--things` compares what's in the game, not its files:

```bat
vicerpf diff "D:\Games\GTA6-old" "D:\Games\GTA6" --things
```

It lists the vehicles, weapons, clothing, items, texts and natives that are new, gone or changed.

## See which mods an update touches

```bat
vicerpf diff "D:\Games\GTA6-old" "D:\Games\GTA6" --mods "%LOCALAPPDATA%\larp\mods"
```

It names your installed mods that change a file the update changed. Those need [`vicerpf mod redeploy`](load-order.md) after the update.

## Write a list of changes

`--changelog changes.md` also writes a Markdown file. It has the numbers for each archive and each kind of file, then every file.

## Limits

- It says that a file changed, not what changed in it. Convert both copies and compare those.
- New files often have no name yet. Run `vicerpf names build` on the new folder first.
- Set `VICERPF_NATIVES` to see natives by name. [Search](search.md#see-which-scripts-call-a-native) shows how.
