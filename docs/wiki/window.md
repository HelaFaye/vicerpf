# The window

vicerpf's window shows every file in the game's archives. You search, look, save a copy, and drop in files of your own.

Your game folder is only read. What you change is kept apart until you build it into a mod.

Have a GTA V mod? The window can [convert and install it](gta5-window.md). Since 0.12.0.

## Two pages

Since 0.17.1, there are two buttons at the top left:

- **Player** is one list of your mods, each with a switch. [Install a mod](install-a-mod.md) explains that page.
- **Files** has the game's files. The rest of this page is about that one.

The window opens on **Player** the first time. After that it opens on the page you used last. **Changes**, **Tools** and **Add a GTA V mod** are at the top on both pages, and they take you to **Files**.

## Open it

Double-click `vicerpf.exe`. It opens the game folder you picked last. If the program sits inside a game folder, it opens that one. On [the first start](install.md#the-first-start) files show as codes for a while, because vicerpf makes its name list behind the window. You don't have to wait for it.

From [a command line](install-from-a-command-line.md#open-a-command-line) you name the folder yourself:

```bat
vicerpf gui "D:\Games\GTA6"
```

| Command | What it does |
|---|---|
| `vicerpf gui` | Opens the window on a game folder. `--layer larp` or `--mods <folder>` picks where mods are installed. `--browser` opens it in your web browser. `--serve` only prints the address, and Ctrl+C stops it. |

On Windows and macOS it's a window of its own. On Linux it opens in your web browser. Both ways it only answers on your own PC.

<!-- picture: window-overview | The list on the left, a texture dictionary open on the right -->

## Find a file

Click **Files** first. The list on the left has the archives. Click one to open it. An archive inside an archive opens the same way.

The box at the top searches the whole game. The drop-down next to it says what it looks in:

| Pick | It finds |
|---|---|
| **Names** | Files with your word in the name. A texture's hash, or 8 or more digits of it, finds the texture store it's in. |
| **Text** | Files with your words inside, each with the line that matched. Put a phrase in quotes. |

**Text** needs an index of the game. When it's missing, the window offers **Build the search index**. You do that once.

Both show the first 500 hits. If yours isn't there, type more to narrow it down.

Files whose name nobody knows yet show a number instead. A name search can't find those.

## Look at a file

Click a file. The right side shows what it is and how big it is. The **Preview** tab opens first:

| File | What you see |
|---|---|
| Texture dictionary or store | Every texture as a picture, with its name, size and format. A filter box finds one by name, and in a store by hash too. |
| Sounds | One card for each sound, with a player when its format can play |
| Text table | Every text with its label, and a filter box |
| Data and menu files | XML |
| Model | The model in 3D. Drag to turn it, use the wheel to zoom. A car comes with its wheels. |
| Plain text | The first 400,000 characters |
| Anything else | The bytes |

An HDR texture can look too dark or too bright. The **Exposure** slider changes how it's shown, not the texture.

The other tabs:

- **Hex** shows the raw bytes.
- **Used by** lists the files that mention this one. It needs **Build reference index** under [Tools](window-tools.md) first.

## Save a copy

The buttons above the preview save the file to your PC. On Windows it goes to your Downloads folder. You only see the buttons that fit the file:

| Button | What you get |
|---|---|
| **Extract** | The file as the game has it |
| **Extract with RSC8 header** | The form [loose mods](loose-files.md) use |
| **Extract as XML** | A data or menu file you can edit |
| **Extract as JSON** | A text table you can edit |
| **Export glTF** | A model for Blender |
| **PNG** | One texture |
| **WAV** or **Ogg Opus** | One sound |

Dragging a file out of the list may work too, but we haven't tested it in the window.

A texture store has no **Extract**. Save its textures one at a time with **PNG**, or [all of them at once](convert.md#options) with `vicerpf convert`.

## Change a file

[Change files in the window](window-changes.md) has that part, up to a mod you can play with.

## Limits

- The 3D view needs WebGL2. Without it, use **Export glTF** and open the model in Blender.
- XML over 8 MB can't be edited in the window. Use **Extract as XML**, edit it and drop it back.
- **PNG** always saves the game's own texture, also after you replaced it.
- The window has no map. [Map edits](map-edits.md) shows how you move and add objects.
