# A mod doesn't work

What the messages mean and what to do about them. Go down the list from the top.

## It says the mod was not installed

Nothing has changed in your game. The message says what is wrong. These are the common ones.

| Message | What to do |
|---|---|
| is not a zip file | The download is damaged, it's a .rar or .7z, or it's a web page. Download it again and look at what you got. |
| the zip has no vicerpf-mod.json | 0.9.9 and older say this. It isn't a mod for vicerpf, or the mod is in another zip inside it. |
| this zip is damaged, or its download stopped early | Download it again. |
| this file is empty, so its download did not finish | Download it again. |
| this zip has a password | Unpack it with the password from the mod's page. Zip the folder again without one and install that. |
| there are 2 mods in this zip | Unpack it, make a zip of each mod's folder, and install them one at a time. |
| this is a .rar file, not a zip (or .7z) | Unpack it with 7-Zip. Make a zip of what was in it and install that. |
| this is a web page, not a zip | Your browser saved the page. Open the mod's page and use its download button. |
| this zip is not the mod, it has ....zip in it | Take that zip out and install it. |
| this is a mod for ViceHook, not for vicerpf | Follow the steps on the mod's page. It goes in your launcher's mods folder. |
| this is a program or a plugin (.exe, .dll or .asi) | Follow the steps on the mod's page. An `.asi` plugin needs [ViceHook](https://github.com/0x000NULL/vicehook/wiki). |
| this is one file out of a mod, not the mod | Install the zip or the folder it came in. |
| this is an OpenIV package, made for an older game | It doesn't work in GTA VI. |
| this zip has whole game archives in it | vicerpf doesn't install those. Follow the steps on the mod's page. |
| there is no mod for vicerpf in this zip | Check on the mod's page that you have the right file, and which tool it is for. |
| is for game version ..., this game is ... | Look for a newer version of the mod. |
| there is a mistake in the mod itself | Download it again. If it still says so, tell the mod's author. |
| already adds a car named ... | Two mods add a car with the same name. Uninstall the other one first. |
| the game has room for 350 cars | Uninstall a mod that adds a car first. |
| requires ..., which is not installed | Install that other mod first. |
| conflict ...: only one of them can be installed | Uninstall one of the two. |
| these are the bytes of a text of 15 characters | Since 0.17.1. There is a mistake in a mod, and it can be one you already have. The message names the file. Uninstall that mod, or get a fixed version from its author. |

These two are warnings. The mod is installed, but don't start the game yet. [Get a newer mod loader](install-a-mod.md#get-a-newer-mod-loader) first.

- is too old for a mod that adds a car
- is too old for a mod that adds a pack of its own

A line that starts with `conflict:` and says **is changed by** is not an error. Both mods are installed, and the line says which one wins. See [Load order](load-order.md#see-what-clashes).

## A file is open in another program

Close the game and try again. While the game runs, Windows doesn't let vicerpf change the archives it has open. If the game is closed and it still says so, look in Task Manager if your launcher is still running.

## The disk is full

vicerpf makes a copy of each archive a mod changes. A mod that changes a sound can need 28.5 GB, because that's how big `audio.rpf` is. A new car needs about 2 GB, or 6 GB in 0.16.0 and older. The space has to be free on the drive with your mods folder.

## The game stops when it starts

1. Get the newest `vicerpf_mods.dll`. [The mod loader](mod-loader.md#get-it) says how.
2. Was the game updated? Then [redeploy your mods](install-a-mod.md#after-a-game-update).
3. Uninstall your mods one at a time, and start the game after each one. When it runs, the last one you removed was the problem. Tell its author.
4. Does it stop with no mods at all? Then it isn't a mod from vicerpf. Look at your launcher and your other mods.

## The game runs but the mod does nothing

1. Is it turned on? Since 0.17.1, each mod has a switch on [the Player page](install-a-mod.md#turn-a-mod-off-and-on).
2. Did you install it for the launcher you play with? The Player page shows the folder. [Launchers](launchers.md) has the right one for each.
3. Is `vicerpf_mods.dll` in that folder? Without it the game doesn't use your mods. See [The mod loader](mod-loader.md#get-it).
4. Restart the game. It reads most files only when it starts.
5. Does another mod change the same thing? See [Load order](load-order.md#see-what-clashes).
6. Look at [the loader's log](#what-the-loaders-log-says).
7. Ask vicerpf what the game read. Play until you should have seen the mod, close the game and run this with your own folders:

```bat
vicerpf mod reads "D:\Games\GTA6" --mods "%LOCALAPPDATA%\larp\mods"
```

| Command | What it does |
|---|---|
| `vicerpf mod reads` | Lists what the game read from your changed archives the last time it ran, and which of that came from a mod. `--all` shows every file it read. |

If the mod's file isn't in the list, the game most likely didn't get to it. The log stops after 200,000 reads, so keep the test short. If it says `no reads of rebuilt archives`, the game read none of your changed archives. Look at the loader's log then. Under VIctory the list leaves out textures and models, because VIctory reads those in another way.

## What the loader's log says

Open `vicerpf_mods.log` in the mods folder with Notepad. [Is it working?](mod-loader.md#is-it-working) has the good lines. These are the bad ones:

| Line | What it means |
|---|---|
| `nothing hooked` | The loader couldn't start in this game or launcher, so no mod is used. Get the newest loader. If it still says so, open an issue. |
| `archive signature switch not found` | This loader doesn't know your game version, and the game stops on a changed archive. Get the newest loader. |
| `did not open (error ...)` | A changed archive was gone or locked, so the game used its own. Close the game and redeploy your mods. |
| `not used:` | A loose file has a problem. The line says which file and why. |
| `not added:` | The game refused a new loose file. It was most likely made for another version of the game. |
| `a new model comes too late for a new car` | This loader doesn't know your game version, so new cars from loose files don't show up. Get the newest loader. |
| `the first mod's is used` | Two mods have a loose file with the same name. Only the first one works. |
| `the raw streamer refused it` | The game didn't take a loose file from a `stream` folder. We don't know one cause for it. Check the file's name and make the file again. |
| `path too long for the game (255 bytes)` | A loose file sits too deep in folders, so it's left out. Give the mod's folder a shorter name. |
| `loose files under the game's mounts turned off` | This loader doesn't know your game version, so loose files for the game's own mounts (`common`, `platform` and so on) do nothing. Get the newest loader. |
| `loose streamed files turned off` | This loader doesn't know your game version, so files in a `stream` folder do nothing. Get the newest loader. |
| `MinHook did not start`, `loader notification: FAILED` | The loader couldn't start, so no mod is used. Restart your PC and try once more. If it still says so, open an issue. |
| `the folder can't be watched` | Your mods work, but after you change a loose file you have to restart the game. |
| `signature switch needed: ... is not listed in vicerpf-signed.txt` | Not an error. It's there for most mods. [The signature check](loader-inside.md#the-signature-check) says why. |
| `or_loader.dll is here too` | Not an error. See [Mods for ragetools' loader](load-order.md#mods-for-ragetools-loader). |

## Ask for help

[Open an issue](https://github.com/0x000NULL/vicerpf/issues). Put these in it:

- the whole message
- your vicerpf version. `vicerpf --version` shows it.
- your launcher and its version
- the mod's page
- `vicerpf_mods.log`. It has folder names from your PC in it, so take out your user name if you don't want it public.
