# Add a GTA 5 van or motorbike to GTA 6

Turn a GTA V add-on van or motorbike into a new one in GTA VI. This is early: one van and two bikes have been driven in the game. The game's own vans and bikes stay as they are. Read [the limits](#limits) first.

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

- **An add-on van or motorbike.** That is a mod that adds a new one to GTA V. It has a file called `vehicles.meta`, its data, and `.yft` files, its model.
- **The version for GTA V Legacy.** Files made for GTA V Enhanced don't work.
- **About 2 GB of free space** on the drive with your mods folder. In 0.16.0 and older it's about 6 GB.
- **A free place for it.** GTA VI has room for 23 more vehicles, and cars, vans and bikes share those places.

Look at the mod's license first. Many authors don't allow you to share a converted copy.

## 1. Unpack the mod

1. In File Explorer, make a new folder called `my-ride` next to `vicerpf.exe`.
2. Double-click the mod you downloaded. Windows opens a `.zip`, and an up-to-date Windows 11 also opens a `.rar` or `.7z`. If yours doesn't, use [7-Zip](https://www.7-zip.org).
3. Copy everything in it to `my-ride`. If there is another `.zip` or `.rar` inside, unpack that too.

## 2. Check what is in it

Go back to the black window and type:

```bat
vicerpf gta5 ls my-ride
```

You should see a list of files with these in it:

```
stream/coolbike.yft  resource version 162, virtual 15073280 bytes, physical 0 bytes
stream/coolbike_hi.yft  resource version 162, virtual 16515072 bytes, physical 0 bytes
data/handling.meta  file, 3749 bytes
data/vehicles.meta  file, 5570 bytes
```

Your names and numbers are different. If you see these files only with `dlc.rpf/` in front of them, take them out first. [The car is in a dlc.rpf](gta5-cars.md#the-car-is-in-a-dlcrpf) shows how. Put them in `my-ride`.

If there is no `vehicles.meta` anywhere, the mod only replaces one of GTA V's own. It becomes a new one too, since 0.13.0. Only its body comes along. The handling, seats and sound are those of the one you build it on. We tried three in the game: a four-door car, a two-door car and a motorbike. All three drive.

## 3. Convert it

A new van or bike is built on one the game has. That one is called the donor. Pick a short name too. It can have 1 to 15 small letters, digits and `_`.

For a **van**, the donor is `boxville`:

```bat
vicerpf gta5 addon my-ride --to boxville --name myvan --shown "My Van" --game "D:\Games\GTA6" --mods "%LOCALAPPDATA%\larp\mods" -o mymod
```

For a **motorbike**, the donor is `double`:

```bat
vicerpf gta5 addon my-ride --to double --name mybike --shown "My Bike" --game "D:\Games\GTA6" --mods "%LOCALAPPDATA%\larp\mods" -o mymod
```

- `--name` is your short name. You use it later to get it in the game.
- `--shown` is the name players see. It is set for English only.
- `-o mymod` is the new folder it makes.

It takes less than a minute. For a bike you should see something like this:

```
mymod: mybike, from coolbike on double, shown as My Bike, 18 files
...
will look wrong: the wheels are the donor's
will look wrong: the bike is 106% of its own size, so that its wheels sit on the double's
will look wrong: the rider's seat, hands and feet are in the donor's places
...
left out:
...
Put it in the game with: vicerpf mod install "<game>" "mymod"
```

Read the lines that start with `will look wrong`, they are about your van or bike. The list under `left out` is long. That is normal.

The command only reads your game. Nothing in it has changed yet.

## 4. Check it

```bat
vicerpf mod check "D:\Games\GTA6" mymod --mods "%LOCALAPPDATA%\larp\mods"
```

You should see `0 errors`:

```
18 files: 0 errors, 6 warnings
```

The six warnings say `no such entry, so it is added`. That is right for a new van or bike.

A seventh warning, about the mod loader, is different. Do step 6 of [Get ready](#get-ready) again then.

## 5. Install it

Close the game first. Then type:

```bat
vicerpf mod install "D:\Games\GTA6" mymod --mods "%LOCALAPPDATA%\larp\mods"
```

It writes more than 5 GB to your mods folder, so give it time. It took 25 seconds on our PC, and a slow drive needs longer. At the end you should see a line like this:

```
installed myvan (1 of 1 in load order)
```

The numbers are higher if you have other mods.

For a bike it says `mybike`.

## See it in the game

You need something that can spawn a car by its name. ViceMenu is one way. It comes with [ViceHook](https://github.com/0x000NULL/vicehook/wiki). Its installer asks which menu you want. Pick ViceMenu there.

1. Start the game and load story mode.
2. Press F4 to open ViceMenu. On an Xbox controller, hold RB and press right on the d-pad.
3. Go to **Spawn** with the arrow keys and press Enter.
4. Pick **Spawn by name or key (type it)**.
5. Type `myvan` or `mybike`, or the name you picked, and press Enter.

It should appear in front of you with you in it or on it.

## Take it out again

Close the game. Then type this, with the name you gave with `--name`:

```bat
vicerpf mod uninstall "D:\Games\GTA6" myvan --mods "%LOCALAPPDATA%\larp\mods"
```

You should see `uninstalled myvan`.

To convert it again, uninstall it, delete the `mymod` folder and go back to step 3.

## When it doesn't work

When a step stops with `error:`, look for the text here. Your own names are in it.

| Message | What it means | What to do |
|---|---|---|
| `it is a motorbike and boxville is not: give --to double` | You used the van's donor for a bike. | Use `--to double`. |
| `double is a motorbike and this is a car: give --to a car` | You used the bike's donor for a van. | Use `--to boxville`. |
| `'vicerpf' is not recognized as an internal or external command` | The black window is in the wrong folder. | Do steps 4 and 5 of [Get ready](#get-ready) again. |
| `my-ride: The system cannot find the file specified. (os error 2)` or `my-ride: The system cannot find the path specified. (os error 3)` | There is no folder with that name next to `vicerpf.exe`. | Check the name and where the folder is. |
| `my-ride.zip: The directory name is invalid. (os error 267)` | You gave a file, and it needs a folder. | Unpack the file and give the folder. |
| `my-ride: no vehicles.meta in it. If the car is a dlc.rpf, take its files out with OpenIV first and give that folder` | The car is still in a `dlc.rpf`, or the mod only replaces a car. | Do [step 2](#2-check-what-is-in-it) again. If there is no `vehicles.meta` in the list at all, move the `dlc.rpf` out of the folder. |
| `my-ride: no coolcar.yft in it, the car's model.` | The model is missing. | Copy the `.yft` files to `my-ride` too. |
| `a resource of version 171: vicerpf reads ... not those of GTA V Enhanced or other kinds of file` | The files aren't for GTA V Legacy. The number can be another one. | Get the Legacy version of the mod. |
| `"My Car" can't be a car's name: use 1 to 15 of a-z, 0-9 and _` | The `--name` has a space, a capital or another sign in it, or it's too long. | Pick another `--name`. |
| `the installed mod mybike already uses the name mybike: use another name, or uninstall that mod first` | You installed it before. | Uninstall it, or pick another `--name`. |
| `mymod already holds something: give -o a new folder, or empty that one yourself` | The folder is from an earlier try. | Delete `mymod`, or give another name after `-o`. |
| `game_scarlett_master.exe or eboot.bin not found in D:\Games\GTA6 or a folder above it` | That isn't the game folder. | Give the folder with `game_scarlett_master.exe` in it. |
| `a game file is open in another program, most likely the running game` | The game still runs. | Close the game and your launcher, then try again. |

[The car guide](gta5-cars.md#when-it-doesnt-work) has the rest of the messages, and what to do when the game stops or nothing spawns. They are the same for vans and bikes.

| In the game | What to do |
|---|---|
| The van is much too small | You built it on `banshee`. Our test van came out at 74% of its size that way. Use `--to boxville`. |
| The bike stands on its nose when you spawn it | An earlier build of ours did that the first time it was spawned. We don't know the cause yet. Try to spawn it again. |

## Limits

What was tried: one van on the `boxville` and two motorbikes on the `double` have been driven in the game. That was under larp, with a test version of the mod loader. Yours can go wrong in a way we haven't seen.

Both:

- The sound and the tuning parts are the donor's.
- The collision is the donor's too. That is the shape the game uses when something hits it. You can walk through some places, or bump into nothing.
- Badges, decals, dials and liveries are missing, and all paint has one color.
- Extra parts that GTA V shows only on some are all there at once.
- Some cars and bikes have no plate.
- Dark parts, like a seat or the engine, can still take the color of the body. We didn't see it on the two cars and the bike we tried last. On the bike, a hose and a small cap that should be black came out nearly white.
- Without a `handling.meta` in the mod, it drives like the donor.

A van:

- The wheels look like the boxville's, at the places and in the sizes of your van's. We haven't driven a van with its wheels moved like that yet.
- The doors open around the boxville's hinges. On our test van the front doors were about 9 cm off.
- One van we tested has no plate, and its windows have blue streaks. Its big head lamps and its round tail lamps stay dark at night.

A motorbike:

- The wheels are the double's, and they can't be moved. The whole bike gets bigger or smaller instead, so that it fits on them.
- The rider sits where they sit on the double. Hands and feet can miss the handlebars and the pegs.
- The handlebars and the swingarm turn around the double's points. On our test bike they were 6.5 and 7 cm off.
- How it leans, and its wheelies and stoppies, are the double's.
- If the bike has no simple model for far away, it has no glass and no lamps from a distance.

A truck, a trailer, a boat or an aircraft isn't covered here. [What converts and what doesn't](from-gta5.md) has the list.

## Next

- [Car commands](gta5-car-commands.md): all options.
- [Add a car](gta5-cars.md)
- [A mod doesn't work](mod-problems.md)
