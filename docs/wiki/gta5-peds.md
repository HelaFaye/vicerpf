# Add a GTA 5 ped to GTA 6

Turn a GTA V add-on ped into a new ped in GTA VI, from the mod's zip, .oiv, dlc.rpf or .ydd. Hats and glasses don't come over.

A ped is a person in the game. The new one has its own name, and none of the game's own peds change. This is for story mode only.

Don't want to type commands? [The window](gta5-window.md) does it with one button. Since 0.12.0.

Since 0.11.0. Every option and its values are on [Ped commands](gta5-ped-commands.md).

## Get ready

You do this once. If vicerpf and the mod loader already work for you, go to the next part.

1. The game has to run in your launcher already. [Launchers](launchers.md) lists them.
2. Download the Windows zip of vicerpf from [its releases](https://github.com/0x000NULL/vicerpf/releases/latest). You need 0.11.0 or newer.
3. Right-click the zip, click **Extract All**, and type `C:\vicerpf` as the folder.
4. Open `C:\vicerpf` in File Explorer, and the folder inside it, until you see `vicerpf.exe`.
5. Click the address bar at the top, type `cmd` and press Enter. A black window opens. That is the command line. You type or paste a command there and press Enter.
6. Get the mod loader, the file that makes the game open your mods:

   ```bat
   vicerpf mod loader --mods "%LOCALAPPDATA%\larp\mods"
   ```

   Type `y` when it asks. You need v0.2.6 or newer. vicerpf 0.11.0 and newer get one that is new enough. If you got the mod loader with an older vicerpf, run this again.

The examples use larp and a game in `D:\Games\GTA6`. Put your own folders there. Keep the quotes, they are needed when a folder has a space in its name.

## Build the name list

You do this once too. Peds need it, even when the rest of vicerpf works without it. The game's files have numbers for names, and this list says which name belongs to which number.

If you have opened vicerpf's own window before, it built the list the first time. Go to the next part then.

```bat
vicerpf names build "D:\Games\GTA6"
```

You need the internet for this, because it downloads a public name list. Don't add `--offline`. That list is missing a name the ped commands need.

It took about 9 minutes on a fast PC. Many lines go by. Leave the window open until you can type again.

The list goes to `%LOCALAPPDATA%\vicerpf\names.txt`. [Names and hashes](names.md) has more about it.

## What you need

- An add-on ped for GTA V Legacy. An add-on ped is a new person with a name of its own.
- About 1 GB free on the drive with your mods folder.

vicerpf takes the mod as a `.zip`, an `.oiv`, a `dlc.rpf`, or a folder with any of them in it. It also takes a ped's `.ydd` file.

These don't work:

| Mod | Why |
|---|---|
| A `.rar` or `.7z` | vicerpf can't open those. Unpack it with [7-Zip](https://www.7-zip.org) and give the folder. |
| A mod with only hair, hats or glasses | It changes a ped of GTA V. There is no body in it to take. |
| Files for GTA V Enhanced | vicerpf reads the ones for Legacy. If the mod has both, it takes those by itself. |

Look at the mod's license first. Many authors don't allow you to share a converted copy.

## 1. Put the mod next to vicerpf

Copy the mod you downloaded to the folder with `vicerpf.exe`. Give it a short name, such as `coolman.zip`. A `.zip` can stay zipped.

## 2. Convert the ped

```bat
vicerpf gta5 addon-ped coolman.zip --game "D:\Games\GTA6" -o my_peds
```

- `--game` is the folder of GTA VI.
- `-o my_peds` is the folder it makes. All your peds go in this one folder.

It takes a few seconds. You should see something like this:

```text
cool_man (0xE2729DD1, 0x07E335FF629AF4B6), a copy of cs_ricardo_diaz, is in my_peds
  made from cool_man.ydd, with the bones, walk and voice of cs_ricardo_diaz: --to takes another ped
Put it in your mods folder with the game closed: vicerpf ped install "D:\Games\GTA6" "my_peds"
```

The first word is your ped's name, `cool_man` here. Write it down, you need it in the game.

Read the lines that start with `will look wrong` or `left out`, if there are any. They are about your ped.

The new ped gets the bones, the walk and the voice of `cs_ricardo_diaz`, a man of the game. For a woman, give a woman of the game with `--to`:

```bat
vicerpf gta5 addon-ped coolwoman.zip --to a_f_y_aa_genpop_casual_mixed_mid_00 --game "D:\Games\GTA6" -o my_peds
```

vicerpf picks that one by itself when the ped's name starts with `a_f_`, `g_f_`, `s_f_`, `u_f_` or `mp_f_`.

The command only reads your game. Nothing in it has changed yet.

## 3. Add more peds, if you want

The game takes one mod with new peds at a time. So put all your peds in one folder before you install.

**A second mod:** run step 2 again with the other mod and the same `-o my_peds`. You should see `is in my_peds with 1 other ped`.

**A mod with more than one ped:** the command stops and lists them:

```text
error: two-peds has 2 peds, name one of them with --pick, or take all of them with --all: cool_man, cool_woman
```

Take one of them:

```bat
vicerpf gta5 addon-ped two-peds --pick cool_man --game "D:\Games\GTA6" -o my_peds
```

Or take them all, up to 1,000:

```bat
vicerpf gta5 addon-ped two-peds --all --game "D:\Games\GTA6" -o my_peds
```

## 4. Change the hair and clothes, if you want

Some peds have a choice of hair and clothes. vicerpf takes the lowest number of each kind that goes with the rest. Up to 0.11.0 it didn't look at which ones go together. The others are in the `left out` lines:

```text
  left out, uppr_000_u is used: uppr_001_r, uppr_002_u, uppr_003_u
```

Name the ones you want with `--wear`, once for each. Give this look a name of its own with `--name`:

```bat
vicerpf gta5 addon-ped coolman.zip --name cool_man2 --wear uppr_003_u --wear hair_002_u --game "D:\Games\GTA6" -o my_peds
```

`uppr` is the upper body, `lowr` the legs, and `hair`, `head`, `hand` and `feet` are what they say. The `left out` lines now say `uppr_003_u is used`.

## 5. Install

Close the game first. Then type:

```bat
vicerpf ped install "D:\Games\GTA6" my_peds --mods "%LOCALAPPDATA%\larp\mods"
```

Keep the `--mods` part. The line that `addon-ped` printed doesn't have it. Without it the peds go to the mods folder of another launcher, VIctory.

It writes about 960 MB and took about a minute on our PC. The last line you should see:

```text
installed my_peds (1 of 1 in load order)
```

The numbers are higher if you have other mods. The lines before it say which files it wrote. Two more are normal: a `note` that `appdata0.rpf is rebuilt`, and a `warning` that says `no such texture, so it is added`. If a `warning` says the mod loader is not in your mods folder, do step 6 of [Get ready](#get-ready).

If you add a ped to `my_peds` later, close the game and run the same command again. It says `my_peds was installed already` and puts the new one in its place.

## See it in the game

You need something that can spawn a ped by its name. To spawn is to make it appear next to you. ViceMenu is one way. It comes with [ViceHook](https://github.com/0x000NULL/vicehook/wiki).

1. Start the game and load story mode.
2. Press F4 to open ViceMenu. On an Xbox controller, hold RB and press right on the d-pad.
3. Go to **Spawn** and press Enter.
4. Pick **Spawn by name or key (type it)**.
5. Type `cool_man`, or your ped's name, and press Enter.

The ped should stand in front of you.

## Take it out again

This takes out all the peds of the folder. Close the game first.

Uninstall the mod. It has the name of your `-o` folder:

```bat
vicerpf mod uninstall "D:\Games\GTA6" my_peds --mods "%LOCALAPPDATA%\larp\mods"
```

You should see `uninstalled my_peds`. The pack with the peds goes out with it.

To take out only one ped, take the mod out like that. Then make the other peds again in a new folder, and install that one.

## When it doesn't work

When a command stops with `error:`, look for the text here. Your own names are in it.

| Message | What it means | What to do |
|---|---|---|
| `'vicerpf' is not recognized as an internal or external command` | The black window is in the wrong folder. | Do steps 4 and 5 of [Get ready](#get-ready) again. |
| `game_scarlett_master.exe or eboot.bin not found in ... or a folder above it: pick the game folder, the one with that file in it` | The folder of the game in your command is wrong. | Put the folder of GTA VI there, in quotes. |
| `the name of cs_ricardo_diaz's piece 1301e47138c8cc4f is not known: use another donor` | You have no name list, or one made with `--offline`. Another donor doesn't help. | [Build the name list](#build-the-name-list). |
| `coolman.zip is not there` | There is no file or folder with that name next to `vicerpf.exe`. | Check the name. |
| `coolman.rar is a file vicerpf can't open: unpack it with 7-Zip first, and give the folder with what was in it` | It can't read `.rar` and `.7z`. | Unpack it and give the folder. |
| `has .ydd files, but none of GTA V Legacy (resource version 165): give the mod's version for Legacy, not the one for Enhanced` | The files are for GTA V Enhanced. | Get the Legacy version of the mod. |
| `has only hair, hats or glasses of a ped (...) and not its body. A mod like that changes a ped of GTA V, and can't be made into one of its own` | It isn't an add-on ped. | You need another mod. |
| `has no .ydd, so there is no ped in it` | There is no ped's model in the mod. | Check that you have the right file. |
| `has 2 peds, name one of them with --pick, or take all of them with --all` | The mod has more than one ped. | Do [step 3](#3-add-more-peds-if-you-want). |
| `cool_man has no .ytd with its textures next to its .ydd: give one with --ytd` | The ped's pictures are missing. | Copy the `.ytd` next to the `.ydd`, with the same name. |
| `will look wrong: maybe all of it: no .yft was found` | The ped's bones are missing. It is converted, but it can be out of shape. | Copy the `.yft` next to the `.ydd`, or name it with `--yft`. |
| `"My Ped" is not a name for a ped: use 1 to 24 of a to z, 0 to 9 and _` | A name can't have capitals or spaces. | Give another one with `--name`. |
| `my_peds already has a ped cool_man` | You converted this ped before. | Go on with step 5, or use another `--name`. |
| `the ped has no part uppr_009_u to wear` | There is no such hair or clothing. | Pick a name from the list after it. |
| ``is there and not a folder that `ped copy` wrote: give -o a new folder`` | The `-o` folder has something else in it. | Give another name after `-o`. |
| `were made from game build ..., this game is ...` | The game was updated after you made the peds. | Make them again in a new folder. |
| `there are no peds in my_peds` | The folder is empty, or the name is wrong. | Do step 2 first. |
| `the mod other_peds in your mods folder adds peds too, and the game takes only one mod that does` | Another mod with peds is installed. | Make your peds in that mod's folder, or [take that mod out](#take-it-out-again). |
| `the mod my_peds in your mods folder has peds that would be gone` | The new folder doesn't have all the peds of the old one. | Make the missing ones in the new folder too. |
| `is there and is not from an installed mod: move it away if you don't need its peds` | A pack with peds is left from before. | Delete its folder, step 2 of [Take it out again](#take-it-out-again). |
| `a game file is open in another program, most likely the running game: close the game and try again` | The game still has the file open. | Close the game and try again. |

| In the game | What to do |
|---|---|
| The game stops when it starts | Get the newest mod loader, step 6 of [Get ready](#get-ready). If it still stops, take the peds out and read [The game stops when it starts](mod-problems.md#the-game-stops-when-it-starts). |
| The ped doesn't spawn | Check the name you typed. Then check that you gave `--mods` the folder of the launcher you play with. [The game runs but the mod does nothing](mod-problems.md#the-game-runs-but-the-mod-does-nothing) has more. |
| The game was updated | Make the peds again in a new folder and install that. The old ones are for the old version of the game. |

## What to expect

What was tried: 30 converted peds were spawned in one run of the game, under larp. They loaded, stood there and were drawn under their own names, and the game didn't crash. Your ped can still go wrong in a way we haven't seen.

What looks wrong now:

- Hair is solid where it should be see-through. Since 0.12.0, it's cut along its strands.
- A logo on a cap loses its see-through part. Since 0.12.0, it gets the color of the cap there.
- A shirt can poke through the jacket over it. Since 0.12.0, the command picks clothes that go together, if the mod has a `.ymt` file that says which do.
- The head and the hands can have another skin tone. Since 0.12.0, the hands get the head's skin if the mod has it.
- One dark vest had small light spots. It was almost pure black.

One ped made with 0.12.0 has been in the game. It was whole, but its hair had dark notches and its shoes showed toes. We haven't checked the new parts for hair, logos, hands and clothes one by one.

If the hair or a jacket looks bad, try other ones with [`--wear`](#4-change-the-hair-and-clothes-if-you-want).

What doesn't come over: hats, glasses and the ped's own voice. It has the voice of the ped you gave with `--to`.

## Next

- [Ped commands](gta5-ped-commands.md): every option, and how to copy one of the game's own peds.
- [What converts from GTA V](from-gta5.md)
- [Install a mod](install-a-mod.md)
