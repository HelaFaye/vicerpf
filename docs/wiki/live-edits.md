# Live edits

See some of your changes without a restart. vicerpf watches your mod folder and writes each save into the archive the game has open.

## Start it

1. Close the game.
2. Run this and leave it open:

   ```bat
   vicerpf mod live "D:\Games\GTA6" mymod --layer larp
   ```

3. When it's done packing, start the game.
4. Change a file in `mymod` and save it.

The game shows the change when it reads that file again. The pause menu's icons change when you close the menu and open it again. A texture the game keeps in memory may not change until a restart.

Press Ctrl+C to stop. vicerpf then builds the archives again from your installed mods only.

| Command | What it does |
|---|---|
| `vicerpf mod live` | Packs a mod folder with your installed mods, then watches it. `--layer` picks the launcher. `-o` writes the archives to another folder. |

## What can change live

The file has to keep its size inside the archive:

- a texture with the same width and height
- a changed value in a data file
- any other file with exactly the same length

Most text and sound edits change the size. vicerpf says so, and you have to restart the game to see them.

## Good to know

- When you add a file to the mod folder, stop `mod live` and start it again.
- Don't install, uninstall or redeploy a mod while it runs. That stops it, and you have to start it again.
- If you close the window with the X, your edits stay in the archives. `vicerpf mod redeploy` takes them out.
- [Loose files](loose-files.md) are another way to change files while the game runs, and there the size can change.
