# Textures

How to change the game's pictures. The game keeps them in two places, so the first step is to find the right one.

Type the commands on this page in the vicerpf folder. [Open a command line](install-from-a-command-line.md#open-a-command-line) shows how.

## Dictionaries and stores

- A **texture dictionary** ends in `.ztd` and sits inside an archive. The pause menu's icons are in one.
- A **texture store** ends in `.ttpf` and is a file of its own in `data\ttdb`. Most textures of models are in stores, and so is much of the menus and the map.

Some pictures are in both. If your change to a dictionary doesn't show, look for the same name in a store. The map's icons are an example: the game draws them from `ttdb_ui.ttpf`.

## Change one in a dictionary

```bat
vicerpf convert "D:\Games\GTA6\textures.rpf\textures\ui\ui_pausemenu.rpf\pausemenu_textures.ztd" -o mymod
```

This writes 46 PNG files. Paint the one you want, delete the others and [install the folder](how-a-mod-is-laid-out.md#build-and-install-it).

- Keep the size. If it's wrong, the message has both sizes: "the image is 32x32, the texture 64x64".
- Keep the file name, with the same capital letters.
- vicerpf makes the smaller versions of the picture for you.

## Change one in a store

```bat
vicerpf convert "D:\Games\GTA6\data\ttdb\ui\ttdb_ui.ttpf\filter_story" -o mymod\data\ttdb\ui
```

This writes `mymod\data\ttdb\ui\ttdb_ui.ttpf\filter_story.png`. The part after `-o` has to have the store's folders in it, because `convert` starts at the store's own name.

In a store you can do two more things:

- **Another size** works if the store already has some texture of that size.
- **A new name** adds a texture. You get a warning, in case it was a typo. The game only draws it if something asks for that name.

vicerpf copies the whole store into your mods folder. `ttdb_ui.ttpf` is 845 MB, so check your free space.

## PNG or DDS

PNG is fine for nearly everything. Some formats have no PNG form, and those come out as `.dds`. Add `--dds` to get every texture that way.

A DDS with the same size and format as the game's goes back in as it is, with no loss. Don't put a PNG and a DDS for the same texture in one mod. That's an error.

## Limits

- Texture arrays, cube maps and volumes in stores come out, but they can't go back in.
- Some textures use the BC1 format, which has no half see-through pixels. Alpha under 128 becomes fully see-through and loses its colour.
- A store has to stay under 4 GiB and 65,535 textures.

## For tools that work on the stored bytes

You don't need these to make a mod. They're for programs that swap a texture while the game reads it.

| Command | What it does |
|---|---|
| `vicerpf texture chunks` | Shows where a texture's pieces are in a store: file offset, stored size, compression, full size and mip levels. With `--offset` it tells you which texture is at that place. |
| `vicerpf texture encode` | Turns an image into the bytes the game stores. With `--store` and `--key` it matches a texture in a store and writes a `.bin` for each piece. With `--header` it takes a texture header instead. |

```bat
vicerpf texture chunks "D:\Games\GTA6\data\ttdb\ui\ttdb_ui.ttpf" filter_story
```

```text
101c585e0968ce4a: 128x128, DXGI 77, 1 levels, 1 chunks
  0: offset 0x32b9300, stored 674, zlib, inflates to 16384, levels [0]
```
