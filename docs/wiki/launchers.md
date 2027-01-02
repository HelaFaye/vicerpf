# Launchers

Where mods go for each launcher, and how to tell vicerpf which one you use.

## The mods folder

| Launcher | Mods folder |
|---|---|
| VIctory | `%LOCALAPPDATA%\victory\mods`, or `%VICTORY_HOME%\mods` if you set `VICTORY_HOME` |
| larp | `%LOCALAPPDATA%\larp\mods` |
| darner | `%LOCALAPPDATA%\darner\mods`, also when you moved darner's own folder |
| VODKA | the `mods` folder next to `vodka.exe` |

You can paste a path like `%LOCALAPPDATA%\larp\mods` into the address bar of File Explorer.

You don't have to put mods there yourself. vicerpf does it.

### darner with its folder moved

You can move darner's folder on its F1 page, or with `DARNER_HOME` in Windows. darner still loads mods from `%LOCALAPPDATA%\darner\mods`, not from the folder you picked. The exception is a `DARNER_HOME` folder with `darner.exe` in it, or in a folder right in it. By its code, darner loads the `mods` folder there too, and vicerpf uses that one.

vicerpf 0.18.0 and older use `%DARNER_HOME%\mods` when `DARNER_HOME` is set, and then the game doesn't use your mods. 0.19.0 and newer use the right folder. They also tell you which mods are still in the old one. Install those again. vicerpf doesn't move or delete the old ones.

With 0.18.0 or older, start the window like this instead.

In Command Prompt (`cmd`):

```bat
vicerpf gui "D:\Games\GTA6" --mods "%LOCALAPPDATA%\darner\mods"
```

In PowerShell:

```powershell
vicerpf gui "D:\Games\GTA6" --mods "$env:LOCALAPPDATA\darner\mods"
```

Don't mix them up. PowerShell doesn't fill in `%LOCALAPPDATA%`, so vicerpf 0.18.0 and older make a new folder with that name and the game doesn't use your mods. 0.19.0 and newer stop and show you what to write.

The other commands take `--mods` too.

**If C: is too small for your mods:** darner's code also looks for a `mods` folder next to `darner.exe`, before the one above. We haven't tried that in the game. To try it, make that folder. In 0.19.0 and newer, click **Another folder...** in the window and pick the folder with `darner.exe` in it. **Usual folder** goes back. In a command, give the `mods` folder with `--mods`. Do it first for [the mod loader](mod-loader.md) and then for your mods. Leave the old folder as it is until the new one has a `vicerpf_mods.log` in it.

## In the window

Since 0.10.0, the window asks **Which launcher do you play with?** the first time. Since 0.17.1, it asks on the page **Player**. Before that, you click **Changes** first. It says **(found)** next to the ones it sees on your PC. For VODKA, a folder window opens. Pick the folder with `vodka.exe` in it. On Linux and macOS, type the folder and click **Use this folder** instead. It remembers your pick, and **Change** lets you pick another one.

In 0.9.9 and older the window uses VIctory's folder. For another launcher you start it from [a command line](install-from-a-command-line.md#open-a-command-line):

```bat
vicerpf gui "D:\Games\GTA6" --layer larp
```

## From a command line

Give the folder with `--mods`, or the launcher's name with `--layer`:

```bat
vicerpf mod list --mods "D:\VODKA\mods"
vicerpf mod list --layer larp
```

`--layer` knows `victory`, `larp`, `darner` and `vodka`. For `vodka` it needs `LARP_MODS_DIR` set to the mods folder, so `--mods` is easier.

## Another launcher

If yours isn't in the table, look on its page for where its mods folder is. Then give that folder with `--mods`. That works for the window too:

```bat
vicerpf gui "D:\Games\GTA6" --mods "D:\my-launcher\mods"
```

The launcher has to load `.dll` or `.asi` mods from that folder, because [the mod loader](mod-loader.md) is one. The loader has been run in the game under larp, VODKA and VIctory. Under Coroq only one loose file and one rebuilt archive have been tried.

## Coroq

The mod loader can load [loose files](loose-files.md) on Coroq. It needs mod loader 0.2.7 or newer. Older ones can't find the game there, because Coroq has it in memory before it loads the mods.

vicerpf 0.14.0 and older get a mod loader that is too old for this. Newer ones get 0.2.7 or newer, but we haven't tried its `mod loader` command with Coroq's folder. So get the file by hand:

1. Download `vicerpf_mods.dll` from [the loader's releases](https://github.com/0x000NULL/vicerpf-modloader/releases).
2. In Coroq, open the game's page and its **Mods** tab. Click **Add a mod…** and pick the file. Coroq copies it into its mods folder and turns it on.
3. Put your loose files in `%LOCALAPPDATA%\Coroq\mods\loose\<mod>`. `<mod>` is a folder with any name you like. Make both folders if they aren't there.

You can also copy the file into `%LOCALAPPDATA%\Coroq\mods` yourself. Then turn it on in the **Mods** tab, because Coroq leaves a new file off.

The steps in the **Mods** tab come from Coroq's own guide. We haven't tried them.

We tried the loader itself with Coroq 1.5.1 on December 25, 2026. We changed one height in the game's water file. The game opened the loose file and had the new height, with the loader alone and together with ViceHook. That was our own build of the same code, not the released file.

We started Coroq directly and named the loader in its `COROQ_MODS` setting, so its own launcher hasn't been tried either.

On December 26 the game also read a rebuilt `data.rpf` on Coroq 1.5.1, with four changed texts. The new texts were in the game's memory, but nobody looked at them on the screen. That was a test build made on the way to 0.2.8. We haven't tried a rebuilt archive there with a released loader.

Archives a mod adds and mods made from GTA V files haven't been tried on Coroq.

## You make a launcher

[For launcher makers](../LAUNCHERS.md) shows how your launcher can install mods with vicerpf.
