# Load order

What happens when two mods change the same thing, and how to pick the one that wins.

## Who wins

Your mods have an order. When two change the same thing, the later one wins.

Often they don't get in each other's way, even in the same file. If one mod changes the texture of a door and another one the window next to it, you get both. That works for:

- different textures in one texture dictionary
- different texts in one text table
- different sounds in one sound file
- patches (`.patch.json` files) that change different parts of one file

If a later mod replaces a whole file, it wins, and the earlier changes in that file are gone.

A new mod goes last, unless its author asked for another place. A mod you [turn off](install-a-mod.md#turn-a-mod-off-and-on) and on again gets its old place back.

## Change the order

In the window, click **Files**, then **Changes**. Under **Installed mods** each mod has the buttons **↑** and **↓**. The mod at the bottom wins.

From a command line, give the game folder, the mod's name and its new place. 1 is first, so it loses to all the others:

```bat
vicerpf mod order "D:\Games\GTA6" "Some mod" 1 --mods "%LOCALAPPDATA%\larp\mods"
```

| Command | What it does |
|---|---|
| `vicerpf mod order` | Moves a mod to another place in the load order and makes the archives it touches again. |

## See what clashes

`vicerpf mod list` shows your mods in order. Under them it names each thing that more than one mod changes, and which mod wins.

```bat
vicerpf mod list --mods "%LOCALAPPDATA%\larp\mods"
```

## Mods that need or refuse each other

An author can write in the mod which others it needs and which it doesn't work with. Then vicerpf stops you and names both:

- **"requires"**: install the other mod first. Look for it on the mod's page.
- **"conflict: only one of them can be installed"**: uninstall one of the two.
- **"loads after"**: the author wants this mod later than the other one, so you can't move it in front.

You also can't uninstall a mod that another one needs. Remove that other one first.

## Mods for ragetools' loader

`or_loader.dll` can sit in the same mods folder. It has its own mods, in the `mods` folder inside the game folder. Where one of those changes the same file as a vicerpf mod, the game reads the one from `or_loader.dll`. To see where that happens, add `--game` and your game folder to `vicerpf mod list`.
