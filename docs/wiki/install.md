# Install and update vicerpf

How to get vicerpf on your PC, what its first start does, and how to get a newer version.

## What you need

- Windows 10 or 11. There are builds for Linux and macOS too.
- GTA VI for Xbox Series, version 1.0.2.1. That's the folder with `game_scarlett_master.exe` in it.

vicerpf reads the keys from your own copy of the game. It doesn't come with any game files.

## Install it

1. Go to the [releases](https://github.com/0x000NULL/vicerpf/releases/latest) and download the zip for your PC.
2. Right-click it and click **Extract All**.
3. Open the folder you get, and the one inside it.
4. Double-click `vicerpf.exe`.
5. When it asks, pick your game folder. It remembers it.

There is no setup to run. To remove vicerpf, uninstall your mods first, then delete the folder. Its name list and settings are in `%LOCALAPPDATA%\vicerpf`. Delete that too.

| Your computer | File |
|---|---|
| Windows, most PCs | `vicerpf-v<version>-windows-x64.zip` |
| Windows on ARM | `vicerpf-v<version>-windows-arm64.zip` |
| Linux | `vicerpf-v<version>-linux-x64.tar.gz` or `-linux-arm64.tar.gz` |
| Mac | `vicerpf-v<version>-macos-arm64.tar.gz` for Apple chips, `-macos-x64.tar.gz` for Intel |

If Windows shows a blue warning, read [Check your download](check-your-download.md) first.

## The first start

The game's archives store a number for each file, not its name. So on the first start vicerpf reads your game and builds a name list. The window opens right away, and the list is made behind it. A line at the top shows how far it is. That took about 5 minutes on a fast PC, and it only happens once.

You don't have to wait for it. You can install a mod while it runs. Until the first names are in, files show as codes. Click **Show them** when the line at the top says the names are ready.

After that the line says vicerpf is still finding the last few names. If your game feels slow while it does, close the window. vicerpf finishes them another time.

If you close vicerpf before the list is done, it goes on with it the next time you double-click it. There is also a black window. Leave it open. vicerpf closes when you close it.

It also downloads a public name list from GitHub, from the ViceViewerVI project, so more files have a name.

If it can't build the list, the line at the top says why. Click **Try again**.

## Update vicerpf

Nothing checks for updates by itself. You can look at the [releases](https://github.com/0x000NULL/vicerpf/releases/latest), or ask vicerpf:

1. Open the vicerpf folder. Click the address bar, type `cmd` and press Enter.
2. Type `vicerpf update` and press Enter.
3. If there's a newer version, it asks before it downloads. Type `y`.
4. Close vicerpf. Unpack the new zip like the first time.
5. Use the `vicerpf.exe` in the new folder, and delete the old folder.

Your mods, your game folder pick and your name list stay. They aren't in the vicerpf folder.

| Command | What it does |
|---|---|
| `vicerpf update` | Says if a newer vicerpf is out. If you say yes, it downloads it, checks its hash and saves it in the folder you're in. It doesn't replace the vicerpf you have. |

## The game is in a new folder

vicerpf keeps opening the folder you picked first, as long as it's there. To pick another one:

1. Close vicerpf.
2. Delete `%LOCALAPPDATA%\vicerpf\gui-folder.txt`. You can paste that folder into the address bar of a File Explorer window.
3. Start vicerpf. It asks for the folder again.
