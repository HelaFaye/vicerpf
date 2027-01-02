# Share a mod

How to make one zip that other people can install.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

## Make the zip

1. Delete the files you didn't change.
2. Write the manifest, with your name and a short description:

   ```bat
   vicerpf mod init mymod --name "Brief icon" --author me --description "A new icon for the brief" --game "D:\Games\GTA6"
   ```

3. Check it:

   ```bat
   vicerpf mod check "D:\Games\GTA6" mymod
   ```

4. Make the zip:

   ```bat
   vicerpf mod zip mymod
   ```

You get `Brief icon-1.0.zip` beside the folder. `-o` writes it somewhere else. A zip with the same name is replaced. Run `mod init` again before each new version, with `--version 1.1`.

The zip has your edited files in it and not the game's archives, so it's small. vicerpf builds the archives on the other person's PC.

## Test it like a player

Install your own zip before you upload it:

```bat
vicerpf mod install "D:\Games\GTA6" "Brief icon-1.0.zip" --mods "%LOCALAPPDATA%\larp\mods"
```

Then start the game and look.

## What to write on the mod's page

- It needs vicerpf and its mod loader.
- The game version you made it for.
- The launcher you tried it with.
- A link to [Install a mod](install-a-mod.md).

Only share files you made or may share. Don't upload the game's own archives.

## If you make the zip yourself

Any zip program works. Put `vicerpf-mod.json` at the top of the zip or in one folder, and only one of them. If there's one at the top, any other is left out with a warning. For new peds or a converted map, put the folders `own` and `package` in the zip, side by side. Without `own` vicerpf refuses the mod, because the peds or the map are in it. Links are refused, and so are paths that go out of the folder.

A zip without `vicerpf-mod.json` is refused, unless it's a mod for [another tool vicerpf knows](install-a-mod.md).

## A mod with a ViceHook script

Put your vicerpf files and the manifest in a folder called `data` in the [ViceHook](https://github.com/0x000NULL/vicehook) package. `vicerpf mod install` finds the manifest there.

## Mods from other tools

vicerpf also installs mods made for some other tools:

- packages with an `openrage-mod/1` manifest
- LML mods with an `install.xml` that replaces files
- forge9 packages with a `mod.toml`
