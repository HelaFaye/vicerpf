# How a mod is laid out

A mod is a folder with your changed files in it. The files sit at the same paths they have in the game, and an archive becomes a folder with the archive's name.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

## An example

This mod changes one icon of the pause menu:

```text
mymod
  vicerpf-mod.json
  textures.rpf
    textures
      ui
        ui_pausemenu.rpf
          pausemenu_textures.ztd
            index_brief.png
```

`textures.rpf` and `ui_pausemenu.rpf` are archives in the game. Here they are plain folders. You only put in the files you change.

## Get the files out

`vicerpf convert` writes a file in a form you can edit, such as a PNG. `vicerpf extract` writes it as it is in the game. Both make the folders for you:

```bat
vicerpf convert "D:\Games\GTA6\textures.rpf\textures\ui\ui_pausemenu.rpf\pausemenu_textures.ztd" -o mymod
vicerpf extract "D:\Games\GTA6\common.rpf" -p data/version.txt -o mymod
```

Delete the files you didn't change before you build the mod.

**Archives in a subfolder.** The folders start at the archive's own name. For an archive that isn't at the top of the game folder, you add the folders above it yourself. `convert` writes a sound of `pack\story000\story000.rpf` to `mymod\story000.rpf`, so move that to `mymod\pack\story000\story000.rpf`. If you forget, `mod check` says the file is "not in a folder named as an archive or texture store".

## What each kind of file becomes

| In the game | In your mod | Page |
|---|---|---|
| Texture dictionary, `.ztd` | `<name>.ztd\<texture>.png` | [Textures](textures.md) |
| Texture store, `.ttpf` | `<name>.ttpf\<texture>.png` | [Textures](textures.md) |
| Text table, `.zldbmt` | `<name>.zldbmt.json` | [Text and languages](text-and-languages.md) |
| Sound pack, `.awc` | `<name>.awc\<sound>.opus` or `.wav` | [Sounds](sounds.md) |
| Game data and map files, `.zmt`, `.zmap`, `.ztyp` | `<name>.zmt.xml` | [Data files](data-files.md) |
| A part of a data or text file | `<name>.zmt.patch.json` | [Patches](patches.md) |
| Model, `.zdr`, `.zdd`, `.zft` | `<name>.zdr.glb` | [Models](models.md) |
| Animation clip, `.zcd` | `<name>.zcd.glb` | [Animations](animations.md) |
| A new clip in a `.zcd` | `<name>.zcd\new_<clip>.glb` | [Animations](animations.md#add-a-clip) |
| Menu, `.gfx` | `<name>.gfx.swf` | [More kinds](convert.md#more-kinds-since-0150) |
| `.mrf`, `.zfd`, `.zpt`, and the pieces of a `.zft` | `<name>.zpt.json` | [More kinds](convert.md#more-kinds-since-0150) |
| Any file, as it is | the same name | |

A file with a name the archive doesn't have is added as a new file.

## Check it

```bat
vicerpf mod check "D:\Games\GTA6" mymod --mods "%LOCALAPPDATA%\larp\mods"
```

It changes nothing. It says what would go wrong, like a picture with the wrong size, and ends with a line like `1 files: 0 errors, 0 warnings`. With `--mods` it also tells you if the mod loader is missing.

## Give it a name

```bat
vicerpf mod init mymod --name "Brief icon" --author me --game "D:\Games\GTA6"
```

This writes `vicerpf-mod.json`, the manifest. You can open it in a text editor. It has the name, version, author, description, game version and list of files. `mod install` needs it. `mod check` works without one.

Run the command again when you add or remove files. It writes the whole manifest again, so give it your `--version` and put lines you added by hand back in.

## Mods that need each other

You can add these lines to the manifest by hand. Use the names of the other mods as they are in their manifests.

| Line | What it does |
|---|---|
| `"requires": ["base-fixes"]` | That mod has to be installed first. |
| `"conflicts": ["other-labels"]` | The two can't be installed together. |
| `"load_after": ["base-fixes"]` | Yours comes later in the load order, so yours wins. |
| `"load_before": ["base-fixes"]` | Yours comes earlier, so the other one wins. |

## Build and install it

```bat
vicerpf mod install "D:\Games\GTA6" mymod --mods "%LOCALAPPDATA%\larp\mods"
```

Use this for your own play too. It rebuilds the archives with all your mods in them. [Install from a command line](install-from-a-command-line.md) has the rest.

## The commands

| Command | What it does |
|---|---|
| `vicerpf mod check` | Checks a mod folder or zip and writes nothing. A mod made for another game version is a warning. |
| `vicerpf mod init` | Writes the manifest. `--version` sets the mod's version, which is 1.0 if you leave it out. `--description` and `--order` are optional. |
| `vicerpf mod pack` | Rebuilds the archives of one mod into a folder you name. It doesn't add the mod to your installed mods. With `--loose` it writes [loose files](loose-files.md). |
| `vicerpf mod zip` | Makes a zip of the folder to share. See [Share a mod](share-a-mod.md). |
