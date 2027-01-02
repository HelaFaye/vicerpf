# Change files in the window

How to replace and edit files in [the window](window.md), and turn them into a mod. You don't type any commands for this.

## Replace a file

Click **Files** at the top left. Open the file and drop yours on it. Which file fits depends on what you open:

| Open | Drop | Or |
|---|---|---|
| One texture | A PNG or DDS on its picture | **Replace...** under it |
| One sound | A WAV or Opus file on its card | **Replace...** on it |
| A text table | Its edited `.json` in the zone at the bottom | Type in the window |
| A data or menu file | Its edited `.xml` in the zone at the bottom | Type in the window |
| Anything else | The new file in the zone at the bottom | **Replace...** at the top |

An edited model (`.glb`) doesn't go in here. Use the command on [Models](models.md).

vicerpf looks at the file right away. **Staged** and the path means it took it. **Not staged** comes with the reason, and nothing has changed then.

The usual reasons:

- A PNG has to have exactly the texture's size. A DDS also needs its format.
- A picture has to go on one texture, not on the whole file.
- A sound the game stores as Opus takes `.opus` or `.ogg`. One it stores as PCM takes `.wav`.

[Textures](textures.md) and [Sounds](sounds.md) have the rest.

## Edit a text

1. Open a text table. [Text and languages](text-and-languages.md#where-the-texts-are) says where they are.
2. Type part of the text in the filter box. The window shows 400 texts at a time.
3. Click the text and change it.
4. Click **Stage edits**.

**Add a label...** makes a new one. It asks for a name like `MY_MOD_TITLE`, then for the text.

## Edit a data file

1. Open the file. It shows as XML.
2. Change the values you want.
3. Click **Stage edits**.

To add an item to a list, copy its last `<Item>` and raise the list's `n` by one. **Back to the game's** throws your edit away. [Data files](data-files.md) explains the XML.

## Build the mod

Click **Changes**. The number on the button is how many files you changed, and the panel lists them. The ✕ takes one out.

1. Give the mod a name. Version, author and description can stay empty.
2. Click **Check**. It looks for mistakes and builds nothing.
3. Close the game.
4. Click **Build and install**.
5. Start the game in your launcher.

<!-- picture: window-changes | The Changes panel with three staged changes and a mod name -->

In 0.9.9 and older the mod goes into VIctory's folder, unless you start the window with another one. [Launchers](launchers.md#in-the-window) shows how.

If it warns about the mod loader, click **Download the mod loader**. [The mod loader](mod-loader.md) says why the game needs it.

If the build fails, it says why, and your installed mods stay the way they were.

## Change it again

Your changes stay in the panel after a build, also when you close vicerpf. Change more, keep the same mod name, and click **Build and install** again. It replaces the first one.

Do you want to start another mod? Take the old changes out with the ✕ first. Otherwise they go into the new one too.

## Your installed mods

**Installed mods** has every mod in the mods folder, with its version, author and the game build it was made for.

| Button | What it does |
|---|---|
| ↑ and ↓ | Changes the order. When two mods change the same thing, the lower one wins. See [Load order](load-order.md). |
| **Uninstall** | Takes the mod out |
| **Redeploy all** | Builds every mod again, for example after a game update |

Close the game before you use these.

Since 0.17.1, mods you turned off are in a line under the list that starts with `Off:`. You turn them on again [on the Player page](install-a-mod.md#turn-a-mod-off-and-on).

## See changes while the game runs

**Live** writes your changes into the running game's archives. Build and install the mod first. Close the game, click **Live: off** and wait until the output says `watching`. Then start the game. Click the button again to stop. Your mods then get their own archives back.

Only some changes can go in live. [Live edits](live-edits.md#what-can-change-live) lists them.

## Where the changes are kept

They're in `%LOCALAPPDATA%\vicerpf\gui-work`. That's a normal mod folder, so you can copy it and go on with it by hand. [How a mod is laid out](how-a-mod-is-laid-out.md) explains the files, and [Share a mod](share-a-mod.md) makes a zip of it.

`vicerpf gui "D:\Games\GTA6" --work "D:\my-mod"` keeps them in a folder you pick.
