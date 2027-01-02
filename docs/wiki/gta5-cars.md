# Add a GTA 5 car to GTA 6

Yes, you can bring a GTA 5 car to GTA 6. vicerpf turns a GTA V add-on car into a new car, and the game's own cars stay as they are. It's early. Badges and liveries are missing, and the wheels, sound and tuning parts come from a GTA VI car. Check [the limits](#limits) first.

Don't want to type commands? [The window](gta5-window.md) does it with one button. Since 0.12.0.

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

## What you need

- **An add-on car.** That is a mod that adds a new car to GTA V. It has a file called `vehicles.meta`, the car's data, and `.yft` files, the car's model.
- **The version for GTA V Legacy.** Files made for GTA V Enhanced don't work.
- **About 2 GB of free space** on the drive with your mods folder. In 0.16.0 and older it's about 6 GB.
- **A free place for the car.** GTA VI has room for 23 more cars.

A mod that only replaces one of GTA V's cars has no `vehicles.meta`. It becomes a new car too, since 0.13.0. Only its body comes along. The handling, seats and sound are those of the car you build it on. An add-on version of the same car is better, if the mod's page has one. We tried three in the game: a four-door car, a two-door car and a motorbike. All three drive.

A van or a motorbike has [its own page](gta5-bikes-vans.md).

Look at the mod's license first. Many authors don't allow you to share a converted copy.

## 1. Unpack the mod

1. In File Explorer, make a new folder called `my-car` next to `vicerpf.exe`.
2. Double-click the mod you downloaded. Windows opens a `.zip`, and an up-to-date Windows 11 also opens a `.rar` or `.7z`. If yours doesn't, use [7-Zip](https://www.7-zip.org).
3. Copy everything in it to `my-car`. If there is another `.zip` or `.rar` inside, unpack that too.

## 2. Check what is in it

Go back to the black window and type:

```bat
vicerpf gta5 ls my-car
```

You should see a list of files. These are the ones to look for:

```
vehicles.meta  file, 5668 bytes
handling.meta  file, 2733 bytes
stream/coolcar.yft  resource version 162, virtual 14090240 bytes, physical 0 bytes
stream/coolcar_hi.yft  resource version 162, virtual 16515072 bytes, physical 0 bytes
```

Your names and numbers are different, and the files can be in other folders.

| You see | What to do |
|---|---|
| `vehicles.meta` and `.yft` files, and no `dlc.rpf` in front of them | Go to step 3. |
| The same, and also a `dlc.rpf` | Go to step 3. The `dlc.rpf` is not used. |
| Those files only with `dlc.rpf/` in front of them | Take them out first, see below. |
| `.yft` files, but no `vehicles.meta` anywhere | It only replaces a car. Go to step 3, and give the car a name of its own there. Since 0.13.0. |

### The car is in a dlc.rpf

A `dlc.rpf` is an archive, one file with many files in it. Open it with OpenIV, a program for GTA V mods. Take these files out and put them in `my-car`:

| File | Where it is in the dlc.rpf |
|---|---|
| `vehicles.meta` | most often `common\data\levels\gta5` |
| `handling.meta`, if there is one | most often `common\data` |
| all `.yft` files | most often in `vehicles.rpf`, in `x64\levels\gta5\vehicles` |

Then run `vicerpf gta5 ls my-car` again. The list shows the exact place of each file, so you can also use it to find them.

## 3. Convert the car

Pick a short name for the car. You use it later to get the car in the game. It can have 1 to 15 small letters, digits and `_`.

```bat
vicerpf gta5 addon my-car --to banshee --name mycar --shown "My Car" --game "D:\Games\GTA6" --mods "%LOCALAPPDATA%\larp\mods" -o mymod
```

- `--to banshee` is the GTA VI car the new one is built on.
- `--name` is your short name.
- `--shown` is the name players see. It is set for English only.
- `-o mymod` is the new folder it makes.

It takes less than a minute. You should see something like this:

```
mymod: mycar, from coolcar on banshee, shown as My Car, 18 files
...
will look wrong: the wheels are the donor's, at the places and in the sizes of the car's own
will look wrong: the collision of the body is the donor's, so you can hit or walk through places where the two cars differ
...
left out:
...
Put it in the game with: vicerpf mod install "<game>" "mymod"
```

The donor is the banshee. Read the lines that start with `will look wrong`, they are about your car. The list under `left out` can be 90 lines long. That is normal.

The command only reads your game. Nothing in it has changed yet.

## 4. Check it

```bat
vicerpf mod check "D:\Games\GTA6" mymod --mods "%LOCALAPPDATA%\larp\mods"
```

You should see `0 errors`:

```
18 files: 0 errors, 6 warnings
```

The six warnings say `no such entry, so it is added`. That is right for a new car.

A seventh warning, about the mod loader, is different. Do step 6 of [Get ready](#get-ready) again then.

## 5. Install it

Close the game first. Then type:

```bat
vicerpf mod install "D:\Games\GTA6" mymod --mods "%LOCALAPPDATA%\larp\mods"
```

It writes more than 5 GB to your mods folder, so give it time. It took 25 seconds on our PC, and a slow drive needs longer. At the end you should see a line like this:

```
installed mycar (1 of 1 in load order)
```

The numbers are higher if you have other mods.

## See it in the game

You need something that can spawn a car by its name. ViceMenu is one way. It comes with [ViceHook](https://github.com/0x000NULL/vicehook/wiki). Its installer asks which menu you want. Pick ViceMenu there.

1. Start the game and load story mode.
2. Press F4 to open ViceMenu. On an Xbox controller, hold RB and press right on the d-pad.
3. Go to **Spawn** with the arrow keys and press Enter.
4. Pick **Spawn by name or key (type it)**.
5. Type `mycar`, or the name you picked, and press Enter.

The car should appear in front of you with you in it.

The names of the game's own cars are in [the car list](https://vicehook.com/car-spawn-names.html).

## Take it out again

Close the game. Then type:

```bat
vicerpf mod uninstall "D:\Games\GTA6" mycar --mods "%LOCALAPPDATA%\larp\mods"
```

You should see `uninstalled mycar`. Use the name you gave with `--name`, not the folder name.

To convert the same car again, uninstall it, delete the `mymod` folder and go back to step 3. For a second car, use another `--name` and another folder after `-o`.

## When it doesn't work

When a step stops with `error:`, look for the text here. Your own names are in it.

| Message | What it means | What to do |
|---|---|---|
| `'vicerpf' is not recognized as an internal or external command` | The black window is in the wrong folder. | Do steps 4 and 5 of [Get ready](#get-ready) again. |
| `my-car: The system cannot find the file specified. (os error 2)` or `my-car: The system cannot find the path specified. (os error 3)` | There is no folder with that name next to `vicerpf.exe`. | Check the name and where the folder is. |
| `my-car.zip: The directory name is invalid. (os error 267)` | You gave a file, and it needs a folder. | Unpack the file and give the folder. |
| `my-car: no vehicles.meta in it. If the car is a dlc.rpf, take its files out with OpenIV first and give that folder` | The car is still in a `dlc.rpf`, or the mod only replaces a car. | Do [step 2](#2-check-what-is-in-it) again. If there is no `vehicles.meta` in the list at all, move the `dlc.rpf` out of the folder. |
| `my-car: no coolcar.yft in it, the car's model.` | The model is missing. | Copy the `.yft` files to `my-car` too. |
| `coolcar.yft and ...\coolcar.yft have the same name: move one of them out of the folder` | The mod has the car twice. | Keep one version of the car in `my-car`. |
| `my-car has 2 cars: name one with --car (coolcar, othercar)` | There is more than one car in the mod. | Add `--car coolcar` to the command, with a name from the list. |
| `a resource of version 171: vicerpf reads ... not those of GTA V Enhanced or other kinds of file` | The files aren't for GTA V Legacy. The number can be another one. | Get the Legacy version of the mod. |
| `it is a motorbike and banshee is not: give --to double` | It isn't a car. | Follow [the page for vans and motorbikes](gta5-bikes-vans.md). |
| `"My Car" can't be a car's name: use 1 to 15 of a-z, 0-9 and _` | The `--name` has a space, a capital or another sign in it, or it's too long. | Pick another `--name`. |
| `the game has a car named banshee: use another name` | The name is taken. | Pick another `--name`. |
| `the installed mod mycar already uses the name mycar: use another name, or uninstall that mod first` | You installed this car before. | Uninstall it, or pick another `--name`. |
| `mymod already holds something: give -o a new folder, or empty that one yourself` | The folder is from an earlier try. | Delete `mymod`, or give another name after `-o`. |
| `game_scarlett_master.exe or eboot.bin not found in D:\Games\GTA6 or a folder above it` | That isn't the game folder. | Give the folder with `game_scarlett_master.exe` in it. |
| `the game has room for 350 cars, its own and the added ones, and there would be 351` | All places are used. | Uninstall a mod that adds a car. |
| `a game file is open in another program, most likely the running game` | The game still runs. | Close the game and your launcher, then try again. |

| In the game | What to do |
|---|---|
| The game stops when it starts | Get mod loader v0.2.6 or newer, step 6 of [Get ready](#get-ready). If it still stops, take the car out again and read [The game stops when it starts](mod-problems.md#the-game-stops-when-it-starts). |
| The car doesn't spawn | Check the name you typed. Then check that you gave `--mods` the folder of the launcher you play with. [The game runs but the mod does nothing](mod-problems.md#the-game-runs-but-the-mod-does-nothing) has more. |
| It stopped working after a game update | See [After a game update](install-a-mod.md#after-a-game-update). |

## Limits

What was tried: three add-on cars made with `gta5 addon`, on the banshee, have been driven in the game. That was under larp, with a test version of the mod loader. Your car can still go wrong in a way we haven't seen.

Three of the GTA V cars we tested have clear windows, and their plates sit on the body, front and back. Their head lamps light the road at night, but dimmer than the banshee's. The paint is even on three of the GTA V cars we tested. Changing their color hasn't been tested with this version.

What will be different from the car in GTA V:

- The wheels are the banshee's, in the size and at the places of your car's wheels.
- The sound and the tuning parts are the banshee's.
- The collision is the banshee's too. That is the shape the game uses when something hits the car. You can walk through some places, or bump into nothing.
- Badges, decals, dials, liveries and wraps are missing, and all paint has one color.
- Tail lamps stay dark or glow weakly at night. Small red lights show instead. Turn signals, brake lights and reverse lights haven't been tested.
- On two of the cars we tested the driver's door doesn't open right. The door panel stays shut and the inner parts swing out.
- The rear doors of a four-door car stay shut, because the banshee has none. The feroci has rear doors, so use `--to feroci` for a four-door car. They opened on the one car we tested in the game.
- The hood, trunk and doors can open around the wrong spot. The command prints how far off they are.
- Extra parts that GTA V shows only on some cars are all there at once.
- Some cars and bikes have no plate.
- Dark parts, like a seat or the engine, can still take the color of the body. We didn't see it on the two cars and the bike we tried last. On the bike, a hose and a small cap that should be black came out nearly white.
- The car can come out bigger or smaller, so that its wheels fit. One test car came out at 139% of its size. The command prints the number.
- If the mod has no `handling.meta`, the car drives like the banshee.

## Next

- [Car commands](gta5-car-commands.md): all options, putting a body on a car the game has, and textures.
- [Add a van or motorbike](gta5-bikes-vans.md)
- [What converts from GTA V and what doesn't](from-gta5.md)
- [A mod doesn't work](mod-problems.md)
