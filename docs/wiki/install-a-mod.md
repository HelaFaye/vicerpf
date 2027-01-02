# Install a GTA 6 mod

How to put a mod somebody else made into your game with vicerpf's window, and how to take it out again.

You don't need to know anything about modding. You get vicerpf once, and after that a mod takes a few clicks. This is for story mode only.

Since 0.10.0. The window of 0.9.9 and older can't install a mod's zip. For a mod that adds a car, a ped or a place, get 0.11.0 or newer. A ped is a person in the game.

## What you need

- A PC with Windows 10 or 11.
- GTA VI for Xbox Series, version 1.0.2.1. It already has to run in your launcher, the program you start the game with. [Launchers](launchers.md) lists them.
- A mod for vicerpf, as a `.zip`. [Which mods work](#which-mods-work) says how to tell.
- Free space on the drive with your mods folder. vicerpf makes a copy of each game archive the mod changes. An archive is one big file with many game files in it. A small picture mod can need 200 MB, a new car about 2 GB, and a mod that changes sounds 28.5 GB. In 0.16.0 and older a new car needs about 6 GB.

## Get vicerpf

You do this once.

1. Download the Windows zip of vicerpf from [its releases](https://github.com/0x000NULL/vicerpf/releases/latest). On most PCs that is the one with `windows-x64` in its name.
2. Right-click the zip, click **Extract All**, and type `C:\vicerpf` as the folder.
3. Open `C:\vicerpf` in File Explorer, and the folder inside it, until you see `vicerpf.exe`.
4. Double-click `vicerpf.exe`. If Windows shows a blue window, read [Windows protected your PC](check-your-download.md#windows-protected-your-pc) first.

You should see a black window with text, and a window that asks for the GTA VI game folder.

5. Pick the folder with `game_scarlett_master.exe` in it, such as `D:\Games\GTA6`.

Then vicerpf's own window opens on the page **Player**. This page is for people who play with mods. The other page, **Files**, is for making them. The two buttons are at the top left.

The Player page is new since 0.17.1. In 0.17.0 and older, click **Changes** at the top wherever this guide says **Player**. The buttons have the same names there, but there is no switch to turn a mod off.

The first time, vicerpf also gets the names of the game's files. You don't have to wait for that. Go on with the next step. The black window goes out of the way by itself. If you still see it in the taskbar, leave it open. vicerpf closes when you close it.

## Pick your launcher and get the mod loader

You do this once for each launcher.

1. Click **Player** at the top left.
2. It asks **Which launcher do you play with?** Click yours. It says **(found)** next to the ones it sees on your PC. For VODKA, a folder window opens. Pick the folder with `vodka.exe` in it.

   You should see `Launcher:` and its name. Further down it says `The mods are in` and a folder. That is your mods folder. For larp it's `%LOCALAPPDATA%\larp\mods`.

3. If it warns that the mod loader is missing, click **Download the mod loader**. The game needs it to open mods.

   You should see `Mod loader copied.` and the warning is gone.

If you got the mod loader a while ago, get it again before you install a new car, ped or place. Those need v0.2.6 or newer. [Get a newer mod loader](#get-a-newer-mod-loader) shows how.

## Install it

1. Download the mod. Leave the `.zip` zipped.
2. Close the game and your launcher.
3. Double-click `vicerpf.exe` and click **Player**.
4. Click **Install a mod...** and pick the zip. You can also drop the zip anywhere in the window.

   You should see `Installing` and the name of the zip.

5. Wait until it says **Installed** and the mod's name. A big archive takes a while.

   You should see `Installed Some mod. Start the game as usual.` The mod is in the list now, with a switch and an **Uninstall** button.

6. Start the game in your launcher like normal.

<!-- picture: window-install-a-mod | The Player page with the launcher picked and one mod installed -->

You can drop more than one zip. They're installed one after another, and that's their load order too, unless a mod asks for another place. When two mods change the same thing, the later one wins.

If it says the mod was not installed, the same line says why. Nothing in your game has changed then. [When it doesn't work](#when-it-doesnt-work) has the messages.

## See it in the game

Look on the mod's page for what it changes, and go look at that. A new menu picture is in the menu, a new texture is on the thing it was made for.

A new car or ped doesn't show up by itself. You spawn it, which means you make it appear next to you. The mod's page has its name. ViceMenu is one way. It comes with [ViceHook](https://github.com/0x000NULL/vicehook/wiki). Its installer asks which menu you want. Pick ViceMenu there.

1. Start the game and load story mode.
2. Press F4 to open ViceMenu.
3. Open **Spawn** and pick **Spawn by name or key (type it)**.
4. Type the name and press Enter.

For a new place, the mod's page says where it is.

You see nothing new? Go to [The game runs but the mod does nothing](mod-problems.md#the-game-runs-but-the-mod-does-nothing).

## Mods that add a car, a ped or a place

These need mod loader v0.2.6 or newer. With an older one a new car doesn't work, and a new ped or place can stop the game when it starts.

### A new car

Install the zip in the window like any other mod. Keep about 2 GB free. In 0.16.0 and older it's about 6 GB. The game has room for 350 cars, and 23 of those places are free. Two mods can't add a car with the same name.

### New peds

Install the zip in the window like any other mod. The file with the peds goes in with it, and it comes out when you uninstall the mod.

All your new peds have to come from one mod. The game takes only one that adds peds. With a second one, vicerpf stops and says that the first `has its pack in the same place`.

### A new place

Install the zip in the window like any other mod. Only one converted map can be in the game at a time. If you have one already, [take it out](#remove-a-mod) first.

### If it says its pack is missing

The pack is the file with the new peds or the new place. In the mod's zip it's in a folder `own`, beside the folder `package`. Install the whole zip. If you unpacked it, install the folder that has both of them in it. If there is no folder `own`, the mod's author left it out, so ask them for it.

vicerpf 0.17.1 and older leave out the pack and still say **Installed**. If you put one in with those, install the mod again with a newer vicerpf.

## The mod is for another game version

The window tells you and asks what to do. Click **Cancel** and look for a newer version of the mod first. If there isn't one, you can click **Install it anyway**. It may not work, or the game may not start with it.

## Turn a mod off and on

Since 0.17.1. You can turn a mod off and keep it, so you don't need its zip again.

1. Close the game and your launcher. While one of them is open, the page changes nothing and says which one it is.
2. Open vicerpf and click **Player**.
3. Click the switch next to the mod.

You should see the mod's name and `is off.` For a big archive that can take a few minutes. Click the switch again to turn it on. The mod gets its old place in the load order back.

The list has these mods:

| Mod | What the switch does | How to remove it |
|---|---|---|
| A mod vicerpf installed | Makes the archives it changes again, with the mod or without it | **Uninstall** |
| An `.asi` file | Off adds `.off` to the end of the file's name, so ViceHook doesn't load it | Delete the file from your mods folder |
| A Lua mod | The same as its switch in ViceMenu, under **Mods** | Delete its folder in `scripts`, in your mods folder |

- ViceMenu and Kerosene use the same keys, so only one of them can be on. Turning one on turns the other one off.
- A mod that ViceHook left out after a crash shows as off. Turn it on again in ViceMenu, under **Mods**.
- Luau, JavaScript and .NET mods aren't in the list.
- A mod that another mod needs can't be turned off while that one is on.
- vicerpf 0.17.0 and older don't show a mod that is off. They leave its files alone.

We started the game once under larp with a mod from vicerpf turned off, and it ran. We haven't tried the switches for `.asi` files and Lua mods in the game yet.

## Remove a mod

1. Close the game and your launcher.
2. Open vicerpf and click **Player**.
3. Click **Uninstall** next to the mod. It asks `Uninstall it?`. Click it again within 5 seconds.

You should see `Uninstalled` and the mod's name, and the mod is gone from the list.

New peds and new places go out with their mod. If you copied a folder `rpf\pack\q` or `rpf\pack\v` into your mods folder yourself and it's still there, delete it after that.

Your game folder was never changed, so there's nothing to put back. When the last mod is gone, the game reads only its own files.

## Get a newer version of a mod

Install the new zip like the first one. It replaces the old version and keeps its place in the load order. If the mod is in the list twice after that, uninstall the old one.

## Get a newer mod loader

The window only has the download button when the mod loader is missing. It doesn't have it for an old one.

1. Get [the newest vicerpf](install.md#update-vicerpf). Each vicerpf downloads the mod loader that was the newest when it came out.
2. Close the game.
3. Do steps 1 and 2 of [the command line](#the-same-with-the-command-line) below.

## After a game update

A mod is built from the game's files. When the game changes, the mods have to be made again.

1. Get [the newest vicerpf](install.md#update-vicerpf).
2. Open it and click **Files**, then **Changes**.
3. Click **Redeploy all**.

Get [the newest mod loader](#get-a-newer-mod-loader) too.

If the game still stops when it starts, uninstall the mods one at a time until it runs. The last one you removed needs a new version from its author.

New peds have to be made again for the new game version, so look for a new version of that mod.

If the update is in a new folder, see [The game is in a new folder](install.md#the-game-is-in-a-new-folder).

## Use another launcher

Click **Player**, then **Change** next to the launcher's name, and pick the other one. Each launcher has its own mods folder, so the mods you have in the first one stay there. Install them again for the second one.

## The same with the command line

You don't need this if the window works for you. The examples use larp and a game in `D:\Games\GTA6`. Put your own folders there. Keep the quotes, they are needed when a folder has a space in its name.

1. Open `C:\vicerpf` in File Explorer, and the folder inside it, until you see `vicerpf.exe`. Click the address bar at the top, type `cmd` and press Enter. A black window opens. That is the command line. You type or paste a command there and press Enter.
2. Get the mod loader, the file that makes the game open your mods:

   ```bat
   vicerpf mod loader --mods "%LOCALAPPDATA%\larp\mods"
   ```

   Type `y` when it asks. You should see `wrote` and the path of `vicerpf_mods.dll`. You need v0.2.6 or newer. vicerpf 0.11.0 and newer get one that is new enough. If you got the mod loader with an older vicerpf, run this again.

3. Close the game and install the mod:

   ```bat
   vicerpf mod install "D:\Games\GTA6" "%USERPROFILE%\Downloads\some-mod.zip" --mods "%LOCALAPPDATA%\larp\mods"
   ```

   You should see a line for each archive it makes, and then this:

   ```
   installed Some mod (1 of 1 in load order)
   ```

4. See what you have:

   ```bat
   vicerpf mod list --mods "%LOCALAPPDATA%\larp\mods"
   ```

   ```
     1  Some mod  1.0  (game 1.0.2.1, 1 files)
   ```

5. Take it out again. Use the name from the list:

   ```bat
   vicerpf mod uninstall "D:\Games\GTA6" "Some mod" --mods "%LOCALAPPDATA%\larp\mods"
   ```

   You should see `uninstalled Some mod`.

[Install mods from a command line](install-from-a-command-line.md) has the rest.

## When it doesn't work

The window puts `was not installed:` and the reason after the zip's name. The command line puts `error:` in front of it. Nothing in your game has changed then.

| Message | What it means and what to do |
|---|---|
| `this is a .rar file, not a zip` | Somebody named a `.rar` file `.zip`. Do the same with it. |
| `this is not a zip file` | It has the wrong name or it's another kind of file. Download the mod again and look at what you got. |
| `this file is empty, so its download did not finish` | Download it again. |
| `this zip is damaged, or its download stopped early` | Download it again. |
| `this is a web page, not a zip` | Your browser saved the page. Use the download button on the mod's page. |
| `there is no mod for vicerpf in this zip (no vicerpf-mod.json)` | It's the wrong file, or a mod for another tool. Look on the mod's page. |
| `there are 2 mods in this zip` | Unpack it, make a zip of each mod's folder, and install them one at a time. |
| `this is an OpenIV package, made for an older game` | It doesn't work in GTA VI. |
| `this zip has a password` | Unpack it with the password from the mod's page. Zip the folder again without one. |
| `was made for game version` | See [The mod is for another game version](#the-mod-is-for-another-game-version). On the command line it says `is for game version`. |
| `Nothing was changed:` | The Player page did nothing, and the rest of the line says why. Most of the time the game or a launcher is still open. Close it and try again. |
| `a game file is open in another program` | The game is most likely still running. Close it and try again. |
| `the mod loader (vicerpf_mods.dll) is not in` | A warning. The mod is installed, but the game doesn't use it yet. Click **Download the mod loader**. |
| `is too old for a mod that adds a car` or `is too old for a mod that adds a pack of its own` | A warning. Don't start the game yet. [Get a newer mod loader](#get-a-newer-mod-loader) first. |
| `already adds a car named` | Two mods add a car with the same name. Uninstall the other one first. |
| `the game has room for 350 cars` | Uninstall a mod that adds a car first. |
| `is not the game folder` | In the black window, at the first start. Start vicerpf again and pick the folder with `game_scarlett_master.exe` in it. |

Does the game stop when it starts, or does the mod do nothing? [A mod doesn't work](mod-problems.md) goes through that step by step, and has more messages.

## Which mods work

vicerpf takes these, as a zip or a folder:

- mods made with vicerpf
- ragetools packages, with a `mod.json`
- LML packages, with an `install.xml`
- forge9 packages, with a `mod.toml`

The window takes only the zip. For a folder use [the command line](install-from-a-command-line.md).

An `.asi` or `.lua` mod is for ViceHook. A package made for OpenIV is for an older game and doesn't work in GTA VI. A mod for GTA V has to be converted first, and only some kinds can be. The window does that when you [drop the mod on it](gta5-window.md). Since 0.12.0.

## What to expect

- New cars, peds and places are new in vicerpf, and we tried them in the game under larp. Converted cars were driven. Thirty converted peds were spawned, and they loaded and stood there. In a converted garage the player stood on the floor.
- Something can still look wrong on a converted mod. The mod's page should say what.
- A mod can come from anybody. Read [Mods from other people](check-your-download.md#mods-from-other-people) before you run anything that isn't a zip for vicerpf.
- Look at the mod's license first if you want to pass it on. Many authors don't allow you to share a converted copy.

## Next

- [Load order](load-order.md): what to do when two mods change the same thing.
- [The mod loader](mod-loader.md): how to see if it works.
- [Your first mod](first-mod.md): make one yourself.
